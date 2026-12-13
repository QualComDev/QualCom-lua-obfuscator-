//! Luau emitter.
//!
//! Mirrors `src/Emit/Emitter.js` rule for rule. The invariant every later pass
//! is checked against:
//!
//!     emit(parse(emit(parse(src)))) == emit(parse(src))
//!
//! Precedence table and the `--` / statement-ambiguity traps are handled here.

use crate::ast::{Ast, BinOp, Node, NodeId, TableItem, UnOp};
use crate::bytes::Str;
use std::format;
use std::string::String;
use std::vec::Vec;

const PREC_OR: u8 = 1;
const PREC_AND: u8 = 2;
const PREC_CMP: u8 = 3;
const PREC_CONCAT: u8 = 4;
const PREC_ADD: u8 = 5;
const PREC_MUL: u8 = 6;
const PREC_UNARY: u8 = 7;
const PREC_POW: u8 = 8;
const PREC_SUFFIX: u8 = 9;

pub fn bin_prec(op: BinOp) -> u8 {
    match op {
        BinOp::Or => PREC_OR,
        BinOp::And => PREC_AND,
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne => PREC_CMP,
        BinOp::Concat => PREC_CONCAT,
        BinOp::Add | BinOp::Sub => PREC_ADD,
        BinOp::Mul | BinOp::Div | BinOp::IDiv | BinOp::Mod => PREC_MUL,
        BinOp::Pow => PREC_POW,
    }
}

fn right_assoc(op: BinOp) -> bool {
    matches!(op, BinOp::Concat | BinOp::Pow)
}

pub struct Emitter<'a> {
    ast: &'a Ast,
    out: Str,
    indent: usize,
    /// One statement per line (false while printing nested function bodies).
    multiline: bool,
}

