//! Compiler: Luau AST -> QualCom bytecode.
//!
//! Once a script is compiled, none of its statements, expressions or
//! identifiers exist any more: only register moves, jumps and a constant pool
//! remain. This is what the VM stage ships.
//!
//! # Register model
//!
//! Each function owns a pre-sized register file:
//!   * locals get a slot for the whole scope,
//!   * temporaries are allocated above the locals with a stack discipline,
//!   * `nregs` is the high-water mark.
//!
//! # Calls
//!
//! A call is laid out as `R[b] = callee, R[b+1..] = args`; results are written
//! back to `R[b..]`. `CallMulti` (the `f(g())` case) writes an unknown number
//! of results starting at `R[b]`.
//!
//! # Closures
//!
//! Name resolution walks outward. When a nested function reads a register that
//! belongs to an enclosing function, an upvalue is recorded (`in_stack = true`
//! for a direct parent local, `false` for a forwarded upvalue). The interpreter
//! boxes the register on first capture, and every block that could capture
//! emits `Close` so cells are per-scope (and per loop iteration).

use crate::ast::{Ast, BinOp, InterpPartExpr, Node, NodeId, TableItem, UnOp};
use crate::bytes::Str;
use crate::vm::bc::{encode, Const, Op, Proto, Program, UpvalDesc};
use std::format;
use std::string::String;
use std::vec::Vec;

pub struct CompileError {
    pub message: String,
}

type CResult<T> = Result<T, CompileError>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Binding {
    Register(u32),
    Upvalue(u32),
    Global,
}

struct Scope {
    locals: Vec<(Str, u32)>,
    /// true when a closure may capture registers of this scope
    captures: bool,
}

/// break / continue patch lists.
struct LoopInfo {
    breaks: Vec<usize>,
    continues: Vec<usize>,
    /// `continue` target: instruction index of the header / next-call
    continue_target: usize,
}

struct FuncState {
    proto: Proto,
    /// child AST function node -> absolute proto index
    children: Vec<(NodeId, u32)>,
    scopes: Vec<Scope>,
    upvals: Vec<(bool, u32)>,
    next_local: u32,
    tmp_base: u32,
    loops: Vec<LoopInfo>,
}

pub struct Compiler<'a> {
    ast: &'a Ast,
    protos: Vec<Proto>,
    stack: Vec<FuncState>,
}

impl<'a> Compiler<'a> {
    pub fn compile(ast: &'a Ast, chunk: NodeId) -> CResult<Program> {
        let block = match ast.get(chunk) {
            Node::Chunk { block } => *block,
            _ => return Err(err("compile expects a Chunk node")),
        };
        let mut compiler = Compiler {
            ast,
            protos: vec_placeholder(),
            stack: Vec::new(),
        };
        compiler.protos.push(Proto::new("main"));
        compiler.stack.push(FuncState {
            proto: Proto::new("main"),
            scopes: Vec::new(),
            upvals: Vec::new(),
            next_local: 0,
            tmp_base: 0,
            loops: Vec::new(),
            children: Vec::new(),
        });
        compiler.enter_scope();
        compiler.compile_block(block)?;
        compiler.emit(Op::ReturnOne, 0, 0, 0);
        compiler.leave_scope();
        let state = compiler.stack.pop().unwrap();
        let mut proto = state.proto;
        proto.nregs = proto.nregs.max(1);
        proto.cap = proto.nregs;
        proto.upvals = Vec::new();
        compiler.protos[0] = proto;
        Ok(Program {
            protos: compiler.protos,
            entry: 0,
        })
    }

    // ---------------------------------------------------------------- state
    fn state(&mut self) -> &mut FuncState {
        self.stack.last_mut().expect("no function state")
    }

    fn enter_scope(&mut self) {
        self.state().scopes.push(Scope {
            locals: Vec::new(),
            captures: false,
        });
    }

    fn leave_scope(&mut self) {
        let state = self.state();
        let Some(scope) = state.scopes.pop() else { return };
        let base = scope.locals.first().map(|(_, slot)| *slot).unwrap_or(state.next_local);
        if scope.captures {
            state.proto.code.push(encode(Op::Close, base, 0, 0));
        }
        state.next_local = base;
        state.tmp_base = state.next_local;
    }

    fn declare(&mut self, name: &Str) -> u32 {
        let state = self.state();
        let slot = state.next_local;
        state.next_local += 1;
        state.tmp_base = state.next_local;
        if state.proto.nregs < state.next_local {
            state.proto.nregs = state.next_local;
        }
        state.scopes.last_mut().expect("no scope").locals.push((name.clone(), slot));
        slot
    }

    fn declare_hidden(&mut self) -> u32 {
        self.declare(&Str::from_str("(tmp)"))
    }

    fn alloc_tmp(&mut self) -> u32 {
        let state = self.state();
        let slot = state.tmp_base;
        state.tmp_base += 1;
        if state.proto.nregs < state.tmp_base {
            state.proto.nregs = state.tmp_base;
        }
        slot
    }

    fn alloc_tmps(&mut self, count: u32) -> u32 {
        let base = self.state().tmp_base;
        let state = self.state();
        state.tmp_base += count;
        if state.proto.nregs < state.tmp_base {
            state.proto.nregs = state.tmp_base;
        }
        base
    }

    fn release(&mut self, base: u32) {
        self.state().tmp_base = base;
    }

    /// End-of-statement: temporaries restart above the live locals.
    fn reset_temps(&mut self) {
        let state = self.state();
        state.tmp_base = state.next_local;
    }

    fn tmp_base(&self) -> u32 {
        self.stack.last().expect("no function state").tmp_base
    }

    // ------------------------------------------------------- name lookups
    /// Resolve `name` as seen from the innermost function.
    fn resolve(&mut self, name: &Str) -> Binding {
        let mut chain = Vec::new();
        self.resolve_in(self.stack.len() - 1, name, &mut chain)
    }

