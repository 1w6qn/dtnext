//! 集成战略局外成长节点与前置关系。

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{buff_unlocked, current_theme, RLV2_TABLE};
use crate::RuleError;

const THEME: &str = "rogue_6";

fn developments(pkg: &Package) -> Option<List<'_>> {
    common(pkg)?.list("Developments")
}

fn nodes<'a>(list: List<'a>) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    dtnext_data::record::key_values(Some(list))
}

fn growth_cost(theme: &str, id: &str, node: &Record<'_>) -> Option<i64> {
    let cost = node.i64("TokenCost")?;
    let growth_node = if theme == "rogue_1" {
        id.starts_with("outbuff_")
    } else {
        id.strip_prefix(theme).is_some_and(|id| id.starts_with("_outbuff_"))
    };
    (growth_node && cost > 0).then_some(cost)
}

fn common(pkg: &Package) -> Option<Record<'_>> {
    pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")?
        .table("CustomizeData")?
        .table("Rl06")?
        .table("CommonDevelopment")
}

fn jiyuan_development(pkg: &Package) -> Option<Record<'_>> {
    pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")?
        .table("CustomizeData")?
        .table("Rl05")?
        .table("CommonDevelopment")
}

pub fn theme_developments<'a>(pkg: &'a Package, theme: &str) -> Option<List<'a>> {
    match theme {
        "rogue_1" => pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")?
            .table("CustomizeData")?.table("Rl01")?.list("Developments"),
        super::sarkaz_mechanics::THEME => sarkaz_development(pkg)?.list("Developments"),
        "rogue_2" => pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")?
            .table("CustomizeData")?.table("Rl02")?.list("Developments"),
        "rogue_3" => sami(pkg)?.list("Developments"),
        "rogue_5" => jiyuan_development(pkg)?.list("Developments"),
        THEME => developments(pkg),
        _ => None,
    }
}

pub(super) fn sarkaz_development(pkg: &Package) -> Option<Record<'_>> {
    pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")?
        .table("CustomizeData")?.table("Rl04")?.table("CommonDevelopment")
}

pub(super) fn sarkaz_battle_runes(pkg: &Package, unlocked: Option<&Value>) -> Vec<Value> {
    development_runes(|key| theme_display_values(pkg, super::sarkaz_mechanics::THEME, unlocked, key).sum())
}

pub(super) fn sami(pkg: &Package) -> Option<Record<'_>> {
    pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")?
        .table("CustomizeData")?
        .table("Rl03")
}

fn open(pkg: &Package, theme: &str, node: &Record<'_>, now: i64) -> bool {
    let Some(enroll) = node.str("EnrollId").filter(|id| !id.is_empty()) else {
        return true;
    };
    pkg.record(RLV2_TABLE, "Details", theme)
        .and_then(|detail| super::scrap::row(&detail, "Enrolls", enroll))
        .and_then(|row| row.i64("EnrollTime"))
        .is_some_and(|start| now >= start)
}

pub(crate) fn remaining_growth_cost(pkg: &Package, theme: &str, unlocked: Option<&Value>, now: i64) -> i64 {
    theme_developments(pkg, theme)
        .into_iter()
        .flat_map(nodes)
        .filter(|(id, _)| !buff_unlocked(unlocked, id))
        .filter(|(_, node)| open(pkg, theme, node, now))
        .filter_map(|(id, node)| growth_cost(theme, id, &node))
        .fold(0, i64::saturating_add)
}

fn front_reached(
    node: &Record<'_>,
    unlocked: &Value,
    root_allowed: bool,
    require_all: bool,
) -> bool {
    let Some(front) = node.list("FrontNodeId").filter(|front| !front.is_empty()) else {
        return root_allowed;
    };
    let reached = |i| {
        front
            .str(i)
            .is_some_and(|id| buff_unlocked(Some(unlocked), id))
    };
    if require_all {
        (0..front.len()).all(reached)
    } else {
        (0..front.len()).any(reached)
    }
}

pub(super) const SPLIT: &str = "rogue_6_difficulty_1";
pub(super) const OVIPAROUS: &str = "rogue_6_difficulty_2";
pub(super) const VIVIPAROUS: &str = "rogue_6_difficulty_3";
const DIFFICULTY: [&str; 3] = [SPLIT, OVIPAROUS, VIVIPAROUS];

