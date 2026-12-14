#!/usr/bin/env node
// Stage 4 measurement: how much does the *packed* runtime cost at run time?
//
// For one source we build three modules and time them in Luau 0.739:
//   raw   — readable runtime, no flattening (the baseline)
//   pack  — packaged runtime, no flattening (isolates minify/rename)
//   full  — packaged runtime *with* control-flow flattening
//
// Usage: node tools/bench-runtime.mjs [file] [iterations]

import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Lua } from '@luau-rs/luau';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const BINARY = join(ROOT, 'engine', 'target', 'release', 'qc-engine');

const source = process.argv[2] ?? join(ROOT, 'test', 'fixtures', 'patterns.luau');
const iterations = Number(process.argv[3] ?? 20);

function build(env) {
  const raw = execFileSync(BINARY, ['build', source], {
    encoding: 'utf8',
    maxBuffer: 1 << 28,
    env: { ...process.env, ...env },
  });
  const payload = JSON.parse(raw);
  if (!payload.ok) throw new Error(payload.error);
  return payload;
}

async function time(module, rounds) {
  const lua = await Lua.create({ sandbox: false });
  const program = `local sink = 0\nlocal chunk = function()\n${module}\nend\nfor _ = 1, ${rounds} do sink = sink + 1 chunk() end\nreturn sink`;
  lua.execute('return 1'); // warm up the wasm instance
  const started = process.hrtime.bigint();
  lua.execute(program);
  return Number(process.hrtime.bigint() - started) / 1e6 / rounds;
}

async function main() {
  readFileSync(source); // fail early on a typo
  const variants = [
    ['raw', { QC_FLATTEN: '0', QC_PACK: '0' }],
    ['pack', { QC_FLATTEN: '0' }],
    ['full', {}],
  ];
  const rows = [];
  for (const [name, env] of variants) {
    const payload = build(env);
    const ms = await time(payload.source, iterations);
    rows.push({ name, ms, bytes: payload.bytes, image: payload.imageBytes });
  }
  const base = rows[0].ms;
  console.log(`source: ${source.replace(`${ROOT}/`, '')}  (${iterations} runs each)\n`);
  console.log('variant  ms/run   vs raw   artifact  image');
  for (const row of rows) {
    const ratio = row.name === 'raw' ? '1.00x' : `${(row.ms / base).toFixed(2)}x`;
    console.log(
      `${row.name.padEnd(8)}${row.ms.toFixed(2).padStart(6)}   ${ratio.padStart(6)}   ${String(row.bytes).padStart(8)}  ${row.image}`,
    );
  }
}

await main();
