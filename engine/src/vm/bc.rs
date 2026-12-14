//! Register bytecode of the QualCom VM.
//!
//! Design goals
//! ------------
//! * **Register machine** like Luau's own VM, so the compiler can map Luau
//!   expressions 1:1 without juggling a stack.
//! * **Register allocation is static**: `nregs` is computed per function by the
//!   compiler; temporaries get slot numbers from a simple allocator.
//! * Instructions are `u32` words so the image can be packed as varints and
//!   still be a compact, opaque blob in the envelope.
//!
//! Instruction layout (32 bit):
//! ```text
//!   A = bits 0..8   (8 bit register / operand)
//!   B = bits 8..16  (8 bit register / operand)
//!   C = bits 16..24 (8 bit operand)
//!   opcode = bits 24..32
//! ```
//! Constants and upvalues that do not fit in 8 bits go through `LoadK`
//! (index in the constant table) - the compiler never needs more than one
//! wide operand.

use crate::bytes::Str;
use std::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Op {
    LoadConst,
    LoadNil,
    LoadBool,
    Move,
    GetGlobal,
    SetGlobal,
    GetUpval,
    SetUpval,
    GetIndex,
    SetIndex,
    GetCons,
    SetCons,
    NewTable,
    Call,
    CallMulti,
    Return,
    ReturnOne,
    Jump,
    JumpIfFalse,
    JumpIfTrue,
    Add,
    Sub,
    Mul,
    Div,
    IDiv,
    Mod,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Not,
    Neg,
    Len,
    Closure,
    Close,
    SetList,
    GetVararg,
    ForPrep,
    ForLoop,
    ForLoopNumeric,
    VarargPrepare,
    Nop,
    Select,
    SelfGet,
    NewClosure,
}

pub const OP_COUNT: u8 = 51;

/// Index of `Op::Jump` / `JumpIfFalse` / `JumpIfTrue` / `Call` / `CallMulti` /
/// `SetList` / `NewClosure` (kept next to the enum so serializers agree).
pub mod op_index {
    pub const JUMP: u8 = 17;
    pub const JUMP_IF_FALSE: u8 = 18;
    pub const JUMP_IF_TRUE: u8 = 19;
    pub const CALL: u8 = 13;
    pub const CALL_MULTI: u8 = 14;
    pub const SET_LIST: u8 = 41;
    pub const NEW_CLOSURE: u8 = 50;
}

impl Op {
    pub fn from_u8(value: u8) -> Option<Op> {
        const TABLE: [Op; OP_COUNT as usize] = [
            Op::LoadConst,
            Op::LoadNil,
            Op::LoadBool,
            Op::Move,
            Op::GetGlobal,
            Op::SetGlobal,
            Op::GetUpval,
            Op::SetUpval,
            Op::GetIndex,
            Op::SetIndex,
            Op::GetCons,
            Op::SetCons,
            Op::NewTable,
            Op::Call,
            Op::CallMulti,
            Op::Return,
            Op::ReturnOne,
            Op::Jump,
            Op::JumpIfFalse,
            Op::JumpIfTrue,
            Op::Add,
            Op::Sub,
            Op::Mul,
            Op::Div,
            Op::IDiv,
            Op::Mod,
            Op::Pow,
            Op::Concat,
            Op::Eq,
            Op::Ne,
            Op::Lt,
            Op::Le,
            Op::Gt,
            Op::Ge,
            Op::And,
            Op::Or,
            Op::Not,
            Op::Neg,
            Op::Len,
            Op::Closure,
            Op::Close,
            Op::SetList,
            Op::GetVararg,
            Op::ForPrep,
            Op::ForLoop,
            Op::ForLoopNumeric,
            Op::VarargPrepare,
            Op::Nop,
            Op::Select,
            Op::SelfGet,
            Op::NewClosure,
        ];
        TABLE.get(value as usize).copied()
    }
}

pub fn encode(op: Op, a: u32, b: u32, c: u32) -> u32 {
    (op as u32) << 24 | (c & 0xff) << 16 | (b & 0xff) << 8 | (a & 0xff)
}

pub fn decode(inst: u32) -> (u8, u32, u32, u32) {
    (
        (inst >> 24) as u8,
        inst & 0xff,
        (inst >> 8) & 0xff,
        (inst >> 16) & 0xff,
    )
}

/// Constant pool entry.
#[derive(Clone)]
pub enum Const {
    Nil,
    Bool(bool),
    Num(f64),
    Str(Str),
}

impl Const {
    pub fn to_value(&self) -> crate::vm::value::Value {
        use crate::vm::value::Value;
        match self {
            Const::Nil => Value::Nil,
            Const::Bool(b) => Value::Bool(*b),
            Const::Num(n) => Value::Num(*n),
            Const::Str(s) => Value::Str(std::rc::Rc::new(s.clone())),
        }
    }
}

/// One compiled function.
pub struct Proto {
    pub name: Str,
    pub nparams: u32,
    pub vararg: bool,
    pub nregs: u32,
    /// Register window visible to `top`-relative instructions. Equals `nregs`
    /// normally; the flattener lowers it so its hidden registers stay private.
    pub cap: u32,
    pub code: Vec<u32>,
    pub consts: Vec<Const>,
    /// Child protos (for `Closure`).
    pub protos: Vec<u32>,
    /// Names of upvalues captured from the enclosing function.
    pub upvals: Vec<UpvalDesc>,
    /// Debug name for the function (stripped in hardened mode).
    pub debug: Str,
}

#[derive(Clone)]
pub struct UpvalDesc {
    pub in_stack: bool,
    pub index: u32,
    pub name: Str,
}

impl UpvalDesc {
    pub fn new(in_stack: bool, index: u32) -> UpvalDesc {
        UpvalDesc {
            in_stack,
            index,
            name: Str::new(),
        }
    }
}

impl Proto {
    pub fn new(name: &str) -> Proto {
        Proto {
            name: Str::from_str(name),
            nparams: 0,
            vararg: false,
            nregs: 0,
            cap: 0,
            code: Vec::new(),
            consts: Vec::new(),
            protos: Vec::new(),
            upvals: Vec::new(),
            debug: Str::new(),
        }
    }
}

/// A whole program: protos + entry index.
pub struct Program {
    pub protos: Vec<Proto>,
    pub entry: u32,
}
