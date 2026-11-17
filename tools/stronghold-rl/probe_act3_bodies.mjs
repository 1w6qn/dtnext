// Offline integration probe: source-derived bodies in the pinned upstream engine.
// This deliberately does not execute an act3 battle, economy, skill or talent rule.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const SCHEMA = 'doctoratenext.act3-derived-roster.v1';
const STAT_KEYS = ['maxHp', 'atk', 'def', 'res', 'aspd', 'bat', 'blockCnt', 'cost',
  'respawnTime', 'spRecovery', 'tauntLevel', 'massLevel', 'hpRecoveryPerSec', 'moveSpeed'];
const BASE_KEYS = STAT_KEYS.filter((key) => key !== 'moveSpeed');
const TICKS = 30;
const SEED = 318031;

function sorted(value) {
  if (Array.isArray(value)) return value.map(sorted);
  if (value && typeof value === 'object') return Object.fromEntries(Object.keys(value).sort().map((key) => [key, sorted(value[key])]));
  return value;
}

export function encode(value) {
  return JSON.stringify(sorted(value), null, 2) + '\n';
}

function hash(value) {
  return createHash('sha256').update(encode(value)).digest('hex');
}

export async function loadEngine(gameRoot) {
  if (typeof gameRoot !== 'string' || resolve(gameRoot) !== gameRoot) throw new Error('gameRoot must be an absolute path');
  const [battle, simdata] = await Promise.all([
    import(pathToFileURL(join(gameRoot, 'server/sim/Battle.js')).href),
    import(pathToFileURL(join(gameRoot, 'server/sim/simdata.js')).href),
  ]);
  return { Battle: battle.Battle, ...simdata };
}

/** Empty explicit source; missing lookups must never return old-season data. */
export function isolatedSource(engine, chess) {
  const source = new engine.DataSource({ chess, enemies: {}, tokens: {}, stages: {}, waves: {},
    effects: {}, config: {}, backups: null }, null);
  // Upstream rawEffect can reach generatedCache even with fallback=null.
  source.rawEffect = (id) => source.raw.effects?.[id] ?? null;
  assert.equal(source.fallback, null);
  const missing = '__act3_probe_missing__';
  for (const method of ['getChess', 'getEnemy', 'getToken', 'rawEffect', 'rawStage', 'rawWave', 'rawBackups']) {
    assert.equal(source[method](missing), null, `isolated ${method} must miss`);
  }
  return source;
}

/** Make hidden global-source use an error instead of an old-season fallback. */
export function trapGlobalSource(engine) {
  const previous = engine.getSimData();
  let armed = false;
  const raw = new Proxy({ chess: {}, enemies: {}, tokens: {}, stages: {}, waves: {}, effects: {}, config: {} }, {
    get(target, key) {
      if (armed) throw new Error(`Forbidden global data lookup: ${String(key)}`);
      return target[key];
    },
  });
  const globalSource = engine.setSimData(raw);
  for (const name of ['getChess', 'getEnemy', 'getToken', 'getStage', 'getWave', 'rawChess', 'rawEnemy',
    'rawToken', 'rawStage', 'rawWave', 'rawEffect', 'rawBackups', 'chessIds', 'stageIds', 'waveIds']) {
    globalSource[name] = () => { throw new Error(`Forbidden global data lookup: ${name}`); };
  }
  armed = true;
  return () => { armed = false; engine.setSimData(previous); };
}

function validateRecord(id, record) {
  if (!record || typeof record !== 'object' || record.chessId !== id) throw new Error(`Invalid body identity: ${id}`);
  if (typeof record.isDiy !== 'boolean') throw new Error(`Missing explicit DIY classification: ${id}`);
  if (record.isDiy) {
    if (record.stats != null) throw new Error(`DIY slot must not have a fabricated body: ${id}`);
    return;
  }
  if (typeof record.charId !== 'string' || !record.charId) throw new Error(`Missing character for ${id}`);
  for (const key of STAT_KEYS) {
    if (!Number.isFinite(record.stats?.[key])) throw new Error(`Non-finite or absent stat ${id}.${key}`);
  }
  if (record.stats.maxHp < 1 || record.stats.atk < 0 || record.stats.def < 0 || record.stats.bat < 0.05 || record.stats.aspd <= 0) {
    throw new Error(`Out-of-range body stats: ${id}`);
  }
  if (!Array.isArray(record.rangeGrid) || !record.rangeGrid.length || record.rangeGrid.some((pair) =>
    !Array.isArray(pair) || pair.length !== 2 || !pair.every(Number.isInteger))) throw new Error(`Invalid body range: ${id}`);
}

