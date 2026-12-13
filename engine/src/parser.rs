//! Luau recursive-descent parser producing an arena AST.
//!
//! Grammar notes:
//!   * full Luau dialect: compound assignment, `continue`, interpolated
//!     strings, type annotations (`local x: T`, `function f(): T`, `expr :: T`),
//!     generic parameters, `if ... then ... else` expressions.
//!   * type syntax is *skipped*, never executed; `TypeDecl` statements are kept
//!     in the AST so tooling can see them, and the emitter drops them.
//!   * precedence follows Lua 5.4 / Luau:
//!       or < and < comparison < .. < + - < * / // % < unary < ^

use crate::ast::{Ast, BinOp, IfBranch, InterpPartExpr, LocalName, Node, NodeId, TableItem, UnOp};
use crate::bytes::Str;
use crate::lexer::{lex, LexError};
use crate::token::{InterpPart, Tok, Token};
use std::format;
use std::string::String;
use std::vec::Vec;

pub struct ParseError {
    pub message: String,
    pub line: u32,
    pub col: u32,
}

type PResult<T> = Result<T, ParseError>;

pub struct Parser<'a> {
    tokens: &'a [Token],
    index: usize,
    pub ast: Ast,
}

/// Binding power of binary operators (left, right).
fn binding_power(kind: Tok) -> Option<(u8, u8)> {
    Some(match kind {
        Tok::Or => (1, 1),
        Tok::And => (2, 2),
        Tok::Less | Tok::Greater | Tok::LessEq | Tok::GreaterEq | Tok::NotEq | Tok::Eq => (3, 3),
        Tok::Concat => (5, 4),
        Tok::Plus | Tok::Minus => (6, 6),
        Tok::Star | Tok::Slash | Tok::DoubleSlash | Tok::Percent => (7, 7),
        Tok::Caret => (10, 9),
        _ => return None,
    })
}

const UNARY_POWER: u8 = 8;

fn block_end(kind: Tok) -> bool {
    matches!(kind, Tok::End | Tok::Else | Tok::Elseif | Tok::Until | Tok::Eof)
}

const COMPOUND: &[(Tok, BinOp)] = &[
    (Tok::PlusEq, BinOp::Add),
    (Tok::MinusEq, BinOp::Sub),
    (Tok::StarEq, BinOp::Mul),
    (Tok::SlashEq, BinOp::Div),
    (Tok::DoubleSlashEq, BinOp::IDiv),
    (Tok::PercentEq, BinOp::Mod),
    (Tok::CaretEq, BinOp::Pow),
    (Tok::ConcatEq, BinOp::Concat),
];

impl<'a> Parser<'a> {
    pub fn new(tokens: &'a [Token]) -> Parser<'a> {
        Parser {
            tokens,
            index: 0,
            ast: Ast::new(),
        }
    }

    fn tok(&self) -> &Token {
        &self.tokens[self.index.min(self.tokens.len() - 1)]
    }

    fn kind(&self) -> Tok {
        self.tok().kind
    }

    fn kind_at(&self, offset: usize) -> Tok {
        self.tokens[(self.index + offset).min(self.tokens.len() - 1)].kind
    }

    fn at(&self, kind: Tok) -> bool {
        self.kind() == kind
    }

    fn bump(&mut self) -> &Token {
        let token = &self.tokens[self.index.min(self.tokens.len() - 1)];
        if self.index < self.tokens.len() - 1 {
            self.index += 1;
        }
        token
    }

    fn accept(&mut self, kind: Tok) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: Tok) -> PResult<&Token> {
        if !self.at(kind) {
            let token = self.tok();
            return Err(ParseError {
                message: format!("expected {} near {}", kind.display(), describe(token)),
                line: token.line,
                col: token.col,
            });
        }
        Ok(self.bump())
    }

    fn error<T>(&self, message: &str) -> PResult<T> {
        let token = self.tok();
        Err(ParseError {
            message: String::from(message),
            line: token.line,
            col: token.col,
        })
    }

