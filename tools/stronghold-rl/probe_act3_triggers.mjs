// Scripted controller-state fixtures on real pinned SkillRuntime/Battle objects.
// Synthetic facts/clock/SP gifts are intentional; no actual skill effects or
// target-client timing/array semantics are established by this probe.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { encode, isolatedSource, loadEngine, strippedBody, trapGlobalSource, validateRoster } from './probe_act3_bodies.mjs';
import { createAct3SkillRuntimeClass, EXPERIMENTAL_POLICY, validateExperimentalPlan } from './act3_skill_runtime.mjs';

const PLAN_SCHEMA = 'doctoratenext.act3-trigger-plans.v1';
const SEED = 318032;
const FACT_KEYS = ['attackRangeEnemy', 'skillRangeEnemy', 'customRangeEnemy',
  'attackRangeAlly', 'skillRangeAlly', 'globalRangeEnemy'];
const hash = (value) => createHash('sha256').update(encode(value)).digest('hex');

export async function loadTriggerEngine(gameRoot) {
  const engine = await loadEngine(gameRoot);
  const [skills, targeting] = await Promise.all([
    import(pathToFileURL(join(gameRoot, 'server/sim/skills.js')).href),
    import(pathToFileURL(join(gameRoot, 'server/sim/targeting.js')).href),
  ]);
  return { ...engine, SkillRuntime: skills.SkillRuntime,
    absoluteRangeKeys: targeting.absoluteRangeKeys, canTargetEnemy: targeting.canTargetEnemy };
}

export function validatePlanBundle(bundle, policy) {
  assert.equal(policy, EXPERIMENTAL_POLICY, 'Explicit experimental policy is required');
  assert.equal(bundle?.schema, PLAN_SCHEMA, 'Invalid trigger-plan schema');
  assert.equal(bundle.activity, 'act3autochess');
  assert.equal(bundle.version, 'V3_1');
  assert.equal(bundle.policy, policy);
  for (const key of ['executionEnabled', 'nativeParityVerified', 'trainingAllowed', 'targetEnvironmentReady']) {
    assert.equal(bundle[key], false, `Trigger plan ${key} must remain false`);
  }
  assert.ok(bundle.plans && !Array.isArray(bundle.plans) && Object.keys(bundle.plans).length, 'Missing trigger plans');
  const counts = { supported: 0, blocked: 0, native: 0 };
  for (const [key, plan] of Object.entries(bundle.plans)) {
    assert.equal(key, `${plan.chessId}#${plan.skillIndex}`, 'Trigger-plan key drift');
    if (plan.status === 'experimental-supported') {
      validateExperimentalPlan(plan, policy);
      counts.supported++;
    } else if (plan.status === 'blocked') {
      assert.equal(plan.skillType, 'MANUAL');
      assert.ok(plan.blockedReasons?.length, 'Blocked plan must explain the missing support');
      counts.blocked++;
    } else {
      assert.equal(plan.status, 'native-auto-or-passive', 'Unknown trigger-plan status');
      assert.ok(['AUTO', 'PASSIVE'].includes(plan.skillType));
      counts.native++;
    }
  }
  assert.ok(counts.supported > 0, 'No experimental-supported plans to probe');
  return counts;
}

/** One harmless duration spec over an actual source body/selected source skill. */
export function createFixture(engine, record, plan, { policy, factsProvider = null, spec = {} } = {}) {
  validateExperimentalPlan(plan, policy);
  assert.equal(record.chessId, plan.chessId, 'Plan record mismatch');
  const selected = record.skills.find((skill) => skill.index === plan.skillIndex);
  assert.ok(selected && selected.skillId === plan.skillId && selected.skillType === 'MANUAL', 'Source skill does not match plan');
  const body = strippedBody(record.chessId, record);
  body.skill = structuredClone(selected);
  body.skills = [{ ...structuredClone(selected), isDefault: true }];
  const data = isolatedSource(engine, { [record.chessId]: body });
  const battle = new engine.Battle({
    data, content: 'none', seed: SEED, kind: 'normal', modeId: '__trigger_state_probe__', round: 0,
    fieldId: '__trigger_state_probe__', rect: { r0: 0, r1: 18, c0: 0, c1: 20 },
    stage: { id: '__synthetic_trigger_state__', rows: Array(19).fill('r'.repeat(21)), devices: [] },
    players: [{ playerId: 'probe', coords: 'field', units: [{ uid: 1, chessId: record.chessId,
      row: 10, col: 5, dir: 'RIGHT' }], bonds: {}, playerEffects: [], bandId: null }],
    spawns: [], routes: [], enemyOverrides: {}, sharedBoss: null, devices: false,
    flags: { dpInit: 999, dpPerSec: 0, dpMax: 999, layerGainsEnabled: false, startOpCooldown: 0 },
    timeLimit: 30, autoFinish: false, recordEvents: true, quiet: true,
    logger: { log() {}, warn() {}, error() {} },
  });
  assert.equal(battle.errorCount, 0, `Body construction error: ${encode(battle.errors)}`);
  assert.equal(battle.allyUnits.length, 1, 'Expected exactly one fixture operator');
  const unit = battle.allyUnits[0];
  const Runtime = createAct3SkillRuntimeClass(engine.SkillRuntime, engine);
  let starts = 0;
  unit.skill = new Runtime(battle, unit, unit.def.skill,
    { kind: 'duration', duration: 0.25, probeOnly: true, onStart() { starts++; }, ...spec },
    unit.def.skill.bb, plan, { policy, factsProvider });
  battle.start();
  assert.equal(battle.errorCount, 0, `Deployment error: ${encode(battle.errors)}`);
  assert.ok(unit.alive && unit.deployed, 'Fixture body did not deploy');
  assert.ok(Number.isFinite(unit.skill.spCost) && unit.skill.spCost > 0, 'Fixture requires a positive source SP cost');
  return { battle, unit, skill: unit.skill, starts: () => starts };
}

