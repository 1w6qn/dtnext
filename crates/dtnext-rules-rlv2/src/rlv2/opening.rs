use crate::rlv2::content::RogueTables;
use dtnext_rules_core::prelude::*;
use crate::rlv2::common::RunState;
use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::random::SeededRng;
use super::content::{band_ref_rows, relic_buffs, vec_strings};
use super::random::{pick_pool_n, pool_index};
use super::{
    blackstream_progress, caerula_progress, development, jiyuan_copper, mode_id, sami_chaos, seed,
    training_effects,
};

pub(super) fn band_options(ids: impl IntoIterator<Item = String>) -> Value {
    Value::Object(ids.into_iter().enumerate()
        .map(|(index, id)| (index.to_string(), json!({"id":id,"count":1})))
        .collect())
}

pub(super) fn recruit_groups(init: &Record<'_>, random: bool) -> Vec<String> {
    vec_strings(init, "InitialRecruitGroup").into_iter()
        .filter(|id| random || id != "recruit_group_random")
        .collect()
}

pub(super) fn number_steps(events: &mut [Value], step_first: bool) {
    let total = events.len();
    for (index, event) in events.iter_mut().enumerate() {
        event["index"] = json!(format!("e_{index}"));
        if let Some(body) = event["content"].as_object_mut().and_then(|map| map.values_mut().next()) {
            let step = json!([index + 1, total]);
            if step_first {
                body.as_object_mut().expect("opening event").shift_insert(0, "step".into(), step);
            } else {
                body["step"] = step;
            }
        }
    }
}

#[derive(Default)]
pub(super) struct OpeningEvents(Vec<Value>);

impl OpeningEvents {
    pub(super) fn push(&mut self, kind: &str, field: &str, body: Value) {
        self.0.push(super::pending_event(kind, self.0.len() as i64, json!({(field):body})));
    }

    pub(super) fn mode_relics(&mut self, ids: &[impl serde::Serialize]) {
        if !ids.is_empty() {
            self.push("GAME_INIT_MODE_RELIC", "initModeRelic", json!({"items":ids}));
        }
    }

    pub(super) fn bands(&mut self, items: Value) {
        self.push("GAME_INIT_RELIC", "initRelic", json!({"items":items}));
    }

    pub(super) fn gifts(&mut self, items: Vec<Value>) {
        if !items.is_empty() {
            self.push("GAME_INIT_GIFT", "initGift", json!({"items":items}));
        }
    }

    pub(super) fn support(&mut self, theme: &str, choices: Value, extra: i64) {
        let mut scene = json!({"id":startbuff_scene(theme),"choices":choices});
        if extra > 0 {
            scene["chance"] = json!(1 + extra);
            self.push("GAME_INIT_SUPPORT_MULTI", "initSupportMulti", json!({"scene":scene}));
        } else {
            self.push("GAME_INIT_SUPPORT", "initSupport", json!({"scene":scene}));
        }
    }

    pub(super) fn recruit(&mut self, groups: Vec<String>, team: Option<&str>) {
        self.push("GAME_INIT_RECRUIT_SET", "initRecruitSet", json!({"option":groups}));
        self.push("GAME_INIT_RECRUIT", "initRecruit", json!({"tickets":[],"showChar":[],"team":team}));
    }

    pub(super) fn finish(mut self, theme: &str) -> Vec<Value> {
        // 古堡与黑流的 step 追加在内容之后，其他主题保留首字段。
        number_steps(&mut self.0, !matches!(theme, "rogue_1" | "rogue_6"));
        self.0
    }
}

pub(super) fn normalize_mode_name(mode: &str) -> Option<&'static str> {
    match mode.trim().to_ascii_uppercase().as_str() {
        "EASY" | "1" => Some("EASY"),
        "NORMAL" | "2" => Some("NORMAL"),
        "MONTH_TEAM" | "5" => Some("MONTH_TEAM"),
        "CHALLENGE" | "6" => Some("CHALLENGE"),
        _ => None,
    }
}

