//! Byte-string utilities.
//!
//! Luau strings are arbitrary byte sequences; the engine never assumes UTF-8.
//! `Str` is the owned string type used by the lexer, AST and emitter.

use core::fmt;
#[cfg(not(target_arch = "wasm32"))]
use std::string::String as StdString;
#[cfg(not(target_arch = "wasm32"))]
use std::vec::Vec;

/// Owned byte string.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Str(pub Vec<u8>);

impl Str {
    pub fn new() -> Str {
        Str(Vec::new())
    }

    pub fn from_bytes(bytes: &[u8]) -> Str {
        Str(bytes.to_vec())
    }

    pub fn from_str(s: &str) -> Str {
        Str(s.as_bytes().to_vec())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn push(&mut self, b: u8) {
        self.0.push(b);
    }

    pub fn push_bytes(&mut self, b: &[u8]) {
        self.0.extend_from_slice(b);
    }

    pub fn push_str(&mut self, s: &str) {
        self.0.extend_from_slice(s.as_bytes());
    }

    pub fn push_char(&mut self, c: char) {
        let mut buf = [0u8; 4];
        self.0.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    }

    /// Lossy UTF-8 rendering, for messages and identifiers only.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn to_display(&self) -> StdString {
        StdString::from_utf8_lossy(&self.0).into_owned()
    }

    #[cfg(target_arch = "wasm32")]
    pub fn to_display(&self) -> Str {
        self.clone()
    }

    pub fn starts_with(&self, bytes: &[u8]) -> bool {
        self.0.starts_with(bytes)
    }
}

impl fmt::Debug for Str {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.to_display())
    }
}

impl fmt::Display for Str {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_display())
    }
}

impl From<&str> for Str {
    fn from(s: &str) -> Self {
        Str::from_str(s)
    }
}

impl From<&[u8]> for Str {
    fn from(s: &[u8]) -> Self {
        Str::from_bytes(s)
    }
}

/// Simple FNV-1a hash (deterministic across platforms).
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// xorshift64* PRNG: small, deterministic, good enough for obfuscation seeds.
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng {
            state: if seed == 0 { 0x9e37_79b9_7f4a_7c15 } else { seed },
        }
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    /// Uniform-ish integer in `[0, n)`.
    pub fn below(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        self.next_u32() % n
    }

    pub fn ratio(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A tiny JSON writer used to report the engine result.
pub struct Json {
    pub buf: Str,
    /// Stack of container kinds: `true` = object (needs key), `false` = array.
    expects_value: bool,
    needs_comma: Vec<bool>,
    is_object: Vec<bool>,
    pending_value: bool,
}

impl Json {
    pub fn new() -> Json {
        Json {
            buf: Str::new(),
            expects_value: true,
            needs_comma: Vec::new(),
            is_object: Vec::new(),
            pending_value: false,
        }
    }

    /// Whether a value was just written (used by tests, kept for clarity).
    pub fn has_value(&self) -> bool {
        !self.expects_value
    }

    pub fn begin_object(&mut self) -> &mut Self {
        self.comma();
        self.buf.push(b'{');
        self.is_object.push(true);
        self.needs_comma.push(false);
        self.expects_value = false;
        self
    }

    pub fn end_object(&mut self) -> &mut Self {
        self.is_object.pop();
        self.needs_comma.pop();
        self.pending_value = false;
        self.buf.push(b'}');
        self.expects_value = false;
        self
    }

    pub fn begin_array(&mut self) -> &mut Self {
        self.comma();
        self.buf.push(b'[');
        self.is_object.push(false);
        self.needs_comma.push(false);
        self.expects_value = false;
        self
    }

    pub fn end_array(&mut self) -> &mut Self {
        self.is_object.pop();
        self.needs_comma.pop();
        self.buf.push(b']');
        self.expects_value = false;
        self
    }

    pub fn key(&mut self, name: &str) -> &mut Self {
        self.comma();
        self.string_raw(name.as_bytes());
        self.buf.push(b':');
        // The value that follows must not add a second comma.
        if let Some(last) = self.needs_comma.last_mut() {
            *last = true; // the pair we just opened is already separated
        }
        self.pending_value = true;
        self
    }

    fn comma(&mut self) {
        if self.pending_value {
            // This call writes the value of the key just written.
            self.pending_value = false;
            self.expects_value = false;
            return;
        }
        if let Some(last) = self.needs_comma.last_mut() {
            if *last {
                self.buf.push(b',');
            }
            *last = true;
        }
        self.expects_value = false;
    }

    pub fn string(&mut self, value: &[u8]) -> &mut Self {
        self.comma();
        self.string_raw(value);
        self.after_value();
        self
    }

    fn after_value(&mut self) {
        self.expects_value = false;
    }

    /// Emit a key/value pair in one step (most call sites).
    pub fn field(&mut self, name: &str, value: &[u8]) -> &mut Self {
        self.key(name);
        self.string(value);
        self
    }

    pub fn number(&mut self, value: f64) -> &mut Self {
        self.comma();
        if value.is_finite() {
            let mut buf = [0u8; 32];
            let mut len = 0usize;
            let mut v = value;
            if v < 0.0 {
                self.buf.push(b'-');
                v = -v;
            }
            let integral = v == v.trunc() && v < 1e15;
            if integral {
                let mut n = v as u64;
                if n == 0 {
                    self.buf.push(b'0');
                } else {
                    while n > 0 {
                        buf[len] = b'0' + (n % 10) as u8;
                        n /= 10;
                        len += 1;
                    }
                    while len > 0 {
                        len -= 1;
                        self.buf.push(buf[len]);
                    }
                }
            } else {
                // Fixed 17 significant digits for non-integers / NaN / inf.
                let text = std::format!("{}", v);
                self.buf.push_bytes(text.as_bytes());
            }
        } else {
            self.buf.push(b'n');
            self.buf.push(b'u');
            self.buf.push(b'l');
            self.buf.push(b'l');
        }
        self
    }

    pub fn uint(&mut self, value: u64) -> &mut Self {
        self.number(value as f64)
    }

    pub fn bool(&mut self, value: bool) -> &mut Self {
        self.comma();
        self.buf.push_bytes(if value { b"true" } else { b"false" });
        self
    }

    pub fn null(&mut self) -> &mut Self {
        self.comma();
        self.buf.push_bytes(b"null");
        self
    }

    fn string_raw(&mut self, bytes: &[u8]) {
        self.buf.push(b'"');
        for &b in bytes {
            match b {
                b'"' => self.buf.push_bytes(b"\\\""),
                b'\\' => self.buf.push_bytes(b"\\\\"),
                b'\n' => self.buf.push_bytes(b"\\n"),
                b'\r' => self.buf.push_bytes(b"\\r"),
                b'\t' => self.buf.push_bytes(b"\\t"),
                0x08 => self.buf.push_bytes(b"\\b"),
                0x0c => self.buf.push_bytes(b"\\f"),
                0x20..=0x7e => self.buf.push(b),
                _ => {
                    self.buf.push_bytes(b"\\u00");
                    let hex = b"0123456789abcdef";
                    self.buf.push(hex[(b >> 4) as usize]);
                    self.buf.push(hex[(b & 0xf) as usize]);
                }
            }
        }
        self.buf.push(b'"');
    }

    /// Raw JSON fragment (already valid JSON).
    pub fn raw(&mut self, json: &[u8]) -> &mut Self {
        self.comma();
        self.buf.push_bytes(json);
        self
    }
}