export function runScriptedFixture(engine, record, plan, policy) {
  let spatialPositive = true;
  const fixture = createFixture(engine, record, plan, { policy,
    factsProvider: ({ unit, event }) => ({ inSkill: !!unit.skill.active, tookDamage: event === 'damaged',
      ...Object.fromEntries(FACT_KEYS.map((key) => [key, spatialPositive])) }) });
  const { battle, unit, skill } = fixture;
  const trace = [];
  const check = (label, event = 'tick', dt = 0) => {
    if (event === 'damaged') skill.onDamaged(); else skill.tick(dt);
    assert.equal(battle.errorCount, 0, `Skill-state probe error: ${encode(battle.errors)}`);
    assert.ok(Number.isFinite(skill.sp) && Number.isFinite(skill.charges), 'Non-finite SP state');
    assert.equal(skill.rule, 'NEVER', 'Old auto-trigger path must stay disabled');
    trace.push({ label, event, time: battle.time, sp: skill.sp, charges: skill.charges,
      active: skill.active, activations: skill.activations, decision: structuredClone(skill.act3LastDecision) });
  };
  skill.setSpTotal(0);
  check('sp-not-ready');
  assert.equal(skill.act3LastDecision.reason, 'sp-not-ready');
  skill.setSpTotal(skill.spCost);
  battle.addBuff(unit, { key: '__probe_silence__', flags: { silence: true } });
  check('silenced');
  assert.equal(skill.act3LastDecision.reason, 'silenced');
  battle.removeBuff(unit, '__probe_silence__');
  const damageOnly = plan.conditions.every((condition) => condition === 'ON_TAKE_DAMAGE');
  check('first-positive', damageOnly ? 'damaged' : 'tick');
  assert.equal(skill.activations, 1, 'Positive synthetic conditions must cast once');
  skill.addCharge(1); // explicit synthetic SP/charge gift isolates the active gate
  check('active-no-repeat');
  assert.equal(skill.activations, 1);
  assert.equal(skill.act3LastDecision.reason, 'skill-active');
  battle.time = 0.5;
  check('duration-ended-cooldown', 'tick', 0.5);
  assert.equal(skill.active, false);
  assert.equal(skill.act3LastDecision.reason, 'operation-cooldown');
  spatialPositive = false;
  battle.time = 1;
  check('damage-during-cooldown', 'damaged');
  assert.equal(skill.activations, 1);
  assert.equal(skill.act3LastDecision.reason, 'operation-cooldown');
  battle.time = 3.1;
  check('cooldown-expired-no-fresh-damage');
  const always = plan.conditions.includes('ALWAYS');
  assert.equal(skill.activations, always ? 2 : 1,
    'A previous damage event must not remain latched after cooldown');
  spatialPositive = true;
  check('fresh-positive-after-cooldown', damageOnly ? 'damaged' : 'tick');
  assert.equal(skill.activations, 2, 'Fresh positive conditions must cast after cooldown');
  assert.equal(fixture.starts(), 2);
  assert.equal(skill.act3Casts, 2);
  assert.equal(skill.act3Checks, trace.length);
  assert.equal(battle.tickCount, 0, 'Scripted state checks must not be reported as battle frames');
  assert.equal(battle.data.getChess('__act3_probe_missing__'), null);
  return { digest: hash({ trace, events: battle.drainEvents(), base: unit.base }),
    runtimeChecks: trace.length, casts: skill.act3Casts,
    eventLatchCheckApplicable: plan.conditions.includes('ON_TAKE_DAMAGE') && !always };
}