    // ------------------------------------------------------------ entry
    pub fn parse_chunk(&mut self) -> PResult<NodeId> {
        let block = self.parse_block()?;
        if !self.at(Tok::Eof) {
            let token = self.tok();
            return Err(ParseError {
                message: format!("unexpected {}", describe(token)),
                line: token.line,
                col: token.col,
            });
        }
        Ok(self.ast.push(Node::Chunk { block }))
    }

    fn parse_block(&mut self) -> PResult<NodeId> {
        let mut stats: Vec<NodeId> = Vec::new();
        while !block_end(self.kind()) {
            if let Some(id) = self.parse_statement()? {
                stats.push(id);
            }
            self.accept(Tok::Semicolon);
        }
        Ok(self.ast.push(Node::Block { stats }))
    }

    fn parse_statement(&mut self) -> PResult<Option<NodeId>> {
        match self.kind() {
            Tok::Semicolon => {
                self.bump();
                Ok(None)
            }
            Tok::Local => Ok(Some(self.parse_local()?)),
            Tok::Function => Ok(Some(self.parse_function_decl(false)?)),
            Tok::If => Ok(Some(self.parse_if()?)),
            Tok::While => Ok(Some(self.parse_while()?)),
            Tok::Repeat => Ok(Some(self.parse_repeat()?)),
            Tok::Do => {
                self.bump();
                let block = self.parse_block()?;
                self.expect(Tok::End)?;
                Ok(Some(self.ast.push(Node::Do { block })))
            }
            Tok::For => Ok(Some(self.parse_for()?)),
            Tok::Return => {
                self.bump();
                let mut values: Vec<NodeId> = Vec::new();
                if !block_end(self.kind()) && !self.at(Tok::Semicolon) {
                    values = self.parse_expr_list()?;
                }
                self.accept(Tok::Semicolon);
                Ok(Some(self.ast.push(Node::Return { values })))
            }
            Tok::Break => {
                self.bump();
                Ok(Some(self.ast.push(Node::Break)))
            }
            Tok::Continue => {
                self.bump();
                Ok(Some(self.ast.push(Node::Continue)))
            }
            Tok::Name if self.tok().text.as_bytes() == b"type" && self.kind_at(1) == Tok::Name && self.kind_at(2) == Tok::Assign => {
                Ok(Some(self.parse_type_decl(false)?))
            }
            Tok::Name if self.tok().text.as_bytes() == b"export" && self.kind_at(1) == Tok::Name => {
                // export type X = ...
                let save = self.index;
                self.bump();
                if self.tok().text.as_bytes() == b"type" && self.kind_at(1) == Tok::Name {
                    return Ok(Some(self.parse_type_decl(true)?));
                }
                self.index = save;
                Ok(Some(self.parse_expr_statement()?))
            }
            _ => Ok(Some(self.parse_expr_statement()?)),
        }
    }

    fn parse_type_decl(&mut self, exported: bool) -> PResult<NodeId> {
        self.bump(); // 'type'
        let name = self.expect(Tok::Name)?.text.clone();
        if self.at(Tok::Less) {
            self.skip_balanced(Tok::Less, Tok::Greater)?;
        }
        self.expect(Tok::Assign)?;
        self.skip_type();
        Ok(self.ast.push(Node::TypeDecl { name, exported }))
    }

    fn parse_expr_statement(&mut self) -> PResult<NodeId> {
        let first = self.parse_suffixed_expr()?;
        if self.at(Tok::Assign) || self.at(Tok::Comma) {
            let mut targets = std::vec![first];
            while self.accept(Tok::Comma) {
                targets.push(self.parse_suffixed_expr()?);
            }
            self.expect(Tok::Assign)?;
            let values = self.parse_expr_list()?;
            for &target in &targets {
                if !self.ast.get(target).is_prefix_expr() || matches!(self.ast.get(target), Node::Call { .. } | Node::MethodCall { .. } | Node::Paren { .. }) {
                    return self.error("cannot assign to this expression");
                }
            }
            return Ok(self.ast.push(Node::Assign {
                targets,
                values,
                op: None,
            }));
        }
        for (kind, op) in COMPOUND {
            if self.at(*kind) {
                let op = *op;
                self.bump();
                let value = self.parse_expr(0)?;
                if matches!(self.ast.get(first), Node::Call { .. } | Node::MethodCall { .. } | Node::Paren { .. } | Node::Field { .. } | Node::Name { .. } | Node::Index { .. }) {
                    return Ok(self.ast.push(Node::Assign {
                        targets: std::vec![first],
                        values: std::vec![value],
                        op: Some(op),
                    }));
                }
                return self.error("cannot assign to this expression");
            }
        }
        match self.ast.get(first) {
            Node::Call { .. } | Node::MethodCall { .. } => Ok(self.ast.push(Node::CallStat { call: first })),
            _ => self.error("syntax error: expression is not a statement"),
        }
    }