/** Keep already-composed module STAT bonuses, remove executable mechanisms/loadout alternatives. */
export function strippedBody(id, record) {
  validateRecord(id, record);
  if (record.isDiy) throw new Error(`DIY slot cannot be probed without a pick: ${id}`);
  const fields = ['chessId', 'baseId', 'charId', 'name', 'tier', 'rarity', 'isGolden', 'position', 'profession',
    'subProfessionId', 'stats', 'rangeGrid', 'dmgType', 'attackKind', 'projectile', 'canHitFly', 'targetPriority', 'immunities'];
  const body = Object.fromEntries(fields.filter((key) => Object.hasOwn(record, key)).map((key) => [key, structuredClone(record[key])]));
  return { ...body, isDiy: false, skill: null, skills: [], talents: [], tokens: [], bonds: [], garrisonIds: [],
    trait: null, module: null, modules: [] };
}

function finiteState(unit) {
  for (const key of BASE_KEYS) {
    if (!Number.isFinite(unit.base[key])) throw new Error(`Non-finite deployed base.${key}`);
  }
  for (const [key, value] of Object.entries(unit.s)) {
    if (typeof value === 'number' && !Number.isFinite(value)) throw new Error(`Non-finite deployed effective.${key}`);
  }
  for (const key of ['hp', 'x', 'y']) if (!Number.isFinite(unit[key])) throw new Error(`Non-finite deployed ${key}`);
}

function oneRun(engine, id, record) {
  const body = strippedBody(id, record);
  const data = isolatedSource(engine, { [id]: body });
  const battle = new engine.Battle({
    data, content: 'none', seed: SEED, kind: 'normal', modeId: '__body_probe__', round: 0,
    fieldId: '__body_probe__', rect: { r0: 0, r1: 18, c0: 0, c1: 20 },
    stage: { id: '__synthetic_body_probe__', name: 'synthetic body probe', rows: Array(19).fill('r'.repeat(21)), devices: [] },
    players: [{ playerId: 'probe', coords: 'field', units: [{ uid: 1, chessId: id, row: 10, col: 5, dir: 'RIGHT' }],
      bonds: {}, playerEffects: [], bandId: null }],
    spawns: [], routes: [], enemyOverrides: {}, sharedBoss: null, devices: false,
    flags: { dpInit: 999, dpPerSec: 0, dpMax: 999, layerGainsEnabled: false, startOpCooldown: 0 },
    timeLimit: 2, autoFinish: false, recordEvents: true, quiet: true, logger: { log() {}, warn() {}, error() {} },
  });
  if (battle.errorCount !== 0) throw new Error(`Body construction failed: ${id}: ${encode(battle.errors)}`);
  if (battle.allyUnits.length !== 1) throw new Error(`Body was not constructed exactly once: ${id}`);
  const unit = battle.allyUnits[0];
  for (const key of BASE_KEYS) assert.equal(unit.base[key], record.stats[key], `body base ${id}.${key}`);
  assert.equal(unit.def.skill, null, `${id} skill must be absent`);
  assert.equal(unit.def.talents.length, 0, `${id} talents must be absent`);
  assert.equal(unit.skill.noSkill, true, `${id} has no executable skill`);
  for (let tick = 0; tick < TICKS; tick++) {
    battle.step();
    if (battle.errorCount !== 0) throw new Error(`Body stepping failed: ${id}: ${encode(battle.errors)}`);
    if (battle.finished) throw new Error(`Body probe ended unexpectedly: ${id}`);
    if (!unit.alive || !unit.deployed || unit.removed) throw new Error(`Body is not deployed: ${id}`);
    finiteState(unit);
    assert.equal(unit.skill.activations, 0, `${id} must not cast`);
  }
  assert.equal(battle.tickCount, TICKS);
  assert.equal(battle.data.getChess('__act3_probe_missing__'), null);
  const changedEffectiveStats = Object.fromEntries(['maxHp', 'atk', 'def'].filter((key) => unit.s[key] !== record.stats[key])
    .map((key) => [key, { body: record.stats[key], effective: unit.s[key] }]));
  const evidence = { snapshot: battle.snapshot({ includeUnitStats: true }), events: battle.drainEvents(),
    base: unit.base, effective: unit.s, hp: unit.hp, errors: battle.errorCount };
  return { digest: hash(evidence), changedEffectiveStats };
}

