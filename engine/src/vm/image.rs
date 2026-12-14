//! Bytecode image encoding for the shipped runtime.
//!
//! The verifier VM executes the in-memory `Program`; the *shipped* artifact
//! instead carries a single encrypted, base64-wrapped image string plus the
//! Luau interpreter in `runtime.luau`.
//!
//! Design decisions that matter for obfuscation strength:
//!
//! * **Opcode permutation** - canonical opcodes are replaced by a per-build
//!   shuffled byte, stored in the image header, so instruction bytes carry no
//!   recognisable structure.
//! * **Encrypted body** - a xorshift32 keystream seeded per build.
//! * **Stripped debug names** - proto names are dropped.
//! * **No aux words in the stream** - aux payloads live in a side list, so the
//!   instruction stream stays 4 bytes per op with no telltale gaps.

use crate::bytes::Str;
use crate::vm::bc::{Const, Proto};
use std::format;
use std::string::String;
use std::vec::Vec;

pub const IMAGE_MAGIC: &[u8; 4] = b"QIMG";
pub const IMAGE_VERSION: u8 = 2;
/// v3 = v2 body plus a 4-byte integrity trailer.
pub const IMAGE_VERSION_SEALED: u8 = 3;

/// Ops that carry a trailing auxiliary word in `Proto::code`.
fn takes_aux(op: u8) -> bool {
    matches!(
        op,
        crate::vm::bc::op_index::CALL
            | crate::vm::bc::op_index::CALL_MULTI
            | crate::vm::bc::op_index::SET_LIST
            | crate::vm::bc::op_index::NEW_CLOSURE
    )
}

fn is_jump(op: u8) -> bool {
    matches!(
        op,
        crate::vm::bc::op_index::JUMP
            | crate::vm::bc::op_index::JUMP_IF_FALSE
            | crate::vm::bc::op_index::JUMP_IF_TRUE
    )
}

pub struct ImageOptions {
    pub seed: u32,
    /// Debug names are always stripped in images; kept for API clarity.
    pub strip_names: bool,
}

impl ImageOptions {
    pub fn new(seed: u32) -> ImageOptions {
        ImageOptions {
            seed,
            strip_names: true,
        }
    }
}

/// Per-build byte cipher (the runtime's `cipher` mirrors this exactly).
///
/// Everything stays below 2^24, so the same arithmetic is exact in a double:
/// the Luau side performs the identical computation.
fn cipher_byte(value: u8, key: u32, index: usize) -> u8 {
    let folded = (key as u64 + index as u64) % 65536;
    let mixed = ((folded * 1009) >> 3) & 0xff;
    value.wrapping_add(mixed as u8)
}

/// `+` instead of `^`: Luau has no bitwise operators, and both sides must agree.
pub fn cipher_bytes(input: &[u8], seed: u32, salt: u32) -> Vec<u8> {
    let key = seed.wrapping_add(salt);
    let mut out = Vec::with_capacity(input.len());
    for (index, byte) in input.iter().enumerate() {
        out.push(cipher_byte(*byte, key, index));
    }
    out
}

pub fn uncipher_bytes(input: &[u8], seed: u32, salt: u32) -> Vec<u8> {
    let key = seed.wrapping_add(salt);
    let mut out = Vec::with_capacity(input.len());
    for (index, byte) in input.iter().enumerate() {
        out.push(byte.wrapping_sub(cipher_byte(0, key, index)));
    }
    out
}

/// Checksum of the *plaintext* body, used to reject patched images.
///
/// A 32-bit running sum is enough here: the cipher already hides the payload, so
/// this only has to catch a byte that somebody flipped on purpose.
pub fn body_checksum(body: &[u8], seed: u32) -> u32 {
    // Every intermediate stays below 2^29, then is folded back: Luau numbers
    // are doubles, so anything above 2^53 would round differently than Rust.
    const MOD: u64 = 65_536;
    let mut sum = ((seed as u64 % MOD) * 257 + body.len() as u64 * 7 + 19) % MOD;
    for (index, byte) in body.iter().enumerate() {
        let pivot = (*byte as u64 + 3) % 256;
        sum = (sum * 31 + pivot + (index as u64 + 1) % 251) % MOD;
        sum = (sum + (sum / 512) * 5) % MOD;
    }
    sum as u32
}

