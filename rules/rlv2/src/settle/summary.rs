use super::detail::build_detail_str;
use super::history::{
    bp_entry, collect_troop_chars, inner_mission_fields, node_mission_map, outer_mission_list,
    record_zone, relic_and_band, slot_id_list, trace_node_type,
};
use super::*;

const EVENT_TYPE_ENUM: &str = "enum__Torappu_RoguelikeEventType";

pub struct SettleSummary {
    pub theme: String,
    pub brief: Value,
    pub record: Value,
    pub(super) score: ScorePlan,
}

impl SettleSummary {
    pub(crate) fn event(&self, state: &mut PlayerState, index: i64) -> RuleResult<Value> {
        let detail = build_detail_str(state, &self.theme, &self.brief, &self.record)?;
        let success = &self.brief["success"];
        Ok(json!({
            "index": format!("e_{index}"),
            "type": "GAME_SETTLE",
            "content": {
                "success": success,
                "result": {"brief": self.brief, "record": self.record},
                "detailStr": detail,
                "popReport": success.as_i64() == Some(1),
            },
        }))
    }

    /// 抓包 702 的 current.record.brief 与待结算事件使用同一份摘要。
    pub(crate) fn save_brief(self, state: &mut PlayerState) -> RuleResult {
        super::super::seed_mode::finish(state)?;
        crate::ext::ext_write(state, PENDING_SCORE, &self.score)?;
        state.save_part("record", json!({"brief": self.brief}))?;
        Ok(())
    }
}

