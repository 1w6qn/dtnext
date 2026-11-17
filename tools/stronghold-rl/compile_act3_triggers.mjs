// Source-aware act3 trigger plans, deliberately separate from executable roster data.
// [ASSUMED] Selector precedence is char -> branch -> profession; current client bodies are
// unavailable and older decompilation does not establish the new selector's behavior.
// [ASSUMED] "experimental-guarded-any" treats INVALID_IN_SKILL as a guard and the remaining
// predicates as alternatives. The shipped new client's reduction/order is NOT verified.
// This compiler preserves that uncertainty; it never enables casts or training on import/build.
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { isAbsolute, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const ACTIVITY = 'act3autochess';
const VERSION = 'V3_1';
export const POLICY = 'experimental-guarded-any';
export const SUPPORTED_CONDITIONS = Object.freeze(['ALWAYS', 'ON_TAKE_DAMAGE',
  'ATTACK_RANGE_ENEMY', 'SKILL_RANGE_ENEMY', 'ATTACK_RANGE_ALLY', 'SKILL_RANGE_ALLY',
  'GLOBAL_RANGE_ENEMY', 'CUSTOM_RANGE_ENEMY']);
const CONDITION_SET = new Set(SUPPORTED_CONDITIONS);
const GUARDS = new Set(['INVALID_IN_SKILL']);
const SKILL_RANGE_CONDITIONS = new Set(['SKILL_RANGE_ENEMY', 'SKILL_RANGE_ALLY']);
const own = (object, key) => Object.hasOwn(object ?? {}, key);
const text = (value) => typeof value === 'string' && value.length > 0;

function requireValue(condition, message) {
  if (!condition) throw new Error(message);
}

function stable(value) {
  if (Array.isArray(value)) return value.map(stable);
  if (value && typeof value === 'object') {
    return Object.fromEntries(Object.keys(value).sort().map((key) => [key, stable(value[key])]));
  }
  requireValue(typeof value !== 'number' || Number.isFinite(value), 'Non-finite compiled trigger value');
  return value;
}

export function encode(value) {
  return JSON.stringify(stable(value), null, 2) + '\n';
}

function sourceTier(row, index) {
  const label = `skillTriggerDataList[${index}]`;
  requireValue(row && typeof row === 'object' && !Array.isArray(row), `${label}: invalid row`);
  for (const key of ['profession', 'subProfessionId', 'charId', 'skillIndex', 'skillTriggerTypes']) {
    requireValue(own(row, key), `${label}: missing ${key}`);
  }
  requireValue(text(row.profession), `${label}: invalid profession`);
  for (const key of ['subProfessionId', 'charId']) {
    requireValue(row[key] === null || text(row[key]), `${label}: invalid ${key}`);
  }
  requireValue(Number.isInteger(row.skillIndex) && row.skillIndex >= -1,
    `${label}: invalid skillIndex`);
  requireValue(Array.isArray(row.skillTriggerTypes) && row.skillTriggerTypes.length > 0,
    `${label}: expected nonempty skillTriggerTypes array`);
  requireValue(row.skillTriggerTypes.every(text), `${label}: invalid trigger type`);
  requireValue(new Set(row.skillTriggerTypes).size === row.skillTriggerTypes.length,
    `${label}: duplicate trigger type`);
  if (row.charId !== null) {
    requireValue(row.profession === 'NONE' && row.subProfessionId === null,
      `${label}: malformed character selector`);
    return 'character';
  }
  if (row.subProfessionId !== null) {
    requireValue(row.profession === 'NONE' && row.skillIndex === 0,
      `${label}: malformed subProfession selector`);
    return 'subProfession';
  }
  requireValue(row.profession !== 'NONE' && row.skillIndex === 0,
    `${label}: malformed profession selector`);
  return 'profession';
}

function validateSourceRows(shared) {
  requireValue(Array.isArray(shared?.skillTriggerDataList), 'Missing source skillTriggerDataList array');
  requireValue(shared.skillTriggerDataList.length > 0, 'Empty source skillTriggerDataList');
  const rows = shared.skillTriggerDataList.map((row, sourceIndex) =>
    ({ tier: sourceTier(row, sourceIndex), sourceIndex, row: structuredClone(row) }));
  // Exact and -1 rows overlap at the same precedence; do not silently choose source order.
  for (let i = 0; i < rows.length; i++) {
    for (let j = i + 1; j < rows.length; j++) {
      const a = rows[i], b = rows[j];
      const overlap = a.tier === b.tier && (a.tier === 'character'
        ? a.row.charId === b.row.charId && (a.row.skillIndex === b.row.skillIndex
          || a.row.skillIndex === -1 || b.row.skillIndex === -1)
        : a.tier === 'subProfession' ? a.row.subProfessionId === b.row.subProfessionId
          : a.row.profession === b.row.profession);
      requireValue(!overlap, `Ambiguous same-precedence source selectors at rows ${i} and ${j}`);
    }
  }
  return rows;
}

function grid(value, label) {
  if (value === null) return null;
  requireValue(Array.isArray(value), `${label}: expected range grid or null`);
  requireValue(value.every((pair) => Array.isArray(pair) && pair.length === 2
    && pair.every(Number.isInteger)), `${label}: invalid range coordinate`);
  return structuredClone(value);
}

function customRange(shared, ranges, skillId, conditions) {
  if (!conditions.includes('CUSTOM_RANGE_ENEMY')) return { id: null, grid: null };
  const id = shared.skillRangeDict?.[skillId];
  requireValue(text(id), `${skillId}: missing CUSTOM_RANGE_ENEMY source override`);
  const record = ranges[id];
  requireValue(record && Array.isArray(record.grids) && record.grids.length,
    `${skillId}: missing custom range ${id}`);
  return { id, grid: grid(record.grids.map((cell) => [cell.row, cell.col]), `${skillId}.customRange`) };
}

function candidatesFor(rows, record, skill) {
  return rows.filter(({ tier, row }) => tier === 'character'
    ? row.charId === record.charId && (row.skillIndex === skill.index || row.skillIndex === -1)
    : tier === 'subProfession' ? row.subProfessionId === record.subProfessionId
      : row.profession === record.profession);
}

function selectorFor(candidates) {
  for (const tier of ['character', 'subProfession', 'profession']) {
    const found = candidates.filter((candidate) => candidate.tier === tier);
    requireValue(found.length <= 1, `Ambiguous selected ${tier} trigger source`);
    if (found.length) return structuredClone(found[0]);
  }
  return { tier: 'native-default', sourceIndex: null, row: null };
}

/** Compile source assignments only; execution requires a separate explicit experimental opt-in. */
export function compileTriggerPlans(shared, roster, ranges, nativeEvidence = null) {
  requireValue(shared?.versionInfoDict?.[VERSION]?.activityId === ACTIVITY,
    'Unknown shared source activity/version');
  requireValue(roster?.schema === 'doctoratenext.act3-derived-roster.v1'
    && roster.activity === ACTIVITY && roster.version === VERSION && roster.potentialRank === 0,
    'Expected act3 V3_1 potential-rank-0 roster');
  requireValue(roster.trainingAllowed === false && roster.targetEnvironmentReady === false,
    'Roster must retain false environment/training readiness');
  requireValue(roster.chess && typeof roster.chess === 'object' && !Array.isArray(roster.chess)
    && Object.keys(roster.chess).length, 'Missing roster chess map');
  requireValue(ranges && typeof ranges === 'object' && !Array.isArray(ranges), 'Missing range table');
  requireValue(shared.skillRangeDict && typeof shared.skillRangeDict === 'object'
    && !Array.isArray(shared.skillRangeDict), 'Missing source skillRangeDict');
  const rows = validateSourceRows(shared);
  let nativeDefaults = null;
  if (nativeEvidence !== null) {
    requireValue(nativeEvidence.schema === 'doctoratenext.native-trigger-evidence.v1'
      && nativeEvidence.nativeTriggerSemanticsVerified === false
      && /^[0-9a-f]{64}$/.test(nativeEvidence.observationSha256 ?? '')
      && /^[0-9a-f]{64}$/.test(nativeEvidence.captureManifestSha256 ?? ''), 'Invalid native trigger observation evidence');
    requireValue(Array.isArray(nativeEvidence.defaultTriggers) && nativeEvidence.defaultTriggers.length > 0
      && nativeEvidence.defaultTriggers.length <= 32, 'Missing observed native default list');
    nativeDefaults = nativeEvidence.defaultTriggers.map((row) => {
      requireValue(typeof row?.name === 'string' && /^[A-Z][A-Z_0-9]*$/.test(row.name)
        && Number.isInteger(row.value) && row.value >= 0 && row.value <= 255, 'Invalid observed native default trigger');
      return row.name;
    });
    requireValue(new Set(nativeDefaults).size === nativeDefaults.length, 'Duplicated observed native default trigger');
  }
  const customRangeOverrides = Object.fromEntries(Object.keys(shared.skillRangeDict).sort()
    .map((skillId) => [skillId, customRange(shared, ranges, skillId, ['CUSTOM_RANGE_ENEMY'])]));
  const plans = {};
  const counts = { plans: 0, sourceRows: rows.length, operatorInstances: 0, diyPlaceholders: 0,
    manualSkills: 0, nativeAutoOrPassive: 0, experimentalSupportedManual: 0, blockedManual: 0,
    sourceCustomRangeOverrides: Object.keys(customRangeOverrides).length,
    observedNativeDefaultAll: 0, observedNativeDefaultManual: 0,
    missingNativeDefaultAll: 0, missingNativeDefaultManual: 0, unsupportedManual: 0,
    customRangePlans: 0, plansWithUnavailableSkillRange: 0 };
  for (const id of Object.keys(roster.chess).sort()) {
    const record = roster.chess[id];
    requireValue(record?.chessId === id && typeof record.isDiy === 'boolean', `${id}: invalid roster identity`);
    if (record.isDiy) {
      requireValue(record.stats === null, `${id}: DIY body must be unresolved`);
      counts.diyPlaceholders++;
      continue;
    }
    requireValue(text(record.charId) && text(record.profession) && text(record.subProfessionId),
      `${id}: missing character/class identity`);
    requireValue(Array.isArray(record.skills) && record.skills.length, `${id}: missing roster skills`);
    counts.operatorInstances++;
    for (const skill of record.skills) {
      requireValue(Number.isInteger(skill.index) && skill.index >= 0 && text(skill.skillId)
        && ['MANUAL', 'AUTO', 'PASSIVE'].includes(skill.skillType), `${id}: invalid roster skill identity`);
      const key = `${id}#${skill.index}`;
      requireValue(!own(plans, key), `${key}: duplicate roster skill index`);
      const candidates = candidatesFor(rows, record, skill);
      const selector = selectorFor(candidates);
      const nativeDefaultObserved = !selector.row && nativeDefaults !== null;
      const sourceTypes = selector.row ? [...selector.row.skillTriggerTypes]
        : nativeDefaultObserved ? [...nativeDefaults] : [];
      const guards = sourceTypes.filter((type) => GUARDS.has(type));
      const conditions = sourceTypes.filter((type) => !GUARDS.has(type));
      const unsupported = conditions.filter((type) => !CONDITION_SET.has(type));
      const blockedReasons = [];
      if (!selector.row && !nativeDefaultObserved) blockedReasons.push('native default trigger list not recovered');
      else if (!conditions.length) blockedReasons.push('no positive trigger conditions');
      blockedReasons.push(...unsupported.map((type) => `unsupported trigger type: ${type}`));
      const skillRangeGrid = grid(skill.rangeGrid, `${key}.skillRangeGrid`);
      const custom = customRange(shared, ranges, skill.skillId, conditions);
      const unavailableConditions = conditions.filter((type) => SKILL_RANGE_CONDITIONS.has(type)
        && (!skillRangeGrid || !skillRangeGrid.length));
      const manual = skill.skillType === 'MANUAL';
      const status = !manual ? 'native-auto-or-passive'
        : blockedReasons.length ? 'blocked' : 'experimental-supported';
      plans[key] = { chessId: id, charId: record.charId, skillId: skill.skillId, skillIndex: skill.index,
        skillType: skill.skillType, sourceTypes, guards, conditions, customRangeId: custom.id,
        customRangeGrid: custom.grid, skillRangeGrid, unavailableConditions, selector,
        sourceCandidates: structuredClone(candidates), nativeDefaultObserved, blockedReasons, status, policy: POLICY,
        executionEnabled: false, nativeParityVerified: false, trainingAllowed: false };
      counts.plans++;
      if (manual) counts.manualSkills++; else counts.nativeAutoOrPassive++;
      if (status === 'experimental-supported') counts.experimentalSupportedManual++;
      if (manual && status === 'blocked') counts.blockedManual++;
      if (!selector.row) {
        if (nativeDefaultObserved) {
          counts.observedNativeDefaultAll++;
          if (manual) counts.observedNativeDefaultManual++;
        } else {
          counts.missingNativeDefaultAll++;
          if (manual) counts.missingNativeDefaultManual++;
        }
      }
      if (manual && unsupported.length) counts.unsupportedManual++;
      if (custom.id !== null) counts.customRangePlans++;
      if (unavailableConditions.length) counts.plansWithUnavailableSkillRange++;
    }
  }
  const sourceVocabulary = [...new Set(rows.flatMap(({ row }) => row.skillTriggerTypes))].sort();
  return { schema: 'doctoratenext.act3-trigger-plans.v1', activity: ACTIVITY, version: VERSION,
    plans, counts: { ...counts, sourceTypeNames: sourceVocabulary.length }, sourceRows: structuredClone(shared.skillTriggerDataList),
    sourceVocabulary, customRangeOverrides, nativeDefaultEvidence: structuredClone(nativeEvidence),
    policy: POLICY, selectorEvidence: 'experimental-assumption',
    assumptions: ['Selector precedence and class-wide skillIndex interpretation are experimental assumptions',
      'Array composition and INVALID_IN_SKILL guard semantics are experimental, not native verified',
      'Missing skill ranges stay unavailable; no attack-range substitution is permitted',
      'Missing default trigger list and specialized trigger handlers stay blocked'],
    executionEnabled: false, nativeParityVerified: false, trainingAllowed: false, targetEnvironmentReady: false };
}

export async function run(requestPath, rosterDir, outputDir) {
  const request = JSON.parse(await readFile(requestPath, 'utf8'));
  requireValue(request.schema === 'doctoratenext.act3-roster-request.v1'
    && request.activity === ACTIVITY && request.version === VERSION, 'Unknown trigger-plan request identity');
  for (const key of ['activity', 'ranges']) {
    requireValue(text(request.inputs?.[key]) && isAbsolute(request.inputs[key]), `${key} input path must be absolute`);
  }
  const [activity, roster, ranges] = await Promise.all([
    readFile(request.inputs.activity, 'utf8').then(JSON.parse),
    readFile(join(rosterDir, 'chess-pot0.json'), 'utf8').then(JSON.parse),
    readFile(request.inputs.ranges, 'utf8').then(JSON.parse),
  ]);
  requireValue(activity?.activity?.AUTOCHESS?.[ACTIVITY]?.[VERSION], 'Missing versioned act3 activity source');
  const plans = compileTriggerPlans(activity.autoChessData, roster, ranges, request.nativeTriggerEvidence ?? null);
  await mkdir(outputDir); // Existing outputs are immutable; never overwrite them.
  await writeFile(join(outputDir, 'trigger-plans.json'), encode(plans), { flag: 'wx' });
  return plans.counts;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const args = process.argv.slice(2);
  if (args.length !== 3 || args.some((value) => value.startsWith('--'))) {
    console.error('usage: node compile_act3_triggers.mjs <request.json> <roster-directory> <new-output-directory>');
    process.exitCode = 2;
  } else {
    try { console.log(JSON.stringify(await run(...args))); }
    catch (error) { console.error(`act3 trigger plans: ${error.message}`); process.exitCode = 1; }
  }
}
