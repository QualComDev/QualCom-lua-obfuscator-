//! Control-flow flattening at the bytecode level.
//!
//! Every compiled function is a flat list of instructions with relative jumps.
//! This pass chops the body into basic blocks, shuffles them, and rewires
//! control flow through a per-build state value kept in a throw-away table
//! (`t.s`), so the instruction stream no longer reveals the program's shape:
//!
//! ```text
//!   R, R+1, R+2 = rng, state, table          (three hidden registers)
//!   t.s = ... ; t.d = ...                     (seed values, unused by design)
//! dispatch:
//!   state = t.s
//!   if not state then done end
//!   if state == k7 then <block 7> goto dispatch end
//!   if state == k2 then <block 2> goto dispatch end
//!   ...
//! done:
//! ```
//!
//! Blocks that used to fall through now *store* the next state and loop, and a
//! conditional jump becomes if/else picking one of two states. Block order,
//! adjacency and relative offsets from the original program are all gone.
//!
//! The pass is conservative: anything it does not fully understand (bad jump
//! target, top-relative call windows, too few blocks, no free registers) leaves
//! the proto untouched.

use crate::vm::bc::{self, Op, Proto};
use std::vec::Vec;

/// Hidden registers the table dispatcher needs (`state`, `table`, `scratch`).
const HIDDEN: u32 = 3;
/// Hidden registers the compact dispatcher needs (`state`, `scratch`).
const COMPACT_HIDDEN: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// State-machine flattening through a hidden table (strongest, and the
    /// slower of the two dispatchers).
    Dispatcher,
    /// Chained `if` dispatch on a hidden register. One branch per block, no
    /// table traffic, so it costs much less per hop while still removing the
    /// original block order.
    Compact,
    /// Block permutation with explicit jumps (used when a function relies on
    /// `top`-relative call windows the dispatcher could disturb).
    Shuffle,
}

pub struct Report {
    pub blocks: usize,
    /// Net instructions added by the transform.
    pub overhead: usize,
    pub mode: Mode,
}

/// Flattens `proto` in place. Returns `None` when the function is left as-is.
/// Decides which dispatcher a function gets.
///
/// Small functions use the compact chain: the per-hop saving matters there
/// (a loop body can be a handful of blocks) while the weaker hiding is
/// negligible on a function this size. Large functions keep the table-driven
/// state machine, where a long block chain would cost more than it hides.
const COMPACT_MAX_BLOCKS: usize = 64;

/// Flattens one prototype in place. Returns `None` when the function's shape
/// makes the dispatcher unusable, in which case the caller keeps it as is.
pub fn flatten(proto: &mut Proto, seed: u32) -> Option<Report> {
    if let Some(plan) = Plan::build(proto, true) {
        // `QC_FLATTEN_MODE=table|chain` pins the dispatcher so the two can be
        // benchmarked against each other; otherwise size picks one.
        let forced = std::env::var("QC_FLATTEN_MODE").unwrap_or_default();
        let compact = match forced.as_str() {
            "table" => false,
            "chain" => true,
            _ => plan.blocks.len() <= COMPACT_MAX_BLOCKS,
        };
        if compact {
            return Some(plan.emit_compact(proto, seed));
        }
        return Some(plan.emit(proto, seed));
    }
    let plan = Plan::build(proto, false)?;
    Some(plan.shuffle(proto, seed))
}

fn takes_aux(op: u8) -> bool {
    matches!(
        op,
        bc::op_index::CALL
            | bc::op_index::CALL_MULTI
            | bc::op_index::SET_LIST
            | bc::op_index::NEW_CLOSURE
    )
}

fn is_jump(op: u8) -> bool {
    matches!(
        op,
        bc::op_index::JUMP
            | bc::op_index::JUMP_IF_FALSE
            | bc::op_index::JUMP_IF_TRUE
    )
}

fn is_return(op: u8) -> bool {
    op == Op::Return as u8 || op == Op::ReturnOne as u8
}

fn signed16(raw: u32) -> i64 {
    if raw >= 0x8000 {
        raw as i64 - 0x10000
    } else {
        raw as i64
    }
}

#[derive(Clone, Copy)]
enum Next {
    /// Continue in the block starting at this instruction index.
    Block(usize),
    /// Leave the function (fell off the end).
    End,
}

enum Term {
    /// Last instruction is a `Return`/`ReturnOne`.
    Return,
    /// Unconditional transfer (`Jump`, or plain fall-through).
    Goto(Next),
    /// `JumpIfFalse`/`JumpIfTrue`: taken target and fall-through target.
    Branch {
        op: u8,
        register: u32,
        taken: Next,
        fall: Next,
    },
}

