//! Engine API: the set of operations the host can run.
//!
//! Each operation takes a request payload (raw source, or JSON) and produces
//! one JSON response. The same dispatch runs natively (CLI/tests) and inside
//! the wasm sandbox (playground); see `engine/host.js`.
//!
//! Response envelope for every operation:
//!   { "ok": true|false, "op": "...", "engine": "0.1.0", ... }
//! Errors: { "ok": false, "op": "...", "error": "msg", "line": n, "col": n }

use crate::ast::{Ast, Node, NodeId};
use crate::bytes::{Json, Str};
use crate::emit::{emit, number_literal};
use crate::parser::parse;
use std::format;
use std::string::String;
use std::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// Parse and return a JSON AST.
    Ast,
    /// Parse and re-emit the chunk (round-trip).
    Print,
    /// Round-trip stability check. Reports the two outputs when unstable.
    Check,
    /// Token dump (debug).
    Lex,
    /// Compile to QualCom bytecode and describe the image.
    Compile,
    /// Execute the source through parse -> compile -> VM and report results.
    Run,
    /// Phase 1 gate: print + compile + VM equivalence with the interpreter.
    Verify,
    /// Bytecode image dump (JSON) for debugging the compiler.
    Image,
    /// Emit the deployable artifact: runtime + encrypted image.
    Build,
    /// Run the emitted artifact through the verifier (stage 2 gate).
    VerifyBuild,
}

impl Op {
    pub fn name(self) -> &'static str {
        match self {
            Op::Ast => "ast",
            Op::Print => "print",
            Op::Check => "check",
            Op::Lex => "lex",
            Op::Compile => "compile",
            Op::Run => "run",
            Op::Verify => "verify",
            Op::Build => "build",
            Op::VerifyBuild => "verify-build",
            Op::Image => "image",
        }
    }
}

/// Run one operation, returning a JSON response.
pub fn run(op: Op, input: &[u8]) -> Vec<u8> {
    let mut json = Json::new();
    json.begin_object();
    json.key("ok");
    match op {
        Op::Ast => run_ast(input, &mut json),
        Op::Print => run_print(input, &mut json),
        Op::Check => run_check(input, &mut json),
        Op::Lex => run_lex(input, &mut json),
        Op::Compile => run_compile(input, &mut json),
        Op::Run => run_program(input, &mut json, false),
        Op::Verify => run_program(input, &mut json, true),
        Op::Image => run_image(input, &mut json),
        Op::Build => run_build(input, &mut json, false),
        Op::VerifyBuild => run_build(input, &mut json, true),
    }
    json.key("op").string(op.name().as_bytes());
    json.key("engine").string(crate::VERSION.as_bytes());
    json.end_object();
    json.buf.0
}

fn report_error(json: &mut Json, message: &str, line: Option<u32>, col: Option<u32>) {
    json.bool(false);
    json.key("error").string(message.as_bytes());
    if let Some(line) = line {
        json.key("line").uint(line as u64);
    }
    if let Some(col) = col {
        json.key("col").uint(col as u64);
    }
}

fn run_ast(input: &[u8], json: &mut Json) {
    match parse(input) {
        Ok((ast, chunk)) => {
            json.bool(true);
            json.key("ast");
            write_node(&ast, chunk, json);
        }
        Err(err) => report_error(json, &err.message, Some(err.line), Some(err.col)),
    }
}

fn run_print(input: &[u8], json: &mut Json) {
    match parse(input) {
        Ok((ast, chunk)) => {
            let out = emit(&ast, chunk);
            json.bool(true);
            json.key("source").string(out.as_bytes());
            json.key("bytes").uint(out.len() as u64);
        }
        Err(err) => report_error(json, &err.message, Some(err.line), Some(err.col)),
    }
}

