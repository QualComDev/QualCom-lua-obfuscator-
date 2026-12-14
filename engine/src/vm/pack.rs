//! Stage 4 packaging: turn the runtime interpreter into *shipped* code.
//!
//! The runtime in `runtime.luau` is written to be readable. What actually goes
//! to a client should not be:
//!
//! * every comment and blank line is gone (a comment is a map of the format);
//! * indentation is gone (structure hints);
//! * identifiers are folded to short, per-build names, so `dispatch`,
//!   `load_image` or `bits_to_number` no longer describe what they do.
//!
//! Renaming is done on the *token* level with the engine's own lexer, so string
//! literals, numbers and keywords are never touched. Only identifiers that are
//! known to be locals of the runtime are renamed: globals (`string`, `error`,
//! `setmetatable`, ...) keep their names, because renaming them would break the
//! program.
//!
//! The output is still one line per statement: joining lines needs full
//! statement-level knowledge (`a = b` followed by `(f)()` is a call).

use crate::bytes::Str;
use std::format;
use std::string::String;
use std::vec::Vec;
use crate::lexer::lex;
use crate::token::{Tok, Token};

/// A rendered module plus the bookkeeping the CLI reports.
pub struct Module {
    pub text: String,
    /// Identifier renames applied to the runtime template.
    pub renamed: usize,
    /// Bytes saved by the packaging pass.
    pub saved: usize,
}

/// Short identifier for `index` in a readable-ish but opaque family.
///
/// The names are prefixed with `_` so they can never collide with a global and
/// never look like a normal variable. `_a`, `_b`, ... `_z`, `_aa`, ...
fn short_name(mut index: usize) -> String {
    let mut out = String::from("_");
    let mut digits = Vec::new();
    loop {
        digits.push(b'a' + (index % 26) as u8);
        index /= 26;
        if index == 0 {
            break;
        }
        index -= 1;
    }
    for digit in digits.iter().rev() {
        out.push(*digit as char);
    }
    out
}

/// Collects the identifiers a runtime file *defines* as locals.
///
/// This is deliberately syntactic: `local x`, `local function x`,
/// `function x(...)` at statement start, function parameters, and the names in
/// `for ... in` / `for ... =` headers. Anything not listed here is left alone,
/// so a global accidentally used as a local name can never be renamed into a
/// broken program.
fn local_names(tokens: &[Token]) -> Vec<Str> {
    let mut names: Vec<Str> = Vec::new();
    let mut push = |name: &Str| {
        if !name.is_empty() && !names.iter().any(|seen| seen == name) {
            names.push(name.clone());
        }
    };
    let mut index = 0usize;
    // Tracks how many `local` declarations we are inside, so parameters of a
    // `function` token that follows `local function` are handled uniformly.
    while index < tokens.len() {
        match tokens[index].kind {
            Tok::Local => {
                let mut cursor = index + 1;
                if matches!(tokens.get(cursor).map(|t| t.kind), Some(Tok::Function)) {
                    cursor += 1;
                    if let Some(token) = tokens.get(cursor) {
                        if token.kind == Tok::Name {
                            push(&token.text);
                        }
                    }
                    // `local function f(a, b)` — the parameters are locals too.
                    index = push_params(tokens, cursor + 1, &mut push);
                } else {
                    // `local a, b, c = ...`
                    loop {
                        match tokens.get(cursor).map(|t| t.kind) {
                            Some(Tok::Name) => {
                                push(&tokens[cursor].text);
                                cursor += 1;
                            }
                            _ => break,
                        }
                        match tokens.get(cursor).map(|t| t.kind) {
                            Some(Tok::Comma) => cursor += 1,
                            _ => break,
                        }
                    }
                    index = cursor;
                }
            }
            Tok::Function => {
                // `function a.b:c(...)` defines a field, not a local, but its
                // parameters are still locals.
                let mut cursor = index + 1;
                while matches!(
                    tokens.get(cursor).map(|t| t.kind),
                    Some(Tok::Name) | Some(Tok::Dot) | Some(Tok::Colon)
                ) {
                    cursor += 1;
                }
                index = push_params(tokens, cursor, &mut push);
            }
            Tok::For => {
                let mut cursor = index + 1;
                while matches!(tokens.get(cursor).map(|t| t.kind), Some(Tok::Name)) {
                    push(&tokens[cursor].text);
                    cursor += 1;
                    if matches!(tokens.get(cursor).map(|t| t.kind), Some(Tok::Comma)) {
                        cursor += 1;
                        continue;
                    }
                    break;
                }
                index = cursor;
            }
            _ => index += 1,
        }
    }
    names
}