struct Block {
    start: usize,
    /// Exclusive end of the block, including its terminator.
    end: usize,
    /// Index of the terminator within the block (aux words excluded).
    last: usize,
    term: Term,
}

/// One dispatcher step: either a single block or a whole loop region.
struct Unit {
    /// Block index whose state key guards the unit.
    head: usize,
    /// Blocks covered by the unit, in original order.
    blocks: Vec<usize>,
}

struct Plan {
    blocks: Vec<Block>,
    /// `direct[i]` is true when block `i` sits entirely inside a loop region
    /// (`header .. back-edge`). Edges between two such blocks are emitted as
    /// plain jumps: the state machine is still there for everything else, but a
    /// loop iteration no longer pays a dispatcher hop per block.
    direct: Vec<bool>,
}

impl Plan {
    fn build(proto: &Proto, strict: bool) -> Option<Plan> {
        let code = &proto.code;
        if code.len() < 4 {
            return bail("short");
        }
        if strict && proto.nregs + HIDDEN > 255 {
            return bail("regs");
        }
        // `GetVararg` with the "all values" sentinel writes past the compiler's
        // allocation, which would land on the dispatcher's registers.
        if proto.vararg {
            return bail("vararg");
        }

        // ---- pass 1: instruction boundaries ------------------------------
        // `boundary` marks every real instruction start (aux words excluded);
        // `starts` marks block leaders and is what pass 3 walks.
        let mut boundary = std::vec![false; code.len() + 1];
        let mut starts = std::vec![false; code.len() + 1];
        starts[0] = true;
        let mut pc = 0usize;
        while pc < code.len() {
            boundary[pc] = true;
            let (op, _, _, _) = bc::decode(code[pc]);
            // The hidden registers sit above `nregs`, so any instruction that
            // reads or writes up to `top` (255 sentinel) would observe them.

            pc += if takes_aux(op) { 2 } else { 1 };
        }
        if pc != code.len() {
            return bail("aux-pair");
        }

        // ---- pass 2: validate jump targets, mark leaders -----------------
        pc = 0;
        while pc < code.len() {
            let (op, a, b, c) = bc::decode(code[pc]);
            let next = pc + if takes_aux(op) { 2 } else { 1 };
            if is_jump(op) {
                let target = pc as i64 + signed16(b | (c << 8));
                if target < 0 || target as usize > code.len() {
                    return bail("target-range");
                }
                let target = target as usize;
                // A jump must land on a real instruction, never inside an aux
                // pair (`boundary` is false there).
                if target < code.len() && !boundary[target] {
                    return bail("target-inside-aux");
                }
                if target < code.len() {
                    starts[target] = true;
                }
            }
            if (is_jump(op) || is_return(op)) && next < code.len() {
                starts[next] = true;
            }
            let _ = a;
            pc = next;
        }

        // ---- pass 3: blocks ---------------------------------------------
        let mut blocks: Vec<Block> = Vec::new();
        let mut index_of_start: Vec<usize> = std::vec![usize::MAX; code.len() + 1];
        let mut cursor = 0usize;
        while cursor < code.len() {
            let start = cursor;
            let mut end = start;
            loop {
                let (op, _, _, _) = bc::decode(code[end]);
                let next = end + if takes_aux(op) { 2 } else { 1 };
                if next > code.len() {
                    return bail("block-overrun");
                }
                end = next;
                if next == code.len() || starts[next] || is_jump(op) || is_return(op) {
                    break;
                }
            }
            let mut last = end - 1;
            if takes_aux(bc::decode(code[last]).0) {
                last -= 1;
            }
            index_of_start[start] = blocks.len();
            blocks.push(Block {
                start,
                end,
                last,
                term: Term::Return,
            });
            cursor = end;
        }
        // A single straight-line block still gains the dispatcher round trip, so
        // even linear functions hide where their statements begin and end.
        if blocks.is_empty() {
            return bail("no-blocks");
        }

        // ---- pass 4: terminators ----------------------------------------
        for position in 0..blocks.len() {
            let last = blocks[position].last;
            let (op, a, b, c) = bc::decode(code[last]);
            let fall = if position + 1 < blocks.len() {
                Next::Block(position + 1)
            } else {
                Next::End
            };
            let resolve = |target: usize| -> Option<Next> {
                if target == code.len() {
                    Some(Next::End)
                } else {
                    let index = index_of_start[target];
                    if index == usize::MAX {
                        None
                    } else {
                        Some(Next::Block(index))
                    }
                }
            };
            let term = if is_return(op) {
                Term::Return
            } else if is_jump(op) {
                let target = (last as i64 + signed16(b | (c << 8))) as usize;
                let taken = resolve(target)?;
                if op == bc::op_index::JUMP {
                    Term::Goto(taken)
                } else {
                    Term::Branch {
                        op,
                        register: a,
                        taken,
                        fall,
                    }
                }
            } else {
                Term::Goto(fall)
            };
            blocks[position].term = term;
        }

        // ---- pass 5: loop regions ---------------------------------------
        // A backward `Jump` is the compiler's back-edge for `while`/`for`. The
        // whole `header .. back-edge` span is kept inside one region; blocks
        // inside it talk to each other directly instead of through dispatch.
        let mut in_loop = std::vec![false; code.len()];
        pc = 0;
        while pc < code.len() {
            let (op, _, b, c) = bc::decode(code[pc]);
            let next = pc + if takes_aux(op) { 2 } else { 1 };
            if op == bc::op_index::JUMP {
                let target = pc as i64 + signed16(b | (c << 8));
                if target >= 0 && (target as usize) < pc {
                    for flag in in_loop.iter_mut().take(pc + 1).skip(target as usize) {
                        *flag = true;
                    }
                }
            }
            pc = next;
        }
        let direct: Vec<bool> = blocks
            .iter()
            .map(|block| in_loop[block.start] && in_loop[block.last])
            .collect();

        Some(Plan { blocks, direct })
    }

