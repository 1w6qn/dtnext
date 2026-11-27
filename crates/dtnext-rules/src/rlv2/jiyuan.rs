//! 界园剧情路线：剧情资格、藏品、秉烛事件与隐藏层编队沿实况推进。
use super::*;
use std::collections::BTreeSet;

const THEME: &str = "rogue_5";
pub(super) const CANDLE: &str = "rogue_5_candle_1";
const INK: &str = "rogue_5_relic_final_3";
const STELE: &str = "rogue_5_relic_final_4";
const SUI_BODY: &str = "enemy_2119_dyshhj_2";
const BODY_HP: &[&str] = &["rlv2", "run", "jiyuanBodyHp"];
const BOARD: &str = "rogue_5_relic_final_2";
const PAINT: &str = "rogue_5_relic_final_1";
const BOX: &str = "rogue_5_relic_final_5";
const SCROLL: &str = "rogue_5_relic_final_6";
const GUIDED: i64 = 4;
const NON_GUIDED: i64 = 5;
const CAMP: i64 = 524_288;
const DUEL: i64 = 262_144;

pub(crate) fn record_ending(state: &mut PlayerState, brief: &Value) -> Result<(), RuleError> {
    if let Some(ending) = brief["ending"].as_str().filter(|id| !id.is_empty()) {
        crate::ext::ext_set_i64(state, &["rlv2", "jiyuanEndings", ending], 1)?;
        crate::ext::ext_set_i64(state, &["rlv2", "jiyuanEndings", "any"], 1)?;
    }
    Ok(())
}

fn ended(state: &mut PlayerState, ending: &str) -> bool {
    if crate::ext::ext_get_i64(state, &["rlv2", "jiyuanEndings", ending]) == Some(1) {
        return true;
    }
    // 导入档可能已有官服结局记录，但没有服务端的训练快照。
    let rows = state.get(&["rlv2", "outer", THEME, "record", "history"]);
    rows.as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|row| {
            let row = row.get("brief").unwrap_or(row);
            row["success"].as_i64() == Some(1)
                && row["ending"].as_str().is_some_and(|id| {
                    id.starts_with("ro5_ending_") && (ending == "any" || ending == id)
                })
        })
}

fn has(current: &Value, relic: &str) -> bool {
    super::blackstream::has_relic(current, relic)
}

pub(super) fn candled(char: &Value) -> bool {
    char["charBuff"]
        .as_array()
        .is_some_and(|buffs| buffs.iter().any(|buff| buff.as_str() == Some(CANDLE)))
}

fn stash_available(current: &Value) -> bool {
    current
        .pointer("/inventory/stashRecruit")
        .and_then(Value::as_array)
        .is_some_and(|stash| !stash.is_empty())
}

pub(super) fn show_choice(state: &mut PlayerState, current: &Value, choice: &str) -> bool {
    match choice {
        "choice_ro5_camp1_3" | "choice_ro5_camp2_3" => {
            crate::ext::ext_get_i64(state, &["rlv2", "run", "jiyuanBorrowed"]).is_none()
                && current
                    .pointer("/troop/chars")
                    .and_then(Value::as_object)
                    .is_some_and(|chars| chars.values().any(|ch| !candled(ch)))
        }
        "choice_ro5_camp1_2" | "choice_ro5_camp2_2" => learned(state, "rogue_5_outbuff_9"),
        "choice_ro5_scout_1" | "choice_ro5_scout_3" => learned(state, "rogue_5_outbuff_7"),
        "choice_ro5_end1_1" | "choice_ro5_end1_2" => !has(current, SCROLL),
        "choice_ro5_end1_3" | "choice_ro5_end1_4" => has(current, SCROLL),
        "choice_ro5_scout_4" => has(current, BOX) && !has(current, PAINT) && !has(current, SCROLL),
        "choice_ro5_scout_5" => has(current, BOX) && has(current, SCROLL),
        _ => true,
    }
}

pub(super) fn borrow_candle(state: &mut PlayerState) -> Result<(), RuleError> {
    let key = ["rlv2", "run", "jiyuanBorrowed"];
    if crate::ext::ext_get_i64(state, &key).is_some() {
        return Err(RuleError::bad_request("本次探索已借用司岁台库存"));
    }
    crate::ext::ext_set_i64(state, &key, 1).map(drop)
}

