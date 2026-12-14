//! The register interpreter.
//!
//! This is the *verification* VM: it executes the bytecode the compiler
//! produced so the obfuscator can prove that an image still behaves like the
//! original script before the image is shipped.
//!
//! Design notes
//! ------------
//! * One `Vec<Option<Value>>` register file per frame; slots are pre-sized.
//! * `Call` writes its results back into the caller's registers
//!   (`R[B..B+n]`), `CallMulti` supports the variable-arity case
//!   (`f(g())`, `return f()`).
//! * Upvalues are shared `Rc<RefCell<Value>>` cells: `GetUpval`/`SetUpval`
//!   read and write through the cell, so closures see the same variable.
//! * Errors are `Value`s, exactly like Luau's `error()`.

use crate::vm::bc::{decode, Const, Op, Proto};
use crate::vm::ops;
use crate::vm::stdlib;
use crate::vm::value::{Cell, Closure, Table, TableRef, Value};
use std::format;
use std::rc::Rc;
use std::string::String;
use std::vec::Vec;

pub type VmResult<T> = Result<T, Value>;

impl Frame {
    /// Writes a register and mirrors the value into any open upvalue cell so
    /// captured locals behave exactly like Lua's closed values.
    fn set_reg(&mut self, index: u32, value: Value) {
        let slot = index as usize;
        if slot >= self.regs.len() {
            self.regs.resize(slot + 1, None);
        }
        self.regs[slot] = Some(value.clone());
        for (open, cell) in &self.open {
            if *open == index {
                *cell.borrow_mut() = value.clone();
            }
        }
    }
}

/// Jump offsets are split across the `B` and `C` bytes and are relative to the
/// jumping instruction; `pc` has already advanced past it.
fn jump_target(pc: usize, b: u32, c: u32) -> usize {
    let packed = (b | (c << 8)) as u16;
    let offset = packed as i16 as i64;
    ((pc - 1) as i64 + offset) as usize
}

/// Trace helper: compiled out unless `release-trace` is enabled.
#[cfg(feature = "trace")]
macro_rules! trace {
    ($($arg:tt)*) => {
        if std::env::var("QC_TRACE").is_ok() {
            std::eprintln!($($arg)*);
        }
    };
}
#[cfg(not(feature = "trace"))]
macro_rules! trace {
    ($($arg:tt)*) => {};
}

pub struct Frame {
    proto: Rc<Proto>,
    upvals: Vec<Cell>,
    regs: Vec<Option<Value>>,
    pc: usize,
    varargs: Vec<Value>,
    open: Vec<(u32, Cell)>,
    /// Dynamic top of the register window (multi-value calls/varargs).
    top: usize,
}

pub struct Vm {
    pub globals: TableRef,
    /// All protos of the running program (closures reference them by index).
    pub protos: Vec<Rc<Proto>>,
    pub output: Vec<String>,
    pub instr_count: u64,
    pub max_instr: u64,
    depth: usize,
    rng_state: u64,
}

const MAX_DEPTH: usize = 190;

impl Vm {
    pub fn new() -> Vm {
        let globals = Rc::new(std::cell::RefCell::new(Table::new()));
        let mut vm = Vm {
            globals,
            protos: Vec::new(),
            output: Vec::new(),
            instr_count: 0,
            max_instr: 200_000_000,
            depth: 0,
            rng_state: 0x1234_5678_9abc_def0,
        };
        stdlib::install(&mut vm);
        vm
    }

    /// Run a program's entry function.
    pub fn run(&mut self, program: &crate::vm::bc::Program) -> VmResult<Vec<Value>> {
        self.protos = program.protos.iter().map(|p| Rc::new(clone_proto(p))).collect();
        let entry = self.protos[program.entry as usize].clone();
        self.call_proto(entry, Vec::new(), Vec::new(), -1, 0)
    }

    /// Public call helper (also used by native functions calling back).
    pub fn call(&mut self, callee: &Value, args: Vec<Value>, want: i32) -> VmResult<Vec<Value>> {
        self.call_value(callee, args, want, 0)
    }