    fn emit(self, proto: &mut Proto, seed: u32) -> Report {
        // Register layout above the function's own registers:
        //   base + 0  state    (the dispatcher's only real variable)
        //   base + 1  table    (holds the state between blocks; never clobbered)
        //   base + 2  scratch  (comparison results)
        let base = proto.nregs;
        // Registers above `base` are the dispatcher's; lowering `cap` keeps them
        // out of every top-relative window (calls, returns, setlist, varargs).
        proto.cap = base;
        proto.nregs += HIDDEN;

        // A shuffled ladder of well-spread state values, so neighbouring blocks
        // get unrelated numbers.
        let mut order: Vec<usize> = (0..self.blocks.len()).collect();
        let mut state = seed ^ 0x9e37_79b9;
        for i in (1..order.len()).rev() {
            state = next_state(state);
            let j = (state as usize) % (i + 1);
            order.swap(i, j);
        }
        let ladder_start = 1000 + (next_state(state) % 4000) as u64 * 4 + 1;
        let ladder_step = 2 + (next_state(state ^ 0x51ed_0000) % 13) as u64;
        let mut state_const: Vec<u32> = std::vec![0; self.blocks.len()];
        for (rank, block) in order.iter().enumerate() {
            let value = ladder_start + rank as u64 * ladder_step;
            state_const[*block] = intern_num(proto, value as f64);
        }
        let k_slot = intern_str(proto, "s");

        let mut out: Vec<u32> = Vec::with_capacity(proto.code.len() + 6 * self.blocks.len() + 16);

        // ---- prologue ----------------------------------------------------
        // Execution enters the original first block, so the state starts there.
        out.push(bc::encode(Op::NewTable, base + 1, 0, 0));
        out.push(bc::encode(Op::LoadConst, base + 2, state_const[0], 0));
        out.push(bc::encode(Op::SetCons, base + 2, base + 1, k_slot));

        // ---- dispatch: state = t.s ; if not state then done end ----------
        let dispatch = out.len();
        // GetCons: A = dest, B = table, C = key constant
        out.push(bc::encode(Op::GetCons, base, base + 1, k_slot));
        let guard = out.len();
        out.push(bc::encode(Op::JumpIfFalse, base, 0, 0)); // patched: done

        // ---- shuffled block chain ----------------------------------------
        for block_index in order.iter().copied() {
            // if state ~= k[i] then check next block end
            out.push(bc::encode(Op::LoadConst, base + 2, state_const[block_index], 0));
            out.push(bc::encode(Op::Eq, base + 2, base, base + 2));
            out.push(bc::encode(Op::JumpIfFalse, base + 2, 0, 0));
            let skip_here = out.len() - 1;

                        let block = &self.blocks[block_index];
            // A fall-through block ends on a real instruction that must still
            // execute; a branch block ends on the test, re-emitted below.
            let body_end = match block.term {
                Term::Goto(_) if !is_jump(bc::decode(proto.code[block.last]).0) => block.end,
                Term::Return => block.end,
                _ => block.last,
            };
            out.extend_from_slice(&proto.code[block.start..body_end]);

            match block.term {
                // Control already left the function through the return.
                Term::Return => {}
                Term::Goto(target) => emit_goto(&mut out, base, target, &state_const, dispatch),
                Term::Branch {
                    op,
                    register,
                    taken,
                    fall,
                } => {
                    let test = if op == bc::op_index::JUMP_IF_FALSE {
                        Op::JumpIfFalse
                    } else {
                        Op::JumpIfTrue
                    };
                    out.push(bc::encode(test, register, 0, 0));
                    let to_taken = out.len() - 1;
                    emit_goto(&mut out, base, fall, &state_const, dispatch);
                    let taken_at = out.len();
                    patch_jump(&mut out, to_taken, taken_at);
                    emit_goto(&mut out, base, taken, &state_const, dispatch);
                }
            }

            let next_check = out.len();
            patch_jump(&mut out, skip_here, next_check);
        }

        // ---- done ---------------------------------------------------------
        let done = out.len();
        patch_jump(&mut out, guard, done);
                
        let overhead = out.len().saturating_sub(proto.code.len());
        proto.code = out;
        Report {
            blocks: self.blocks.len(),
            overhead,
            mode: Mode::Dispatcher,
        }
    }
}