/// 官服 702 从绀碧摇篮返回第五层终战，endZoneId 仍按首次到达顺序取末层 zone_7。
pub fn build_summary(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    success: i64,
) -> RuleResult<SettleSummary> {
    common::require_current_settlement_policy(state, pkg)?;
    let current = state.get(&["rlv2", "current"]).ok_or_else(common::no_run)?;
    let theme = current_theme(&current).ok_or_else(invalid)?;
    let game = &current["game"];
    let mode = game.field_str("mode").or_bad_request("集成战略对局缺少模式")?;
    let policy = SettlementPolicy::new(&theme, mode)?;
    let rules = policy.rules();
    let player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let property = player.get("property").cloned().unwrap_or_else(|| json!({}));
    let cursor = player.get("cursor").cloned().unwrap_or_else(|| json!({}));
    let trace = player.field_array("trace")
        .cloned()
        .unwrap_or_default();
    let inventory = current
        .get("inventory")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let map = current.get("map").cloned().unwrap_or_else(|| json!({}));
    let troop = current.get("troop").cloned().unwrap_or_else(|| json!({}));

    let battle_zone = crate::ext::ext_get_i64(state, &["rlv2", "battle", "zone"]);
    let statistics = RunStatistics::read(state, &trace)?;

    let level = property.field_i64("level").unwrap_or(0);
    let hp = property["hp"]["current"].i64_or_zero();
    let gold = property.field_i64("gold").unwrap_or(0);
    let population_cost = property["population"]["cost"].i64_or_zero();
    let population_max = property["population"]["max"].i64_or_zero();
    let (band, relic_list) = relic_and_band(&inventory);
    let explore_tools = slot_id_list(inventory.get("exploreTool"));

    let zone_order = trace_zone_order(&player);
    let cnt_zone = zone_order.len() as i64;
    let zones: Vec<Value> = zone_order
        .iter()
        .map(|zone| record_zone(state, &map, *zone))
        .collect();
    let mut cnt_arrived_node_type = Map::new();
    for (index, entry) in trace.iter().enumerate() {
        let recorded = crate::ext::ext_get_i64(state, &["rlv2", "run", "steps", &index.to_string(), "type"]);
        let node_type = trace_node_type(&map, entry, recorded);
        let name = pkg
            .enum_name(EVENT_TYPE_ENUM, node_type)
            .map(str::to_string)
            .unwrap_or_else(|| node_type.to_string());
        let next = cnt_arrived_node_type
            .get(&name)
            .and_then(Value::as_i64)
            .unwrap_or(0);
        cnt_arrived_node_type.insert(name, json!(next + 1));
    }

    let troop_chars = collect_troop_chars(&troop);
    let cnt_recruit_char = (troop_chars.len() as i64).saturating_add(statistics.retired);
    let mut cnt_recruit_free = 0i64;
    let mut cnt_recruit_assist = 0i64;
    let mut cnt_recruit_npc = 0i64;
    let mut cnt_recruit_profession = Map::new();
    for item in troop["chars"].object_values() {
        match item.field_str("type").unwrap_or("NORMAL") {
            "FREE" => cnt_recruit_free += 1,
            "ASSIST" => cnt_recruit_assist += 1,
            "THIRD" | "THIRD_LOW" => cnt_recruit_npc += 1,
            _ => {}
        }
        if let Some(profession) = common::member_profession(pkg, item) {
            common::increment(cnt_recruit_profession.entry(profession).or_insert(Value::Null), 1);
        }
    }

    let ending = if success == 1 {
        rules.hooks.verified_ending(state, pkg, &current, battle_zone.unwrap_or_default())?
            .or_else(|| player.field_str("toEnding").filter(|ending| !ending.is_empty()).map(str::to_owned))
            .unwrap_or_else(|| default_ending(&theme))
    } else {
        String::new()
    };
    let mode_grade = game.field_i64("modeGrade").unwrap_or(0);
    let start_ts = game.field_i64("start")
        .filter(|start| *start > 0)
        .unwrap_or(now);
    let cursor_zone = cursor.field_i64("zone").unwrap_or(1);
    let ended_zone = if rules.summary.from_last_visited_on_win && success == 1 {
        zone_order.last().copied().or(battle_zone)
    } else {
        battle_zone
    }
    .unwrap_or(cursor_zone);
    let end_zone_id = rules.summary.authored_end_zone
        .then(|| current["map"]["zones"][ended_zone.to_string()]["id"].as_str())
        .flatten().map(str::to_owned).unwrap_or_else(|| format!("zone_{ended_zone}"));

    let mut end_property = Map::new();
    end_property.insert("hp".into(), json!(hp));
    end_property.insert("gold".into(), json!(gold));
    end_property.insert("populationCost".into(), json!(population_cost));
    end_property.insert("populationMax".into(), json!(population_max));
    rules.hooks.end_property(&current, &mut end_property);

    let (inner_mission, inner_mission_process) = inner_mission_fields(&player);
    let mut brief = Map::new();
    brief.insert("level".into(), json!(level));
    brief.insert("over".into(), json!(true));
    brief.insert("success".into(), json!(success));
    brief.insert("ending".into(), json!(ending));
    brief.insert("theme".into(), json!(theme));
    brief.insert("mode".into(), json!(mode));
    brief.insert(
        "predefined".into(),
        game.get("predefined").cloned().unwrap_or(Value::Null),
    );
    brief.insert("band".into(), json!(band));
    brief.insert("startTs".into(), json!(start_ts));
    brief.insert("endTs".into(), json!(now));
    brief.insert("endZoneId".into(), json!(end_zone_id));
    if let Some(code) = super::super::seed_mode::share_code(state) {
        brief.insert("seed".into(), json!(code));
    } else if theme == "rogue_6" {
        brief.insert("seed".into(), crate::ext::ext_get(state, &["rlv2", "run", "seed"]).unwrap_or_default());
    }
    if rules.summary.seed_and_failure {
        let fail_ending = if success == 0 { rules.hooks.failure_ending(state) } else { "" };
        brief.insert("failEnding".into(), json!(fail_ending));
    }
    brief.insert("endProperty".into(), Value::Object(end_property));
    brief.insert("innerMission".into(), json!(inner_mission));
    brief.insert("innerMissionProcess".into(), inner_mission_process);
    // 官方 rogue_1 / rogue_3 有该键（恒 null），rogue_2 没有（抓包逐键比对）。
    if rules.summary.mission_addition {
        brief.insert(
            "innerMissionProcessAddition".into(),
            player
                .get("innerMissionProcessAddition")
                .cloned()
                .unwrap_or(Value::Null),
        );
    }
    brief.insert("modeGrade".into(), json!(mode_grade));

    let mut record = Map::new();
    record.insert("cntZone".into(), json!(cnt_zone));
    record.insert("cntBattleNormal".into(), json!(statistics.normal));
    record.insert("cntBattleElite".into(), json!(statistics.elite));
    record.insert("cntBattleBoss".into(), json!(statistics.boss));
    record.insert("cntArrivedNode".into(), json!(statistics.arrivals));
    record.insert("cntRecruitChar".into(), json!(cnt_recruit_char));
    record.insert("cntUpgradeChar".into(), json!(statistics.promotions));
    record.insert("cntKillEnemy".into(), json!(statistics.kills));
    record.insert("cntShopBuy".into(), json!(statistics.purchases));
    record.insert("cntPerfectBattle".into(), json!(statistics.perfect));
    record.insert("cntProtectBox".into(), json!(statistics.protected));
    record.insert("cntRecruitFree".into(), json!(cnt_recruit_free));
    record.insert("cntRecruitAssist".into(), json!(cnt_recruit_assist));
    record.insert("cntRecruitNpc".into(), json!(cnt_recruit_npc));
    record.insert(
        "cntRecruitProfession".into(),
        Value::Object(cnt_recruit_profession),
    );
    record.insert("troopChars".into(), Value::Array(troop_chars));
    record.insert(
        "cntArrivedNodeType".into(),
        Value::Object(cnt_arrived_node_type),
    );
    record.insert("relicList".into(), json!(relic_list));
    // 官服 2125 的 buff.capsule 为空，结算仍列出本局获得的胶囊。
    let capsules = crate::ext::ext_get(state, &["rlv2", "run", "capsules"])
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]));
    record.insert("capsuleList".into(), capsules);
    let active_tools = crate::ext::ext_get(state, &["rlv2", "run", "activeToolsList"])
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]));
    record.insert("activeToolList".into(), active_tools);
    if rules.summary.show_explore_tools {
        record.insert("exploreToolList".into(), json!(explore_tools));
    }
    record.insert("zones".into(), Value::Array(zones));
    record.insert("nodeMission".into(), node_mission_map(&player));
    rules.hooks.record_fields(state, &current, &mut record);

    let record = Value::Object(record);
    let brief = Value::Object(brief);
    let input = ScoreInput { mode, visited_zones: cnt_zone, success, current: &current };
    let score = ScorePlan::capture(state, pkg, policy, mode_grade, input, &statistics)?;
    Ok(SettleSummary { theme, brief, record, score })
}