export function probeTriggerPlans(engine, rosters, bundle, { policy } = {}) {
  const counts = validatePlanBundle(bundle, policy);
  assert.ok(Array.isArray(rosters) && rosters.length > 0 && rosters.length <= 6);
  const before = hash({ rosters, bundle });
  const evidence = [];
  const restore = trapGlobalSource(engine);
  let runtimeChecks = 0;
  try {
    for (let rank = 0; rank < rosters.length; rank++) {
      const roster = rosters[rank];
      validateRoster(roster, rank);
      for (const key of Object.keys(bundle.plans).sort()) {
        const plan = bundle.plans[key];
        if (plan.status !== 'experimental-supported') continue;
        const record = roster.chess[plan.chessId];
        assert.ok(record && !record.isDiy, `Missing supported-plan body ${key} at rank ${rank}`);
        const first = runScriptedFixture(engine, record, plan, policy);
        const second = runScriptedFixture(engine, record, plan, policy);
        assert.equal(first.digest, second.digest, `Non-deterministic scripted fixture ${key} rank ${rank}`);
        runtimeChecks += first.runtimeChecks + second.runtimeChecks;
        evidence.push({ planKey: key, potentialRank: rank, ...first });
      }
    }
  } finally { restore(); }
  assert.equal(hash({ rosters, bundle }), before, 'Trigger-state fixture mutated its source inputs');
  return { schema: 'doctoratenext.act3-trigger-probe.v1', status: 'passed', activity: 'act3autochess', version: 'V3_1',
    scope: 'scripted-controller-state-fixture', policy, syntheticFacts: true, actualSkillEffectsExecuted: false,
    nativeParityVerified: false, trainingAllowed: false, targetEnvironmentReady: false,
    supportedManualPlans: counts.supported, blockedManualPlans: counts.blocked,
    nativeAutoOrPassivePlans: counts.native, probedSkillRanks: evidence.length, completedRuns: evidence.length * 2,
    runtimeChecks, errors: 0, repeatsPerSkillRank: 2, potentialRanks: rosters.map((roster) => roster.potentialRank),
    eventLatchCheckSkillRanks: evidence.filter((row) => row.eventLatchCheckApplicable).length,
    casts: evidence.reduce((sum, row) => sum + row.casts * 2, 0),
    assumptions: ['Guard AND positive-predicate OR is an experimental policy, not recovered client semantics',
      'Facts and clock/SP/charge gifts are scripted test inputs; spatial predicates are not tested here',
      'Pinned upstream SkillRuntime SP, duration and operation cooldown are retained without native parity',
      'Damage notifications are consumed immediately without persistence across cooldown',
      'Only a harmless duration spec is executed; actual source skill damage/healing/effects remain disabled'],
    isolation: { content: 'none', globalDataAccess: 'throws', fallback: 'explicit-null', rawEffectFallback: 'disabled',
      map: 'synthetic-flat-19x21', enemies: 0, spawns: 0, battleFrames: 0 },
    inputSha256: before, evidenceSha256: hash(evidence), evidence };
}

async function main(args) {
  if (args.length !== 4 || args.some((arg) => arg.startsWith('--'))) {
    throw new Error('usage: node probe_act3_triggers.mjs <request.json> <roster-directory> <plan-file> <new-output.json>');
  }
  const [requestPath, rosterDir, planFile, outputPath] = args;
  const request = JSON.parse(await readFile(requestPath, 'utf8'));
  assert.equal(request.schema, 'doctoratenext.act3-roster-request.v1');
  assert.equal(request.activity, 'act3autochess');
  assert.equal(request.version, 'V3_1');
  assert.equal(request.experimentalPolicy, EXPERIMENTAL_POLICY, 'Explicit experimental policy request is required');
  const engine = await loadTriggerEngine(request.gameRoot);
  const bundle = JSON.parse(await readFile(planFile, 'utf8'));
  const rosters = await Promise.all(Array.from({ length: 6 }, (_, rank) =>
    readFile(join(rosterDir, `chess-pot${rank}.json`), 'utf8').then(JSON.parse)));
  const report = probeTriggerPlans(engine, rosters, bundle, { policy: request.experimentalPolicy });
  await writeFile(outputPath, encode(report), { flag: 'wx' });
  console.log(JSON.stringify({ status: report.status, probedSkillRanks: report.probedSkillRanks,
    completedRuns: report.completedRuns, runtimeChecks: report.runtimeChecks, output: resolve(outputPath),
    targetEnvironmentReady: false, trainingAllowed: false, nativeParityVerified: false }));
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try { await main(process.argv.slice(2)); }
  catch (error) { console.error(error.stack || error.message); process.exitCode = 1; }
}