pub(super) fn find_init_row<'a>(
    detail: &Record<'a>,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
) -> Option<Record<'a>> {
    let want = mode_id(mode);
    detail.records("Init").find(|row| {
        row.i64("ModeId") == Some(want)
            && if matches!(want, 1 | 2) {
                row.i64_or_zero("ModeGrade") == mode_grade
            } else {
                row.str("PredefinedId").unwrap_or("") == predefined.unwrap_or("")
            }
    })
}

pub(super) fn init_property(init: &Record<'_>, previous: Option<&Value>) -> Value {
    let hp = init.i64_or_zero("InitialHp");
    let max_hp = init.i64("InitialMaxHp").unwrap_or(hp);
    let gold = init.i64_or_zero("InitialGold");
    // InitialPopulation 在 MONTH_TEAM/CHALLENGE 行可为 null；回退到普通难度默认 6（推断）。
    let population = init.i64("InitialPopulation").unwrap_or(6);
    let capacity = init.i64("InitialSquadCapacity").unwrap_or(6);
    let shield = init.i64_or_zero("InitialShield");
    let level = previous.and_then(|p| p.field_i64("level")).unwrap_or(1);
    let exp = previous.and_then(|p| p.field_i64("exp")).unwrap_or(0);
    json!({
        "exp": exp,
        "level": level,
        "maxLevel": 10,
        "hp": { "current": hp, "max": max_hp },
        "gold": gold,
        "shield": shield,
        "capacity": capacity,
        "population": { "cost": 0, "max": population },
        "conPerfectBattle": 0,
    })
}

pub(super) fn equivalent_grade(detail: &Record<'_>, mode: &str, mode_grade: i64) -> i64 {
    super::common::mode_grades(detail, mode)
        .find(|(grade, _)| *grade == mode_grade)
        .and_then(|(_, row)| row.i64("EquivalentGrade"))
        .unwrap_or(mode_grade)
}

/// 归航信标的支援资格从历史关卡编号推断。
pub(super) fn has_reached_zone3(record: &Value) -> bool {
    let stage_cnt = some_or!(record.field_object("stageCnt"), return false);
    stage_cnt.keys().any(|key| {
        let (head, tail) = some_or!(key.split_once('_'), return false);
        if !head.starts_with("ro") || !head[2..].chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        let mut parts = tail.split('_');
        let kind = some_or!(parts.next(), return false);
        let zone_number = some_or!(parts.next().and_then(|n| n.parse::<i64>().ok()), return false);
        match kind {
            // ro<N>_n_2_5 / ro<N>_e_3_1：层号之后还有节点号。
            "n" | "e" => zone_number >= 2 && parts.next().is_some(),
            // ro<N>_b_3 / ro<N>_c_2：节点号就是层号。
            "b" | "c" => zone_number >= 2,
            _ => false,
        }
    })
}

