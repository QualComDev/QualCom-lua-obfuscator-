//! Luau AST.
//!
//! Arena-based tree: nodes live in one `Vec<Node>` and reference children by
//! index (`NodeId`). This keeps the parser allocation-light, lets passes
//! iterate in cache order and makes it trivial to serialise the tree to JSON.
//!
//! Positions are byte offsets into the original source; the emitter uses them
//! only for diagnostics, never for output.

use crate::bytes::Str;
use std::vec::Vec;

pub type NodeId = u32;
pub const NIL_ID: NodeId = u32::MAX;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BinOp {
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
}

impl BinOp {
    pub fn text(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::IDiv => "//",
            BinOp::Mod => "%",
            BinOp::Pow => "^",
            BinOp::Concat => "..",
            BinOp::Eq => "==",
            BinOp::Ne => "~=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "and",
            BinOp::Or => "or",
        }
    }

    pub fn from_token(kind: crate::token::Tok) -> Option<BinOp> {
        use crate::token::Tok;
        Some(match kind {
            Tok::Plus => BinOp::Add,
            Tok::Minus => BinOp::Sub,
            Tok::Star => BinOp::Mul,
            Tok::Slash => BinOp::Div,
            Tok::DoubleSlash => BinOp::IDiv,
            Tok::Percent => BinOp::Mod,
            Tok::Caret => BinOp::Pow,
            Tok::Concat => BinOp::Concat,
            Tok::Eq => BinOp::Eq,
            Tok::NotEq => BinOp::Ne,
            Tok::Less => BinOp::Lt,
            Tok::LessEq => BinOp::Le,
            Tok::Greater => BinOp::Gt,
            Tok::GreaterEq => BinOp::Ge,
            Tok::And => BinOp::And,
            Tok::Or => BinOp::Or,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UnOp {
    Neg,
    Not,
    Len,
}

/// `local x = ...` style binding (Luau `local x, y = f()`).
#[derive(Clone)]
pub struct LocalName {
    pub name: Str,
    pub attribute: Option<Str>,
}

/// One branch of an if-statement / if-expression.
#[derive(Clone)]
pub struct IfBranch {
    pub cond: NodeId,
    pub body: NodeId,
}

#[derive(Clone)]
pub enum TableItem {
    Array { value: NodeId },
    Record { key: Str, value: NodeId },
    Index { key: NodeId, value: NodeId },
}

#[derive(Clone)]
pub enum InterpPartExpr {
    Text(Str),
    Expr(NodeId),
}

#[derive(Clone)]
pub enum Node {
    // ---------------------------------------------------------- root
    Chunk { block: NodeId },
    Block { stats: Vec<NodeId> },

    // ----------------------------------------------------- statements
    Local {
        names: Vec<LocalName>,
        values: Vec<NodeId>,
    },
    Assign {
        targets: Vec<NodeId>,
        values: Vec<NodeId>,
        /// Compound assignment operator, if any (`x += 1` -> `Some(BinOp::Add)`).
        op: Option<BinOp>,
    },
    CallStat { call: NodeId },
    Do { block: NodeId },
    While { cond: NodeId, block: NodeId },
    Repeat { block: NodeId, cond: NodeId },
    If {
        branches: Vec<IfBranch>,
        else_block: Option<NodeId>,
    },
    NumericFor {
        var: Str,
        start: NodeId,
        stop: NodeId,
        step: Option<NodeId>,
        block: NodeId,
    },
    GenericFor {
        vars: Vec<Str>,
        exprs: Vec<NodeId>,
        block: NodeId,
    },
    FunctionDecl {
        target: NodeId,
        is_method: bool,
        func: NodeId,
    },
    LocalFunction {
        name: Str,
        func: NodeId,
    },
    Return { values: Vec<NodeId> },
    Break,
    Continue,
    TypeDecl { name: Str, exported: bool },

    // ---------------------------------------------------- expressions
    Nil,
    True,
    False,
    Vararg,
    Number { value: f64 },
    Str { value: Str },
    Interp { parts: Vec<InterpPartExpr> },
    Name { name: Str },
    Field { obj: NodeId, name: Str },
    Index { obj: NodeId, key: NodeId },
    Call { callee: NodeId, args: Vec<NodeId> },
    MethodCall { obj: NodeId, name: Str, args: Vec<NodeId> },
    FunctionExpr {
        params: Vec<Str>,
        vararg: bool,
        block: NodeId,
    },
    Table { items: Vec<TableItem> },
    Bin { op: BinOp, left: NodeId, right: NodeId },
    Un { op: UnOp, operand: NodeId },
    Paren { inner: NodeId },
}

impl Node {
    pub fn is_stat(&self) -> bool {
        matches!(
            self,
            Node::Local { .. }
                | Node::Assign { .. }
                | Node::CallStat { .. }
                | Node::Do { .. }
                | Node::While { .. }
                | Node::Repeat { .. }
                | Node::If { .. }
                | Node::NumericFor { .. }
                | Node::GenericFor { .. }
                | Node::FunctionDecl { .. }
                | Node::LocalFunction { .. }
                | Node::Return { .. }
                | Node::Break
                | Node::Continue
                | Node::TypeDecl { .. }
        )
    }

    pub fn is_function(&self) -> bool {
        matches!(self, Node::FunctionExpr { .. })
    }

    /// True when the node can be suffixed with `.x`, `[x]`, `:m()` or `()`.
    pub fn is_prefix_expr(&self) -> bool {
        matches!(
            self,
            Node::Name { .. }
                | Node::Field { .. }
                | Node::Index { .. }
                | Node::Call { .. }
                | Node::MethodCall { .. }
                | Node::Paren { .. }
        )
    }

    /// Lower-case tag used by the JSON AST dump.
    pub fn tag(&self) -> &'static str {
        match self {
            Node::Chunk { .. } => "Chunk",
            Node::Block { .. } => "Block",
            Node::Local { .. } => "Local",
            Node::Assign { .. } => "Assign",
            Node::CallStat { .. } => "CallStat",
            Node::Do { .. } => "Do",
            Node::While { .. } => "While",
            Node::Repeat { .. } => "Repeat",
            Node::If { .. } => "If",
            Node::NumericFor { .. } => "NumericFor",
            Node::GenericFor { .. } => "GenericFor",
            Node::FunctionDecl { .. } => "FunctionDecl",
            Node::LocalFunction { .. } => "LocalFunction",
            Node::Return { .. } => "Return",
            Node::Break => "Break",
            Node::Continue => "Continue",
            Node::TypeDecl { .. } => "TypeDecl",
            Node::Nil => "Nil",
            Node::True => "True",
            Node::False => "False",
            Node::Vararg => "Vararg",
            Node::Number { .. } => "Number",
            Node::Str { .. } => "Str",
            Node::Interp { .. } => "Interp",
            Node::Name { .. } => "Name",
            Node::Field { .. } => "Field",
            Node::Index { .. } => "Index",
            Node::Call { .. } => "Call",
            Node::MethodCall { .. } => "MethodCall",
            Node::FunctionExpr { .. } => "FunctionExpr",
            Node::Table { .. } => "Table",
            Node::Bin { .. } => "Bin",
            Node::Un { .. } => "Un",
            Node::Paren { .. } => "Paren",
        }
    }
}

/// The arena.
#[derive(Default)]
pub struct Ast {
    pub nodes: Vec<Node>,
}

impl Ast {
    pub fn new() -> Ast {
        Ast { nodes: Vec::new() }
    }

    pub fn push(&mut self, node: Node) -> NodeId {
        self.nodes.push(node);
        (self.nodes.len() - 1) as NodeId
    }

    pub fn get(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn get_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id as usize]
    }

    pub fn block_stats(&self, block: NodeId) -> &[NodeId] {
        match self.get(block) {
            Node::Block { stats } => stats,
            _ => &[],
        }
    }
}