impl<'a> Emitter<'a> {
    pub fn new(ast: &'a Ast) -> Emitter<'a> {
        Emitter {
            ast,
            out: Str::new(),
            indent: 0,
            multiline: true,
        }
    }

    pub fn emit_chunk(mut self, chunk: NodeId) -> Str {
        let block = match self.ast.get(chunk) {
            Node::Chunk { block } => *block,
            _ => panic!("emit_chunk expects a Chunk node"),
        };
        self.emit_block(block);
        if !self.out.0.ends_with(b"\n") {
            self.out.push(b'\n');
        }
        self.out
    }

    fn line_start(&mut self) {
        if self.multiline {
            for _ in 0..self.indent {
                self.out.push_bytes(b"  ");
            }
        }
    }

    fn newline(&mut self) {
        if self.multiline {
            self.out.push(b'\n');
        } else {
            self.out.push(b' ');
        }
    }

    fn emit_block(&mut self, block: NodeId) {
        let stats: Vec<NodeId> = self.ast.block_stats(block).to_vec();
        for stat in stats {
            let before = self.out.len();
            let wrote_inline = self.emit_stat(stat);
            if wrote_inline {
                if self.multiline {
                    // Statement text was appended raw; add terminator.
                    self.out.push(b'\n');
                } else {
                    self.out.push(b' ');
                }
            }
            if self.out.len() == before && !wrote_inline {
                continue;
            }
        }
    }

    /// Emits one statement. Returns `true` when the caller must add a newline.
    fn emit_stat(&mut self, id: NodeId) -> bool {
        match self.ast.get(id).clone() {
            Node::TypeDecl { .. } => false,
            Node::Local { names, values } => {
                self.line_start();
                self.out.push_bytes(b"local ");
                for (i, name) in names.iter().enumerate() {
                    if i > 0 {
                        self.out.push_bytes(b", ");
                    }
                    self.out.push_bytes(name.name.as_bytes());
                    if let Some(attr) = &name.attribute {
                        self.out.push_bytes(b" <");
                        self.out.push_bytes(attr.as_bytes());
                        self.out.push(b'>');
                    }
                }
                if !values.is_empty() {
                    self.out.push_bytes(b" = ");
                    self.emit_expr_list(&values);
                }
                true
            }
            Node::Assign {
                targets,
                values,
                op,
            } => {
                self.line_start();
                for (i, target) in targets.iter().enumerate() {
                    if i > 0 {
                        self.out.push_bytes(b", ");
                    }
                    self.expr(*target, 0);
                }
                if let Some(op) = op {
                    self.out.push(b' ');
                    self.out.push_bytes(op.text().as_bytes());
                    self.out.push(b'=');
                    self.out.push(b' ');
                    // `a.b -= 1` must not read `a . b`, so the target prints
                    // with suffix precedence; nothing else changes.
                    self.expr(values[0], 0);
                } else {
                    self.out.push_bytes(b" = ");
                    self.emit_expr_list(&values);
                }
                true
            }
            Node::CallStat { call } => {
                self.line_start();
                self.expr(call, 0);
                true
            }
            Node::Do { block } => {
                self.line_start();
                self.out.push_bytes(b"do");
                self.newline();
                self.indent += 1;
                self.emit_block(block);
                self.indent -= 1;
                self.line_start();
                self.out.push_bytes(b"end");
                true
            }
            Node::While { cond, block } => {
                self.line_start();
                self.out.push_bytes(b"while ");
                self.expr(cond, 0);
                self.out.push_bytes(b" do");
                self.newline();
                self.indent += 1;
                self.emit_block(block);
                self.indent -= 1;
                self.line_start();
                self.out.push_bytes(b"end");
                true
            }
            Node::Repeat { block, cond } => {
                self.line_start();
                self.out.push_bytes(b"repeat");
                self.newline();
                self.indent += 1;
                self.emit_block(block);
                self.indent -= 1;
                self.line_start();
                self.out.push_bytes(b"until ");
                self.expr(cond, 0);
                true
            }
            Node::If {
                branches,
                else_block,
            } => {
                for (i, branch) in branches.iter().enumerate() {
                    self.line_start();
                    self.out.push_bytes(if i == 0 { b"if " } else { b"elseif " });
                    self.expr(branch.cond, 0);
                    self.out.push_bytes(b" then");
                    self.newline();
                    self.indent += 1;
                    self.emit_block(branch.body);
                    self.indent -= 1;
                }
                if let Some(else_block) = else_block {
                    self.line_start();
                    self.out.push_bytes(b"else");
                    self.newline();
                    self.indent += 1;
                    self.emit_block(else_block);
                    self.indent -= 1;
                }
                self.line_start();
                self.out.push_bytes(b"end");
                true
            }
            Node::NumericFor {
                var,
                start,
                stop,
                step,
                block,
            } => {
                self.line_start();
                self.out.push_bytes(b"for ");
                self.out.push_bytes(var.as_bytes());
                self.out.push_bytes(b" = ");
                self.expr(start, 0);
                self.out.push_bytes(b", ");
                self.expr(stop, 0);
                if let Some(step) = step {
                    self.out.push_bytes(b", ");
                    self.expr(step, 0);
                }
                self.out.push_bytes(b" do");
                self.newline();
                self.indent += 1;
                self.emit_block(block);
                self.indent -= 1;
                self.line_start();
                self.out.push_bytes(b"end");
                true
            }
            Node::GenericFor { vars, exprs, block } => {
                self.line_start();
                self.out.push_bytes(b"for ");
                for (i, var) in vars.iter().enumerate() {
                    if i > 0 {
                        self.out.push_bytes(b", ");
                    }
                    self.out.push_bytes(var.as_bytes());
                }
                self.out.push_bytes(b" in ");
                self.emit_expr_list(&exprs);
                self.out.push_bytes(b" do");
                self.newline();
                self.indent += 1;
                self.emit_block(block);
                self.indent -= 1;
                self.line_start();
                self.out.push_bytes(b"end");
                true
            }
            Node::FunctionDecl {
                target,
                is_method,
                func,
            } => {
                self.line_start();
                self.out.push_bytes(b"function ");
                self.emit_function_target(target, is_method);
                self.emit_function_body(func);
                true
            }
            Node::LocalFunction { name, func } => {
                self.line_start();
                self.out.push_bytes(b"local function ");
                self.out.push_bytes(name.as_bytes());
                self.emit_function_body(func);
                true
            }
            Node::Return { values } => {
                self.line_start();
                self.out.push_bytes(b"return");
                if !values.is_empty() {
                    self.out.push(b' ');
                    self.emit_expr_list(&values);
                }
                true
            }
            Node::Break => {
                self.line_start();
                self.out.push_bytes(b"break");
                true
            }
            Node::Continue => {
                self.line_start();
                self.out.push_bytes(b"continue");
                true
            }
            other => panic!("emit_stat: unexpected node {:?}", other.tag()),
        }
    }

    fn emit_function_target(&mut self, target: NodeId, _is_method: bool) {
        // Dotted paths print without the intermediate suffix rules.
        let mut segments: Vec<Str> = Vec::new();
        let mut cursor = target;
        loop {
            match self.ast.get(cursor) {
                Node::Field { obj, name } => {
                    segments.push(name.clone());
                    cursor = *obj;
                }
                Node::Name { name } => {
                    segments.push(name.clone());
                    break;
                }
                _ => {
                    // Fall back to the generic printer.
                    self.expr(target, PREC_SUFFIX);
                    return;
                }
            }
            if cursor == crate::ast::NIL_ID {
                break;
            }
        }
        segments.reverse();
        for (i, segment) in segments.iter().enumerate() {
            if i > 0 {
                self.out.push(b'.');
            }
            self.out.push_bytes(segment.as_bytes());
        }
    }

    fn emit_function_body(&mut self, func: NodeId) {
        let (params, vararg, block) = match self.ast.get(func) {
            Node::FunctionExpr {
                params,
                vararg,
                block,
            } => (params.clone(), *vararg, *block),
            _ => panic!("emit_function_body expects a FunctionExpr"),
        };
        self.out.push(b'(');
        for (i, param) in params.iter().enumerate() {
            if i > 0 {
                self.out.push_bytes(b", ");
            }
            self.out.push_bytes(param.as_bytes());
        }
        if vararg {
            if !params.is_empty() {
                self.out.push_bytes(b", ");
            }
            self.out.push_bytes(b"...");
        }
        self.out.push(b')');
        self.newline();
        self.indent += 1;
        self.emit_block(block);
        self.indent -= 1;
        self.line_start();
        self.out.push_bytes(b"end");
    }

    fn emit_expr_list(&mut self, list: &[NodeId]) {
        for (i, id) in list.iter().enumerate() {
            if i > 0 {
                self.out.push_bytes(b", ");
            }
            self.expr(*id, 0);
        }
    }

    fn expr(&mut self, id: NodeId, min_prec: u8) {
        match self.ast.get(id).clone() {
            Node::Nil => self.out.push_bytes(b"nil"),
            Node::True => self.out.push_bytes(b"true"),
            Node::False => self.out.push_bytes(b"false"),
            Node::Vararg => self.out.push_bytes(b"..."),
            Node::Number { value } => {
                let text = number_literal(value);
                self.out.push_bytes(text.as_bytes());
            }
            Node::Str { value } => {
                let text = string_literal(&value.0);
                self.out.push_bytes(text.as_bytes());
            }
            Node::Name { name } => self.out.push_bytes(name.as_bytes()),
            Node::Field { obj, name } => {
                self.expr(obj, PREC_SUFFIX);
                self.out.push(b'.');
                self.out.push_bytes(name.as_bytes());
            }
            Node::Index { obj, key } => {
                self.expr(obj, PREC_SUFFIX);
                self.out.push(b'[');
                self.expr(key, 0);
                self.out.push(b']');
            }
            Node::Call { callee, args } => {
                self.prefix_expr(callee);
                self.out.push(b'(');
                self.emit_expr_list(&args);
                self.out.push(b')');
            }
            Node::MethodCall { obj, name, args } => {
                self.prefix_expr(obj);
                self.out.push(b':');
                self.out.push_bytes(name.as_bytes());
                self.out.push(b'(');
                self.emit_expr_list(&args);
                self.out.push(b')');
            }
            Node::FunctionExpr { .. } => {
                let multiline = self.multiline;
                let indent = self.indent;
                self.multiline = false;
                self.indent = 0;
                self.out.push_bytes(b"function");
                self.emit_function_body(id);
                self.multiline = multiline;
                self.indent = indent;
            }
            Node::Table { items } => {
                self.out.push(b'{');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.out.push_bytes(b", ");
                    }
                    match item {
                        TableItem::Array { value } => self.expr(*value, 0),
                        TableItem::Record { key, value } => {
                            self.out.push_bytes(key.as_bytes());
                            self.out.push_bytes(b" = ");
                            self.expr(*value, 0);
                        }
                        TableItem::Index { key, value } => {
                            self.out.push(b'[');
                            self.expr(*key, 0);
                            self.out.push_bytes(b"] = ");
                            self.expr(*value, 0);
                        }
                    }
                }
                self.out.push(b'}');
            }
            Node::Paren { inner } => {
                self.out.push(b'(');
                self.expr(inner, 0);
                self.out.push(b')');
            }
            Node::Interp { parts } => {
                if parts.is_empty() {
                    self.out.push_bytes(b"\"\"");
                    return;
                }
                let mut first = true;
                for part in &parts {
                    let needs_concat = !first;
                    if needs_concat {
                        self.out.push_bytes(b" .. ");
                    }
                    match part {
                        crate::ast::InterpPartExpr::Text(text) => {
                            let literal = string_literal(&text.0);
                            self.out.push_bytes(literal.as_bytes());
                        }
                        crate::ast::InterpPartExpr::Expr(inner) => {
                            self.out.push_bytes(b"tostring(");
                            self.expr(*inner, 0);
                            self.out.push(b')');
                        }
                    }
                    first = false;
                }
            }
            Node::Un { op, operand } => match op {
                UnOp::Not => {
                    self.out.push_bytes(b"not ");
                    self.expr(operand, PREC_UNARY);
                }
                UnOp::Neg => {
                    self.out.push(b'-');
                    let starts_negative = matches!(self.ast.get(operand), Node::Un { op: UnOp::Neg, .. })
                        || matches!(self.ast.get(operand), Node::Number { value } if *value < 0.0 || (*value == 0.0 && value.is_sign_negative()));
                    if starts_negative {
                        self.out.push(b' ');
                    }
                    self.expr(operand, PREC_UNARY);
                }
                UnOp::Len => {
                    self.out.push(b'#');
                    self.expr(operand, PREC_UNARY);
                }
            },
            Node::Bin { op, left, right } => {
                let prec = bin_prec(op);
                let need_parens = prec < min_prec;
                if need_parens {
                    self.out.push(b'(');
                }
                let left_min = if right_assoc(op) { prec + 1 } else { prec };
                let right_min = if right_assoc(op) { prec } else { prec + 1 };
                self.expr(left, left_min);
                self.out.push(b' ');
                self.out.push_bytes(op.text().as_bytes());
                self.out.push(b' ');
                self.expr(right, right_min);
                if need_parens {
                    self.out.push(b')');
                }
            }
            other => panic!("expr: unexpected node {:?}", other.tag()),
        }
    }

    fn prefix_expr(&mut self, id: NodeId) {
        let node = self.ast.get(id);
        if node.is_prefix_expr() {
            self.expr(id, PREC_SUFFIX);
        } else {
            self.out.push(b'(');
            self.expr(id, 0);
            self.out.push(b')');
        }
    }
}