pub fn ensure_outer_theme(
    state: &mut PlayerState,
    _pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    init: &Record<'_>,
) -> RuleResult {
    let existing = state.get(&["rlv2", "outer", theme]);
    let mut outer = existing
        .as_ref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut collect = outer.field_object("collect")
        .cloned()
        .unwrap_or_default();
    for key in [
        "relic",
        "capsule",
        "activeTool",
        "bgm",
        "pic",
        "chat",
        "band",
        "buff",
        "endBook",
        "mode",
        "recruitSet",
        "chatV2",
    ] {
        if !collect.contains_key(key) {
            collect.insert(key.to_string(), json!({}));
        }
    }
    let mut band = collect.field_object("band")
        .cloned()
        .unwrap_or_default();
    let band_refs = band_ref_rows(detail);
    let mut band_ids: Vec<String> = vec_strings(init, "InitialBandRelic");
    for (id, _) in &band_refs {
        if !band_ids.contains(id) {
            band_ids.push(id.clone());
        }
    }
    for id in band_ids {
        if theme == "rogue_6" {
            if let Some(gate) = development::band_gate(&id) {
                let open = buff_unlocked(
                    outer.get("buff").and_then(|buff| buff.get("unlocked")),
                    gate,
                );
                band.insert(id, json!({"state": i64::from(open), "progress":null}));
                continue;
            }
        }
        if band.contains_key(&id) {
            continue;
        }
        let level = band_refs
            .iter()
            .find(|(key, _)| key == &id)
            .map(|(_, row)| row.band_level)
            .unwrap_or(0);
        let unlocked = match theme {
            "rogue_1" => level == 0 && id == "rogue_1_band_1",
            "rogue_2" => level == 0 && !caerula_progress::conditionally_unlocked_band(&id),
            "rogue_3" => id == "rogue_3_band_1",
            "rogue_6" => level == 0 && !blackstream_progress::conditional_band(&id),
            _ => level == 0,
        };
        band.insert(id, json!({"state": i64::from(unlocked), "progress": null}));
    }
    collect.insert("band".into(), Value::Object(band));
    outer.insert("collect".into(), Value::Object(collect));

    outer
        .entry("bank".to_string())
        .or_insert_with(|| json!({ "show": false, "current": 0, "record": 0, "reward": {} }));
    outer
        .entry("bp".to_string())
        .or_insert_with(|| json!({ "point": 0, "reward": {} }));
    outer
        .entry("buff".to_string())
        .or_insert_with(|| json!({ "pointOwned": 0, "pointCost": 0, "unlocked": {}, "score": 0 }));
    outer
        .entry("mission".to_string())
        .or_insert_with(|| json!({ "updateId": "", "refresh": 0, "list": [] }));
    if !outer.contains_key("record") {
        let mut record = Map::new();
        record.insert("last".into(), json!(0));
        record.insert("stageCnt".into(), json!({}));
        record.insert("bandCnt".into(), json!({}));
        record.insert("bandGrade".into(), json!({}));
        outer.insert("record".into(), Value::Object(record));
    }

    state.set_value(&["rlv2", "outer", theme], Value::Object(outer))?;
    Ok(())
}

/// 只解析本次待选快照中的选项；优先按编号匹配，分队 ID 必须唯一。
pub(super) fn resolve_initial_relic<'a>(
    event: &'a Value,
    select: &str,
) -> Option<(&'a str, &'a Value)> {
    if select.is_empty() {
        return None;
    }
    let items = event["content"]["initRelic"]["items"].as_object()?;
    if let Some((key, item)) = items.get_key_value(select) {
        return Some((key.as_str(), item));
    }
    let mut matches = items.iter().filter(|(_, item)| item["id"].as_str() == Some(select));
    let (key, item) = matches.next()?;
    matches.next().is_none().then_some((key.as_str(), item))
}

pub(super) fn finish_mapped_opening(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    mut current: Value,
    mut player: Value,
    event: Value,
) -> RuleResult<Vec<Value>> {
    state.try_update(|candidate| {
        let pushes = if event["type"] == "GAME_INIT_TEAM" {
            let path = ["rlv2", "run", "mappedCharacter"];
            let character = crate::ext::ext_get(candidate, &path).or_bad_request("没有待加入的映射对象")?;
            current["troop"]["chars"]["1"] = character;
            crate::ext::ext_remove(candidate, &path)?;
            candidate.save_part("troop", current["troop"].take())?;
            Vec::new()
        } else {
            let pushes = grant_mode_relics(
                candidate, pkg, now, theme, &mut current, &mut player, &event,
            )?;
            for part in ["inventory", "module", "buff"] {
                candidate.set_value(&["rlv2", "current", part], current[part].take())?;
            }
            pushes
        };
        candidate.save_part("player", player)?;
        Ok(pushes)
    })
}

