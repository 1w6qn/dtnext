use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::{patch_default_skin, ProfileRef, ProfileSlot};
use dtnext_rules_core::equipment;

pub(super) fn repair(root: &mut Map<String, Value>, package: Option<&Package>) {
    let troop = some_or!(root.get_mut("troop").and_then(Value::as_object_mut), return);
    let chars = some_or!(troop.get_mut("chars").and_then(Value::as_object_mut), return);
    let mut highest = 0i64;
    for (key, value) in chars.iter_mut() {
        let Ok(inst) = key.parse::<i64>() else {
            continue;
        };
        if inst <= 0 {
            continue;
        }
        highest = highest.max(inst);
        let character = some_or!(value.as_object_mut(), continue);
        let Some(char_id) = character.field_str("charId")
            .filter(|id| !id.is_empty())
            .map(str::to_string)
        else {
            continue;
        };
        // 玩家表键是所有业务查找的实例主键；不改 charId 或任何成长字段。
        character.insert("instId".into(), Value::from(inst));
        repair_character(character, &char_id, package);
    }
    let roster = std::mem::take(chars);
    if let Some(next) = highest.checked_add(1) {
        if troop.field_i64("curCharInstId")
            .unwrap_or(0)
            < next
        {
            troop.insert("curCharInstId".into(), Value::from(next));
        }
    }
    if let Some(squads) = troop.get_mut("squads").and_then(Value::as_object_mut) {
        for squad in squads.values_mut().filter_map(Value::as_object_mut) {
            if let Some(slots) = squad.get_mut("slots").and_then(Value::as_array_mut) {
                repair_slots(slots, &roster, package);
            }
        }
    }
    if let Some(slots) = root
        .get_mut("social")
        .and_then(Value::as_object_mut)
        .and_then(|social| social.get_mut("assistCharList"))
        .and_then(Value::as_array_mut)
    {
        repair_slots(slots, &roster, package);
    }
    if let Some(package) = package {
        repair_secretary(root, &roster, package);
    }
    root.get_mut("troop").unwrap()["chars"] = Value::Object(roster);
}

fn repair_slots(slots: &mut [Value], roster: &Map<String, Value>, package: Option<&Package>) {
    for slot in slots {
        if slot.is_null() {
            continue;
        }
        let Some(entry) = slot.as_object_mut() else {
            *slot = Value::Null;
            continue;
        };
        let inst = entry.get("charInstId").and_then(|value| {
            value.as_i64().or_else(|| {
                value
                    .as_str()
                    .and_then(|text| text.trim().parse::<i64>().ok())
            })
        });
        let Some(inst) = inst.filter(|inst| *inst > 0) else {
            *slot = Value::Null;
            continue;
        };
        let character = roster
            .get(&inst.to_string())
            .and_then(Value::as_object)
            .filter(|character| {
                character.field_str("charId")
                    .is_some_and(|id| !id.is_empty())
            });
        let Some(character) = character else {
            // null 是原生编队/助战空位；不能 remove 或 retain 后压缩槽位。
            *slot = Value::Null;
            continue;
        };
        entry.insert("charInstId".into(), Value::from(inst));
        let package = some_or!(package, continue);
        let base = some_or!(character.field_str("charId"), continue);
        if package.character(base).is_none() { continue; }
        // 槽位未指定职业时读基础职业，不能跟随干员详情页的 currentTmpl。
        if entry.field_str("currentTmpl").is_none_or(str::is_empty) {
            repair_slot_options(entry, character, base, package);
        }
        if let Some(templates) = entry.get_mut("tmpl").and_then(Value::as_object_mut) {
            for (id, options) in templates {
                if id != base && package.character_patch(id).is_none() { continue; }
                if let Some(options) = options.as_object_mut() {
                    repair_slot_options(options, character, id, package);
                }
            }
        }
    }
}

fn repair_slot_options(
    entry: &mut Map<String, Value>, character: &Map<String, Value>, target: &str, package: &Package,
) {
    let Some(profile) = ProfileRef::for_selection(character, target) else { return };
    if let Some(skills) = profile.skills() {
        let index = repaired_skill_index(entry.get("skillIndex"), skills);
        entry.insert("skillIndex".into(), index.into());
    }
    let phase = character.field_i64("evolvePhase").unwrap_or(0);
    if invalid_equip(entry, profile.data, package, profile.base_id, target, phase) {
        entry.insert("currentEquip".into(), Value::Null);
    }
}

fn invalid_equip(
    selection: &Map<String, Value>, profile: &Map<String, Value>,
    package: &Package, base: &str, target: &str, phase: i64,
) -> bool {
    let Some(id) = selection.field_str("currentEquip") else { return false };
    // 包版本落后时保留未知模组，不替玩家改选其它模组。
    let Some((info, _)) = equipment::lookup(package, id) else { return false };
    info.char_id != base || info.template_id != target || phase < info.show_phase
        || !profile.field_object("equip").and_then(|entries| entries.get(id)).is_some_and(equipment::selectable)
}