pub(super) fn jiyuan_difficulty_active(
    pkg: &Package, state: &mut PlayerState, current: &Value, index: i64,
) -> bool {
    let id = format!("rogue_5_difficulty_{index}");
    current["game"]["mode"] == "NORMAL"
        && buff_unlocked(state.get(&["rlv2", "outer", "rogue_5", "buff", "unlocked"]).as_ref(), &id)
        && jiyuan_development(pkg)
            .and_then(|row| super::scrap::row(&row, "DevelopmentsDifficultyNodeInfos", &id))
            .and_then(|row| row.i64("EnableGrade"))
            .zip(current["game"]["modeGrade"].as_i64())
            .is_some_and(|(min, grade)| grade >= min)
}

pub(super) fn difficulty_active(
    pkg: &Package,
    current: &Value,
    unlocked: Option<&Value>,
    id: &str,
) -> bool {
    current.pointer("/game/mode").and_then(Value::as_str) == Some("NORMAL")
        && buff_unlocked(unlocked, id)
        && common(pkg)
            .and_then(|def| super::scrap::row(&def, "DevelopmentsDifficultyNodeInfos", id))
            .and_then(|row| row.i64("EnableGrade"))
            .zip(current.pointer("/game/modeGrade").and_then(Value::as_i64))
            .is_some_and(|(min, grade)| grade >= min)
}

pub(super) fn display_values(pkg: &Package, unlocked: Option<&Value>, key: &str) -> Vec<i64> {
    theme_display_values(pkg, THEME, unlocked, key).collect()
}

pub(super) fn theme_display_values<'a>(
    pkg: &'a Package,
    theme: &str,
    unlocked: Option<&'a Value>,
    key: &'a str,
) -> impl Iterator<Item = i64> + 'a {
    theme_developments(pkg, theme)
        .into_iter()
        .flat_map(nodes)
        .filter(move |(id, _)| buff_unlocked(unlocked, id))
        .flat_map(|(_, row)| row.records("BuffDisplayInfo"))
        .filter(move |row| row.str("DisplayType") == Some(key))
        .filter_map(|row| row.i64("DisplayNum"))
}

pub(crate) fn sample_efficiency(pkg: &Package, current: &Value, unlocked: Option<&Value>) -> i64 {
    100 + display_values(pkg, unlocked, "display_grow_point")
        .into_iter()
        .sum::<i64>()
        + 2 * DIFFICULTY
            .iter()
            .filter(|id| difficulty_active(pkg, current, unlocked, id))
            .count() as i64
}

pub(super) fn upgrade_band(
    pkg: &Package,
    current: &Value,
    unlocked: Option<&Value>,
    id: &str,
) -> Option<&'static str> {
    let active = |id| buff_unlocked(unlocked, id);
    match id {
        "rogue_6_band_1" if difficulty_active(pkg, current, unlocked, SPLIT) => {
            Some("rogue_6_band_2")
        }
        "rogue_6_band_4" if difficulty_active(pkg, current, unlocked, OVIPAROUS) => {
            Some("rogue_6_band_5")
        }
        "rogue_6_band_6" if difficulty_active(pkg, current, unlocked, VIVIPAROUS) => {
            Some("rogue_6_band_7")
        }
        "rogue_6_band_15" if active("rogue_6_outbuff_55") => Some("rogue_6_band_25"),
        "rogue_6_band_15" if active("rogue_6_outbuff_43") => Some("rogue_6_band_16"),
        "rogue_6_band_17" if active("rogue_6_outbuff_57") => Some("rogue_6_band_26"),
        "rogue_6_band_17" if active("rogue_6_outbuff_45") => Some("rogue_6_band_18"),
        "rogue_6_band_19" if active("rogue_6_outbuff_56") => Some("rogue_6_band_27"),
        "rogue_6_band_19" if active("rogue_6_outbuff_44") => Some("rogue_6_band_20"),
        _ => None,
    }
}

