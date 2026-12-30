//! 只展开已由输入选中的整组效果，不推演局外解锁、叠层或触发时机。
use super::{Condition, Parameter, Rune, Source};
use anyhow::Result;
use dtnext_data::{Package, Record, record::key_values};
use serde_json::Number;

pub(crate) fn resolve(pkg: &Package, condition: &Condition) -> Result<Option<Vec<Rune>>> {
    let Some(runes) = lookup(pkg, condition) else {
        return Ok(None);
    };
    let expanded = Condition {
        source: condition.source,
        id: condition.id.clone(),
        runes,
    };
    // 复用手填词条的参数/选择器检查；仅有部分词条可识别时，不能把可识别部分当成整个来源。
    Ok(expanded.gaps()?.is_empty().then_some(expanded.runes))
}

fn lookup(pkg: &Package, condition: &Condition) -> Option<Vec<Rune>> {
    let (topic, id) = condition
        .id
        .split_once('/')
        .map_or((None, condition.id.as_str()), |(topic, id)| {
            (Some(topic), id)
        });
    let (id, target) = match id.split_once('@') {
        Some((id, target)) if condition.source == Source::Tool => {
            // 额外打开的模式包可能没有干员表。此处限定为单个 ID，实际命中由本局阵容判定。
            if !target.starts_with("char_")
                || !target
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return None;
            }
            (id, Some(target))
        }
        Some(_) => return None,
        None => (id, None),
    };
    if id.is_empty() || id.contains('/') {
        return None;
    }
    let mut hits = Vec::new();
    match condition.source {
        Source::Relic => {
            let root = pkg.root("roguelike_topic_table")?;
            for (key, detail) in key_values(root.list("Details")) {
                if topic.is_some_and(|name| name != key) {
                    continue;
                }
                let Some(relic) = detail.dict_record("Relics", id) else {
                    continue;
                };
                // 分队、钱币触发器、结局开关等也在 Relics 中，不能把它们按静态藏品解释。
                let item = detail.dict_record("Items", id)?;
                if relic.nonempty_str("Id") != Some(id)
                    || pkg.enum_name("enum__Torappu_RoguelikeGameItemType", item.i64("Type")?)
                        != Some("RELIC")
                {
                    return None;
                }
                let buffs = relic.list("Buffs")?;
                let mut runes = Vec::new();
                for i in 0..buffs.len() {
                    let mut rune = read(buffs.table(i)?)?;
                    if rune.key == "global_buff_normal" {
                        normalize_enemy_buff(&mut rune)?;
                    }
                    runes.push(rune);
                }
                hits.push(runes);
            }
        }
        Source::BasementNpc => {
            let data = pkg
                .root("sandbox_perm_table")?
                .table("Detail")?
                .dict_record("SandboxV3TemplateData", topic?)?;
            let npc = data.dict_record("EnemyNpcData", id)?;
            let rune_id = npc.nonempty_str("BattleRuneId")?;
            let effect = data.dict_record("RuneDatas", rune_id)?;
            if npc.nonempty_str("NpcId") != Some(id) || effect.nonempty_str("Id") != Some(rune_id) {
                return None;
            }
            hits.push(packed(effect, None)?);
        }
        Source::Tool | Source::Node | Source::Difficulty => {
            let detail = pkg.root("sandbox_perm_table")?.table("Detail")?;
            for field in ["SandboxV2TemplateData", "SandboxV3TemplateData"] {
                for (key, data) in key_values(detail.list(field)) {
                    if topic.is_some_and(|name| name != key) {
                        continue;
                    }
                    sandbox(data, condition.source, id, target, &mut hits)?;
                }
            }
        }
        _ => return None,
    }
    let first = hits.pop()?;
    (!first.is_empty() && hits.iter().all(|other| *other == first)).then_some(first)
}

fn sandbox(
    data: Record<'_>,
    source: Source,
    id: &str,
    target: Option<&str>,
    hits: &mut Vec<Vec<Rune>>,
) -> Option<()> {
    let pack = |name: &str| data.dict_record("RuneDatas", name);
    match source {
        Source::Node => {
            if let Some(upgrade) = data.dict_record("NodeUpgradeData", id) {
                hits.push(packed(pack(upgrade.nonempty_str("NodeUpgradeId")?)?, None)?);
            }
            for (table, field) in [("NodeBuffData", "RuneId"), ("StageData", "LevelRune")] {
                if let Some(rune) = data
                    .dict_record(table, id)
                    .and_then(|row| row.nonempty_str(field))
                {
                    hits.push(packed(pack(rune)?, None)?);
                }
            }
        }
        Source::Tool => {
            if let Some(tool) = data.dict_record("ItemTrapData", id) {
                let effect = tool.nonempty_str("BuffId")?;
                if target.is_some() {
                    return None;
                }
                hits.push(packed(pack(effect)?, None)?);
            }
            // 食物、强化食物和每种辅料均是已经记录到单一干员的独立词条。
            let food = id.strip_suffix("_x").unwrap_or(id);
            if data.dict_record("FoodData", food).is_some()
                || id.starts_with("battle_sub_") && pack(id).is_some()
            {
                hits.push(packed(pack(id)?, Some(target?))?);
            }
            for field in ["CookbookData", "CookSpiceData"] {
                if let Some(item) = data.dict_record(field, id) {
                    hits.push(packed(item.table("RuneData")?, Some(target?))?);
                }
            }
        }
        Source::Difficulty => {
            // V2 陌域难度记录只有说明和奖励组，没有到战斗词条的一一对应关系。
            if data.dict_record("RiftDifficultyData", id).is_some() {
                return None;
            }
            for field in ["ModeDatas", "ExploreStageDifficultyData"] {
                if let Some(mode) = data.dict_record(field, id) {
                    let ids = mode.list("RuneIdList")?;
                    let mut all = Vec::new();
                    for i in 0..ids.len() {
                        all.extend(packed(pack(ids.str(i)?)?, None)?);
                    }
                    hits.push(all);
                }
            }
            if (id.contains("_difficulty_")
                || id.starts_with("challenge_day_")
                || id.starts_with("sandbox_v3_difficult_"))
                && let Some(effect) = pack(id)
            {
                hits.push(packed(effect, None)?);
            }
        }
        _ => return None,
    }
    Some(())
}