pub(super) fn choice_condition(current: &Value, player: &Value, choice: &str) -> Option<bool> {
    Some(match choice {
        "choice_ro5_end1_1" => has(current, STELE) && !has(current, SCROLL),
        "choice_ro5_end1_2" => !has(current, SCROLL),
        "choice_ro5_end1_3" => has(current, STELE) && has(current, SCROLL),
        "choice_ro5_end1_4" => has(current, SCROLL),
        "choice_ro5_camp1_1"
        | "choice_ro5_camp2_1"
        | "choice_ro5_portal2_2"
        | "choice_ro5_portal3_2"
        | "choice_ro5_portal4_2"
        | "choice_ro5_portal5_2"
        | "choice_ro5_portal6_2"
        | "choice_ro5_portalboss_2" => stash_available(current),
        "choice_ro5_camp1_5" | "choice_ro5_camp2_5" => {
            has(current, BOARD) && !has(current, SCROLL) && !has(current, PAINT)
        }
        "choice_ro5_end2_1" => current
            .pointer("/troop/chars")
            .and_then(Value::as_object)
            .is_some_and(|chars| chars.values().any(candled)),
        "choice_ro5_scout_3" => {
            player
                .pointer("/property/hp/current")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                > 1
                && current
                    .pointer("/troop/chars")
                    .and_then(Value::as_object)
                    .is_some_and(|chars| chars.values().any(|ch| !candled(ch)))
        }
        "choice_ro5_scout_4" | "choice_ro5_scout_5" => has(current, BOX) && !has(current, PAINT),
        "choice_ro5_scout_6" => {
            !has(current, SCROLL)
                && current
                    .pointer("/troop/expeditionDetails")
                    .and_then(Value::as_object)
                    .is_some_and(|rows| rows.values().any(|v| v.as_i64() == Some(GUIDED)))
        }
        "choice_ro5_bosslokk_1" => current
            .pointer("/troop/chars")
            .and_then(Value::as_object)
            .is_some_and(|chars| chars.values().filter(|ch| candled(ch)).count() >= 5),
        "choice_ro5_bosslokk_3" => {
            player
                .pointer("/property/hp/max")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                >= 15
        }
        "choice_ro5_bosslokk_4" => {
            player
                .pointer("/property/hp/current")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                > 3
        }
        _ => return None,
    })
}

pub(super) fn scene_options(scene: &str) -> Option<Vec<String>> {
    let (stem, opts): (&str, &[u8]) = match scene {
        "scene_ro5_end1_enter" => ("end1", &[1, 2, 3, 4]),
        "scene_ro5_end2_enter" => ("end2", &[1]),
        "scene_ro5_end2_1" => ("end2", &[2]),
        "scene_ro5_end3_enter" => ("end3", &[1]),
        "scene_ro5_bosslokk_enter" => ("bosslokk", &[1, 3, 4, 5]),
        "scene_ro5_bosslokk_1" => ("bosslokk", &[2]),
        "scene_ro5_bosslokk_2" | "scene_ro5_bosslokk_3" => {
            return Some(vec!["choice_leave".into()]);
        }
        "scene_ro5_heaven3_enter" => {
            return Some(vec!["choice_ro5_heaven3_1".into(), "choice_leave".into()]);
        }
        "scene_ro5_heaven3_1"
        | "scene_ro5_camp1_1"
        | "scene_ro5_camp2_1"
        | "scene_ro5_end1_1"
        | "scene_ro5_end1_2"
        | "scene_ro5_end3_1" => return Some(vec!["choice_leave".into()]),
        "scene_ro5_scout_enter" => ("scout", &[1, 2, 3, 4, 5]),
        "scene_ro5_chest_enter" => ("chest", &[1, 2]),
        "scene_ro5_chest_1" => return Some(vec!["choice_leave".into()]),
        "scene_ro5_scout_4" => ("scout", &[6]),
        "scene_ro5_scout_1" | "scene_ro5_scout_2" | "scene_ro5_scout_3" | "scene_ro5_scout_5"
        | "scene_ro5_scout_6" => return Some(vec!["choice_leave".into()]),
        "scene_ro5_camp1_enter" => ("camp1", &[1, 2, 3, 4, 5]),
        "scene_ro5_camp2_enter" => ("camp2", &[1, 2, 3, 4, 5]),
        "scene_ro5_sala1_enter" => ("sala1", &[1, 3, 4]),
        "scene_ro5_sala2_enter" => ("sala2", &[1, 3, 4]),
        "scene_ro5_sala1_1" => ("sala1", &[2]),
        "scene_ro5_sala2_1" => ("sala2", &[2]),
        "scene_ro5_sala1_3" => ("sala1", &[5]),
        "scene_ro5_sala2_3" => ("sala2", &[5]),
        "scene_ro5_portal1_enter" => ("portal1", &[1, 3]),
        "scene_ro5_portal1_1" => ("portal1", &[2]),
        "scene_ro5_portal1_2" => ("portal1", &[4]),
        "scene_ro5_portal3_enter" => ("portal3", &[1, 2, 5]),
        "scene_ro5_portal3_1" => ("portal3", &[3]),
        "scene_ro5_portal3_2" => ("portal3", &[4]),
        "scene_ro5_portal3_3" => ("portal3", &[6]),
        "scene_ro5_portalboss_enter" => ("portalboss", &[1, 2]),
        "scene_ro5_portalboss_1" => ("portalboss", &[3]),
        "scene_ro5_portalboss_2" => ("portalboss", &[4]),
        _ => return None,
    };
    Some(
        opts.iter()
            .map(|n| format!("choice_ro5_{stem}_{n}"))
            .collect(),
    )
}