/// Appends the integrity trailer to a raw (un-encoded) image.
///
/// Layout: `QIMG | version | seed | keyLen | key | ENC(body) | checksum:u32`.
/// The trailer sits *after* the encrypted body, so the body length (and the
/// keystream that depends on it) is unchanged.
pub fn seal(image: &mut Vec<u8>) {
    if image.len() < 10 || &image[..4] != IMAGE_MAGIC {
        return;
    }
    let seed = (image[5] as u32)
        | ((image[6] as u32) << 8)
        | ((image[7] as u32) << 16)
        | ((image[8] as u32) << 24);
    let header = 10 + image[9] as usize;
    if image.len() < header {
        return;
    }
    let key = hash_key(&image[10..header]);
    let body = crypt(&image[header..], seed, key, true);
    let sum = body_checksum(&body, seed);
    image[4] = IMAGE_VERSION_SEALED;
    image.push((sum & 0xff) as u8);
    image.push(((sum >> 8) & 0xff) as u8);
    image.push(((sum >> 16) & 0xff) as u8);
    image.push(((sum >> 24) & 0xff) as u8);
}

/// Recomputes the trailer over a freshly decoded body.
fn verify_checksum(raw: &[u8], body: &[u8], seed: u32) -> Result<(), String> {
    // v3 images always carry the trailer; v2 images (no trailer) are accepted
    // so old artifacts keep running.
    if raw.len() < 4 {
        return Ok(());
    }
    let at = raw.len() - 4;
    let stored = (raw[at] as u32)
        | ((raw[at + 1] as u32) << 8)
        | ((raw[at + 2] as u32) << 16)
        | ((raw[at + 3] as u32) << 24);
    let expected = body_checksum(body, seed);
    if stored != expected {
        return Err(String::from("image integrity check failed"));
    }
    Ok(())
}

/// Builds the raw (un-encoded) image bytes.
pub fn encode(protos: &[Proto], options: &ImageOptions) -> Vec<u8> {
    let mut body = Vec::new();
    let op_map = build_op_map(options.seed);
    debug_assert_eq!(op_map.len(), OP_SLOTS);
    body.extend_from_slice(&op_map);
    push_u16(&mut body, protos.len());

    for proto in protos {
        // name (stripped unless asked otherwise)
        if options.strip_names {
            body.push(0u8);
        } else {
            let name = proto.name.as_bytes();
            let name = &name[..name.len().min(255)];
            body.push(name.len() as u8);
            body.extend_from_slice(&cipher_bytes(name, options.seed, 0x2f1b));
        }
        body.push(proto.nparams.min(255) as u8);
        body.push(if proto.vararg { 1 } else { 0 });
        body.push(proto.nregs.min(255) as u8);
        // `cap` hides the dispatcher's registers from top-relative windows.
        body.push(proto.cap.min(255) as u8);

        // constants
        push_u16(&mut body, proto.consts.len());
        for constant in &proto.consts {
            match constant {
                Const::Nil => body.push(0),
                Const::Bool(false) => body.push(1),
                Const::Bool(true) => body.push(2),
                Const::Num(value) => {
                    body.push(3);
                    let bits = value.to_bits();
                    push_u32(&mut body, bits as usize);
                    push_u32(&mut body, (bits >> 32) as usize);
                }
                Const::Str(text) => {
                    // Strings are ciphered per build: a run of plain literals in
                    // the image would otherwise reveal the script's vocabulary.
                    body.push(4);
                    let bytes = text.as_bytes();
                    push_u16(&mut body, bytes.len());
                    body.extend_from_slice(&cipher_bytes(bytes, options.seed, 0x51ed));
                }
            }
        }

        // child protos (absolute 1-based indices)
        push_u16(&mut body, proto.protos.len());
        for child in &proto.protos {
            push_u16(&mut body, *child as usize);
        }

        // upvalues
        body.push(proto.upvals.len().min(255) as u8);
        for upvalue in &proto.upvals {
            body.push(if upvalue.in_stack { 1 } else { 0 });
            body.push(upvalue.index.min(255) as u8);
        }

        // instructions: strip aux words, remap jump targets to serialized indices
        let mut instructions: Vec<(usize, u32)> = Vec::new(); // (orig index, word)
        let mut auxes: Vec<Option<u32>> = Vec::new();
        let mut orig_to_new: Vec<usize> = std::vec![0; proto.code.len() + 1];
        let mut index = 0usize;
        while index < proto.code.len() {
            let word = proto.code[index];
            let (opcode, _a, _b, _c) = crate::vm::bc::decode(word);
            orig_to_new[index] = instructions.len();
            instructions.push((index, word));
            if takes_aux(opcode) {
                let aux = proto.code.get(index + 1).copied().unwrap_or(0);
                auxes.push(Some(aux));
                index += 2;
            } else {
                auxes.push(None);
                index += 1;
            }
        }
        orig_to_new[proto.code.len()] = instructions.len();

        push_u16(&mut body, instructions.len());
        for (position, (orig, word)) in instructions.iter().enumerate() {
            let (opcode, a, b, c) = crate::vm::bc::decode(*word);
            let encoded_op = op_map[opcode as usize];
            // jumps store absolute targets in the serialized stream
            let (b, c) = if is_jump(opcode) {
                let raw = b | (c << 8);
                let offset = unpack_offset(raw);
                let target = (*orig as i64) + offset;
                let target = target.clamp(0, proto.code.len() as i64) as usize;
                // absolute target index (0..=65535) in the serialized stream
                let new_target = orig_to_new[target] as u32 & 0xffff;
                (new_target & 0xff, (new_target >> 8) & 0xff)
            } else {
                (b, c)
            };
            // five bytes: opcode, a, b, c, aux (aux is unused for most ops)
            body.push(encoded_op);
            body.push(a as u8);
            body.push(b as u8);
            body.push(c as u8);
            body.push(match auxes.get(position) {
                Some(Some(aux)) => (*aux & 0xff) as u8,
                _ => 0,
            });
        }
    }

    // header
    let key: Vec<u8> = (0..8).map(|i| (options.seed.rotate_left(i * 3) & 0xff) as u8).collect();
    let mut out = Vec::new();
    out.extend_from_slice(IMAGE_MAGIC);
    out.push(IMAGE_VERSION);
    push_u32(&mut out, options.seed as usize);
    out.push(key.len() as u8);
    out.extend_from_slice(&key);

    let key_hash = hash_key(&key);
    let encrypted = crypt(&body, options.seed, key_hash, false);
    out.extend_from_slice(&encrypted);
    out
}

