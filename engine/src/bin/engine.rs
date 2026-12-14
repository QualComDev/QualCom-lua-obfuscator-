//! QualCom engine - native CLI.
//!
//! Usage:
//!   qc-engine ast   <file>          JSON AST dump
//!   qc-engine print <file>          re-emit the parsed chunk
//!   qc-engine check <file>          round-trip check (exit 1 on mismatch)
//!   qc-engine lex   <file>          token dump (debug)

use qc_engine::api::{self, Op};
use std::io::{Read, Write};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!(
            "usage: qc-engine <ast|print|check|lex|compile|run|verify|image|build|verify-build> <file>"
        );
        std::process::exit(2);
    }
    let op = match args[1].as_str() {
        "ast" => Op::Ast,
        "print" => Op::Print,
        "check" => Op::Check,
        "lex" => Op::Lex,
        "compile" => Op::Compile,
        "run" => Op::Run,
        "verify" => Op::Verify,
        "image" => Op::Image,
        "build" => Op::Build,
        "verify-build" => Op::VerifyBuild,
        other => {
            eprintln!("unknown operation '{other}'");
            std::process::exit(2);
        }
    };
    let mut source = Vec::new();
    if args[2] == "-" {
        std::io::stdin().read_to_end(&mut source).unwrap();
    } else {
        source = std::fs::read(&args[2]).unwrap_or_else(|e| {
            eprintln!("cannot read {}: {}", args[2], e);
            std::process::exit(2);
        });
    }
    let output = api::run(op, &source);
    let mut stdout = std::io::stdout();
    stdout.write_all(&output).unwrap();
    stdout.flush().unwrap();
    if op == Op::Check {
        // `check` exits non-zero when the round-trip is not stable.
        let text = String::from_utf8_lossy(&output);
        if !text.contains("\"stable\":true") {
            std::process::exit(1);
        }
    }
}