pub(super) fn grant_mode_relics(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    current: &mut Value,
    player: &mut Value,
    event: &Value,
) -> RuleResult<Vec<Value>> {
    let detail = pkg.rogue_detail(theme)
        .ok_or_else(|| RuleError::internal(format!("缺少集成战略主题内容 {theme}")))?;
    let items = event["content"]["initModeRelic"]["items"].as_array().or_internal("开局藏品列表缺失")?;
    let mut pushes = Vec::new();
    let mut grant = |id: &str, count: i64| -> RuleResult {
        pushes.extend(super::battle_reward::grant_reward_item(
            state, pkg, theme, &detail, player, current, &json!({"id":id,"count":count}), now,
        )?);
        Ok(())
    };
    for item in items {
        let id = item.as_str().filter(|id| !id.is_empty()).or_internal("开局藏品编号缺失")?;
        grant(id, 1)?;
        if theme == "rogue_2" {
            for buff in relic_buffs(pkg, theme, id)
                .into_iter()
                .flatten()
                .filter(|buff| buff.key == "immediate_reward")
            {
                if let Some(reward) = buff.text("id") {
                    grant(&reward, buff.num("count").unwrap_or(1.0) as i64)?;
                }
            }
        }
    }
    Ok(pushes)
}

pub(super) fn init_relic_items(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    init: &Record<'_>,
    mode: &str,
) -> Value {
    let ids = vec_strings(init, "InitialBandRelic");
    let band = state
        .get(&["rlv2", "outer", theme, "collect", "band"])
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let band_refs = band_ref_rows(detail);
    let special = theme == "rogue_2" && matches!(mode, "MONTH_TEAM" | "CHALLENGE");
    let available = |id: &str| {
        if special && !band_refs.iter().any(|(key, row)| key == id && row.band_level > 0) {
            return true;
        }
        band.is_empty() || band.get(id).and_then(|row| row["state"].as_i64()) == Some(1)
    };
    let mut max_level = std::collections::HashMap::<&str, i64>::new();
    for (id, row) in &band_refs {
        if !row.normal_band_id.is_empty() && available(id) && ids.contains(id) {
            max_level.entry(&row.normal_band_id)
                .and_modify(|level| *level = (*level).max(row.band_level))
                .or_insert(row.band_level);
        }
    }
    band_options(ids.into_iter().filter_map(|id| {
        match (theme, mode, id.as_str()) {
            ("rogue_4", "NORMAL", "rogue_4_band_26" | "rogue_4_band_27")
            | ("rogue_5", _, "rogue_5_band_4") => return None,
            ("rogue_5", _, "rogue_5_band_3") => {
                let upgrade = training_effects::account_band(state, pkg, theme, &id);
                return Some(upgrade.map(str::to_owned).unwrap_or(id));
            }
            _ => {}
        }
        if !available(&id) {
            return None;
        }
        if theme == "rogue_4" && mode == "NORMAL" && id == "rogue_4_band_20" {
            let unlocked = state.get(&["rlv2", "outer", theme, "buff", "unlocked"]);
            return Some(if buff_unlocked(unlocked.as_ref(), "rogue_4_outbuff_75") {
                "rogue_4_band_27".to_owned()
            } else if buff_unlocked(unlocked.as_ref(), "rogue_4_outbuff_65") {
                "rogue_4_band_26".to_owned()
            } else {
                id
            });
        }
        if !band.is_empty() {
            let row = band_refs.iter().find(|(key, _)| key == &id);
            if let Some((_, row)) = row {
                if max_level.get(row.normal_band_id.as_str()).is_some_and(|&top| row.band_level != top) {
                    return None;
                }
            }
        }
        Some(id)
    }))
}

pub(super) fn init_gift_items(pkg: &Package, theme: &str, legacy: &[String]) -> Vec<Value> {
    let mut order: Vec<String> = Vec::new();
    let mut counts: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for id in legacy {
        let buffs = some_or!(relic_buffs(pkg, theme, id), continue);
        for buff in buffs {
            if buff.key != "init_gift" {
                continue;
            }
            let (Some(item), Some(count)) = (buff.text("id"), buff.num("count")) else {
                continue;
            };
            let count = count as i64;
            if count <= 0 {
                continue;
            }
            if !counts.contains_key(&item) {
                order.push(item.clone());
            }
            *counts.entry(item).or_insert(0) += count;
        }
    }
    order
        .into_iter()
        .map(|id| {
            let count = counts.get(&id).copied().unwrap_or(1);
            json!({ "id": id, "count": count })
        })
        .collect()
}

