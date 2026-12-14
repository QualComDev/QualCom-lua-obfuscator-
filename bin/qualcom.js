#!/usr/bin/env node
// QualCom CLI: thin wrapper around the Rust engine (`engine/src/bin/engine.rs`).
//
// The Rust binary does all of the work; this file only resolves the binary,
// forwards stdin/stdout and turns engine JSON into readable console output.

import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync, readSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const BINARY = join(ROOT, 'engine', 'target', 'release', 'qc-engine');

const COMMANDS = new Map([
  ['ast', 'dump the parsed AST as JSON'],
  ['print', 'pretty-print the source back (round-trip)'],
  ['check', 'parse + emit + re-parse stability check'],
  ['lex', 'dump the token stream'],
  ['compile', 'compile to VM bytecode and report size'],
  ['image', 'dump the full bytecode image (protos, constants, code)'],
  ['run', 'execute the program in the verification VM'],
  ['verify', 'run, re-parse the printed source and compare behaviour'],
  ['obfuscate', 'compile + verify (stage 1 pipeline entry point)'],
  ['build', 'pack the program into a runnable Luau module (encrypted image + runtime)'],
  ['bench', 'measure build time and artifact size for every transform level'],
  ['verify-build', 'build, then run the packed image through the engine VM'],
]);

function usage() {
  const lines = ['QualCom — Luau obfuscator engine', '', 'Usage: qualcom <command> <file|->', '', 'Commands:'];
  for (const [name, description] of COMMANDS) {
    lines.push(`  ${name.padEnd(10)} ${description}`);
  }
  lines.push('', 'Options:', '  -o <file>        write the build/verify-build artifact to <file> (default: stdout)');
  lines.push('  --no-flatten     keep the original control flow (comparison builds)');
  lines.push('  --no-pack        ship the readable runtime (no minify / rename)');
  lines.push('  --no-integrity   omit the image checksum trailer');
  lines.push('', 'Environment:', '  QC_SEED=n   fix the image seed (default: derived from the source)');
  lines.push('  QC_DUMP=1   print the emitted bytecode from the compiler');
  lines.push('  QC_TRACE=1  trace VM execution (requires a --features trace build)');
  console.log(lines.join('\n'));
}

function fail(message, code = 1) {
  console.error(`qualcom: ${message}`);
  process.exit(code);
}

function readInput(target) {
  if (target === '-' || target === undefined) {
    const chunks = [];
    const buffer = Buffer.alloc(65536);
    for (;;) {
      let read;
      try {
        read = readSync(0, buffer, 0, buffer.length, null);
      } catch {
        break;
      }
      if (!read) break;
      chunks.push(Buffer.from(buffer.subarray(0, read)));
    }
    return Buffer.concat(chunks);
  }
  if (!existsSync(target)) fail(`no such file: ${target}`);
  return readFileSync(target);
}

function runEngine(op, input) {
  if (!existsSync(BINARY)) {
    fail(
      [
        'engine binary not found:',
        `  ${BINARY}`,
        '',
        'Build it first:',
        '  cd engine && cargo build --release',
      ].join('\n'),
      )
  }
  const result = spawnSync(BINARY, [op, '-'], { input, maxBuffer: 64 * 1024 * 1024 });
  if (result.error) fail(`failed to run engine: ${result.error.message}`);
  const stdout = result.stdout?.toString('utf8') ?? '';
  let parsed;
  try {
    parsed = JSON.parse(stdout);
  } catch {
    fail(`engine returned invalid JSON:\n${stdout || result.stderr?.toString('utf8')}`);
  }
  return { parsed, status: result.status ?? 0 };
}

function printJson(value) {
  console.log(JSON.stringify(value, null, 2));
}

function describeRun(payload) {
  for (const line of payload.output ?? []) console.log(line);
  if (payload.values?.length) console.log(`-- return: ${payload.values.join(', ')}`);
  console.log(`-- ${payload.instructions} instructions executed`);
}

/// Translate the packaging flags into the environment the engine reads.
function applyFlags(argv) {
  if (argv.includes('--no-flatten')) process.env.QC_FLATTEN = '0';
  if (argv.includes('--no-pack')) process.env.QC_PACK = '0';
  if (argv.includes('--no-integrity')) process.env.QC_INTEGRITY = '0';
}