fn unpack_offset(raw: u32) -> i64 {
    if raw >= 0x8000 {
        raw as i64 - 0x10000
    } else {
        raw as i64
    }
}

fn push_u16(out: &mut Vec<u8>, value: usize) {
    out.push((value & 0xff) as u8);
    out.push((value >> 8) as u8);
}

fn push_u32(out: &mut Vec<u8>, value: usize) {
    out.push((value & 0xff) as u8);
    out.push(((value >> 8) & 0xff) as u8);
    out.push(((value >> 16) & 0xff) as u8);
    out.push(((value >> 24) & 0xff) as u8);
}

/// Per-build opcode permutation: `map[canonical] = encoded byte`.
/// Number of distinct opcode bytes in the permutation table.
const OP_SLOTS: usize = 51;

fn build_op_map(seed: u32) -> Vec<u8> {
    // Every canonical opcode (0..=50) gets its own shuffled byte.
    let mut map: Vec<u8> = (0..OP_SLOTS as u8).collect();
    let mut state = seed ^ 0x5bf0_3635;
    for i in (1..map.len()).rev() {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let j = (state as usize) % (i + 1);
        map.swap(i, j);
    }
    map
}

/// Folds the key bytes into a 32-bit value with `hash = hash * 31 + byte`.
///
/// Deliberately tiny: the runtime repeats the same three operations, so the
/// two sides can never drift apart.
fn hash_key(key: &[u8]) -> u64 {
    let mut hash = 0u64;
    for &byte in key {
        hash = (hash * 31 + byte as u64) % 4_294_967_296;
    }
    hash
}

/// Applies the additive keystream (`sub` = true decodes).
///
/// Mirrors `decrypt` in runtime.luau exactly.
fn crypt(input: &[u8], seed: u32, key: u64, sub: bool) -> Vec<u8> {
    // Only +, -, * by small constants and % are used so the exact same
    // arithmetic is reproducible with Luau doubles (no bitwise operators,
    // which vanilla Luau does not have).
    let mut x = (seed as u64) % 4_294_967_296;
    if x == 0 {
        x = 2_654_435_761;
    }
    let mut k = key;
    let length = input.len() as u64 % 4_294_967_296;
    let mut out = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        x = (x * 69_069 + 1) % 4_294_967_296;
        let word = (x + k + length) % 4_294_967_296;
        k = (k * 65_599 + 74) % 4_294_967_296;
        for shift in 0..4 {
            if let Some(&byte) = input.get(index + shift) {
                let mask = ((word / (1u64 << (shift * 8))) % 256) as u8;
                // additive stream cipher: identical result from double math
                out.push(if sub {
                    byte.wrapping_sub(mask)
                } else {
                    byte.wrapping_add(mask)
                });
            }
        }
        index += 4;
    }
    out
}

