//! Primitive operations shared by the compiler's constant folder and the VM:
//! number formatting, string/number coercion, comparison, arithmetic.
//!
//! Keeping them in one place guarantees that `2 + 3` folded at compile time
//! behaves exactly like `2 + 3` executed at runtime.

use crate::bytes::Str;
use crate::vm::value::{format_g, number_to_string};
use std::string::String;
use std::vec::Vec;

/// Lua truthiness: everything except `nil` and `false`.
pub fn truthy(value: &crate::vm::value::Value) -> bool {
    value.truthy()
}

/// Number -> string exactly like Luau (`tostring(1/3)` = "0.33333333333333").
pub fn num_to_bytes(n: f64) -> Vec<u8> {
    number_to_string(n).into_bytes()
}

/// String -> number with Luau's rules (hex, whitespace, decimals).
pub fn str_to_num(bytes: &[u8]) -> Option<f64> {
    let text = core::str::from_utf8(bytes).ok()?.trim();
    if text.is_empty() {
        return None;
    }
    let (sign, rest) = match text.as_bytes()[0] {
        b'-' => (-1.0, &text[1..]),
        b'+' => (1.0, &text[1..]),
        _ => (1.0, text),
    };
    let rest = rest.trim_start();
    if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        let value = parse_hex(hex)?;
        return Some(sign * value);
    }
    if let Some(bin) = rest.strip_prefix("0b").or_else(|| rest.strip_prefix("0B")) {
        let value = u64::from_str_radix(bin, 2).ok()?;
        return Some(sign * value as f64);
    }
    rest.parse::<f64>().ok().map(|v| sign * v)
}

fn parse_hex(text: &str) -> Option<f64> {
    if text.is_empty() {
        return None;
    }
    // Hex floats: 0x1p4 / 0x1.8p1
    if let Some(index) = text.find(['p', 'P']) {
        let mantissa = &text[..index];
        let exponent: i32 = text[index + 1..].parse().ok()?;
        let (int_part, frac_part) = match mantissa.find('.') {
            Some(dot) => (&mantissa[..dot], &mantissa[dot + 1..]),
            None => (mantissa, ""),
        };
        let mut value = u64::from_str_radix(if int_part.is_empty() { "0" } else { int_part }, 16).ok()? as f64;
        let mut scale = 1.0 / 16.0;
        for c in frac_part.chars() {
            value += c.to_digit(16)? as f64 * scale;
            scale /= 16.0;
        }
        return Some(value * 2f64.powi(exponent));
    }
    let (int_part, frac_part) = match text.find('.') {
        Some(dot) => (&text[..dot], &text[dot + 1..]),
        None => (text, ""),
    };
    let mut value = u64::from_str_radix(if int_part.is_empty() { "0" } else { int_part }, 16).ok()? as f64;
    let mut scale = 1.0 / 16.0;
    for c in frac_part.chars() {
        value += c.to_digit(16)? as f64 * scale;
        scale /= 16.0;
    }
    Some(value)
}

/// `a .. b` operand coercion ("1" .. 2 -> "12"); errors mirror Luau.
pub fn to_concat_bytes(value: &crate::vm::value::Value) -> Option<Vec<u8>> {
    use crate::vm::value::Value;
    match value {
        Value::Str(s) => Some(s.as_bytes().to_vec()),
        Value::Num(n) => Some(num_to_bytes(*n)),
        _ => None,
    }
}

/// Numeric operand coercion (`"10" + 5`).
pub fn to_number(value: &crate::vm::value::Value) -> Option<f64> {
    use crate::vm::value::Value;
    match value {
        Value::Num(n) => Some(*n),
        Value::Str(s) => str_to_num(s.as_bytes()),
        _ => None,
    }
}

/// Lua `%` (result takes the divisor's sign).
pub fn lua_mod(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        return f64::NAN;
    }
    let mut r = a - (a / b).floor() * b;
    if r != 0.0 && (r < 0.0) != (b < 0.0) {
        r += b;
    }
    r
}

pub fn lua_idiv(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        return if a == 0.0 { f64::NAN } else {
            // Luau: x//0 is inf with the sign of x/0.
            if (a > 0.0) == (b.is_sign_positive()) {
                f64::INFINITY
            } else {
                f64::NEG_INFINITY
            }
        };
    }
    (a / b).floor()
}

pub fn lua_pow(a: f64, b: f64) -> f64 {
    // `powf` lowers to the platform libm, which matches Luau bit for bit.
    a.powf(b)
}

pub fn compare_str(a: &[u8], b: &[u8]) -> core::cmp::Ordering {
    a.cmp(b)
}

/// `g` formatting exposed for the string library.
pub fn format_number(n: f64, precision: usize) -> String {
    format_g(n, precision)
}

pub fn str_from_bytes(bytes: Vec<u8>) -> Str {
    Str(bytes)
}

/// `string.format("%q", s)`.
pub fn quote_string(bytes: &[u8]) -> String {
    let mut out = String::from("\"");
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            0 => out.push_str("\\0"),
            _ if b < 32 || b == 127 => {
                out.push_str(&format!("\\{:03}", b));
            }
            _ => out.push(b as char),
        }
        let _ = i;
    }
    out.push('"');
    out
}