function main(argv) {
  const command = argv.find((arg) => !arg.startsWith('-') && COMMANDS.has(arg));
  const target = argv[argv.indexOf(command) + 1];
  applyFlags(argv);
  const outIndex = argv.indexOf('-o');
  const outputPath = outIndex >= 0 ? argv[outIndex + 1] : undefined;
  if (!command || command === '-h' || command === '--help') {
    usage();
    return 0;
  }
  if (!COMMANDS.has(command) && command !== 'version') fail(`unknown command: ${command}`);

  if (command === 'version') {
    const { parsed } = runEngine('check', Buffer.from('return 1\n'));
    console.log(`qualcom engine ${parsed.engine ?? '?'}`);
    return 0;
  }

  if (command === 'bench') {
    return bench(target);
  }

  const input = readInput(target);

  switch (command) {
    case 'print': {
      const { parsed } = runEngine('print', input);
      if (!parsed.ok) fail(parsed.error ?? 'print failed');
      process.stdout.write(parsed.source ?? '');
      if (!String(parsed.source ?? '').endsWith('\n')) process.stdout.write('\n');
      return 0;
    }
    case 'check': {
      const { parsed, status } = runEngine('check', input);
      if (!parsed.ok) fail(parsed.error ?? 'check failed');
      console.log(parsed.stable ? 'stable: yes' : 'stable: NO');
      return parsed.stable ? 0 : status || 1;
    }
    case 'compile': {
      const { parsed } = runEngine('compile', input);
      if (!parsed.ok) fail(parsed.error ?? 'compile failed');
      console.log(`functions:    ${parsed.functions}`);
      console.log(`instructions: ${parsed.instructions}`);
      console.log(`constants:    ${parsed.constants}`);
      return 0;
    }
    case 'run': {
      const { parsed } = runEngine('run', input);
      if (!parsed.ok) fail(parsed.error ?? 'run failed');
      describeRun(parsed);
      return 0;
    }
    case 'build':
    case 'verify-build': {
      const { parsed } = runEngine(command, input);
      if (!parsed.ok) fail(parsed.error ?? `${command} failed`);
      const source = parsed.source ?? '';
      if (outputPath) {
        writeFileSync(outputPath, source);
        console.error(`qualcom: wrote ${outputPath} (${parsed.bytes} bytes)`);
      } else {
        process.stdout.write(source);
      }
      console.error(
        `qualcom: ${parsed.functions} function(s), ${parsed.instructions} instruction(s), ` +
          `${parsed.imageBytes}B image, seed ${parsed.seed}`,
      );
      if (parsed.verifyError) fail(parsed.verifyError);
      if (command === 'verify-build') {
        for (const line of parsed.output ?? []) console.error(`  ${line}`);
        console.error('verify-build: image executes in the engine VM');
      }
      return 0;
    }
    case 'verify':
    case 'obfuscate': {
      const { parsed } = runEngine('verify', input);
      if (!parsed.ok) fail(parsed.error ?? 'verify failed');
      describeRun(parsed);
      const roundtrip = parsed.roundtrip ?? {};
      if (!roundtrip.equal) {
        console.error('verify: printed source does NOT match the original behaviour');
        printJson(roundtrip);
        return 1;
      }
      console.log('verify: round-trip equal');
      return 0;
    }
    default: {
      const { parsed } = runEngine(command, input);
      printJson(parsed);
      return 0;
    }
  }
}

/// Runs a matrix of builds over one source and prints sizes + timings.
function bench(target) {
  const input = readInput(target);
  const levels = [
    ['full', {}],
    ['no-integrity', { QC_INTEGRITY: '0' }],
    ['no-flatten', { QC_FLATTEN: '0' }],
    ['no-pack', { QC_PACK: '0' }],
    ['raw', { QC_FLATTEN: '0', QC_PACK: '0', QC_INTEGRITY: '0' }],
  ];
  const rows = [];
  for (const [name, env] of levels) {
    const started = process.hrtime.bigint();
    const result = spawnSync(BINARY, ['build', '-'], {
      input,
      maxBuffer: 64 * 1024 * 1024,
      env: { ...process.env, ...env },
    });
    const elapsed = Number(process.hrtime.bigint() - started) / 1e6;
    let parsed;
    try {
      parsed = JSON.parse(result.stdout?.toString('utf8') ?? '');
    } catch {
      fail(`engine returned invalid JSON for level ${name}`);
    }
    if (!parsed.ok) fail(parsed.error ?? `build failed for level ${name}`);
    rows.push({
      level: name,
      bytes: parsed.bytes,
      image: parsed.imageBytes,
      flattened: parsed.flattened,
      renamed: parsed.renamed,
      ms: Math.round(elapsed * 10) / 10,
    });
  }
  const head = ['level', 'artifact', 'image', 'flat', 'renamed', 'ms'];
  const body = rows.map((row) => [
    row.level,
    String(row.bytes),
    String(row.image),
    String(row.flattened),
    String(row.renamed),
    String(row.ms),
  ]);
  const widths = head.map((cell, i) => Math.max(cell.length, ...body.map((row) => row[i].length)));
  const line = (cells) => cells.map((cell, i) => cell.padEnd(widths[i])).join('  ');
  console.log(line(head));
  console.log(line(widths.map((w) => '-'.repeat(w))));
  for (const row of body) console.log(line(row));
  return 0;
}

process.exit(main(process.argv.slice(2)));