// ------------------------------------------------------------------- base64

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encodes bytes as base64 so the shipped chunk stays printable and survives
/// every loader/transport (executors, HTTP, copy-paste).
pub fn base64_encode(input: &[u8]) -> String {
    // Unpadded: the image length is explicit in the header, so the trailing
    // `=` characters only add bytes to the shipped source.
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((triple >> 18) & 63) as usize] as char);
        out.push(ALPHABET[((triple >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((triple >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(triple & 63) as usize] as char);
        }
    }
    out
}

/// Renders the shipped module: the runtime template with the payload spliced in.
///
/// The image is chunked into several concatenated literals, so no single huge
/// line appears in the output and the payload can be re-wrapped easily. The
/// result is passed through [`crate::vm::pack::strip_layout`] — the shipped text
/// is *packaging*, and a short artifact is faster to load and harder to skim.
pub fn render_module_text(template: &str, image: &[u8]) -> String {
    let encoded = base64_encode(image);
    let mut payload = String::from("\"");
    for (index, byte) in encoded.as_bytes().iter().enumerate() {
        payload.push(*byte as char);
        if index % 512 == 511 && index + 1 < encoded.len() {
            payload.push_str("\" .. \"");
        }
    }
    payload.push('"');
    let module = template.replace("__QC_IMAGE__", &payload);
    crate::vm::pack::strip_layout(&module)
}

/// Compile-time budget guard: a u16 code count per proto.
pub fn check_limits(protos: &[Proto]) -> Result<(), String> {
    for proto in protos {
        if proto.nregs > 255 {
            return Err(format!("function needs {} registers (max 255)", proto.nregs));
        }
        if proto.code.len() > 0xffff {
            return Err(String::from("function exceeds 65535 instructions"));
        }
        if proto.consts.len() > 0xffff {
            return Err(String::from("function has too many constants"));
        }
    }
    Ok(())
}

// ------------------------------------------------------------------- decoding

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, pos: 0 }
    }

    fn u8(&mut self) -> Result<u8, String> {
        let byte = *self
            .data
            .get(self.pos)
            .ok_or_else(|| String::from("image truncated"))?;
        self.pos += 1;
        Ok(byte)
    }

    fn u16(&mut self) -> Result<usize, String> {
        let lo = self.u8()? as usize;
        let hi = self.u8()? as usize;
        Ok(lo | (hi << 8))
    }

    fn u32(&mut self) -> Result<u32, String> {
        let mut value = 0u32;
        for shift in 0..4 {
            value |= (self.u8()? as u32) << (shift * 8);
        }
        Ok(value)
    }

    /// Instructions are five bytes: opcode byte + four parameter bytes.
    fn word(&mut self) -> Result<[u8; 5], String> {
        let mut bytes = [0u8; 5];
        for byte in bytes.iter_mut() {
            *byte = self.u8()?;
        }
        Ok(bytes)
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], String> {
        if self.pos + length > self.data.len() {
            return Err(String::from("image truncated"));
        }
        let slice = &self.data[self.pos..self.pos + length];
        self.pos += length;
        Ok(slice)
    }
}