    fn parse_local(&mut self) -> PResult<NodeId> {
        self.bump(); // local
        if self.at(Tok::Function) {
            return self.parse_function_decl(true);
        }

        let mut names: Vec<LocalName> = Vec::new();
        loop {
            let name = self.expect(Tok::Name)?.text.clone();
            let mut attribute = None;
            if self.at(Tok::Less) && self.kind_at(1) == Tok::Name {
                let save = self.index;
                self.bump();
                let word = self.tok().text.clone();
                if self.at(Tok::Name) && (word.as_bytes() == b"const" || word.as_bytes() == b"close") {
                    attribute = Some(word);
                    self.bump();
                    self.expect(Tok::Greater)?;
                } else {
                    self.index = save;
                }
            }
            if self.accept(Tok::Colon) {
                if self.at(Tok::Less) {
                    self.skip_balanced(Tok::Less, Tok::Greater)?;
                }
                self.skip_type();
            }
            names.push(LocalName { name, attribute });
            if !self.accept(Tok::Comma) {
                break;
            }
        }

        let mut values: Vec<NodeId> = Vec::new();
        if self.accept(Tok::Assign) {
            values = self.parse_expr_list()?;
        }
        Ok(self.ast.push(Node::Local { names, values }))
    }

    fn parse_function_decl(&mut self, is_local: bool) -> PResult<NodeId> {
        self.bump(); // function
        if is_local {
            let name = self.expect(Tok::Name)?.text.clone();
            if self.at(Tok::Less) {
                self.skip_balanced(Tok::Less, Tok::Greater)?;
            }
            let func = self.parse_function_body(false)?;
            return Ok(self.ast.push(Node::LocalFunction { name, func }));
        }

        let base = self.expect(Tok::Name)?.text.clone();
        let mut target = self.ast.push(Node::Name { name: base });
        let mut is_method = false;
        if self.at(Tok::Less) {
            self.skip_balanced(Tok::Less, Tok::Greater)?;
        }
        loop {
            if self.accept(Tok::Dot) {
                let name = self.expect(Tok::Name)?.text.clone();
                target = self.ast.push(Node::Field { obj: target, name });
                continue;
            }
            if self.accept(Tok::Colon) {
                let name = self.expect(Tok::Name)?.text.clone();
                target = self.ast.push(Node::Field { obj: target, name });
                is_method = true;
            }
            break;
        }
        let func = self.parse_function_body(is_method)?;
        Ok(self.ast.push(Node::FunctionDecl {
            target,
            is_method,
            func,
        }))
    }

    fn parse_function_body(&mut self, is_method: bool) -> PResult<NodeId> {
        let mut params: Vec<Str> = Vec::new();
        if is_method {
            params.push(Str::from_str("self"));
        }
        let mut vararg = false;
        if self.at(Tok::Less) {
            self.skip_balanced(Tok::Less, Tok::Greater)?;
        }
        self.expect(Tok::LParen)?;
        if !self.at(Tok::RParen) {
            loop {
                if self.accept(Tok::Ellipsis) {
                    vararg = true;
                    break;
                }
                params.push(self.expect(Tok::Name)?.text.clone());
                if self.accept(Tok::Colon) {
                    if self.at(Tok::Less) {
                        self.skip_balanced(Tok::Less, Tok::Greater)?;
                    }
                    self.skip_type();
                }
                if !self.accept(Tok::Comma) {
                    break;
                }
            }
        }
        self.expect(Tok::RParen)?;
        if self.accept(Tok::Colon) {
            if self.at(Tok::Less) {
                self.skip_balanced(Tok::Less, Tok::Greater)?;
            }
            self.skip_type();
        }
        let block = self.parse_block()?;
        self.expect(Tok::End)?;
        Ok(self.ast.push(Node::FunctionExpr {
            params,
            vararg,
            block,
        }))
    }

