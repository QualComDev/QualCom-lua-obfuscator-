//! Luau lexer.
//!
//! Mirrors the reference JS prototype (`src/Parser/Lexer.js`) token for token.

use crate::bytes::Str;
use crate::token::{InterpPart, Tok, Token};
use std::format;
use std::string::String;
use std::vec::Vec;

pub struct LexError {
    pub message: String,
    pub line: u32,
    pub col: u32,
}

type LResult<T> = Result<T, LexError>;

pub struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
    line: u32,
    col: u32,
}

const KEYWORDS: &[(&str, Tok)] = &[
    ("and", Tok::And),
    ("break", Tok::Break),
    ("do", Tok::Do),
    ("else", Tok::Else),
    ("elseif", Tok::Elseif),
    ("end", Tok::End),
    ("false", Tok::False),
    ("for", Tok::For),
    ("function", Tok::Function),
    ("if", Tok::If),
    ("in", Tok::In),
    ("local", Tok::Local),
    ("nil", Tok::Nil),
    ("not", Tok::Not),
    ("or", Tok::Or),
    ("repeat", Tok::Repeat),
    ("return", Tok::Return),
    ("then", Tok::Then),
    ("true", Tok::True),
    ("until", Tok::Until),
    ("while", Tok::While),
    ("continue", Tok::Continue),
];

