use super::content::RogueTables;
use dtnext_data::List;
use dtnext_rules_core::{
    character::{
        initial_template_profile, CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE,
        GAME_DATA_CLASS, GAME_DATA_TABLE,
    },
    equipment::{char_equips, lookup, EquipInfo},
    prelude::*,
};

#[derive(Clone, Copy)]
pub(super) struct Member<'a> {
    pub id: &'a str,
    pub template: Option<&'a str>,
}

impl<'a> Member<'a> {
    pub(super) fn from_month(row: Record<'a>) -> Option<Self> {
        Some(Self {
            id: row.nonempty_str("TeamCharId")?,
            template: row.nonempty_str("TeamTmplId"),
        })
    }

    fn form(self) -> &'a str {
        self.template.unwrap_or(self.id)
    }
}

#[derive(Clone, Copy)]
struct UpgradeProfile {
    phase: i64,
    skill_level: i64,
    specialization: i64,
}

impl UpgradeProfile {
    fn load(pkg: &Package, theme: &str, promoted: bool) -> Option<Self> {
        let row = pkg
            .rogue_detail(theme)?
            .table("DetailConst")?
            .list("CharUpgradeTable")?
            .records()
            .find(|row| row.i64_or_zero("Key") == i64::from(promoted))?
            .table("Value")?;
        Some(Self {
            phase: row.i64_or_zero("EvolvePhase"),
            skill_level: row.i64("SkillLevel")?.max(1),
            specialization: row.i64_or_zero("SkillSpecializeLevel"),
        })
    }
}

fn selected_module<'a>(pkg: &'a Package, member: Member<'_>) -> Option<EquipInfo<'a>> {
    let entries = pkg.rogue_root()?.table("Constant")?;
    let id = entries
        .dict_record("PredefinedChars", member.form())?
        .nonempty_str("UniEquipId")?;
    let (equip, _) = lookup(pkg, id)?;
    (equip.char_id == member.id && equip.template_id == member.form()).then_some(equip)
}

fn unlocked(equip: &EquipInfo<'_>, phase: i64, level: i64) -> bool {
    phase >= equip.show_phase && (phase, level) >= (equip.unlock_phase, equip.unlock_level)
}

fn module_state(equip: &EquipInfo<'_>, phase: i64, level: i64) -> Value {
    json!({
        "hide": i64::from(phase < equip.show_phase),
        "locked": i64::from(!unlocked(equip, phase, level)),
        "level": if unlocked(equip, phase, level) && !equip.free_unlock() { 3 } else { 1 },
    })
}