/// Number literal that reparses to the identical double.
pub fn number_literal(value: f64) -> String {
    if value.is_nan() {
        return String::from("(0/0)");
    }
    if value == f64::INFINITY {
        return String::from("(1/0)");
    }
    if value == f64::NEG_INFINITY {
        return String::from("(-1/0)");
    }
    if value == 0.0 && value.is_sign_negative() {
        return String::from("(-0.0)");
    }
    if value.fract() == 0.0 && value.abs() < 1e16 {
        return format!("{}", value as i64);
    }
    let text = format!("{}", value);
    text
}

const SIMPLE_ESCAPES: &[(u8, &[u8])] = &[
    (b'\\', b"\\\\"),
    (b'\n', b"\\n"),
    (b'\r', b"\\r"),
    (b'\t', b"\\t"),
    (0, b"\\0"),
];

/// Byte string -> Luau string literal.
pub fn string_literal(bytes: &[u8]) -> String {
    let mut out = String::new();
    out.push('"');
    for &b in bytes {
        if let Some((_, replacement)) = SIMPLE_ESCAPES.iter().find(|(ch, _)| *ch == b) {
            out.push_str(&String::from_utf8_lossy(replacement));
            continue;
        }
        if b == b'"' {
            out.push_str("\\\"");
            continue;
        }
        if (0x20..0x7f).contains(&b) {
            out.push(b as char);
            continue;
        }
        // Decimal escapes: \0nn form keeps the following digits unambiguous.
        if b < 10 {
            out.push_str(&format!("\\00{}", b));
        } else if b < 100 {
            out.push_str(&format!("\\0{}", b));
        } else {
            out.push_str(&format!("\\{}", b));
        }
    }
    out.push('"');
    out
}

/// Emit a chunk back to Luau source.
pub fn emit(ast: &Ast, chunk: NodeId) -> Str {
    Emitter::new(ast).emit_chunk(chunk)
}
