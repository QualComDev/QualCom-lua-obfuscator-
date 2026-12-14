# QualCom — Luau obfuscator

Obfuscator Luau untuk Roblox (executor kelas Delta/Fluxus). Tujuan akhirnya:
skrip yang dikirim ke client tidak lagi berisi alur program asli, hanya sebuah
*image* bytecode yang dipadatkan plus interpreter VM-nya.

Engine ditulis dengan **Rust tanpa dependency** (hanya `std`/`core`), jadi bisa
dikompilasi ke native (CLI, verifikasi) maupun nanti ke `wasm32` untuk dipakai
dari Node tanpa toolchain tambahan.

## Status: Stage 3 selesai

Stage 3 memperkuat isi image dan memadatkan artefak:

| Bagian | Isi |
| --- | --- |
| Cipher string per build | `engine/src/vm/image.rs` — setiap konstanta string, dan nama proto bila dipertahankan, dienkripsi dengan cipher aditif per build (kunci = `seed + salt`). Tidak ada literal source yang tersisa sebagai plaintext, bahkan setelah keystream body dilepas. |
| Control-flow flattening | `engine/src/vm/flatten.rs` — badan fungsi dipecah jadi blok, dipermutasi, dan tiap blok menulis state berikutnya ke tabel tersembunyi; dispatch lewat satu titik `GetCons`/`JumpIfFalse` sehingga urutan asli instruksi hilang. Nomor state = tangga acak yang di-shuffle per build. |
| Register tersembunyi | Proto mendapat field `cap`: register dispatcher ditaruh di atas `cap`, dan setiap instruksi yang membaca sampai `top` dibatasi `cap`, jadi register tersembunyi tidak pernah bocor ke panggilan/return/`setlist`/vararg. |
| Packaging (minify) | `engine/src/vm/image.rs::minify` — komentar, indentasi, dan baris kosong dibuang dari modul yang dikirim (20.9 KB → 15.4 KB untuk fixture `basics`). |
| Gerbang penerimaan | Lapis uji baru di `test/run.js`: setiap fixture wajib mem-flatten minimal satu fungsi dan wajib menghasilkan output yang identik dengan build `QC_FLATTEN=0`. |

Stage 2 menghasilkan **artefak yang benar-benar dikirim**: source Luau yang
isinya hanya satu string base64 terenkripsi (image bytecode) plus interpreter
VM-nya. Tidak ada source asli, nama variabel, literal, maupun alur kontrol yang
terlihat — semuanya sudah jadi bytecode yang dipermutasi dan dienkripsi.

| Bagian | Isi |
| --- | --- |
| Image serializer | `engine/src/vm/image.rs` — header `QIMG`, body terenkripsi, permutasi opcode per build, nama proto dibuang, konstanta ber-tag. |
| Runtime Luau | `engine/src/vm/runtime.luau` — interpreter penuh (register, upvalue terbuka/tertutup, multi-return, metamethod lewat operator Luau, vararg, setlist) yang hanya butuh tabel + string. |
| Artefak | `qc-engine build` mengompilasi → encode → tempel ke template runtime → membuang komentar → chunk base64 512 karakter. |
| Gerbang penerimaan | `qc-engine verify-build` (image didekode Rust lalu dijalankan) dan `tools/run-obfuscated.mjs` (artefak dijalankan di **Luau 0.739 asli**, output wajib identik dengan source). |

Stage 1 membangun fondasi yang bisa diverifikasi:

| Bagian | Isi |
| --- | --- |
| Lexer + parser | Seluruh sintaks Luau yang dipakai skrip Roblox: tipe (`: number`, `type X = {a: number}`), interpolasi string, compound assignment (`+=`, `-=`, `..=`), method call, `for`/`while`/`repeat`, `continue`/`break`, vararg, if-expression. |
| Emitter | Mencetak ulang AST menjadi source Luau yang valid (round-trip stabil, dipakai sebagai gerbang verifikasi). |
| Compiler VM | AST → prototipe fungsi + bytecode register-based (`engine/src/vm/compiler.rs`). |
| VM | Interpreter lengkap dengan register, upvalue, closure, multi-return, metamethod, dan `vm/stdlib.rs` (base, `string`, `table`, `math`, `bit32`, `os`, `task`/`debug` sebagai stub executor). |
| Verifikasi | `verify` menjalankan program, mencetak ulang source, mem-parse ulang, mengompilasi ulang, menjalankannya di VM kedua dan membandingkan output — gerbang penerimaan Stage 1. |
| Uji diferensial | `tools/diff-luau.mjs` membandingkan keluaran VM dengan **Luau 0.739 asli** (`@luau-rs/luau`) untuk setiap fixture. |