/// 客户端按 ExploreTools 的原始键序展示与选择探索工具。
pub(super) fn challenge_explore_tool_items(detail: &Record<'_>, mode: &str) -> Option<Value> {
    if mode != "CHALLENGE" {
        return None;
    }
    let ids = detail.records("ExploreTools")
        .filter_map(|row| row.nonempty_str("Key").map(str::to_owned));
    let items = band_options(ids);
    items.as_object().is_some_and(|items| !items.is_empty()).then_some(items)
}

pub(super) fn pick_band_grant(
    pkg: &Package,
    theme: &str,
    relic_id: &str,
    now: i64,
    select: &str,
    pool_config: Option<&RunPoolConfig>,
) -> String {
    let detail = some_or!(pkg.rogue_detail(theme), return relic_id.to_string());
    let relics = some_or!(detail.list("Relics"), return relic_id.to_string());
    let prefix = format!("{relic_id}_");
    let mut variants: Vec<String> = Vec::new();
    for entry in relics.records() {
        let key = some_or!(entry.str("Key"), continue);
        let suffix = some_or!(key.strip_prefix(&prefix), continue);
        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            variants.push(key.to_string());
        }
    }
    if variants.is_empty() {
        return relic_id.to_string();
    }
    variants.sort();
    let mut rng = SeededRng::new(seed(now, theme, select));
    let Some(picked) = pool_index(&mut rng, &variants, pool_config, PoolKind::BandVariant) else {
        return relic_id.to_string();
    };
    variants
        .get(picked.min(variants.len() - 1))
        .cloned()
        .unwrap_or_else(|| relic_id.to_string())
}

/// 除 DicePredefines 外，内容包只提供模块常量与候选池，未提供完整初值。
pub(super) fn module_state(
    pkg: &Package,
    theme: &str,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
    unlocked: Option<&Value>,
) -> Value {
    let Some(module) = pkg.rogue_module(theme) else {
        return json!({});
    };
    let mut out = Map::new();
    if module.table("SanCheck").is_some() {
        // 满灯火为 100，抓包中的 70 已扣除难度惩罚。
        out.insert("san".into(), json!({ "sanity": 100 }));
    }
    if let Some(dice) = module.table("Dice") {
        // 官方 createGame 2/2：predefine 1 + 已解锁 outbuff 的 display_dice_point。
        let count = dice_predefine_count(&dice, mode, mode_grade, predefined)
            + unlocked_dice_points(pkg, theme, unlocked);
        out.insert("dice".into(), json!({ "id": "", "count": count }));
    }
    if module.table("Chaos").is_some() {
        out.insert(
            "chaos".into(),
            json!({
                "value": 0,
                "level": 0,
                "curMaxValue": sami_chaos::initial_threshold(pkg, mode, mode_grade, predefined),
                "chaosList": [],
                "predict": "",
                "deltaChaos": { "dValue": 0, "preLevel": 0, "afterLevel": 0, "dChaos": [] },
                "lastBattleGain": 0,
            }),
        );
    }
    if module.table("TotemBuff").is_some() {
        out.insert(
            "totem".into(),
            json!({ "totemPiece": [], "predictTotemId": "" }),
        );
    }
    if module.table("Vision").is_some() {
        out.insert("vision".into(), json!({ "value": 0, "isMax": false }));
    }
    if let Some(fragment) = module.table("Fragment") {
        let limit = fragment.table("ModuleConsts")
            .and_then(|row| row.i64("LimitWeightThresholdValue")).unwrap_or(5);
        out.insert(
            "fragment".into(),
            json!({
                "totalWeight": 0,
                "limitWeight": limit,
                "overWeight": limit * 3 / 2,
                "fragments": {},
                "troopWeights": {},
                "troopCarry": [],
                "currInspiration": null,
            }),
        );
    }
    if module.table("Disaster").is_some() {
        out.insert(
            "disaster".into(),
            json!({ "curDisaster": null, "disperseStep": 0 }),
        );
    }
    if module.table("NodeUpgrade").is_some() {
        out.insert("nodeUpgrade".into(), json!({ "nodeTypeInfoMap": {} }));
    }
    if module.table("Copper").is_some() {
        out.insert("copper".into(), jiyuan_copper::projection());
    }
    if module.table("Wrath").is_some() {
        out.insert("wrath".into(), json!({ "wraths": [], "newWrath": -1 }));
    }
    if module.table("Sky").is_some() {
        out.insert("sky".into(), json!({"zones": {}}));
    }
    if module.table("GridZone").is_some() {
        out.insert(
            "gridZone".into(),
            json!({ "zones": {}, "stepRemain": 0, "needConfirmStepZero": false }),
        );
    }
    if module.table("Weather").is_some() {
        out.insert(
            "weather".into(),
            json!({
                "currentMain": "",
                "currentSub": "",
                "eye": "",
                "effectArea": {},
                "weatherStep": 0,
            }),
        );
    }
    if module.table("Scrap").is_some() {
        out.insert(
            "scrap".into(),
            json!({
                "activeVehicle": { "isWalk": true },
                "inventory": {},
                "limit": 10,
            }),
        );
    }
    Value::Object(out)
}