fn read(data: Record<'_>) -> Option<Rune> {
    let board = data.list("Blackboard")?;
    let mut blackboard = Vec::with_capacity(board.len());
    for i in 0..board.len() {
        let pair = board.table(i)?;
        let key = pair.nonempty_str("Key")?.to_owned();
        let value_str = pair.nonempty_str("ValueStr").map(str::to_owned);
        let value = if value_str.is_some() {
            None
        } else {
            Some(Number::from_f64(f64::from(pair.f32("Value")?))?)
        };
        blackboard.push(Parameter {
            key,
            value,
            value_str,
        });
    }
    Some(Rune {
        key: data.nonempty_str("Key")?.to_owned(),
        blackboard,
    })
}

fn effect_key(rune: &Rune) -> Option<&str> {
    rune.blackboard
        .iter()
        .find(|b| b.key == "key")?
        .value_str
        .as_deref()
}

fn normalize_enemy_buff(rune: &mut Rune) -> Option<()> {
    let field = match effect_key(rune)? {
        "enemy_atk_down" => "atk",
        "enemy_def_down" => "def",
        "enemy_max_hp_down" => "max_hp",
        "enemy_move_speed_down" => "move_speed",
        "enemy_attack_speed_down" => return Some(()),
        _ => return None,
    };
    let arg = rune.blackboard.iter_mut().find(|b| b.key == field)?;
    let value = arg.value.as_ref()?.as_f64()?;
    // 具名减益有负增量和直接倍率两种原生写法；攻速则始终为加值。
    if value < 0. {
        arg.value = Some(Number::from_f64(1. + value)?);
    }
    Some(())
}

fn packed(data: Record<'_>, target: Option<&str>) -> Option<Vec<Rune>> {
    if data.nonempty_str("MutexGroupKey").is_some() {
        return None;
    }
    let entries = data.list("Runes")?;
    let mut out = Vec::with_capacity(entries.len());
    for i in 0..entries.len() {
        let entry = entries.table(i)?;
        let mut rune = read(entry)?;
        if !unrestricted(entry.table("Selector")?, rune.key.starts_with("char_")) {
            return None;
        }
        if let Some(target) = target {
            if !rune.key.starts_with("char_") {
                return None;
            }
            rune.blackboard.push(Parameter {
                key: "selector.char".into(),
                value: None,
                value_str: Some(target.into()),
            });
        }
        match rune.key.as_str() {
            // 生息演算普通属性词条填直接倍率，采用规则层的独立倍率操作。
            "char_attribute_mul" => rune.key = "cbuff_attribute".into(),
            "enemy_attribute_mul" => rune.key = "ebuff_attribute".into(),
            "char_skill_cd_mul"
                if target.is_some() && effect_key(&rune) == data.nonempty_str("Id") =>
            {
                rune.blackboard.retain(|b| b.key != "key");
            }
            "env_gbuff_new_with_verify" => {
                if effect_key(&rune)? == data.nonempty_str("Id")? {
                    let value = |field: &str| {
                        rune.blackboard
                            .iter()
                            .find(|b| b.key == field)?
                            .value
                            .as_ref()?
                            .as_f64()
                    };
                    let desc = format!(
                        "所有敌人攻击力+{}%，最大生命值+{}%",
                        value("atk")? * 100.,
                        value("max_hp")? * 100.
                    );
                    if data.nonempty_str("Description")? != desc || rune.blackboard.len() != 3 {
                        return None;
                    }
                    rune.blackboard.retain(|b| b.key != "key");
                    rune.key = "enemy_attribute_mul".into();
                } else {
                    normalize_enemy_buff(&mut rune)?;
                    rune.key = "global_buff_normal".into();
                }
            }
            _ => {}
        }
        out.push(rune);
    }
    Some(out)
}

fn unrestricted(selector: Record<'_>, character: bool) -> bool {
    let masks = (
        selector.i64("ProfessionMask"),
        selector.i64("BuildableMask"),
    );
    if !(matches!(masks, (Some(639 | 1023), Some(3))) || !character && masks == (Some(0), Some(0)))
        || selector.i64("SideType") != Some(7)
        || selector.i64("PlayerSideMask") != Some(0)
        || selector.i64("MapLayerMask") != Some(0)
        || !matches!(selector.i64("HeightTypeMask"), Some(0 | 3))
    {
        return false;
    }
    selector.class().fields.iter().all(|field| {
        let name = field.name.as_str();
        matches!(
            name,
            "ProfessionMask"
                | "BuildableMask"
                | "SideType"
                | "PlayerSideMask"
                | "MapLayerMask"
                | "HeightTypeMask"
        ) || !selector.has(name)
            || selector.list(name).is_some_and(|l| l.is_empty())
    })
}
