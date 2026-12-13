#!/usr/bin/env node
// Stage 2 gate: execute the *shipped artifact* in a real Luau runtime.
//
// For every fixture:
//   1. build the obfuscated module (`qc-engine build`)
//   2. run it in Luau 0.739 with a captured `print`
//   3. run the original source directly in Luau
//   4. require identical output
//
// This proves the packed image + Luau runtime interpreter behave exactly like
// the source, rather than only matching the Rust verifier.
//
// Usage: node tools/run-obfuscated.mjs [files...]

import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Lua } from '@luau-rs/luau';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const BINARY = join(ROOT, 'engine', 'target', 'release', 'qc-engine');
const FIXTURES = join(ROOT, 'test', 'fixtures');
const OUT = join(ROOT, 'build');

const CAPTURE = `local out = {}
local _print = print
print = function(...)
  local packed = table.pack(...)
  local parts = {}
  for i = 1, packed.n do parts[i] = tostring(packed[i]) end
  out[#out + 1] = table.concat(parts, "\\t")
end
`;

function build(file) {
  const raw = execFileSync(BINARY, ['build', file], { encoding: 'utf8', maxBuffer: 1 << 28 });
  const payload = JSON.parse(raw);
  if (!payload.ok) throw new Error(payload.error);
  return payload;
}

// Luau error text embeds the position inside the runtime, which necessarily
// differs between the original source and the packed module.
function normalize(text) {
  return text.replace(/(compiler\.rs):\d+:\d+:/g, '$1:LINE:COL:').trimEnd();
}

function execute(lua, source) {
  // Wrap the chunk so `return` at the top level of a fixture stays legal.
  const program = `${CAPTURE}
local chunk = function()
${source}
end
chunk()
return table.concat(out, "\\n")`;
  try {
    const [text] = lua.execute(program);
    return text ?? '';
  } catch (error) {
    return `ERR ${String(error.message).replace(/^.*runtime error: /, '')}`;
  }
}

async function main() {
  const files = process.argv.length > 2
    ? process.argv.slice(2)
    : readdirSync(FIXTURES).filter((f) => f.endsWith('.luau')).sort().map((f) => join(FIXTURES, f));

  mkdirSync(OUT, { recursive: true });
  let failures = 0;

  for (const file of files) {
    const source = readFileSync(file, 'utf8');
    const label = file.replace(`${ROOT}/`, '');

    let payload;
    try {
      payload = build(file);
    } catch (error) {
      failures += 1;
      console.log(`FAIL ${label}: build failed: ${error.message}`);
      continue;
    }

    const artifact = join(OUT, label.replace(/\//g, '__').replace(/\.luau$/, '.lua'));
    writeFileSync(artifact, payload.source);

    // direct execution of the original source
    const directLua = await Lua.create({ sandbox: false });
    const expected = execute(directLua, source);

    // execution of the produced artifact
    const packedLua = await Lua.create({ sandbox: false });
    const actual = execute(packedLua, payload.source);

    if (normalize(expected) === normalize(actual)) {
      console.log(`ok   ${label}  (${payload.imageBytes}B image, ${payload.bytes}B module)`);
    } else {
      failures += 1;
      console.log(`FAIL ${label}`);
      console.log(`  source: ${JSON.stringify(expected)}`);
      console.log(`  packed: ${JSON.stringify(actual)}`);
    }
  }

  console.log(failures === 0 ? `\n${files.length} artifact(s) match their source` : `\n${failures} artifact(s) differ`);
  process.exit(failures === 0 ? 0 : 1);
}

await main();