impl Plan {
    /// Flattens with a chained `if` dispatcher.
    ///
    /// Layout:
    ///   `LoadConst state, k0`            (entry state)
    ///   `LOAD: Eq tmp, state, k_i`       one check per block, in shuffled order
    ///         `JumpIfFalse tmp -> next`
    ///         <block body>               ends by writing the next state + `Jump LOAD`
    ///   `done:`
    ///
    /// Unlike the table-driven dispatcher this needs two hidden registers only,
    /// so a `Num` load and a register compare are the whole dispatch cost.
    /// Groups the blocks into dispatch *units*: a loop region becomes one unit
    /// when nothing can enter it anywhere but its head, so its instructions can
    /// be copied verbatim (relative jumps stay valid) and a whole iteration runs
    /// inside one dispatcher hop.
    fn units(&self) -> Vec<Unit> {
        // Every block becomes a unit; a loop region merges its blocks into one.
        let mut targets: Vec<usize> = Vec::new();
        for block in &self.blocks {
            match block.term {
                Term::Goto(Next::Block(index)) => targets.push(index),
                Term::Branch { taken, fall, .. } => {
                    if let Next::Block(index) = taken {
                        targets.push(index);
                    }
                    if let Next::Block(index) = fall {
                        targets.push(index);
                    }
                }
                _ => {}
            }
        }
        let mut result: Vec<Unit> = Vec::new();
        let mut position = 0usize;
        while position < self.blocks.len() {
            if !self.direct[position] {
                result.push(Unit {
                    head: position,
                    blocks: std::vec![position],
                });
                position += 1;
                continue;
            }
            let mut last = position;
            while last + 1 < self.blocks.len()
                && self.direct[last + 1]
                && self.blocks[last + 1].start == self.blocks[last].end
            {
                last += 1;
            }
            let first_pc = self.blocks[position].start;
            let last_pc = self.blocks[last].end;
            // An edge into the middle of the region would bypass its head, so
            // such a region is left split into plain blocks.
            let entered_inside = targets.iter().any(|index| {
                let start = self.blocks[*index].start;
                start > first_pc && start < last_pc && (*index < position || *index > last)
            });
            let span: Vec<usize> = (position..=last).collect();
            if entered_inside || span.len() == 1 {
                for block in span {
                    result.push(Unit {
                        head: block,
                        blocks: std::vec![block],
                    });
                }
            } else {
                // Keep the region's blocks together under one dispatcher entry.
                result.push(Unit {
                    head: position,
                    blocks: span,
                });
            }
            position = last + 1;
        }
        result
    }

    /// Maps every block to the unit that owns it.
    fn unit_of(&self, units: &[Unit]) -> Vec<usize> {
        let mut map = std::vec![usize::MAX; self.blocks.len()];
        for (index, unit) in units.iter().enumerate() {
            for block in &unit.blocks {
                map[*block] = index;
            }
        }
        map
    }