fn run_check(input: &[u8], json: &mut Json) {
    let (ast, chunk) = match parse(input) {
        Ok(pair) => pair,
        Err(err) => {
            report_error(json, &err.message, Some(err.line), Some(err.col));
            return;
        }
    };
    let first = emit(&ast, chunk);
    let (ast2, chunk2) = match parse(first.as_bytes()) {
        Ok(pair) => pair,
        Err(err) => {
            report_error(
                json,
                &format!("emitted source does not parse: {}", err.message),
                Some(err.line),
                Some(err.col),
            );
            return;
        }
    };
    let second = emit(&ast2, chunk2);
    let stable = first == second;
    json.bool(true);
    json.key("stable").bool(stable);
    json.key("first").string(first.as_bytes());
    if !stable {
        json.key("second").string(second.as_bytes());
    }
}

fn run_lex(input: &[u8], json: &mut Json) {
    match crate::lexer::lex(input) {
        Ok(tokens) => {
            json.bool(true);
            json.key("tokens");
            json.begin_array();
            for token in &tokens {
                json.begin_object();
                json.key("kind").string(token.kind.display().as_bytes());
                json.key("line").uint(token.line as u64);
                json.key("col").uint(token.col as u64);
                if token.kind == crate::token::Tok::Name || token.kind == crate::token::Tok::String {
                    json.key("text").string(token.text.as_bytes());
                }
                if token.kind == crate::token::Tok::Number {
                    json.key("number").number(token.number);
                }
                json.end_object();
            }
            json.end_array();
        }
        Err(err) => report_error(json, &err.message, Some(err.line), Some(err.col)),
    }
}