Semua 10 fixture lulus di lima lapis uji: parse stabil, round-trip VM sama,
image bisa didekode balik dan dijalankan, output identik dengan Luau asli, dan
**artefak terenkripsi** menghasilkan output yang sama persis saat dieksekusi di
Luau 0.739 (termasuk format angka, pesan error aritmetika, `ipairs`,
multi-return, upvalue, rekursi, metamethod, `string`/`table`/`math`).

## Struktur

```
engine/                  engine Rust (crate `qc-engine`, zero dependency)
  src/lexer.rs parser.rs ast.rs emit.rs bytes.rs token.rs api.rs
  src/bin/engine.rs      CLI: ast|print|check|lex|compile|image|run|verify|build|verify-build
  src/vm/
    bc.rs                opcode + encoding (A/B/C dalam satu u32)
    compiler.rs          AST → Proto (register allocation, upvalue, loop patch)
    interpreter.rs       mesin eksekusi
    stdlib.rs            pustaka standar native
    value.rs ops.rs      nilai, tabel, format angka ala Luau
    image.rs             serializer image + base64 + keystream + cipher + minify
    flatten.rs           control-flow flattening (dispatcher + block shuffle)
    runtime.luau         interpreter Luau yang dikirim bersama image
bin/qualcom.js           CLI Node (wrapper tipis di atas binary Rust)
test/run.js              test suite 3 lapis
test/fixtures/*.luau     fixture uji
tools/diff-luau.mjs      harness diferensial vs Luau asli
tools/run-obfuscated.mjs jalankan artefak hasil build di Luau 0.739
examples/basics.obfuscated.lua  contoh artefak (fixture basics)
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

# obfuscate: tulis artefak siap-pakai
node bin/qualcom.js build test/fixtures/patterns.luau -o out.lua
node bin/qualcom.js verify-build test/fixtures/patterns.luau   # + jalankan di VM
QC_SEED=12345 node bin/qualcom.js build script.luau -o out.lua # seed tetap

# test suite
npm test
```

Debug:

- `QC_DUMP=1` — dump bytecode hasil compiler
- `QC_TRACE=1` — trace eksekusi VM (butuh build `--features trace`)
- `QC_FLATTEN=0` — matikan control-flow flattening (pembanding A/B)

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

## Format image (v2)

```
QIMG | ver=2 | seed:u32 | keyLen:u8 | key       (header, plaintext)
ENC( opMap:51 | protoCount:u16 | proto* )       (body, additive keystream)
```

- `opMap` memetakan 51 opcode kanonik ke byte acak per build (di-shuffle dengan
  seed), jadi byte opcode di image tidak berarti apa-apa tanpa tabel itu.
- Body dienkripsi dengan keystream aditif 32-bit (`x*69069+1`, dicampur kunci
  dan panjang body). Hanya `+ - * %` yang dipakai supaya aritmetika double di
  Luau menghasilkan urutan byte yang identik dengan Rust.
- Setiap instruksi = 5 byte: `op | a | b | c | aux`; lompatan menyimpan target
  absolut (0-based) pada indeks instruksi, bukan offset byte.
- Konstanta string dan (bila ada) nama proto disimpan terenkripsi dengan cipher
  aditif per build; konstanta ber-tag `0 nil | 1 false | 2 true |
  3 f64(lo,hi) | 4 u16-len + bytes`; f64 direkonstruksi dari dua u32 dengan
  mantissa integer 52-bit supaya tidak ada pembulatan.
- `cap` per proto membatasi jendela `top`, sehingga register dispatcher hasil
  flattening tidak pernah terlihat oleh instruksi multi-value.
- Artefak akhir melewati `minify`: komentar, indentasi, dan baris kosong dibuang;
  payload base64 dipecah ke literal 512 karakter yang disambung.

## Langkah berikutnya

**Stage 4** — packaging tingkat lanjut (makro/variadic dispatch, ukuran artefak),
profil kecepatan runtime Luau, dan opsi CLI untuk memilih intensitas transformasi
(mis. `--no-flatten`, `--polymorphic`). Stage 3 sudah mendarat di runtime Luau.
