//! Lua pattern matching (the `string.find`/`match`/`gmatch`/`gsub` engine).
//!
//! A compact port of Lua 5.4's `lstrlib.c` matcher. The verification VM must
//! answer pattern queries exactly like Luau does, otherwise a script that uses
//! `("x1y"):match("%d+")` would silently verify against the wrong result.

use std::string::{String, ToString};
use std::vec::Vec;

/// Capture: either a finished span or an unfinished start position.
#[derive(Clone, Copy)]
enum Capture {
    Open(usize),
    Span(usize, usize),
    Position(usize),
}

pub struct MatchState<'a> {
    src: &'a [u8],
    pat: &'a [u8],
    captures: Vec<Capture>,
    level: usize,
}

/// One match result.
pub struct Match {
    pub start: usize,
    pub end: usize,
    pub captures: Vec<Option<(usize, usize)>>,
}

pub fn matches_error(pattern: &[u8]) -> Option<String> {
    if pattern.len() > 512 {
        return Some(String::from("pattern too long"));
    }
    None
}

const MAX_CAPTURES: usize = 32;
const L_ESC: u8 = b'%';

impl<'a> MatchState<'a> {
    fn new(src: &'a [u8], pat: &'a [u8]) -> Self {
        MatchState {
            src,
            pat,
            captures: Vec::new(),
            level: 0,
        }
    }

    fn at(&self, index: usize) -> Option<u8> {
        self.pat.get(index).copied()
    }

    /// `classend` from lstrlib: index just past the class starting at `p`.
    fn class_end(&self, p: usize) -> usize {
        match self.at(p) {
            Some(L_ESC) => (p + 2).min(self.pat.len()),
            Some(b'[') => {
                let mut i = p + 1;
                if self.at(i) == Some(b'^') {
                    i += 1;
                }
                loop {
                    match self.at(i) {
                        None => return i,
                        Some(b']') if i > p + 1 => return i + 1,
                        Some(L_ESC) => i += 2,
                        Some(_) => i += 1,
                    }
                }
            }
            Some(_) => p + 1,
            None => p,
        }
    }

    fn class_match(&self, c: u8, class: u8) -> bool {
        let letter = class.to_ascii_lowercase();
        let result = match letter {
            b'a' => c.is_ascii_alphabetic(),
            b'c' => c.is_ascii_control(),
            b'd' => c.is_ascii_digit(),
            b'g' => c.is_ascii_graphic(),
            b'l' => c.is_ascii_lowercase(),
            b'p' => c.is_ascii_punctuation(),
            b's' => c == b' ' || (0x09..=0x0d).contains(&c),
            b'u' => c.is_ascii_uppercase(),
            b'w' => c.is_ascii_alphanumeric(),
            b'x' => c.is_ascii_hexdigit(),
            _ => return class == c,
        };
        if class.is_ascii_uppercase() {
            !result
        } else {
            result
        }
    }

    /// Matches `c` against the bracket set starting at `p` (`[`), returning
    /// `(matched, next_pattern_index)`.
    fn match_bracket(&self, c: u8, p: usize, ec: usize) -> bool {
        let mut p = p + 1;
        let mut negate = false;
        if self.at(p) == Some(b'^') {
            negate = true;
            p += 1;
        }
        let mut found = false;
        while p < ec {
            match self.at(p) {
                Some(L_ESC) => {
                    p += 1;
                    if let Some(cls) = self.at(p) {
                        if self.class_match(c, cls) {
                            found = true;
                        }
                    }
                    p += 1;
                }
                Some(b'-') if p + 1 < ec => {
                    // Range like `a-z`; a trailing `-` is a literal.
                    let start = self.pat[p - 1];
                    let end = self.pat[p + 1];
                    if start <= c && c <= end {
                        found = true;
                    }
                    p += 2;
                }
                Some(value) => {
                    if value == c {
                        found = true;
                    }
                    p += 1;
                }
                None => break,
            }
        }
        found != negate
    }

    fn single_match(&self, s: usize, p: usize, ep: usize) -> bool {
        let Some(c) = self.src.get(s).copied() else {
            return false;
        };
        match self.pat[p] {
            b'.' => true,
            L_ESC => self.class_match(c, self.pat[p + 1]),
            b'[' => self.match_bracket(c, p, ep - 1),
            literal => literal == c,
        }
    }

