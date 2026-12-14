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
//
// Files ending in `.luau` are treated as source: they are built and the shipped
// artifact is compared against their direct execution. Any other extension is
// treated as an already-built artifact and compared against the source with the
// same basename in `test/fixtures/`, so `examples/basics.obfuscated.lua` can be
// checked without going through the compiler again.

import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Lua } from '@luau-rs/luau';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const BINARY = join(ROOT, 'engine', 'target', 'release', 'qc-engine');
const FIXTURES = join(ROOT, 'test', 'fixtures');
const OUT = join(ROOT, 'build');
const EXAMPLES = join(ROOT, 'examples');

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
    : [
        ...readdirSync(FIXTURES).filter((f) => f.endsWith('.luau')).sort().map((f) => join(FIXTURES, f)),
        ...readdirSync(EXAMPLES).filter((f) => f.endsWith('.lua')).sort().map((f) => join(EXAMPLES, f)),
      ];

  mkdirSync(OUT, { recursive: true });
  let failures = 0;

  for (const file of files) {
    const label = file.replace(`${ROOT}/`, '');
    const isSource = file.endsWith('.luau');
    const source = readFileSync(file, 'utf8');

    let payload;
    if (isSource) {
      try {
        payload = build(file);
      } catch (error) {
        failures += 1;
        console.log(`FAIL ${label}: build failed: ${error.message}`);
        continue;
      }
      const artifact = join(OUT, label.replace(/\//g, '__').replace(/\.luau$/, '.lua'));
      writeFileSync(artifact, payload.source);
    } else {
      // Already an artifact: compare it against the matching source fixture.
      const stem = file.split('/').pop().replace(/\.obfuscated\.lua$/, '').replace(/\.lua$/, '');
      const candidate = join(FIXTURES, `${stem}.luau`);
      let original;
      try {
        original = readFileSync(candidate, 'utf8');
      } catch {
        failures += 1;
        console.log(`FAIL ${label}: no source fixture at test/fixtures/${stem}.luau`);
        continue;
      }
      payload = { source, bytes: Buffer.byteLength(source), imageBytes: 0, original };
    }

    // direct execution of the original source
    const directLua = await Lua.create({ sandbox: false });
    const expected = execute(directLua, isSource ? source : payload.original);

    // execution of the produced artifact
    const packedLua = await Lua.create({ sandbox: false });
    const actual = execute(packedLua, payload.source);

    if (normalize(expected) === normalize(actual)) {
      const size = isSource ? ` (${payload.imageBytes}B image, ${payload.bytes}B module)` : ` (${payload.bytes}B artifact)`;
      console.log(`ok   ${label}${size}`);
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
