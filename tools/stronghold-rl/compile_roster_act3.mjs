// Offline act3 body-data compilation. This does not register a playable season or cast rules.
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { isAbsolute, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const ACTIVITY = 'act3autochess';
const VERSION = 'V3_1';
const INPUT_KEYS = ['activity', 'characters', 'skills', 'ranges', 'uniequip', 'battleEquip', 'patches'];
const PHASES = Object.freeze({ PHASE_0: 0, PHASE_1: 1, PHASE_2: 2 });
const own = (object, key) => Object.hasOwn(object ?? {}, key);

function requireValue(condition, message) {
  if (!condition) throw new Error(message);
}

function integer(value, min, max, label) {
  requireValue(Number.isInteger(value) && value >= min && value <= max,
    `${label}: expected integer ${min}..${max}, got ${value}`);
  return value;
}

function finite(value, label) {
  requireValue(typeof value === 'number' && Number.isFinite(value), `${label}: expected finite number`);
  return value;
}

function stable(value) {
  if (Array.isArray(value)) return value.map(stable);
  if (value !== null && typeof value === 'object') {
    return Object.fromEntries(Object.keys(value).sort().map((key) => [key, stable(value[key])]));
  }
  if (typeof value === 'number') finite(value, 'compiled JSON');
  return value;
}

export function encode(value) {
  return `${JSON.stringify(stable(value), null, 2)}\n`;
}

function validateRanges(value, ranges, label) {
  if (!value || typeof value !== 'object') return;
  if (own(value, 'rangeId') && value.rangeId != null) {
    requireValue(own(ranges, value.rangeId), `${label}: missing range ${value.rangeId}`);
  }
  for (const [key, child] of Object.entries(value)) {
    if (child && typeof child === 'object') validateRanges(child, ranges, `${label}.${key}`);
  }
}

function readStatus(source, label) {
  requireValue(source && own(PHASES, source.evolvePhase), `${label}: invalid evolvePhase`);
  integer(source.charLevel, 1, 1000, `${label}.charLevel`);
  integer(source.skillLevel, 1, 100, `${label}.skillLevel`);
  integer(source.equipLevel, 0, 3, `${label}.equipLevel`);
  requireValue(source.favorPoint === 0, `${label}: nonzero or missing favorPoint is unsupported`);
  return { phase: PHASES[source.evolvePhase], level: source.charLevel,
    skillLevel: source.skillLevel, equipLevel: source.equipLevel };
}

function matchingTriggerRows(shared, char, charId, index) {
  return Object.values(shared.skillTriggerDataList ?? {}).map((row, sourceIndex) => ({ row, sourceIndex }))
    .filter(({ row }) => (row.charId === charId && (row.skillIndex === index || row.skillIndex === -1))
      || (!row.charId && row.subProfessionId && row.subProfessionId === char.subProfessionId)
      || (!row.charId && !row.subProfessionId && row.profession === char.profession));
}

function validateCharacter(tables, shop, status, builders, label, effectiveCharId) {
  const char = tables.characters[effectiveCharId];
  requireValue(char, `${label}: missing character ${effectiveCharId}`);
  const phase = char.phases?.[status.phase];
  requireValue(phase && Array.isArray(phase.attributesKeyFrames) && phase.attributesKeyFrames.length,
    `${label}: missing phase ${status.phase} attribute keyframes`);
  integer(status.level, 1, phase.maxLevel, `${label}.level`);
  const first = phase.attributesKeyFrames[0];
  const last = phase.attributesKeyFrames.at(-1);
  requireValue(first.level <= status.level && last.level >= status.level,
    `${label}: character level outside attribute keyframes`);
  for (const frame of phase.attributesKeyFrames) {
    for (const key of ['maxHp', 'atk', 'def', 'magicResistance', 'cost', 'blockCnt', 'baseAttackTime',
      'attackSpeed', 'respawnTime', 'spRecoveryPerSec', 'hpRecoveryPerSec', 'moveSpeed']) {
      finite(frame.data?.[key], `${label}.attributes.${key}`);
    }
  }
  integer(shop.defaultSkillIndex, 0, (char.skills?.length ?? 0) - 1, `${label}.defaultSkillIndex`);
  requireValue(char.skills[shop.defaultSkillIndex]?.skillId, `${label}: default skill is absent`);
  validateRanges(char, tables.ranges, `${label}.character`);
  for (let i = 0; i < char.skills.length; i++) {
    const entry = char.skills[i];
    if (!entry?.skillId || (i !== shop.defaultSkillIndex
      && !builders.unlocked(entry.unlockCond, status.phase, status.level))) continue;
    const skill = tables.skills[entry.skillId];
    requireValue(skill && Array.isArray(skill.levels), `${label}: missing skill ${entry.skillId}`);
    integer(status.skillLevel, 1, skill.levels.length, `${label}.skillLevel(${entry.skillId})`);
    validateRanges(skill.levels[status.skillLevel - 1], tables.ranges, `${label}.skill(${entry.skillId})`);
  }
  requireValue(own(shop, 'defaultUniEquipId'), `${label}: missing defaultUniEquipId`);
  const defaultModule = shop.defaultUniEquipId;
  if (defaultModule !== null) {
    requireValue(typeof defaultModule === 'string' && tables.uniequip.equipDict?.[defaultModule],
      `${label}: missing default module ${defaultModule}`);
    requireValue(tables.uniequip.charEquip?.[effectiveCharId]?.includes(defaultModule),
      `${label}: default module ${defaultModule} is not assigned to character`);
  }
  if (status.equipLevel > 0) {
    for (const id of tables.uniequip.charEquip?.[effectiveCharId] ?? []) {
      const meta = tables.uniequip.equipDict?.[id];
      requireValue(meta, `${label}: missing module metadata ${id}`);
      if (meta.type === 'INITIAL') continue;
      const modulePhase = tables.battleEquip[id]?.phases?.find((part) => part.equipLevel === status.equipLevel);
      requireValue(modulePhase, `${label}: missing module ${id} level ${status.equipLevel}`);
      validateRanges(modulePhase, tables.ranges, `${label}.module(${id})`);
    }
  }
  return char;
}

/** Build body records only. Trigger candidates are evidence, never executable act3 rules. */
export function compileRoster(tables, builders, composeUnitRecord) {
  const { activity } = tables;
  const season = activity?.activity?.AUTOCHESS?.[ACTIVITY]?.[VERSION];
  const shared = activity?.autoChessData;
  requireValue(season && shared?.versionInfoDict?.[VERSION]?.activityId === ACTIVITY,
    'Missing versioned activity.AUTOCHESS act3autochess.V3_1 source layout');
  for (const key of INPUT_KEYS.slice(1)) requireValue(tables[key] && typeof tables[key] === 'object', `Missing table ${key}`);
  requireValue(tables.patches.infos && tables.patches.patchChars, 'Missing template infos/patchChars');
  const bodyTables = { ...tables, characters: { ...tables.characters, ...tables.patches.patchChars } };
  const ids = Object.keys(season.charChessDataDict ?? {}).sort();
  requireValue(ids.length, 'Missing character instances');
  const outputs = {};
  const diagnostics = { schema: 'doctoratenext.act3-roster-diagnostics.v1', activity: ACTIVITY, version: VERSION,
    targetEnvironmentReady: false, trainingAllowed: false, triggerReadiness: false, tokenRuntimeReady: false,
    combatClassificationReadiness: false, counts: {}, triggerCandidates: [], sourceTriggerSchema: 'uninterpreted',
    excluded: ['DIY character selection', 'stand-in bodies and ownership', 'summon runtime bodies',
      'skill auto-cast execution', 'combat classification native parity', 'economy and match rules'] };
  const characters = new Set();
  const counters = { instances: ids.length, operatorInstances: 0, diyInstances: 0, potentialRanks: 6,
    operatorBodyRecords: 0, diyPlaceholders: 0, templateInstances: 0, skills: 0, activeDefaultModules: 0,
    triggerCandidates: 0, triggerRuleDifferences: 0, triggerCandidatesMissingRule: 0 };
  for (let potentialRank = 0; potentialRank <= 5; potentialRank++) {
    const ctx = { ac: shared, charTable: bodyTables.characters, skillTable: tables.skills,
      rangeTable: tables.ranges, uniequip: tables.uniequip, battleEquip: tables.battleEquip,
      research: {}, manifest: null, potRank: potentialRank };
    const chess = {};
    for (const id of ids) {
      const instance = season.charChessDataDict[id];
      requireValue(instance.chessId === id, `${id}: mismatched instance chessId`);
      requireValue(typeof instance.isGolden === 'boolean', `${id}: missing isGolden`);
      const status = readStatus(instance.status, id);
      const baseId = season.chessNormalIdLookupDict?.[id];
      requireValue(typeof baseId === 'string', `${id}: missing normal-id lookup`);
      const shop = season.charShopChessDatas?.[baseId];
      requireValue(shop?.chessId === baseId, `${id}: missing or mismatched shop ${baseId}`);
      requireValue(['NORMAL', 'PRESET', 'DIY'].includes(shop.chessType), `${id}: unknown chessType ${shop.chessType}`);
      requireValue((instance.isGolden ? shop.goldenChessId : baseId) === id, `${id}: inconsistent normal/golden mapping`);
      integer(shop.chessLevel, 1, 6, `${id}.tier`);
      const priceRows = (season.shopCharChessInfoData?.[String(shop.chessLevel)] ?? [])
        .filter((row) => row.isGolden === instance.isGolden);
      requireValue(priceRows.length === 1, `${id}: expected one exact price row`);
      const price = priceRows[0];
      finite(price.purchasePrice, `${id}.purchasePrice`);
      finite(price.chessSoldPrice, `${id}.chessSoldPrice`);
      requireValue(instance.upgradeChessId === null || own(season.charChessDataDict, instance.upgradeChessId),
        `${id}: missing upgrade chess ${instance.upgradeChessId}`);
      const identity = { chessId: id, baseId, goldenId: shop.goldenChessId, isGolden: instance.isGolden,
        tier: shop.chessLevel, identifier: instance.identifier, isHidden: shop.isHidden,
        isDiy: shop.chessType === 'DIY', visible: !shop.isHidden && shop.chessType !== 'DIY',
        chessType: shop.chessType, backup: { charId: shop.backupCharId, tmplId: shop.backupTmplId,
          skillIndex: shop.backupCharSkillIndex, uniEquipId: shop.backupCharUniEquipId, potRank: shop.backupCharPotRank },
        shopSortId: shop.shopLevelSortId, bonds: instance.bondIds, garrisonIds: instance.garrisonIds,
        price: price.purchasePrice, sellPrice: price.chessSoldPrice, upgradeNum: instance.upgradeNum,
        upgradeChessId: instance.upgradeChessId, status };
      const source = { instance: `charChessDataDict.${id}`, shop: `charShopChessDatas.${baseId}`,
        status: structuredClone(instance.status), equipSlotNum: instance.equipSlotNum };
      if (identity.isDiy) {
        requireValue(own(season.diyChessDict, baseId), `${id}: missing DIY source requirement`);
        chess[id] = { ...identity, stats: null, bodyReady: false, unresolved: 'DIY character selection not implemented',
          diyRequirement: season.diyChessDict[baseId], source };
        counters.diyPlaceholders++;
        if (potentialRank === 0) counters.diyInstances++;
        continue;
      }
      requireValue(!own(season.diyChessDict, baseId), `${id}: conflicting DIY classification`);
      requireValue(own(tables.characters, shop.charId), `${id}: missing character ${shop.charId}`);
      requireValue(own(shop, 'tmplId'), `${id}: missing template selection`);
      if (shop.tmplId !== null) {
        requireValue(typeof shop.tmplId === 'string' && tables.patches.infos[shop.charId]?.tmplIds?.includes(shop.tmplId),
          `${id}: template ${shop.tmplId} does not belong to ${shop.charId}`);
        requireValue(own(tables.patches.patchChars, shop.tmplId), `${id}: missing template body ${shop.tmplId}`);
      }
      const effectiveCharId = shop.tmplId ?? shop.charId;
      const char = validateCharacter(bodyTables, shop, status, builders, id, effectiveCharId);
      characters.add(effectiveCharId);
      if (potentialRank === 0) {
        counters.operatorInstances++;
        if (shop.tmplId !== null) counters.templateInstances++;
      }
      const form = builders.buildUnitForm(ctx, effectiveCharId, status,
        { chessId: baseId, skillIndex: shop.defaultSkillIndex });
      for (const skill of form.skills) {
        const candidate = structuredClone(skill.trigger ?? null);
        diagnostics.triggerCandidates.push({ chessId: id, potentialRank, skillIndex: skill.index,
          skillId: skill.skillId, upstreamTrigger: candidate,
          sourceRows: matchingTriggerRows(shared, char, effectiveCharId, skill.index) });
        counters.triggerCandidates++;
        if (!candidate || typeof candidate.rule !== 'string') counters.triggerCandidatesMissingRule++;
        else if (candidate.rule !== candidate.rawRule) counters.triggerRuleDifferences++;
        delete skill.trigger;
      }
      const unit = builders.buildUnitHead(ctx, effectiveCharId);
      const record = composeUnitRecord(identity, unit, form,
        { skillIndex: shop.defaultSkillIndex, moduleId: shop.defaultUniEquipId });
      requireValue(record?.stats && record.skill, `${id}: missing composed stats or default skill`);
      if (shop.defaultUniEquipId !== null && status.equipLevel > 0) {
        requireValue(record.module?.active === true, `${id}: selected default module did not activate`);
      }
      for (const [key, value] of Object.entries(record.stats)) finite(value, `${id}.stats.${key}`);
      requireValue(record.stats.maxHp > 0 && record.stats.bat > 0, `${id}: invalid HP or attack interval`);
      requireValue(Array.isArray(record.rangeGrid) && record.rangeGrid.length, `${id}: missing base attack range`);
      requireValue(!own(record.skill, 'trigger') && record.skills.every((skill) => !own(skill, 'trigger')),
        `${id}: upstream trigger leaked into body output`);
      chess[id] = { ...record, sourceCharId: shop.charId, templateId: shop.tmplId,
        bodyReady: true, source: { ...source, character: shop.tmplId !== null
          ? `char_patch_table.patchChars.${effectiveCharId}` : `character_table.${effectiveCharId}` } };
      counters.operatorBodyRecords++;
      counters.skills += record.skills.length;
      if (record.module?.active) counters.activeDefaultModules++;
    }
    outputs[`chess-pot${potentialRank}.json`] = { schema: 'doctoratenext.act3-derived-roster.v1',
      activity: ACTIVITY, version: VERSION, potentialRank, targetEnvironmentReady: false, trainingAllowed: false,
      triggerReadiness: false, tokenRuntimeReady: false, combatClassificationReadiness: false, chess };
  }
  diagnostics.counts = { ...counters, uniqueCharacters: characters.size };
  outputs['diagnostics.json'] = diagnostics;
  return outputs;
}

export async function run(requestPath, outDir) {
  const request = JSON.parse(await readFile(requestPath, 'utf8'));
  requireValue(request.schema === 'doctoratenext.act3-roster-request.v1', 'Unknown roster request schema');
  requireValue(request.activity === ACTIVITY && request.version === VERSION, 'Unknown target activity/version');
  requireValue(isAbsolute(request.gameRoot), 'gameRoot must be absolute');
  requireValue(Object.keys(request.inputs ?? {}).sort().join(',') === [...INPUT_KEYS].sort().join(','),
    'Request must name exactly the seven roster input paths');
  for (const key of INPUT_KEYS) requireValue(isAbsolute(request.inputs[key]), `${key} input path must be absolute`);
  const tables = Object.fromEntries(await Promise.all(INPUT_KEYS.map(async (key) =>
    [key, JSON.parse(await readFile(request.inputs[key], 'utf8'))])));
  const { createOfficialUnitBuilders } = await import(pathToFileURL(resolve(request.gameRoot,
    'server/plugins/officialUnitBuilder.js')).href);
  const { composeUnitRecord } = await import(pathToFileURL(resolve(request.gameRoot, 'shared/standIn.js')).href);
  const warnings = new Set();
  const builders = createOfficialUnitBuilders((message) => warnings.add(message));
  const outputs = compileRoster(tables, builders, composeUnitRecord);
  outputs['diagnostics.json'].warnings = [...warnings].sort();
  await mkdir(outDir); // no recursive/exist_ok: never overwrite a previous compilation
  for (const [name, value] of Object.entries(outputs)) await writeFile(resolve(outDir, name), encode(value), { flag: 'wx' });
  return outputs['diagnostics.json'].counts;
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  if (process.argv.length !== 4 || process.argv.slice(2).some((arg) => arg.startsWith('--'))) {
    console.error('usage: node compile_roster_act3.mjs <request.json> <new-output-directory>');
    process.exitCode = 2;
  } else {
    try { console.log(JSON.stringify(await run(process.argv[2], process.argv[3]))); }
    catch (error) { console.error(`act3 roster: ${error.message}`); process.exitCode = 1; }
  }
}