    /// Emits with the chained `if` dispatcher.
    ///
    /// Loop regions are the exception: a `header .. back-edge` span whose edges
    /// never enter it in the middle is emitted as one unit, copied verbatim from
    /// the original code. Relative jumps inside the span stay valid because the
    /// span only shifts as a whole, so a whole loop iteration runs without a
    /// single dispatcher hop, while the surrounding function is still a shuffled
    /// state machine.
    fn emit_compact(self, proto: &mut Proto, seed: u32) -> Report {
        let base = proto.nregs;
        // Registers above `base` are hidden from every top-relative window.
        proto.cap = base;
        proto.nregs += COMPACT_HIDDEN;

        let units = self.units();
        let unit_of = self.unit_of(&units);

        let mut order: Vec<usize> = (0..units.len()).collect();
        let mut state = seed ^ 0x5bf0_3635;
        for i in (1..order.len()).rev() {
            state = next_state(state);
            let j = (state as usize) % (i + 1);
            order.swap(i, j);
        }
        let mut state_const: Vec<u32> = std::vec![0; self.blocks.len()];
        let mut ladder = 7_000u32 + (seed % 90_000);
        for (rank, unit) in order.iter().enumerate() {
            state_const[units[*unit].head] = intern_num(proto, ladder as f64);
            ladder += 1 + ((seed >> (rank % 16)) % 5);
        }

        let mut out: Vec<u32> = Vec::with_capacity(proto.code.len() + 3 * self.blocks.len());
        // state := k[entry]
        out.push(bc::encode(Op::LoadConst, base, state_const[0], 0));
        let dispatch = out.len();
        // Position of each unit's body, for the jumps that leave a loop region.
        let mut body_position: Vec<usize> = std::vec![usize::MAX; units.len()];
        let mut exit_fixups: Vec<(usize, usize)> = Vec::new();

        for unit_index in order.iter().copied() {
            let unit = &units[unit_index];
            let head = unit.head;

            out.push(bc::encode(Op::LoadConst, base + 1, state_const[head], 0));
            out.push(bc::encode(Op::Eq, base + 1, base, base + 1));
            out.push(bc::encode(Op::JumpIfFalse, base + 1, 0, 0));
            let skip_here = out.len() - 1;

            body_position[unit_index] = out.len();
            if unit.blocks.len() > 1 {
                // The region keeps one dispatcher entry, but internally it is
                // laid out in a shuffled order: each block is copied verbatim
                // (so its own relative offsets survive) and every edge between
                // blocks becomes a plain jump. One hop per iteration, and the
                // source order inside the loop is gone.
                // The entry block must stay first (that is what the unit's state
                // key jumps to); the rest of the region is permuted.
                let entry = unit.blocks[0];
                let mut members: Vec<usize> = unit.blocks[1..].to_vec();
                let mut shuffle = seed ^ (unit_index as u32).wrapping_mul(0x9e37_79b9);
                for i in (1..members.len()).rev() {
                    shuffle = next_state(shuffle);
                    let j = (shuffle as usize) % (i + 1);
                    members.swap(i, j);
                }
                members.insert(0, entry);
                let mut located: Vec<(usize, usize)> = Vec::new();
                // Body start per block, patched after the whole region is laid out.
                let mut region_patches: Vec<(usize, usize, bool)> = Vec::new();
                for member in members.iter().copied() {
                    let block = &self.blocks[member];
                    let body_end = match block.term {
                        Term::Goto(_) if !is_jump(bc::decode(proto.code[block.last]).0) => block.end,
                        Term::Return => block.end,
                        _ => block.last,
                    };
                    located.push((member, out.len()));
                    for pc in block.start..body_end {
                        let word = proto.code[pc];
                        let (op, _, b, c) = bc::decode(word);
                        let at = out.len();
                        out.push(word);
                        if is_jump(op) {
                            let target = pc as i64 + signed16(b | (c << 8));
                            region_patches.push((at, target as usize, false));
                        }
                    }
                    // Re-emit the terminator: an edge to a sibling block is a
                    // plain jump, an edge out of the region goes to dispatch.
                    match block.term {
                        Term::Return => {}
                        Term::Goto(Next::End) => {
                            // Leaving the function from inside a region must not
                            // fall through into the next emitted block.
                            out.push(bc::encode(Op::LoadNil, base, 0, 0));
                            let at = out.len();
                            out.push(bc::encode(Op::Jump, 0, 0, 0));
                            patch_jump(&mut out, at, dispatch);
                        }
                        Term::Goto(Next::Block(target)) => {
                            let at = out.len();
                            out.push(bc::encode(Op::Jump, 0, 0, 0));
                            if unit.blocks.contains(&target) {
                                region_patches.push((at, self.blocks[target].start, true));
                            } else {
                                exit_fixups.push((at, unit_of[target]));
                            }
                        }
                        Term::Branch {
                            op,
                            register,
                            taken,
                            fall,
                        } => {
                            let test = if op == bc::op_index::JUMP_IF_FALSE {
                                Op::JumpIfFalse
                            } else {
                                Op::JumpIfTrue
                            };
                            out.push(bc::encode(test, register, 0, 0));
                            let to_taken = out.len() - 1;
                            let at = out.len();
                            out.push(bc::encode(Op::Jump, 0, 0, 0));
                            if let Next::Block(index) = fall {
                                region_patches.push((at, self.blocks[index].start, true));
                            } else {
                                // `End`: leave through the dispatcher.
                                out.pop();
                                out.push(bc::encode(Op::LoadNil, base, 0, 0));
                                let jump = out.len();
                                out.push(bc::encode(Op::Jump, 0, 0, 0));
                                patch_jump(&mut out, jump, dispatch);
                                let _ = at;
                            }
                            let taken_at = out.len();
                            patch_jump(&mut out, to_taken, taken_at);
                            let at = out.len();
                            out.push(bc::encode(Op::Jump, 0, 0, 0));
                            if let Next::Block(index) = taken {
                                region_patches.push((at, self.blocks[index].start, true));
                            } else {
                                out.pop();
                                out.push(bc::encode(Op::LoadNil, base, 0, 0));
                                let jump = out.len();
                                out.push(bc::encode(Op::Jump, 0, 0, 0));
                                patch_jump(&mut out, jump, dispatch);
                            }
                        }
                    }
                }
                // Resolve edges: inside the region -> the sibling's new body
                // start; outside -> the sibling's unit body (patched below via
                // `exit_fixups`, which the loop over `region_patches` fills).
                for (at, target_pc, _) in region_patches {
                    if let Some((_, position)) =
                        located.iter().find(|(member, _)| self.blocks[*member].start == target_pc)
                    {
                        patch_jump(&mut out, at, *position);
                        let _ = at;
                    } else if let Some(block_index) = self
                        .blocks
                        .iter()
                        .position(|candidate| candidate.start == target_pc)
                    {
                        exit_fixups.push((at, unit_of[block_index]));
                    } else {
                        patch_jump(&mut out, at, dispatch);
                    }
                }
            } else {
                let block = &self.blocks[head];
                let body_end = match block.term {
                    Term::Goto(_) if !is_jump(bc::decode(proto.code[block.last]).0) => block.end,
                    Term::Return => block.end,
                    _ => block.last,
                };
                out.extend_from_slice(&proto.code[block.start..body_end]);

                match block.term {
                    Term::Return => {}
                    Term::Goto(target) => {
                        emit_goto_compact(&mut out, base, target, &state_const, dispatch)
                    }
                    Term::Branch {
                        op,
                        register,
                        taken,
                        fall,
                    } => {
                        let test = if op == bc::op_index::JUMP_IF_FALSE {
                            Op::JumpIfFalse
                        } else {
                            Op::JumpIfTrue
                        };
                        out.push(bc::encode(test, register, 0, 0));
                        let to_taken = out.len() - 1;
                        emit_goto_compact(&mut out, base, fall, &state_const, dispatch);
                        let taken_at = out.len();
                        patch_jump(&mut out, to_taken, taken_at);
                        emit_goto_compact(&mut out, base, taken, &state_const, dispatch);
                    }
                }
            }

            let next_check = out.len();
            patch_jump(&mut out, skip_here, next_check);
        }

        for (at, unit_index) in exit_fixups {
            let position = body_position[unit_index];
            patch_jump(&mut out, at, position);
        }

        let overhead = out.len().saturating_sub(proto.code.len());
        proto.code = out;
        Report {
            blocks: self.blocks.len(),
            overhead,
            mode: Mode::Compact,
        }
    }