    fn resolve_in(&mut self, func: usize, name: &Str, chain: &mut Vec<usize>) -> Binding {
        if let Some(slot) = self.find_local(func, name) {
            // The local lives in `func`. Walk outward (innermost -> func) and
            // capture it in each function on the way.
            let mut binding = Binding::Register(slot);
            for &child in chain.iter() {
                binding = match binding {
                    Binding::Register(source) => {
                        Binding::Upvalue(self.add_upval(child, true, source))
                    }
                    Binding::Upvalue(index) => {
                        Binding::Upvalue(self.add_upval(child, false, index))
                    }
                    Binding::Global => Binding::Global,
                };
            }
            return binding;
        }
        if func == 0 {
            return Binding::Global;
        }
        chain.push(func);
        let result = self.resolve_in(func - 1, name, chain);
        chain.pop();
        result
    }

    fn find_local(&mut self, func: usize, name: &Str) -> Option<u32> {
        let key = name.as_bytes();
        let state = &mut self.stack[func];
        let mut found: Option<(usize, u32)> = None;
        for (depth, scope) in state.scopes.iter().enumerate().rev() {
            for (local_name, slot) in scope.locals.iter().rev() {
                if local_name.as_bytes() == key {
                    found = Some((depth, *slot));
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        if let Some((depth, slot)) = found {
            // The scope now needs a `Close` when it ends.
            state.scopes[depth].captures = true;
            return Some(slot);
        }
        None
    }

    fn add_upval(&mut self, func: usize, in_stack: bool, index: u32) -> u32 {
        let state = &mut self.stack[func];
        if let Some(position) = state
            .upvals
            .iter()
            .position(|(s, i)| *s == in_stack && *i == index)
        {
            return position as u32;
        }
        state.upvals.push((in_stack, index));
        (state.upvals.len() - 1) as u32
    }

    // ------------------------------------------------------------ emitting
    fn emit(&mut self, op: Op, a: u32, b: u32, c: u32) -> usize {
        if std::env::var("QC_DUMP").is_ok() {
            std::eprintln!(
                "  [{:04}] {:?} A={} B={} C={}",
                self.here(),
                op,
                a,
                b,
                c
            );
        }
        let state = self.state();
        state.proto.code.push(encode(op, a, b, c));
        state.proto.code.len() - 1
    }

    fn emit_aux(&mut self, value: u32) {
        if std::env::var("QC_DUMP").is_ok() {
            std::eprintln!("  [aux ] {}", value);
        }
        self.state().proto.code.push(value);
    }

    fn here(&self) -> usize {
        self.stack.last().expect("no function state").proto.code.len()
    }

    fn emit_jump(&mut self, op: Op, a: u32) -> usize {
        self.emit(op, a, 0, 0)
    }

    /// Patch a jump at `at` to land on the current instruction.
    fn patch_here(&mut self, at: usize) {
        let target = self.here();
        self.patch_to(at, target);
    }

    /// Temps must not leak into jump targets.
    /// Writes a signed 16-bit jump offset (relative to `at`) into `at`,
    /// keeping the `A` register intact.
    fn write_jump(&mut self, at: usize, target: usize) {
        let state = self.state();
        let inst = state.proto.code[at];
        let (opcode, a, _b, _c) = crate::vm::bc::decode(inst);
        let offset = target as i64 - at as i64;
        debug_assert!(offset > -0x8000 && offset < 0x8000, "jump out of range");
        let packed = (offset as i32 as u32) & 0xffff;
        let low = packed & 0xff;
        let high = (packed >> 8) & 0xff;
        state.proto.code[at] = (opcode as u32) << 24 | high << 16 | low << 8 | (a & 0xff);
    }

    fn patch_to(&mut self, at: usize, target: usize) {
        let state = self.state();
        let inst = state.proto.code[at];
        let (opcode, a, b, c) = crate::vm::bc::decode(inst);
        // `B` and `C` split the jump offset (low byte in B, high byte in C);
        // the low 8 bits of `A` hold the test register and must survive.
        // The offset is relative to the instruction *at* `at`.
        // Signed 16-bit offset, relative to the jumping instruction.
        let offset = target as i64 - at as i64;
        debug_assert!(offset > -0x8000 && offset < 0x8000, "jump out of range");
        let packed = (offset as i32 as u32) & 0xffff;
        let low = packed & 0xff;
        let high = (packed >> 8) & 0xff;
        let _ = b;
        let _ = c;
        // Layout: A = test register (jump ops ignore it for `Jump`), B = low
        // byte, C = high byte.
        state.proto.code[at] =
            (opcode as u32) << 24 | high << 16 | low << 8 | (a & 0xff);
    }

    fn const_index(&mut self, constant: Const) -> u32 {
        let state = self.state();
        for (i, existing) in state.proto.consts.iter().enumerate() {
            if const_eq(existing, &constant) {
                return i as u32;
            }
        }
        state.proto.consts.push(constant);
        (state.proto.consts.len() - 1) as u32
    }

    fn num_const(&mut self, value: f64) -> u32 {
        self.const_index(Const::Num(value))
    }

    fn str_const(&mut self, value: &Str) -> u32 {
        self.const_index(Const::Str(value.clone()))
    }

    // -------------------------------------------------------------- blocks
    fn compile_block(&mut self, block: NodeId) -> CResult<()> {
        let stats: Vec<NodeId> = self.ast.block_stats(block).to_vec();
        for stat in stats {
            self.compile_stat(stat)?;
            if self.terminates(stat) {
                break;
            }
        }
        Ok(())
    }

    /// True when a statement always leaves the block (return / break / ...).
    fn terminates(&self, id: NodeId) -> bool {
        matches!(
            self.ast.get(id),
            Node::Return { .. } | Node::Break | Node::Continue
        )
    }

    fn compile_stat(&mut self, id: NodeId) -> CResult<()> {
        match self.ast.get(id).clone() {
            Node::TypeDecl { .. } => Ok(()),
            Node::Local { names, values } => {
                // A trailing multi-value expression expands into the remaining
                // names, so remember where the expansion starts.
                let mut slots: Vec<u32> = Vec::new();
                let mut multi_from: Option<(usize, u32)> = None;
                for (i, value) in values.iter().enumerate() {
                    let slot = self.alloc_tmp();
                    if i + 1 == values.len() && is_multi(self.ast, *value) {
                        self.ensure_regs(slot + names.len() as u32);
                        self.compile_multi(*value, slot)?;
                        multi_from = Some((i, slot));
                    } else {
                        self.compile_into(*value, slot)?;
                    }
                    slots.push(slot);
                }
                for (i, name) in names.iter().enumerate() {
                    let slot = self.declare(&name.name);
                    let expanded = match multi_from {
                        Some((from, base)) if i >= from => Some(base + (i - from) as u32),
                        _ => None,
                    };
                    match expanded.or_else(|| slots.get(i).copied()) {
                        Some(source) => {
                            self.emit(Op::Move, slot, source, 0);
                        }
                        None => {
                            self.emit(Op::LoadNil, slot, 0, 0);
                        }
                    }
                }
                self.reset_temps();
                Ok(())
            }
            Node::Assign {
                targets,
                values,
                op,
            } => self.compile_assign(targets, values, op),
            Node::CallStat { call } => {
                let base = self.tmp_base();
                match self.ast.get(call).clone() {
                    Node::Call { callee, args } => {
                        self.compile_call(callee, args, None, false)?;
                    }
                    Node::MethodCall { obj, name, args } => {
                        self.compile_method_call(obj, name, args, None, false)?;
                    }
                    _ => {
                        self.compile_expr(call)?;
                    }
                }
                let _ = base;
                self.reset_temps();
                Ok(())
            }
            Node::Do { block } => {
                self.enter_scope();
                self.compile_block(block)?;
                self.leave_scope();
                Ok(())
            }
            Node::If {
                branches,
                else_block,
            } => {
                let mut ends: Vec<usize> = Vec::new();
                for branch in &branches {
                    let base = self.tmp_base();
                    let cond = self.alloc_tmp();
                    self.compile_into(branch.cond, cond)?;
                    let skip = self.emit_jump(Op::JumpIfFalse, cond);
                    self.release(base);
                    self.enter_scope();
                    self.compile_block(branch.body)?;
                    self.leave_scope();
                    ends.push(self.emit_jump(Op::Jump, 0));
                    self.patch_here(skip);
                }
                if let Some(else_block) = else_block {
                    self.enter_scope();
                    self.compile_block(else_block)?;
                    self.leave_scope();
                }
                for jump in ends {
                    self.patch_here(jump);
                }
                Ok(())
            }
            Node::While { cond, block } => self.compile_while(cond, block),
            Node::Repeat { block, cond } => self.compile_repeat(block, cond),
            Node::NumericFor {
                var,
                start,
                stop,
                step,
                block,
            } => self.compile_numeric_for(var, start, stop, step, block),
            Node::GenericFor { vars, exprs, block } => self.compile_generic_for(vars, exprs, block),
            Node::FunctionDecl {
                target,
                is_method,
                func,
            } => {
                let base = self.tmp_base();
                let closure = self.alloc_tmp();
                let name = target_name(self.ast, target);
                let child = self.compile_function(func, name.as_ref())?;
                self.emit(Op::NewClosure, closure, 0, 0);
                self.emit_aux(child);
                match self.ast.get(target).clone() {
                    Node::Name { name } => match self.resolve(&name) {
                        Binding::Register(slot) => {
                            self.emit(Op::Move, slot, closure, 0);
                        }
                        Binding::Upvalue(index) => {
                            self.emit(Op::SetUpval, closure, index, 0);
                        }
                        Binding::Global => {
                            let index = self.str_const(&name);
                            self.emit(Op::SetGlobal, closure, index, 0);
                        }
                    },
                    Node::Field { obj, name } => {
                        let object = self.alloc_tmp();
                        self.compile_into(obj, object)?;
                        let key = self.alloc_tmp();
                        let index = self.str_const(&name);
                        self.emit(Op::LoadConst, key, index, 0);
                        self.emit(Op::SetIndex, closure, object, key);
                    }
                    Node::Index { obj, key } => {
                        let object = self.alloc_tmp();
                        self.compile_into(obj, object)?;
                        let key_slot = self.alloc_tmp();
                        self.compile_into(key, key_slot)?;
                        self.emit(Op::SetIndex, closure, object, key_slot);
                    }
                    _ => return Err(err("invalid function declaration target")),
                }
                let _ = is_method; // `self` is already the first parameter
                let _ = base;
                self.reset_temps();
                Ok(())
            }
            Node::LocalFunction { name, func } => {
                let slot = self.declare(&name);
                let child = self.compile_function(func, Some(&name))?;
                self.emit(Op::NewClosure, slot, 0, 0);
                self.emit_aux(child);
                Ok(())
            }
            Node::Return { values } => {
                if values.is_empty() {
                    self.emit(Op::Return, 0, 0, 0);
                    return Ok(());
                }
                let base = self.tmp_base();
                let count = values.len();
                for (i, value) in values.iter().enumerate() {
                    let slot = self.alloc_tmp();
                    if i + 1 == count && is_multi(self.ast, *value) {
                        self.compile_multi(*value, slot)?;
                        self.emit(Op::Return, slot, 255, 0);
                        self.release(base);
                        return Ok(());
                    }
                    self.compile_into(*value, slot)?;
                }
                self.emit(Op::Return, base, count as u32, 0);
                self.release(base);
                Ok(())
            }
            Node::Break => {
                let depth = self.stack.len();
                let state = self.state();
                let Some(info) = state.loops.last_mut() else {
                    return Err(err("break outside of a loop"));
                };
                let jump = {
                    let code_len = state.proto.code.len();
                    state.proto.code.push(encode(Op::Jump, 0, 0, 0));
                    code_len
                };
                info.breaks.push(jump);
                let _ = depth;
                Ok(())
            }
            Node::Continue => {
                let state = self.state();
                let Some(info) = state.loops.last_mut() else {
                    return Err(err("continue outside of a loop"));
                };
                let jump = {
                    let code_len = state.proto.code.len();
                    state.proto.code.push(encode(Op::Jump, 0, 0, 0));
                    code_len
                };
                info.continues.push(jump);
                Ok(())
            }
            other => Err(err(&format!("cannot compile statement {}", other.tag()))),
        }
    }

    fn compile_assign(
        &mut self,
        targets: Vec<NodeId>,
        values: Vec<NodeId>,
        op: Option<BinOp>,
    ) -> CResult<()> {
        let base = self.tmp_base();
        // Prepare targets left-to-right (they may have side effects).
        let mut prepared: Vec<Prepared> = Vec::new();
        for target in &targets {
            prepared.push(self.prepare_target(*target)?);
        }
        let mut value_slots: Vec<u32> = Vec::new();
        for (i, value) in values.iter().enumerate() {
            let slot = self.alloc_tmp();
            if i + 1 == values.len() && is_multi(self.ast, *value) {
                self.compile_multi(*value, slot)?;
            } else {
                self.compile_into(*value, slot)?;
            }
            value_slots.push(slot);
        }
        // Assign right-to-left, matching Lua's evaluation order.
        for index in (0..prepared.len()).rev() {
            let target = prepared[index].clone();
            let mut source = value_slots.get(index).copied();
            if let Some(binop) = op {
                let current = self.alloc_tmp();
                match &target {
                    Prepared::Local(slot) => {
                        self.emit(Op::Move, current, *slot, 0);
                    }
                    Prepared::Upvalue(index) => {
                        self.emit(Op::GetUpval, current, *index, 0);
                    }
                    Prepared::Global(name) => {
                        let name = name.clone();
                        let key = self.str_const(&name);
                        self.emit(Op::GetGlobal, current, key, 0);
                    }
                    Prepared::Field { object, key } => {
                        self.emit(Op::GetIndex, current, *object, *key);
                    }
                }
                let rhs = source.ok_or_else(|| err("compound assignment needs a value"))?;
                let result = self.alloc_tmp();
                self.emit(binop_opcode(binop), result, current, rhs);
                source = Some(result);
            }
            let Some(source) = source else {
                return Err(err("assignment needs a value"));
            };
            match target {
                Prepared::Local(slot) => {
                    self.emit(Op::Move, slot, source, 0);
                }
                Prepared::Upvalue(index) => {
                    self.emit(Op::SetUpval, source, index, 0);
                }
                Prepared::Global(name) => {
                    let key = self.str_const(&name);
                    self.emit(Op::SetGlobal, source, key, 0);
                }
                Prepared::Field { object, key } => {
                    self.emit(Op::SetIndex, source, object, key);
                }
            }
        }
        self.release(base);
        Ok(())
    }

    fn prepare_target(&mut self, target: NodeId) -> CResult<Prepared> {
        match self.ast.get(target).clone() {
            Node::Name { name } => Ok(match self.resolve(&name) {
                Binding::Register(slot) => Prepared::Local(slot),
                Binding::Upvalue(index) => Prepared::Upvalue(index),
                Binding::Global => Prepared::Global(name),
            }),
            Node::Field { obj, name } => {
                let object = self.alloc_tmp();
                self.compile_into(obj, object)?;
                let key = self.alloc_tmp();
                let index = self.str_const(&name);
                self.emit(Op::LoadConst, key, index, 0);
                Ok(Prepared::Field { object, key })
            }
            Node::Index { obj, key } => {
                let object = self.alloc_tmp();
                self.compile_into(obj, object)?;
                let key_slot = self.alloc_tmp();
                self.compile_into(key, key_slot)?;
                Ok(Prepared::Field {
                    object,
                    key: key_slot,
                })
            }
            other => Err(err(&format!("cannot assign to {}", other.tag()))),
        }
    }

    // --------------------------------------------------------------- loops
    fn open_loop(&mut self, continue_target: usize) {
        self.state().loops.push(LoopInfo {
            breaks: Vec::new(),
            continues: Vec::new(),
            continue_target,
        });
    }

    fn close_loop(&mut self) {
        let state = self.state();
        let info = state.loops.pop().expect("no loop");
        let here = state.proto.code.len();
        let jumps = info
            .breaks
            .iter()
            .chain(info.continues.iter())
            .copied()
            .collect::<Vec<_>>();
        for jump in jumps {
            self.write_jump(jump, here);
        }
    }

    fn compile_while(&mut self, cond: NodeId, block: NodeId) -> CResult<()> {
        let top = self.here();
        let base = self.tmp_base();
        let cond_slot = self.alloc_tmp();
        self.compile_into(cond, cond_slot)?;
        let exit = self.emit_jump(Op::JumpIfFalse, cond_slot);
        self.release(base);
        self.open_loop(top);
        self.enter_scope();
        self.compile_block(block)?;
        self.leave_scope();
        let back = self.emit_jump(Op::Jump, 0);
        self.patch_to(back, top);
        self.patch_here(exit);
        self.close_loop();
        Ok(())
    }

    fn compile_repeat(&mut self, block: NodeId, cond: NodeId) -> CResult<()> {
        let top = self.here();
        self.enter_scope();
        // `continue` in a repeat loop jumps to the condition.
        let continue_target = usize::MAX; // patched after the body
        self.open_loop(continue_target);
        self.compile_block(block)?;
        let cond_start = self.here();
        // Fill in the continue target now that it is known.
        {
            let state = self.state();
            if let Some(info) = state.loops.last_mut() {
                info.continue_target = cond_start;
                for jump in info.continues.clone() {
                    let offset = cond_start as i64 - jump as i64 + 1;
                    let inst = state.proto.code[jump];
                    let (opcode, _a, _b, c) = crate::vm::bc::decode(inst);
                    let low = (offset as u32) & 0xff;
                    let high = ((offset as u32) >> 8) & 0xff;
                    state.proto.code[jump] = (opcode as u32) << 24 | c << 16 | low << 8 | high;
                }
                info.continues.clear();
            }
        }
        let base = self.tmp_base();
        let cond_slot = self.alloc_tmp();
        self.compile_into(cond, cond_slot)?;
        let exit = self.emit_jump(Op::JumpIfTrue, cond_slot);
        self.release(base);
        let back = self.emit_jump(Op::Jump, 0);
        self.patch_to(back, top);
        self.patch_here(exit);
        self.leave_scope();
        self.close_loop();
        Ok(())
    }

    fn compile_numeric_for(
        &mut self,
        var: Str,
        start: NodeId,
        stop: NodeId,
        step: Option<NodeId>,
        block: NodeId,
    ) -> CResult<()> {
        let outer = self.tmp_base();
        self.enter_scope();
        let index = self.declare_hidden();
        let limit = self.declare_hidden();
        let step_slot = self.declare(&Str::from_str("(step)"));
        let base = self.tmp_base();
        self.compile_into(start, index)?;
        self.compile_into(stop, limit)?;
        match step {
            Some(step) => self.compile_into(step, step_slot)?,
            None => {
                let one = self.num_const(1.0);
                self.emit(Op::LoadConst, step_slot, one, 0);
            }
        }
        self.release(base);

        let check = self.here();
        // Jump into the condition (skip nothing: the header is the check).
        let var_slot = self.declare(&var);
        let top = self.here();
        self.open_loop(top);
        // var = index
        self.emit(Op::Move, var_slot, index, 0);
        self.enter_scope();
        self.compile_block(block)?;
        self.leave_scope();
        // continue target
        let cont = self.here();
        let continues = {
            let state = self.state();
            let pending = state
                .loops
                .last()
                .map(|info| info.continues.clone())
                .unwrap_or_default();
            pending
        };
        for jump in continues {
            self.write_jump(jump, cont);
        }
        {
            let state = self.state();
            if let Some(info) = state.loops.last_mut() {
                info.continue_target = cont;
            }
        }
        // index = index + step
        self.emit(Op::Add, index, index, step_slot);
        // Re-check the bound.
        self.emit_check_and_branch(index, limit, step_slot, top, check);
        self.close_loop();
        self.leave_scope();
        self.release(outer);
        Ok(())
    }

    /// Emits the "is another iteration allowed?" test:
    ///   if step > 0 then if index <= limit then goto top else goto end
    ///   else            if index >= limit then goto top else goto end
    fn emit_check_and_branch(
        &mut self,
        index: u32,
        limit: u32,
        step: u32,
        top: usize,
        _check: usize,
    ) {
        let base = self.tmp_base();
        let zero = self.alloc_tmp();
        let zero_index = self.num_const(0.0);
        self.emit(Op::LoadConst, zero, zero_index, 0);
        let positive = self.alloc_tmp();
        self.emit(Op::Gt, positive, step, zero);
        let negative_branch = self.emit_jump(Op::JumpIfFalse, positive);
        // step > 0: continue while index <= limit
        let up = self.alloc_tmp();
        self.emit(Op::Le, up, index, limit);
        let exit_up = self.emit_jump(Op::JumpIfFalse, up);
        let back = self.emit_jump(Op::Jump, 0);
        self.patch_to(back, top);
        // step <= 0: continue while index >= limit
        self.patch_here(negative_branch);
        let down = self.alloc_tmp();
        self.emit(Op::Ge, down, index, limit);
        let exit_down = self.emit_jump(Op::JumpIfFalse, down);
        let back_down = self.emit_jump(Op::Jump, 0);
        self.patch_to(back_down, top);
        self.patch_here(exit_up);
        self.patch_here(exit_down);
        self.release(base);
    }

    fn compile_generic_for(
        &mut self,
        vars: Vec<Str>,
        exprs: Vec<NodeId>,
        block: NodeId,
    ) -> CResult<()> {
        let outer = self.tmp_base();
        self.enter_scope();
        // Iterator triple in hidden locals: f, s, control.
        let f = self.declare_hidden();
        let s_local = self.declare_hidden();
        let ctl = self.declare_hidden();
        // Lua adjusts the expression list to exactly three values: everything
        // but the last expression collapses to one value and the last expands
        // fully. Evaluate into a scratch window (so the call's argument slots
        // never collide with the hidden locals), then copy the first three.
        let win = self.alloc_tmps(3);
        for slot in [win, win + 1, win + 2] {
            self.emit(Op::LoadNil, slot, 0, 0);
        }
        if let Some((last, head)) = exprs.split_last() {
            for (i, expr) in head.iter().enumerate() {
                if i >= 3 {
                    break;
                }
                self.compile_into(*expr, win + i as u32)?;
            }
            let last_index = (head.len().min(2)) as u32;
            self.compile_multi(*last, win + last_index)?;
        }
        self.emit(Op::Move, f, win, 0);
        self.emit(Op::Move, s_local, win + 1, 0);
        self.emit(Op::Move, ctl, win + 2, 0);
        self.release(win);
        let var_slots: Vec<u32> = vars.iter().map(|v| self.declare(v)).collect();
        let top = self.here();
        self.open_loop(top);
        // call window: f, s, control
        let call_base = self.alloc_tmps(3);
        self.emit(Op::Move, call_base, f, 0);
        self.emit(Op::Move, call_base + 1, s_local, 0);
        self.emit(Op::Move, call_base + 2, ctl, 0);
        let want = var_slots.len().max(1) as u32;
        self.emit(Op::Call, call_base, call_base, 3);
        self.emit_aux(want);
        self.emit(Op::Move, ctl, call_base, 0);
        let exit = self.emit_jump(Op::JumpIfFalse, call_base);
        for (i, slot) in var_slots.iter().enumerate() {
            self.emit(Op::Move, *slot, call_base + i as u32, 0);
        }
        self.enter_scope();
        self.compile_block(block)?;
        self.leave_scope();
        self.release(call_base);
        let cont = self.here();
        let continues = {
            let state = self.state();
            let pending = state
                .loops
                .last()
                .map(|info| info.continues.clone())
                .unwrap_or_default();
            pending
        };
        for jump in continues {
            self.write_jump(jump, cont);
        }
        {
            let state = self.state();
            if let Some(info) = state.loops.last_mut() {
                info.continue_target = cont;
            }
        }
        let back = self.emit_jump(Op::Jump, 0);
        self.patch_to(back, top);
        self.patch_here(exit);
        self.close_loop();
        self.leave_scope();
        self.release(outer);
        Ok(())
    }

    // ----------------------------------------------------------- functions
    fn compile_function(&mut self, func: NodeId, name: Option<&Str>) -> CResult<u32> {
        let proto_index = self.compile_function_body(func, name)?;
        if std::env::var("QC_DUMP").is_ok() {
            std::eprintln!("-- compiled function '{}' -> proto {} (children {:?})", func, proto_index, self.protos[proto_index as usize].protos);
        }
        // Register the child with the *parent* so `Closure` can find it, and
        // let the parent's own proto list reference it.
        let parent = self.stack.len() - 1;
        let position = self.stack[parent].children.len() as u32;
        self.stack[parent].children.push((func, proto_index));
        self.stack[parent].proto.protos.push(proto_index);
        let _ = position;
        Ok(proto_index)
    }

    fn compile_function_body(&mut self, func: NodeId, name: Option<&Str>) -> CResult<u32> {
        // Reserve the child's proto index before compiling so recursive and
        // nested closures always reference an already-known slot.
        let proto_index = self.protos.len() as u32;
        self.protos.push(Proto::new("pending"));
        self.compile_function_inner(func, name, proto_index)?;
        Ok(proto_index)
    }

    fn compile_function_inner(
        &mut self,
        func: NodeId,
        name: Option<&Str>,
        proto_index: u32,
    ) -> CResult<()> {
        let (params, vararg, block) = match self.ast.get(func) {
            Node::FunctionExpr {
                params,
                vararg,
                block,
            } => (params.clone(), *vararg, *block),
            _ => return Err(err("expected a function expression")),
        };
        let label = name.map(|n| n.to_display()).unwrap_or_else(|| String::from("anon"));
        let mut proto = Proto::new(&label);
        proto.nparams = params.len() as u32;
        proto.vararg = vararg;
        self.stack.push(FuncState {
            proto,
            scopes: Vec::new(),
            upvals: Vec::new(),
            next_local: 0,
            tmp_base: 0,
            loops: Vec::new(),
            children: Vec::new(),
        });
        self.enter_scope();
        for param in &params {
            self.declare(param);
        }
        self.compile_block(block)?;
        self.emit(Op::Return, 0, 0, 0);
        self.leave_scope();
        let state = self.stack.pop().expect("no function state");
        let mut proto = state.proto;
        proto.upvals = state
            .upvals
            .iter()
            .enumerate()
            .map(|(i, (in_stack, index))| UpvalDesc {
                in_stack: *in_stack,
                index: *index,
                name: Str::from_str(&format!("v{}", i)),
            })
            .collect();
        proto.cap = proto.nregs.max(1);
        // `Closure` refers to a 0-based index into this function's children;
        // the function's own `children` list is finalised by the parent call. 
        self.protos[proto_index as usize] = proto;
        Ok(())
    }


    // --------------------------------------------------------- expressions
    fn compile_expr(&mut self, id: NodeId) -> CResult<u32> {
        let slot = self.alloc_tmp();
        self.compile_into(id, slot)?;
        Ok(slot)
    }

    fn compile_into(&mut self, id: NodeId, slot: u32) -> CResult<()> {
        match self.ast.get(id).clone() {
            Node::Nil => {
                self.emit(Op::LoadNil, slot, 0, 0);
            }
            Node::True => {
                self.emit(Op::LoadBool, slot, 1, 0);
            }
            Node::False => {
                self.emit(Op::LoadBool, slot, 0, 0);
            }
            Node::Vararg => {
                self.emit(Op::GetVararg, slot, 1, 0);
            }
            Node::Number { value } => {
                let index = self.num_const(value);
                self.emit(Op::LoadConst, slot, index, 0);
            }
            Node::Str { value } => {
                let index = self.str_const(&value);
                self.emit(Op::LoadConst, slot, index, 0);
            }
            Node::Interp { parts } => {
                return self.compile_interp(&parts, slot);
            }
            Node::Name { name } => match self.resolve(&name) {
                Binding::Register(source) => {
                    if source != slot {
                        self.emit(Op::Move, slot, source, 0);
                    }
                }
                Binding::Upvalue(index) => {
                    self.emit(Op::GetUpval, slot, index, 0);
                }
                Binding::Global => {
                    let index = self.str_const(&name);
                    self.emit(Op::GetGlobal, slot, index, 0);
                }
            },
            Node::Field { obj, name } => {
                let base = self.tmp_base();
                let object = self.alloc_tmp();
                self.compile_into(obj, object)?;
                let index = self.str_const(&name);
                self.emit(Op::GetCons, slot, object, index);
                self.release(base);
            }
            Node::Index { obj, key } => {
                let base = self.tmp_base();
                let object = self.alloc_tmp();
                self.compile_into(obj, object)?;
                let key_slot = self.alloc_tmp();
                self.compile_into(key, key_slot)?;
                self.emit(Op::GetIndex, slot, object, key_slot);
                self.release(base);
            }
            Node::Call { callee, args } => {
                self.compile_call(callee, args, Some(slot), false)?;
            }
            Node::MethodCall { obj, name, args } => {
                self.compile_method_call(obj, name, args, Some(slot), false)?;
            }
            Node::FunctionExpr { .. } => {
                // The child compiler appends its proto even on failure, so the
                // closure's proto index is not stable until it finishes; the
                // slot for the closure itself is allocated by the caller.
                let child = self.compile_function(id, None)?;
                self.emit(Op::NewClosure, slot, 0, 0);
                self.emit_aux(child);
            }
            Node::Table { items } => {
                return self.compile_table(&items, slot);
            }
            Node::Bin { op, left, right } => {
                return self.compile_binop(op, left, right, slot);
            }
            Node::Un { op, operand } => {
                let base = self.tmp_base();
                let value = self.alloc_tmp();
                self.compile_into(operand, value)?;
                let opcode = match op {
                    UnOp::Neg => Op::Neg,
                    UnOp::Not => Op::Not,
                    UnOp::Len => Op::Len,
                };
                self.emit(opcode, slot, value, 0);
                self.release(base);
            }
            Node::Paren { inner } => {
                self.compile_into(inner, slot)?;
            }
            other => return Err(err(&format!("cannot compile expression {}", other.tag()))),
        }
        Ok(())
    }

    fn compile_interp(&mut self, parts: &[InterpPartExpr], slot: u32) -> CResult<()> {
        let base = self.tmp_base();
        let mut pieces: Vec<u32> = Vec::new();
        for part in parts {
            match part {
                InterpPartExpr::Text(text) => {
                    if text.is_empty() {
                        continue;
                    }
                    let piece = self.alloc_tmp();
                    let index = self.str_const(text);
                    self.emit(Op::LoadConst, piece, index, 0);
                    pieces.push(piece);
                }
                InterpPartExpr::Expr(inner) => {
                    let value = self.alloc_tmp();
                    self.compile_into(*inner, value)?;
                    let piece = self.alloc_tmp();
                    self.emit_tostring(value, piece);
                    pieces.push(piece);
                }
            }
        }
        if pieces.is_empty() {
            let index = self.str_const(&Str::new());
            self.emit(Op::LoadConst, slot, index, 0);
            self.release(base);
            return Ok(());
        }
        let mut acc = pieces[0];
        for piece in &pieces[1..] {
            let result = self.alloc_tmp();
            self.emit(Op::Concat, result, acc, *piece);
            acc = result;
        }
        if acc != slot {
            self.emit(Op::Move, slot, acc, 0);
        }
        self.release(base);
        Ok(())
    }

    /// `tostring(value)` lowered to a call to the global, so user overrides
    /// (executor environments do this) are honoured.
    fn emit_tostring(&mut self, value: u32, target: u32) {
        let window = self.alloc_tmps(2);
        let name = Str::from_str("tostring");
        let key = self.str_const(&name);
        self.emit(Op::GetGlobal, window, key, 0);
        self.emit(Op::Move, window + 1, value, 0);
        self.emit(Op::Call, window, window, 1);
        self.emit_aux(1);
        if window != target {
            self.emit(Op::Move, target, window, 0);
        }
    }

    fn compile_table(&mut self, items: &[TableItem], slot: u32) -> CResult<()> {
        let base = self.tmp_base();
        let array_count = items
            .iter()
            .filter(|item| matches!(item, TableItem::Array { .. }))
            .count() as u32;
        self.emit(Op::NewTable, slot, array_count, items.len() as u32);
        // Array items must be contiguous registers for `SetList`.
        let array_base = self.alloc_tmps(array_count);
        let mut array_len = 0u32;
        let last_array = items
            .iter()
            .rposition(|item| matches!(item, TableItem::Array { .. }));
        for (position, item) in items.iter().enumerate() {
            match item {
                TableItem::Array { value } => {
                    let target = array_base + array_len;
                    if Some(position) == last_array && is_multi(self.ast, *value) {
                        // A trailing call/vararg expands into the array part.
                        self.compile_multi(*value, target)?;
                        self.emit(Op::SetList, slot, array_base, 255);
                        self.emit_aux(0);
                        array_len += 1;
                        continue;
                    }
                    self.compile_into(*value, target)?;
                    array_len += 1;
                }
                TableItem::Record { key, value } => {
                    let value_slot = self.alloc_tmp();
                    self.compile_into(*value, value_slot)?;
                    let index = self.str_const(key);
                    self.emit(Op::SetCons, value_slot, slot, index);
                }
                TableItem::Index { key, value } => {
                    let key_slot = self.alloc_tmp();
                    self.compile_into(*key, key_slot)?;
                    let value_slot = self.alloc_tmp();
                    self.compile_into(*value, value_slot)?;
                    self.emit(Op::SetIndex, value_slot, slot, key_slot);
                }
            }
        }
        if array_len > 0 {
            self.emit(Op::SetList, slot, array_base, array_len);
            self.emit_aux(0);
        }
        self.release(base);
        Ok(())
    }

    fn compile_binop(&mut self, op: BinOp, left: NodeId, right: NodeId, slot: u32) -> CResult<()> {
        let base = self.tmp_base();
        let left_slot = self.alloc_tmp();
        self.compile_into(left, left_slot)?;
        if matches!(op, BinOp::And | BinOp::Or) {
            if left_slot != slot {
                self.emit(Op::Move, slot, left_slot, 0);
            }
            let jump = if op == BinOp::And {
                self.emit_jump(Op::JumpIfFalse, slot)
            } else {
                self.emit_jump(Op::JumpIfTrue, slot)
            };
            let right_slot = self.alloc_tmp();
            self.compile_into(right, right_slot)?;
            self.emit(Op::Move, slot, right_slot, 0);
            self.patch_here(jump);
            self.release(base);
            return Ok(());
        }
        let right_slot = self.alloc_tmp();
        self.compile_into(right, right_slot)?;
        self.emit(binop_opcode(op), slot, left_slot, right_slot);
        self.release(base);
        Ok(())
    }

    fn compile_call(
        &mut self,
        callee: NodeId,
        args: Vec<NodeId>,
        target: Option<u32>,
        _multi: bool,
    ) -> CResult<()> {
        // The VM reads the call window as `callee, args...` in consecutive
        // registers, so the callee is pinned at `base` and every argument is
        // allocated right after it.
        let base = self.tmp_base();
        self.tmp_base_add_to(base + 1);
        self.compile_into(callee, base)?;
        let last_multi = args.last().map(|id| is_multi(self.ast, *id)).unwrap_or(false);
        let mut count = 0u32;
        for (i, arg) in args.iter().enumerate() {
            let slot = self.alloc_tmp();
            debug_assert_eq!(slot, base + 1 + count);
            if i + 1 == args.len() && last_multi {
                self.compile_multi(*arg, slot)?;
                self.emit(Op::Call, 0, base, 255);
                self.emit_aux(if target.is_some() { 1 } else { 0 });
                if let Some(target) = target {
                    if target != base {
                        self.emit(Op::Move, target, base, 0);
                    }
                }
                self.release(base);
                return Ok(());
            }
            self.compile_into(*arg, slot)?;
            count += 1;
        }
        self.emit(Op::Call, 0, base, count);
        self.emit_aux(if target.is_some() { 1 } else { 0 });
        if let Some(target) = target {
            if target != base {
                self.emit(Op::Move, target, base, 0);
            }
        }
        self.release(base);
        Ok(())
    }

    fn compile_method_call(
        &mut self,
        obj: NodeId,
        name: Str,
        args: Vec<NodeId>,
        target: Option<u32>,
        _multi: bool,
    ) -> CResult<()> {
        // `SelfGet` writes the method to `base` and the receiver to `base + 1`,
        // which is exactly the call window layout (`callee, args...`).
        let base = self.tmp_base();
        self.tmp_base_add_to(base + 2);
        self.compile_into(obj, base + 1)?;
        let key = self.str_const(&name);
        self.emit(Op::SelfGet, base, base + 1, key);
        let last_multi = args.last().map(|id| is_multi(self.ast, *id)).unwrap_or(false);
        let mut count = 1u32;
        for (i, arg) in args.iter().enumerate() {
            let slot = self.alloc_tmp();
            if i + 1 == args.len() && last_multi {
                self.compile_multi(*arg, slot)?;
                self.emit(Op::Call, 0, base, 255);
                self.emit_aux(if target.is_some() { 1 } else { 0 });
                if let Some(target) = target {
                    if target != base {
                        self.emit(Op::Move, target, base, 0);
                    }
                }
                self.release(base);
                return Ok(());
            }
            self.compile_into(*arg, slot)?;
            count += 1;
        }
        self.emit(Op::Call, 0, base, count);
        self.emit_aux(if target.is_some() { 1 } else { 0 });
        if let Some(target) = target {
            if target != base {
                self.emit(Op::Move, target, base, 0);
            }
        }
        self.release(base);
        Ok(())
    }

    fn compile_multi(&mut self, id: NodeId, slot: u32) -> CResult<()> {
        match self.ast.get(id).clone() {
            Node::Vararg => {
                self.emit(Op::GetVararg, slot, 255, 0);
                Ok(())
            }
            Node::Call { callee, args } => {
                let base = self.tmp_base();
                // Callee and arguments live at `slot..` so the results land
                // exactly where the caller expects them.
                self.compile_multi_call_layout(callee, args, slot)?;
                self.release(base);
                Ok(())
            }
            Node::MethodCall { obj, name, args } => {
                let base = self.tmp_base();
                let window = slot;
                let outer = self.tmp_base();
                self.state().tmp_base = window + 2;
                let object = window + 1;
                self.compile_into(obj, object)?;
                let key = self.str_const(&name);
                self.emit(Op::SelfGet, window, object, key);
                let mut count = 1u32;
                for arg in &args {
                    let arg_slot = self.alloc_tmp();
                    self.compile_into(*arg, arg_slot)?;
                    count += 1;
                }
                self.emit(Op::CallMulti, 0, window, count);
                self.emit_aux(255);
                self.state().tmp_base = outer;
                self.release(base);
                Ok(())
            }
            _ => self.compile_into(id, slot),
        }
    }

    fn compile_multi_call_layout(
        &mut self,
        callee: NodeId,
        args: Vec<NodeId>,
        slot: u32,
    ) -> CResult<()> {
        // The window is `slot, slot+1, ...`; force the temp allocator back to
        // the window base so arguments land in consecutive registers.
        let outer = self.tmp_base();
        self.state().tmp_base = slot + 1;
        self.compile_into(callee, slot)?;
        let mut count = 0u32;
        let last_multi = args.last().map(|id| is_multi(self.ast, *id)).unwrap_or(false);
        for (i, arg) in args.iter().enumerate() {
            let arg_slot = self.alloc_tmp();
            if i + 1 == args.len() && last_multi {
                self.compile_multi(*arg, arg_slot)?;
                // `compile_multi` leaves `top` just past the produced values, so
                // the call reads its arguments up to `top` (C = 255) instead of
                // a compile-time count that cannot know how many they are.
                self.emit(Op::CallMulti, 0, slot, 255);
                self.emit_aux(255);
                self.state().tmp_base = outer;
                return Ok(());
            }
            self.compile_into(*arg, arg_slot)?;
            count += 1;
        }
        self.emit(Op::Call, slot, slot, count);
        self.emit_aux(255);
        self.state().tmp_base = outer;
        Ok(())
    }

    /// Reserve register space for values the VM writes at run time.
    fn ensure_regs(&mut self, upto: u32) {
        let state = self.state();
        if state.proto.nregs < upto {
            state.proto.nregs = upto;
        }
    }

    fn tmp_base_add_to(&mut self, value: u32) {
        let state = self.state();
        if state.tmp_base < value {
            state.tmp_base = value;
        }
        if state.proto.nregs < state.tmp_base {
            state.proto.nregs = state.tmp_base;
        }
    }
}

#[derive(Clone)]
enum Prepared {
    Local(u32),
    Upvalue(u32),
    Global(Str),
    Field { object: u32, key: u32 },
}

fn binop_opcode(op: BinOp) -> Op {
    match op {
        BinOp::Add => Op::Add,
        BinOp::Sub => Op::Sub,
        BinOp::Mul => Op::Mul,
        BinOp::Div => Op::Div,
        BinOp::IDiv => Op::IDiv,
        BinOp::Mod => Op::Mod,
        BinOp::Pow => Op::Pow,
        BinOp::Concat => Op::Concat,
        BinOp::Eq => Op::Eq,
        BinOp::Ne => Op::Ne,
        BinOp::Lt => Op::Lt,
        BinOp::Le => Op::Le,
        BinOp::Gt => Op::Gt,
        BinOp::Ge => Op::Ge,
        BinOp::And => Op::And,
        BinOp::Or => Op::Or,
    }
}

fn const_eq(a: &Const, b: &Const) -> bool {
    match (a, b) {
        (Const::Nil, Const::Nil) => true,
        (Const::Bool(x), Const::Bool(y)) => x == y,
        (Const::Num(x), Const::Num(y)) => x.to_bits() == y.to_bits(),
        (Const::Str(x), Const::Str(y)) => x.as_bytes() == y.as_bytes(),
        _ => false,
    }
}

fn is_multi(ast: &Ast, id: NodeId) -> bool {
    matches!(
        ast.get(id),
        Node::Call { .. } | Node::MethodCall { .. } | Node::Vararg
    )
}

fn target_name(ast: &Ast, target: NodeId) -> Option<Str> {
    match ast.get(target) {
        Node::Name { name } => Some(name.clone()),
        Node::Field { name, .. } => Some(name.clone()),
        _ => None,
    }
}

fn vec_placeholder() -> Vec<Proto> {
    Vec::new()
}

fn err(message: &str) -> CompileError {
    CompileError {
        message: String::from(message),
    }
}

/// Convenience entry point used by the API.
pub fn compile(ast: &Ast, chunk: NodeId) -> CResult<Program> {
    Compiler::compile(ast, chunk)
}