pub(super) fn scene(
    state: &mut PlayerState,
    current: &Value,
    zone: i64,
    node: &str,
    kind: i64,
) -> Option<&'static str> {
    let key = zone.to_string();
    let sky = current.pointer(&format!("/module/sky/zones/{key}"));
    let sky_kind = sky.and_then(|data| data["nodes"][node]["evtType"].as_str());
    match (zone, kind, sky_kind) {
        (5, EV_STORY, _) => Some("scene_ro5_end1_enter"),
        (6, EV_STORY, _) => Some("scene_ro5_end2_enter"),
        (7, EV_STORY, _) => Some("scene_ro5_end3_enter"),
        (1, EV_PORTAL, _) => Some("scene_ro5_portal1_enter"),
        (4, EV_PORTAL, _) => Some("scene_ro5_portal3_enter"),
        (7, EV_PORTAL, _) => Some("scene_ro5_portalboss_enter"),
        (3, DUEL, _) => Some("scene_ro5_sala1_enter"),
        (_, DUEL, _) => Some("scene_ro5_sala2_enter"),
        (2, CAMP, _) if node.ends_with('0') => Some("scene_ro5_camp1_enter"),
        (_, CAMP, _) => Some("scene_ro5_camp2_enter"),
        (_, EV_EXPEDITION, _) => Some("scene_ro5_scout_enter"),
        (_, EV_WISH, _) => Some("scene_ro5_chest_enter"),
        (_, _, Some("TRIAL_GATE"))
            if sky.and_then(|data| data["id"].as_str()) == Some("zone_sky_1")
                && !has(current, BOARD)
                && ended(state, "ro5_ending_2") =>
        {
            Some("scene_ro5_bosslokk_enter")
        }
        (_, _, Some("INCIDENT_BOSS_ONLY"))
            if !has(current, INK) && !has(current, STELE) && ended(state, "ro5_ending_1") =>
        {
            Some("scene_ro5_heaven3_enter")
        }
        // 未开放的剧情节点仍可离开，不能从普通场景池抽出剧情取物选项。
        (_, _, Some("TRIAL_GATE" | "INCIDENT_BOSS_ONLY")) => Some("scene_ro5_bosslokk_3"),
        _ => None,
    }
}

pub(super) fn next_floor(current: &Value, zone: i64) -> i64 {
    if zone == 5 && has(current, SCROLL) {
        7
    } else {
        zone + 1
    }
}

pub(super) fn continues(current: &Value, zone: i64) -> bool {
    zone == 5 && (has(current, PAINT) || has(current, SCROLL))
}

pub(super) fn prepare_floor(state: &mut PlayerState, current: &Value, map: &mut Value, zone: i64) {
    let scout_unlocked = learned(state, "rogue_5_outbuff_7");
    let duel_unlocked = learned(state, "rogue_5_outbuff_8");
    let Some(nodes) = map["zones"][zone.to_string()]["nodes"].as_object_mut() else {
        return;
    };
    for node in nodes.values_mut() {
        if zone == 5 && has(current, SCROLL) && node["zone_end"].as_bool() == Some(true) {
            node["stage"] = json!("ro5_b_4_b");
        }
        if zone == 4
            && node["type"].as_i64() == Some(EV_EXPEDITION)
            && !scout_unlocked
            && !has(current, BOX)
        {
            node["type"] = json!(EV_REST);
        }
        if duel_unlocked
            && matches!(zone, 3 | 4)
            && node["pos"]["x"].as_i64() == Some(1)
            && node["pos"]["y"].as_i64() == Some(1)
        {
            node["type"] = json!(DUEL);
            if let Some(map_node) = node.as_object_mut() {
                map_node.remove("stage");
            }
        }
    }
}

