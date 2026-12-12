//! 仅修复能够从现有干员和内容定义确定的引用，不创建玩家资产。

use dtnext_data::Package;
use serde_json::{Map, Value};

const CHARACTER_TABLE: &str = "character_table";
const CHARACTERS: &str = "Characters";
const SKIN_TABLE: &str = "skin_table";
const SKINS: &str = "CharSkins";

pub(super) fn repair(root: &mut Map<String, Value>, package: Option<&Package>) {
    let Some(troop) = root.get_mut("troop").and_then(Value::as_object_mut) else {
        return;
    };
    let Some(chars) = troop.get_mut("chars").and_then(Value::as_object_mut) else {
        return;
    };
    let mut highest = 0i64;
    for (key, value) in chars.iter_mut() {
        let Ok(inst) = key.parse::<i64>() else {
            continue;
        };
        if inst <= 0 {
            continue;
        }
        highest = highest.max(inst);
        let Some(character) = value.as_object_mut() else {
            continue;
        };
        let Some(char_id) = character
            .get("charId")
            .and_then(Value::as_str)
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
        if troop
            .get("curCharInstId")
            .and_then(Value::as_i64)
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
                character
                    .get("charId")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty())
            });
        let Some(character) = character else {
            // null 是原生编队/助战空位；不能 remove 或 retain 后压缩槽位。
            *slot = Value::Null;
            continue;
        };
        // 十进制数字字符串可无损转回原生 int；不猜测非数值实例引用。
        entry.insert("charInstId".into(), Value::from(inst));
        let Some(package) = package else {
            continue;
        };
        let Some(base) = character.get("charId").and_then(Value::as_str) else {
            continue;
        };
        let requested = entry
            .get("currentTmpl")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty());
        // 槽位模板覆盖另有 PlayerSquadTmpl 语义；此处只校正明确的基础职业槽位。
        if requested.is_some_and(|id| id != base) || entry.get("tmpl").is_some_and(Value::is_object)
        {
            continue;
        }
        let Some((profile, target)) = active_profile(character, base) else {
            continue;
        };
        if target != base || package.record(CHARACTER_TABLE, CHARACTERS, base).is_none() {
            continue;
        }
        let Some(skills) = profile.get("skills").and_then(Value::as_array) else {
            continue;
        };
        repair_skill_index(entry, "skillIndex", skills);
    }
}

fn active_profile<'a>(
    character: &'a Map<String, Value>,
    base: &'a str,
) -> Option<(&'a Map<String, Value>, &'a str)> {
    let target = character
        .get("currentTmpl")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .unwrap_or(base);
    if let Some(profile) = character
        .get("tmpl")
        .and_then(Value::as_object)
        .and_then(|map| map.get(target))
    {
        return Some((profile.as_object()?, target));
    }
    (target == base).then_some((character, base))
}

fn repair_character(character: &mut Map<String, Value>, base: &str, package: Option<&Package>) {
    let target = character
        .get("currentTmpl")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .unwrap_or(base)
        .to_string();
    let templated = character
        .get("tmpl")
        .and_then(Value::as_object)
        .is_some_and(|map| map.contains_key(&target));
    if target != base && !templated {
        return;
    }
    let phase = character
        .get("evolvePhase")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let profile = if templated {
        character
            .get_mut("tmpl")
            .and_then(Value::as_object_mut)
            .and_then(|map| map.get_mut(&target))
            .and_then(Value::as_object_mut)
    } else {
        Some(character)
    };
    let Some(profile) = profile else { return };
    // PlayerCharacter 和 PlayerCharPatch 的 skills 都是数组，null 也不是合法技能数组。
    if !profile.get("skills").is_some_and(Value::is_array) {
        profile.insert("skills".into(), Value::Array(Vec::new()));
    }
    let Some(package) = package else { return };
    let known = if target == base {
        package.record(CHARACTER_TABLE, CHARACTERS, base).is_some()
    } else {
        package
            .record("char_patch_table", "PatchChars", &target)
            .is_some()
    };
    if !known {
        return;
    }
    if let Some(skills) = profile.get("skills").and_then(Value::as_array).cloned() {
        repair_skill_index(profile, "defaultSkillIndex", &skills);
    }
    let key = if templated { "skinId" } else { "skin" };
    // 只修不存在/错误归属的外观引用；合法 null 留给模型约束，不推导商业拥有权。
    if profile.get(key).is_some_and(Value::is_null) {
        return;
    }
    let current_valid = profile
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|skin| skin_matches(package, skin, base, &target));
    if !current_valid {
        if let Some(default) = default_skin(package, base, &target, phase) {
            profile.insert(key.into(), Value::String(default));
        }
    }
}