    fn match_balance(&mut self, s: usize, p: usize) -> Option<usize> {
        let open = self.at(p)?;
        let close = self.at(p + 1)?;
        if self.src.get(s) != Some(&open) {
            return None;
        }
        let mut depth = 1;
        let mut i = s + 1;
        while i < self.src.len() {
            if self.src[i] == close {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            } else if self.src[i] == open {
                depth += 1;
            }
            i += 1;
        }
        None
    }

    fn start_capture(&mut self, s: usize, p: usize, what: usize) -> Option<usize> {
        if self.level >= MAX_CAPTURES {
            return None;
        }
        let capture = if what == 0 {
            Capture::Open(s)
        } else {
            Capture::Position(s)
        };
        self.captures.push(capture);
        let level = self.level;
        self.level += 1;
        let result = self.do_match(s, p);
        self.level = level;
        if result.is_none() {
            self.captures.pop();
        }
        result
    }

    fn end_capture(&mut self, s: usize, p: usize) -> Option<usize> {
        if self.level == 0 {
            return None;
        }
        let start = match self.captures[self.level - 1] {
            Capture::Open(start) => start,
            _ => return None,
        };
        self.captures[self.level - 1] = Capture::Span(start, s);
        let result = self.do_match(s, p);
        if result.is_none() {
            // Backtracking: the capture is unfinished again, not discarded.
            self.captures[self.level - 1] = Capture::Open(start);
        }
        result
    }

