//! 挑战结算的 game.challenge 形状仅有官服 706 单个样本。

mod detail;
mod growth;
mod history;
mod score;
mod summary;

pub(super) use detail::{record_bank, record_opening, record_recruit, record_scene};
use growth::apply_growth;
pub use growth::growth_balance_cap;
use history::{char_buff_list, slot_ids, trace_zone_order};
use score::{
    advance_buff_score, BaseScoring, buff_score_cap, PENDING_SCORE, SampleGrant, ScorePlan,
};
pub use summary::{build_settle_outer, build_summary, SettleSummary};

use dtnext_rules_core::prelude::*;
use crate::common::RunState;
use super::common::{self, default_ending};
use super::statistics::{self, RunStatistics};
use super::runtime::{pending::PendingQueue, profile::Topic};
pub(super) mod policy;
use policy::{FloorScore, GrowthCurrency, RecordPhase, ScoreInput, SettlementPolicy};

pub(crate) fn clear_current(state: &mut PlayerState) -> RuleResult {
    super::exploration::clear_run_context(state)?;
    crate::collection::clear(state)?;
    state.set_value(
        &["rlv2", "current"],
        json!({
            "player": Value::Null,
            "record": Value::Null,
            "map": Value::Null,
            "troop": Value::Null,
            "inventory": Value::Null,
            "game": Value::Null,
            "buff": Value::Null,
            "module": Value::Null,
        }),
    )?;
    Ok(())
}

pub struct GameSettleOutcome {
    pub theme: String,
    pub game: Value,
    pub outer: Value,
    pub mission_samples: i64,
    pub collections: CollectionRewards,
    pub sp_operator_info: Vec<Value>,
}

pub(super) fn note_discovery(state: &mut PlayerState, kind: &str, id: &str) -> RuleResult {
    crate::ext::ext_set(state, &["rlv2", "run", "archive", kind, id], json!(true))?;
    Ok(())
}

#[derive(Default)]
struct CollectionGrant {
    ids: Vec<String>,
    points: i64,
}

impl CollectionGrant {
    fn credit(&mut self, available: i64) -> i64 {
        self.points = (self.ids.len() as i64 * 25).min(available);
        available - self.points
    }
}

#[derive(Default)]
pub struct CollectionRewards {
    relic: CollectionGrant,
    totem: CollectionGrant,
    fragment: CollectionGrant,
}

impl CollectionRewards {
    fn record(
        state: &mut PlayerState, pkg: &Package, current: &Value, outer: &mut Value,
        policy: SettlementPolicy<'_>, now: i64,
    ) -> RuleResult<Self> {
        let theme = policy.topic.id();
        let mut rewards = Self::default();
        let detail = common::theme_detail(pkg, theme)?;
        if !common::can_unlock_item(&detail, &current["game"]) {
            return Ok(rewards);
        }
        let seen = crate::ext::ext_get(state, &["rlv2", "run", "archive"]).unwrap_or_default();
        let collect = &mut outer["collect"];
        let discovered = super::archive::collections::record(pkg, theme, current, &seen, collect, now)?;
        if theme == "rogue_6" {
            return Ok(rewards);
        }
        let archive = detail.table("ArchiveComp").and_then(|row| row.table("Relic"))
            .or_internal("集成战略收藏品图鉴缺失")?;
        let excluded_path = ["rlv2", "progress", theme, "presetRelics"];
        let mut excluded = crate::ext::ext_get(state, &excluded_path).unwrap_or_default();
        let seeded = crate::seed_mode::enabled(&current["game"]);
        let ids = seen["relic"].object_entries().map(|(id, _)| id.as_str())
            .chain(current["inventory"]["relic"].object_values().filter_map(|item| item["id"].as_str()));
        for item in ids {
            let root = super::content::base_relic_id(pkg, theme, item);
            let Some(row) = archive.dict_record("Relic", root) else { continue };
            if super::content::roguelike_item_type(&detail, root) != Some("RELIC")
                || !common::enrollment_open(&detail, row.str("EnrollId"), now)
            {
                continue;
            }
            if collect["relic"][root]["state"] != 2 {
                rewards.relic.ids.push(root.to_owned());
            }
            if let Some(rows) = excluded.as_object_mut().filter(|_| !seeded) {
                rows.remove(root);
            }
            for id in super::content::attained_relic_ids(pkg, theme, item) {
                let entry = &mut collect["relic"][id];
                if entry["state"] != 2 {
                    *entry = json!({"state":2,"progress":null});
                }
            }
        }
        for (kind, id) in discovered {
            match kind {
                "totem" => rewards.totem.ids.push(id),
                "fragment" => rewards.fragment.ids.push(id),
                "activeTool" if archive.dict_record("Relic", &id).is_some() => rewards.relic.ids.push(id),
                _ => {}
            }
        }
        // 预设局正常点亮图鉴。重新取得时不会再发首次发现奖励，须按实际获得的编号恢复计数。
        if seeded {
            for id in &rewards.relic.ids {
                excluded[id] = json!(true);
            }
        } else if let Some(rows) = excluded.as_object_mut() {
            for (id, _) in seen["activeTool"].object_entries() {
                rows.remove(id);
            }
            if let Some(id) = current["inventory"]["trap"]["id"].as_str() {
                rows.remove(id);
            }
        }
        if let Some(rows) = excluded.as_object() {
            if rows.is_empty() {
                crate::ext::ext_remove(state, &excluded_path)?;
            } else {
                crate::ext::ext_set(state, &excluded_path, excluded)?;
            }
        }
        Ok(rewards)
    }

