use super::{Fields, Projectiles, Scene, hunter};
use crate::roster::blackboard;
use dtnext_data::{List, Package};
use std::collections::{BTreeMap, BTreeSet};

impl Projectiles {
    pub(crate) fn bind_skills(&mut self, pkg: &Package, bytes: &[u8]) {
        let Ok(bundle) = dtnext_unityfs::open(bytes) else {
            return;
        };
        let Ok(file) = bundle.serialized_file() else {
            return;
        };
        let Some(scene) = Scene::parse(
            file,
            &[
                "m_Component",
                "_attackBlackboardModeIndex",
                "_projectileKey",
                "_passiveBuffs",
                "_waitForAttackEvent",
                "_triggerValidType",
                "_startEvent",
            ],
        ) else {
            return;
        };
        let Some(assets) = Scene::assets(file) else {
            return;
        };
        let mut roots = BTreeMap::new();
        for (path, root) in assets {
            if let Some(key) = path
                .strip_prefix("dyn/battle/prefabs/[uc]skills/")
                .and_then(|p| p.strip_suffix(".prefab"))
            {
                roots
                    .entry(key)
                    .and_modify(|r| *r = None)
                    .or_insert((scene.name(root) == Some(key)).then_some(root));
            }
        }
        let Some(ids) = pkg.keys("character_table", "Characters") else {
            return;
        };
        for id in ids {
            let Some(row) = pkg.character_or_patch(&id) else {
                continue;
            };
            for (index, slot) in row.record_positions("Skills") {
                if index >= 3
                    || slot.nonempty_str("OverridePrefabKey").is_some()
                    || slot.nonempty_str("OverrideTokenKey").is_some()
                {
                    continue;
                }
                let Some(levels) = slot
                    .nonempty_str("SkillId")
                    .and_then(|key| pkg.skill(key))
                    .and_then(|skill| skill.list("Levels"))
                else {
                    continue;
                };
                // 同一技能所有等级必须使用同一预置，不能拿图标或带等级后缀的 SkillId 猜资源名。
                let Some(key) = levels
                    .table(0)
                    .and_then(|r| r.nonempty_str("PrefabId"))
                    .filter(|&key| {
                        (0..levels.len()).all(|i| {
                            levels.table(i).and_then(|r| r.nonempty_str("PrefabId")) == Some(key)
                        })
                    })
                else {
                    continue;
                };
                let Some(&Some(root)) = roots.get(key) else {
                    continue;
                };
                let Some(mode) = scene.root_component(root, "_attackBlackboardModeIndex") else {
                    continue;
                };
                if row.str("SubProfessionId") == Some("loopshooter") {
                    self.bind_returning_slot(
                        &id,
                        index + 1,
                        mode,
                        scene.root_component(root, "_projectileKey"),
                    );
                } else if row.str("SubProfessionId") == Some("mechanizedrifleman")
                    && let Some(action) = scene.root_component(root, "_waitForAttackEvent")
                    && let Some(stance) = rifle_mode(mode, action)
                {
                    self.rifle_modes
                        .entry(id.clone())
                        .or_default()
                        .insert(index + 1, stance);
                } else if let Some(effect) = scene.root_component(root, "_passiveBuffs")
                    && plain_stats(mode, effect, levels).is_some()
                    && scene.isolated_pair(root)
                {
                    *self.ordinary_slots.entry(id.clone()).or_default() |= 1 << index;
                } else if row.str("SubProfessionId") == Some("hunter")
                    && let Some(skill) = hunter::skill(self, &scene, root, mode)
                {
                    self.hunter_skills
                        .entry(id.clone())
                        .and_modify(|v| *v = None)
                        .or_insert(Some((index + 1, skill)));
                }
            }
        }
    }
}

