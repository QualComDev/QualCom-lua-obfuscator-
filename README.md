# QualCom — Luau obfuscator

Obfuscator Luau untuk Roblox (executor kelas Delta/Fluxus). Tujuan akhirnya:
skrip yang dikirim ke client tidak lagi berisi alur program asli, hanya sebuah
*image* bytecode yang dipadatkan plus interpreter VM-nya.

Engine ditulis dengan **Rust tanpa dependency** (hanya `std`/`core`), jadi bisa
dikompilasi ke native (CLI, verifikasi) maupun nanti ke `wasm32` untuk dipakai
dari Node tanpa toolchain tambahan.

## Status: Stage 6 selesai

Stage 6 mengubah **cara** flattening memperlakukan loop. Sebelumnya setiap blok
— termasuk blok di dalam badan loop — adalah satu langkah dispatch, jadi satu
iterasi membayar beberapa hop. Sekarang region loop (`header .. back-edge`)
dideteksi, dipisah jadi blok-blok alami, lalu **dipermutasi dan disambung
dengan lompatan biasa** di dalam satu entri dispatcher. Satu iterasi = satu hop,
dan urutan instruksi di dalam loop tidak lagi sama dengan source.

| Bagian | Isi |
| --- | --- |
| Deteksi region loop | `flatten.rs` menandai setiap `Jump` dengan offset negatif sebagai back-edge; seluruh rentang `target .. back-edge` dianggap region. |
| Unit dispatch | Blok di dalam region digabung jadi satu *unit* hanya bila tidak ada edge yang masuk ke tengah region (kalau ada, region tetap dipecah seperti sebelumnya — tidak ada jalan pintas yang menembus state check). |
| Permutasi internal | Blok masuk pertama tetap di depan (itu target state key unit), blok lain diacak per build; setiap edge antar-blok jadi `Jump` langsung, edge keluar region menuju body unit tujuan. |
| Keamanan relatif | Instruksi disalin verbatim per blok, jadi offset relatif di dalam blok tetap sah; semua edge ditulis ulang eksplisit. Unit test baru `loop_regions_keep_their_jump_shape` memastikan setiap lompatan hasil flatten tetap di dalam fungsi. |

Stage 5 memangkas ongkos yang sama dari sisi runtime. Lewat profiling,
biayanya ternyata **konstan per lompatan dispatch**, bukan per instruksi: loop 1
statement ~4.1x dan loop 8 statement ~2.2x, jadi yang mahal adalah hop-nya.
Perbaikannya ada di jalur dispatch runtime:

| Bagian | Isi |
| --- | --- |
| Dispatch runtime (Stage 5) | Rantai `if/elseif` di `runtime.luau` diurutkan ulang: opcode panas (`LoadConst`, `Move`, `Eq`, `JumpIfFalse`, `Jump`, `Add`, `Sub`, `Call`) dievaluasi lebih dulu, sehingga loop numerik tidak menempuh puluhan pembanding yang tak pernah cocok. Bentuk `local a = A[pc]` juga digabung jadi `a1 = A[pc] + 1` supaya satu pembacaan tabel hilang per hop. |
| CLI | `--no-flatten`, `--no-pack`, `--no-integrity`, plus `qualcom bench <file>` yang mencetak ukuran + waktu untuk tiap level transformasi. |
| Pengukuran | `tools/bench-runtime.mjs` mengukur ongkos runtime di Luau 0.739; `tools/run-sealed.mjs` menguji penolakan image yang diubah. |

Stage 4 menutup rantai packaging:

| Bagian | Isi |
| --- | --- |
| Minify + rename per build | `engine/src/vm/pack.rs` — komentar, indentasi, dan baris kosong dibuang; seluruh nama lokal runtime (`dispatch`, `load_image`, ...) dilipat jadi `_a`, `_b`, `_bb` dengan aturan token: literal string, nama global, nama field, dan key tabel tidak pernah disentuh. |
| Integrity seal | Image v3 menambahkan trailer checksum 32-bit atas body plaintext. Runtime menghitungnya ulang sebelum decode dan menolak jalan (`qc: image integrity check failed`) kalau satu byte diubah. `seal()`/`body_checksum()` di `image.rs`, `checksum()` di runtime. |
| Build stamp | `__QC_STAMP__`/`__QC_GUARD__` diganti nilai per build; runtime memverifikasi hasil fold-nya, jadi modul hasil edit tangan tidak serta-merta jalan. |
| Dispatcher lebih murah | `flatten.rs` menambah mode `Compact` (rantai `if`, 2 register) untuk fungsi kecil; fungsi besar tetap memakai state table. `QC_FLATTEN_MODE=table|chain` untuk membandingkan. |

Angka nyata (Luau 0.739, 15 run):