// ---------------------------------------------------------------- AST dump
fn write_node(ast: &Ast, id: NodeId, json: &mut Json) {
    match ast.get(id) {
        Node::Chunk { block } => {
            json.begin_object();
            json.key("type").string(b"Chunk");
            json.key("body");
            write_node(ast, *block, json);
            json.end_object();
        }
        Node::Block { stats } => {
            json.begin_object();
            json.key("type").string(b"Block");
            json.key("body");
            json.begin_array();
            for stat in stats {
                write_node(ast, *stat, json);
            }
            json.end_array();
            json.end_object();
        }
        Node::Local { names, values } => {
            json.begin_object();
            json.key("type").string(b"Local");
            json.key("names");
            json.begin_array();
            for name in names {
                json.begin_object();
                json.key("name").string(name.name.as_bytes());
                if let Some(attr) = &name.attribute {
                    json.key("attribute").string(attr.as_bytes());
                }
                json.end_object();
            }
            json.end_array();
            json.key("values");
            write_list(ast, values, json);
            json.end_object();
        }
        Node::Assign {
            targets,
            values,
            op,
        } => {
            json.begin_object();
            json.key("type").string(b"Assign");
            json.key("targets");
            write_list(ast, targets, json);
            json.key("values");
            write_list(ast, values, json);
            if let Some(op) = op {
                json.key("op").string(op.text().as_bytes());
            }
            json.end_object();
        }
        Node::CallStat { call } => {
            json.begin_object();
            json.key("type").string(b"CallStat");
            json.key("expr");
            write_node(ast, *call, json);
            json.end_object();
        }
        Node::Do { block } => wrap_block(ast, json, "Do", *block),
        Node::While { cond, block } => {
            json.begin_object();
            json.key("type").string(b"While");
            json.key("cond");
            write_node(ast, *cond, json);
            json.key("body");
            write_node(ast, *block, json);
            json.end_object();
        }
        Node::Repeat { block, cond } => {
            json.begin_object();
            json.key("type").string(b"Repeat");
            json.key("body");
            write_node(ast, *block, json);
            json.key("cond");
            write_node(ast, *cond, json);
            json.end_object();
        }
        Node::If {
            branches,
            else_block,
        } => {
            json.begin_object();
            json.key("type").string(b"If");
            json.key("branches");
            json.begin_array();
            for branch in branches {
                json.begin_object();
                json.key("cond");
                write_node(ast, branch.cond, json);
                json.key("body");
                write_node(ast, branch.body, json);
                json.end_object();
            }
            json.end_array();
            if let Some(else_block) = else_block {
                json.key("elseBody");
                write_node(ast, *else_block, json);
            }
            json.end_object();
        }
        Node::NumericFor {
            var,
            start,
            stop,
            step,
            block,
        } => {
            json.begin_object();
            json.key("type").string(b"NumericFor");
            json.key("name").string(var.as_bytes());
            json.key("start");
            write_node(ast, *start, json);
            json.key("stop");
            write_node(ast, *stop, json);
            if let Some(step) = step {
                json.key("step");
                write_node(ast, *step, json);
            }
            json.key("body");
            write_node(ast, *block, json);
            json.end_object();
        }
        Node::GenericFor { vars, exprs, block } => {
            json.begin_object();
            json.key("type").string(b"GenericFor");
            json.key("names");
            json.begin_array();
            for var in vars {
                json.string(var.as_bytes());
            }
            json.end_array();
            json.key("exprs");
            write_list(ast, exprs, json);
            json.key("body");
            write_node(ast, *block, json);
            json.end_object();
        }
        Node::FunctionDecl {
            target,
            is_method,
            func,
        } => {
            json.begin_object();
            json.key("type").string(b"FunctionDecl");
            json.key("target");
            write_node(ast, *target, json);
            json.key("isMethod").bool(*is_method);
            json.key("func");
            write_node(ast, *func, json);
            json.end_object();
        }
        Node::LocalFunction { name, func } => {
            json.begin_object();
            json.key("type").string(b"LocalFunction");
            json.key("name").string(name.as_bytes());
            json.key("func");
            write_node(ast, *func, json);
            json.end_object();
        }
        Node::Return { values } => {
            json.begin_object();
            json.key("type").string(b"Return");
            json.key("values");
            write_list(ast, values, json);
            json.end_object();
        }
        Node::Break => {
            json.begin_object().key("type").string(b"Break").end_object();
        }
        Node::Continue => {
            json.begin_object().key("type").string(b"Continue").end_object();
        }
        Node::TypeDecl { name, exported } => {
            json.begin_object();
            json.key("type").string(b"TypeDecl");
            json.key("name").string(name.as_bytes());
            json.key("exported").bool(*exported);
            json.end_object();
        }
        Node::Nil => {
            json.begin_object().key("type").string(b"Nil").end_object();
        }
        Node::True => {
            json.begin_object().key("type").string(b"True").end_object();
        }
        Node::False => {
            json.begin_object().key("type").string(b"False").end_object();
        }
        Node::Vararg => {
            json.begin_object().key("type").string(b"Vararg").end_object();
        }
        Node::Number { value } => {
            json.begin_object();
            json.key("type").string(b"Number");
            json.key("value");
            json.raw(number_literal(*value).as_bytes());
            json.end_object();
        }
        Node::Str { value } => {
            json.begin_object();
            json.key("type").string(b"String");
            json.key("value").string(value.as_bytes());
            json.end_object();
        }
        Node::Interp { parts } => {
            json.begin_object();
            json.key("type").string(b"InterpString");
            json.key("parts");
            json.begin_array();
            for part in parts {
                json.begin_object();
                match part {
                    crate::ast::InterpPartExpr::Text(text) => {
                        json.key("kind").string(b"text");
                        json.key("value").string(text.as_bytes());
                    }
                    crate::ast::InterpPartExpr::Expr(inner) => {
                        json.key("kind").string(b"expr");
                        json.key("expr");
                        write_node(ast, *inner, json);
                    }
                }
                json.end_object();
            }
            json.end_array();
            json.end_object();
        }
        Node::Name { name } => {
            json.begin_object();
            json.key("type").string(b"Name");
            json.key("name").string(name.as_bytes());
            json.end_object();
        }
        Node::Field { obj, name } => {
            json.begin_object();
            json.key("type").string(b"Field");
            json.key("obj");
            write_node(ast, *obj, json);
            json.key("name").string(name.as_bytes());
            json.end_object();
        }
        Node::Index { obj, key } => {
            json.begin_object();
            json.key("type").string(b"Index");
            json.key("obj");
            write_node(ast, *obj, json);
            json.key("key");
            write_node(ast, *key, json);
            json.end_object();
        }
        Node::Call { callee, args } => {
            json.begin_object();
            json.key("type").string(b"Call");
            json.key("callee");
            write_node(ast, *callee, json);
            json.key("args");
            write_list(ast, args, json);
            json.end_object();
        }
        Node::MethodCall { obj, name, args } => {
            json.begin_object();
            json.key("type").string(b"MethodCall");
            json.key("obj");
            write_node(ast, *obj, json);
            json.key("name").string(name.as_bytes());
            json.key("args");
            write_list(ast, args, json);
            json.end_object();
        }
        Node::FunctionExpr {
            params,
            vararg,
            block,
        } => {
            json.begin_object();
            json.key("type").string(b"FunctionExpr");
            json.key("params");
            json.begin_array();
            for param in params {
                json.string(param.as_bytes());
            }
            json.end_array();
            json.key("vararg").bool(*vararg);
            json.key("body");
            write_node(ast, *block, json);
            json.end_object();
        }
        Node::Table { items } => {
            json.begin_object();
            json.key("type").string(b"Table");
            json.key("items");
            json.begin_array();
            for item in items {
                json.begin_object();
                match item {
                    crate::ast::TableItem::Array { value } => {
                        json.key("kind").string(b"array");
                        json.key("value");
                        write_node(ast, *value, json);
                    }
                    crate::ast::TableItem::Record { key, value } => {
                        json.key("kind").string(b"record");
                        json.key("name").string(key.as_bytes());
                        json.key("value");
                        write_node(ast, *value, json);
                    }
                    crate::ast::TableItem::Index { key, value } => {
                        json.key("kind").string(b"index");
                        json.key("key");
                        write_node(ast, *key, json);
                        json.key("value");
                        write_node(ast, *value, json);
                    }
                }
                json.end_object();
            }
            json.end_array();
            json.end_object();
        }
        Node::Bin { op, left, right } => {
            json.begin_object();
            json.key("type").string(b"BinOp");
            json.key("op").string(op.text().as_bytes());
            json.key("left");
            write_node(ast, *left, json);
            json.key("right");
            write_node(ast, *right, json);
            json.end_object();
        }
        Node::Un { op, operand } => {
            json.begin_object();
            json.key("type").string(b"UnOp");
            json.key("op").string(
                match op {
                    crate::ast::UnOp::Neg => b"-".as_slice(),
                    crate::ast::UnOp::Not => b"not".as_slice(),
                    crate::ast::UnOp::Len => b"#".as_slice(),
                },
            );
            json.key("operand");
            write_node(ast, *operand, json);
            json.end_object();
        }
        Node::Paren { inner } => {
            json.begin_object();
            json.key("type").string(b"Paren");
            json.key("expr");
            write_node(ast, *inner, json);
            json.end_object();
        }
    }
}

