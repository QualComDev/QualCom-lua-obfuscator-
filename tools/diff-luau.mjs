#!/usr/bin/env node
// Differential check: run each fixture through the real Luau runtime
// (@luau-rs/luau, Luau 0.739) and through `qc-engine run`, then compare the
// captured `print` output line by line.
//
// Usage: node tools/diff-luau.mjs [files...]   (defaults to test/fixtures/*.luau)

import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Lua } from '@luau-rs/luau';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const BINARY = join(ROOT, 'engine', 'target', 'release', 'qc-engine');
const FIXTURES = join(ROOT, 'test', 'fixtures');

// The wasm host prefixes runtime errors with its own source location.
const ERROR_PREFIX = /crates\/luau-wasm\/[^:\s]+:\d+:\d+: /g;

function stripPrefix(text) {
  return text.replace(ERROR_PREFIX, '');
}

async function runLuau(lua, source) {
  try {
    const [text] = lua.execute(`local out = {}
local _print = print
print = function(...)
  local packed = table.pack(...)
  local parts = {}
  for i = 1, packed.n do parts[i] = tostring(packed[i]) end
  out[#out + 1] = table.concat(parts, "\\t")
end
local chunk = function()
${source}
end
chunk()
return table.concat(out, "\\n")`);
    return stripPrefix(text ?? '');
  } catch (error) {
    return `ERR ${stripPrefix(String(error.message).replace(/^runtime error: /, ''))}`;
  }
}

function runEngine(file) {
  const raw = execFileSync(BINARY, ['run', file], { encoding: 'utf8', maxBuffer: 1 << 26 });
  const payload = JSON.parse(raw);
  if (!payload.ok) {
    return `ERR ${String(payload.error).replace(/^runtime error: /, '')}`;
  }
  return payload.output.join('\n');
}

async function main() {
  const lua = await Lua.create({ sandbox: false });
  const files = process.argv.length > 2
    ? process.argv.slice(2)
    : readdirSync(FIXTURES).filter((f) => f.endsWith('.luau')).sort().map((f) => join(FIXTURES, f));

  let failures = 0;
  for (const file of files) {
    const source = readFileSync(file, 'utf8');
    const expected = await runLuau(lua, source);
    let actual;
    try {
      actual = runEngine(file);
    } catch (error) {
      actual = `EXC ${error.message}`;
    }
    if (expected.trimEnd() === actual.trimEnd()) {
      console.log(`ok   ${file.replace(ROOT + '/', '')}`);
    } else {
      failures += 1;
      console.log(`FAIL ${file.replace(ROOT + '/', '')}`);
      console.log(`  luau: ${JSON.stringify(expected)}`);
      console.log(`  qc  : ${JSON.stringify(actual)}`);
    }
  }
  console.log(failures === 0 ? `\n${files.length} fixture(s) match Luau` : `\n${failures} fixture(s) differ`);
  process.exit(failures === 0 ? 0 : 1);
}

await main();
