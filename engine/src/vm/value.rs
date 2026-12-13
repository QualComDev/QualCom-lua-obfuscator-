//! Runtime values for the QualCom VM.
//!
//! The VM implements Luau semantics on its own value model so the bytecode can
//! run without exposing the original source or its control flow:
//!
//! * `Value` is a small tagged union (`f64` numbers, byte-string `Str`,
//!   reference counted tables/functions).
//! * Tables keep an array part + a hash part and an optional metatable, so
//!   `__index` / `__newindex` / arithmetic metamethods behave like Luau.
//! * Errors are `Value`s (like Luau): `error("x")` throws `String("x")`.

use crate::bytes::Str;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::format;
use std::rc::Rc;
use std::string::String;
use std::vec::Vec;

pub type TableRef = Rc<RefCell<Table>>;
pub type Cell = Rc<RefCell<Value>>;

#[derive(Clone)]
pub enum Value {
    Nil,
    Bool(bool),
    Num(f64),
    Str(Rc<Str>),
    Table(TableRef),
    Func(Rc<Closure>),
    /// Native library function; the payload is the native id plus (optionally)
    /// bound arguments, which is how iterators like `gmatch` carry state.
    Native(u32),
    NativeBound(Rc<NativeClosure>),
    /// Light userdata stand-in used by host bridges (`newproxy` and friends).
    UserData(u32),
}

/// A native function with captured arguments (closures have first-class
/// support in the VM, so library iterators are implemented this way).
pub struct NativeClosure {
    pub id: u32,
    pub locals: Vec<Value>,
    pub name: Str,
}

pub struct Closure {
    pub proto: Rc<crate::vm::bc::Proto>,
    pub upvals: Vec<Cell>,
    pub name: Str,
}

impl Value {
    pub fn str(s: &str) -> Value {
        Value::Str(Rc::new(Str::from_str(s)))
    }

    pub fn bytes(s: &[u8]) -> Value {
        Value::Str(Rc::new(Str::from_bytes(s)))
    }

    pub fn truthy(&self) -> bool {
        !matches!(self, Value::Nil | Value::Bool(false))
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "boolean",
            Value::Num(_) => "number",
            Value::Str(_) => "string",
            Value::Table(_) => "table",
            Value::Func(_) => "function",
            Value::Native(_) | Value::NativeBound(_) => "function",
            Value::UserData(_) => "userdata",
        }
    }

    pub fn as_str(&self) -> Option<&Str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
}

/// Hashable table key (numbers normalised so `1` and `1.0` collide).
#[derive(PartialEq, Eq, PartialOrd, Ord, Clone)]
pub enum Key {
    Bool(bool),
    /// f64 bits, normalized (+0.0 => 0.0, NaN never a key).
    Num(u64),
    Str(Vec<u8>),
    Table(usize),
    Func(usize),
    UserData(u32),
}

pub fn number_key(n: f64) -> u64 {
    if n == 0.0 {
        0u64
    } else {
        n.to_bits()
    }
}

impl Key {
    pub fn from_value(v: &Value) -> Option<Key> {
        Some(match v {
            Value::Bool(b) => Key::Bool(*b),
            Value::Num(n) => {
                if n.is_nan() {
                    return None;
                }
                Key::Num(number_key(*n))
            }
            Value::Str(s) => Key::Str(s.as_bytes().to_vec()),
            Value::Table(t) => Key::Table(Rc::as_ptr(t) as *const u8 as usize),
            Value::Func(f) => Key::Func(Rc::as_ptr(f) as *const u8 as usize),
            Value::Native(id) => Key::UserData(0x8000_0000 | *id),
            Value::NativeBound(f) => Key::Func(Rc::as_ptr(f) as *const u8 as usize),
            Value::UserData(id) => Key::UserData(*id),
            Value::Nil => return None,
        })
    }
}

pub struct Table {
    pub array: Vec<Value>,
    pub hash: BTreeMap<Key, Value>,
    pub meta: Option<TableRef>,
    pub frozen: bool,
}

impl Table {
    pub fn new() -> Table {
        Table {
            array: Vec::new(),
            hash: BTreeMap::new(),
            meta: None,
            frozen: false,
        }
    }

    pub fn with_capacity(array: usize, hash: usize) -> Table {
        Table {
            array: Vec::with_capacity(array),
            hash: BTreeMap::new(),
            meta: None,
            frozen: false,
        }
        .reserve(hash)
    }

    fn reserve(self, _hash: usize) -> Table {
        self
    }

    /// Raw get without metamethods.
    pub fn raw_get(&self, key: &Value) -> Value {
        match key {
            Value::Num(n) => {
                if *n >= 1.0 && n.fract() == 0.0 {
                    let index = *n as usize;
                    if index <= self.array.len() {
                        return self.array[index - 1].clone();
                    }
                }
                match Key::from_value(key) {
                    Some(k) => self.hash.get(&k).cloned().unwrap_or(Value::Nil),
                    None => Value::Nil,
                }
            }
            _ => match Key::from_value(key) {
                Some(k) => self.hash.get(&k).cloned().unwrap_or(Value::Nil),
                None => Value::Nil,
            },
        }
    }