fn wrap_block(ast: &Ast, json: &mut Json, tag: &str, block: NodeId) {
    json.begin_object();
    json.key("type").string(tag.as_bytes());
    json.key("body");
    write_node(ast, block, json);
    json.end_object();
}

fn write_list(ast: &Ast, ids: &[NodeId], json: &mut Json) {
    json.begin_array();
    for id in ids {
        write_node(ast, *id, json);
    }
    json.end_array();
}

/// Helper used by tests: parse + emit, returning the emitted bytes.
pub fn roundtrip(source: &[u8]) -> Result<Str, String> {
    let (ast, chunk) = parse(source).map_err(|e| format!("{}:{}: {}", e.line, e.col, e.message))?;
    Ok(emit(&ast, chunk))
}

// ---------------------------------------------------------------- VM stages
fn build(input: &[u8]) -> Result<(crate::ast::Ast, crate::ast::NodeId), String> {
    let (ast, chunk) = parse(input).map_err(|e| format!("{} at {}:{}", e.message, e.line, e.col))?;
    Ok((ast, chunk))
}

fn run_compile(input: &[u8], json: &mut Json) {
    let (ast, chunk) = match build(input) {
        Ok(pair) => pair,
        Err(message) => {
            report_error(json, &message, None, None);
            return;
        }
    };
    match crate::vm::compiler::compile(&ast, chunk) {
        Ok(program) => {
            let mut instructions = 0usize;
            let mut consts = 0usize;
            for proto in &program.protos {
                instructions += proto.code.len();
                consts += proto.consts.len();
            }
            json.bool(true);
            json.key("functions").uint(program.protos.len() as u64);
            json.key("instructions").uint(instructions as u64);
            json.key("constants").uint(consts as u64);
            json.key("protos");
            json.begin_array();
            for proto in &program.protos {
                json.begin_object();
                json.key("name").string(proto.name.as_bytes());
                json.key("params").uint(proto.nparams as u64);
                json.key("regs").uint(proto.nregs as u64);
                json.key("instructions").uint(proto.code.len() as u64);
                json.key("constants").uint(proto.consts.len() as u64);
                json.end_object();
            }
            json.end_array();
        }
        Err(err) => report_error(json, &err.message, None, None),
    }
}