fn variant_gate(id: &str) -> Option<&'static str> {
    match id {
        "rogue_6_band_2" => Some(SPLIT),
        "rogue_6_band_5" => Some(OVIPAROUS),
        "rogue_6_band_7" => Some(VIVIPAROUS),
        "rogue_6_band_16" => Some("rogue_6_outbuff_43"),
        "rogue_6_band_18" => Some("rogue_6_outbuff_45"),
        "rogue_6_band_20" => Some("rogue_6_outbuff_44"),
        "rogue_6_band_25" => Some("rogue_6_outbuff_55"),
        "rogue_6_band_26" => Some("rogue_6_outbuff_57"),
        "rogue_6_band_27" => Some("rogue_6_outbuff_56"),
        _ => None,
    }
}

pub(super) fn band_gate(id: &str) -> Option<&'static str> {
    match id {
        "rogue_6_band_15" => Some("rogue_6_outbuff_15"),
        "rogue_6_band_17" => Some("rogue_6_outbuff_17"),
        "rogue_6_band_19" => Some("rogue_6_outbuff_16"),
        _ => None,
    }
}

pub(super) fn run_unlocked(state: &mut PlayerState) -> Option<Value> {
    crate::ext::ext_get(state, &["rlv2", "run", "lifeGame"])
        .or_else(|| state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]))
}

pub(super) fn apply_initial(pkg: &Package, unlocked: Option<&Value>, player: &mut Value) {
    for (display, prop) in [
        ("display_gold", "gold"),
        ("display_pro", "shield"),
        ("display_squad_capacity", "capacity"),
    ] {
        super::add_property_i64(
            player,
            prop,
            display_values(pkg, unlocked, display).into_iter().sum(),
        );
    }
}

pub(crate) fn jiyuan_value(pkg: &Package, unlocked: Option<&Value>, key: &str) -> i64 {
    theme_developments(pkg, "rogue_5")
        .into_iter()
        .flat_map(nodes)
        .filter(|(id, _)| buff_unlocked(unlocked, id))
        .flat_map(|(_, row)| row.records("BuffDisplayInfo"))
        .filter(|row| row.str("DisplayType") == Some(key))
        .filter_map(|row| row.i64("DisplayNum"))
        .sum()
}

