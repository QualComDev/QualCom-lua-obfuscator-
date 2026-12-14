#!/usr/bin/env node
// Stage 1 test suite.
//
// Layers:
//   1. parser round-trip stability  (`qc-engine check`)
//   2. VM self-consistency           (`qc-engine verify`: parse -> compile -> run,
//                                     re-parse the *printed* source, compile, run,
//                                     and require identical output)
//   3. packed image round-trip       (`qc-engine verify-build`: the serialized,
//                                     encrypted image decodes back and runs)
//   4. differential behaviour        (tools/diff-luau.mjs against Luau 0.739)
//   5. stage-3 transforms            (flattening + per-build string cipher: every
//                                     fixture must flatten at least one function
//                                     and keep the very same output with the
//                                     transform switched off)
//   6. shipped artifact behaviour    (tools/run-obfuscated.mjs: the emitted
//                                     Luau module runs in Luau 0.739 and must
//                                     print exactly what the source prints)
//
// Usage: node test/run.js [--no-diff]

import { spawnSync } from 'node:child_process';
import { existsSync, readdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const BINARY = join(ROOT, 'engine', 'target', 'release', 'qc-engine');
const FIXTURES = join(ROOT, 'test', 'fixtures');

if (!existsSync(BINARY)) {
  console.error(`engine binary missing: ${BINARY}`);
  console.error('build it first:  cd engine && cargo build --release');
  process.exit(1);
}

function engine(op, file) {
  const result = spawnSync(BINARY, [op, file], { encoding: 'utf8', maxBuffer: 1 << 26 });
  let payload;
  try {
    payload = JSON.parse(result.stdout);
  } catch {
    return { ok: false, error: `invalid JSON (${result.stdout || result.stderr})` };
  }
  return payload;
}

const files = readdirSync(FIXTURES)
  .filter((name) => name.endsWith('.luau'))
  .sort()
  .map((name) => join(FIXTURES, name));

let failures = 0;
function report(passed, label, detail) {
  if (passed) {
    console.log(`  ok   ${label}`);
  } else {
    failures += 1;
    console.log(`  FAIL ${label}${detail ? `\n       ${detail}` : ''}`);
  }
}

console.log('parser round-trip');
for (const file of files) {
  const payload = engine('check', file);
  report(Boolean(payload.ok && payload.stable), file.replace(`${ROOT}/`, ''), payload.error);
}

console.log('\nvm self-consistency (run + re-parse + run)');
for (const file of files) {
  const payload = engine('verify', file);
  const roundtrip = payload.roundtrip ?? {};
  const detail = payload.error ?? (payload.ok && !roundtrip.equal ? `round-trip output differs: ${JSON.stringify(roundtrip.output)}` : undefined);
  report(Boolean(payload.ok && roundtrip.equal), file.replace(`${ROOT}/`, ''), detail);
}

console.log('\npacked image round-trip (encode -> decode -> run)');
for (const file of files) {
  const payload = engine('verify-build', file);
  const detail = payload.error ?? payload.verifyError;
  report(Boolean(payload.ok && !payload.verifyError), file.replace(`${ROOT}/`, ''), detail);
}

console.log('\nstage 3: flattening + cipher vs the same build without it');
for (const file of files) {
  const on = engine('verify-build', file);
  const off = spawnSync(BINARY, ['verify-build', file], {
    encoding: 'utf8',
    maxBuffer: 1 << 26,
    env: { ...process.env, QC_FLATTEN: '0' },
  });
  let plain;
  try {
    plain = JSON.parse(off.stdout);
  } catch {
    plain = { ok: false };
  }
  const same = JSON.stringify(on.output) === JSON.stringify(plain.output);
  let detail;
  if (!on.ok || on.verifyError) detail = `flattened build failed: ${on.verifyError ?? on.error}`;
  else if (!(on.flattened > 0)) detail = 'no function was flattened';
  else if (!same) detail = `output differs: ${JSON.stringify(on.output)} vs ${JSON.stringify(plain.output)}`;
  report(Boolean(on.ok && !on.verifyError && on.flattened > 0 && same), file.replace(`${ROOT}/`, ''), detail);
}

if (!process.argv.includes('--no-diff')) {
  console.log('\nshipped artifact behaviour vs Luau 0.739');
  const packed = spawnSync(process.execPath, [join(ROOT, 'tools', 'run-obfuscated.mjs')], { encoding: 'utf8' });
  process.stdout.write(packed.stdout.replace(/^/gm, '  '));
  if (packed.status !== 0) {
    failures += 1;
    if (packed.stderr) process.stdout.write(packed.stderr.replace(/^/gm, '  '));
  }
}

if (!process.argv.includes('--no-diff')) {
  console.log('\ndifferential execution vs Luau 0.739');
  const diff = spawnSync(process.execPath, [join(ROOT, 'tools', 'diff-luau.mjs')], { encoding: 'utf8' });
  process.stdout.write(diff.stdout.replace(/^/gm, '  '));
  if (diff.status !== 0) {
    failures += 1;
    if (diff.stderr) process.stdout.write(diff.stderr.replace(/^/gm, '  '));
  }
}

console.log(failures === 0 ? '\nall checks passed' : `\n${failures} check(s) failed`);
process.exit(failures === 0 ? 0 : 1);