fn dice_predefine_count(
    dice: &Record<'_>,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
) -> i64 {
    let want = mode_id(mode);
    dice.records("DicePredefines")
        .find(|row| {
            row.i64("ModeId") == Some(want)
                && row.i64_or_zero("ModeGrade") == mode_grade
                && row.str("PredefinedId").unwrap_or("") == predefined.unwrap_or("")
        })
        .and_then(|row| row.i64("InitialDiceCount"))
        .unwrap_or(1)
}

pub(super) fn buff_unlocked(unlocked: Option<&Value>, buff_id: &str) -> bool {
    let map = some_or!(unlocked.and_then(Value::as_object), return false);
    match map.get(buff_id) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(num)) => num.as_i64().unwrap_or(1) > 0,
        Some(_) => true,
    }
}

fn unlocked_dice_points(pkg: &Package, theme: &str, unlocked: Option<&Value>) -> i64 {
    if theme != "rogue_2" {
        return 0;
    }
    development::theme_display_values(pkg, theme, unlocked, "display_dice_point").sum()
}

pub(super) fn startbuff_scene(theme: &str) -> String {
    let num = theme.strip_prefix("rogue_").unwrap_or("1");
    if num == "1" {
        "scene_startbuff_enter".to_string()
    } else {
        format!("scene_ro{num}_startbuff_enter")
    }
}