    fn parse_if(&mut self) -> PResult<NodeId> {
        self.bump(); // if
        let mut branches: Vec<IfBranch> = Vec::new();
        let mut else_block = None;
        loop {
            let cond = self.parse_expr(0)?;
            self.expect(Tok::Then)?;
            let body = self.parse_block()?;
            branches.push(IfBranch { cond, body });
            if self.accept(Tok::Elseif) {
                continue;
            }
            if self.accept(Tok::Else) {
                else_block = Some(self.parse_block()?);
            }
            break;
        }
        self.expect(Tok::End)?;
        Ok(self.ast.push(Node::If {
            branches,
            else_block,
        }))
    }

    fn parse_while(&mut self) -> PResult<NodeId> {
        self.bump();
        let cond = self.parse_expr(0)?;
        self.expect(Tok::Do)?;
        let block = self.parse_block()?;
        self.expect(Tok::End)?;
        Ok(self.ast.push(Node::While { cond, block }))
    }

    fn parse_repeat(&mut self) -> PResult<NodeId> {
        self.bump();
        let block = self.parse_block()?;
        self.expect(Tok::Until)?;
        let cond = self.parse_expr(0)?;
        Ok(self.ast.push(Node::Repeat { block, cond }))
    }

    fn parse_for(&mut self) -> PResult<NodeId> {
        self.bump();
        let first = self.expect(Tok::Name)?.text.clone();
        if self.accept(Tok::Colon) {
            self.skip_type();
        }
        if self.accept(Tok::Assign) {
            let start = self.parse_expr(0)?;
            self.expect(Tok::Comma)?;
            let stop = self.parse_expr(0)?;
            let step = if self.accept(Tok::Comma) {
                Some(self.parse_expr(0)?)
            } else {
                None
            };
            self.expect(Tok::Do)?;
            let block = self.parse_block()?;
            self.expect(Tok::End)?;
            return Ok(self.ast.push(Node::NumericFor {
                var: first,
                start,
                stop,
                step,
                block,
            }));
        }

        let mut vars = std::vec![first];
        while self.accept(Tok::Comma) {
            vars.push(self.expect(Tok::Name)?.text.clone());
            if self.accept(Tok::Colon) {
                self.skip_type();
            }
        }
        self.expect(Tok::In)?;
        let exprs = self.parse_expr_list()?;
        self.expect(Tok::Do)?;
        let block = self.parse_block()?;
        self.expect(Tok::End)?;
        Ok(self.ast.push(Node::GenericFor {
            vars,
            exprs,
            block,
        }))
    }

    // ------------------------------------------------------- expressions
    fn parse_expr_list(&mut self) -> PResult<Vec<NodeId>> {
        let mut list = std::vec![self.parse_expr(0)?];
        while self.accept(Tok::Comma) {
            list.push(self.parse_expr(0)?);
        }
        Ok(list)
    }