/// Applies authored preset progression only to generated operators, never to an owned loadout.
pub(super) fn apply(
    pkg: &Package,
    theme: &str,
    character: &mut Value,
    member: Member<'_>,
    promoted: bool,
    list_modules: bool,
) -> Option<()> {
    let base = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, member.id)?;
    let active = if member.form() == member.id {
        base
    } else {
        pkg.record(CHAR_PATCH_TABLE, "PatchChars", member.form())?
    };
    let before_phase = character["evolvePhase"].i64_or_zero();
    let profile = UpgradeProfile::load(pkg, theme, promoted);
    let phase = profile.map_or(before_phase, |profile| {
        let cap = active
            .list("Phases")
            .map(|phases| phases.len().saturating_sub(1) as i64)
            .unwrap_or(before_phase);
        profile.phase.clamp(0, cap)
    });
    if phase != before_phase {
        let rarity = usize::try_from(dtnext_rules_core::character::character_rarity(&base)?).ok()?;
        let max_levels = pkg
            .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?
            .int_lists("MaxLevel")?;
        let level = *max_levels.get(rarity)?.get(phase as usize)?;
        character["evolvePhase"] = json!(phase);
        character["level"] = json!(level.max(1));
        character["exp"] = json!(0);
    }
    let level = character["level"].i64_or_zero().max(1);
    let selected = selected_module(pkg, member).filter(|equip| unlocked(equip, phase, level));
    let module_rows: Map<String, Value> = if list_modules && phase >= 2 {
        char_equips(pkg, member.id)
            .into_iter()
            .filter(|equip| equip.template_id == member.form())
            .map(|equip| (equip.id.clone(), module_state(&equip, phase, level)))
            .collect()
    } else {
        selected
            .iter()
            .map(|equip| (equip.id.clone(), module_state(equip, phase, level)))
            .collect()
    };
    if let Some(equip) = selected {
        character["currentEquip"] = json!(equip.id);
    }
    if !module_rows.is_empty() {
        character["equip"] = Value::Object(module_rows);
    }

    let specialization = profile
        .filter(|row| row.phase == phase)
        .map(|row| row.specialization);
    if member.form() != member.id {
        let mut source = character.as_object()?.clone();
        // The active form needs its own native skills, skin and equipment profile.
        source.remove("currentEquip");
        source.remove("equip");
        let base_loadout = initial_template_profile(pkg, &source, member.id, member.id)?;
        let mut active_loadout = initial_template_profile(pkg, &source, member.id, member.form())?;
        if let Some(equip) = character.get("equip") {
            active_loadout.insert("equip".into(), equip.clone());
        }
        if let Some(equip) = character.get("currentEquip") {
            active_loadout.insert("currentEquip".into(), equip.clone());
        }
        let levels = active.list("Skills");
        let mut shown = Value::Object(active_loadout);
        apply_skills(&mut shown, levels, phase, level, specialization, false);
        for key in ["skills", "defaultSkillIndex", "equip", "currentEquip"] {
            if let Some(value) = shown.get(key) {
                character[key] = value.clone();
            }
        }
        character["skin"] = shown["skinId"].clone();
        character["tmpl"][member.id] = Value::Object(base_loadout);
        character["tmpl"][member.form()] = shown;
        character["currentTmpl"] = json!(member.form());
    } else {
        apply_skills(
            character,
            active.list("Skills"),
            phase,
            level,
            specialization,
            list_modules,
        );
    }
    if let Some(profile) = profile {
        character["mainSkillLvl"] = json!(if character["skills"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
        {
            profile.skill_level
        } else {
            1
        });
    }
    Some(())
}

fn apply_skills(
    profile: &mut Value,
    rows: Option<List<'_>>,
    phase: i64,
    level: i64,
    specialization: Option<i64>,
    numeric_unlock: bool,
) {
    let Some(native) = rows else {
        return;
    };
    for skill in profile["skills"].as_array_mut().into_iter().flatten() {
        let id = skill["skillId"].as_str();
        let Some(definition) = native.records().find(|row| row.str("SkillId") == id) else {
            continue;
        };
        let condition = definition
            .table("InitialUnlockCond")
            .or_else(|| definition.table("UnlockCond"));
        let required = condition.map_or((0, 0), |row| {
            (row.i64_or_zero("Phase"), row.i64_or_zero("Level"))
        });
        let available = (phase, level) >= required;
        skill["unlock"] = if numeric_unlock || skill["unlock"].is_number() {
            json!(i64::from(available))
        } else {
            json!(available)
        };
        if let Some(value) = specialization {
            skill["specializeLevel"] = json!(if available { value } else { 0 });
        }
    }
}

pub(super) fn build(
    pkg: &Package,
    theme: &str,
    member: Member<'_>,
    instance: i64,
    kind: &str,
    fixed_promotion: bool,
) -> RuleResult<Value> {
    let mut character = super::mercenary::character(pkg, member.id, instance)
        .or_internal("预设干员养成数据缺失")?;
    character["type"] = json!(kind);
    character["potentialRank"] = json!(5);
    character["favorPoint"] =
        json!(dtnext_rules_core::character::load_max_favor(pkg)
            .or_internal("内容包缺少干员信赖上限")?);
    apply(pkg, theme, &mut character, member, true, false).or_internal("预设干员形态数据缺失")?;
    if fixed_promotion && character["evolvePhase"] == 2 {
        character["upgradeLimited"] = json!(true);
        character["upgradePhase"] = json!(0);
    }
    Ok(character)
}
