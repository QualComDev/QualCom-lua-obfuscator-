//! Native standard library for the VM (verification runtime).
//!
//! Covers the Luau base library plus `math`, `string`, `table`, `bit32` and the
//! parts of `os` scripts touch. Executor-only globals are stubbed so a script
//! that uses them can still be verified end-to-end.
//!
//! Registration is by **name**: the compiler lowers globals to `GetGlobal`
//! with a string constant, so the library is a plain table like in Luau.

use crate::vm::interpreter::{Vm, VmResult};
use crate::vm::ops;
use crate::vm::pattern;
use crate::vm::value::{number_to_string, NativeClosure, Table, TableRef, Value};
use std::cell::RefCell;
use std::format;
use std::rc::Rc;
use std::string::String;
use std::vec::Vec;

pub fn install(vm: &mut Vm) {
    let globals = vm.globals.clone();
    let mut names: Vec<(String, u32)> = Vec::new();
    register_all(&mut names);
    for (name, id) in names {
        globals
            .borrow_mut()
            .raw_set(Value::str(&name), Value::Native(id));
    }
    // `_G` is the globals table itself.
    globals.borrow_mut().raw_set(Value::str("_G"), Value::Table(globals.clone()));
    // Library tables.
    let string = make_library(&string_functions());
    let table = make_library(&table_functions());
    let math = make_library(&math_functions());
    let bit32 = make_library(&bit32_functions());
    let os = make_library(&os_functions());
    globals.borrow_mut().raw_set(Value::str("string"), Value::Table(string.clone()));
    globals.borrow_mut().raw_set(Value::str("table"), Value::Table(table));
    globals.borrow_mut().raw_set(Value::str("math"), Value::Table(math));
    globals.borrow_mut().raw_set(Value::str("bit32"), Value::Table(bit32));
    globals.borrow_mut().raw_set(Value::str("os"), Value::Table(os.clone()));
    // `os.time`/`os.clock` are enough for most scripts.
    globals.borrow_mut().raw_set(Value::str("tick"), Value::Native(N_TICK));
    // Executor surface, harmless during verification.
    for name in [
        "getgenv", "getrenv", "getfenv", "setfenv", "getreg", "getgc", "getrawmetatable",
        "setreadonly", "hookfunction", "hookmetamethod", "checkcaller", "islclosure",
        "identifyexecutor", "queue_on_teleport", "firetouchinterest", "getconnections",
        "syn", "debug", "task", "typeof", "warn", "wait", "delay",
    ] {
        if globals.borrow().raw_get(&Value::str(name)).type_name() == "nil" {
            globals
                .borrow_mut()
                .raw_set(Value::str(name), Value::Native(N_STUB));
        }
    }
}

