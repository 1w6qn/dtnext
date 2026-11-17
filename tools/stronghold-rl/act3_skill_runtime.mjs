// Experimental trigger execution seam. No act3/native-parity claim is made here.
// [ASSUMED] Restrictions AND (positive predicates OR); selector order is compiled
// separately. Default lists and special client state machines remain unsupported.
// [ASSUMED] Damage is consumed at the existing engine's onDamaged notification,
// after its hurt-SP gain, without latching an event across an operation cooldown.
export const EXPERIMENTAL_POLICY = 'experimental-guarded-any';
export const SUPPORTED_CONDITIONS = Object.freeze(['ALWAYS', 'ON_TAKE_DAMAGE',
  'ATTACK_RANGE_ENEMY', 'SKILL_RANGE_ENEMY', 'CUSTOM_RANGE_ENEMY',
  'ATTACK_RANGE_ALLY', 'SKILL_RANGE_ALLY', 'GLOBAL_RANGE_ENEMY']);
const CONDITION_FACTS = Object.freeze({ ON_TAKE_DAMAGE: 'tookDamage',
  ATTACK_RANGE_ENEMY: 'attackRangeEnemy', SKILL_RANGE_ENEMY: 'skillRangeEnemy',
  CUSTOM_RANGE_ENEMY: 'customRangeEnemy', ATTACK_RANGE_ALLY: 'attackRangeAlly',
  SKILL_RANGE_ALLY: 'skillRangeAlly', GLOBAL_RANGE_ENEMY: 'globalRangeEnemy' });

function requireValue(condition, message) {
  if (!condition) throw new Error(message);
}

export function validateExperimentalPlan(plan, policy) {
  requireValue(policy === EXPERIMENTAL_POLICY, 'An explicit experimental trigger policy is required');
  requireValue(plan?.policy === policy && plan.status === 'experimental-supported',
    'Trigger plan is blocked or is not an experimental supported plan');
  requireValue(plan.skillType === 'MANUAL', 'Native AUTO/PASSIVE skills must not be manually automated');
  requireValue(Array.isArray(plan.blockedReasons) && plan.blockedReasons.length === 0, 'Trigger plan has unresolved requirements');
  requireValue(Array.isArray(plan.conditions) && plan.conditions.length > 0, 'Trigger plan has no positive conditions');
  requireValue(Array.isArray(plan.guards), 'Trigger plan must declare guards');
  requireValue(plan.guards.every((guard) => guard === 'INVALID_IN_SKILL'), 'Unknown trigger guard');
  requireValue(new Set(plan.guards).size === plan.guards.length, 'Duplicate trigger guard');
  requireValue(plan.conditions.every((condition) => SUPPORTED_CONDITIONS.includes(condition)), 'Unsupported trigger condition');
  requireValue(new Set(plan.conditions).size === plan.conditions.length, 'Duplicate trigger condition');
  for (const key of ['chessId', 'charId', 'skillId']) requireValue(typeof plan[key] === 'string' && plan[key], `Missing plan ${key}`);
  requireValue(Number.isInteger(plan.skillIndex) && plan.skillIndex >= 0, 'Invalid plan skill index');
}

/** Evaluate supplied boolean facts only; absent facts never become false silently. */
export function evaluateTriggerPlan(plan, facts, { policy } = {}) {
  validateExperimentalPlan(plan, policy);
  requireValue(typeof facts?.inSkill === 'boolean', 'Missing boolean fact inSkill');
  const matches = [];
  for (const condition of plan.conditions) {
    if (condition === 'ALWAYS') matches.push(condition);
    else {
      const key = CONDITION_FACTS[condition];
      requireValue(typeof facts[key] === 'boolean', `Missing boolean fact ${key}`);
      if (facts[key]) matches.push(condition);
    }
  }
  const guardPassed = !plan.guards.includes('INVALID_IN_SKILL') || !facts.inSkill;
  return { eligible: guardPassed && matches.length > 0, matchedConditions: matches,
    guardPassed, policy, nativeParityVerified: false };
}

/**
 * Query the injected field only. Leaf filtering is an explicit experimental
 * model: enemy ranges use current pinned-engine filters, ally ranges need an
 * injured healable ally, and a null skill grid matches nothing. No old DEFAULT,
 * active-attack-range enlargement, global source, or implicit grid is used.
 */