pub(super) fn startbuff_choices(
    _pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Value {
    let mut candidates: Vec<_> = detail.records("Choices")
        .filter_map(|entry| entry.str("Key"))
        .filter(|key| key.contains("startbuff"))
        .filter(|key| {
            theme != "rogue_6" || key.rsplit('_').next()
                .and_then(|n| n.parse::<i64>().ok())
                .is_some_and(|n| n <= 6)
        })
        .map(str::to_owned)
        .collect();
    candidates.sort();
    let picked = pick_pool_n(
        seed(now, theme, "startbuff"),
        &candidates,
        3,
        pool_config,
        PoolKind::StartBuff,
    );
    Value::Object(picked.into_iter().map(|id| (id, json!(1))).collect())
}

pub(super) fn sync_months(
    outer: &mut Value,
    detail: &Record<'_>,
    available: impl Fn(&Record<'_>) -> bool,
) {
    let valid: Vec<_> = dtnext_data::record::key_values(detail.list("MonthSquad"))
        .filter_map(|(id, row)| available(&row).then_some(id))
        .collect();
    if !outer["monthTeam"].is_object() {
        outer["monthTeam"] = json!({"reward":{},"mission":{}});
    }
    outer["monthTeam"]["valid"] = json!(valid);
}

#[derive(Clone, Copy)]
pub(super) enum Predefined {
    Phantom,
    Caerula,
}

impl Predefined {
    fn assign_rewards(
        self,
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        now: i64,
        definition: &Record<'_>,
        key: &str,
    ) -> RuleResult<Vec<Value>> {
        let rewards = definition
            .list(key)
            .map(|list| RewardBundle::from_list(pkg, list))
            .unwrap_or_default();
        let granted = (pkg.services.grant)(state, pkg, now, &rewards)?;
        if matches!(self, Self::Phantom) {
            return Ok(granted.reward_items);
        }
        Ok(rewards
            .iter()
            .map(|r| json!({"id":r.id,"count":r.count,"type":r.item_type}))
            .collect())
    }

    pub(super) fn settle_challenge(
        self,
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        now: i64,
        outer: &mut Value,
        id: &str,
        challenge: &Record<'_>,
        progress: Value,
    ) -> RuleResult<Option<Value>> {
        let before = super::common::challenge_completed(outer, id);
        let complete = !before
            && progress[0]
                .as_i64()
                .zip(progress[1].as_i64())
                .is_some_and(|(value, target)| target > 0 && value >= target);
        let items = if complete {
            let items = self.assign_rewards(state, pkg, now, challenge, "Rewards")?;
            outer["challenge"]["reward"][id] = json!(1);
            outer["challenge"]["grade"][id] = json!(2);
            items
        } else {
            Vec::new()
        };
        if matches!(self, Self::Caerula) {
            super::caerula_modes::sync_outer(pkg, outer, now);
        }
        let progress = if before { Value::Null } else { progress };
        let tasks = if progress.is_null() {
            Vec::new()
        } else {
            vec![json!({"taskId":challenge.str("DefaultTaskId"),"progress":progress})]
        };
        Ok(Some(
            json!({"items":items,"before":before,"complete":complete,"tasks":tasks,
            "score":0,"isHighScore":false,"mission":{"before":before,"complete":complete,"process":progress}}),
        ))
    }

    pub(super) fn settle_month_team(
        self,
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        now: i64,
        outer: &mut Value,
        id: &str,
        row: &Record<'_>,
        reached: i64,
        points: i64,
        reward_cap: impl FnOnce() -> Option<i64>,
    ) -> RuleResult<Option<Value>> {
        let target = row
            .str("ZoneId")
            .and_then(|id| id.strip_prefix("zone_"))
            .and_then(|id| id.parse::<i64>().ok())
            .unwrap_or(3);
        if reached > 0 {
            if let Some(chat) = row.nonempty_str("ChatId") {
                let previous = outer["collect"]["chat"][chat].i64_or_zero();
                outer["collect"]["chat"][chat] = json!(previous.max(reached));
            }
        }
        if matches!(self, Self::Caerula) {
            super::caerula_modes::sync_outer(pkg, outer, now);
        }
        let before = outer["monthTeam"]["reward"][id].as_i64() == Some(1);
        let complete = !before && reached >= target;
        let mut to = points;
        let items = if complete {
            let items = self.assign_rewards(state, pkg, now, row, "Items")?;
            outer["monthTeam"]["reward"][id] = json!(1);
            if let Some(cap) = reward_cap() {
                to = points
                    .saturating_add(row.i64_or_zero("TokenRewardNum"))
                    .min(cap)
                    .max(points);
            }
            items
        } else {
            Vec::new()
        };
        Ok(Some(
            json!({"bp":{"cnt":to-points,"from":points,"to":to},"gp":0,"items":items,
            "mission":{"before":before,"complete":complete,"process":[reached,target]}}),
        ))
    }
}
