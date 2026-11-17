#!/usr/bin/env node
/**
 * Offline BattleLog input preparation; no simulation or synthetic stats.
 * Container contract: checkin/src/protocol/crypto.ts decodeBattleReplayInput:
 * ZIP/base64 ZIP, exact "default_entry" JSON, or raw/base64 BattleLog JSON.
 * Journal timestamps, op codes, directions and extension fields stay unchanged.
 *
 * ZIP is decoded by an installed JSZip, never by extracting paths to disk.
 * Central-directory declarations are bounded before inflate; streaming output
 * is independently bounded so a dishonest size cannot bypass the limit.
 */
import { createHash } from 'node:crypto';
import { open, realpath, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const DEFAULT_LIMITS = Object.freeze({
  inputBytes: 8 * 1024 * 1024,
  unpackedBytes: 8 * 1024 * 1024,
  zipTotalBytes: 16 * 1024 * 1024,
  zipEntries: 128,
  levelBytes: 8 * 1024 * 1024,
  rosterBytes: 256 * 1024,
  runtimeBytes: 64 * 1024,
  outputBytes: 20 * 1024 * 1024,
  jsonDepth: 96,
  squadMembers: 128,
  operations: 100000,
});

export class PreparationError extends Error {
  constructor(code, message) { super(message); this.name = 'PreparationError'; this.code = code; }
}
function fail(code, message) { throw new PreparationError(code, message); }
function object(value) { return value !== null && typeof value === 'object' && !Array.isArray(value); }
function int32(value) { return Number.isInteger(value) && value >= -2147483648 && value <= 2147483647; }
function string(value) { return typeof value === 'string' && value.trim().length > 0 && value.length <= 1024; }
function limitsOf(overrides = {}) {
  const limits = { ...DEFAULT_LIMITS };
  for (const [key, value] of Object.entries(overrides)) {
    if (!(key in DEFAULT_LIMITS) || !Number.isSafeInteger(value) || value < 1 || value > DEFAULT_LIMITS[key]) {
      fail('E_LIMIT', 'Limits may only lower the documented positive integer bounds: ' + key);
    }
    limits[key] = value;
  }
  return limits;
}
function utf8(buffer, label) {
  try { return new TextDecoder('utf-8', { fatal: true }).decode(buffer).replace(/^\uFEFF/, ''); }
  catch { fail('E_UTF8', label + ' is not valid UTF-8'); }
}
function parseJson(buffer, label, maxBytes, limits) {
  if (buffer.length > maxBytes) fail('E_SIZE', label + ' exceeds the byte limit');
  const text = utf8(buffer, label);
  let depth = 0, quoted = false, escaped = false;
  for (const char of text) {
    if (quoted) {
      if (escaped) escaped = false;
      else if (char === '\\') escaped = true;
      else if (char === '"') quoted = false;
    } else if (char === '"') quoted = true;
    else if (char === '{' || char === '[') {
      if (++depth > limits.jsonDepth) fail('E_DEPTH', label + ' exceeds the JSON nesting limit');
    } else if (char === '}' || char === ']') --depth;
  }
  let value;
  try { value = JSON.parse(text); }
  catch { fail('E_JSON', label + ' is not valid JSON'); }
  if (!object(value)) fail('E_JSON', label + ' must be a JSON object');
  return value;
}
export function resolveJsZip(from) {
  let requireFrom;
  if (from) {
    const path = resolve(from);
    requireFrom = createRequire(path.toLowerCase().endsWith('.json') ? path : resolve(path, 'package.json'));
  } else requireFrom = createRequire(import.meta.url);
  try {
    const JSZip = requireFrom('jszip');
    if (typeof JSZip !== 'function' || typeof JSZip.loadAsync !== 'function') throw new Error('API mismatch');
    return JSZip;
  } catch {
    fail('E_JSZIP', 'ZIP input needs an installed JSZip; use --jszip-from <directory or package.json>');
  }
}
async function inflateEntry(entry, maxBytes) {
  return new Promise((resolveOutput, reject) => {
    let size = 0, done = false;
    const chunks = [];
    const stream = entry.internalStream('nodebuffer');
    stream.on('data', chunk => {
      if (done) return;
      size += chunk.length;
      if (size > maxBytes) {
        done = true; chunks.length = 0; stream.pause();
        reject(new PreparationError('E_SIZE', 'ZIP default_entry exceeds the unpacked byte limit'));
      } else chunks.push(chunk);
    });
    stream.on('error', () => {
      if (!done) { done = true; chunks.length = 0; reject(new PreparationError('E_ZIP', 'ZIP default_entry could not be decompressed')); }
    });
    stream.on('end', () => {
      if (!done) { done = true; resolveOutput(Buffer.concat(chunks, size)); }
    });
    stream.resume();
  });
}
function zipMagic(buffer) { return buffer.length >= 4 && buffer[0] === 0x50 && buffer[1] === 0x4b && buffer[2] === 3 && buffer[3] === 4; }
function crc32(buffer) {
  let crc = -1;
  for (const byte of buffer) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0);
  }
  return (crc ^ -1) >>> 0;
}
async function decodeZip(buffer, options, limits) {
  const JSZip = resolveJsZip(options.jszipFrom);
  let zip;
  try { zip = await JSZip.loadAsync(buffer, { createFolders: false, checkCRC32: false }); }
  catch { fail('E_ZIP', 'Invalid, truncated, encrypted or unsupported ZIP'); }
  const entries = Object.values(zip.files);
  if (entries.length > limits.zipEntries) fail('E_SIZE', 'ZIP contains too many entries');
  let total = 0;
  for (const entry of entries) {
    if (entry.dir) continue;
    const declared = entry._data?.uncompressedSize;
    if (!Number.isSafeInteger(declared) || declared < 0) fail('E_ZIP', 'ZIP entry has an unsupported size declaration');
    total += declared;
    if (total > limits.zipTotalBytes) fail('E_SIZE', 'ZIP declares too much unpacked data');
  }
  const entry = Object.hasOwn(zip.files, 'default_entry') && zip.files.default_entry;
  if (!entry || entry.dir) fail('E_ZIP', 'ZIP is missing the exact default_entry file');
  if (entry.unsafeOriginalName !== undefined && entry.unsafeOriginalName !== 'default_entry') {
    fail('E_ZIP', 'ZIP default_entry must not be reached through a normalized or traversal path');
  }
  if (entry._data.uncompressedSize > limits.unpackedBytes) fail('E_SIZE', 'ZIP default_entry declares too much unpacked data');
  const unpacked = await inflateEntry(entry, limits.unpackedBytes);
  if (unpacked.length !== entry._data.uncompressedSize || crc32(unpacked) !== (entry._data.crc32 >>> 0)) fail('E_ZIP', 'ZIP default_entry size or CRC32 does not match its declaration');
  return parseJson(unpacked, 'ZIP default_entry', limits.unpackedBytes, limits);
}
export async function decodeReplayInput(input, options = {}) {
  const limits = limitsOf(options.limits);
  const buffer = Buffer.isBuffer(input) ? input : Buffer.from(input, 'utf8');
  if (buffer.length === 0) fail('E_EMPTY', 'Replay input is empty');
  if (buffer.length > limits.inputBytes) fail('E_SIZE', 'Replay input exceeds the byte limit');
  if (zipMagic(buffer)) return { replay: await decodeZip(buffer, options, limits), format: 'zip' };
  const text = utf8(buffer, 'Replay input').trim();
  if (text.startsWith('{')) return { replay: parseJson(Buffer.from(text), 'BattleLog', limits.unpackedBytes, limits), format: 'json' };
  const compact = text.replace(/\s+/g, '');
  if (compact.length < 4 || compact.length % 4 !== 0 || !/^[A-Za-z0-9+/]*={0,2}$/.test(compact)) fail('E_FORMAT', 'Replay is neither BattleLog JSON, ZIP, nor strict base64');
  const decoded = Buffer.from(compact, 'base64');
  if (decoded.toString('base64') !== compact) fail('E_FORMAT', 'Replay base64 is not canonical or contains invalid padding bits');
  if (zipMagic(decoded)) return { replay: await decodeZip(decoded, options, limits), format: 'base64-zip' };
  return { replay: parseJson(decoded, 'Base64 BattleLog', limits.unpackedBytes, limits), format: 'base64-json' };
}
function validateReplay(replay, limits, expectedStage) {
  if (!object(replay.journal)) fail('E_REPLAY', 'BattleLog.journal must be an object');
  const journal = replay.journal;
  if (!object(journal.metadata) || !string(journal.metadata.stageId) || !string(journal.metadata.levelId)) {
    fail('E_REPLAY', 'journal.metadata needs explicit nonempty stageId and levelId');
  }
  if (expectedStage !== undefined && expectedStage !== journal.metadata.stageId) fail('E_STAGE', 'Expected stage does not match journal.metadata.stageId');
  if (!int32(journal.randomSeed)) fail('E_REPLAY', 'journal.randomSeed must be an explicit Int32 integer');
  if (!Array.isArray(journal.squad) || journal.squad.length > limits.squadMembers) fail('E_REPLAY', 'journal.squad must be a bounded array');
  for (const member of journal.squad) {
    if (!object(member) || !Number.isInteger(member.charInstId) || member.charInstId < 1 || member.charInstId > 2147483647) {
      fail('E_REPLAY', 'Each squad member needs an explicit positive Int32 charInstId');
    }
    if (member.charId !== undefined && member.charId !== null && !string(member.charId)) fail('E_REPLAY', 'squad.charId must be a nonempty string when supplied');
  }
  if (!Array.isArray(journal.logs) || journal.logs.length > limits.operations) fail('E_REPLAY', 'journal.logs must be a bounded array');
  for (const operation of journal.logs) {
    if (!object(operation) || !Number.isFinite(operation.timestamp) || operation.timestamp < 0 || !int32(operation.op)) {
      fail('E_REPLAY', 'Each log needs a finite nonnegative timestamp and an Int32 op code');
    }
  }
}
function normalizeRoster(roster) {
  if (roster === undefined || roster === null) return new Map();
  if (!object(roster)) fail('E_ROSTER', 'Roster must be a minimal charInstId-to-charId object');
  const result = new Map();
  for (const [key, item] of Object.entries(roster)) {
    if (!/^[1-9]\d{0,9}$/.test(key) || Number(key) > 2147483647) fail('E_ROSTER', 'Roster keys must be positive Int32 charInstId strings');
    let charId = item;
    if (object(item)) {
      if (Object.keys(item).some(field => field !== 'charId')) fail('E_ROSTER', 'Roster objects may only contain charId; provide a minimal mapping, not account data');
      charId = item.charId;
    }
    if (!string(charId)) fail('E_ROSTER', 'Each roster value needs an explicit nonempty charId');
    result.set(Number(key), charId);
  }
  return result;
}
export async function prepareReplay(input, options = {}) {
  const limits = limitsOf(options.limits);
  const { replay, format } = await decodeReplayInput(input, options);
  validateReplay(replay, limits, options.stageId);
  const roster = normalizeRoster(options.roster);
  const journal = replay.journal;
  const players = [], unresolved = [];
  for (const [squadIndex, squad] of journal.squad.entries()) {
    const mapped = roster.get(squad.charInstId);
    if (mapped && squad.charId && mapped !== squad.charId) fail('E_ROSTER', 'Roster and squad.charId disagree for charInstId ' + squad.charInstId);
    const charId = squad.charId || mapped || null;
    players.push({ squadIndex, charInstId: squad.charInstId, charId, charIdSource: squad.charId ? 'squad.charId' : mapped ? 'roster' : null, squad });
    if (!charId) unresolved.push({ squadIndex, charInstId: squad.charInstId, reason: 'Missing explicit charId; supply --roster mapping (skin, skill, template and operation IDs are not guessed)' });
  }
  if (options.levelData !== undefined && options.levelData !== null && !object(options.levelData)) fail('E_LEVEL', 'LevelData must be a JSON object');
  if (options.runtime !== undefined && !object(options.runtime)) fail('E_RUNTIME', 'Runtime metadata must be a JSON object');
  const request = {
    schemaVersion: 1,
    operation: 'simulateReplay',
    ready: unresolved.length === 0 && object(options.levelData),
    stageId: journal.metadata.stageId,
    levelId: journal.metadata.levelId,
    randomSeed: journal.randomSeed,
    replayHeader: Object.fromEntries(Object.entries(replay).filter(([key]) => key !== 'journal')),
    journal,
    levelData: options.levelData ?? null,
    players,
    unresolved,
    runtime: options.runtime ?? {},
    preparation: {
      sourceFormat: format,
      inputSha256: createHash('sha256').update(input).digest('hex'),
      playersResolved: unresolved.length === 0,
      levelDataProvided: object(options.levelData),
      operationValues: 'unmodified',
      timestampValues: 'unmodified',
    },
  };
  if (Buffer.byteLength(JSON.stringify(request)) > limits.outputBytes) fail('E_SIZE', 'Prepared worker request exceeds the output byte limit');
  return request;
}
async function readLimited(path, maxBytes, label) {
  const file = await open(path, 'r');
  try {
    const stat = await file.stat();
    if (!stat.isFile()) fail('E_PATH', label + ' must be a regular file');
    if (stat.size > maxBytes) fail('E_SIZE', label + ' exceeds the byte limit');
    const chunks = []; let size = 0;
    while (size <= maxBytes) {
      const chunk = Buffer.alloc(Math.min(65536, maxBytes + 1 - size));
      const { bytesRead } = await file.read(chunk, 0, chunk.length, null);
      if (bytesRead === 0) return Buffer.concat(chunks, size);
      size += bytesRead;
      if (size > maxBytes) fail('E_SIZE', label + ' exceeds the byte limit');
      chunks.push(chunk.subarray(0, bytesRead));
    }
  } finally { await file.close(); }
}
export const HELP = [
  'Offline replay preparation (does not run a battle or produce stats).',
  'node prepare-replay.mjs <replay.zip|replay.b64|BattleLog.json> [options]',
  '  --level <file>          Explicit LevelData JSON object',
  '  --roster <file>         Minimal {"123":"char_x"} or {"123":{"charId":"char_x"}}',
  '  --runtime <file>        Explicit runtime metadata JSON object',
  '  --jszip-from <path>     Installed JSZip dependency directory or package.json',
  '  --stage <id>            Require this exact replay stage',
  '  --out <file>            Write request to this literal path (default stdout)',
  '  --help                 Show this help',
  'No account/config files are discovered or read. No network/game/service calls.',
  'Exit codes: 0 ready request; 3 unresolved players or missing LevelData; 2 invalid input.',
].join('\n');
export async function main(argv = process.argv.slice(2)) {
  if (argv.includes('--help') || argv.includes('-h')) { process.stdout.write(HELP + '\n'); return 0; }
  const options = {}; let inputPath;
  const flags = { '--level': 'levelPath', '--roster': 'rosterPath', '--runtime': 'runtimePath', '--jszip-from': 'jszipFrom', '--stage': 'stageId', '--out': 'out' };
  for (let index = 0; index < argv.length; index++) {
    const argument = argv[index];
    if (Object.hasOwn(flags, argument)) {
      if (options[flags[argument]] !== undefined || !argv[index + 1] || argv[index + 1].startsWith('--')) fail('E_ARGS', 'Missing or duplicate argument: ' + argument);
      options[flags[argument]] = argv[++index];
    } else if (argument.startsWith('--') || inputPath !== undefined) fail('E_ARGS', 'Unknown or extra argument: ' + argument);
    else inputPath = argument;
  }
  if (!inputPath) fail('E_ARGS', 'An explicit replay input file is required; use --help');
  const limits = limitsOf();
  for (const [pathKey, valueKey, bound] of [['levelPath', 'levelData', 'levelBytes'], ['rosterPath', 'roster', 'rosterBytes'], ['runtimePath', 'runtime', 'runtimeBytes']]) {
    if (options[pathKey]) options[valueKey] = parseJson(await readLimited(options[pathKey], limits[bound], valueKey), valueKey, limits[bound], limits);
  }
  const request = await prepareReplay(await readLimited(inputPath, limits.inputBytes, 'Replay input'), options);
  const output = JSON.stringify(request, null, 2) + '\n';
  if (Buffer.byteLength(output) > limits.outputBytes) fail('E_SIZE', 'Formatted request exceeds the output byte limit');
  if (options.out) await writeFile(options.out, output, { encoding: 'utf8' });
  else process.stdout.write(output);
  return request.ready ? 0 : 3;
}
async function isMainModule() {
  if (!process.argv[1]) return false;
  try {
    // ESM resolves links in import.meta.url, while argv can retain a StateDirectory
    // symlink or Windows junction. Compare both canonical paths before running.
    const [entryPath, modulePath] = await Promise.all([
      realpath(process.argv[1]), realpath(fileURLToPath(import.meta.url)),
    ]);
    return entryPath === modulePath;
  } catch { return false; } // An import must stay inert for an absent entrypoint.
}
if (await isMainModule()) {
  try { process.exitCode = await main(); }
  catch (error) {
    process.stderr.write(JSON.stringify({ error: { code: error.code ?? 'E_IO', message: error.message } }) + '\n');
    process.exitCode = 2;
  }
}