fn learned(state: &mut PlayerState, skill: &str) -> bool {
    let unlocked = state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]);
    buff_unlocked(unlocked.as_ref(), skill)
}

pub(super) fn choice_battle(choice: &str) -> bool {
    matches!(
        choice,
        "choice_ro5_camp1_2"
            | "choice_ro5_camp2_2"
            | "choice_ro5_camp1_5"
            | "choice_ro5_camp2_5"
            | "choice_ro5_sala1_2"
            | "choice_ro5_sala2_2"
            | "choice_ro5_sala1_5"
            | "choice_ro5_sala2_5"
    )
}

pub(super) fn choice_stage(
    pkg: &Package,
    choice: &str,
    current: &Value,
    now: i64,
    event: &str,
) -> Result<Option<String>, RuleError> {
    match choice {
        "choice_ro5_camp1_5" | "choice_ro5_camp2_5" => Ok(Some("ro5_dv_5".into())),
        "choice_ro5_sala1_2" => Ok(Some("ro5_duel_1".into())),
        "choice_ro5_sala2_2" => Ok(Some("ro5_duel_2".into())),
        "choice_ro5_sala1_5" => Ok(Some("ro5_duel_3".into())),
        "choice_ro5_sala2_5" => Ok(Some("ro5_duel_4".into())),
        "choice_ro5_camp1_2" | "choice_ro5_camp2_2" => {
            let id_list = pkg
                .record(RLV2_TABLE, RLV2_MODULES, THEME)
                .and_then(|row| row.table("Candle"))
                .and_then(|row| row.list("CandleBattleStageIdList"))
                .ok_or_else(|| RuleError::internal("明烛试炼关卡配置缺失"))?;
            let double = current
                .pointer("/player/cursor/zone")
                .and_then(Value::as_i64)
                .unwrap_or(1)
                >= 4;
            let stages: Vec<_> = (0..id_list.len())
                .filter_map(|i| id_list.str(i))
                .filter(|id| id.ends_with("_b") == double)
                .collect();
            if stages.is_empty() {
                return Err(RuleError::internal("明烛试炼关卡池为空"));
            }
            let mut rng = SeededRng::new(seed(now, THEME, &format!("candleTrial|{event}")));
            Ok(Some(stages[rng_below(&mut rng, stages.len())].to_owned()))
        }
        _ => Ok(None),
    }
}

pub(super) fn duel(stage: &str) -> bool {
    matches!(
        stage,
        "ro5_duel_1" | "ro5_duel_2" | "ro5_duel_3" | "ro5_duel_4"
    )
}

pub(super) fn trial(stage: &str) -> bool {
    stage.starts_with("ro5_fs_")
}

pub(super) fn queued_stage(stage: &str) -> bool {
    stage == "ro5_dv_5" || trial(stage) || duel(stage)
}

pub(super) fn enemy_hp_info(state: &mut PlayerState) -> Value {
    let ratio = crate::ext::ext_get(state, BODY_HP).and_then(|value| value.as_f64());
    match ratio {
        Some(ratio) => json!({SUI_BODY: ratio}),
        None => json!({}),
    }
}

pub(super) fn settle_stele(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    fled_or_killed: bool,
    hp: Option<f64>,
    now: i64,
) -> Result<(), RuleError> {
    if !fled_or_killed && hp.is_none() {
        return Ok(());
    }
    let Some(constants) = detail.table("GameConst") else {
        return Ok(());
    };
    if constants.str("SpecialTrapId") != Some(SUI_BODY) {
        return Ok(());
    }
    let Some(stele) = constants.str("TrapRewardRelicId") else {
        return Ok(());
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(());
    };
    if has(&current, stele) {
        return Ok(());
    }
    let Some(ink) = current["inventory"]["relic"]
        .as_object()
        .and_then(|relics| {
            relics
                .iter()
                .find(|(_, relic)| relic["id"].as_str() == Some(INK))
                .map(|(key, _)| key.clone())
        })
    else {
        return Ok(());
    };
    if !fled_or_killed {
        if let Some(hp) = hp.filter(|v| v.is_finite() && (0.0..=1.0).contains(v)) {
            crate::ext::ext_set(state, BODY_HP, json!(hp))?;
        }
        return Ok(());
    }
    crate::ext::ext_remove(state, BODY_HP)?;
    gain_exploration_relic(state, pkg, &mut current, THEME, stele, now)?;
    current["inventory"]["relic"]
        .as_object_mut()
        .unwrap()
        .remove(&ink);
    state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &ink])?;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].take(),
    )?;
    Ok(())
}