fn make_library(functions: &[(&'static str, u32)]) -> TableRef {
    let table = Rc::new(RefCell::new(Table::new()));
    for (name, id) in functions {
        table
            .borrow_mut()
            .raw_set(Value::str(name), Value::Native(*id));
    }
    table
}

const N_EPRINT: u32 = 0;
const N_TOSTRING: u32 = 1;
const N_TONUMBER: u32 = 2;
const N_TYPE: u32 = 3;
const N_TYPEOF: u32 = 4;
const N_PCALL: u32 = 5;
const N_ERROR: u32 = 6;
const N_ASSERT: u32 = 7;
const N_SELECT: u32 = 8;
const N_RAWGET: u32 = 9;
const N_RAWSET: u32 = 10;
const N_RAWLEN: u32 = 11;
const N_RAWEQUAL: u32 = 12;
const N_SETMETATABLE: u32 = 13;
const N_GETMETATABLE: u32 = 14;
const N_NEXT: u32 = 15;
const N_PAIRS: u32 = 16;
const N_IPAIRS: u32 = 17;
const N_IPAIRS_ITER: u32 = 67;
const N_GMATCH_ITER: u32 = 68;
const N_UNPACK: u32 = 18;
const N_NEWPROXY: u32 = 19;
const N_COLLECTGARBAGE: u32 = 20;
const N_STUB: u32 = 21;
const N_STR_LEN: u32 = 22;
const N_STR_SUB: u32 = 23;
const N_STR_UPPER: u32 = 24;
const N_STR_LOWER: u32 = 25;
const N_STR_REP: u32 = 26;
const N_STR_BYTE: u32 = 27;
const N_STR_CHAR: u32 = 28;
const N_STR_FORMAT: u32 = 29;
const N_STR_FIND: u32 = 30;
const N_STR_MATCH: u32 = 31;
const N_STR_GMATCH: u32 = 32;
const N_STR_GSUB: u32 = 33;
const N_STR_SPLIT: u32 = 34;
const N_STR_REVERSE: u32 = 35;
const N_TBL_INSERT: u32 = 36;
const N_TBL_REMOVE: u32 = 37;
const N_TBL_CONCAT: u32 = 38;
const N_TBL_SORT: u32 = 39;
const N_TBL_UNPACK: u32 = 40;
const N_TBL_CREATE: u32 = 41;
const N_TBL_FIND: u32 = 42;
const N_TBL_CLEAR: u32 = 43;
const N_MATH_ABS: u32 = 44;
const N_MATH_FLOOR: u32 = 45;
const N_MATH_CEIL: u32 = 46;
const N_MATH_MAX: u32 = 47;
const N_MATH_MIN: u32 = 48;
const N_MATH_SQRT: u32 = 49;
const N_MATH_RANDOM: u32 = 50;
const N_MATH_RANDOMSEED: u32 = 51;
const N_MATH_FMOD: u32 = 52;
const N_MATH_POW: u32 = 53;
const N_MATH_CLAMP: u32 = 54;
const N_MATH_ROUND: u32 = 55;
const N_MATH_SIGN: u32 = 56;
const N_BIT_BAND: u32 = 57;
const N_BIT_BOR: u32 = 58;
const N_BIT_BXOR: u32 = 59;
const N_BIT_BNOT: u32 = 60;
const N_BIT_LSHIFT: u32 = 61;
const N_BIT_RSHIFT: u32 = 62;
const N_BIT_ARSHIFT: u32 = 63;
const N_OS_TIME: u32 = 64;
const N_OS_CLOCK: u32 = 65;
const N_TICK: u32 = 66;

fn register_all(out: &mut Vec<(String, u32)>) {
    for (name, id) in [
        ("print", N_EPRINT),
        ("tostring", N_TOSTRING),
        ("tonumber", N_TONUMBER),
        ("type", N_TYPE),
        ("typeof", N_TYPEOF),
        ("pcall", N_PCALL),
        ("error", N_ERROR),
        ("assert", N_ASSERT),
        ("select", N_SELECT),
        ("rawget", N_RAWGET),
        ("rawset", N_RAWSET),
        ("rawlen", N_RAWLEN),
        ("rawequal", N_RAWEQUAL),
        ("setmetatable", N_SETMETATABLE),
        ("getmetatable", N_GETMETATABLE),
        ("next", N_NEXT),
        ("pairs", N_PAIRS),
        ("ipairs", N_IPAIRS),
        ("unpack", N_UNPACK),
        ("newproxy", N_NEWPROXY),
        ("collectgarbage", N_COLLECTGARBAGE),
    ] {
        out.push((String::from(name), id));
    }
}

fn string_functions() -> Vec<(&'static str, u32)> {
    std::vec![
        ("len", N_STR_LEN),
        ("sub", N_STR_SUB),
        ("upper", N_STR_UPPER),
        ("lower", N_STR_LOWER),
        ("rep", N_STR_REP),
        ("byte", N_STR_BYTE),
        ("char", N_STR_CHAR),
        ("format", N_STR_FORMAT),
        ("find", N_STR_FIND),
        ("match", N_STR_MATCH),
        ("gmatch", N_STR_GMATCH),
        ("gsub", N_STR_GSUB),
        ("split", N_STR_SPLIT),
        ("reverse", N_STR_REVERSE),
    ]
}

fn table_functions() -> Vec<(&'static str, u32)> {
    std::vec![
        ("insert", N_TBL_INSERT),
        ("remove", N_TBL_REMOVE),
        ("concat", N_TBL_CONCAT),
        ("sort", N_TBL_SORT),
        ("unpack", N_TBL_UNPACK),
        ("create", N_TBL_CREATE),
        ("find", N_TBL_FIND),
        ("clear", N_TBL_CLEAR),
    ]
}

fn math_functions() -> Vec<(&'static str, u32)> {
    std::vec![
        ("abs", N_MATH_ABS),
        ("floor", N_MATH_FLOOR),
        ("ceil", N_MATH_CEIL),
        ("max", N_MATH_MAX),
        ("min", N_MATH_MIN),
        ("sqrt", N_MATH_SQRT),
        ("random", N_MATH_RANDOM),
        ("randomseed", N_MATH_RANDOMSEED),
        ("fmod", N_MATH_FMOD),
        ("pow", N_MATH_POW),
        ("clamp", N_MATH_CLAMP),
        ("round", N_MATH_ROUND),
        ("sign", N_MATH_SIGN),
    ]
}

fn bit32_functions() -> Vec<(&'static str, u32)> {
    std::vec![
        ("band", N_BIT_BAND),
        ("bor", N_BIT_BOR),
        ("bxor", N_BIT_BXOR),
        ("bnot", N_BIT_BNOT),
        ("lshift", N_BIT_LSHIFT),
        ("rshift", N_BIT_RSHIFT),
        ("arshift", N_BIT_ARSHIFT),
    ]
}

fn os_functions() -> Vec<(&'static str, u32)> {
    std::vec![("time", N_OS_TIME), ("clock", N_OS_CLOCK)]
}

pub fn call_native(vm: &mut Vm, id: u32, args: Vec<Value>) -> VmResult<Vec<Value>> {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Nil);
    let num = |i: usize| vm.to_number(&arg(i));
    match id {
        N_EPRINT => {
            let mut parts = Vec::new();
            for value in &args {
                let text = vm.tostring(value)?;
                parts.push(String::from_utf8_lossy(text.as_str().map(|s| s.as_bytes()).unwrap_or(b"?")).into_owned());
            }
            vm.output.push(parts.join("	"));
            Ok(Vec::new())
        }
        N_TOSTRING => Ok(std::vec![vm.tostring(&arg(0))?]),
        N_TONUMBER => {
            let base = num(1);
            let result = match &arg(0) {
                Value::Num(n) => Some(*n),
                Value::Str(s) => match base {
                    Some(base) if base != 10.0 => {
                        let text = String::from_utf8_lossy(s.as_bytes()).into_owned();
                        u64::from_str_radix(text.trim(), base as u32).ok().map(|v| v as f64)
                    }
                    _ => ops::str_to_num(s.as_bytes()),
                },
                _ => None,
            };
            Ok(std::vec![result.map(Value::Num).unwrap_or(Value::Nil)])
        }
        N_TYPE => Ok(std::vec![Value::str(arg(0).type_name())]),
        N_TYPEOF => Ok(std::vec![Value::str(typeof_name(&arg(0)))]),
        N_PCALL => {
            let callee = arg(0);
            let rest: Vec<Value> = args.iter().skip(1).cloned().collect();
            match vm.call(&callee, rest, -1) {
                Ok(mut values) => {
                    let mut out = std::vec![Value::Bool(true)];
                    out.append(&mut values);
                    Ok(out)
                }
                Err(err) => Ok(std::vec![Value::Bool(false), err]),
            }
        }
        N_ERROR => {
            let message = arg(0);
            Err(vm.tostring(&message).unwrap_or(message))
        }
        N_ASSERT => {
            if arg(0).truthy() {
                Ok(args)
            } else {
                let message = arg(1);
                Err(match message {
                    Value::Nil => Value::str("assertion failed!"),
                    other => vm.tostring(&other).unwrap_or(other),
                })
            }
        }
        N_SELECT => {
            let index = arg(0);
            if let Value::Str(s) = &index {
                if s.as_bytes() == b"#" {
                    return Ok(std::vec![Value::Num((args.len() - 1) as f64)]);
                }
            }
            let n = num(0).unwrap_or(0.0) as i64;
            let rest: Vec<Value> = args.iter().skip(1).cloned().collect();
            let start = if n < 0 {
                (rest.len() as i64 + n).max(0) as usize
            } else {
                (n - 1).max(0) as usize
            };
            Ok(rest.into_iter().skip(start).collect())
        }
        N_RAWGET => match arg(0) {
            Value::Table(table) => Ok(std::vec![table.borrow().raw_get(&arg(1))]),
            _ => Err(Value::str("rawget expects a table")),
        },
        N_RAWSET => match arg(0) {
            Value::Table(table) => {
                table.borrow_mut().raw_set(arg(1), arg(2));
                Ok(std::vec![Value::Table(table)])
            }
            _ => Err(Value::str("rawset expects a table")),
        },
        N_RAWLEN => match arg(0) {
            Value::Table(table) => Ok(std::vec![Value::Num(table.borrow().length() as f64)]),
            Value::Str(s) => Ok(std::vec![Value::Num(s.len() as f64)]),
            _ => Err(Value::str("rawlen expects a table or string")),
        },
        N_RAWEQUAL => Ok(std::vec![Value::Bool(vm.raw_equal(&arg(0), &arg(1)))]),
        N_SETMETATABLE => match arg(0) {
            Value::Table(table) => {
                let meta = match arg(1) {
                    Value::Table(t) => Some(t),
                    Value::Nil => None,
                    _ => return Err(Value::str("setmetatable expects a table or nil")),
                };
                table.borrow_mut().meta = meta;
                Ok(std::vec![Value::Table(table)])
            }
            _ => Err(Value::str("setmetatable expects a table")),
        },
        N_GETMETATABLE => match &arg(0) {
            Value::Table(table) => Ok(std::vec![table
                .borrow()
                .meta
                .clone()
                .map(Value::Table)
                .unwrap_or(Value::Nil)]),
            _ => Ok(std::vec![Value::Nil]),
        },
        N_NEXT => {
            let Value::Table(table) = arg(0) else {
                return Err(Value::str("next expects a table"));
            };
            let key = arg(1);
            let next = table.borrow().next(&key);
            match next {
                Some((k, v)) => Ok(std::vec![k, v]),
                None => Ok(std::vec![Value::Nil]),
            }
        }
        N_PAIRS => {
            let value = arg(0);
            let Value::Table(table) = &value else {
                return Err(Value::str("pairs expects a table"));
            };
            let meta = table.borrow().meta.clone();
            if let Some(meta) = meta {
                let handler = meta.borrow().raw_get(&Value::str("__iter"));
                if !matches!(handler, Value::Nil) {
                    let results = vm.call(&handler, std::vec![value], 3)?;
                    return Ok(results);
                }
            }
            Ok(std::vec![
                Value::Native(N_NEXT),
                value.clone(),
                Value::Nil,
            ])
        }
        N_GMATCH_ITER => {
            // state = { subject, pattern, position, last_end }
            let Value::Table(state) = arg(0) else {
                return Ok(std::vec![Value::Nil]);
            };
            let (subject, pattern, position, last_end) = {
                let borrowed = state.borrow();
                let subject = borrowed.array.first().cloned().unwrap_or(Value::Nil);
                let pattern = borrowed.array.get(1).cloned().unwrap_or(Value::Nil);
                let position = borrowed.array.get(2).cloned().unwrap_or(Value::Num(0.0));
                let last_end = borrowed.array.get(3).cloned().unwrap_or(Value::Num(0.0));
                (subject, pattern, position, last_end)
            };
            let subject = arg_str(&subject)?;
            let pattern = arg_str(&pattern)?;
            let mut position = vm.to_number(&position).unwrap_or(0.0) as usize;
            let mut last_end = vm
                .to_number(&last_end)
                .map(|n| n.max(0.0) as usize)
                .unwrap_or(usize::MAX);
            loop {
                if position > subject.len() {
                    return Ok(std::vec![Value::Nil]);
                }
                let found = match pattern::find(&subject, &pattern, position) {
                    Ok(Some(found)) => found,
                    _ => return Ok(std::vec![Value::Nil]),
                };
                if found.end == last_end && found.start == position {
                    position += 1;
                    last_end = usize::MAX;
                    continue;
                }
                position = found.end;
                last_end = found.end;
                {
                    let mut borrowed = state.borrow_mut();
                    borrowed.array[2] = Value::Num(position as f64);
                    borrowed.array[3] = Value::Num(last_end as f64);
                }
                let spans = pattern::explicit_captures(&found);
                if spans.is_empty() {
                    return Ok(std::vec![Value::bytes(&subject[found.start..found.end])]);
                }
                let mut out = Vec::new();
                for (index, (a, b)) in spans.iter().enumerate() {
                    if pattern::capture_is_position(&found, index) {
                        out.push(Value::Num((a + 1) as f64));
                    } else {
                        out.push(Value::bytes(&subject[*a..*b]));
                    }
                }
                return Ok(out);
            }
        }
        N_IPAIRS_ITER => {
            // ipairs iterator: (table, index) -> index+1, value
            let Value::Table(table) = arg(0) else {
                return Err(Value::str("invalid ipairs state"));
            };
            let index = num(1).unwrap_or(0.0) + 1.0;
            let value = table.borrow().raw_get(&Value::Num(index));
            if matches!(value, Value::Nil) {
                return Ok(std::vec![Value::Nil]);
            }
            Ok(std::vec![Value::Num(index), value])
        }
        N_IPAIRS => {
            let value = arg(0);
            Ok(std::vec![
                Value::Native(N_IPAIRS_ITER),
                value,
                Value::Num(0.0),
            ])
        }
        N_UNPACK | N_TBL_UNPACK => {
            let Value::Table(table) = arg(0) else {
                return Err(Value::str("unpack expects a table"));
            };
            let table = table.borrow();
            let start = num(1).unwrap_or(1.0).max(1.0) as usize;
            let end = num(2).unwrap_or(table.array.len() as f64) as usize;
            let mut out = Vec::new();
            for i in start..=end.max(start) {
                out.push(table.array.get(i - 1).cloned().unwrap_or(Value::Nil));
            }
            Ok(out)
        }
        N_NEWPROXY => Ok(std::vec![Value::UserData(vm.next_random() as u32)]),
        N_COLLECTGARBAGE => Ok(std::vec![Value::Num(0.0)]),
        N_STUB => Ok(Vec::new()),
        N_STR_LEN => Ok(std::vec![Value::Num(arg_str(&arg(0))?.len() as f64)]),
        N_STR_SUB => {
            let bytes = arg_str(&arg(0))?;
            let len = bytes.len() as i64;
            let mut start = num(1).unwrap_or(1.0) as i64;
            let mut end = num(2).unwrap_or(-1.0) as i64;
            if start < 0 {
                start = (len + start + 1).max(1);
            } else if start == 0 {
                start = 1;
            }
            if end < 0 {
                end = len + end + 1;
            } else if end > len {
                end = len;
            }
            if start > end {
                return Ok(std::vec![Value::bytes(b"")]);
            }
            let slice = &bytes[(start - 1) as usize..end as usize];
            Ok(std::vec![Value::bytes(slice)])
        }
        N_STR_UPPER => {
            let bytes = arg_str(&arg(0))?;
            Ok(std::vec![Value::bytes(&bytes.to_ascii_uppercase())])
        }
        N_STR_LOWER => {
            let bytes = arg_str(&arg(0))?;
            Ok(std::vec![Value::bytes(&bytes.to_ascii_lowercase())])
        }
        N_STR_REP => {
            let bytes = arg_str(&arg(0))?;
            // Luau's `string.rep` takes only (s, n); a separator is ignored.
            let count = num(1).unwrap_or(0.0).max(0.0) as usize;
            let mut out = Vec::new();
            for _ in 0..count {
                out.extend_from_slice(&bytes);
            }
            Ok(std::vec![Value::bytes(&out)])
        }
        N_STR_BYTE => {
            let bytes = arg_str(&arg(0))?;
            let start = num(1).unwrap_or(1.0) as usize;
            let end = num(2).unwrap_or(start as f64) as usize;
            let mut out = Vec::new();
            for i in start..=end {
                if let Some(b) = bytes.get(i - 1) {
                    out.push(Value::Num(*b as f64));
                }
            }
            Ok(out)
        }
        N_STR_CHAR => {
            let mut out = Vec::new();
            for i in 0..args.len() {
                if let Some(n) = num(i) {
                    out.push(n as u8);
                }
            }
            Ok(std::vec![Value::bytes(&out)])
        }
        N_STR_FORMAT => format_string(vm, &arg(0), &args[1..]),
        N_STR_FIND | N_STR_MATCH => pattern_find(vm, id == N_STR_MATCH, &args),
        N_STR_GMATCH => {
            // Closures are not first class in this VM yet, so return a native
            // iterator that carries the subject/pattern through a table.
            let subject = arg_str(&arg(0))?;
            let pattern = arg_str(&arg(1))?;
            let mut state = Table::new();
            state.array.push(Value::bytes(&subject));
            state.array.push(Value::bytes(&pattern));
            state.array.push(Value::Num(0.0));
            // `last_end` starts out of range so the first empty match counts.
            state.array.push(Value::Num(-1.0));
            let table = Rc::new(std::cell::RefCell::new(state));
            // Bind the state so the generic-for can call it as `f(s, ctl)`.
            Ok(std::vec![Value::NativeBound(Rc::new(NativeClosure {
                id: N_GMATCH_ITER,
                locals: std::vec![Value::Table(table)],
                name: crate::bytes::Str::from_str("gmatch"),
            }))])
        }
        N_STR_GSUB => pattern_gsub(vm, &args),
        N_STR_SPLIT => {
            let bytes = arg_str(&arg(0))?;
            let separator = arg_str(&arg(1))?;
            let table = Rc::new(RefCell::new(Table::new()));
            let mut index = 1.0;
            if separator.is_empty() {
                for b in &bytes {
                    table.borrow_mut().raw_set(Value::Num(index), Value::bytes(&[*b]));
                    index += 1.0;
                }
            } else {
                let mut start = 0usize;
                let mut cursor = 0usize;
                while cursor + separator.len() <= bytes.len() {
                    if &bytes[cursor..cursor + separator.len()] == separator.as_slice() {
                        table
                            .borrow_mut()
                            .raw_set(Value::Num(index), Value::bytes(&bytes[start..cursor]));
                        index += 1.0;
                        cursor += separator.len();
                        start = cursor;
                    } else {
                        cursor += 1;
                    }
                }
                table
                    .borrow_mut()
                    .raw_set(Value::Num(index), Value::bytes(&bytes[start..]));
            }
            Ok(std::vec![Value::Table(table)])
        }
        N_STR_REVERSE => {
            let mut bytes = arg_str(&arg(0))?;
            bytes.reverse();
            Ok(std::vec![Value::bytes(&bytes)])
        }
        N_TBL_INSERT => {
            let Value::Table(table) = arg(0) else {
                return Err(Value::str("table.insert expects a table"));
            };
            if args.len() >= 3 {
                let position = num(1).unwrap_or(1.0) as usize;
                let mut table = table.borrow_mut();
                let index = (position.max(1) - 1).min(table.array.len());
                table.array.insert(index, arg(2));
            } else {
                let value = arg(1);
                table.borrow_mut().array.push(value);
            }
            Ok(Vec::new())
        }
        N_TBL_REMOVE => {
            let Value::Table(table) = arg(0) else {
                return Err(Value::str("table.remove expects a table"));
            };
            let mut table = table.borrow_mut();
            let position = num(1).unwrap_or(table.array.len() as f64) as usize;
            if position == 0 || position > table.array.len() {
                return Ok(std::vec![Value::Nil]);
            }
            let value = table.array.remove(position - 1);
            Ok(std::vec![value])
        }
        N_TBL_CONCAT => {
            let Value::Table(table) = arg(0) else {
                return Err(Value::str("table.concat expects a table"));
            };
            let separator = match arg(1) {
                Value::Str(s) => s.as_bytes().to_vec(),
                _ => Vec::new(),
            };
            let table = table.borrow();
            let mut out = Vec::new();
            for (i, value) in table.array.iter().enumerate() {
                if i > 0 {
                    out.extend_from_slice(&separator);
                }
                match value {
                    Value::Str(s) => out.extend_from_slice(s.as_bytes()),
                    Value::Num(n) => out.extend_from_slice(&ops::num_to_bytes(*n)),
                    _ => return Err(Value::str("invalid value in table.concat")),
                }
            }
            Ok(std::vec![Value::bytes(&out)])
        }
        N_TBL_SORT => {
            let Value::Table(table) = arg(0) else {
                return Err(Value::str("table.sort expects a table"));
            };
            let comparator = arg(1);
            let has_comparator = !matches!(comparator, Value::Nil);
            let mut values = table.borrow().array.clone();
            // Insertion sort keeps the VM free of allocator-heavy machinery and
            // is stable for the small tables scripts use.
            let mut i = 1;
            while i < values.len() {
                let mut j = i;
                while j > 0 {
                    let less = if has_comparator {
                        let results = vm.call(
                            &comparator,
                            std::vec![values[j].clone(), values[j - 1].clone()],
                            1,
                        )?;
                        results.into_iter().next().map(|v| v.truthy()).unwrap_or(false)
                    } else {
                        vm.compare(crate::vm::bc::Op::Lt, &values[j], &values[j - 1])?
                    };
                    if less {
                        values.swap(j, j - 1);
                        j -= 1;
                    } else {
                        break;
                    }
                }
                i += 1;
            }
            table.borrow_mut().array = values;
            Ok(Vec::new())
        }
        N_TBL_CREATE => {
            let table = Rc::new(RefCell::new(Table::new()));
            Ok(std::vec![Value::Table(table)])
        }
        N_TBL_FIND => {
            let Value::Table(table) = arg(0) else {
                return Err(Value::str("table.find expects a table"));
            };
            let needle = arg(1);
            let start = num(2).unwrap_or(1.0) as usize;
            let table = table.borrow();
            for i in start.saturating_sub(1)..table.array.len() {
                if vm.raw_equal(&table.array[i], &needle) {
                    return Ok(std::vec![Value::Num((i + 1) as f64)]);
                }
            }
            Ok(std::vec![Value::Nil])
        }
        N_TBL_CLEAR => {
            if let Value::Table(table) = arg(0) {
                let mut table = table.borrow_mut();
                table.array.clear();
                table.hash.clear();
            }
            Ok(Vec::new())
        }
        N_MATH_ABS => Ok(std::vec![Value::Num(num(0).unwrap_or(0.0).abs())]),
        N_MATH_FLOOR => Ok(std::vec![Value::Num(num(0).unwrap_or(0.0).floor())]),
        N_MATH_CEIL => Ok(std::vec![Value::Num(num(0).unwrap_or(0.0).ceil())]),
        N_MATH_MAX | N_MATH_MIN => {
            let mut best = num(0).unwrap_or(f64::NEG_INFINITY);
            for i in 1..args.len() {
                let Some(value) = num(i) else { continue };
                if id == N_MATH_MAX {
                    if value > best {
                        best = value;
                    }
                } else if value < best {
                    best = value;
                }
            }
            Ok(std::vec![Value::Num(best)])
        }
        N_MATH_SQRT => Ok(std::vec![Value::Num(sqrt(num(0).unwrap_or(0.0)))]),
        N_MATH_RANDOM => {
            let first = num(0);
            let second = num(1);
            let random = vm.next_random();
            let value = match (first, second) {
                (None, _) => (random >> 11) as f64 / (1u64 << 53) as f64,
                (Some(low), None) => 1.0 + (random % low.max(1.0) as u64) as f64,
                (Some(low), Some(high)) => low + (random % (high - low + 1.0).max(1.0) as u64) as f64,
            };
            Ok(std::vec![Value::Num(value)])
        }
        N_MATH_RANDOMSEED => Ok(Vec::new()),
        N_MATH_FMOD => Ok(std::vec![Value::Num(num(0).unwrap_or(0.0) % num(1).unwrap_or(1.0))]),
        N_MATH_POW => Ok(std::vec![Value::Num(ops::lua_pow(
            num(0).unwrap_or(0.0),
            num(1).unwrap_or(1.0),
        ))]),
        N_MATH_CLAMP => {
            let value = num(0).unwrap_or(0.0);
            let low = num(1).unwrap_or(0.0);
            let high = num(2).unwrap_or(1.0);
            Ok(std::vec![Value::Num(value.max(low).min(high))])
        }
        N_MATH_ROUND => Ok(std::vec![Value::Num(num(0).unwrap_or(0.0).round())]),
        N_MATH_SIGN => {
            let value = num(0).unwrap_or(0.0);
            Ok(std::vec![Value::Num(if value > 0.0 {
                1.0
            } else if value < 0.0 {
                -1.0
            } else {
                0.0
            })])
        }
        N_BIT_BAND | N_BIT_BOR | N_BIT_BXOR => {
            let mut acc: u32 = if id == N_BIT_BAND { 0xffff_ffff } else { 0 };
            for i in 0..args.len() {
                let Some(n) = num(i) else { continue };
                let v = to_u32(n);
                acc = match id {
                    N_BIT_BAND => acc & v,
                    N_BIT_BOR => acc | v,
                    _ => acc ^ v,
                };
            }
            Ok(std::vec![Value::Num(acc as f64)])
        }
        N_BIT_BNOT => Ok(std::vec![Value::Num(!to_u32(num(0).unwrap_or(0.0)) as f64)]),
        N_BIT_LSHIFT | N_BIT_RSHIFT | N_BIT_ARSHIFT => {
            let value = to_u32(num(0).unwrap_or(0.0));
            let shift = (num(1).unwrap_or(0.0) as i64).rem_euclid(32);
            let result = match id {
                N_BIT_LSHIFT => value.wrapping_shl(shift as u32),
                N_BIT_RSHIFT => value.wrapping_shr(shift as u32),
                _ => ((value as i32) >> shift) as u32,
            };
            Ok(std::vec![Value::Num(result as f64)])
        }
        N_OS_TIME => Ok(std::vec![Value::Num(0.0)]),
        N_OS_CLOCK => Ok(std::vec![Value::Num(vm.instr_count as f64 / 1000.0)]),
        N_TICK => Ok(std::vec![Value::Num(vm.instr_count as f64 / 1000.0)]),
        _ => Ok(Vec::new()),
    }
}


fn to_u32(value: f64) -> u32 {
    if value.is_finite() {
        value as i64 as u32
    } else {
        0
    }
}

fn arg_str(value: &Value) -> VmResult<Vec<u8>> {
    match value {
        Value::Str(s) => Ok(s.as_bytes().to_vec()),
        Value::Num(n) => Ok(number_to_string(*n).into_bytes()),
        _ => Err(Value::bytes(
            format!("string expected, got {}", value.type_name()).as_bytes(),
        )),
    }
}

fn typeof_name(value: &Value) -> &'static str {
    match value {
        Value::Nil => "nil",
        Value::Bool(_) => "boolean",
        Value::Num(_) => "number",
        Value::Str(_) => "string",
        Value::Table(_) => "table",
        Value::Func(_) | Value::Native(_) | Value::NativeBound(_) => "function",
        Value::UserData(_) => "userdata",
    }
}

