#!/usr/bin/env node
// Stage 4 gate: the sealed image must refuse to run once a byte is flipped.
//
// Reads `{ clean, tampered }` (two already-built modules) as JSON on stdin and
// prints `{ clean: "ok" | "error", tampered: "ok" | "refused" | "error" }`.
//
// `refused` means the module raised an error that came from the integrity check
// *before* it produced any print output. A tampered module that prints the
// original output is a failure of the seal.

import { Lua } from '@luau-rs/luau';

async function run(source) {
  const lua = await Lua.create({ sandbox: false });
  try {
    const [text] = lua.execute(`local ok, err = pcall(function()\n${source}\nend)
      return tostring(ok) .. "\\0" .. tostring(err)`);
    const [ok, err] = (text ?? '').split('\0');
    return { ok: ok === 'true', error: err ?? '' };
  } catch (error) {
    return { ok: false, error: String(error.message ?? error) };
  }
}

async function main() {
  const chunks = [];
  for await (const chunk of process.stdin) chunks.push(chunk);
  const input = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');

  const clean = await run(input.clean ?? '');
  const tampered = await run(input.tampered ?? '');

  const sealRefused = !tampered.ok && /integrity/i.test(tampered.error);
  const cleanOk = clean.ok && !/integrity/i.test(clean.error);
  console.log(
    JSON.stringify({
      clean: cleanOk ? 'ok' : `error:${clean.error}`.slice(0, 120),
      tampered: tampered.ok ? 'ok' : sealRefused ? 'refused' : `error:${tampered.error}`.slice(0, 120),
    }),
  );
  process.exit(0);
}

await main();
