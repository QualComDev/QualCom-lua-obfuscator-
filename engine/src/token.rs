//! Token definitions for the Luau lexer/parser.

use crate::bytes::Str;
use std::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tok {
    // literals / names
    Name,
    Number,
    String,
    Interp,

    // keywords
    And,
    Break,
    Do,
    Else,
    Elseif,
    End,
    False,
    For,
    Function,
    If,
    In,
    Local,
    Nil,
    Not,
    Or,
    Repeat,
    Return,
    Then,
    True,
    Until,
    While,
    Continue,

    // symbols
    Plus,
    Minus,
    Star,
    Slash,
    DoubleSlash,
    Percent,
    Caret,
    Hash,
    Eq,
    NotEq,
    LessEq,
    GreaterEq,
    Less,
    Greater,
    Assign,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semicolon,
    Colon,
    DoubleColon,
    Comma,
    Dot,
    Concat,
    Ellipsis,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    DoubleSlashEq,
    PercentEq,
    CaretEq,
    ConcatEq,
    ThinArrow,
    Pipe,
    Amp,
    Question,
    At,
    Bang,

    Eof,
}

impl Tok {
    pub fn is_keyword(self) -> bool {
        matches!(
            self,
            Tok::And
                | Tok::Break
                | Tok::Do
                | Tok::Else
                | Tok::Elseif
                | Tok::End
                | Tok::False
                | Tok::For
                | Tok::Function
                | Tok::If
                | Tok::In
                | Tok::Local
                | Tok::Nil
                | Tok::Not
                | Tok::Or
                | Tok::Repeat
                | Tok::Return
                | Tok::Then
                | Tok::True
                | Tok::Until
                | Tok::While
                | Tok::Continue
        )
    }

    /// Human readable form used in parser diagnostics.
    pub fn display(self) -> &'static str {
        match self {
            Tok::Name => "identifier",
            Tok::Number => "number",
            Tok::String => "string",
            Tok::Interp => "interpolated string",
            Tok::And => "'and'",
            Tok::Break => "'break'",
            Tok::Do => "'do'",
            Tok::Else => "'else'",
            Tok::Elseif => "'elseif'",
            Tok::End => "'end'",
            Tok::False => "'false'",
            Tok::For => "'for'",
            Tok::Function => "'function'",
            Tok::If => "'if'",
            Tok::In => "'in'",
            Tok::Local => "'local'",
            Tok::Nil => "'nil'",
            Tok::Not => "'not'",
            Tok::Or => "'or'",
            Tok::Repeat => "'repeat'",
            Tok::Return => "'return'",
            Tok::Then => "'then'",
            Tok::True => "'true'",
            Tok::Until => "'until'",
            Tok::While => "'while'",
            Tok::Continue => "'continue'",
            Tok::Plus => "'+'",
            Tok::Minus => "'-'",
            Tok::Star => "'*'",
            Tok::Slash => "'/'",
            Tok::DoubleSlash => "'//'",
            Tok::Percent => "'%'",
            Tok::Caret => "'^'",
            Tok::Hash => "'#'",
            Tok::Eq => "'=='",
            Tok::NotEq => "'~='",
            Tok::LessEq => "'<='",
            Tok::GreaterEq => "'>='",
            Tok::Less => "'<'",
            Tok::Greater => "'>'",
            Tok::Assign => "'='",
            Tok::LParen => "'('",
            Tok::RParen => "')'",
            Tok::LBrace => "'{'",
            Tok::RBrace => "'}'",
            Tok::LBracket => "'['",
            Tok::RBracket => "']'",
            Tok::Semicolon => "';'",
            Tok::Colon => "':'",
            Tok::DoubleColon => "'::'",
            Tok::Comma => "','",
            Tok::Dot => "'.'",
            Tok::Concat => "'..'",
            Tok::Ellipsis => "'...'",
            Tok::PlusEq => "'+='",
            Tok::MinusEq => "'-='",
            Tok::StarEq => "'*='",
            Tok::SlashEq => "'/='",
            Tok::DoubleSlashEq => "'//='",
            Tok::PercentEq => "'%='",
            Tok::CaretEq => "'^='",
            Tok::ConcatEq => "'..='",
            Tok::ThinArrow => "'->'",
            Tok::Pipe => "'|'",
            Tok::Amp => "'&'",
            Tok::Question => "'?'",
            Tok::At => "'@'",
            Tok::Bang => "'!'",
            Tok::Eof => "<eof>",
        }
    }
}

/// One piece of an interpolated string.
#[derive(Clone)]
pub enum InterpPart {
    /// Literal text (byte string).
    Text(Str),
    /// Raw expression source, to be parsed as its own chunk.
    Expr(Str),
}

#[derive(Clone)]
pub struct Token {
    pub kind: Tok,
    /// Identifier text / decoded string bytes.
    pub text: Str,
    /// Numeric literal value (only for `Tok::Number`).
    pub number: f64,
    /// Interpolated string parts (only for `Tok::Interp`).
    pub parts: Vec<InterpPart>,
    pub line: u32,
    pub col: u32,
}

impl Token {
    pub fn new(kind: Tok, line: u32, col: u32) -> Token {
        Token {
            kind,
            text: Str::new(),
            number: 0.0,
            parts: Vec::new(),
            line,
            col,
        }
    }
}