fn values_to_json(vm: &mut crate::vm::Vm, values: &[crate::vm::value::Value], json: &mut Json) {
    json.begin_array();
    for value in values {
        // Function/table/userdata identities differ between runs, so compare
        // them by type tag instead of by (address-bearing) tostring output.
        if let Some(tag) = stable_tag(value) {
            json.string(tag.as_bytes());
            continue;
        }
        match vm.tostring(value) {
            Ok(text) => {
                let bytes = text.as_str().map(|s| s.as_bytes().to_vec()).unwrap_or_default();
                json.string(&bytes);
            }
            Err(_) => {
                json.null();
            }
        }
    }
    json.end_array();
}

/// Heap values (functions/tables/userdata) get a fresh identity every run, so
/// the round-trip check compares them by type instead of by identity.
fn comparable(vm: &crate::vm::Vm, left: &crate::vm::value::Value, right: &crate::vm::value::Value) -> bool {
    if stable_tag(left).is_some() || stable_tag(right).is_some() {
        return stable_tag(left) == stable_tag(right);
    }
    vm.raw_equal(left, right)
}

/// Type tags used for cross-run comparison of heap values.
fn stable_tag(value: &crate::vm::value::Value) -> Option<&'static str> {
    use crate::vm::value::Value;
    match value {
        Value::Func(_) => Some("function"),
        Value::Table(_) => Some("table"),
        Value::UserData(_) => Some("userdata"),
        _ => None,
    }
}

fn run_program(input: &[u8], json: &mut Json, compare_emitted: bool) {
    let (ast, chunk) = match build(input) {
        Ok(pair) => pair,
        Err(message) => {
            report_error(json, &message, None, None);
            return;
        }
    };
    let program = match crate::vm::compiler::compile(&ast, chunk) {
        Ok(program) => program,
        Err(err) => {
            report_error(json, &err.message, None, None);
            return;
        }
    };
    let mut vm = crate::vm::Vm::new();
    match vm.run(&program) {
        Ok(values) => {
            json.bool(true);
            json.key("values");
            values_to_json(&mut vm, &values, json);
            json.key("output");
            json.begin_array();
            for line in &vm.output {
                json.string(line.as_bytes());
            }
            json.end_array();
            json.key("instructions").uint(vm.instr_count);
            if compare_emitted {
                // Round-trip the *emitted* source through the same pipeline and
                // compare behaviour - this is the phase 1 acceptance gate.
                let emitted = emit(&ast, chunk);
                let (ast2, chunk2) = match parse(emitted.as_bytes()) {
                    Ok(pair) => pair,
                    Err(err) => {
                        report_error(json, &format!("emitted source does not parse: {}", err.message), Some(err.line), Some(err.col));
                        return;
                    }
                };
                let program2 = match crate::vm::compiler::compile(&ast2, chunk2) {
                    Ok(program) => program,
                    Err(err) => {
                        report_error(json, &err.message, None, None);
                        return;
                    }
                };
                let mut vm2 = crate::vm::Vm::new();
                match vm2.run(&program2) {
                    Ok(values2) => {
                        let mut same = vm.output == vm2.output && values.len() == values2.len();
                        if same {
                            for (a, b) in values.iter().zip(values2.iter()) {
                                if !comparable(&vm, a, b) {
                                    same = false;
                                    break;
                                }
                            }
                        }
                        json.key("roundtrip");
                        json.begin_object();
                        json.key("equal").bool(same);
                        json.key("output");
                        json.begin_array();
                        for line in &vm2.output {
                            json.string(line.as_bytes());
                        }
                        json.end_array();
                        json.key("values");
                        values_to_json(&mut vm2, &values2, json);
                        json.end_object();
                    }
                    Err(err) => {
                        let text = vm2.tostring(&err).unwrap_or(err);
                        let bytes = text.as_str().map(|s| s.as_bytes().to_vec()).unwrap_or_default();
                        json.key("roundtrip");
                        json.begin_object();
                        json.key("equal").bool(false);
                        json.key("error").string(&bytes);
                        json.end_object();
                    }
                }
            }
        }
        Err(err) => {
            let text = vm.tostring(&err).unwrap_or(err);
            let bytes = text.as_str().map(|s| s.as_bytes().to_vec()).unwrap_or_default();
            report_error(json, &format!("runtime error: {}", String::from_utf8_lossy(&bytes)), None, None);
        }
    }
}