    fn call_value(&mut self, callee: &Value, args: Vec<Value>, want: i32, line: u32) -> VmResult<Vec<Value>> {
        match callee {
            Value::Func(closure) => {
                let proto = closure.proto.clone();
                self.call_proto(proto, closure.upvals.clone(), args, want, line)
            }
            Value::Native(id) => stdlib::call_native(self, *id, args),
            Value::NativeBound(f) => {
                let mut all = f.locals.clone();
                all.extend(args);
                stdlib::call_native(self, f.id, all)
            }
            other => Err(Value::bytes(
                format!("attempt to call a {} value", other.type_name()).as_bytes(),
            )),
        }
    }

    fn call_proto(
        &mut self,
        proto: Rc<Proto>,
        upvals: Vec<Cell>,
        args: Vec<Value>,
        want: i32,
        line: u32,
    ) -> VmResult<Vec<Value>> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.depth -= 1;
            return Err(Value::str("stack overflow"));
        }
        let mut regs: Vec<Option<Value>> = std::vec![None; proto.nregs as usize];
        // Top-relative instructions are bounded by `cap` (equals `nregs`
        // unless the flattener hid registers above it).
        let frame_top = proto.cap.min(proto.nregs) as usize;
        let mut arg_index = 0usize;
        for slot in 0..proto.nparams as usize {
            if arg_index < args.len() {
                regs[slot] = Some(args[arg_index].clone());
                arg_index += 1;
            }
        }
        let mut varargs = Vec::new();
        if proto.vararg {
            while arg_index < args.len() {
                varargs.push(args[arg_index].clone());
                arg_index += 1;
            }
        }
        let top = frame_top;
        let mut frame = Frame {
            proto,
            upvals,
            regs,
            pc: 0,
            varargs,
            open: Vec::new(),
            top,
        };
        let result = self.execute(&mut frame);
        self.depth -= 1;
        match result {
            Ok(values) => {
                let _ = line;
                if want >= 0 {
                    let mut out = values;
                    out.resize(want as usize, Value::Nil);
                    Ok(out)
                } else {
                    Ok(values)
                }
            }
            Err(err) => Err(err),
        }
    }

    fn execute(&mut self, frame: &mut Frame) -> VmResult<Vec<Value>> {
        let frame_top = frame.proto.cap.min(frame.proto.nregs) as usize;
        loop {
            if frame.pc >= frame.proto.code.len() {
                return Ok(Vec::new());
            }
            let inst = frame.proto.code[frame.pc];
            frame.pc += 1;
            self.instr_count += 1;
            if self.instr_count > self.max_instr {
                return Err(Value::str("instruction budget exceeded"));
            }
            let (opcode, a, b, c) = decode(inst);
            trace!("  pc={} opcode={} a={} b={} c={}", frame.pc - 1, opcode, a, b, c);
            let op = match Op::from_u8(opcode) {
                Some(op) => op,
                None => return Err(Value::str("corrupt bytecodeXYZ")),
            };
            let reg = |index: u32| frame.regs[index as usize].clone().unwrap_or(Value::Nil);
            trace!("  pc={} {:?} a={} b={} c={}", frame.pc - 1, op, a, b, c);
            match op {
                Op::LoadConst => {
                    frame.top = frame_top;
                    frame.set_reg(a, frame.proto.consts[b as usize].to_value());
                }
                Op::LoadNil => {
                    trace!("    nil slot {}", a);
                    frame.set_reg(a, Value::Nil);
                }
                Op::LoadBool => frame.set_reg(a, Value::Bool(b != 0)),
                Op::Move => {
                    frame.top = frame_top;
                    let value = reg(b);
                    frame.set_reg(a, value.clone());
                    trace!("    move {} <- {} = {}", a, b, value.type_name());
                }
                Op::GetGlobal => {
                    frame.top = frame_top;
                    let key = frame.proto.consts[b as usize].to_value();
                    let value = self.index_global(&key)?;
                    frame.set_reg(a, value);
                }
                Op::SetGlobal => {
                    let key = frame.proto.consts[b as usize].to_value();
                    let value = reg(a);
                    self.set_global(&key, value)?;
                }
                Op::GetUpval => {
                    frame.top = frame_top;
                    let cell = frame.upvals[b as usize].clone();
                    let value = cell.borrow().clone();
                    frame.set_reg(a, value);
                }
                Op::SetUpval => {
                    let value = reg(a);
                    let cell = frame.upvals[b as usize].clone();
                    *cell.borrow_mut() = value;
                }
                Op::GetIndex | Op::GetCons => {
                    frame.top = frame_top;
                    let target = reg(b);
                    let key = if op == Op::GetCons {
                        frame.proto.consts[c as usize].to_value()
                    } else {
                        reg(c)
                    };
                    let value = self.index(&target, &key, 0)?;
                    frame.set_reg(a, value);
                }
                Op::SetIndex | Op::SetCons => {
                    frame.top = frame_top;
                    let target = reg(b);
                    let key = if op == Op::SetCons {
                        frame.proto.consts[c as usize].to_value()
                    } else {
                        reg(c)
                    };
                    let value = reg(a);
                    self.assign(&target, key, value, 0)?;
                }
                Op::NewTable => {
                    frame.top = frame_top;
                    let mut table = Table::new();
                    table.array.reserve(b as usize);
                    frame.set_reg(a, Value::Table(Rc::new(std::cell::RefCell::new(table))));
                }
                Op::SetList => {
                    // Appends R[B..B+C) to the array part of R[A] at offset aux.
                    let aux = frame.proto.code.get(frame.pc).copied().unwrap_or(0) as usize;
                    frame.pc += 1;
                    let target = reg(a);
                    // `C == 255` appends every value from B up to the dynamic top
                    // (the `{f()}` case).
                    let count = if c == 255 {
                        frame.top.saturating_sub(b as usize)
                    } else {
                        c as usize
                    };
                    if let Value::Table(table) = &target {
                        let mut table = table.borrow_mut();
                        for i in 0..count {
                            let value = frame.regs[b as usize + i].clone().unwrap_or(Value::Nil);
                            let index = aux + i + 1;
                            if index <= table.array.len() {
                                table.array[index - 1] = value;
                            } else {
                                table.array.push(value);
                            }
                        }
                    }
                }
                Op::Call | Op::CallMulti => {
                    let aux = frame.proto.code.get(frame.pc).copied().unwrap_or(0) as i32;
                    frame.pc += 1;
                    let callee = reg(b);
                    trace!("    callee = {}", callee.type_name());
                    let arg_end = if c == 255 {
                        frame.top.max(b as usize + 1)
                    } else {
                        (b as usize + 1 + c as usize).min(frame.regs.len())
                    };
                    let mut args = Vec::with_capacity(arg_end.saturating_sub(b as usize + 1));
                    for index in (b as usize + 1)..arg_end {
                        args.push(frame.regs[index].clone().unwrap_or(Value::Nil));
                    }
                    trace!("    args = {:?}", args.iter().map(|v| v.type_name()).collect::<Vec<_>>());
                    let want = if op == Op::CallMulti || aux == 255 { -1 } else { aux };
                    let results = self.call_value(&callee, args, want, a)?;
                    // A callee may have written through an open upvalue; those
                    // writes live in the cell, so refresh the caller's registers.
                    self.sync_open_cells(frame);
                    let base = b as usize;
                    if op == Op::CallMulti || c == 255 {
                        if frame.regs.len() < base + results.len() {
                            frame.regs.resize(base + results.len(), None);
                        }
                        for (i, value) in results.iter().enumerate() {
                            frame.set_reg((base + i) as u32, value.clone());
                        }
                        frame.top = base + results.len();
                    } else if aux == 255 {
                        // Multi-result call ("all results"): grow the window.
                        if frame.regs.len() < base + results.len() {
                            frame.regs.resize(base + results.len(), None);
                        }
                        for (i, value) in results.iter().enumerate() {
                            frame.set_reg((base + i) as u32, value.clone());
                        }
                        frame.top = base + results.len();
                    } else {
                        for i in 0..aux as usize {
                            if base + i < frame.regs.len() {
                                frame.set_reg((base + i) as u32, results.get(i).cloned().unwrap_or(Value::Nil));
                            }
                        }
                        frame.top = base + (aux as usize).max(1);
                    }
                }
                Op::Return => {
                    let n = if b == 255 {
                        (frame.top.max(a as usize) - a as usize) as u32
                    } else {
                        b
                    };
                    let mut values = Vec::with_capacity(n as usize);
                    for i in 0..n as usize {
                        values.push(frame.regs[a as usize + i].clone().unwrap_or(Value::Nil));
                    }
                    self.close_upvals(frame, 0);
                    return Ok(values);
                }
                Op::ReturnOne => {
                    let value = reg(a);
                    self.close_upvals(frame, 0);
                    return Ok(std::vec![value]);
                }
                Op::Jump => frame.pc = jump_target(frame.pc, b, c),
                Op::JumpIfFalse => {
                    if !reg(a).truthy() {
                        frame.pc = jump_target(frame.pc, b, c);
                    }
                }
                Op::JumpIfTrue => {
                    if reg(a).truthy() {
                        frame.pc = jump_target(frame.pc, b, c);
                    }
                }
                Op::Add | Op::Sub | Op::Mul | Op::Div | Op::IDiv | Op::Mod | Op::Pow => {
                    frame.top = frame_top;
                    let value = self.arith(op, &reg(b), &reg(c))?;
                    frame.set_reg(a, value);
                }
                Op::Concat => {
                    frame.top = frame_top;
                    let value = self.concat(&reg(b), &reg(c))?;
                    frame.set_reg(a, value);
                }
                Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                    frame.top = frame_top;
                    let value = self.compare(op, &reg(b), &reg(c))?;
                    frame.set_reg(a, Value::Bool(value));
                }
                Op::Not => {
                    frame.top = frame_top;
                    frame.set_reg(a, Value::Bool(!reg(b).truthy()));
                }
                Op::Neg => {
                    frame.top = frame_top;
                    let value = reg(b);
                    match self.to_number(&value) {
                        Some(n) => frame.set_reg(a, Value::Num(-n)),
                        None => {
                            if let Some(result) = self.bin_meta("__unm", &value, &value)? {
                                frame.set_reg(a, result);
                            } else {
                                return Err(self.type_error(&value, "perform arithmetic on"));
                            }
                        }
                    }
                }
                Op::Len => {
                    frame.top = frame_top;
                    let value = reg(b);
                    let result = match &value {
                        Value::Str(s) => Value::Num(s.len() as f64),
                        Value::Table(table) => match self.table_meta(table, "__len")? {
                            Some(result) => result,
                            None => Value::Num(table.borrow().length() as f64),
                        },
                        other => return Err(self.type_error(other, "get length of")),
                    };
                    frame.set_reg(a, result);
                }
                Op::NewClosure => {
                    frame.top = frame_top;
                    let child = frame.proto.code.get(frame.pc).copied().unwrap_or(0) as usize;
                    frame.pc += 1;
                    let child_proto = self.protos[child].clone();
                    let mut upvals = Vec::new();
                    for desc in &child_proto.upvals {
                        if desc.in_stack {
                            upvals.push(self.find_upval(frame, desc.index));
                        } else {
                            upvals.push(frame.upvals[desc.index as usize].clone());
                        }
                    }
                    let name = child_proto.name.clone();
                    let closure = Rc::new(Closure {
                        proto: child_proto,
                        upvals,
                        name,
                    });
                    frame.set_reg(a, Value::Func(closure));
                }
                Op::Closure => {
                    frame.top = frame_top;
                    // Proto references are absolute program indices.
                    trace!("    closure children={:?} b={}", frame.proto.protos, b);
                    let child = frame.proto.protos[b as usize] as usize;
                    let child_proto = self.protos[child].clone();
                    let mut upvals = Vec::new();
                    for desc in &child_proto.upvals {
                        if desc.in_stack {
                            let cell = self.find_upval(frame, desc.index);
                            upvals.push(cell);
                        } else {
                            upvals.push(frame.upvals[desc.index as usize].clone());
                        }
                    }
                    trace!("    closure slot={} child={}", a, child);
                    let name = child_proto.name.clone();
                    let closure = Rc::new(Closure {
                        proto: child_proto,
                        upvals,
                        name,
                    });
                    frame.set_reg(a, Value::Func(closure));
                }
                Op::Close => {
                    trace!("    close {}", a);
                    self.close_upvals(frame, a as usize);
                }
                Op::GetVararg => {
                    // A = write base, B = count (0xff => all), C = offset
                    let count = if b == 255 {
                        frame.varargs.len().saturating_sub(c as usize)
                    } else {
                        b as usize
                    };
                    let base = a as usize;
                    if frame.regs.len() < base + count {
                        frame.regs.resize(base + count, None);
                    }
                    for i in 0..count {
                        frame.set_reg(
                            (base + i) as u32,
                            frame.varargs.get(c as usize + i).cloned().unwrap_or(Value::Nil),
                        );
                    }
                    if b == 255 {
                        frame.top = base + count;
                    }
                }
                Op::And | Op::Or => {
                    frame.top = frame_top;
                    let left = reg(b);
                    let value = if op == Op::And {
                        if left.truthy() { reg(c) } else { left }
                    } else if left.truthy() { left } else { reg(c) };
                    frame.set_reg(a, value);
                }
                Op::Select => {
                    let value = if reg(b).truthy() { reg(c) } else { reg(a) };
                    frame.set_reg(a, value);
                }
                Op::SelfGet => {
                    frame.top = frame_top;
                    let object = reg(b);
                    let key = frame.proto.consts[c as usize].to_value();
                    let method = self.index(&object, &key, 0)?;
                    frame.set_reg(a, method);
                    if (a as usize + 1) < frame.regs.len() {
                        frame.set_reg(a + 1, object);
                    }
                }
                Op::Nop => {}
                Op::ForPrep | Op::ForLoop | Op::ForLoopNumeric | Op::VarargPrepare => {
                    return Err(Value::str("unsupported opcode in image"));
                }
            }
        }
    }

    /// Cells are authoritative for open slots: refresh registers from them.
    fn sync_open_cells(&mut self, frame: &mut Frame) {
        for (slot, cell) in &frame.open {
            let value = cell.borrow().clone();
            frame.regs[*slot as usize] = Some(value);
        }
    }

    fn find_upval(&mut self, frame: &mut Frame, index: u32) -> Cell {
        for (slot, cell) in &frame.open {
            if *slot == index {
                return cell.clone();
            }
        }
        let cell = Rc::new(std::cell::RefCell::new(
            frame.regs[index as usize].clone().unwrap_or(Value::Nil),
        ));
        frame.open.push((index, cell.clone()));
        cell
    }

    fn close_upvals(&mut self, frame: &mut Frame, from: usize) {
        for (slot, cell) in &frame.open {
            if *slot as usize >= from {
                *cell.borrow_mut() = frame.regs[*slot as usize].clone().unwrap_or(Value::Nil);
            }
        }
        frame.open.retain(|(slot, _)| (*slot as usize) < from);
    }

    // ------------------------------------------------------------- helpers
    fn type_error(&self, value: &Value, action: &str) -> Value {
        Value::bytes(format!("attempt to {} a {} value", action, value.type_name()).as_bytes())
    }

    pub fn to_number(&self, value: &Value) -> Option<f64> {
        ops::to_number(value)
    }

    pub fn tostring(&mut self, value: &Value) -> VmResult<Value> {
        match value {
            Value::Str(_) => return Ok(value.clone()),
            Value::Num(n) => return Ok(Value::bytes(&ops::num_to_bytes(*n))),
            Value::Nil => return Ok(Value::str("nil")),
            Value::Bool(b) => return Ok(Value::str(if *b { "true" } else { "false" })),
            _ => {}
        }
        if let Some(meta) = self.get_metatable(value) {
            let handler = meta.borrow().raw_get(&Value::str("__tostring"));
            if !matches!(handler, Value::Nil) {
                let mut results = self.call(&handler, std::vec![value.clone()], 1)?;
                return Ok(results.pop().unwrap_or(Value::Nil));
            }
        }
        Ok(Value::bytes(format!("{}: 0x{:08x}", value.type_name(), self.identity(value)).as_bytes()))
    }

    fn identity(&self, value: &Value) -> u32 {
        match value {
            Value::Table(t) => Rc::as_ptr(t) as *const u8 as usize as u32,
            Value::Func(f) => Rc::as_ptr(f) as *const u8 as usize as u32,
            Value::Native(id) => *id,
            Value::UserData(id) => *id,
            _ => 0,
        }
    }

    pub fn get_metatable(&self, value: &Value) -> Option<TableRef> {
        match value {
            Value::Table(t) => t.borrow().meta.clone(),
            _ => None,
        }
    }

    fn table_meta(&mut self, table: &TableRef, name: &str) -> VmResult<Option<Value>> {
        let meta = table.borrow().meta.clone();
        let Some(meta) = meta else { return Ok(None) };
        let handler = meta.borrow().raw_get(&Value::str(name));
        if matches!(handler, Value::Nil) {
            return Ok(None);
        }
        if matches!(
            handler,
            Value::Func(_) | Value::Native(_) | Value::NativeBound(_)
        ) {
            let mut results = self.call(&handler, std::vec![Value::Table(table.clone())], 1)?;
            return Ok(results.pop());
        }
        Ok(Some(handler))
    }

    pub fn index(&mut self, target: &Value, key: &Value, depth: usize) -> VmResult<Value> {
        if depth > 100 {
            return Err(Value::str("'__index' chain too long; possible loop"));
        }
        match target {
            Value::Table(table) => {
                let value = table.borrow().raw_get(key);
                if !matches!(value, Value::Nil) {
                    return Ok(value);
                }
                let meta = table.borrow().meta.clone();
                let Some(meta) = meta else { return Ok(Value::Nil) };
                let handler = meta.borrow().raw_get(&Value::str("__index"));
                match handler {
                    Value::Nil => Ok(Value::Nil),
                    Value::Table(t) => self.index(&Value::Table(t), key, depth + 1),
                    Value::Func(_) | Value::Native(_) | Value::NativeBound(_) => {
                        let mut results = self.call(&handler, std::vec![target.clone(), key.clone()], 1)?;
                        Ok(results.pop().unwrap_or(Value::Nil))
                    }
                    _ => Ok(Value::Nil),
                }
            }
            Value::Str(s) => {
                let library = self.string_library();
                let value = library.borrow().raw_get(key);
                if !matches!(value, Value::Nil) {
                    return Ok(value);
                }
                let _ = s;
                Err(Value::bytes(
                    format!("attempt to index string with '{}'", describe_key(key)).as_bytes(),
                ))
            }
            _ => {
                if let Some(meta) = self.get_metatable(target) {
                    let handler = meta.borrow().raw_get(&Value::str("__index"));
                    if !matches!(handler, Value::Nil) {
                        return self.index(&handler, key, depth + 1);
                    }
                }
                Err(Value::bytes(
                    format!("attempt to index {} with '{}'", target.type_name(), describe_key(key)).as_bytes(),
                ))
            }
        }
    }

    pub fn assign(&mut self, target: &Value, key: Value, value: Value, depth: usize) -> VmResult<()> {
        if depth > 100 {
            return Err(Value::str("'__newindex' chain too long; possible loop"));
        }
        let Value::Table(table) = target else {
            return Err(Value::bytes(
                format!("attempt to index {} with '{}'", target.type_name(), describe_key(&key)).as_bytes(),
            ));
        };
        let existing = table.borrow().raw_get(&key);
        if matches!(existing, Value::Nil) {
            let meta = table.borrow().meta.clone();
            if let Some(meta) = meta {
                let handler = meta.borrow().raw_get(&Value::str("__newindex"));
                match handler {
                    Value::Nil => {}
                    Value::Table(t) => return self.assign(&Value::Table(t), key, value, depth + 1),
                    _ => {
                        self.call(&handler, std::vec![target.clone(), key, value], 0)?;
                        return Ok(());
                    }
                }
            }
        }
        table.borrow_mut().raw_set(key, value);
        Ok(())
    }

    /// Call whose results are discarded (statement position).
    pub fn call_statement(&mut self, callee: &Value, args: Vec<Value>) -> VmResult<()> {
        self.call(callee, args, 0)?;
        Ok(())
    }

    fn index_global(&mut self, key: &Value) -> VmResult<Value> {
        let target = Value::Table(self.globals.clone());
        self.index(&target, key, 0)
    }

    fn set_global(&mut self, key: &Value, value: Value) -> VmResult<()> {
        let target = Value::Table(self.globals.clone());
        self.assign(&target, key.clone(), value, 0)
    }

    fn bin_meta(&mut self, name: &str, left: &Value, right: &Value) -> VmResult<Option<Value>> {
        let meta = self.get_metatable(left).or_else(|| self.get_metatable(right));
        let Some(meta) = meta else { return Ok(None) };
        let handler = meta.borrow().raw_get(&Value::str(name));
        if matches!(handler, Value::Nil) {
            return Ok(None);
        }
        let mut results = self.call(&handler, std::vec![left.clone(), right.clone()], 1)?;
        Ok(results.pop())
    }

    pub fn arith(&mut self, op: Op, left: &Value, right: &Value) -> VmResult<Value> {
        if let (Some(a), Some(b)) = (ops::to_number(left), ops::to_number(right)) {
            let value = match op {
                Op::Add => a + b,
                Op::Sub => a - b,
                Op::Mul => a * b,
                Op::Div => a / b,
                Op::IDiv => ops::lua_idiv(a, b),
                Op::Mod => ops::lua_mod(a, b),
                Op::Pow => ops::lua_pow(a, b),
                _ => unreachable!(),
            };
            return Ok(Value::Num(value));
        }
        let name = match op {
            Op::Add => "__add",
            Op::Sub => "__sub",
            Op::Mul => "__mul",
            Op::Div => "__div",
            Op::IDiv => "__idiv",
            Op::Mod => "__mod",
            Op::Pow => "__pow",
            _ => unreachable!(),
        };
        if let Some(result) = self.bin_meta(name, left, right)? {
            return Ok(result);
        }
        // Luau reports both operand types: `attempt to perform arithmetic
        // (add) on number and table`.
        let symbol = match op {
            Op::Add => "add",
            Op::Sub => "sub",
            Op::Mul => "mul",
            Op::Div => "div",
            Op::IDiv => "idiv",
            Op::Mod => "mod",
            Op::Pow => "pow",
            _ => "arith",
        };
        Err(Value::bytes(
            format!(
                "attempt to perform arithmetic ({}) on {} and {}",
                symbol,
                left.type_name(),
                right.type_name()
            )
            .as_bytes(),
        ))
    }

    pub fn concat(&mut self, left: &Value, right: &Value) -> VmResult<Value> {
        let left_part = ops::to_concat_bytes(left);
        let right_part = ops::to_concat_bytes(right);
        if let (Some(mut a), Some(b)) = (left_part, right_part) {
            a.extend_from_slice(&b);
            return Ok(Value::bytes(&a));
        }
        if let Some(result) = self.bin_meta("__concat", left, right)? {
            return Ok(result);
        }
        Err(Value::bytes(
            format!("attempt to concatenate {} with {}", left.type_name(), right.type_name()).as_bytes(),
        ))
    }

    pub fn compare(&mut self, op: Op, left: &Value, right: &Value) -> VmResult<bool> {
        match op {
            Op::Eq => {
                if self.raw_equal(left, right) {
                    return Ok(true);
                }
                if let (Value::Table(_), Value::Table(_)) = (left, right) {
                    if let Some(result) = self.bin_meta("__eq", left, right)? {
                        return Ok(result.truthy());
                    }
                }
                return Ok(false);
            }
            Op::Ne => {
                if self.raw_equal(left, right) {
                    return Ok(false);
                }
                if let (Value::Table(_), Value::Table(_)) = (left, right) {
                    if let Some(result) = self.bin_meta("__eq", left, right)? {
                        return Ok(!result.truthy());
                    }
                }
                return Ok(true);
            }
            _ => {}
        }
        if let (Some(a), Some(b)) = (ops::to_number(left), ops::to_number(right)) {
            return Ok(match op {
                Op::Lt => a < b,
                Op::Le => a <= b,
                Op::Gt => a > b,
                Op::Ge => a >= b,
                _ => unreachable!(),
            });
        }
        if let (Value::Str(a), Value::Str(b)) = (left, right) {
            let ord = ops::compare_str(a.as_bytes(), b.as_bytes());
            return Ok(match op {
                Op::Lt => ord == core::cmp::Ordering::Less,
                Op::Le => ord != core::cmp::Ordering::Greater,
                Op::Gt => ord == core::cmp::Ordering::Greater,
                Op::Ge => ord != core::cmp::Ordering::Less,
                _ => unreachable!(),
            });
        }
        let meta = self.get_metatable(left).or_else(|| self.get_metatable(right));
        if let Some(meta) = meta {
            let inverted = matches!(op, Op::Gt | Op::Ge);
            let name = if matches!(op, Op::Lt | Op::Gt) { "__lt" } else { "__le" };
            let handler = meta.borrow().raw_get(&Value::str(name));
            if !matches!(handler, Value::Nil) {
                let (a, b) = if inverted {
                    (right.clone(), left.clone())
                } else {
                    (left.clone(), right.clone())
                };
                let results = self.call(&handler, std::vec![a, b], 1)?;
                return Ok(results.into_iter().next().map(|v| v.truthy()).unwrap_or(false));
            }
        }
        Err(Value::bytes(
            format!("attempt to compare {} with {}", left.type_name(), right.type_name()).as_bytes(),
        ))
    }

    pub fn raw_equal(&self, left: &Value, right: &Value) -> bool {
        match (left, right) {
            (Value::Nil, Value::Nil) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Num(a), Value::Num(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a.as_bytes() == b.as_bytes(),
            (Value::Table(a), Value::Table(b)) => Rc::ptr_eq(a, b),
            (Value::Func(a), Value::Func(b)) => Rc::ptr_eq(a, b),
            (Value::Native(a), Value::Native(b)) => a == b,
            (Value::NativeBound(a), Value::NativeBound(b)) => Rc::ptr_eq(a, b),
            (Value::UserData(a), Value::UserData(b)) => a == b,
            _ => false,
        }
    }

    pub fn string_library(&self) -> TableRef {
        match self.globals.borrow().raw_get(&Value::str("string")) {
            Value::Table(t) => t,
            _ => Rc::new(std::cell::RefCell::new(Table::new())),
        }
    }

    pub fn next_random(&mut self) -> u64 {
        let mut x = self.rng_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// Intern a constant for hosts that need to build constants on the fly.
    pub fn make_const(_constant: Const) -> Value {
        Value::Nil
    }
}

fn describe_key(key: &Value) -> String {
    match key {
        Value::Str(s) => s.to_display(),
        Value::Num(n) => crate::vm::value::number_to_string(*n),
        other => String::from(other.type_name()),
    }
}

pub fn clone_proto(proto: &Proto) -> Proto {
    Proto {
        name: proto.name.clone(),
        nparams: proto.nparams,
        vararg: proto.vararg,
        nregs: proto.nregs,
        cap: proto.cap,
        code: proto.code.clone(),
        consts: proto.consts.clone(),
        protos: proto.protos.clone(),
        upvals: proto.upvals.clone(),
        debug: proto.debug.clone(),
    }
}

#[allow(dead_code)]
fn _trace_marker() -> &'static str { "QUALCOM_TRACE_V2" }