/// Decodes an image back into protos (used by `verify-build` and by tests).
pub fn decode(image: &[u8]) -> Result<Vec<Proto>, String> {
    let raw = base64_decode(image)?;
    let mut reader = Reader::new(&raw);
    if reader.take(4)? != IMAGE_MAGIC {
        return Err(String::from("bad image magic"));
    }
    let version = reader.u8()?;
    if version != IMAGE_VERSION && version != IMAGE_VERSION_SEALED {
        return Err(format!("unsupported image version {}", version));
    }
    let seed = reader.u32()?;
    let key_len = reader.u8()? as usize;
    let key_bytes = reader.take(key_len)?.to_vec();
    let key = hash_key(&key_bytes);
    // A sealed image ends with a 4-byte checksum over the plaintext body.
    let sealed = version == IMAGE_VERSION_SEALED;
    let end = if sealed { raw.len() - 4 } else { raw.len() };
    if end < reader.pos {
        return Err(String::from("image truncated"));
    }
    let body = crypt(&raw[reader.pos..end], seed, key, true);
    if sealed {
        verify_checksum(&raw, &body, seed)?;
    }
    let mut reader = Reader::new(&body);

    let mut inverse = [0u8; 256];
    for canonical in 0..OP_SLOTS as u8 {
        let encoded = reader.u8()?;
        inverse[encoded as usize] = canonical;
    }

    let proto_count = reader.u16()?;
    let mut protos = Vec::with_capacity(proto_count);
    for _ in 0..proto_count {
        let name_len = reader.u8()? as usize;
        let name = Str::from_bytes(&uncipher_bytes(reader.take(name_len)?, seed, 0x2f1b));
        let nparams = reader.u8()? as u32;
        let flags = reader.u8()?;
        let nregs = reader.u8()? as u32;
        let cap = reader.u8()? as u32;
        let mut proto = Proto::new("stripped");
        proto.name = name;
        proto.nparams = nparams;
        proto.vararg = flags % 2 == 1;
        proto.nregs = nregs;
        proto.cap = cap;

        let const_count = reader.u16()?;
        for _ in 0..const_count {
            proto.consts.push(match reader.u8()? {
                0 => Const::Nil,
                1 => Const::Bool(false),
                2 => Const::Bool(true),
                3 => {
                    let lo = reader.u32()? as u64;
                    let hi = reader.u32()? as u64;
                    Const::Num(f64::from_bits(lo | (hi << 32)))
                }
                _ => {
                    let length = reader.u16()?;
                    let plain = uncipher_bytes(reader.take(length)?, seed, 0x51ed);
                    Const::Str(Str::from_bytes(&plain))
                }
            });
        }

        let child_count = reader.u16()?;
        for _ in 0..child_count {
            proto.protos.push(reader.u16()? as u32);
        }

        let upval_count = reader.u8()? as usize;
        for _ in 0..upval_count {
            let in_stack = reader.u8()? == 1;
            let index = reader.u8()? as u32;
            proto
                .upvals
                .push(crate::vm::bc::UpvalDesc::new(in_stack, index));
        }

        let code_count = reader.u16()?;
        // first pass: raw words + aux bytes
        let mut words: Vec<(u8, [u8; 5])> = Vec::with_capacity(code_count);
        for _ in 0..code_count {
            let word = reader.word()?;
            let opcode = inverse[word[0] as usize];
            words.push((opcode, word));
        }
        // Instruction serialization drops aux words, but `Proto::code` keeps
        // them; jumps therefore need a serialized-index -> code-index map.
        let mut code_index = Vec::with_capacity(words.len() + 1);
        let mut cursor = 0usize;
        for (opcode, _) in &words {
            code_index.push(cursor);
            cursor += 1;
            if takes_aux(*opcode) {
                cursor += 1;
            }
        }
        code_index.push(cursor);

        for (position, (opcode, word)) in words.iter().enumerate() {
            let a = word[1];
            let mut b = word[2];
            let mut c = word[3];
            let aux = word[4];
            if is_jump(*opcode) {
                // serialized jump holds an absolute target instruction index;
                // the VM keeps offsets relative to the jump instruction itself
                let raw = b as u32 | (c as u32) << 8;
                let target = code_index[(raw as usize).min(words.len())];
                let offset = target as i64 - code_index[position] as i64;
                let packed = (offset as i32 as u32) & 0xffff;
                b = (packed & 0xff) as u8;
                c = ((packed >> 8) & 0xff) as u8;
            }
            // in-memory word layout: opcode << 24 | c << 16 | b << 8 | a
            let code_word =
                (*opcode as u32) << 24 | (c as u32) << 16 | (b as u32) << 8 | (a as u32);
            proto.code.push(code_word);
            if takes_aux(*opcode) {
                proto.code.push(aux as u32);
            }
        }
        protos.push(proto);
    }
    Ok(protos)
}