fn push_params<F: FnMut(&Str)>(tokens: &[Token], from: usize, push: &mut F) -> usize {
    let mut cursor = from;
    if !matches!(tokens.get(cursor).map(|t| t.kind), Some(Tok::LParen)) {
        return cursor;
    }
    cursor += 1;
    loop {
        match tokens.get(cursor).map(|t| t.kind) {
            Some(Tok::Name) => {
                push(&tokens[cursor].text);
                cursor += 1;
                if matches!(tokens.get(cursor).map(|t| t.kind), Some(Tok::Comma)) {
                    cursor += 1;
                    continue;
                }
                return cursor;
            }
            _ => return cursor,
        }
    }
}

/// Renames the runtime's own locals to short per-build names.
///
/// The name set comes from the lexer (so it is exactly "what this file defines
/// as a local"), but the rewrite itself walks the raw bytes. A token re-render
/// would have to re-escape every string literal, and that is a needless chance
/// to corrupt the payload.
pub fn rename_locals(source: &str) -> (String, usize) {
    let tokens = match lex(source.as_bytes()) {
        Ok(tokens) => tokens,
        // The runtime is ours and always lexes; fall back to the source rather
        // than shipping something broken.
        Err(_) => return (String::from(source), 0),
    };
    let locals = local_names(&tokens);
    if locals.is_empty() {
        return (String::from(source), 0);
    }
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut renames = 0usize;
    let mut index = 0usize;
    // Renaming is only safe for *variable* occurrences. A field access
    // (`string.sub`, `t.name`) and a record key (`{ name = 1 }`) look like
    // identifiers to the lexer but must keep their spelling, so the walker
    // remembers just enough context to skip them.
    let mut previous: Option<u8> = None;
    // A `name = value` pair is a *record key* only inside a table constructor;
    // `local a, b = 1, 2` has the same shape at brace depth 0. Tracking the
    // depth is what tells the two apart.
    let mut depth = 0i32;
    // `..` is concatenation and `...` is vararg; only a *single* dot means
    // "field access". Counting the run of dots keeps `a .. b` from being read
    // as `a.b`.
    let mut dot_run = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        // string literals are copied verbatim (escapes stay untouched)
        if byte == b'"' || byte == b'\'' {
            let start = index;
            index += 1;
            while index < bytes.len() {
                if bytes[index] == b'\\' {
                    index += 2;
                    continue;
                }
                if bytes[index] == byte {
                    index += 1;
                    break;
                }
                index += 1;
            }
            out.push_str(&source[start..index.min(bytes.len())]);
            continue;
        }
        // long strings / long comments: `[==[ ... ]==]`
        if byte == b'[' {
            if let Some(level) = long_bracket_level(bytes, index) {
                let start = index;
                index += level + 2;
                // `level + 2` is the width of the opener (`[` `=`*level `[`).
                while index < bytes.len() {
                    if bytes[index] == b']' && closes_long_bracket(bytes, index, level) {
                        index += level + 2;
                        break;
                    }
                    index += 1;
                }
                out.push_str(&source[start..index.min(bytes.len())]);
                continue;
            }
        }
        // identifiers
        if is_name_start(byte) {
            let start = index;
            while index < bytes.len() && is_name_continue(bytes[index]) {
                index += 1;
            }
            let word = &source[start..index];
            // Look ahead past spaces for `=`, which marks a record key when the
            // token sits right after `{`, `,` or `;`.
            let is_field = (dot_run == 1 && previous == Some(b'.')) || previous == Some(b':');
            let is_key = depth > 0
                && next_significant_is_assign(bytes, index)
                && matches!(previous, Some(b'{') | Some(b',') | Some(b';'));
            match locals.iter().position(|name| name.as_bytes() == word.as_bytes()) {
                Some(position) if !is_field && !is_key => {
                    out.push_str(&short_name(position));
                    renames += 1;
                }
                _ => out.push_str(word),
            }
            previous = Some(bytes[index - 1]);
            dot_run = 0;
            continue;
        }
        if byte == b'.' {
            dot_run += 1;
        } else if !byte.is_ascii_whitespace() || dot_run > 0 {
            // Whitespace keeps the dot run alive so `a . b` stays a field while
            // `a .. b` is still a concatenation.
            if !byte.is_ascii_whitespace() {
                dot_run = 0;
            }
        }
        match byte {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        if !byte.is_ascii_whitespace() {
            previous = Some(byte);
        }
        out.push(byte as char);
        index += 1;
    }
    (out, renames)
}

/// True when the next non-space byte after `index` is `=` (but not `==`).
fn next_significant_is_assign(bytes: &[u8], index: usize) -> bool {
    let mut cursor = index;
    while cursor < bytes.len() && (bytes[cursor] == b' ' || bytes[cursor] == b'\t') {
        cursor += 1;
    }
    bytes.get(cursor) == Some(&b'=') && bytes.get(cursor + 1) != Some(&b'=')
}

fn is_name_start(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphabetic()
}