fn sqrt(value: f64) -> f64 {
    if value < 0.0 {
        return f64::NAN;
    }
    if value == 0.0 {
        return 0.0;
    }
    // Newton iterations converge quickly from a rough estimate.
    let mut guess = value;
    let mut i = 0;
    while i < 60 {
        let next = 0.5 * (guess + value / guess);
        if (next - guess).abs() < 1e-15 {
            return next;
        }
        guess = next;
        i += 1;
    }
    guess
}

fn format_string(vm: &mut Vm, format: &Value, args: &[Value]) -> VmResult<Vec<Value>> {
    let spec = arg_str(format)?;
    let mut out: Vec<u8> = Vec::new();
    let mut arg_index = 0usize;
    let mut i = 0usize;
    while i < spec.len() {
        if spec[i] != b'%' {
            out.push(spec[i]);
            i += 1;
            continue;
        }
        i += 1;
        if i >= spec.len() {
            break;
        }
        // Flags, width and precision.
        let start = i;
        while i < spec.len() && b"-+ #0".contains(&spec[i]) {
            i += 1;
        }
        while i < spec.len() && spec[i].is_ascii_digit() {
            i += 1;
        }
        if i < spec.len() && spec[i] == b'.' {
            i += 1;
            while i < spec.len() && spec[i].is_ascii_digit() {
                i += 1;
            }
        }
        let spec_body = String::from_utf8_lossy(&spec[start..i]).into_owned();
        let conversion = spec[i];
        i += 1;
        let value = args.get(arg_index).cloned().unwrap_or(Value::Nil);
        arg_index += 1;
        let text = match conversion {
            b'd' | b'i' => {
                let n = vm.to_number(&value).unwrap_or(0.0) as i64;
                apply_width(&spec_body, &format!("{}", n))
            }
            b'u' => {
                let n = vm.to_number(&value).unwrap_or(0.0) as u64;
                apply_width(&spec_body, &format!("{}", n))
            }
            b'x' => {
                let n = vm.to_number(&value).unwrap_or(0.0) as i64 as u64;
                apply_width(&spec_body, &format!("{:x}", n))
            }
            b'X' => {
                let n = vm.to_number(&value).unwrap_or(0.0) as i64 as u64;
                apply_width(&spec_body, &format!("{:X}", n))
            }
            b'f' | b'F' => {
                let n = vm.to_number(&value).unwrap_or(0.0);
                let precision = precision_of(&spec_body).unwrap_or(6);
                apply_width(&spec_body, &format!("{:.*}", precision, n))
            }
            b'e' => {
                let n = vm.to_number(&value).unwrap_or(0.0);
                let precision = precision_of(&spec_body).unwrap_or(6);
                apply_width(&spec_body, &format!("{:.*e}", precision, n))
            }
            b'g' | b'G' => {
                let n = vm.to_number(&value).unwrap_or(0.0);
                let precision = precision_of(&spec_body).unwrap_or(6);
                apply_width(&spec_body, &ops::format_number(n, precision))
            }
            b's' => {
                let text = vm.tostring(&value)?;
                let raw = text.as_str().map(|s| s.as_bytes().to_vec()).unwrap_or_default();
                apply_width(&spec_body, &String::from_utf8_lossy(&raw).into_owned())
            }
            b'q' => ops::quote_string(&arg_str(&vm.tostring(&value)?)?),
            b'c' => {
                let n = vm.to_number(&value).unwrap_or(0.0) as u8;
                String::from(n as char)
            }
            b'%' => String::from("%"),
            _ => String::from("%"),
        };
        out.extend_from_slice(text.as_bytes());
    }
    Ok(std::vec![Value::bytes(&out)])
}