| Ukuran | Stage 4 | Stage 5 | Stage 6 |
| --- | --- | --- | --- |
| Loop panas `for i=1,20000 do total += i % 7 end` | 8.14x | 6.48x | **1.64x** (raw 89.8 ms, full 146.8 ms) |
| `patterns.luau` | 0.73x | 0.52x | **0.44x** (raw 12.39 ms, full 5.51 ms) |
| `patterns2.luau` | — | — | **0.62x** (raw 13.89 ms, full 8.63 ms) |
| Artefak loop panas | 15 490 B | 14 105 B | 13 924 B (image 422 B) |
| Artefak `patterns` | 15 663 B | 15 611 B | 15 611 B (image 1 672 B) |

Loop panas sekarang ~1.6x source, dari ~8x di Stage 4. Sisa biayanya bukan lagi
hop dispatcher (itu tinggal satu per iterasi) melainkan interpretasi bytecode
itu sendiri — setiap instruksi asli dibaca dari image dan dieksekusi oleh
interpreter Luau, jadi batas bawahnya bukan 1.0x.

Dua percobaan lain diukur lalu **dibatalkan** karena tidak lolos gerbang:
menghapus `sync_cell` (8.83x, lebih lambat) dan mengangkat `top = cap` keluar
dari tiap klausa (8.26x). Superoperator fused (`OP_LOOP_ADD` / `OP_ISSTATE`,
opcode runtime-only 256) juga ditinggalkan: opcode yang diserialisasi adalah
satu byte, jadi nilai di atas 255 terpotong sebelum sampai ke verifier Rust.
Kalau mau dicoba lagi, opcode harus didaftarkan di `bc.rs` lebih dulu, bukan
disuntikkan di level flattener.

Satu jalan buntu lain di Stage 6, dicatat supaya tidak diulang: **menyalin
region loop apa adanya** (satu jendela verbatim, tanpa memecah per blok) memang
memberi hasil tercepat — loop panas sempat 1.56x — tetapi urutan instruksi di
dalam loop jadi identik dengan source, jadi obfuscation-nya melemah. Versi yang
dipakai sekarang memecah region jadi blok dan mempermutasinya: ~1.64x, dan
bentuk aslinya tidak lagi terbaca. Kalau performa suatu saat lebih penting
daripada penyamaran, jalur verbatim itu tersedia di riwayat commit
(`5797885`).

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
    image.rs             serializer image + base64 + keystream + cipher + seal
    flatten.rs           control-flow flattening (table/compact dispatcher, shuffle)
    pack.rs              packaging: minify, rename per build, build stamp
    runtime.luau         interpreter Luau yang dikirim bersama image
bin/qualcom.js           CLI Node (wrapper tipis di atas binary Rust)
test/run.js              test suite 3 lapis
test/fixtures/*.luau     fixture uji
tools/diff-luau.mjs      harness diferensial vs Luau asli
tools/run-obfuscated.mjs jalankan artefak hasil build di Luau 0.739
                         (argumen `.luau` = source: build lalu bandingkan;
                          argumen `.lua` = artefak jadi: bandingkan langsung)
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

# test suite (7 lapis, termasuk gate stage 3 & 4)
npm test

# ukuran + waktu tiap level transformasi
node bin/qualcom.js bench test/fixtures/patterns.luau
node tools/bench-runtime.mjs /tmp/loop.luau 5   # ongkos runtime di Luau asli
```

Debug:

- `QC_DUMP=1` — dump bytecode hasil compiler
- `QC_TRACE=1` — trace eksekusi VM (butuh build `--features trace`)
- `QC_FLATTEN=0` — matikan control-flow flattening (pembanding A/B)
- `QC_FLATTEN_MODE=table|chain` — pilih dispatcher flattening
- `QC_PACK=0` — kirim runtime apa adanya (tanpa minify/rename)
- `QC_INTEGRITY=0` — hilangkan trailer checksum image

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
- Image v3 menambahkan trailer checksum 4 byte sesudah body; runtime menolak
  image yang berubah. Artefak akhir melewati `pack`: komentar, indentasi, dan
  baris kosong dibuang, nama lokal runtime di-rename per build, payload base64
  dipecah ke literal 512 karakter yang disambung.

## Langkah berikutnya

**Stage 7** — loop panas sekarang ~1.6x, jadi yang tersisa adalah ongkos
interpretasi per instruksi, bukan dispatch. Kandidat: superoperator resmi di
`bc.rs` (opcode baru + encoding 16-bit, bukan disuntikkan dari flattener) untuk
menggabungkan pola seperti `Mod`+`Add`+`Move` di badan loop, atau cache register
lokal di runtime untuk mengurangi pembacaan tabel per instruksi.

Catatan keamanan yang masih terbuka: region loop disalin verbatim per blok
dengan urutan dipermutasi, tapi back-edge tetap satu `Jump` dan blok masuk loop
tetap terlihat sebagai blok pertama. Pola loop-nya masih bisa dikenali pembaca
yang tekun, meski isi dan urutan instruksinya tidak lagi cocok dengan source.
Kalau prioritasnya penyamaran, langkah berikutnya adalah menyembunyikan
back-edge (mis. lewat tabel target) dengan biaya sedikit performa.