fn is_name_continue(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphanumeric()
}

/// `[[`, `[=[`, `[==[` ... -> some level; `None` when this is a plain index.
fn long_bracket_level(bytes: &[u8], index: usize) -> Option<usize> {
    if bytes.get(index) != Some(&b'[') {
        return None;
    }
    let mut cursor = index + 1;
    let mut level = 0usize;
    while bytes.get(cursor) == Some(&b'=') {
        level += 1;
        cursor += 1;
    }
    if bytes.get(cursor) == Some(&b'[') {
        Some(level)
    } else {
        None
    }
}

/// True when `index` starts `]==]` for the given open level.
fn closes_long_bracket(bytes: &[u8], index: usize, level: usize) -> bool {
    if bytes.get(index) != Some(&b']') {
        return false;
    }
    let mut cursor = index + 1;
    let mut seen = 0usize;
    while bytes.get(cursor) == Some(&b'=') {
        seen += 1;
        cursor += 1;
    }
    seen == level && bytes.get(cursor) == Some(&b']')
}

/// Drops comments, indentation and blank lines.
///
/// Line breaks are kept on purpose: joining statements requires full parsing,
/// and this pass already removes the comments (which leak the format) and the
/// indentation (which leaks the structure).
pub fn strip_layout(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut kept = 0usize;
    for line in source.lines() {
        let line = strip_comment(line);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if kept > 0 {
            out.push('\n');
        }
        out.push_str(line);
        kept += 1;
    }
    out.push('\n');
    out
}

/// Removes a trailing `--` comment from one line, leaving string contents alone.
fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut index = 0usize;
    let mut quote = 0u8;
    while index < bytes.len() {
        let byte = bytes[index];
        if quote != 0 {
            if byte == b'\\' {
                index += 2;
                continue;
            }
            if byte == quote {
                quote = 0;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' => quote = byte,
            b'-' if bytes.get(index + 1) == Some(&b'-') => return &line[..index],
            _ => {}
        }
        index += 1;
    }
    line
}

/// Fills the packaging placeholders with per-build values.
///
/// `__QC_STAMP__` is the build seed and `__QC_GUARD__` its folded value: the
/// runtime recomputes the fold and refuses to start when it does not match, so
/// editing the module by hand is not enough to make it run.
pub fn bind_build_values(text: &str, seed: u32) -> String {
    let guard = build_guard(seed);
    let text = text.replace("__QC_STAMP__", &format!("{seed}"));
    text.replace("__QC_GUARD__", &format!("{guard}"))
}

/// The folded stamp. Kept small on purpose: Luau numbers are doubles, so a
/// product above 2^53 would round and the runtime would compute a different
/// value than the engine.
pub fn build_guard(seed: u32) -> u32 {
    let low = seed % 65_536;
    let high = (seed / 65_536) % 65_536;
    // The sum is below 2^29, so it fits a u32 without wrapping.
    low * 7_919 + high * 31 + 12_345
}

/// Full packaging pass: strip layout, then rename the runtime's locals.
pub fn package(template: &str) -> Module {
    let stripped = strip_layout(template);
    let (text, renamed) = rename_locals(&stripped);
    Module {
        saved: template.len().saturating_sub(text.len()),
        text,
        renamed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names_are_unique_for_a_long_while() {
        let mut seen = Vec::new();
        for index in 0..500 {
            let name = short_name(index);
            assert!(!seen.iter().any(|other| *other == name), "duplicate {name}");
            seen.push(name);
        }
    }

    #[test]
    fn renaming_skips_strings_globals_and_keywords() {
        let source = "local counter = 0\nlocal function bump(step)\n  counter += step\n  return string.rep(\"counter\", counter)\nend\nprint(bump(2))\n";
        let (text, renamed) = rename_locals(source);
        assert!(renamed >= 3, "expected the locals to be renamed: {text}");
        assert!(text.contains("\"counter\""), "string literal was touched: {text}");
        assert!(text.contains("string.rep"), "global was touched: {text}");
        assert!(text.contains("print("), "global was touched: {text}");
        assert!(!text.contains("counter ="), "local was not renamed: {text}");
    }

    #[test]
    fn build_values_are_bound() {
        let text = bind_build_values("local S = __QC_STAMP__ local G = __QC_GUARD__", 1234);
        assert!(!text.contains("__QC_"), "placeholder left: {text}");
        let guard = build_guard(1234);
        assert!(text.contains(&format!("{guard}")), "guard value wrong: {text}");
    }

    #[test]
    fn layout_pass_drops_comments_and_indentation() {
        let source = "-- header\nlocal a = 1   -- trailing\n\n  if a then\n    a = 2\n  end\n";
        let text = strip_layout(source);
        assert_eq!(text, "local a = 1\nif a then\na = 2\nend\n");
    }
}