export function validateRoster(roster, rank) {
  if (!roster || roster.schema !== SCHEMA || roster.activity !== 'act3autochess' || roster.version !== 'V3_1' ||
    roster.potentialRank !== rank || !roster.chess || Array.isArray(roster.chess)) throw new Error(`Invalid act3 roster for rank ${rank}`);
  if (roster.trainingAllowed !== false || roster.targetEnvironmentReady !== false) throw new Error('Roster readiness flags must remain false');
  if (!Object.keys(roster.chess).length) throw new Error('Cannot probe an empty roster');
  for (const [id, record] of Object.entries(roster.chess)) validateRecord(id, record);
}

export function probeRosters(engine, rosters) {
  const before = hash(rosters);
  const restore = trapGlobalSource(engine);
  const evidence = [];
  let skippedDiy = 0;
  try {
    for (let rank = 0; rank < rosters.length; rank++) {
      const roster = rosters[rank];
      validateRoster(roster, rank);
      for (const id of Object.keys(roster.chess).sort()) {
        const record = roster.chess[id];
        if (record.isDiy) { skippedDiy++; continue; }
        const first = oneRun(engine, id, record);
        const second = oneRun(engine, id, record);
        assert.equal(first.digest, second.digest, `Non-deterministic body probe: ${id} rank ${rank}`);
        evidence.push({ chessId: id, potentialRank: rank, ...first });
      }
    }
  } finally {
    restore();
  }
  assert.equal(hash(rosters), before, 'Probe mutated its roster inputs');
  return { schema: 'doctoratenext.act3-body-probe.v1', status: 'passed', activity: 'act3autochess', version: 'V3_1',
    source: 'synthetic-map-body-integration', targetEnvironmentReady: false, trainingAllowed: false, nativeParityVerified: false,
    ticksPerRun: TICKS, repeatsPerBody: 2, seed: SEED, potentialRanks: rosters.map((x) => x.potentialRank),
    probedBodies: evidence.length, completedRuns: evidence.length * 2, skippedDiyInstances: skippedDiy,
    totalTicks: evidence.length * 2 * TICKS, errors: 0, inputSha256: before,
    isolation: { fallback: 'explicit-null', globalDataAccess: 'throws', rawEffectFallback: 'disabled', content: 'none',
      map: 'synthetic-flat-19x21', enemies: 0, spawns: 0, economy: 'explicit-probe-only-DP',
      retained: ['already-composed body/module stat bonuses', 'pinned upstream profession profiles'],
      excluded: ['skills and cast rules', 'talents', 'trait text and blackboard', 'module execution', 'tokens',
        'DIY picks and stand-ins', 'bonds', 'garrisons', 'bands', 'items', 'real act3 stages and waves',
        'match/economy/round rules', 'native parity'] },
    effectiveStatDifferences: evidence.filter((row) => Object.keys(row.changedEffectiveStats).length).length,
    evidenceSha256: hash(evidence), evidence };
}

async function main(args) {
  if (args.length !== 3 || args.some((x) => x.startsWith('--'))) throw new Error('usage: node probe_act3_bodies.mjs <request.json> <roster-directory> <output.json>');
  const [requestPath, rosterDir, outputPath] = args;
  const request = JSON.parse(await readFile(requestPath, 'utf8'));
  if (request.schema !== 'doctoratenext.act3-roster-request.v1' || request.activity !== 'act3autochess' || request.version !== 'V3_1') {
    throw new Error('Invalid act3 roster request');
  }
  const engine = await loadEngine(request.gameRoot);
  const rosters = [];
  for (let rank = 0; rank <= 5; rank++) rosters.push(JSON.parse(await readFile(join(rosterDir, `chess-pot${rank}.json`), 'utf8')));
  const report = probeRosters(engine, rosters);
  await writeFile(outputPath, encode(report), { flag: 'wx' });
  console.log(JSON.stringify({ status: report.status, probedBodies: report.probedBodies, totalTicks: report.totalTicks,
    output: resolve(outputPath), targetEnvironmentReady: false }));
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try { await main(process.argv.slice(2)); }
  catch (error) { console.error(error.stack || error.message); process.exitCode = 1; }
}