    fn credit(&mut self, available: i64) -> i64 {
        let left = self.relic.credit(available);
        let left = self.totem.credit(left);
        available - self.fragment.credit(left)
    }
}

pub fn game_settle(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult<GameSettleOutcome> {
    game_settle_inner(state, pkg, now)
}

fn game_settle_inner(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64,
) -> RuleResult<GameSettleOutcome> {
    let current = state.get(&["rlv2", "current"]).ok_or_else(common::no_run)?;
    if current.is_null() {
        return Err(common::no_run());
    }
    let player = current.get("player").ok_or_else(common::no_run)?;
    let pending = PendingQueue::from_player(player);
    let settle = pending.require_front("GAME_SETTLE")?;
    let content = settle.get("content").ok_or_else(invalid)?;
    let success = content.field_i64("success").unwrap_or(0);
    let result = content.get("result").ok_or_else(invalid)?;
    let brief = result
        .get("brief")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(invalid)?;
    let record = result
        .get("record")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(invalid)?;
    let theme = brief.field_str("theme").ok_or_else(invalid)?.to_string();
    let mode = brief.field_str("mode").ok_or_else(invalid)?.to_string();
    let mode_grade = brief.field_i64("modeGrade").ok_or_else(invalid)?;
    let plan: ScorePlan = crate::ext::ext_read(state, PENDING_SCORE)?
        .or_internal("缺少待兑现的集成战略计分结果")?;
    let policy = SettlementPolicy::new(&theme, &mode)?;

    super::records::import_counts(state, &theme)?;
    let outer_before = state
        .get(&["rlv2", "outer", &theme])
        .unwrap_or_else(|| Value::Object(Map::new()));
    let mut outer = ensure_outer_sections(outer_before);
    let rules = policy.rules();
    let seeded = super::seed_mode::enabled(&current["game"]);
    let mut collections = CollectionRewards::record(state, pkg, &current, &mut outer, policy, now)?;
    common::record_played_stages(state, &mut outer);
    rules.hooks.record(RecordPhase {
        state, pkg, current: &current, outer: &mut outer, brief: &brief, record: &record,
        normal: policy.normal(), success: success == 1, grade: mode_grade, now,
    })?;
    if super::growth_bands::uses_authored_bands(&theme) {
        if let Some(detail) = pkg.rogue_detail(&theme) {
            let bands = super::growth_bands::for_package(pkg);
            let ended = success == 1 && brief["ending"].as_str().is_some_and(|id| detail.dict_record("Endings", id).is_some());
            bands.record_run(state, pkg, &theme, &detail, &current, &mut outer, ended, now);
            bands.sync_outer(&theme, &detail, &mut outer, now);
        }
    }
    let bp_from = outer_get_i64(&outer, "bp", "point");
    let buff_score_before = outer_get_i64(&outer, "buff", "score");
    let point_owned_before = outer_get_i64(&outer, "buff", "pointOwned");

    let growth_score_cap = buff_score_cap(pkg, &theme);
    let cap = crate::sample_cap(pkg, &theme, now).or_internal("里程碑上限配置无效")?;
    let samples = SampleGrant::new(policy, plan.samples, bp_from, cap);
    let overflow = plan.samples.saturating_sub(samples.to - bp_from);
    let score_i64 = plan.score;
    let mut score = plan.report(policy, &samples, point_owned_before);
    let mut final_points = samples.to;
    let mut mission_samples = 0;
    if super::monthly::mode_tracks_objectives(pkg, &current["game"]) {
        let start = current["game"]["start"].as_i64().unwrap_or(now);
        mission_samples = super::monthly::settle_missions(
            state, pkg, now, start, &theme, &mut outer, &record, success == 1, cap.saturating_sub(final_points).max(0),
        )?;
        final_points = final_points.saturating_add(mission_samples);
    }
    final_points += collections.credit(cap.saturating_sub(final_points).max(0));
    let run_mode = if policy.uses_live_predefined_mode() { current["game"]["mode"].str_or_empty() } else { mode.as_str() };
    let predefined = policy::predefined::Predefined {
        state, pkg, current: &current, outer: &mut outer, theme: &theme, now,
    };
    let result = match run_mode {
        "CHALLENGE" => predefined.challenge(&brief, success == 1)?,
        "MONTH_TEAM" => predefined.month_team(bp_from, cap)?,
        _ => None,
    };
    if policy.monthly() {
        final_points = result.as_ref().and_then(|team| team.pointer("/bp/to"))
            .and_then(Value::as_i64).unwrap_or(bp_from);
    }
    super::seed_mode::record_sample_credit(
        state, &theme, &current["game"], final_points - bp_from, overflow,
    )?;
    let buff_score_after = apply_growth(
        state, pkg, policy, &mut outer, &mut score, score_i64,
        bp_from, final_points, buff_score_before, point_owned_before, growth_score_cap, success, now,
    )?;
    rules.hooks.archive(RecordPhase {
        state, pkg, current: &current, outer: &mut outer, brief: &brief, record: &record,
        normal: policy.normal(), success: success == 1, grade: mode_grade, now,
    })?;
    common::sync_grade(&mut outer, &mode, mode_grade, 2);
    if let Some(bp) = outer.get_mut("bp").and_then(Value::as_object_mut) {
        bp.insert("point".into(), json!(final_points));
    }
    if let Some(buff) = outer.get_mut("buff").and_then(Value::as_object_mut) {
        buff.insert("score".into(), json!(buff_score_after));
    }
    if let Some(detail) = pkg.rogue_detail(&theme) {
        super::seed_mode::sync(&mut outer, &detail, now, Some(&current["game"]));
    }
    state.set_value(&["rlv2", "outer", &theme], &outer)?;
    let settlement = crate::Settlement {
        theme: &theme, mode: &mode, score: score_i64, record: &record,
    };
    if !seeded {
        (pkg.services.medals)(state, pkg, now, &settlement)?;
        rules.hooks.after_medals(state, &brief, policy.normal() && success == 1)?;
    }
    crate::training::settle(state, &current, &brief, success == 1)?;
    let sp_operator_info = (pkg.services.progress)(state, pkg, now, &settlement)?;
    crate::collection::settle(state, pkg, now, &theme, &mode, &brief, success == 1)?;

    let mut game = Map::new();
    game.insert("record".into(), record);
    if policy.reports_score() {
        game.insert("score".into(), score);
    }
    if mode == "MONTH_TEAM" {
        if let Some(team) = result {
            game.insert("monthTeam".into(), team);
        }
    } else if mode == "CHALLENGE" {
        let challenge = result.unwrap_or_else(|| json!({
            "items": [],
            "mission": {
                "before": brief.field_bool("innerMission").unwrap_or(false),
                "complete": false,
                "process": Value::Null,
            },
        }));
        game.insert("challenge".into(), challenge);
    }
    game.insert("brief".into(), brief);
    clear_current(state)?;

    Ok(GameSettleOutcome {
        theme,
        game: Value::Object(game),
        outer,
        mission_samples,
        collections,
        sp_operator_info,
    })
}

fn ensure_outer_sections(outer: Value) -> Value {
    let mut map = outer.as_object().cloned().unwrap_or_default();
    if !map.get("bank").map(Value::is_object).unwrap_or(false) {
        map.insert(
            "bank".into(),
            json!({ "show": false, "current": 0, "record": 0, "reward": {}, "totalPut": 0 }),
        );
    }
    if !map.get("buff").map(Value::is_object).unwrap_or(false) {
        map.insert(
            "buff".into(),
            json!({ "pointOwned": 0, "pointCost": 0, "unlocked": {}, "score": 0 }),
        );
    }
    if !map.get("bp").map(Value::is_object).unwrap_or(false) {
        map.insert("bp".into(), json!({ "point": 0, "reward": {} }));
    }
    if !map.get("collect").map(Value::is_object).unwrap_or(false) {
        map.insert("collect".into(), json!({}));
    }
    if !map.get("record").map(Value::is_object).unwrap_or(false) {
        map.insert("record".into(), json!({}));
    }
    Value::Object(map)
}

fn outer_get_i64(outer: &Value, section: &str, key: &str) -> i64 {
    outer
        .get(section)
        .and_then(|section| section.get(key))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn current_theme(current: &Value) -> Option<String> {
    current
        .get("game")
        .and_then(|game| game.get("theme"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|theme| !theme.is_empty())
}

fn invalid() -> RuleError {
    RuleError::bad_request("结算数据无效")
}