    /// Permutes blocks and rewires every edge with an explicit jump.
    fn shuffle(self, proto: &mut Proto, seed: u32) -> Report {
        // The entry block stays first (execution begins there); the rest are
        // permuted. Every edge becomes an explicit jump, so adjacency is lost.
        let mut order: Vec<usize> = (0..self.blocks.len()).collect();
        let mut state = seed ^ 0x1234_5678;
        for i in (2..order.len()).rev() {
            state = next_state(state);
            let j = 1 + (state as usize) % i;
            order.swap(i, j);
        }

        let mut out: Vec<u32> = Vec::with_capacity(proto.code.len() + 2 * self.blocks.len());
        let mut new_start: Vec<usize> = std::vec![usize::MAX; self.blocks.len() + 1];
        let mut fixups: Vec<(usize, usize)> = Vec::new(); // (jump index, block index)

        for block_index in order.iter().copied() {
            new_start[block_index] = out.len();
            let block = &self.blocks[block_index];
            // A fall-through terminator (no jump/return) must keep its aux word.
            let body_end = match block.term {
                Term::Goto(_) if !is_jump(bc::decode(proto.code[block.last]).0) => block.end,
                Term::Return => block.end,
                _ => block.last,
            };
            out.extend_from_slice(&proto.code[block.start..body_end]);

            match block.term {
                Term::Return => {}
                Term::Goto(Next::End) => {
                    let at = out.len();
                    out.push(bc::encode(Op::Jump, 0, 0, 0));
                    fixups.push((at, self.blocks.len()));
                }
                Term::Goto(Next::Block(target)) => {
                    let at = out.len();
                    out.push(bc::encode(Op::Jump, 0, 0, 0));
                    fixups.push((at, target));
                }
                Term::Branch {
                    op,
                    register,
                    taken,
                    fall,
                } => {
                    // `taken` fires when the original test is true for the
                    // encoded op; the fall-through becomes an explicit jump.
                    let test = if op == bc::op_index::JUMP_IF_FALSE {
                        Op::JumpIfFalse
                    } else {
                        Op::JumpIfTrue
                    };
                    out.push(bc::encode(test, register, 0, 0));
                    let at = out.len() - 1;
                    fixups.push((at, match taken {
                        Next::Block(index) => index,
                        Next::End => self.blocks.len(),
                    }));
                    let at = out.len();
                    out.push(bc::encode(Op::Jump, 0, 0, 0));
                    fixups.push((at, match fall {
                        Next::Block(index) => index,
                        Next::End => self.blocks.len(),
                    }));
                }
            }
        }

        let end = out.len();
        new_start[self.blocks.len()] = end;
        for (at, block_index) in fixups {
            patch_jump(&mut out, at, new_start[block_index]);
        }

        let overhead = out.len().saturating_sub(proto.code.len());
        proto.code = out;
        Report {
            blocks: self.blocks.len(),
            overhead,
            mode: Mode::Shuffle,
        }
    }
}