pub(super) fn battle_rewards(
    detail: &Record<'_>,
    stage: &str,
    kills: i64,
    now: i64,
    battle: &str,
) -> Vec<Value> {
    let reward = |index: usize, id: &str, count: i64| json!({"index": index, "done": 0, "items": [{"id": id, "count": count, "sub": 0}]});
    if stage == "ro5_dv_5" {
        return vec![reward(0, PAINT, 1)];
    }
    if trial(stage) || stage.starts_with("ro5_duel_") {
        return Vec::new();
    }
    let mut rng = SeededRng::new(seed(now, THEME, &format!("battle-reward|{battle}")));
    // 内容包没有战斗源石锭掉落表；基础经济沿用参考实现的曲线，留存券仍走正常招募。
    let cap = (14 + kills.clamp(0, 40) / 10 * 5).min(30);
    let gold = 5 + rng_below(&mut rng, (cap - 4) as usize) as i64;
    let mut rewards = vec![reward(0, "rogue_5_gold", gold)];
    let tickets: Vec<_> = item_pool(detail, THEME, "ticket")
        .into_iter()
        .filter(|id| {
            id.strip_prefix("rogue_5_recruit_ticket_")
                .is_some_and(|id| {
                    matches!(
                        id,
                        "pioneer"
                            | "warrior"
                            | "tank"
                            | "sniper"
                            | "medic"
                            | "support"
                            | "caster"
                            | "special"
                    )
                })
        })
        .collect();
    if !tickets.is_empty() {
        rewards.push(reward(1, &tickets[rng_below(&mut rng, tickets.len())], 1));
    }
    rewards
}

pub(super) fn is_sky_shop(current: &Value, zone: &str, node: &str) -> bool {
    current
        .pointer(&format!("/module/sky/zones/{zone}/nodes/{node}/evtType"))
        .and_then(Value::as_str)
        == Some("SHOP")
}

pub(super) fn sky_shop(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
    zone: &str,
    node: &str,
    now: i64,
) -> Result<Value, RuleError> {
    if let Some(shop) = crate::ext::ext_get(state, &["rlv2", "run", "jiyuanShops", zone, node]) {
        return Ok(shop);
    }
    let visited = ["rlv2", "run", "jiyuanShopVisited"];
    let first = crate::ext::ext_get_i64(state, &visited).is_none();
    crate::ext::ext_set_i64(state, &visited, 1)?;
    let event_index = next_event_index(state)?;
    let mut shop = build_shop_content(
        state,
        detail,
        pkg,
        current,
        THEME,
        zone.parse().unwrap_or_default(),
        &Value::Null,
        &[],
        now,
        event_index,
        0,
        None,
    );
    let mut goods = Vec::new();
    let good = |index: &str, item: &str, price: i64| {
        json!({
            "index": index, "itemId": item, "count": 1, "priceId": "rogue_5_hp",
            "priceCount": price, "origCost": price, "displayPriceChg": false
        })
    };
    if first {
        if ended(state, "any") && !has(current, BOX) {
            goods.push(good("g_final", BOX, 5));
        }
        goods.push(good("g_tower", "rogue_5_relic_legacy_164", 3));
    }
    if let Some(item) = shop["goods"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["itemId"].as_str())
        .find(|id| id.contains("_relic_") && !id.contains("_final_") && !has(current, id))
    {
        goods.push(good("g_relic", item, 3));
    }
    goods.push(good("g_coupon", "rogue_5_divinationkit", 2));
    shop["goods"] = json!(goods);
    shop["canBattle"] = json!(false);
    shop["hasBoss"] = json!(false);
    shop["showRefresh"] = json!(false);
    shop["refreshCnt"] = json!(0);
    shop["bank"] =
        json!({"open": false, "canPut": false, "canWithdraw": false, "withdraw": 0, "cost": 0});
    save_sky_shop(state, zone, node, &shop)?;
    Ok(shop)
}