fn base64_decode(text: &[u8]) -> Result<Vec<u8>, String> {
    fn value(byte: u8) -> Result<u32, String> {
        Ok(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => 0,
            _ => return Err(String::from("bad base64")),
        } as u32)
    }
    // Unpadded base64: 2 chars carry 1 byte, 3 chars carry 2, 4 chars carry 3.
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for chunk in text.chunks(4) {
        if chunk.len() < 2 {
            return Err(String::from("bad base64 length"));
        }
        let b0 = value(chunk[0])?;
        let b1 = value(chunk[1])?;
        let b2 = if chunk.len() > 2 { value(chunk[2])? } else { 0 };
        let b3 = if chunk.len() > 3 { value(chunk[3])? } else { 0 };
        let triple = (b0 << 18) | (b1 << 12) | (b2 << 6) | b3;
        out.push((triple >> 16) as u8);
        if chunk.len() > 2 {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if chunk.len() > 3 {
            out.push((triple & 0xff) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip() {
        for len in 0..40usize {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            let text = base64_encode(&data);
            let back = base64_decode(text.as_bytes()).expect("decode");
            assert_eq!(back, data, "len {}", len);
        }
    }
}

impl ImageOptions {
    /// Debug helper used by tests: dump the decoded program size.
    pub fn describe(image: &[u8]) -> Result<String, String> {
        let protos = decode(image)?;
        Ok(format!(
            "{} protos, {} instructions",
            protos.len(),
            protos.iter().map(|p| p.code.len()).sum::<usize>()
        ))
    }
}

#[cfg(test)]
mod roundtrip_tests {
    use super::*;
    use crate::vm::bc::{Const, Proto, UpvalDesc};

    fn sample() -> Vec<Proto> {
        let mut main = Proto::new("main");
        main.nregs = 4;
        main.consts.push(Const::Num(1.0));
        main.consts.push(Const::Str(Str::from_str("print")));
        main.protos.push(1);
        // NewClosure a=0 aux=1 ; GetGlobal a=1 b=1 ; Call a=0 b=1 c=1 aux=1 ; Return
        let nc = (50u32) | (0 << 8);
        main.code.push(nc);
        main.code.push(1);
        let gg = (4u32) | (1 << 8) | (1 << 16);
        main.code.push(gg);
        let call = (13u32) | (0 << 8) | (1 << 16) | (1 << 24);
        main.code.push(call);
        main.code.push(1);
        main.code.push(17 | (0 << 8));
        let mut child = Proto::new("child");
        child.nparams = 1;
        child.nregs = 2;
        child.upvals.push(UpvalDesc::new(true, 0));
        child.code.push(16 | (0 << 8) | (1 << 16)); // Return
        vec![main, child]
    }

    #[test]
    fn image_roundtrip() {
        let protos = sample();
        let options = ImageOptions::new(0x1234_5678);
        let image = encode(&protos, &options);
        let text = base64_encode(&image);
        let decoded = decode(text.as_bytes()).expect("decode");
        assert_eq!(decoded.len(), protos.len());
        for (a, b) in protos.iter().zip(decoded.iter()) {
            assert_eq!(a.code, b.code, "code differs for {}", a.name.to_display());
            assert_eq!(a.nparams, b.nparams);
            assert_eq!(a.nregs, b.nregs);
            assert_eq!(a.vararg, b.vararg);
            assert_eq!(a.protos, b.protos);
            assert_eq!(a.consts.len(), b.consts.len());
            assert_eq!(a.upvals.len(), b.upvals.len());
            assert_eq!(a.cap, b.cap, "cap differs");
            for (x, y) in a.consts.iter().zip(b.consts.iter()) {
                match (x, y) {
                    (Const::Str(p), Const::Str(q)) => assert_eq!(p.as_bytes(), q.as_bytes()),
                    (Const::Num(p), Const::Num(q)) => assert_eq!(p, q),
                    (Const::Bool(p), Const::Bool(q)) => assert_eq!(p, q),
                    (Const::Nil, Const::Nil) => {}
                    _ => panic!("constant kind changed"),
                }
            }
        }
    }

    /// The string cipher runs per build, so no literal of the source may survive
    /// verbatim anywhere in the emitted image.
    #[test]
    fn strings_are_ciphered() {
        let mut proto = Proto::new("main");
        proto.nregs = 2;
        proto.cap = 2;
        proto
            .consts
            .push(Const::Str(Str::from_str("PLAYER_HIDDEN_STRING")));
        proto.code.push(16 | (1 << 16));
        for seed in [1u32, 0xdead_beef, 0x1234_5678] {
            let image = encode(&[crate::vm::interpreter::clone_proto(&proto)], &ImageOptions::new(seed));
            let needle = b"PLAYER_HIDDEN_STRING";
            assert!(
                !image.windows(needle.len()).any(|window| window == needle),
                "plaintext string survived in the image (seed {seed})"
            );
        }
    }
}