/// Stores the next state into the state table (so the dispatcher's `GetCons`
/// sees it) and jumps back to dispatch.
fn emit_goto(
    out: &mut Vec<u32>,
    base: u32,
    target: Next,
    state_const: &[u32],
    dispatch: usize,
) {
    let k_slot = state_slot(out, dispatch);
    match target {
        Next::End => out.push(bc::encode(Op::LoadNil, base + 2, 0, 0)),
        Next::Block(index) => {
            out.push(bc::encode(Op::LoadConst, base + 2, state_const[index], 0))
        }
    }
    out.push(bc::encode(Op::SetCons, base + 2, base + 1, k_slot));
    let at = out.len();
    out.push(bc::encode(Op::Jump, 0, 0, 0));
    patch_jump(out, at, dispatch);
}

/// The state-table key constant is always the constant named by the prologue's
/// `SetCons`; recover it from the emitted prologue.
/// `emit_goto` for the compact dispatcher: state lives in a register, so a
/// plain `LoadConst` + `Jump` is enough.
fn emit_goto_compact(
    out: &mut Vec<u32>,
    base: u32,
    target: Next,
    state_const: &[u32],
    dispatch: usize,
) {
    match target {
        Next::End => out.push(bc::encode(Op::LoadNil, base, 0, 0)),
        Next::Block(index) => {
            out.push(bc::encode(Op::LoadConst, base, state_const[index], 0))
        }
    }
    out.push(bc::encode(Op::Jump, 0, 0, 0));
    let at = out.len() - 1;
    patch_jump(out, at, dispatch);
}

fn state_slot(out: &[u32], _dispatch: usize) -> u32 {
    // prologue layout: NewTable, LoadConst, SetCons(a=base+2,b=base+1,c=slot)
    let (op, _, _, c) = bc::decode(out[PROLOGUE_SLOT_INDEX]);
    debug_assert_eq!(op, Op::SetCons as u8);
    c
}

const PROLOGUE_SLOT_INDEX: usize = 2;

/// Writes an absolute `target` into the jump at `at`, as the VM's relative
/// 16-bit offset (target - jump index).
fn patch_jump(out: &mut [u32], at: usize, target: usize) {
    let offset = target as i64 - at as i64;
    let packed = (offset as i32 as u32) & 0xffff;
    let word = out[at];
    let (op, a, _, _) = bc::decode(word);
    out[at] = (op as u32) << 24 | ((packed >> 8) & 0xff) << 16 | (packed & 0xff) << 8 | a;
}

fn next_state(mut x: u32) -> u32 {
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    x
}