pub(super) fn save_sky_shop(
    state: &mut PlayerState,
    zone: &str,
    node: &str,
    shop: &Value,
) -> Result<(), RuleError> {
    crate::ext::ext_set(
        state,
        &["rlv2", "run", "jiyuanShops", zone, node],
        shop.clone(),
    )
    .map(drop)
}

pub(super) fn expedition_choice(
    state: &mut PlayerState,
    pkg: &Package,
    mut current: Value,
    choice: Option<&str>,
    leave: bool,
) -> Result<(), RuleError> {
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("界园内容包缺失"))?;
    let mut player = current["player"].clone();
    let pending = player["pending"]
        .as_array_mut()
        .ok_or_else(|| RuleError::bad_request("没有待处理的先行一步"))?;
    let id = pending
        .first()
        .filter(|event| event["type"].as_str() == Some("EXPEDITION"))
        .and_then(|event| event.pointer("/content/expedition/_choiceId"))
        .and_then(Value::as_str)
        .ok_or_else(|| RuleError::bad_request("没有待处理的先行一步"))?
        .to_owned();
    let guided = matches!(id.as_str(), "choice_ro5_scout_4" | "choice_ro5_scout_5");
    if !matches!(
        id.as_str(),
        "choice_ro5_scout_1" | "choice_ro5_scout_3" | "choice_ro5_scout_4" | "choice_ro5_scout_5"
    ) {
        return Err(RuleError::bad_request("无效的先行一步选项"));
    }
    pending.remove(0);
    if !leave {
        let inst = choice
            .filter(|inst| current["troop"]["chars"].get(inst).is_some())
            .ok_or_else(|| RuleError::bad_request("请选择本局已招募干员"))?;
        if current["troop"]["expeditionDetails"].get(inst).is_some() {
            return Err(RuleError::bad_request("所选干员已经离队"));
        }
        let ty = if guided {
            GUIDED
        } else if id == "choice_ro5_scout_3" {
            2
        } else {
            0
        };
        current["troop"]["expedition"]
            .as_array_mut()
            .ok_or_else(|| RuleError::internal("先行一步队列无效"))?
            .push(json!(inst));
        current["troop"]["expeditionDetails"][inst] = json!(ty);
        if pending.first().and_then(|event| event["type"].as_str()) != Some("SCENE") {
            return Err(RuleError::internal("先行一步续幕缺失"));
        }
        pending.remove(0);
        let seq = next_event_index(state)?;
        let scene = match id.as_str() {
            "choice_ro5_scout_1" => "scene_ro5_scout_2",
            "choice_ro5_scout_3" => "scene_ro5_scout_3",
            _ if has(&current, SCROLL) => "scene_ro5_scout_5",
            _ => "scene_ro5_scout_4",
        };
        pending.insert(
            0,
            super::choice::chain_scene_event(&detail, &current, &Value::Null, "", scene, seq),
        );
        set_event_seq(state, seq + 1)?;
        if ty == 2 {
            let hp = player
                .pointer("/property/hp/current")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if hp <= 1 {
                return Err(RuleError::bad_request("目标生命不足"));
            }
            player["property"]["hp"]["current"] = json!(hp - 1);
        }
        state.set_value(&["rlv2", "current", "troop"], current["troop"].take())?;
    }
    player["state"] = json!(
        if player["pending"].as_array().is_some_and(|p| p.is_empty()) {
            "WAIT_MOVE"
        } else {
            "PENDING"
        }
    );
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(())
}

pub(super) fn validate_squad(state: &mut PlayerState, squad: &Value) -> Result<(), RuleError> {
    let retired = state.get(&["rlv2", "current", "troop", "expedition"]);
    let selected = squad_members(squad);
    if retired
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|id| selected.contains(id))
    {
        return Err(RuleError::bad_request("暂时离队的干员无法参战"));
    }
    Ok(())
}

pub(super) fn final_roster(
    state: &mut PlayerState,
    current: &mut Value,
    choice: &str,
) -> Result<(), RuleError> {
    let chars = current
        .pointer("/troop/chars")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::internal("当前队伍缺失"))?;
    let mut removed = Vec::new();
    let mut details = Map::new();
    for (inst, ch) in chars {
        let stays = if choice == "choice_ro5_end2_1" {
            candled(ch)
        } else {
            current["troop"]["expeditionDetails"][inst].as_i64() == Some(GUIDED)
        };
        if !stays {
            removed.push(json!(inst));
            details.insert(inst.clone(), json!(NON_GUIDED));
        }
    }
    if let Some(old) = current["troop"]["expeditionDetails"].as_object() {
        for inst in old.keys().filter(|inst| !details.contains_key(*inst)) {
            state.remove_value_with_delta(&[
                "rlv2",
                "current",
                "troop",
                "expeditionDetails",
                inst,
            ])?;
        }
    }
    current["troop"]["expedition"] = json!(removed);
    current["troop"]["expeditionDetails"] = json!(details);
    state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
    Ok(())
}

