//! The QualCom VM: a register interpreter that runs QualCom bytecode.
//!
//! The VM is what makes the obfuscation *real*: after the VM stage the shipped
//! script contains no original control flow - only a packed image (bytecode +
//! constants) and this interpreter, emitted as Luau source.

pub mod bc;
pub mod compiler;
pub mod flatten;
pub mod image;
pub mod interpreter;
pub mod ops;
pub mod pack;
pub mod pattern;
pub mod stdlib;
pub mod value;

pub use interpreter::Vm;