/// missionBp 只含委托新增收益，常规探索和实践者报酬分别列在 score 与 monthTeam。
pub fn build_settle_outer(
    outer_before: &Value, outer_after: &Value, mission_samples: i64, collections: CollectionRewards,
) -> Value {
    let point_after = outer_get_i64(outer_after, "bp", "point");
    let totem_to = point_after - collections.fragment.points;
    let relic_to = totem_to - collections.totem.points;
    let mission_to = relic_to - collections.relic.points;
    let gp = outer_get_i64(outer_after, "buff", "pointOwned")
        - outer_get_i64(outer_before, "buff", "pointOwned");
    let mut result = json!({
        "mission": {
            "before": outer_mission_list(outer_before),
            "after": outer_mission_list(outer_after),
        },
        "missionBp": bp_entry(mission_to - mission_samples, mission_to),
        "relicBp": bp_entry(mission_to, relic_to),
        "totemBp": bp_entry(relic_to, totem_to),
        "fragmentBp": bp_entry(totem_to, point_after),
        "relicUnlock": collections.relic.ids,
        "totemUnlock": collections.totem.ids,
        "fragmentUnlock": collections.fragment.ids,
        "gp": gp,
    });
    for (field, key) in [("scrap", "scrapUnlock"), ("copper", "copperUnlock")] {
        let Some(rows) = outer_after["collect"][field].as_object() else { continue };
        let previous = outer_before["collect"][field].as_object();
        let unlocked = rows
            .iter()
            .filter_map(|(id, item)| {
                let attained = |item: &Value| item.field_i64("state") == Some(2);
                (attained(item) && !previous.and_then(|rows| rows.get(id)).is_some_and(attained))
                    .then_some(id)
            })
            .collect::<Vec<_>>();
        result[key] = json!(unlocked);
        if field == "copper" {
            // 通宝页即使没有新增里程碑点数也会读取完整的积分区间。
            result["copperBp"] = bp_entry(point_after, point_after);
        }
    }
    result
}