fn precision_of(spec: &str) -> Option<usize> {
    spec.split('.').nth(1).and_then(|p| p.parse().ok())
}

fn apply_width(spec: &str, text: &str) -> String {
    let mut digits = String::new();
    let mut left = false;
    for ch in spec.chars() {
        if ch == '-' {
            left = true;
        } else if ch.is_ascii_digit() && !spec.contains('.') {
            digits.push(ch);
        }
    }
    let width: usize = digits.parse().unwrap_or(0);
    if text.len() >= width {
        return String::from(text);
    }
    let padding = " ".repeat(width - text.len());
    if left {
        format!("{}{}", text, padding)
    } else {
        format!("{}{}", padding, text)
    }
}

/// `string.find` / `string.match`.
fn pattern_find(vm: &mut Vm, is_match: bool, args: &[Value]) -> VmResult<Vec<Value>> {
    let subject = arg_str(args.first().unwrap_or(&Value::Nil))?;
    let pattern = arg_str(args.get(1).unwrap_or(&Value::Nil))?;
    let init = args
        .get(2)
        .and_then(|v| vm.to_number(v))
        .unwrap_or(1.0);
    let start = if init < 0.0 {
        (subject.len() as f64 + init + 1.0).max(1.0) as usize - 1
    } else {
        (init.max(1.0) as usize) - 1
    };
    let found = match pattern::find(&subject, &pattern, start) {
        Ok(Some(found)) => found,
        Ok(None) => return Ok(std::vec![Value::Nil]),
        Err(message) => return Err(Value::bytes(message.as_bytes())),
    };
    let mut out = Vec::new();
    if !is_match {
        out.push(Value::Num((found.start + 1) as f64));
        out.push(Value::Num(found.end as f64));
    }
    let spans = if is_match {
        pattern::capture_spans(&subject, &found)
    } else {
        pattern::explicit_captures(&found)
    };
    for (index, (a, b)) in spans.iter().enumerate() {
        if pattern::capture_is_position(&found, index) {
            out.push(Value::Num((a + 1) as f64));
        } else {
            out.push(Value::bytes(&subject[*a..*b]));
        }
    }
    Ok(out)
}