fn repair_character(character: &mut Map<String, Value>, base: &str, package: Option<&Package>) {
    let Some(package) = package.filter(|p| p.character(base).is_some()) else { return };
    let phase = character.field_i64("evolvePhase").unwrap_or(0);
    if !character.field_object("tmpl").is_some_and(|templates| templates.contains_key(base)) {
        repair_form(character, base, ProfileSlot::Root, package, phase);
    }
    if let Some(templates) = character.get_mut("tmpl").and_then(Value::as_object_mut) {
        for (id, profile) in templates {
            if id != base && package.character_patch(id).is_none() { continue; }
            if let Some(profile) = profile.as_object_mut() {
                repair_form(profile, base, ProfileSlot::Template(id), package, phase);
            }
        }
    }
}

fn repair_form(
    profile: &mut Map<String, Value>, base: &str, slot: ProfileSlot<&str>, package: &Package, phase: i64,
) {
    let target = slot.id(base);
    if let Some(skills) = profile.field_array("skills") {
        let index = repaired_skill_index(profile.get("defaultSkillIndex"), skills);
        profile.insert("defaultSkillIndex".into(), index.into());
    }
    if invalid_equip(profile, profile, package, base, target, phase) {
        profile.insert("currentEquip".into(), Value::Null);
    }
    let key = slot.skin_field();
    // 只修不存在/错误归属的外观引用；合法 null 留给模型约束，不推导商业拥有权。
    if profile.get(key).is_some_and(Value::is_null) {
        return;
    }
    let current_valid = profile
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|skin| skin_matches(package, skin, base, target));
    if !current_valid {
        if let Some(default) = default_skin(package, base, target) {
            profile.insert(key.into(), Value::String(default));
        }
    }
}

fn is_unlocked(skill: &Value) -> bool {
    dtnext_rules_core::character::skill_unlocked(skill)
        && skill.field_str("skillId")
            .is_some_and(|id| !id.is_empty())
}

pub(crate) fn repaired_skill_index(value: Option<&Value>, skills: &[Value]) -> i64 {
    if let Some(index) = value.and_then(|v| v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())) {
        if index == -1 || usize::try_from(index).ok().and_then(|i| skills.get(i)).is_some_and(is_unlocked) {
            return index;
        }
    }
    skills.iter().position(is_unlocked).map(|index| index as i64).unwrap_or(-1)
}

fn skin_matches(package: &Package, skin_id: &str, base: &str, target: &str) -> bool {
    package
        .skin(skin_id)
        .is_some_and(|skin| {
            skin.str("CharId") == Some(base)
                && skin.nonempty_str("TmplId")
                    .unwrap_or(base)
                    == target
        })
}

fn default_skin(package: &Package, base: &str, target: &str) -> Option<String> {
    let skin_id = if base == target {
        format!("{base}#1")
    } else {
        patch_default_skin(package, base, target)?
    };
    skin_matches(package, &skin_id, base, target).then_some(skin_id)
}

fn repair_secretary(root: &mut Map<String, Value>, roster: &Map<String, Value>, package: &Package) {
    let status = some_or!(root.get_mut("status").and_then(Value::as_object_mut), return);
    let current = status.field_str("secretary");
    let current_skin = status.field_str("secretarySkinId");
    // 内容包可能落后于导入存档。真实拥有但本包尚不认识的职业，不据此改换秘书。
    if current.is_some_and(|current| {
        roster.values().any(|character| {
            let base = some_or!(character.field_str("charId"), return false);
            let owns = current == base
                || character
                    .get("tmpl")
                    .and_then(|v| v.get(current))
                    .is_some_and(Value::is_object);
            owns && if current == base {
                package.character(base).is_none()
            } else {
                package
                    .character_patch(current)
                    .is_none()
            }
        })
    }) {
        return;
    }
    if current.zip(current_skin).is_some_and(|(secretary, skin)| {
        roster
            .values()
            .filter_map(Value::as_object)
            .any(|character| {
                let base = some_or!(character.field_str("charId"), return false);
                // 助理保存干员 ID，立绘可以属于该干员的另一个职业。
                if secretary == base {
                    return package.skin(skin).is_some_and(|row| row.str("CharId") == Some(base));
                }
                character.field_object("tmpl").and_then(|templates| templates.get(secretary))
                    .is_some_and(Value::is_object) && skin_matches(package, skin, base, secretary)
            })
    }) {
        return;
    }
    let mut candidates: Vec<(i64, String, String)> = roster
        .iter()
        .filter_map(|(key, value)| {
            let inst = key.parse::<i64>().ok().filter(|id| *id > 0)?;
            let character = value.as_object()?;
            let base = character.get("charId")?.as_str()?;
            package.character(base)?;
            let skin = default_skin(package, base, base)?;
            Some((inst, base.to_string(), skin))
        })
        .collect();
    candidates.sort_by_key(|(inst, _, _)| *inst);
    let selected = current
        .and_then(|current| candidates.iter().find(|(_, base, _)| base == current))
        .or_else(|| candidates.first());
    let (_, secretary, skin) = some_or!(selected, return);
    status.insert("secretary".into(), Value::String(secretary.clone()));
    status.insert("secretarySkinId".into(), Value::String(skin.clone()));
    // 动态开关属于已失效皮肤，换回默认外观后不能沿用。
    if status.contains_key("secretarySkinSp") {
        status.insert("secretarySkinSp".into(), Value::Bool(false));
    }
}