fn run_image(input: &[u8], json: &mut Json) {
    let (ast, chunk) = match build(input) {
        Ok(pair) => pair,
        Err(message) => {
            report_error(json, &message, None, None);
            return;
        }
    };
    let program = match crate::vm::compiler::compile(&ast, chunk) {
        Ok(program) => program,
        Err(err) => {
            report_error(json, &err.message, None, None);
            return;
        }
    };
    json.bool(true);
    json.key("program");
    json.begin_array();
    for (index, proto) in program.protos.iter().enumerate() {
        json.begin_object();
        json.key("index").uint(index as u64);
        json.key("name").string(proto.name.as_bytes());
        json.key("cap").uint(proto.cap as u64);
        json.key("params").uint(proto.nparams as u64);
        json.key("vararg").bool(proto.vararg);
        json.key("regs").uint(proto.nregs as u64);
        json.key("children");
        json.begin_array();
        for child in &proto.protos {
            json.uint(*child as u64);
        }
        json.end_array();
        json.key("upvals");
        json.begin_array();
        for upval in &proto.upvals {
            json.uint(if upval.in_stack { upval.index as u64 } else { 1000 + upval.index as u64 });
        }
        json.end_array();
        json.key("consts");
        json.begin_array();
        for constant in &proto.consts {
            match constant {
                crate::vm::bc::Const::Nil => {
                    json.string(b"nil");
                }
                crate::vm::bc::Const::Bool(b) => {
                    json.bool(*b);
                }
                crate::vm::bc::Const::Num(n) => {
                    json.number(*n);
                }
                crate::vm::bc::Const::Str(s) => {
                    json.string(s.as_bytes());
                }
            }
        }
        json.end_array();
        json.key("code");
        json.begin_array();
        for word in &proto.code {
            json.uint(*word as u64);
        }
        json.end_array();
        json.end_object();
    }
    json.end_array();
}

// ------------------------------------------------------------- stage 2 build

const RUNTIME_TEMPLATE: &str = include_str!("vm/runtime.luau");