    pub fn raw_set(&mut self, key: Value, value: Value) {
        if self.frozen {
            return;
        }
        match &key {
            Value::Num(n) => {
                if *n >= 1.0 && n.fract() == 0.0 {
                    let index = *n as usize;
                    if index <= self.array.len() {
                        self.array[index - 1] = value;
                        if matches!(self.array[index - 1], Value::Nil) {
                            while matches!(self.array.last(), Some(Value::Nil)) {
                                self.array.pop();
                            }
                        }
                        return;
                    }
                    if index == self.array.len() + 1 {
                        if matches!(value, Value::Nil) {
                            return;
                        }
                        self.array.push(value);
                        // Migrate any consecutive integer keys from the hash part.
                        loop {
                            let next = Key::Num(number_key((self.array.len() + 1) as f64));
                            if let Some(v) = self.hash.remove(&next) {
                                self.array.push(v);
                            } else {
                                break;
                            }
                        }
                        return;
                    }
                    if index > self.array.len() + 1 && matches!(value, Value::Nil) {
                        return;
                    }
                }
            }
            _ => {}
        }
        let Some(k) = Key::from_value(&key) else {
            return;
        };
        if matches!(value, Value::Nil) {
            self.hash.remove(&k);
        } else {
            self.hash.insert(k, value);
        }
    }

    pub fn length(&self) -> usize {
        self.array.len()
    }

    /// Iteration order: array part first, then hash part by key order.
    pub fn next(&self, key: &Value) -> Option<(Value, Value)> {
        match key {
            Value::Nil => {
                if !self.array.is_empty() {
                    return Some((Value::Num(1.0), self.array[0].clone()));
                }
                self.hash.iter().next().map(|(k, v)| (key_to_value(k), v.clone()))
            }
            Value::Num(n) if *n >= 1.0 && n.fract() == 0.0 && (*n as usize) <= self.array.len() => {
                let index = *n as usize;
                if index < self.array.len() {
                    return Some((Value::Num((index + 1) as f64), self.array[index].clone()));
                }
                self.hash.iter().next().map(|(k, v)| (key_to_value(k), v.clone()))
            }
            _ => {
                let key = Key::from_value(key)?;
                let mut iter = self.hash.range((std::ops::Bound::Excluded(key), std::ops::Bound::Unbounded));
                iter.next().map(|(k, v)| (key_to_value(k), v.clone()))
            }
        }
    }
}

pub fn key_to_value(key: &Key) -> Value {
    match key {
        Key::Bool(b) => Value::Bool(*b),
        Key::Num(bits) => Value::Num(f64::from_bits(*bits)),
        Key::Str(bytes) => Value::bytes(bytes),
        Key::Table(ptr) => Value::UserData(*ptr as u32),
        Key::Func(ptr) => Value::UserData(*ptr as u32),
        Key::UserData(id) => Value::UserData(*id),
    }
}

// ------------------------------------------------------------------ numbers
/// Luau-identical number formatting for `tostring` / concat.
///
/// Luau prints the shortest representation that round-trips, using plain
/// decimal form for magnitudes below `1e21` (and for exponents >= -6) and
/// exponent form otherwise, with a two-digit exponent.
pub fn number_to_string(n: f64) -> String {
    if n.is_nan() {
        return String::from("nan");
    }
    if n == f64::INFINITY {
        return String::from("inf");
    }
    if n == f64::NEG_INFINITY {
        return String::from("-inf");
    }
    if n == 0.0 {
        return if n.is_sign_negative() {
            String::from("-0")
        } else {
            String::from("0")
        };
    }
    format_shortest(n)
}

/// `%g`-style formatting used by `string.format("%.<prec>g", n)`.
pub fn format_g(value: f64, precision: usize) -> String {
    if value == 0.0 {
        return String::from("0");
    }
    let precision = precision.max(1);
    let exponent = value.abs().log10().floor() as i32;
    if exponent >= -4 && exponent < precision as i32 {
        let decimals = (precision as i32 - 1 - exponent).max(0) as usize;
        trim_zeros(&format!("{:.*}", decimals, value))
    } else {
        let text = format!("{:.*e}", precision - 1, value);
        let (mantissa, exp) = split_exp(&text, exponent);
        let mut out = trim_zeros(&mantissa);
        out.push('e');
        out.push(if exp < 0 { '-' } else { '+' });
        out.push_str(&format!("{:02}", exp.abs()));
        out
    }
}

/// Splits `"1.5e7"` into `("1.5", 7)`.
fn split_exp(text: &str, fallback: i32) -> (String, i32) {
    match text.split_once('e') {
        Some((mantissa, exp)) => (
            String::from(mantissa),
            exp.parse::<i32>().unwrap_or(fallback),
        ),
        None => (String::from(text), fallback),
    }
}

/// Shortest round-tripping digits, laid out the way Luau prints them.
fn format_shortest(n: f64) -> String {
    let text = format!("{:e}", n); // e.g. "-1.2345e-7"
    let (mantissa, exp) = split_exp(&text, 0);
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa
        .trim_start_matches('-')
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    let integral = n.fract() == 0.0 && n.abs() < 1e21;
    if integral || (exp >= -6 && exp < 21) {
        if exp < 0 {
            out.push_str("0.");
            for _ in 0..(-exp - 1) {
                out.push('0');
            }
            out.push_str(digits);
        } else {
            let exp = exp as usize;
            if digits.len() <= exp {
                out.push_str(digits);
                for _ in 0..(exp + 1 - digits.len()) {
                    out.push('0');
                }
            } else {
                out.push_str(&digits[..exp + 1]);
                if digits.len() > exp + 1 {
                    out.push('.');
                    out.push_str(&digits[exp + 1..]);
                }
            }
        }
    } else {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if exp < 0 { '-' } else { '+' });
        out.push_str(&format!("{:02}", exp.abs()));
    }
    out
}

fn trim_zeros(text: &str) -> String {
    if !text.contains('.') {
        return String::from(text);
    }
    let trimmed = text.trim_end_matches('0');
    let trimmed = trimmed.trim_end_matches('.');
    String::from(trimmed)
}
