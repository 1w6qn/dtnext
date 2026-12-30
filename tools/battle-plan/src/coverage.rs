//! 资源登记、模型可用性和同版样本证据相互独立。一个样本只说明本次输入的比对结果。

mod catalog;
mod evidence;
mod levels;
pub use evidence::MATRIX_HELP;

use crate::{
    Catalog, MODEL, Stage,
    context::Condition,
    roster::{Effect, Operator, Skill},
};
use anyhow::{Context, Result, ensure};
use dtnext_data::{Record, record::JsonFormat, resources::sha256};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const FORMAT: &str = "dtnext-coverage-v1";
type Keys = BTreeSet<String>;
type Objects = BTreeMap<String, Object>;

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum State {
    #[default]
    Registered,
    StoryOnly,
    Missing,
    Unmapped,
    Unsupported,
    Partial,
    Trial,
}

#[derive(Default, Serialize, Deserialize)]
struct Object {
    hash: Option<String>,
    state: State,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    presets: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Keys::is_empty")]
    dependencies: Keys,
    #[serde(default, skip_serializing_if = "Keys::is_empty")]
    mechanisms: Keys,
    #[serde(default, skip_serializing_if = "Keys::is_empty")]
    gaps: Keys,
    #[serde(default, skip_serializing_if = "Keys::is_empty")]
    assumptions: Keys,
}

impl Object {
    fn hashed(hash: &str) -> Self {
        Self {
            hash: Some(hash.to_owned()),
            ..Self::default()
        }
    }

    fn missing(reason: &str) -> Self {
        Self {
            state: State::Missing,
            gaps: Keys::from([reason.into()]),
            ..Self::default()
        }
    }

    fn record(row: Record<'_>) -> Result<Self> {
        match JsonFormat::Strict.record(row) {
            Some(value) => Ok(Self::hashed(&digest(&value)?)),
            None => Ok(Self::missing("incomplete_record")),
        }
    }

    fn gap(&mut self, reason: impl Into<String>) {
        self.gaps.insert(reason.into());
        if matches!(self.state, State::Registered | State::Trial) {
            self.state = State::Partial;
        }
    }

    fn link(&mut self, kind: &str, id: &str) {
        if !id.is_empty() {
            self.dependencies.insert(format!("{kind}:{id}"));
        }
    }

    fn tag(&mut self, kind: &str, id: &str) {
        if !id.is_empty() {
            self.mechanisms.insert(format!("{kind}:{id}"));
        }
    }