    fn parse_expr(&mut self, limit: u8) -> PResult<NodeId> {
        let mut left = self.parse_unary()?;
        loop {
            let kind = self.kind();
            let (left_bp, right_bp) = match binding_power(kind) {
                Some(pair) => pair,
                None => break,
            };
            if left_bp <= limit {
                break;
            }
            self.bump();
            let op = BinOp::from_token(kind).expect("binding power implies operator");
            let right = self.parse_expr(right_bp)?;
            left = self.ast.push(Node::Bin { op, left, right });
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> PResult<NodeId> {
        let op = match self.kind() {
            Tok::Not => Some(UnOp::Not),
            Tok::Minus => Some(UnOp::Neg),
            Tok::Hash => Some(UnOp::Len),
            _ => None,
        };
        if let Some(op) = op {
            self.bump();
            let operand = self.parse_expr(UNARY_POWER)?;
            return Ok(self.ast.push(Node::Un { op, operand }));
        }
        self.parse_suffixed_expr()
    }

    fn parse_suffixed_expr(&mut self) -> PResult<NodeId> {
        let mut expr = self.parse_primary()?;
        loop {
            match self.kind() {
                Tok::Dot => {
                    self.bump();
                    let name = self.expect(Tok::Name)?.text.clone();
                    expr = self.ast.push(Node::Field { obj: expr, name });
                }
                Tok::LBracket => {
                    self.bump();
                    let key = self.parse_expr(0)?;
                    self.expect(Tok::RBracket)?;
                    expr = self.ast.push(Node::Index { obj: expr, key });
                }
                Tok::Colon => {
                    self.bump();
                    let name = self.expect(Tok::Name)?.text.clone();
                    let args = self.parse_call_args()?;
                    expr = self.ast.push(Node::MethodCall { obj: expr, name, args });
                }
                Tok::LParen | Tok::LBrace | Tok::String | Tok::Interp => {
                    let args = self.parse_call_args()?;
                    expr = self.ast.push(Node::Call { callee: expr, args });
                }
                Tok::DoubleColon => {
                    self.bump();
                    if self.at(Tok::Less) {
                        self.skip_balanced(Tok::Less, Tok::Greater)?;
                    }
                    self.skip_type();
                    // `expr :: T` is purely static; keep the inner expression.
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    fn parse_call_args(&mut self) -> PResult<Vec<NodeId>> {
        match self.kind() {
            Tok::LParen => {
                self.bump();
                let args = if self.at(Tok::RParen) {
                    Vec::new()
                } else {
                    self.parse_expr_list()?
                };
                self.expect(Tok::RParen)?;
                Ok(args)
            }
            Tok::LBrace => {
                let table = self.parse_table()?;
                Ok(std::vec![table])
            }
            Tok::String => {
                let token = self.bump();
                let value = token.text.clone();
                Ok(std::vec![self.ast.push(Node::Str { value })])
            }
            Tok::Interp => {
                let token = self.bump();
                let parts = token.parts.clone();
                let id = self.build_interp(parts)?;
                Ok(std::vec![id])
            }
            _ => self.error("expected function arguments"),
        }
    }

    fn build_interp(&mut self, parts: Vec<InterpPart>) -> PResult<NodeId> {
        let mut built: Vec<InterpPartExpr> = Vec::new();
        for part in parts {
            match part {
                InterpPart::Text(text) => built.push(InterpPartExpr::Text(text)),
                InterpPart::Expr(source) => {
                    let tokens = match lex(source.as_bytes()) {
                        Ok(tokens) => tokens,
                        Err(LexError {
                            message,
                            line,
                            col,
                        }) => {
                            return Err(ParseError {
                                message: format!("in interpolation: {}", message),
                                line,
                                col,
                            })
                        }
                    };
                    let mut sub = Parser::new(&tokens);
                    let id = sub.parse_expr(0)?;
                    if !sub.at(Tok::Eof) {
                        return sub.error("unexpected token in interpolation");
                    }
                    // Move the sub-parser arena into this one, offsetting ids.
                    let offset = self.ast.nodes.len() as NodeId;
                    let sub_nodes = core::mem::take(&mut sub.ast.nodes);
                    for node in sub_nodes {
                        self.ast.nodes.push(offset_node(node, offset));
                    }
                    built.push(InterpPartExpr::Expr(id + offset));
                }
            }
        }
        Ok(self.ast.push(Node::Interp { parts: built }))
    }

    fn parse_primary(&mut self) -> PResult<NodeId> {
        match self.kind() {
            Tok::Nil => {
                self.bump();
                Ok(self.ast.push(Node::Nil))
            }
            Tok::True => {
                self.bump();
                Ok(self.ast.push(Node::True))
            }
            Tok::False => {
                self.bump();
                Ok(self.ast.push(Node::False))
            }
            Tok::Ellipsis => {
                self.bump();
                Ok(self.ast.push(Node::Vararg))
            }
            Tok::Number => {
                let value = self.bump().number;
                Ok(self.ast.push(Node::Number { value }))
            }
            Tok::String => {
                let value = self.bump().text.clone();
                Ok(self.ast.push(Node::Str { value }))
            }
            Tok::Interp => {
                let parts = self.bump().parts.clone();
                self.build_interp(parts)
            }
            Tok::Name => {
                let token = self.tok();
                if token.text.as_bytes() == b"if" {
                    return self.parse_if_expr();
                }
                let name = self.bump().text.clone();
                Ok(self.ast.push(Node::Name { name }))
            }
            Tok::If => self.parse_if_expr(),
            Tok::Function => {
                self.bump();
                self.parse_function_body(false)
            }
            Tok::LBrace => self.parse_table(),
            Tok::LParen => {
                self.bump();
                let inner = self.parse_expr(0)?;
                self.expect(Tok::RParen)?;
                Ok(self.ast.push(Node::Paren { inner }))
            }
            _ => {
                let token = self.tok();
                Err(ParseError {
                    message: format!("unexpected {} in expression", describe(token)),
                    line: token.line,
                    col: token.col,
                })
            }
        }
    }

    fn parse_if_expr(&mut self) -> PResult<NodeId> {
        self.bump(); // if
        // If-expressions are lowered into an anonymous function call so the
        // emitter only has to understand statements.
        //   if c then a elseif d then b else e
        // becomes
        //   (function() if c then return a elseif d then return b else return e end end)()
        let mut branches: Vec<IfBranch> = Vec::new();
        #[allow(unused_assignments)]
        let mut else_value = crate::ast::NIL_ID;
        loop {
            let cond = self.parse_expr(0)?;
            if !self.at(Tok::Then) {
                // `if` used as a value name is not valid Luau, report clearly.
                return self.error("expected 'then' in if-expression");
            }
            self.bump();
            let value = self.parse_expr(0)?;
            let ret = self.ast.push(Node::Return { values: std::vec![value] });
            let block = self.ast.push(Node::Block { stats: std::vec![ret] });
            branches.push(IfBranch { cond, body: block });
            if self.at(Tok::Elseif) {
                self.bump();
                continue;
            }
            self.expect(Tok::Else)?;
            else_value = self.parse_expr(0)?;
            break;
        }
        let ret = self.ast.push(Node::Return { values: std::vec![else_value] });
        let else_block = self.ast.push(Node::Block { stats: std::vec![ret] });
        let if_stat = self.ast.push(Node::If {
            branches,
            else_block: Some(else_block),
        });
        let body = self.ast.push(Node::Block { stats: std::vec![if_stat] });
        let func = self.ast.push(Node::FunctionExpr {
            params: Vec::new(),
            vararg: false,
            block: body,
        });
        Ok(self.ast.push(Node::Call {
            callee: func,
            args: Vec::new(),
        }))
    }

    fn parse_table(&mut self) -> PResult<NodeId> {
        self.expect(Tok::LBrace)?;
        let mut items: Vec<TableItem> = Vec::new();
        while !self.at(Tok::RBrace) {
            if self.accept(Tok::LBracket) {
                let key = self.parse_expr(0)?;
                self.expect(Tok::RBracket)?;
                self.expect(Tok::Assign)?;
                let value = self.parse_expr(0)?;
                items.push(TableItem::Index { key, value });
            } else if self.at(Tok::Name) && self.kind_at(1) == Tok::Assign {
                let key = self.bump().text.clone();
                self.bump(); // '='
                let value = self.parse_expr(0)?;
                items.push(TableItem::Record { key, value });
            } else {
                let value = self.parse_expr(0)?;
                items.push(TableItem::Array { value });
            }
            if !self.accept(Tok::Comma) && !self.accept(Tok::Semicolon) {
                break;
            }
        }
        self.expect(Tok::RBrace)?;
        Ok(self.ast.push(Node::Table { items }))
    }

    // ------------------------------------------------------- type skipping
    fn skip_balanced(&mut self, open: Tok, close: Tok) -> PResult<()> {
        let mut depth = 0i32;
        loop {
            if self.at(Tok::Eof) {
                return self.error("unbalanced brackets in type");
            }
            if self.at(open) {
                depth += 1;
            } else if self.at(close) {
                depth -= 1;
                if depth == 0 {
                    self.bump();
                    return Ok(());
                }
            }
            self.bump();
        }
    }

    /// Skips a type expression. `skip_balanced` handles `{}` `()` `[]` `<>`.
    pub fn skip_type(&mut self) {
        let mut depth = 0i32;
        let mut prev: Option<Tok> = None;
        let mut prev_line = 0u32;
        loop {
            let kind = self.kind();
            if kind == Tok::Eof {
                return;
            }
            if depth == 0 {
                let allowed = matches!(
                    kind,
                    Tok::Name
                        | Tok::String
                        | Tok::Number
                        | Tok::Nil
                        | Tok::True
                        | Tok::False
                        | Tok::Function
                        | Tok::Dot
                        | Tok::Pipe
                        | Tok::Amp
                        | Tok::Question
                        | Tok::ThinArrow
                        | Tok::Comma
                        | Tok::Colon
                        | Tok::DoubleColon
                        | Tok::LBrace
                        | Tok::RBrace
                        | Tok::LParen
                        | Tok::RParen
                        | Tok::LBracket
                        | Tok::RBracket
                        | Tok::Less
                        | Tok::Greater
                        | Tok::Assign
                );
                if !allowed {
                    return;
                }
                let hard_stop = matches!(
                    kind,
                    Tok::Assign
                        | Tok::Comma
                        | Tok::RParen
                        | Tok::RBracket
                        | Tok::RBrace
                        | Tok::Semicolon
                        | Tok::End
                        | Tok::Do
                        | Tok::Then
                        | Tok::Else
                        | Tok::Elseif
                        | Tok::Until
                        | Tok::Repeat
                        | Tok::While
                        | Tok::For
                        | Tok::Local
                        | Tok::Return
                        | Tok::And
                        | Tok::Or
                        | Tok::Not
                        | Tok::If
                        | Tok::Function
                        | Tok::Break
                        | Tok::Continue
                        | Tok::In
                );
                if hard_stop {
                    return;
                }
                // Multi-line types are only continued by a small set of tokens.
                if let (Some(p), tok) = (prev, self.tok()) {
                    if tok.line > prev_line
                        && !matches!(
                            p,
                            Tok::Pipe
                                | Tok::Amp
                                | Tok::Comma
                                | Tok::ThinArrow
                                | Tok::LParen
                                | Tok::LBrace
                                | Tok::LBracket
                                | Tok::Less
                                | Tok::Assign
                                | Tok::Colon
                                | Tok::Dot
                        )
                    {
                        return;
                    }
                }
            }
            match kind {
                Tok::LBrace | Tok::LParen | Tok::LBracket => depth += 1,
                Tok::Less if matches!(prev, Some(Tok::Name)) => depth += 1,
                Tok::RBrace | Tok::RParen | Tok::RBracket => {
                    if depth == 0 {
                        return;
                    }
                    depth -= 1;
                }
                Tok::Greater if depth > 0 => depth -= 1,
                _ => {}
            }
            prev = Some(kind);
            prev_line = self.tok().line;
            self.bump();
            if depth == 0 && kind == Tok::Ellipsis {
                return;
            }
        }
    }
}

fn offset_node(node: Node, offset: NodeId) -> Node {
    let add = |id: NodeId| if id == crate::ast::NIL_ID { id } else { id + offset };
    match node {
        Node::Chunk { block } => Node::Chunk { block: add(block) },
        Node::Block { stats } => Node::Block {
            stats: stats.into_iter().map(add).collect(),
        },
        Node::Local { names, values } => Node::Local {
            names,
            values: values.into_iter().map(add).collect(),
        },
        Node::Assign {
            targets,
            values,
            op,
        } => Node::Assign {
            targets: targets.into_iter().map(add).collect(),
            values: values.into_iter().map(add).collect(),
            op,
        },
        Node::CallStat { call } => Node::CallStat { call: add(call) },
        Node::Do { block } => Node::Do { block: add(block) },
        Node::While { cond, block } => Node::While {
            cond: add(cond),
            block: add(block),
        },
        Node::Repeat { block, cond } => Node::Repeat {
            block: add(block),
            cond: add(cond),
        },
        Node::If {
            branches,
            else_block,
        } => Node::If {
            branches: branches
                .into_iter()
                .map(|b| IfBranch {
                    cond: add(b.cond),
                    body: add(b.body),
                })
                .collect(),
            else_block: else_block.map(add),
        },
        Node::NumericFor {
            var,
            start,
            stop,
            step,
            block,
        } => Node::NumericFor {
            var,
            start: add(start),
            stop: add(stop),
            step: step.map(add),
            block: add(block),
        },
        Node::GenericFor { vars, exprs, block } => Node::GenericFor {
            vars,
            exprs: exprs.into_iter().map(add).collect(),
            block: add(block),
        },
        Node::FunctionDecl {
            target,
            is_method,
            func,
        } => Node::FunctionDecl {
            target: add(target),
            is_method,
            func: add(func),
        },
        Node::LocalFunction { name, func } => Node::LocalFunction {
            name,
            func: add(func),
        },
        Node::Return { values } => Node::Return {
            values: values.into_iter().map(add).collect(),
        },
        Node::Field { obj, name } => Node::Field {
            obj: add(obj),
            name,
        },
        Node::Index { obj, key } => Node::Index {
            obj: add(obj),
            key: add(key),
        },
        Node::Call { callee, args } => Node::Call {
            callee: add(callee),
            args: args.into_iter().map(add).collect(),
        },
        Node::MethodCall { obj, name, args } => Node::MethodCall {
            obj: add(obj),
            name,
            args: args.into_iter().map(add).collect(),
        },
        Node::FunctionExpr {
            params,
            vararg,
            block,
        } => Node::FunctionExpr {
            params,
            vararg,
            block: add(block),
        },
        Node::Table { items } => Node::Table {
            items: items
                .into_iter()
                .map(|item| match item {
                    TableItem::Array { value } => TableItem::Array { value: add(value) },
                    TableItem::Record { key, value } => TableItem::Record {
                        key,
                        value: add(value),
                    },
                    TableItem::Index { key, value } => TableItem::Index {
                        key: add(key),
                        value: add(value),
                    },
                })
                .collect(),
        },
        Node::Bin { op, left, right } => Node::Bin {
            op,
            left: add(left),
            right: add(right),
        },
        Node::Un { op, operand } => Node::Un {
            op,
            operand: add(operand),
        },
        Node::Paren { inner } => Node::Paren { inner: add(inner) },
        Node::Interp { parts } => Node::Interp {
            parts: parts
                .into_iter()
                .map(|p| match p {
                    InterpPartExpr::Text(t) => InterpPartExpr::Text(t),
                    InterpPartExpr::Expr(id) => InterpPartExpr::Expr(add(id)),
                })
                .collect(),
        },
        other => other,
    }
}

fn describe(token: &Token) -> String {
    match token.kind {
        Tok::Eof => String::from("<eof>"),
        Tok::Name | Tok::Number => format!("'{}'", token.text.to_display()),
        Tok::String => String::from("string"),
        Tok::Interp => String::from("interpolated string"),
        other => String::from(other.display()),
    }
}

/// Parse Luau source into `(ast, chunk_id)`.
pub fn parse(source: &[u8]) -> Result<(Ast, NodeId), ParseError> {
    let tokens = match lex(source) {
        Ok(tokens) => tokens,
        Err(LexError {
            message,
            line,
            col,
        }) => {
            return Err(ParseError {
                message,
                line,
                col,
            })
        }
    };
    let mut parser = Parser::new(&tokens);
    let chunk = parser.parse_chunk()?;
    Ok((parser.ast, chunk))
}