/// `string.gsub`.
fn pattern_gsub(vm: &mut Vm, args: &[Value]) -> VmResult<Vec<Value>> {
    let subject = arg_str(args.first().unwrap_or(&Value::Nil))?;
    let pattern = arg_str(args.get(1).unwrap_or(&Value::Nil))?;
    let replacement = args.get(2).cloned().unwrap_or(Value::Nil);
    let limit = args
        .get(3)
        .and_then(|v| vm.to_number(v))
        .unwrap_or(f64::INFINITY)
        .max(0.0);
    let mut out = Vec::new();
    let mut position = 0usize;
    let mut last_end = usize::MAX;
    let mut count = 0f64;
    while count < limit && position <= subject.len() {
        let found = match pattern::find(&subject, &pattern, position) {
            Ok(Some(found)) => found,
            Ok(None) => break,
            Err(message) => return Err(Value::bytes(message.as_bytes())),
        };
        if found.end == last_end && found.start == position {
            if position < subject.len() {
                out.push(subject[position]);
            }
            position += 1;
            last_end = usize::MAX;
            continue;
        }
        out.extend_from_slice(&subject[position..found.start]);
        let mut spans = pattern::explicit_captures(&found);
        if spans.is_empty() {
            // No captures: a function/table replacement receives the whole match.
            spans.push((found.start, found.end));
        }
        let mut capture_values = Vec::new();
        for (index, (a, b)) in spans.iter().enumerate() {
            if pattern::capture_is_position(&found, index) {
                capture_values.push(Value::Num((a + 1) as f64));
            } else {
                capture_values.push(Value::bytes(&subject[*a..*b]));
            }
        }
        let produced = match &replacement {
            Value::Str(template) => {
                Some(pattern::expand_replacement(template.as_bytes(), &subject, &found))
            }
            Value::Num(n) => Some(ops::num_to_bytes(*n)),
            Value::Table(table) => {
                let key = capture_values.first().cloned().unwrap_or(Value::Nil);
                let value = table.borrow().raw_get(&key);
                match value {
                    Value::Nil | Value::Bool(false) => None,
                    Value::Str(text) => Some(text.as_bytes().to_vec()),
                    Value::Num(n) => Some(crate::vm::ops::num_to_bytes(n)),
                    _ => Some(std::vec![]),
                }
            }
            Value::Func(_) | Value::Native(_) | Value::NativeBound(_) => {
                let results = vm.call(&replacement, capture_values, 1)?;
                match results.first().cloned().unwrap_or(Value::Nil) {
                    Value::Nil | Value::Bool(false) => None,
                    Value::Str(text) => Some(text.as_bytes().to_vec()),
                    Value::Num(n) => Some(crate::vm::ops::num_to_bytes(n)),
                    _ => Some(std::vec![]),
                }
            }
            _ => Some(std::vec![]),
        };
        match produced {
            Some(bytes) => {
                out.extend_from_slice(&bytes);
            }
            None => {
                // Keep the original text when the replacement declines.
                out.extend_from_slice(&subject[found.start..found.end]);
            }
        }
        count += 1.0;
        last_end = found.end;
        position = if found.end > found.start { found.end } else { found.end + 1 };
    }
    if position < subject.len() {
        out.extend_from_slice(&subject[position.min(subject.len())..]);
    }
    Ok(std::vec![Value::bytes(&out), Value::Num(count)])
}

#[allow(dead_code)]
fn simple_find(vm: &mut Vm, _is_match: bool, args: &[Value]) -> VmResult<Vec<Value>> {
    let haystack = arg_str(args.first().unwrap_or(&Value::Nil))?;
    let needle = arg_str(args.get(1).unwrap_or(&Value::Nil))?;
    let start = args
        .get(2)
        .and_then(|v| vm.to_number(v))
        .unwrap_or(1.0)
        .max(1.0) as usize;
    let mut i = start - 1;
    while i + needle.len() <= haystack.len() {
        if &haystack[i..i + needle.len()] == needle.as_slice() {
            return Ok(std::vec![
                Value::Num((i + 1) as f64),
                Value::Num((i + needle.len()) as f64),
            ]);
        }
        i += 1;
    }
    Ok(std::vec![Value::Nil])
}

/// Used by the `next` implementation above.
#[allow(dead_code)]
fn unused(_: TableRef) {}