const JIYUAN_SETTLEMENT_RULE: &str = "rlv2-jiyuan-settlement";
const JIYUAN_SETTLEMENT_BUNDLED: &[u8] =
    include_bytes!("../../../../data/rule-data/rlv2-jiyuan-settlement.json");

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct JiyuanSettlementRule {
    content_hashes: Vec<String>,
    base_percent: std::num::NonZeroU8,
    difficulty_bonus_percent: u8,
    #[serde(default, rename = "sources")]
    _sources: Vec<String>,
    #[serde(default)]
    sky_return: Option<JiyuanSkyReturnRule>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct JiyuanSkyReturnRule {
    zone_ids: Vec<String>,
    bonus_floors: std::num::NonZeroU8,
}

struct JiyuanSettlement {
    rules: JiyuanSettlementRule,
    difficulty_nodes: Vec<(String, i64)>,
}

fn load_jiyuan_settlement(pkg: &Package) -> Result<Option<JiyuanSettlement>, String> {
    let parse = |bytes: &[u8]| {
        dtnext_json::from_slice::<JiyuanSettlementRule>(bytes).map_err(|error| error.to_string())
    };
    let mut rules = parse(JIYUAN_SETTLEMENT_BUNDLED)?;
    let matches = |rules: &JiyuanSettlementRule| {
        rules.content_hashes.iter().any(|hash| hash == &pkg.content_hash)
    };
    if !matches(&rules) {
        return Ok(None);
    }
    if let Some(bytes) = pkg.rule_data(JIYUAN_SETTLEMENT_RULE) {
        rules = parse(bytes)?;
        if !matches(&rules) {
            return Err("当前内容包未在界园结算覆盖配置中声明".into());
        }
    }

    let development = jiyuan_development(pkg).ok_or("缺少古今学识内容")?;
    let development_nodes = development.list("Developments").ok_or("缺少古今学识节点")?;
    let difficulties = development.list("DevelopmentsDifficultyNodeInfos")
        .filter(|list| !list.is_empty()).ok_or("缺少游人背囊难度配置")?;
    let mut difficulty_nodes = std::collections::BTreeMap::new();
    for (id, row) in nodes(difficulties) {
        let grade = row.i64("EnableGrade").filter(|grade| *grade > 0)
            .ok_or("游人背囊难度阈值无效")?;
        if row.str("BuffId") != Some(id)
            || !nodes(development_nodes).any(|(key, node)| key == id && node.i64("NodeType") == Some(3))
            || difficulty_nodes.insert(id.to_owned(), grade).is_some()
        {
            return Err("游人背囊节点与古今学识内容不匹配".into());
        }
    }
    if difficulty_nodes.len() != difficulties.len() {
        return Err("游人背囊难度配置不完整".into());
    }
    Ok(Some(JiyuanSettlement {
        rules,
        difficulty_nodes: difficulty_nodes.into_iter().collect(),
    }))
}

pub(crate) fn jiyuan_settlement_percent(
    pkg: &Package, unlocked: Option<&Value>, grade: i64,
) -> Result<Option<i64>, RuleError> {
    let rules = pkg.cached_projection(|| load_jiyuan_settlement(pkg));
    let policy = rules.as_ref().as_ref().map_err(|error| {
        RuleError::internal(format!("界园常规结算配置无效，已保留对局：{error}"))
    })?;
    Ok(policy.as_ref().map(|policy| {
        let eligible = policy.difficulty_nodes.iter()
            .filter(|(id, minimum)| grade >= *minimum && buff_unlocked(unlocked, id))
            .count() as i64;
        i64::from(policy.rules.base_percent.get())
            + jiyuan_value(pkg, unlocked, "display_grow_point")
            + i64::from(policy.rules.difficulty_bonus_percent) * eligible
    }))
}

pub(super) fn jiyuan_sky_return_bonus(pkg: &Package, ids: &[&str]) -> Option<i64> {
    let rules = pkg.cached_projection(|| load_jiyuan_settlement(pkg));
    let rule = rules.as_ref().as_ref().ok()?.as_ref()?.rules.sky_return.as_ref()?;
    (!ids.is_empty() && ids.iter().all(|id| rule.zone_ids.iter().any(|entry| entry.as_str() == *id)))
        .then(|| i64::from(rule.bonus_floors.get()))
}

pub(super) fn apply_jiyuan_initial(pkg: &Package, unlocked: Option<&Value>, player: &mut Value) {
    super::add_property_i64(player, "gold", jiyuan_value(pkg, unlocked, "display_gold"));
    super::add_property_i64(player, "capacity", jiyuan_value(pkg, unlocked, "display_squad_capacity"));
    let hp = jiyuan_value(pkg, unlocked, "display_hp");
    super::add_hp(player, "max", hp);
    super::add_hp(player, "current", hp);
}

pub(super) fn jiyuan_battle_runes(state: &mut PlayerState, pkg: &Package) -> Vec<Value> {
    let unlocked = state.get(&["rlv2", "outer", "rogue_5", "buff", "unlocked"]);
    development_runes(|key| jiyuan_value(pkg, unlocked.as_ref(), key))
}

pub(super) fn battle_runes(state: &mut PlayerState, pkg: &Package) -> Vec<Value> {
    let unlocked = run_unlocked(state);
    let vals = |key: &str| {
        display_values(pkg, unlocked.as_ref(), key)
            .into_iter()
            .sum::<i64>()
    };
    development_runes(vals)
}

pub(crate) fn phantom_efficiency(pkg: &Package, unlocked: Option<&Value>) -> i64 {
    100 + phantom_total(pkg, unlocked, "display_grow_point")
}

fn phantom_total(pkg: &Package, unlocked: Option<&Value>, key: &str) -> i64 {
    theme_developments(pkg, "rogue_1")
        .into_iter()
        .flat_map(nodes)
        .filter(|(id, _)| buff_unlocked(unlocked, id))
        .flat_map(|(_, row)| row.records("BuffDisplayInfo"))
        .filter(|row| row.str("DisplayType") == Some(key))
        .filter_map(|row| row.i64("DisplayNum"))
        .sum()
}

pub(super) fn apply_phantom_initial(pkg: &Package, unlocked: Option<&Value>, player: &mut Value) {
    let total = |key| phantom_total(pkg, unlocked, key);
    super::add_property_i64(player, "gold", total("display_gold"));
    super::add_property_i64(player, "capacity", total("display_squad_capacity"));
    let hp = total("display_hp");
    super::add_hp(player, "max", hp);
    super::add_hp(player, "current", hp);
}

fn phantom_run_unlocked(state: &mut PlayerState) -> Option<Value> {
    let game = state.get(&["rlv2", "current", "game"])?;
    if game["theme"] != "rogue_1" || !matches!(game["mode"].as_str(), Some("NORMAL" | "EASY")) {
        return None;
    }
    state.get(&["rlv2", "outer", "rogue_1", "buff", "unlocked"])
}

pub(super) fn phantom_display_total(state: &mut PlayerState, pkg: &Package, key: &str) -> i64 {
    let unlocked = phantom_run_unlocked(state);
    phantom_total(pkg, unlocked.as_ref(), key)
}

pub(super) fn phantom_battle_runes(state: &mut PlayerState, pkg: &Package) -> Vec<Value> {
    let unlocked = phantom_run_unlocked(state);
    let total = |key: &str| phantom_total(pkg, unlocked.as_ref(), key);
    let mut runes = development_runes(total);
    let temp = total("display_temp_hp");
    if temp > 0 {
        runes.push(json!({"key":"level_life_point_add","blackboard":[{"key":"value","value":temp,"valueStr":null}]}));
    }
    runes
}

fn development_runes(vals: impl Fn(&str) -> i64) -> Vec<Value> {
    let chars = [
        ("atk", vals("display_bat_attack")),
        ("def", vals("display_bat_def")),
        ("max_hp", vals("display_bat_max_hp")),
    ];
    let mut out = Vec::new();
    if chars.iter().any(|(_, num)| *num > 0) {
        let blackboard: Vec<_> = chars
            .into_iter()
            .filter(|(_, num)| *num > 0)
            .map(|(key, num)| json!({"key":key,"value":num as f64/100.0,"valueStr":null}))
            .collect();
        out.push(json!({"key":"char_attribute_mul","blackboard":blackboard}));
    }
    let limit = vals("display_bat_char_limit");
    if limit > 0 {
        out.push(json!({"key":"level_char_limit_add","blackboard":[{"key":"value","value":limit,"valueStr":null}]}));
    }
    out
}

pub fn unlock_difficulty_links(list: List<'_>, unlocked: &mut Value) {
    // 难度节点接通不消费成长点，EnableGrade 控制当局生效。
    while let Some(id) = nodes(list)
        .filter(|(id, node)| {
            node.i64("NodeType") == Some(3) && id.contains("_difficulty_")
        })
        .find(|(id, node)| {
            !buff_unlocked(Some(unlocked), id) && front_reached(node, unlocked, false, false)
        })
        .map(|(id, _)| id)
    {
        unlocked[id] = json!(1);
    }
}

/// Give a fresh full template the authored growth budget and consume it via
/// the normal unlock operation. No exploration, clear, or reward is fabricated.
pub(super) fn seed_template_growth(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    now: i64,
) -> Result<(), RuleError> {
    let Some(list) = theme_developments(pkg, theme) else { return Ok(()); };
    let path = ["rlv2", "outer", theme, "buff"];
    let Some(before) = state.get(&path).filter(Value::is_object) else { return Ok(()); };
    let mut ids: Vec<_> = nodes(list)
        .filter(|(_, node)| open(pkg, theme, node, now))
        .filter_map(|(id, node)| growth_cost(theme, id, &node).map(|cost| (id, cost)))
        .collect();
    ids.sort_unstable();
    ids.dedup_by_key(|(id, _)| *id);

    let mut draft = state.fork();
    loop {
        let mut progressed = false;
        for &(id, cost) in &ids {
            let buff = draft.get(&path).unwrap_or_default();
            if buff_unlocked(buff.get("unlocked"), id) { continue; }
            let owned = buff["pointOwned"].as_i64().unwrap_or(0);
            let mut attempt = draft.fork();
            // Top up only the cost of this node. A gated node never consumes
            // or leaves a balance; already-owned points are not discarded.
            if owned < cost {
                attempt.set_i64(&["rlv2", "outer", theme, "buff", "pointOwned"], cost)?;
            }
            if unlock_buff(&mut attempt, pkg, theme, id, now)? {
                draft = attempt;
                progressed = true;
            }
        }
        if !progressed { break; }
    }
    if draft.get(&path).as_ref() != Some(&before) {
        *state = draft;
    }
    Ok(())
}

pub fn unlock_buff(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    buff_id: &str,
    now: i64,
) -> Result<bool, RuleError> {
    if !matches!(theme, "rogue_1" | "rogue_2" | "rogue_3" | super::sarkaz_mechanics::THEME | "rogue_5" | THEME) || current_theme(state).is_some() {
        return Ok(false);
    }
    let Some(list) = theme_developments(pkg, theme) else {
        return Err(RuleError::internal("集成战略局外成长内容缺失"));
    };
    let Some((id, node)) = nodes(list).find(|(id, _)| *id == buff_id) else {
        return Ok(false);
    };
    let Some(cost) = growth_cost(theme, id, &node).filter(|_| open(pkg, theme, &node, now)) else {
        return Ok(false);
    };
    let path = ["rlv2", "outer", theme, "buff"];
    let Some(mut buff) = state.get(&path).filter(Value::is_object) else {
        return Ok(false);
    };
    let mut unlocked = buff
        .get("unlocked")
        .filter(|unlocked| unlocked.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let owned = buff.get("pointOwned").and_then(Value::as_i64).unwrap_or(0);
    if buff_unlocked(Some(&unlocked), id) || owned < cost {
        return Ok(false);
    }
    unlock_difficulty_links(list, &mut unlocked);
    let require_all = pkg
        .record(RLV2_TABLE, super::RLV2_DETAILS, theme)
        .and_then(|detail| detail.table("DetailConst"))
        .and_then(|constants| constants.bool("NeedAllFrontNode"))
        .unwrap_or(false);
    if !front_reached(&node, &unlocked, true, require_all) {
        return Ok(false);
    }
    let total_cost = buff
        .get("pointCost")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .checked_add(cost)
        .ok_or_else(|| RuleError::internal("集成战略成长点累计消耗超出范围"))?;
    unlocked[id] = json!(1);
    unlock_difficulty_links(list, &mut unlocked);
    buff["pointOwned"] = json!(owned - cost);
    buff["pointCost"] = json!(total_cost);
    buff["unlocked"] = unlocked.clone();
    state.set_value(&path, buff)?;
    if theme == "rogue_2" {
        super::caerula_progress::sync_upgraded_bands(state, &unlocked)?;
        if let Some(detail) = pkg.record(RLV2_TABLE, super::RLV2_DETAILS, theme) {
            let path = &["rlv2", "outer", theme];
            let mut outer = state.get(path).unwrap_or_default();
            super::caerula_archive::project(state, &detail, &mut outer, now);
            state.set_value(path, outer)?;
        }
    }
    if theme == "rogue_3" {
        super::sami_progress::unlock_culture_band(state, id)?;
    }
    if theme != THEME {
        return Ok(true);
    }
    for band in [
        "rogue_6_band_2",
        "rogue_6_band_5",
        "rogue_6_band_7",
        "rogue_6_band_15",
        "rogue_6_band_16",
        "rogue_6_band_17",
        "rogue_6_band_18",
        "rogue_6_band_19",
        "rogue_6_band_20",
        "rogue_6_band_25",
        "rogue_6_band_26",
        "rogue_6_band_27",
    ] {
        if band_gate(band)
            .or_else(|| variant_gate(band))
            .is_some_and(|gate| buff_unlocked(Some(&unlocked), gate))
            && state
                .get_i64(&["rlv2", "outer", THEME, "collect", "band", band, "state"])
                .unwrap_or(0)
                == 0
        {
            state.set_value(
                &["rlv2", "outer", THEME, "collect", "band", band],
                json!({"state":1,"progress":null}),
            )?;
        }
    }
    Ok(true)
}