export function gatherEngineTriggerFacts(battle, unit, plan, helpers, event = 'tick') {
  const facts = { inSkill: !!unit.skill.active, tookDamage: event === 'damaged' };
  const gridKeys = (grid) => grid == null ? []
    : helpers.absoluteRangeKeys(grid, unit.tileR, unit.tileC, unit.dir);
  if (battle.rangeChanged(unit)) battle._refreshRange(unit);
  const attack = unit.baseRangeKeys ?? [];
  const skill = gridKeys(plan.skillRangeGrid);
  const custom = gridKeys(plan.customRangeGrid);
  for (const condition of plan.conditions) {
    switch (condition) {
      case 'ALWAYS': case 'ON_TAKE_DAMAGE': break;
      case 'ATTACK_RANGE_ENEMY':
        facts.attackRangeEnemy = attack.length > 0 && battle.enemiesInKeys(attack, unit, unit.profile).length > 0;
        break;
      case 'SKILL_RANGE_ENEMY':
        facts.skillRangeEnemy = skill.length > 0 && battle.anyEnemyInKeys(skill, unit);
        break;
      case 'CUSTOM_RANGE_ENEMY':
        requireValue(Array.isArray(plan.customRangeGrid) && plan.customRangeGrid.length > 0,
          'Custom trigger range is missing; attack-range substitution is forbidden');
        facts.customRangeEnemy = battle.enemiesInKeys(custom, unit, { canHitFly: true }).length > 0;
        break;
      case 'ATTACK_RANGE_ALLY':
        facts.attackRangeAlly = attack.length > 0 && battle.injuredAlliesInKeys(attack, unit).length > 0;
        break;
      case 'SKILL_RANGE_ALLY':
        facts.skillRangeAlly = skill.length > 0 && battle.injuredAlliesInKeys(skill, unit).length > 0;
        break;
      case 'GLOBAL_RANGE_ENEMY':
        facts.globalRangeEnemy = battle.enemies.some((enemy) => helpers.canTargetEnemy(unit, enemy, { canHitFly: true }));
        break;
      default: throw new Error(`Unsupported trigger condition: ${condition}`);
    }
  }
  return facts;
}

/**
 * A probe-only subclass, leaving the pinned upstream engine files unchanged.
 * The base runtime still owns SP, charges, timed duration and operation cooldown.
 * Its old auto-trigger path is disabled; the controller checks all gates because
 * calling base.activate() directly does not check silence or operation cooldown.
 */
export function createAct3SkillRuntimeClass(BaseSkillRuntime, helpers) {
  return class Act3ExperimentalSkillRuntime extends BaseSkillRuntime {
    constructor(battle, unit, def, spec, bb, plan, { policy, factsProvider = null } = {}) {
      validateExperimentalPlan(plan, policy);
      requireValue(spec?.probeOnly === true, 'Act3 trigger runtime currently permits probe-only skill specs');
      requireValue(!spec.activateOnDeploy && !spec.attack && !spec.mods && !spec.flags && !spec.targeting,
        'Trigger probes cannot install deployment casts or executable combat effects');
      requireValue(def?.id === plan.skillId && def.skillType === 'MANUAL', 'Skill definition does not match the trigger plan');
      requireValue(unit.def?.charId === plan.charId && unit.defId === plan.chessId, 'Unit body does not match the trigger plan');
      requireValue(factsProvider === null || typeof factsProvider === 'function', 'Invalid experimental facts provider');
      super(battle, unit, def, { ...spec, trigger: 'NEVER' }, bb);
      this.act3Plan = structuredClone(plan);
      this.act3Policy = policy;
      this.act3FactsProvider = factsProvider;
      this.act3LastDecision = null;
      this.act3Checks = 0;
      this.act3Casts = 0;
    }

    _act3Check(event) {
      requireValue(Number.isFinite(this.battle.time), 'Non-finite experimental battle clock');
      requireValue(this.rule === 'NEVER', 'Old trigger path was re-enabled after act3 controller installation');
      const unit = this.unit;
      const deny = (reason) => (this.act3LastDecision = { eligible: false, cast: false, reason, event });
      this.act3Checks++;
      if (!unit.alive || !unit.deployed || unit.hidden || !unit.canAct) return deny('unit-cannot-act');
      if (unit.s.flags.silence) return deny('silenced');
      if (!this.ready) return deny('sp-not-ready');
      if (this.active && this.isTimed) return deny('skill-active');
      if (this.pending) return deny('pending-attack');
      if (this.opCooling) return deny('operation-cooldown');
      if (!this.isTimed && !this.spec.attack && this.battle.time < this.nextCastAt - 1e-9) return deny('cast-cadence');
      const facts = this.act3FactsProvider ? this.act3FactsProvider({ battle: this.battle, unit, plan: this.act3Plan, event })
        : gatherEngineTriggerFacts(this.battle, unit, this.act3Plan, helpers, event);
      const decision = evaluateTriggerPlan(this.act3Plan, facts, { policy: this.act3Policy });
      const cast = decision.eligible && this.activate(`act3-experiment:${decision.matchedConditions.join('|')}`);
      if (cast) this.act3Casts++;
      this.act3LastDecision = { ...decision, event, cast, reason: cast ? 'experimental-cast' : 'conditions-false' };
      return this.act3LastDecision;
    }

    tick(dt) {
      requireValue(Number.isFinite(dt) && dt >= 0, 'Invalid experimental skill time step');
      super.tick(dt);
      if (!this.noSkill && this.kind !== 'passive') this._act3Check('tick');
    }

    onDamaged() {
      super.onDamaged();
      if (!this.noSkill && this.kind !== 'passive') this._act3Check('damaged');
    }
  };
}
