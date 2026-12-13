//! QualCom engine - Rust core behind the obfuscator.
//!
//! The same source builds two targets:
//!   * `wasm32-unknown-unknown` cdylib - the sandboxed engine used by the CLI,
//!     the test suite and the browser playground (`engine/host.js`).
//!   * a native binary (`src/bin/engine.rs`) - fastest path for the CLI/tests.
//!
//! # Data model
//!
//! Everything crossing a boundary is a byte string (`&[u8]`), never a Rust
//! `String`: Luau strings are byte sequences and must survive untouched.
//! `bytes::Str` is the owned byte string used throughout the pipeline.

#![cfg_attr(target_arch = "wasm32", no_std)]

#[cfg(not(target_arch = "wasm32"))]
extern crate std;

pub mod api;
pub mod ast;
pub mod bytes;
pub mod emit;
pub mod lexer;
pub mod parser;
pub mod token;
pub mod vm;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const ABI: u32 = 0x0001_0000;