fn is_unlocked(skill: &Value) -> bool {
    skill
        .get("unlock")
        .is_some_and(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
        && skill
            .get("skillId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
}

fn repair_skill_index(object: &mut Map<String, Value>, key: &str, skills: &[Value]) {
    let index = object.get(key).and_then(|value| {
        value.as_i64().or_else(|| {
            value
                .as_str()
                .and_then(|text| text.trim().parse::<i64>().ok())
        })
    });
    if index == Some(-1) {
        object.insert(key.into(), Value::from(-1));
        return;
    }
    if index
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| skills.get(index))
        .is_some_and(is_unlocked)
    {
        object.insert(key.into(), Value::from(index.unwrap()));
        return;
    }
    let fallback = skills
        .iter()
        .position(is_unlocked)
        .map(|index| index as i64)
        .unwrap_or(-1);
    object.insert(key.into(), Value::from(fallback));
}

fn skin_matches(package: &Package, skin_id: &str, base: &str, target: &str) -> bool {
    package
        .record(SKIN_TABLE, SKINS, skin_id)
        .is_some_and(|skin| {
            skin.str("CharId") == Some(base)
                && skin
                    .str("TmplId")
                    .filter(|id| !id.is_empty())
                    .unwrap_or(base)
                    == target
        })
}

fn default_skin(package: &Package, base: &str, target: &str, _phase: i64) -> Option<String> {
    let skin_id = if base == target {
        format!("{base}#1")
    } else {
        let root = package.root_record(SKIN_TABLE, "clz_Torappu_SkinTable")?;
        let rows = root.list("BuildinPatchMap")?;
        (0..rows.len()).find_map(|index| {
            let row = rows.table(index)?;
            if row.str("Key") != Some(base) {
                return None;
            }
            let values = row.list("Value")?;
            (0..values.len()).find_map(|index| {
                let entry = values.table(index)?;
                (entry.str("Key") == Some(target))
                    .then(|| entry.str("Value").map(str::to_string))?
            })
        })?
    };
    skin_matches(package, &skin_id, base, target).then_some(skin_id)
}

fn repair_secretary(root: &mut Map<String, Value>, roster: &Map<String, Value>, package: &Package) {
    let Some(status) = root.get_mut("status").and_then(Value::as_object_mut) else {
        return;
    };
    let current = status.get("secretary").and_then(Value::as_str);
    let current_skin = status.get("secretarySkinId").and_then(Value::as_str);
    // 内容包可能落后于导入存档。真实拥有但本包尚不认识的职业，不据此改换秘书。
    if current.is_some_and(|current| {
        roster.values().any(|character| {
            let Some(base) = character.get("charId").and_then(Value::as_str) else {
                return false;
            };
            let owns = current == base
                || character
                    .get("tmpl")
                    .and_then(|v| v.get(current))
                    .is_some_and(Value::is_object);
            owns && if current == base {
                package.record(CHARACTER_TABLE, CHARACTERS, base).is_none()
            } else {
                package
                    .record("char_patch_table", "PatchChars", current)
                    .is_none()
            }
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
            package.record(CHARACTER_TABLE, CHARACTERS, base)?;
            let skin = default_skin(package, base, base, 0)?;
            Some((inst, base.to_string(), skin))
        })
        .collect();
    candidates.sort_by_key(|(inst, _, _)| *inst);
    // 已存在秘书的皮肤正确归属即保留，包括存档已拥有的商业皮肤。
    if current.zip(current_skin).is_some_and(|(secretary, skin)| {
        roster
            .values()
            .filter_map(Value::as_object)
            .any(|character| {
                let Some(base) = character.get("charId").and_then(Value::as_str) else {
                    return false;
                };
                let owns = secretary == base
                    || character
                        .get("tmpl")
                        .and_then(Value::as_object)
                        .and_then(|templates| templates.get(secretary))
                        .is_some_and(Value::is_object);
                owns && skin_matches(package, skin, base, secretary)
            })
    }) {
        return;
    }
    let selected = current
        .and_then(|current| candidates.iter().find(|(_, base, _)| base == current))
        .or_else(|| candidates.first());
    let Some((_, secretary, skin)) = selected else {
        return;
    };
    status.insert("secretary".into(), Value::String(secretary.clone()));
    status.insert("secretarySkinId".into(), Value::String(skin.clone()));
    // 动态开关属于已失效皮肤，换回默认外观后不能沿用。
    if status.contains_key("secretarySkinSp") {
        status.insert("secretarySkinSp".into(), Value::Bool(false));
    }
}