    fn operator_effects(&mut self, op: &Operator) {
        let deploy = op.traits.deploy;
        let tr = op.traits.specialty;
        if op.traits.necrosis_ratio > 0. || deploy.element_aura.is_some() {
            self.link("table", "ep_breakbuff_table");
            self.mechanisms
                .extend(["necrosis", "necrosis_burst"].map(String::from));
        }
        if op.traits.extra_arts.is_some_and(|e| e.element_scale > 0.) {
            self.mechanisms.insert("element_damage".into());
        }
        if let Some(stats) = &op.traits.shadow {
            self.link("token", &stats.id);
            self.link("skill", &stats.skill_id);
            self.mechanisms
                .extend(["summon", "skill:shadow", "camouflage", "sluggish"].map(String::from));
        }
        if op.traits.afterimage.is_some() {
            self.mechanisms
                .extend(["afterimage", "afterimage_detonation", "stun"].map(String::from));
        }
        if matches!(
            op.skill,
            Some(Skill::Window {
                execute_scale: Some(_),
                ..
            })
        ) {
            self.mechanisms
                .extend(["skill:execute", "execute_transfer"].map(String::from));
        }
        let mut regen = op.traits.regen_ratio > 0.;
        let mut physical = op.traits.physical_dodge > 0.;
        let mut arts = op.traits.arts_dodge > 0.;
        let mut slow = op.traits.sluggish > 0;
        match op.skill {
            Some(Skill::Window {
                all_targets,
                sluggish,
                physical_dodge,
                arts_dodge,
                dp_per_attack,
                camouflage,
                ..
            }) => {
                physical |= physical_dodge > 0.;
                arts |= arts_dodge > 0.;
                slow |= sluggish > 0;
                if all_targets {
                    self.mechanisms.insert("all_targets".into());
                }
                if camouflage {
                    self.mechanisms.insert("camouflage".into());
                }
                if dp_per_attack != 0 {
                    self.mechanisms.insert("skill:attack_dp".into());
                }
            }
            Some(Skill::Strike {
                stun,
                sluggish,
                time_charge,
                dp,
                ..
            }) => {
                slow |= sluggish > 0;
                if stun > 0 {
                    self.mechanisms.insert("stun".into());
                }
                if dp != 0 {
                    self.mechanisms.insert("skill:attack_dp".into());
                }
                if time_charge {
                    self.mechanisms.insert("skill:time_charge".into());
                }
            }
            _ => {}
        }
        if let Some(Skill::Toggle {
            regen_ratio,
            physical_dodge,
            ..
        }) = &op.skill
        {
            regen |= *regen_ratio > 0.;
            physical |= *physical_dodge > 0.;
        }
        for (present, name) in [
            (deploy.heal > 0, "deployment_heal"),
            (deploy.melee.is_some(), "deployment_melee_buff"),
            (deploy.blast.is_some(), "deployment_blast"),
            (deploy.air_aura.is_some(), "deployment_air_aura"),
            (deploy.element_aura.is_some(), "deployment_element_aura"),
            (
                deploy.fragile.is_some() || deploy.air_arts_fragile > 0.,
                "fragile_aura",
            ),
            (deploy.arts_fragile.is_some(), "arts_fragile"),
            (deploy.minimum_damage > 0., "minimum_damage"),
            (deploy.idle_hp > 0. || deploy.idle_regen > 0., "idle_buff"),
            (
                [deploy.free, deploy.blocking]
                    .iter()
                    .any(|b| b.speed != 0. || b.attack != 0. || b.defense != 0.),
                "blocked_passive",
            ),
            (tr.liberation.is_some(), "liberator_ramp"),
            (tr.storage.is_some(), "stored_energy"),
            (
                tr.chain.is_some() && op.effect == Effect::Heal,
                "chain_heal",
            ),
            (
                tr.chain.is_some() && op.effect != Effect::Heal,
                "chain_damage",
            ),
            (tr.arts_heal_ratio > 0., "heal_from_damage"),
            (tr.shelter.is_some(), "phalanx_shelter"),
            (tr.fortress_melee, "fortress_melee"),
            (tr.fortress_melee, "fortress_ranged"),
            (op.traits.strike_proc.is_some(), "attack_proc"),
            (op.traits.last_stand.is_some(), "last_stand"),
            (op.traits.health_aura.is_some(), "health_aura"),
            (op.traits.healing_over_time.is_some(), "healing_over_time"),
            (op.traits.training.is_some(), "training"),
            (op.traits.extra_arts.is_some(), "extra_arts_proc"),
            (op.traits.arts_debuff.is_some(), "arts_debuff"),
            (physical, "physical_dodge"),
            (arts, "arts_dodge"),
            (slow, "sluggish"),
            (op.traits.speed_above_half != 0., "speed_above_half"),
            (op.traits.near_damage.is_some(), "near_damage"),
            (
                op.traits.defense_penetration > 0,
                "fixed_defense_penetration",
            ),
            (op.traits.upkeep.is_some(), "upkeep"),
            (op.traits.geek_loss.is_some(), "geek_loss"),
            (op.traits.hunter.is_some(), "hunter_shot"),
            (op.traits.hunter.is_some(), "hunter_reload"),
            (op.traits.deploy_buff.is_some(), "deploy_aura"),
            (op.traits.air_damage != 1., "air_damage"),
            (op.traits.blocked_damage != 1., "blocked_damage"),
            (op.traits.primary_damage != 1., "primary_damage"),
            (op.traits.aftershock > 0., "aftershock"),
            (
                matches!(
                    op.skill,
                    Some(Skill::Window {
                        automatic: true,
                        ..
                    })
                ),
                "skill:automatic",
            ),
            (
                matches!(op.skill, Some(Skill::Window { ammo: Some(_), .. })),
                "skill:ammo",
            ),
            (
                matches!(op.skill, Some(Skill::Window { can_stop: true, .. })),
                "skill:cancel",
            ),
            (regen, "operator_regeneration"),
        ] {
            if present {
                self.mechanisms.insert(name.into());
            }
        }
    }
}