impl<'a> Lexer<'a> {
    pub fn new(src: &'a [u8]) -> Lexer<'a> {
        Lexer {
            src,
            pos: 0,
            line: 1,
            col: 1,
        }
    }

    fn err<T>(&self, message: &str) -> LResult<T> {
        Err(LexError {
            message: String::from(message),
            line: self.line,
            col: self.col,
        })
    }

    fn err_at<T>(&self, message: &str, line: u32, col: u32) -> LResult<T> {
        Err(LexError {
            message: String::from(message),
            line,
            col,
        })
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.src.get(self.pos + offset).copied()
    }

    fn at_end(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn advance(&mut self) {
        if let Some(b) = self.peek() {
            self.pos += 1;
            if b == b'\n' {
                self.line += 1;
                self.col = 1;
            } else {
                self.col += 1;
            }
        }
    }

    fn advance_n(&mut self, n: usize) {
        for _ in 0..n {
            self.advance();
        }
    }

    fn starts_with(&self, s: &[u8]) -> bool {
        self.src[self.pos..].starts_with(s)
    }

    pub fn tokenize(mut self) -> LResult<Vec<Token>> {
        let mut out: Vec<Token> = Vec::new();

        // UTF-8 BOM / shebang.
        if self.starts_with(&[0xef, 0xbb, 0xbf]) {
            self.advance_n(3);
        }
        if self.starts_with(b"#!") {
            while !self.at_end() && self.peek() != Some(b'\n') {
                self.advance();
            }
        }

        loop {
            self.skip_trivia()?;
            if self.at_end() {
                break;
            }
            let line = self.line;
            let col = self.col;
            let ch = self.peek().unwrap();

            let token = match ch {
                b'"' | b'\'' => {
                    let text = self.read_quoted_string(ch)?;
                    Token {
                        text,
                        ..Token::new(Tok::String, line, col)
                    }
                }
                b'`' => {
                    let parts = self.read_interp_string()?;
                    Token {
                        parts,
                        ..Token::new(Tok::Interp, line, col)
                    }
                }
                b'[' => {
                    if let Some(level) = self.long_bracket_level() {
                        let text = self.read_long_string(level)?;
                        Token {
                            text,
                            ..Token::new(Tok::String, line, col)
                        }
                    } else {
                        self.advance();
                        Token::new(Tok::LBracket, line, col)
                    }
                }
                b'0'..=b'9' => self.read_number()?,
                b'.' if matches!(self.peek_at(1), Some(b'0'..=b'9')) => self.read_number()?,
                _ if is_name_start(ch) => self.read_name()?,
                _ => {
                    let (kind, width) = match self.match_symbol() {
                        Some(pair) => pair,
                        None => {
                            return self.err(&format!("unexpected character '{}'", ch as char));
                        }
                    };
                    self.advance_n(width);
                    Token::new(kind, line, col)
                }
            };
            out.push(token);
        }

        out.push(Token::new(Tok::Eof, self.line, self.col));
        Ok(out)
    }

    fn skip_trivia(&mut self) -> LResult<()> {
        loop {
            match self.peek() {
                Some(b' ')
                | Some(b'\t')
                | Some(b'\r')
                | Some(b'\n')
                | Some(0x0b)
                | Some(0x0c) => {
                    self.advance();
                }
                Some(b'-') if self.starts_with(b"--") => {
                    self.advance_n(2);
                    if let Some(level) = self.long_bracket_level() {
                        self.read_long_string(level)?;
                    } else {
                        while !self.at_end() && self.peek() != Some(b'\n') {
                            self.advance();
                        }
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    /// If the cursor is on `[==[`, returns the level count.
    fn long_bracket_level(&self) -> Option<usize> {
        if self.peek() != Some(b'[') {
            return None;
        }
        let mut i = 1;
        while self.peek_at(i) == Some(b'=') {
            i += 1;
        }
        if self.peek_at(i) == Some(b'[') {
            Some(i - 1)
        } else {
            None
        }
    }

    fn read_long_string(&mut self, level: usize) -> LResult<Str> {
        // Skip `[==[`
        self.advance_n(level + 2);
        // A newline right after the opening bracket is not part of the content.
        if self.peek() == Some(b'\r') && self.peek_at(1) == Some(b'\n') {
            self.advance_n(2);
        } else if matches!(self.peek(), Some(b'\n') | Some(b'\r')) {
            self.advance();
        }

        let start = self.pos;
        loop {
            if self.at_end() {
                return self.err("unfinished long string");
            }
            if self.peek() == Some(b']') {
                let mut i = 1;
                while self.peek_at(i) == Some(b'=') {
                    i += 1;
                }
                if i - 1 == level && self.peek_at(i) == Some(b']') {
                    let text = Str::from_bytes(&self.src[start..self.pos]);
                    self.advance_n(level + 2);
                    return Ok(text);
                }
            }
            self.advance();
        }
    }

    fn read_quoted_string(&mut self, quote: u8) -> LResult<Str> {
        let start_line = self.line;
        let start_col = self.col;
        self.advance();
        let mut out = Str::new();
        loop {
            match self.peek() {
                None => return self.err_at("unfinished string", start_line, start_col),
                Some(b'\n') => {
                    return self.err_at("unfinished string (newline in short string)", start_line, start_col)
                }
                Some(b) if b == quote => {
                    self.advance();
                    return Ok(out);
                }
                Some(b'\\') => {
                    let fragment = self.read_escape(true)?;
                    out.push_bytes(&fragment);
                }
                Some(b) => {
                    out.push(b);
                    self.advance();
                }
            }
        }
    }

    /// Reads one escape sequence; returns raw bytes to append.
    fn read_escape(&mut self, in_string: bool) -> LResult<Vec<u8>> {
        self.advance(); // backslash
        let ch = match self.peek() {
            Some(b) => b,
            None => return self.err("unfinished escape sequence"),
        };
        let single = |b: u8| -> LResult<Vec<u8>> { Ok(std::vec![b]) };
        match ch {
            b'a' => {
                self.advance();
                single(7)
            }
            b'b' => {
                self.advance();
                single(8)
            }
            b'f' => {
                self.advance();
                single(12)
            }
            b'n' => {
                self.advance();
                single(b'\n')
            }
            b'r' => {
                self.advance();
                single(b'\r')
            }
            b't' => {
                self.advance();
                single(b'\t')
            }
            b'v' => {
                self.advance();
                single(11)
            }
            b'\\' | b'"' | b'\'' | b'`' | b'{' | b'}' => {
                self.advance();
                single(ch)
            }
            b'\r' | b'\n' => {
                if ch == b'\r' && self.peek_at(1) == Some(b'\n') {
                    self.advance_n(2);
                } else {
                    self.advance();
                }
                single(b'\n')
            }
            b'x' => {
                self.advance();
                let hi = self.hex_digit(0);
                let lo = self.hex_digit(1);
                match (hi, lo) {
                    (Some(h), Some(l)) => {
                        self.advance_n(2);
                        single(h * 16 + l)
                    }
                    _ => self.err("malformed \\x escape"),
                }
            }
            b'u' => {
                self.advance();
                if self.peek() != Some(b'{') {
                    return self.err("malformed \\u escape");
                }
                self.advance();
                let start = self.pos;
                while !self.at_end() && self.peek() != Some(b'}') {
                    self.advance();
                }
                if self.at_end() {
                    return self.err("malformed \\u escape");
                }
                let hex = &self.src[start..self.pos];
                self.advance();
                match utf8_from_hex(hex) {
                    Some(bytes) => Ok(bytes),
                    None => self.err("malformed \\u escape"),
                }
            }
            b'z' => {
                self.advance();
                while let Some(b) = self.peek() {
                    if b.is_ascii_whitespace() {
                        self.advance();
                    } else {
                        break;
                    }
                }
                Ok(Vec::new())
            }
            b'0'..=b'9' => {
                let mut value: u32 = 0;
                let mut count = 0;
                while count < 3 {
                    match self.peek() {
                        Some(d @ b'0'..=b'9') => {
                            value = value * 10 + (d - b'0') as u32;
                            self.advance();
                            count += 1;
                        }
                        _ => break,
                    }
                }
                if value > 255 {
                    return self.err("decimal escape too large");
                }
                single(value as u8)
            }
            _ => {
                if in_string {
                    return self.err(&format!("invalid escape sequence '\\{}'", ch as char));
                }
                self.advance();
                single(ch)
            }
        }
    }

    fn hex_digit(&self, offset: usize) -> Option<u8> {
        match self.peek_at(offset) {
            Some(b @ b'0'..=b'9') => Some(b - b'0'),
            Some(b @ b'a'..=b'f') => Some(b - b'a' + 10),
            Some(b @ b'A'..=b'F') => Some(b - b'A' + 10),
            _ => None,
        }
    }

    fn read_number(&mut self) -> LResult<Token> {
        let start = self.pos;
        let line = self.line;
        let col = self.col;

        if self.starts_with(b"0x") || self.starts_with(b"0X") {
            self.advance_n(2);
            while let Some(b) = self.peek() {
                if b.is_ascii_hexdigit() || b == b'_' {
                    self.advance();
                } else {
                    break;
                }
            }
            if matches!(self.peek(), Some(b'p') | Some(b'P')) {
                let mark = self.pos;
                self.advance();
                if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                    self.advance();
                }
                let digits_start = self.pos;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.advance();
                }
                if self.pos == digits_start {
                    self.pos = mark; // not an exponent after all
                }
            }
            let raw = &self.src[start..self.pos];
            let value = parse_hex_number(raw);
            let mut token = Token::new(Tok::Number, line, col);
            token.number = value;
            return Ok(token);
        }

        if self.starts_with(b"0b") || self.starts_with(b"0B") {
            self.advance_n(2);
            while matches!(self.peek(), Some(b'0') | Some(b'1') | Some(b'_')) {
                self.advance();
            }
            let raw = &self.src[start..self.pos];
            let value = parse_binary_number(raw);
            let mut token = Token::new(Tok::Number, line, col);
            token.number = value;
            return Ok(token);
        }

        while matches!(self.peek(), Some(b'0'..=b'9') | Some(b'_')) {
            self.advance();
        }
        if self.peek() == Some(b'.') {
            self.advance();
            while matches!(self.peek(), Some(b'0'..=b'9') | Some(b'_')) {
                self.advance();
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            self.advance();
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.advance();
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return self.err("malformed number");
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.advance();
            }
        }
        let raw = &self.src[start..self.pos];
        match parse_decimal_number(raw) {
            Some(value) => {
                let mut token = Token::new(Tok::Number, line, col);
                token.number = value;
                Ok(token)
            }
            None => self.err("malformed number"),
        }
    }

    fn read_name(&mut self) -> LResult<Token> {
        let start = self.pos;
        let line = self.line;
        let col = self.col;
        while let Some(b) = self.peek() {
            if is_name_part(b) {
                self.advance();
            } else {
                break;
            }
        }
        let bytes = &self.src[start..self.pos];
        for (keyword, kind) in KEYWORDS {
            if bytes == keyword.as_bytes() {
                return Ok(Token::new(*kind, line, col));
            }
        }
        let mut token = Token::new(Tok::Name, line, col);
        token.text = Str::from_bytes(bytes);
        Ok(token)
    }

    fn read_interp_string(&mut self) -> LResult<Vec<InterpPart>> {
        let start_line = self.line;
        let start_col = self.col;
        self.advance(); // backtick
        let mut parts: Vec<InterpPart> = Vec::new();
        let mut buffer = Str::new();

        loop {
            match self.peek() {
                None => return self.err_at("unfinished interpolated string", start_line, start_col),
                Some(b'`') => {
                    self.advance();
                    break;
                }
                Some(b'\\') => {
                    let fragment = self.read_escape(true)?;
                    buffer.push_bytes(&fragment);
                }
                Some(b'{') => {
                    if !buffer.is_empty() {
                        parts.push(InterpPart::Text(core::mem::take(&mut buffer)));
                    }
                    self.advance();
                    let expr_start = self.pos;
                    let mut depth = 1i32;
                    let mut quote: Option<u8> = None;
                    while !self.at_end() {
                        let c = self.peek().unwrap();
                        if let Some(q) = quote {
                            if c == b'\\' {
                                self.advance_n(2);
                                continue;
                            }
                            if c == q {
                                quote = None;
                            }
                            self.advance();
                            continue;
                        }
                        if c == b'"' || c == b'\'' {
                            quote = Some(c);
                            self.advance();
                            continue;
                        }
                        if c == b'{' {
                            depth += 1;
                        }
                        if c == b'}' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        self.advance();
                    }
                    if self.at_end() {
                        return self.err_at("unfinished interpolation expression", start_line, start_col);
                    }
                    let source = Str::from_bytes(&self.src[expr_start..self.pos]);
                    self.advance(); // '}'
                    parts.push(InterpPart::Expr(source));
                }
                Some(b) => {
                    buffer.push(b);
                    self.advance();
                }
            }
        }

        if !buffer.is_empty() {
            parts.push(InterpPart::Text(buffer));
        }
        Ok(parts)
    }

    fn match_symbol(&self) -> Option<(Tok, usize)> {
        const TABLE: &[(&[u8], Tok)] = &[
            (b"...", Tok::Ellipsis),
            (b"..=", Tok::ConcatEq),
            (b"//=", Tok::DoubleSlashEq),
            (b"..", Tok::Concat),
            (b"//", Tok::DoubleSlash),
            (b"::", Tok::DoubleColon),
            (b"+=", Tok::PlusEq),
            (b"-=", Tok::MinusEq),
            (b"*=", Tok::StarEq),
            (b"/=", Tok::SlashEq),
            (b"^=", Tok::CaretEq),
            (b"%=", Tok::PercentEq),
            (b"==", Tok::Eq),
            (b"~=", Tok::NotEq),
            (b"<=", Tok::LessEq),
            (b">=", Tok::GreaterEq),
            (b"->", Tok::ThinArrow),
            (b"+", Tok::Plus),
            (b"-", Tok::Minus),
            (b"*", Tok::Star),
            (b"/", Tok::Slash),
            (b"%", Tok::Percent),
            (b"^", Tok::Caret),
            (b"#", Tok::Hash),
            (b"(", Tok::LParen),
            (b")", Tok::RParen),
            (b"{", Tok::LBrace),
            (b"}", Tok::RBrace),
            (b"[", Tok::LBracket),
            (b"]", Tok::RBracket),
            (b";", Tok::Semicolon),
            (b":", Tok::Colon),
            (b",", Tok::Comma),
            (b".", Tok::Dot),
            (b"=", Tok::Assign),
            (b"<", Tok::Less),
            (b">", Tok::Greater),
            (b"?", Tok::Question),
            (b"|", Tok::Pipe),
            (b"&", Tok::Amp),
            (b"!", Tok::Bang),
            (b"@", Tok::At),
        ];
        for (bytes, kind) in TABLE {
            if self.starts_with(bytes) {
                return Some((*kind, bytes.len()));
            }
        }
        None
    }
}

fn is_name_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_name_part(b: u8) -> bool {
    is_name_start(b) || b.is_ascii_digit()
}

fn utf8_from_hex(hex: &[u8]) -> Option<Vec<u8>> {
    if hex.is_empty() || hex.len() > 8 {
        return None;
    }
    let mut value: u32 = 0;
    for &b in hex {
        let digit = match b {
            b'0'..=b'9' => (b - b'0') as u32,
            b'a'..=b'f' => (b - b'a' + 10) as u32,
            b'A'..=b'F' => (b - b'A' + 10) as u32,
            _ => return None,
        };
        value = value.checked_mul(16)?.checked_add(digit)?;
    }
    let ch = char::from_u32(value)?;
    let mut buf = [0u8; 4];
    Some(ch.encode_utf8(&mut buf).as_bytes().to_vec())
}

fn parse_decimal_number(raw: &[u8]) -> Option<f64> {
    // Strip Luau digit separators.
    let mut cleaned: Vec<u8> = Vec::with_capacity(raw.len());
    for &b in raw {
        if b != b'_' {
            cleaned.push(b);
        }
    }
    let text = core::str::from_utf8(&cleaned).ok()?;
    text.parse::<f64>().ok()
}

fn parse_hex_number(raw: &[u8]) -> f64 {
    let mut cleaned: Vec<u8> = Vec::with_capacity(raw.len());
    for &b in raw {
        if b != b'_' {
            cleaned.push(b);
        }
    }
    let body = &cleaned[2..];
    match core::str::from_utf8(body) {
        Ok(text) => {
            if let Some(index) = text.find(['p', 'P']) {
                let mantissa = &text[..index];
                let exponent: i32 = text[index + 1..].parse().unwrap_or(0);
                let (int_part, frac_part) = match mantissa.find('.') {
                    Some(dot) => (&mantissa[..dot], Some(&mantissa[dot + 1..])),
                    None => (mantissa, None),
                };
                let mut value = u64::from_str_radix(if int_part.is_empty() { "0" } else { int_part }, 16)
                    .unwrap_or(0) as f64;
                if let Some(frac) = frac_part {
                    let mut scale = 1.0 / 16.0;
                    for c in frac.chars() {
                        let digit = c.to_digit(16).unwrap_or(0) as f64;
                        value += digit * scale;
                        scale /= 16.0;
                    }
                }
                value * exp2(exponent)
            } else {
                let (int_part, frac_part) = match text.find('.') {
                    Some(dot) => (&text[..dot], Some(&text[dot + 1..])),
                    None => (text, None),
                };
                let mut value = u64::from_str_radix(if int_part.is_empty() { "0" } else { int_part }, 16)
                    .unwrap_or(0) as f64;
                if let Some(frac) = frac_part {
                    let mut scale = 1.0 / 16.0;
                    for c in frac.chars() {
                        let digit = c.to_digit(16).unwrap_or(0) as f64;
                        value += digit * scale;
                        scale /= 16.0;
                    }
                }
                value
            }
        }
        Err(_) => 0.0,
    }
}

fn parse_binary_number(raw: &[u8]) -> f64 {
    let mut value: f64 = 0.0;
    for &b in &raw[2..] {
        match b {
            b'0' | b'1' => value = value * 2.0 + (b - b'0') as f64,
            b'_' => {}
            _ => break,
        }
    }
    value
}

/// `2^n` for integer `n` (including negative) without libm.
fn exp2(n: i32) -> f64 {
    let mut result = 1.0f64;
    let mut base = 2.0f64;
    let mut exponent = n;
    if exponent < 0 {
        base = 0.5;
        exponent = -exponent;
    }
    while exponent > 0 {
        if exponent & 1 == 1 {
            result *= base;
        }
        base *= base;
        exponent >>= 1;
    }
    result
}

/// Convenience wrapper.
pub fn lex(src: &[u8]) -> Result<Vec<Token>, LexError> {
    Lexer::new(src).tokenize()
}
