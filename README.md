# QualCom — Luau obfuscator

Obfuscator Luau untuk Roblox (executor kelas Delta/Fluxus). Tujuan akhirnya:
skrip yang dikirim ke client tidak lagi berisi alur program asli, hanya sebuah
*image* bytecode yang dipadatkan plus interpreter VM-nya.

Engine ditulis dengan **Rust tanpa dependency** (hanya `std`/`core`), jadi bisa
dikompilasi ke native (CLI, verifikasi) maupun nanti ke `wasm32` untuk dipakai
dari Node tanpa toolchain tambahan.

## Status: Stage 1 selesai

Stage 1 membangun fondasi yang bisa diverifikasi:

| Bagian | Isi |
| --- | --- |
| Lexer + parser | Seluruh sintaks Luau yang dipakai skrip Roblox: tipe (`: number`, `type X = {a: number}`), interpolasi string, compound assignment (`+=`, `-=`, `..=`), method call, `for`/`while`/`repeat`, `continue`/`break`, vararg, if-expression. |
| Emitter | Mencetak ulang AST menjadi source Luau yang valid (round-trip stabil, dipakai sebagai gerbang verifikasi). |
| Compiler VM | AST → prototipe fungsi + bytecode register-based (`engine/src/vm/compiler.rs`). |
| VM | Interpreter lengkap dengan register, upvalue, closure, multi-return, metamethod, dan `vm/stdlib.rs` (base, `string`, `table`, `math`, `bit32`, `os`, `task`/`debug` sebagai stub executor). |
| Verifikasi | `verify` menjalankan program, mencetak ulang source, mem-parse ulang, mengompilasi ulang, menjalankannya di VM kedua dan membandingkan output — gerbang penerimaan Stage 1. |
| Uji diferensial | `tools/diff-luau.mjs` membandingkan keluaran VM dengan **Luau 0.739 asli** (`@luau-rs/luau`) untuk setiap fixture. |

Semua 8 fixture lulus: parse stabil, round-trip VM sama, dan output identik
dengan Luau asli (termasuk format angka, pesan error aritmetika, `ipairs`,
multi-return, upvalue, rekursi, metamethod, `string`/`table`/`math`).

## Struktur

```
engine/                  engine Rust (crate `qc-engine`, zero dependency)
  src/lexer.rs parser.rs ast.rs emit.rs bytes.rs token.rs api.rs
  src/bin/engine.rs      CLI: ast|print|check|lex|compile|image|run|verify
  src/vm/
    bc.rs                opcode + encoding (A/B/C dalam satu u32)
    compiler.rs          AST → Proto (register allocation, upvalue, loop patch)
    interpreter.rs       mesin eksekusi
    stdlib.rs            pustaka standar native
    value.rs ops.rs      nilai, tabel, format angka ala Luau
bin/qualcom.js           CLI Node (wrapper tipis di atas binary Rust)
test/run.js              test suite 3 lapis
test/fixtures/*.luau     fixture uji
tools/diff-luau.mjs      harness diferensial vs Luau asli
```

## Build & pakai

```bash
# engine (butuh cargo/rustc)
cd engine && cargo build --release && cd ..

# CLI
node bin/qualcom.js verify test/fixtures/basics.luau
node bin/qualcom.js run    test/fixtures/luau-features.luau
node bin/qualcom.js image  test/fixtures/basics.luau     # dump bytecode
echo 'print("hi")' | node bin/qualcom.js run -

# test suite
npm test
```

Debug:

- `QC_DUMP=1` — dump bytecode hasil compiler
- `QC_TRACE=1` — trace eksekusi VM (butuh build `--features trace`)

## Format bytecode

Satu instruksi = satu `u32`:

```
bits  0–7   A
bits  8–15  B
bits 16–23  C
bits 24–31 opcode
```

Lompatan menyimpan offset bertanda 16-bit di `B` (low byte) dan `C` (high
byte), relatif terhadap instruksi lompat itu sendiri; `A` tetap menjadi
register uji untuk `JumpIfFalse`/`JumpIfTrue`. Instruksi `Call`,
`CallMulti`, `SetList` dan `NewClosure` diikuti satu kata *aux*.

Konvensi panggilan: `R[B]` = callee, `R[B+1..]` = argumen, `C = 255` berarti
argumen sampai `frame.top` (multi-value), `aux = 255` berarti ambil semua
hasil. `NewClosure A` mengambil indeks proto anak dari kata aux, sehingga
closure tidak bergantung pada urutan kompilasi proto di parent.

## Langkah berikutnya

**Stage 2 belum dimulai** — menunggu instruksi. Rencananya: image encoding
(permutasi opcode, enkripsi konstan, cipher nama), lalu tahap pengemasan
(Flatten, Minify, Macro) dan runtime Luau yang mengeksekusi image di executor.