fn rifle_mode(mode: &Fields<'_>, action: &Fields<'_>) -> Option<usize> {
    // 两个模板都会按 mode 切换，前者还会先回收场上的射击机关。
    let index = i32::from_le_bytes(mode.field("_attackBlackboardModeIndex")?.try_into().ok()?);
    (index > 0
        && mode.field("_playSkillBeginAnim") == Some(&[1])
        && mode.text("_beginAnim") == Some("Skill_Begin")
        && mode.text("_beginAnimDown") == Some("")
        && mode.field("_defaultModeIndex") == Some(&(-1_i32).to_le_bytes())
        && action.text("key") == Some("mode")
        && action.number("value") == Some(index as f32)
        && matches!(
            action.text("templateKey")?,
            "roland_s1[switch_m1]" | "switch_mode_restart_fsm"
        ))
    .then_some(index as usize)
}

// 只证明技能沿用普通攻击。实际属性、持续时间和开启条件仍由所选技能等级解析。
fn plain_stats(mode: &Fields<'_>, effect: &Fields<'_>, levels: List<'_>) -> Option<()> {
    if [
        "_maxTriggerTime",
        "_defaultModeIndex",
        "_attackBlackboardModeIndex",
        "_rangeIdModeIndex",
    ]
    .iter()
    .any(|k| mode.field(k) != Some(&(-1_i32).to_le_bytes()))
        || [
            "_extraAttackBlackboardModeIndices",
            "_extraRangeIdModeIndices",
            "_extraAbilities",
        ]
        .iter()
        .any(|k| mode.field(k) != Some(&[0; 4]))
        || mode.field("_playSkillBeginAnim") != Some(&[0])
        || mode.field("_switchToState").is_some_and(|v| v != [0])
        || mode.field("_showSpAsBulletMode") != Some(&[0])
        || mode.field("_modeIndex").is_some()
        || mode.field("_fetchFromMainAttack").is_some()
        || effect.reference("_selector") != Some(0)
        || effect.field("_passiveBuffs") != Some(&[0; 4])
        || effect.field("_waitForCasting") != Some(&[0])
        || effect.number("_preDelay") != Some(0.)
        || effect.field("_buffs")?.get(..4)? != 1_i32.to_le_bytes()
        || effect.text("templateKey") != Some("empty")
        || effect.field("loadFromDB") != Some(&[0])
        || effect.field("lifeTimeType") != Some(&[1])
        || effect.field("maxStackCnt") != Some(&1_i32.to_le_bytes())
        || effect.number("triggerInterval") != Some(-1.)
        || [
            "abnormalFlags",
            "abnormalImmunes",
            "abnormalAntis",
            "abnormalCombos",
            "abnormalComboImmunes",
            "blackboard",
        ]
        .iter()
        .any(|k| effect.field(k) != Some(&[0; 4]))
    {
        return None;
    }
    let types = effect.values("attributeType");
    let uniform = |name: &str, expected: &[u8]| {
        let values = effect.values(name);
        values.len() == types.len() && values.iter().all(|&v| v == expected)
    };
    let formulas = effect.values("formulaItem");
    if types.is_empty()
        || types.len() != formulas.len()
        || !uniform("loadFromBlackboard", &[1])
        || !uniform("fetchBaseValueFromSourceEntity", &[0])
        || !uniform("value", &[0; 4])
    {
        return None;
    }
    let mut keys = BTreeSet::new();
    for (&attr, &formula) in types.iter().zip(formulas) {
        let key = match (
            i32::from_le_bytes(attr.try_into().ok()?),
            i32::from_le_bytes(formula.try_into().ok()?),
        ) {
            (1, 1) => "atk",
            (2, 1) => "def",
            (7, 0) => "attack_speed",
            _ => return None,
        };
        if !keys.insert(key) {
            return None;
        }
    }
    for level in levels.records() {
        let data = blackboard(level)?;
        if data.len() != keys.len()
            || !data.keys().all(|key| keys.contains(key))
            || level.nonempty_str("RangeId").is_some()
            || level.i64("DurationType") != Some(0)
            || !level.f32("Duration").is_some_and(|v| v > 0.)
        {
            return None;
        }
    }
    Some(())
}