pub(super) fn filter_scene(state: &mut PlayerState, current: &Value, scene: &mut Value) {
    if let Some(rows) = scene["choices"].as_object_mut() {
        rows.retain(|id, _| show_choice(state, current, id));
    }
    if let Some(rows) = scene["choiceAdditional"].as_object_mut() {
        rows.retain(|id, _| show_choice(state, current, id));
    }
}

pub(super) fn entry_ap(detail: &Record<'_>, feature: &str) -> Option<(String, i64)> {
    if !feature.starts_with("rogue_5_feature_ap_") {
        return None;
    }
    let row = scrap::row(detail, "Relics", feature)?;
    let buffs = row.list("Buffs")?;
    for i in 0..buffs.len() {
        let Some(buff) = buffs.table(i) else {
            continue;
        };
        if buff.str("Key") != Some("secret_into_reward_once") {
            continue;
        }
        let board = buff.list("Blackboard")?;
        let id = (0..board.len()).find_map(|n| {
            let part = board.table(n)?;
            (part.str("Key") == Some("id"))
                .then(|| part.str("ValueStr"))
                .flatten()
        })?;
        let count = (0..board.len()).find_map(|n| {
            let part = board.table(n)?;
            (part.str("Key") == Some("count"))
                .then(|| {
                    part.i64("Value")
                        .or_else(|| part.f32("Value").map(|v| v as i64))
                })
                .flatten()
        })?;
        return (count > 0).then(|| (id.to_owned(), count));
    }
    None
}

pub(super) fn on_new_floor(state: &mut PlayerState, current: &mut Value) -> Result<(), RuleError> {
    let orders = current["troop"]["expeditionDetails"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut back = Vec::new();
    for (inst, ty) in orders {
        if !matches!(ty.as_i64(), Some(0 | 2)) {
            continue;
        }
        let Some(op) = current["troop"]["chars"].get_mut(&inst) else {
            continue;
        };
        let new_candle = ty.as_i64() == Some(2) && set_candle(op);
        if new_candle && current["game"]["mode"].as_str() == Some("NORMAL") {
            if let Some(id) = current["troop"]["chars"][&inst]["charId"].as_str() {
                super::training::candle_acquired(state, id)?;
            }
        }
        current["troop"]["expeditionDetails"]
            .as_object_mut()
            .unwrap()
            .remove(&inst);
        current["troop"]["expedition"]
            .as_array_mut()
            .unwrap()
            .retain(|id| id.as_str() != Some(&inst));
        state.remove_value_with_delta(&["rlv2", "current", "troop", "expeditionDetails", &inst])?;
        back.push(
            json!({"instId": inst, "isUpgrade": false, "isCure": false, "isCandle": new_candle}),
        );
    }
    if !back.is_empty() {
        current["troop"]["expeditionReturn"] = json!({"char": back, "rewards": []});
        current["troop"]["hasExpeditionReturn"] = json!(true);
        state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
    }
    Ok(())
}

pub(super) const BORROW_TICKET: &str = "rogue_5_recruit_ticket_only_candle";

pub(super) fn set_candle(char: &mut Value) -> bool {
    if candled(char) {
        return false;
    }
    let mut buffs = char["charBuff"].as_array().cloned().unwrap_or_default();
    buffs.push(json!(CANDLE));
    char["charBuff"] = json!(buffs);
    true
}

pub(super) fn candle_candidates(current: &Value) -> Vec<Value> {
    current["troop"]["chars"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, ch)| !candled(ch))
        .enumerate()
        .map(|(i, (inst, ch))| {
            let mut choice = ch.clone();
            choice["instId"] = json!(i.to_string());
            choice["troopInstId"] = json!(inst);
            choice["population"] = json!(0);
            choice["isUpgrade"] = json!(false);
            set_candle(&mut choice);
            choice
        })
        .collect()
}