    fn match_capture(&self, s: usize, index: usize) -> Option<usize> {
        let index = index as usize;
        if index >= self.level {
            return None;
        }
        match self.captures[self.level - index - 1] {
            Capture::Span(a, b) => {
                let len = b - a;
                if self.src.len() - s >= len && self.src[a..b] == self.src[s..s + len] {
                    Some(s + len)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn max_expand(&mut self, s: usize, p: usize, ep: usize) -> Option<usize> {
        let mut i = 0;
        while self.single_match(s + i, p, ep) {
            i += 1;
        }
        loop {
            if let Some(result) = self.do_match(s + i, ep + 1) {
                return Some(result);
            }
            if i == 0 {
                return None;
            }
            i -= 1;
        }
    }

    fn min_expand(&mut self, mut s: usize, p: usize, ep: usize) -> Option<usize> {
        loop {
            if let Some(result) = self.do_match(s, ep + 1) {
                return Some(result);
            }
            if self.single_match(s, p, ep) {
                s += 1;
            } else {
                return None;
            }
        }
    }

    fn do_match(&mut self, mut s: usize, mut p: usize) -> Option<usize> {
        loop {
            let Some(pc) = self.at(p) else {
                return Some(s);
            };
            match pc {
                b'(' => {
                    return if self.at(p + 1) == Some(b')') {
                        self.start_capture(s, p + 2, 1)
                    } else {
                        self.start_capture(s, p + 1, 0)
                    };
                }
                b')' => return self.end_capture(s, p + 1),
                b'$' if p + 1 == self.pat.len() => {
                    return if s == self.src.len() { Some(s) } else { None };
                }
                L_ESC => match self.at(p + 1) {
                    Some(b'b') => {
                        let Some(next) = self.match_balance(s, p + 2) else {
                            return None;
                        };
                        s = next;
                        p += 4;
                        continue;
                    }
                    Some(b'f') => {
                        p += 2;
                        if self.at(p) != Some(b'[') {
                            return None;
                        }
                        let mut ep = p + 1;
                        while ep < self.pat.len() && self.pat[ep] != b']' {
                            ep += 1;
                        }
                        let previous = if s == 0 { 0u8 } else { self.src[s - 1] };
                        let current = self.src.get(s).copied().unwrap_or(0);
                        if self.match_bracket(current, p, ep) && !self.match_bracket(previous, p, ep) {
                            p = ep + 1;
                            continue;
                        }
                        return None;
                    }
                    Some(b'0'..=b'9') => {
                        let index = (self.at(p + 1).unwrap() - b'0') as usize;
                        let Some(next) = self.match_capture(s, index) else {
                            return None;
                        };
                        s = next;
                        p += 2;
                        continue;
                    }
                    _ => {}
                },
                _ => {}
            }

            let ep = self.class_end(p);
            let quantifier = self.at(ep);
            match quantifier {
                Some(b'?') => {
                    if self.single_match(s, p, ep) {
                        if let Some(result) = self.do_match(s + 1, ep + 1) {
                            return Some(result);
                        }
                    }
                    p = ep + 1;
                }
                Some(b'*') => return self.max_expand(s, p, ep),
                Some(b'+') => {
                    if !self.single_match(s, p, ep) {
                        return None;
                    }
                    return self.max_expand(s + 1, p, ep);
                }
                Some(b'-') => return self.min_expand(s, p, ep),
                _ => {
                    if !self.single_match(s, p, ep) {
                        return None;
                    }
                    s += 1;
                    p = ep;
                }
            }
        }
    }
}

/// Finds the first match of `pattern` in `src` starting at byte `init`.
///
/// `anchor` mirrors `^` handling: patterns starting with `^` only try `init`.
pub fn find(src: &[u8], pattern: &[u8], init: usize) -> Result<Option<Match>, String> {
    if let Some(error) = matches_error(pattern) {
        return Err(error);
    }
    let anchored = pattern.first() == Some(&b'^');
    let pattern = if anchored { &pattern[1..] } else { pattern };
    let mut s = init.min(src.len());
    loop {
        let mut state = MatchState::new(src, pattern);
        if let Some(end) = state.do_match(s, 0) {
            let mut captures = Vec::new();
            // `level` counts open captures still pending; finished ones live in
            // `captures`, innermost last.
            let level = state.level;
            for (index, capture) in state.captures.iter().enumerate() {
                let _ = index;
                match capture {
                    Capture::Span(a, b) => captures.push(Some((*a, *b))),
                    Capture::Position(pos) => captures.push(Some((*pos, usize::MAX))),
                    Capture::Open(_) => {}
                }
            }
            if captures.is_empty() && level > 0 {
                // Unfinished whole-pattern capture: treat as the match span.
                captures.push(Some((s, end)));
            }
            return Ok(Some(Match {
                start: s,
                end,
                captures,
            }));
        }
        if anchored || s >= src.len() {
            return Ok(None);
        }
        s += 1;
    }
}

/// Expands `%0`..`%9` in a replacement string.
pub fn expand_replacement(template: &[u8], src: &[u8], found: &Match) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < template.len() {
        let c = template[i];
        if c == L_ESC && i + 1 < template.len() {
            let next = template[i + 1];
            match next {
                b'0' => {
                    out.extend_from_slice(&src[found.start..found.end]);
                    i += 2;
                    continue;
                }
                b'1'..=b'9' => {
                    let index = (next - b'1') as usize;
                    if let Some(Some((a, b))) = found.captures.get(index) {
                        if *b == usize::MAX {
                            out.extend_from_slice(&(a + 1).to_string().into_bytes());
                        } else {
                            out.extend_from_slice(&src[*a..*b]);
                        }
                    }
                    i += 2;
                    continue;
                }
                // Lua's `add_s`: any other escape stands for the character
                // itself, so `%%` yields a single `%`.
                _ => {
                    out.push(next);
                    i += 2;
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// The capture list as Lua values would see it (whole match when no captures).
pub fn capture_spans(src: &[u8], found: &Match) -> Vec<(usize, usize)> {
    let _ = src;
    if found.captures.is_empty() {
        return std::vec![(found.start, found.end)];
    }
    explicit_captures(found)
}

/// Only the explicit captures - what `find`, `gmatch` and `gsub` report.
pub fn explicit_captures(found: &Match) -> Vec<(usize, usize)> {
    found
        .captures
        .iter()
        .flatten()
        .map(|(a, b)| (*a, if *b == usize::MAX { *a } else { *b }))
        .collect()
}

/// Position captures report a 1-based index instead of a substring.
pub fn capture_is_position(found: &Match, index: usize) -> bool {
    matches!(found.captures.get(index), Some(Some((_, b))) if *b == usize::MAX)
}

/// Length of `src` as used by the pattern engine.
pub fn subject_len(src: &[u8]) -> usize {
    src.len()
}