fn digest(value: &impl Serialize) -> Result<String> {
    Ok(sha256(&serde_json::to_vec(value)?))
}

fn skill_kind(skill: &Skill) -> &'static str {
    match skill {
        Skill::SelfHeal { .. } => "skill:self_heal",
        Skill::Toggle { .. } => "skill:toggle",
        Skill::Window { .. } => "skill:window",
        Skill::Strike { .. } => "skill:strike",
    }
}

fn condition_key(condition: &Condition) -> String {
    format!("condition:{}:{}", condition.source, condition.id)
}

fn environment(item: &mut Object, s: &Stage) {
    for site in &s.rules.predefined_devices {
        if let Some(kind) = site.mechanism() {
            item.tag("device", kind);
            item.link("token", &site.id);
            if let Some(skill) = &site.skill {
                item.link("skill", skill);
            }
        }
    }
    let env = &s.rules.environment;
    for (enabled, key) in [
        (env.deployment_loss.is_some(), "deploy_damage"),
        (env.periodic.is_some(), "periodic_damage"),
        (env.death_blast.is_some(), "legion_aoe_damage_on_dead"),
        (env.danger.is_some(), "legion_mode_enemy_boost"),
    ] {
        if enabled {
            item.tag("environment", key);
        }
    }
}

/// 返回该局可能涉及的机制，实际触发情况由逐帧记录提供。
pub(crate) fn dependencies(s: &Stage, operators: &Keys) -> (Vec<String>, Vec<String>) {
    let mut scope = Object::default();
    scope.link("stage", &s.identity.stage);
    scope.link("level", &s.identity.asset);
    scope
        .mechanisms
        .extend(["clock", "dp", "spawn", "movement"].map(String::from));
    if !s.draws.is_empty() {
        scope.mechanisms.insert("random_spawn_group".into());
    }
    environment(&mut scope, s);
    for enemy in &s.enemies {
        scope.link("enemy", &enemy.id);
        if enemy.motion.is_some()
            && let Some(id) = &enemy.prefab
        {
            scope.link("enemy_motion", id);
        }
    }
    for wall in s.rules.roadblocks.values() {
        scope.link("token", &wall.id);
        scope.link("skill", "sktok_roadblock");
    }
    for id in operators {
        scope.link("operator", id);
        if s.operator_index(id)
            .is_some_and(|i| s.timings[i].attack.is_some())
        {
            scope.link("motion", id);
        }
        for op in s.operator_instances(id) {
            scope.operator_effects(op);
            scope.tag("archetype", &op.kind);
            scope.mechanisms.insert(
                if op.traits.bard.is_some() {
                    "bard"
                } else if op.effect == Effect::Heal {
                    "heal"
                } else {
                    "attack"
                }
                .into(),
            );
            if op.block > 0 {
                scope.mechanisms.insert("blocking".into());
            }
            if let Some(module) = &op.member.module {
                scope.link("module", &module.id);
            }
            if let Some(id) = &op.skill_id {
                scope.link("skill", id);
            }
            if let Some(skill) = &op.skill {
                scope.mechanisms.insert(skill_kind(skill).into());
            }
            if op.income.is_some() {
                scope.mechanisms.insert("skill:income".into());
            }
        }
    }
    for condition in &s.identity.context.conditions {
        scope.dependencies.insert(condition_key(condition));
        for rune in &condition.runes {
            scope.tag("rune", &rune.key);
        }
    }
    (
        scope.dependencies.into_iter().collect(),
        scope.mechanisms.into_iter().collect(),
    )
}