pub(super) fn squad_members(squad: &Value) -> BTreeSet<String> {
    squad["slots"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|slot| {
            let id = &slot["charInstId"];
            id.as_i64()
                .filter(|inst| *inst > 0)
                .map(|inst| inst.to_string())
                .or_else(|| {
                    id.as_str()
                        .filter(|s| s.parse::<u32>().is_ok_and(|n| n > 0))
                        .map(str::to_owned)
                })
        })
        .collect()
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JiyuanBattleFacts {
    pub(super) candle_survivors: Vec<String>,
    pub(super) duel_candle_chars: Vec<String>,
    pub(super) duel_result: i64,
    pub(super) body_hp: Option<f64>,
    pub(super) body_defeated: bool,
}

pub(super) fn battle_report(report: &Value) -> JiyuanBattleFacts {
    let extra = &report["battleData"]["stats"]["extraBattleInfo"];
    let keyed = extra
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.as_str(), v));
    let pairs = extra
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry["Key"].as_str()?, &entry["Value"])));
    let mut survivors = BTreeSet::new();
    let mut challengers = BTreeSet::new();
    let mut facts = JiyuanBattleFacts::default();
    for (key, _) in keyed
        .chain(pairs)
        .filter(|(_, v)| v.as_i64().is_some_and(|n| n > 0))
    {
        let mut parts = key.split(',');
        match (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) {
            (
                Some("SIMPLE"),
                Some(SUI_BODY),
                Some("fifty_percent_hp" | "be_killed"),
                None,
                None,
            ) => {
                facts.body_defeated = true;
            }
            (Some("ATTRIBUTE"), Some(SUI_BODY), Some("HP_RATIO"), Some(ratio), None) => {
                if let Ok(ratio) = ratio.parse::<f64>() {
                    if (0.0..=1.0).contains(&ratio) {
                        facts.body_hp = Some(facts.body_hp.map_or(ratio, |old| old.min(ratio)));
                    }
                }
            }
            (Some("SIMPLE"), Some(id), Some(event), None, None)
                if !id.is_empty() && id.len() <= 128 =>
            {
                match event {
                    "survive_candle_battle" => {
                        survivors.insert(id.to_owned());
                    }
                    "duel_candle_battle" => {
                        challengers.insert(id.to_owned());
                    }
                    _ => {}
                }
            }
            // 原生擂台的平局也会报告 WIN 和上擂名单，只有结果值 3 是真胜。
            (Some("DETAILED"), Some(group), Some(value), Some("rlv2_duel_result"), None)
                if group.parse::<u32>().is_ok() =>
            {
                if matches!(value, "1" | "2" | "3") {
                    facts.duel_result = facts.duel_result.max(value.parse::<i64>().unwrap_or(0));
                }
            }
            _ => {}
        }
    }
    facts.candle_survivors = survivors.into_iter().collect();
    facts.duel_candle_chars = challengers.into_iter().collect();
    facts
}

pub(super) fn apply_battle_candles(
    state: &mut PlayerState,
    battle: &Value,
    survivors: &[String],
) -> Result<(), RuleError> {
    if survivors.is_empty() {
        return Ok(());
    }
    let Some(mut troop) = state.get(&["rlv2", "current", "troop"]) else {
        return Ok(());
    };
    let normal = state
        .get(&["rlv2", "current", "game", "mode"])
        .and_then(|mode| mode.as_str().map(str::to_owned))
        .as_deref()
        == Some("NORMAL");
    let mut changed = false;
    for inst in battle["candleSquad"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let Some(ch) = troop["chars"].get_mut(inst) else {
            continue;
        };
        if !survivors.iter().any(|id| ch["charId"].as_str() == Some(id)) {
            continue;
        }
        if set_candle(ch) {
            changed = true;
            if normal {
                if let Some(char_id) = ch["charId"].as_str() {
                    super::training::candle_acquired(state, char_id)?;
                }
            }
        }
    }
    if changed {
        state.set_value(&["rlv2", "current", "troop"], troop)?;
    }
    Ok(())
}

pub(super) fn project_sky_shelf(current: &mut Value, zone: &str, node: &str, shop: &Value) {
    let ids: Vec<_> = shop["goods"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|good| good["count"].as_i64().unwrap_or(0) > 0)
        .filter_map(|good| good["itemId"].as_str())
        .collect();
    let data = &mut current["module"]["sky"]["zones"][zone]["nodes"][node];
    data["shopIsEmpty"] = json!(ids.is_empty());
    data["shopGoodIds"] = json!(ids);
}