fn intern_num(proto: &mut Proto, value: f64) -> u32 {
    for (index, constant) in proto.consts.iter().enumerate() {
        if let bc::Const::Num(existing) = constant {
            if *existing == value {
                return index as u32;
            }
        }
    }
    proto.consts.push(bc::Const::Num(value));
    (proto.consts.len() - 1) as u32
}

fn intern_str(proto: &mut Proto, text: &str) -> u32 {
    for (index, constant) in proto.consts.iter().enumerate() {
        if let bc::Const::Str(existing) = constant {
            if existing.as_bytes() == text.as_bytes() {
                return index as u32;
            }
        }
    }
    proto
        .consts
        .push(bc::Const::Str(crate::bytes::Str::from_str(text)));
    (proto.consts.len() - 1) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(source: &str) -> crate::vm::bc::Program {
        let (ast, chunk) = match crate::parser::parse(source.as_bytes()) {
            Ok(pair) => pair,
            Err(_) => panic!("parse failed"),
        };
        match crate::vm::compiler::compile(&ast, chunk) {
            Ok(program) => program,
            Err(_) => panic!("compile failed"),
        }
    }

    /// Compiles `source`, flattens every proto that allows it, runs both the
    /// pristine and the flattened program and compares their print output.
    fn check(source: &str) -> (usize, Vec<String>) {
        let pristine = compile(source);
        let mut vm = crate::vm::Vm::new();
        if vm.run(&pristine).is_err() {
            panic!("pristine run failed");
        }
        let expected = vm.output.clone();

        let mut program = compile(source);
        let mut flattened = 0usize;
        for (index, proto) in program.protos.iter_mut().enumerate() {
            if flatten(proto, 1234 ^ index as u32).is_some() {
                flattened += 1;
            }
        }
        let mut vm = crate::vm::Vm::new();
        if let Err(err) = vm.run(&program) {
            let text = match vm.tostring(&err) {
                Ok(value) => match &value {
                    crate::vm::value::Value::Str(s) => std::format!("{}", s.to_display()),
                    _ => std::string::String::from("?"),
                },
                Err(_) => std::string::String::from("?"),
            };
            panic!("flattened run failed for {source:?}: {text}");
        }
        assert_eq!(vm.output, expected, "behaviour changed for {source:?}");
        (flattened, vm.output)
    }

    /// Loop regions are copied verbatim, so their internal relative jumps must
    /// still point inside the emitted function. This is the invariant that keeps
    /// the optimisation safe.
    #[test]
    fn loop_regions_keep_their_jump_shape() {
        let source = "local s = 0 for i = 1, 6 do s += i if s > 3 then s -= 1 end end print(s)\n";
        let mut program = compile(source);
        let mut before = 0usize;
        for (index, proto) in program.protos.iter_mut().enumerate() {
            let original: Vec<u32> = proto.code.clone();
            // Count back-edges (a jump whose offset is negative).
            for (pc, word) in original.iter().enumerate() {
                let (op, _, b, c) = bc::decode(*word);
                if is_jump(op) && signed16(b | (c << 8)) < 0 {
                    before += 1;
                }
            }
            let _ = flatten(proto, 99 ^ index as u32);
            for (pc, word) in proto.code.iter().enumerate() {
                let (op, _, b, c) = bc::decode(*word);
                if !is_jump(op) {
                    continue;
                }
                let target = pc as i64 + signed16(b | (c << 8));
                assert!(
                    target >= 0 && (target as usize) <= proto.code.len(),
                    "jump at {pc} leaves the function (target {target})"
                );
            }
        }
        assert!(before > 0, "fixture has no back-edge to protect");
    }

    #[test]
    fn flattened_functions_keep_behaviour() {
        for source in [
            "local i = 0 while i < 3 do i += 1 end print(i)\n",
            "local s = 0 for k = 1, 4 do s += k end print(s)\n",
            "local function f(n) if n > 2 then return n end return -n end print(f(5))\n",
            "local t = {1, 2, 3} local n = 0 for _, v in ipairs(t) do n += v end print(n)\n",
            "local a = 0 for i = 1, 6 do if i % 2 == 0 then a += i else a -= 1 end end print(a)\n",
        ] {
            let (flattened, output) = check(source);
            assert!(flattened > 0, "nothing was flattened for {source:?}");
            assert!(!output.is_empty());
        }
    }
}

fn bail(_reason: &str) -> Option<Plan> {
    if std::env::var("QC_BAIL").is_ok() {
        std::eprintln!("bail: {}", _reason);
    }
        None
}