#[derive(Serialize, Deserialize)]
struct Baseline {
    format: String,
    model: String,
    spawn_clock: crate::SpawnClock,
    finish_clock: crate::FinishClock,
    release: String,
    package: String,
    version: String,
    client_version: Option<String>,
    #[serde(default)]
    schema_hash: Option<String>,
    objects: Objects,
    samples: BTreeMap<String, evidence::Sample>,
}

#[derive(Default, Serialize)]
struct Mechanism {
    registered_objects: usize,
    source_hash: Option<String>,
    #[serde(skip_serializing_if = "Keys::is_empty")]
    matched_inputs: Keys,
    #[serde(skip_serializing_if = "Keys::is_empty")]
    different_inputs: Keys,
    #[serde(skip_serializing_if = "Keys::is_empty")]
    insufficient_inputs: Keys,
}

fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let data = crate::read_file(path, 512 * 1024 * 1024)?;
    serde_json::from_slice(data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&data))
        .with_context(|| format!("读取覆盖依赖文件 {}", path.display()))
}

pub fn inventory(c: &Catalog, previous: Option<&Path>, evidence: &[PathBuf]) -> Result<Value> {
    inventory_with_matrix(c, previous, evidence, None)
}

pub fn inventory_with_matrix(
    c: &Catalog,
    previous: Option<&Path>,
    evidence: &[PathBuf],
    matrix: Option<&Path>,
) -> Result<Value> {
    let mut objects = Objects::new();
    let schema_hash = catalog::collect(c, &mut objects)?;
    for (id, reason) in &c.motions.skipped {
        objects.insert(format!("motion:{id}"), Object::missing(reason));
    }
    for (id, binding) in &c.motions.profiles {
        let mut item = Object::hashed(&digest(binding)?);
        item.state = State::Trial;
        item.tag("attack", "windup");
        if binding.profile.projectile_required && binding.profile.projectile_speed.is_none() {
            item.gap("projectile_speed_unknown");
        }
        if binding.profile.opener.is_some() {
            item.tag("attack", "opener");
            item.assumptions
                .insert("opener_to_attack_transition_and_reset_unverified".into());
        }
        if binding.profile.returning.is_some() {
            item.mechanisms.insert("loop_projectile_return".into());
            item.assumptions
                .insert("loop_projectile_return_phase_and_lost_target_unverified".into());
        }
        if binding.profile.projectile_arc.is_some()
            || binding.profile.skill_projectile_arc.is_some()
        {
            item.tag("attack", "paracurve");
            item.assumptions
                .insert("parabola_duration_and_tracking_unverified".into());
        }
        if binding.profile.projectile_speed.is_some() {
            item.tag("attack", "projectile");
        }
        item.assumptions
            .insert("runtime_animation_scale_unverified".into());
        objects.insert(format!("motion:{id}"), item);
    }
    for id in c.motions.profiles.keys().chain(c.motions.skipped.keys()) {
        if let Some(op) = objects.get_mut(&format!("operator:{id}")) {
            op.link("motion", id);
        }
    }
    for (id, reason) in &c.motions.enemy_gaps {
        objects.insert(format!("enemy_motion:{id}"), Object::missing(reason));
    }
    for (id, binding) in &c.motions.enemies {
        let mut item = Object::hashed(&digest(binding)?);
        item.state = State::Trial;
        if binding.melee.is_some() || binding.ranged.is_some() {
            item.tag("enemy_attack", "windup");
        } else {
            let reason = c
                .motions
                .enemy_gaps
                .get(id)
                .map(String::as_str)
                .unwrap_or("missing_attack_binding");
            item.gap(&format!("missing_attack_binding:{reason}"));
        }
        if binding.bomb.is_some() {
            item.mechanisms.insert("enemy_bomb_run".into());
        }
        if binding.hitbox.is_some() {
            item.tag("targeting", "circle");
        } else {
            item.gap("unbound_enemy_hitbox");
        }
        if binding.start.is_some() {
            item.tag("enemy_attack", "entry");
        }
        if binding.delay_to_born.is_some_and(|n| n > 0.) {
            item.tag("spawn", "reservation");
        }
        for atk in [binding.ranged, binding.melee].into_iter().flatten() {
            if atk.projectile_required {
                item.tag("enemy_attack", "projectile");
                if atk.projectile_arc.is_some() {
                    item.tag("attack", "paracurve");
                    item.assumptions
                        .insert("parabola_duration_and_tracking_unverified".into());
                }
                if atk.projectile_speed.is_none() {
                    item.gap("projectile_speed_unknown");
                }
            }
        }
        item.assumptions
            .insert("enemy_aim_and_motion_scale_unverified".into());
        objects.insert(format!("enemy_motion:{id}"), item);
    }
    let skill_sampling = catalog::skill_samples(c, &mut objects)?;
    let mut report = Baseline {
        format: FORMAT.into(),
        model: MODEL.into(),
        spawn_clock: c.spawn_clock,
        finish_clock: c.finish_clock,
        release: c.release.clone(),
        package: c.package_hash().to_owned(),
        version: c.version.clone(),
        client_version: c.client_version.clone(),
        schema_hash: Some(schema_hash),
        objects,
        samples: BTreeMap::new(),
    };
    for file in evidence {
        let (id, sample) = evidence::read(&report, file)
            .with_context(|| format!("校验样本 {}", file.display()))?;
        report.samples.insert(id, sample);
    }

    let mut counts = BTreeMap::<&str, BTreeMap<State, usize>>::new();
    let mut mechanisms = BTreeMap::<String, Mechanism>::new();
    let mut sources = BTreeMap::<&str, Vec<(&str, Option<&str>)>>::new();
    for (key, object) in &report.objects {
        let (kind, _) = key.split_once(':').context("内容标识缺少类别")?;
        *counts
            .entry(kind)
            .or_default()
            .entry(object.state)
            .or_default() += 1;
        for name in &object.mechanisms {
            sources
                .entry(name)
                .or_default()
                .push((key, object.hash.as_deref()));
        }
    }
    for (name, sources) in sources {
        let mechanism = mechanisms.entry(name.to_owned()).or_default();
        mechanism.registered_objects = sources.len();
        if sources.iter().all(|(_, hash)| hash.is_some()) {
            mechanism.source_hash = Some(digest(&sources)?);
        }
    }
    let sample_counts = evidence::summarize(&report, &mut mechanisms);
    let acceptance = evidence::acceptance(&report, &mechanisms, matrix)?;
    let impact = if let Some(path) = previous {
        let prior: Baseline = load(path)?;
        ensure!(prior.format == FORMAT, "基线文件格式不支持");
        Some(evidence::impact(&prior, &report))
    } else {
        None
    };
    let mut value = serde_json::to_value(&report)?;
    value["scope"] = json!(
        "登记和可试算状态不代表通过。匹配只证明所列输入及有证据的机制，不能外推到其他输入或发布。"
    );
    value["counts"] = json!(counts);
    value["skill_sampling"] = skill_sampling;
    value["sample_counts"] = json!(sample_counts);
    value["mechanisms"] = json!(mechanisms);
    value["resources"] = json!(c.inventory);
    value["acceptance"] = acceptance;
    if let Some(impact) = impact {
        value["impact"] = impact;
    }
    Ok(value)
}