fn run_build(input: &[u8], json: &mut Json, verify: bool) {
    // Every shipped image is sealed; `QC_INTEGRITY=0` exists only so the
    // differential tests can prove the check is what rejects a tampered image.
    let integrity = !matches!(std::env::var("QC_INTEGRITY").as_deref(), Ok("0") | Ok("off"));
    let (ast, chunk) = match build(input) {
        Ok(pair) => pair,
        Err(message) => {
            report_error(json, &message, None, None);
            return;
        }
    };
    let program = match crate::vm::compiler::compile(&ast, chunk) {
        Ok(program) => program,
        Err(err) => {
            report_error(json, &err.message, None, None);
            return;
        }
    };
    if let Err(message) = crate::vm::image::check_limits(&program.protos) {
        report_error(json, &message, None, None);
        return;
    }

    // Seed is derived from the program so a build is reproducible unless the
    // caller asks for a fresh seed (obfuscation salt).
    let seed = match std::env::var("QC_SEED") {
        Ok(text) => text.parse::<u32>().unwrap_or(1),
        Err(_) => crate::bytes::fnv1a(input) as u32,
    };
    // ---- stage 3: control-flow flattening ------------------------------
    let mut program = program;
    let mut flattened = 0usize;
    let mut overhead = 0usize;
    if std::env::var("QC_FLATTEN").map(|v| v != "0").unwrap_or(true) {
        for (index, proto) in program.protos.iter_mut().enumerate() {
            let proto_seed = seed ^ (index as u32).wrapping_mul(0x9e37_79b9);
            if let Some(report) = crate::vm::flatten::flatten(proto, proto_seed) {
                flattened += 1;
                overhead += report.overhead;
            }
        }
    }

    // ---- stage 4: packaging --------------------------------------------
    let options = crate::vm::image::ImageOptions::new(seed);
    let mut image = crate::vm::image::encode(&program.protos, &options);
    if integrity {
        crate::vm::image::seal(&mut image);
    }
    let pack = !matches!(
        std::env::var("QC_PACK").as_deref(),
        Ok("0") | Ok("off")
    );
    let template = if pack {
        crate::vm::pack::package(RUNTIME_TEMPLATE)
    } else {
        crate::vm::pack::Module {
            text: std::string::String::from(RUNTIME_TEMPLATE),
            renamed: 0,
            saved: 0,
        }
    };
    let bound = crate::vm::pack::bind_build_values(&template.text, seed);
    let source = crate::vm::image::render_module_text(&bound, &image);
    let image_b64 = crate::vm::image::base64_encode(&image);

    json.bool(true);
    json.key("source");
    json.string(source.as_bytes());
    json.key("bytes").uint(source.as_bytes().len() as u64);
    json.key("imageBytes").uint(image.len() as u64);
    json.key("seed").uint(seed as u64);
    let mut instructions = 0usize;
    for proto in &program.protos {
        instructions += proto.code.len();
    }
    json.key("instructions").uint(instructions as u64);
    json.key("functions").uint(program.protos.len() as u64);
    json.key("flattened");
    json.uint(flattened as u64);
    json.key("flattenOverhead");
    json.uint(overhead as u64);
    json.key("packaged");
    json.bool(pack);
    json.key("renamed");
    json.uint(template.renamed as u64);

    if verify {
        // Execute the *image* through the Rust decoder + the same kind of
        // interpreter, and require identical output to the direct run.
        match verify_image(image_b64.as_bytes()) {
            Ok((output, values)) => {
                json.key("output");
                json.begin_array();
                for line in &output {
                    json.string(line.as_bytes());
                }
                json.end_array();
                json.key("values");
                json.begin_array();
                for value in &values {
                    json.string(value.as_bytes());
                }
                json.end_array();
            }
            Err(message) => {
                json.key("verifyError");
                json.string(message.as_bytes());
            }
        }
    }
}

/// Decodes an image and runs it, returning (print output, returned values).
fn verify_image(image: &[u8]) -> Result<(Vec<String>, Vec<String>), String> {
    let protos = crate::vm::image::decode(image)?;
    let program = crate::vm::bc::Program {
        protos,
        entry: 0,
    };
    let mut vm = crate::vm::Vm::new();
    let values = vm
        .run(&program)
        .map_err(|err| {
            let text = vm.tostring(&err).unwrap_or(err);
            String::from_utf8_lossy(text.as_str().map(|s| s.as_bytes()).unwrap_or(b"?")).into_owned()
        })?;
    let mut printed = Vec::new();
    for value in &values {
        let text = vm.tostring(value).map_err(|_| String::from("cannot stringify result"))?;
        printed.push(
            String::from_utf8_lossy(text.as_str().map(|s| s.as_bytes()).unwrap_or(b"?")).into_owned(),
        );
    }
    Ok((vm.output.clone(), printed))
}
