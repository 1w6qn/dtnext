//! 挑战结算的 game.challenge 形状仅有官服 706 单个样本。

use crate::rlv2::runtime::pending::EventKind;
use crate::rlv2::common::RunSection;
use crate::rlv2::content::RogueTables;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use dtnext_rules_core::prelude::*;
use crate::rlv2::common::RunState;
use super::common::{self, mode_id};
use super::route::RunTermination;
use super::runtime::{pending::PendingQueue, profile::Topic};
pub(super) mod policy;
use policy::{FloorScore, GrowthCurrency, RecordPhase, ScoreInput, SettlementPolicy};

// DTNext 本地基础计分；难度倍率单独读取当前主题的 Difficulties。
struct BaseScoring;
impl BaseScoring {
    const FLOOR: [i64; 8] = [0, 30, 80, 150, 270, 400, 550, 650];
    const ROGUE_6_FLOOR: [i64; 8] = [0, 40, 80, 150, 270, 400, 550, 650];
    const STEP: i64 = 1;
    const NORMAL_BATTLE: i64 = 10;
    const ELITE_BATTLE: i64 = 20;
    const BOSS_BATTLE: i64 = 30;
    const ITEM: i64 = 5;
    const RECRUIT: i64 = 2;
    const ROGUE_6_DISPLAY_FLOOR_CAP: i64 = 6;
    const FEISHI_RETURN_ZONES: [&'static str; 2] = ["zone_sky_1", "zone_sky_3"];
    const FEISHI_RETURN_BONUS: i64 = 1;
    const ROGUE_5_SPECIAL_DISPLAY_EFFICIENCY: f64 = 1.2000000000000002;

    fn breakdown(floors: FloorScore, zones: i64, counts: [i64; 6]) -> [[i64; 2]; 7] {
        let grid = matches!(floors, FloorScore::Grid);
        let floors = if grid { &Self::ROGUE_6_FLOOR } else { &Self::FLOOR };
        let tier = zones.clamp(0, floors.len() as i64 - 1);
        let mut detail = [[0, 0]; 7];
        detail[0] = [if grid { tier.min(Self::ROGUE_6_DISPLAY_FLOOR_CAP) } else { tier }, floors[tier as usize]];
        for ((row, n), weight) in detail[1..].iter_mut().zip(counts).zip([
            Self::STEP, Self::NORMAL_BATTLE, Self::ELITE_BATTLE, Self::BOSS_BATTLE, Self::ITEM, Self::RECRUIT,
        ]) {
            let n = n.max(0);
            *row = [n, n.saturating_mul(weight)];
        }
        detail
    }
}

fn buff_score_cap(pkg: &Package, theme: &str) -> Option<i64> {
    let detail = pkg.rogue_detail(theme)?;
    let total = detail.table("DetailConst")?.i64("OuterBuffTokenSum")?;
    let ratio = detail.table("GameConst")?.i64("GpScoreRatio")?;
    if total <= 0 || ratio <= 0 {
        return None;
    }
    i32::try_from(total.checked_mul(ratio)?).ok().map(i64::from)
}

fn advance_buff_score(before: i64, gain: i64, cap: Option<i64>) -> i64 {
    cap.map_or(before, |cap| before.saturating_add(gain).min(cap))
}

pub(crate) fn clear_current(state: &mut PlayerState) -> RuleResult {
    super::exploration::clear_run_context(state)?;
    crate::rlv2::collection::clear(state)?;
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
    pub relic_samples: i64,
    pub sp_operator_info: Vec<Value>,
}

pub fn game_settle(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult<GameSettleOutcome> {
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).apply(|state, pkg, now| game_settle_inner(state, pkg, now))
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
    let (_, settle) = pending.find_kind(EventKind::GameSettle).or_bad_request("当前没有待结算的集成战略对局")?;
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
    let theme = current_theme(&current)
        .or_else(|| {
            brief.field_str("theme")
                .map(str::to_string)
        })
        .ok_or_else(invalid)?;
    let mode = brief.field_str("mode")
        .unwrap_or("NORMAL")
        .to_string();
    let mode_grade = brief.field_i64("modeGrade").unwrap_or(0);
    let policy = SettlementPolicy::new(&theme, &mode)?;

    let outer_before = state
        .get(&["rlv2", "outer", &theme])
        .unwrap_or_else(|| Value::Object(Map::new()));
    let mut outer = ensure_outer_sections(outer_before);
    let rules = policy.rules();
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
    let points = super::development::GrowthPoints::read(state, pkg, &theme, &outer["buff"]);

    let growth_score_cap = buff_score_cap(pkg, &theme);
    let mut score = build_score(
        state, pkg, &theme, &mode, mode_grade, &record, &brief, success, &current, &outer,
        growth_score_cap,
    )?;
    let score_i64 = score.field_i64("score").unwrap_or(0);
    let bp_gain = if policy.credits_regular_samples() {
        score["bp"]["cnt"].i64_or_zero()
    } else {
        0
    };
    let bp_cap = crate::rlv2::sample_cap(pkg, &theme, now);
    let bp_to = match bp_cap {
        Some(cap) => bp_from.saturating_add(bp_gain).min(cap).max(bp_from),
        None => bp_from.saturating_add(bp_gain),
    };
    if let Some(bp) = score.get_mut("bp").and_then(Value::as_object_mut) {
        bp.insert("to".into(), json!(bp_to));
        if policy.reports_applied_sample_count() {
            bp.insert("cnt".into(), json!(bp_to - bp_from));
        }
    }
    let buff_score_after = apply_growth(
        state, pkg, policy, &mut outer, &mut score, score_i64,
        bp_from, bp_to, buff_score_before, points, growth_score_cap, success, now,
    )?;
    let mut final_points = bp_to;
    let mut mission_samples = 0;
    let cap = bp_cap.unwrap_or(i64::MAX);
    if policy.tracks_monthly_objectives(pkg, &current["game"]) {
        let start = current["game"]["start"].as_i64().unwrap_or(now);
        mission_samples = super::monthly::settle_missions(
            state, pkg, now, start, &theme, &mut outer, &record, success == 1, cap.saturating_sub(bp_to).max(0),
        )?;
        final_points = bp_to.saturating_add(mission_samples);
    }
    let relic_samples = rules.hooks.collection_samples(RecordPhase {
        state, pkg, current: &current, outer: &mut outer, brief: &brief, record: &record,
        normal: policy.normal(), success: success == 1, grade: mode_grade, now,
    }, cap.saturating_sub(final_points).max(0))?;
    final_points = final_points.saturating_add(relic_samples);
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
    rules.hooks.archive(RecordPhase {
        state, pkg, current: &current, outer: &mut outer, brief: &brief, record: &record,
        normal: policy.normal(), success: success == 1, grade: mode_grade, now,
    })?;
    if let Some(bp) = outer.get_mut("bp").and_then(Value::as_object_mut) {
        bp.insert("point".into(), json!(final_points));
    }
    if let Some(buff) = outer.get_mut("buff").and_then(Value::as_object_mut) {
        buff.insert("score".into(), json!(buff_score_after));
    }
    state.set_value(&["rlv2", "outer", &theme], &outer)?;
    let settlement = crate::Settlement {
        theme: &theme, mode: &mode, success: success == 1, score: score_i64, record: &record,
    };
    if super::runtime::opening::activity::allow_badges(state) {
        (pkg.services.medals)(state, pkg, now, &settlement)?;
        rules.hooks.after_medals(state, &brief, policy.normal() && success == 1)?;
    }
    crate::rlv2::training::settle(state, &current, &brief, success == 1)?;
    let sp_operator_info = (pkg.services.progress)(state, pkg, now, &settlement)?;
    crate::rlv2::collection::settle(state, pkg, now, &theme, &mode, &brief, success == 1)?;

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
        relic_samples,
        sp_operator_info,
    })
}

fn limit_growth_balance(
    policy: SettlementPolicy<'_>, detail: &Record<'_>, outer: &Value, remaining: i64,
) -> RuleResult<i64> {
    if !policy.normal_score_budget() {
        return Ok(remaining);
    }
    let budget = detail.table("DetailConst").and_then(|c| c.i64("OuterBuffTokenSum"))
        .filter(|&value| value > 0).or_bad_request("当前原包缺少本主题成长点总量")?;
    let spent = outer_get_i64(outer, "buff", "pointCost");
    Ok(remaining.min(budget.saturating_sub(spent).max(0)))
}

pub fn growth_balance_cap(pkg: &Package, theme: &str, outer: &Value, now: i64) -> RuleResult<i64> {
    let remaining = super::development::remaining_growth_cost(pkg, theme, outer.pointer("/buff/unlocked"), now);
    let policy = SettlementPolicy::new(theme, "NORMAL")?;
    let available = limit_growth_balance(policy, &common::theme_detail(pkg, theme)?, outer, remaining)?;
    Ok(available.saturating_add(growth_wire_min(theme, outer)))
}

pub fn growth_wire_min(theme: &str, outer: &Value) -> i64 {
    if super::development::GrowthPoints::cumulative(theme) { outer_get_i64(outer, "buff", "pointCost") } else { 0 }
}

#[allow(clippy::too_many_arguments)]
fn apply_growth(
    state: &mut PlayerState, pkg: &Package, policy: SettlementPolicy<'_>,
    outer: &mut Value, score: &mut Value, score_i64: i64, bp_from: i64, bp_to: i64,
    buff_score_before: i64, points: super::development::GrowthPoints, growth_score_cap: Option<i64>, success: i64, now: i64,
) -> RuleResult<i64> {
    let theme = policy.topic.id();
    let mut buff_score_after = policy.accumulate(buff_score_before, score_i64, growth_score_cap);
    score["accumulation"] = json!([buff_score_before, buff_score_after]);

    if policy.growth_currency() == GrowthCurrency::Candles && bp_to > bp_from {
        let ratio = pkg.rogue_root()
            .and_then(|root| root.table("Constant")?.f32("OuterBuffTokenRatio"))
            .map(|ratio| ratio as i64)
            .filter(|ratio| *ratio > 0)
            .unwrap_or(10);
        let path = ["rlv2", "progress", theme, "candleRemainder"];
        let remainder = crate::ext::ext_get_i64(state, &path).unwrap_or(bp_from % ratio);
        let candles = remainder.saturating_add(bp_to - bp_from);
        let available = crate::rlv2::development::remaining_growth_cost(
            pkg, theme, outer.pointer("/buff/unlocked"), now,
        )
        .saturating_sub(points.available())
        .max(0);
        let earned = (candles / ratio).min(available);
        let after = points.gain(earned)?.owned();
        crate::ext::ext_set_i64(state, &path, candles % ratio)?;
        outer["buff"]["pointOwned"] = json!(after);
        score["gp"] = json!(earned);
        score["gpChange"] = json!([points.owned(), after]);
    }

    if policy.growth_currency() == GrowthCurrency::Score {
        let growth_left =
            crate::rlv2::development::remaining_growth_cost(pkg, theme, outer.pointer("/buff/unlocked"), now);
        let detail = common::theme_detail(pkg, theme)?;
        let ratio = detail.table("GameConst")
            .and_then(|constants| constants.i64("GpScoreRatio"))
            .filter(|&ratio| ratio > 0).or_internal("集成战略 GameConst.GpScoreRatio 缺失或无效")?;
        let path = ["rlv2", "progress", theme, "operatorRemainder"];
        let saved = if policy.uses_score_remainder() {
            buff_score_before.max(0) % ratio
        } else {
            crate::ext::ext_get_i64(state, &path).unwrap_or(0).max(0)
        };
        if policy.growth_cost_score_cap() {
            let cost = outer_get_i64(outer, "buff", "pointCost");
            let score_cap = growth_left.saturating_add(cost).saturating_mul(ratio);
            buff_score_after = buff_score_after.min(score_cap).max(buff_score_before);
            score["accumulation"] = json!([buff_score_before, buff_score_after]);
        }
        let available = limit_growth_balance(policy, &detail, outer, growth_left)?
            .saturating_sub(points.available()).max(0);
        let total = saved.saturating_add(score_i64.max(0));
        let earned = (total / ratio).min(available);
        let next = points.gain(earned)?;
        let point_owned = next.owned();
        next.mark(state, theme)?;
        let remainder = if earned == available {
            0
        } else {
            total % ratio
        };
        if policy.save_operator_remainder() {
            crate::ext::ext_set_i64(state, &path, remainder)?;
        }
        outer["buff"]["pointOwned"] = json!(point_owned);
        score["gp"] = json!(earned);
        score["gpChange"] = json!([points.owned(), point_owned]);
        if success == 1 {
            policy.rules().hooks.growth_bonus(state, pkg, outer, &detail)?;
        }
    }
    Ok(buff_score_after)
}

fn local_score_breakdown(
    state: &mut PlayerState, pkg: &Package, theme: &str, mode: &str,
    record: &Value, brief: &Value, success: i64, current: &Value,
) -> RuleResult<[[i64; 2]; 7]> {
    let rules = SettlementPolicy::new(theme, mode)?.rules();
    let input = ScoreInput { mode, record, brief, success, current };
    // 换层后到首个节点前，trace 尚未包含已进入的新层。
    let passed = crate::ext::ext_get_i64(state, &["rlv2", "run", "passedZones"])
        .unwrap_or(0).saturating_add(i64::from(success == 1));
    let zones = rules.hooks.score_zones(state, pkg, &input, passed).max(0);
    let steps = if record.field_i64("cntArrivedNode")
        .is_some()
    {
        record_i64(record, "cntArrivedNode")
    } else {
        current["player"]["trace"].as_array()
            .map(|trace| trace.len() as i64)
            .unwrap_or(0)
    };
    let normal = record_i64(record, "cntBattleNormal");
    let elite = record_i64(record, "cntBattleElite");
    let boss = record_i64(record, "cntBattleBoss");
    let (steps, items, recruits) = rules.hooks.score_activity(state, pkg, &input, steps);
    // The six original themes differ in what is scored; grid uses its own confirmed
    // hire semantics and extra steps. Preserve its existing counters on old *and* new runs.
    let items = crate::ext::ext_get_i64(state, &["rlv2", "run", "facts", "items"]).unwrap_or(items);
    let recruits = if theme == "rogue_6" { recruits } else {
        crate::ext::ext_get_i64(state, &["rlv2", "run", "facts", "scoredRecruits"]).unwrap_or(recruits)
    };
    Ok(BaseScoring::breakdown(rules.floors, zones, [steps, normal, elite, boss, items, recruits]))
}

#[allow(clippy::too_many_arguments)]
fn build_score(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    mode: &str,
    mode_grade: i64,
    record: &Value,
    brief: &Value,
    success: i64,
    current: &Value,
    outer: &Value,
    growth_score_cap: Option<i64>,
) -> RuleResult<Value> {
    let frozen = match crate::ext::ext_read::<FrozenScore>(state, &["rlv2", "run", "terminalScore"])? {
        Some(frozen) => frozen,
        // The old GAME_SETTLE event has its own fixed record/brief but no private
        // score snapshot. Use that record and the original compatibility path.
        None => FrozenScore::capture(state, pkg, theme, mode, mode_grade, record, brief, success, current)?,
    };
    let FrozenScore { detail, factor, score } = frozen;
    let bp_from = outer_get_i64(outer, "bp", "point");
    let buff_score_before = outer_get_i64(outer, "buff", "score");
    let point_owned = outer_get_i64(outer, "buff", "pointOwned");
    let (efficiency, bp_cnt) = SettlementPolicy::new(theme, mode)?.rules().hooks
        .sample_multiplier(state, pkg, current, outer, mode)?.apply(score);
    let accumulation_after = advance_buff_score(buff_score_before, score, growth_score_cap);
    Ok(json!({
        "detail": detail,
        "scoreFactor": factor_json(factor),
        "score": score,
        "buff": efficiency,
        "bp": { "cnt": bp_cnt, "from": bp_from, "to": bp_from },
        "gp": 0,
        "gpChange": [point_owned, point_owned],
        "accumulation": [buff_score_before, accumulation_after],
    }))
}

/// Native brief/record stay on the wire. The scored rows/factor are frozen in the
/// same candidate as GAME_SETTLE so collection may still happen after reconnect.
#[derive(serde::Serialize, serde::Deserialize)]
struct FrozenScore {
    detail: [[i64; 2]; 7],
    factor: f64,
    score: i64,
}

impl FrozenScore {
    #[allow(clippy::too_many_arguments)]
    fn capture(state: &mut PlayerState, pkg: &Package, theme: &str, mode: &str, grade: i64,
               record: &Value, brief: &Value, success: i64, current: &Value) -> RuleResult<Self> {
        let detail = local_score_breakdown(state, pkg, theme, mode, record, brief, success, current)?;
        let factor = score_factor(pkg, theme, mode, grade)?;
        let raw = detail.iter().fold(0i64, |sum, row| sum.saturating_add(row[1]));
        Ok(Self { detail, score: factor.apply(raw), factor: factor.display })
    }
}

struct ScoreFactor {
    display: f64,
    exact_hundredths: Option<i64>,
}

impl ScoreFactor {
    fn from_row(row: &Record<'_>) -> Self {
        // FlatBuffers omits an authored zero. BpValue is evidence for an exact
        // integer ratio only when it describes the same ScoreFactor.
        let display = factor_f64(row.f32("ScoreFactor").unwrap_or(0.0));
        let exact_hundredths = row.i64_or_zero("BpValue").checked_add(100)
            .filter(|&rate| rate >= 0 && display == rate as f64 / 100.0);
        Self { display, exact_hundredths }
    }

    fn apply(&self, raw: i64) -> i64 {
        if let Some(rate) = self.exact_hundredths {
            let score = (i128::from(raw) * i128::from(rate)).div_euclid(100);
            return i64::try_from(score).unwrap_or(i64::MAX);
        }
        (raw as f64 * self.display).floor() as i64
    }
}

fn score_factor(pkg: &Package, theme: &str, mode: &str, mode_grade: i64) -> RuleResult<ScoreFactor> {
    RuleError::reject_if(!matches!(mode, "NORMAL" | "EASY" | "HARD" | "MONTH_TEAM" | "CHALLENGE"),
        "未知集成战略模式没有结算倍率")?;
    pkg.rogue_detail(theme).and_then(|detail| {
        let rows = detail.list("Difficulties")?;
        let row = find_difficulty_row(&rows, mode_id(mode), mode_grade)?;
        Some(ScoreFactor::from_row(&row))
    }).ok_or_else(|| RuleError::bad_request(format!("当前原包没有 {theme}/{mode}/{mode_grade} 对应的结算倍率行")))
}

fn find_difficulty_row<'a>(
    rows: &'a dtnext_data::List<'a>,
    mode: i64,
    mode_grade: i64,
) -> Option<Record<'a>> {
    for row in rows.records() {
        if row.i64("ModeDifficulty") != Some(mode) {
            continue;
        }
        if row.i64_or_zero("Grade") != mode_grade {
            continue;
        }
        return Some(row);
    }
    None
}

/// f32 内容包数值 → f64，用最短十进制串解析，避免 1.2f32 变成 1.2000000476837158。
fn factor_f64(value: f32) -> f64 {
    value.to_string().parse::<f64>().unwrap_or(value as f64)
}

/// 整数值的倍率按整数下发（官方 706 是 "scoreFactor":0 而不是 0.0）。
fn factor_json(factor: f64) -> Value {
    if factor.fract() == 0.0 {
        json!(factor as i64)
    } else {
        json!(factor)
    }
}

// 仅记录本局已完成的失与得交换。保留萨卡兹已有的收据路径和包版本校验；
// 不从图鉴、历史背包或旧局的展示字段倒推失去的收藏品。
fn exchange_score_path(current: &Value) -> Option<&'static [&'static str]> {
    if current["game"]["mode"] != "NORMAL" {
        return None;
    }
    Topic::parse(current["game"]["theme"].as_str()?)?.profile().settlement.exchange_receipts
}

pub(super) fn start_exchange_score(
    state: &mut PlayerState, pkg: &Package, current: &Value,
) -> RuleResult {
    if let Some(path) = exchange_score_path(current) {
        crate::ext::ext_set(state, path, json!({
            "package": pkg.content_hash, "lost": {},
        }))?;
    }
    Ok(())
}

fn exchange_score(state: &mut PlayerState, pkg: &Package, path: &[&str]) -> Option<Value> {
    crate::ext::ext_get(state, path).filter(|score| {
        score["package"].as_str() == Some(pkg.content_hash.as_str())
            && score["lost"].is_object()
    })
}

pub(super) fn mark_traded_relic(
    state: &mut PlayerState, pkg: &Package, current: &Value, id: &str,
) -> RuleResult {
    let Some(path) = exchange_score_path(current) else { return Ok(()); };
    let Some(mut score) = exchange_score(state, pkg, path) else { return Ok(()); };
    if score["lost"].get(id).is_none() {
        score["lost"][id] = Value::Bool(true);
        crate::ext::ext_set(state, path, score)?;
    }
    Ok(())
}

fn lost_traded_relic_count(state: &mut PlayerState, pkg: &Package, current: &Value) -> i64 {
    let Some(path) = exchange_score_path(current) else { return 0; };
    let Some(score) = exchange_score(state, pkg, path) else { return 0; };
    let held = current["inventory"]["relic"].as_object();
    score["lost"].object_entries()
        .filter(|(id, flag)| flag.as_bool() == Some(true) && !held.is_some_and(|entries| {
            entries.values().any(|item| item["id"].as_str() == Some(id.as_str()))
        }))
        .count() as i64
}

/// Original trace index (not zone-local): distinct accepted grants remain distinct entries.
pub(in crate::rlv2) fn record_step_gain(state:&mut PlayerState, player:&Value, id:&str, kind:&str, count:i64)->RuleResult {
    if count<=0 || player["state"]=="INIT" || !player["cursor"]["zone"].as_i64().is_some_and(|zone|zone>0) { return Ok(()); }
    let Some(step)=player["trace"].as_array().and_then(|trace|trace.len().checked_sub(1)) else { return Ok(()) };
    let index=step.to_string();
    let path=["rlv2","run","steps",index.as_str(),"got"];
    let mut entries:Vec<Value>=crate::ext::ext_read(state,&path)?.unwrap_or_default();
    entries.push(json!({"id":id,"type":kind,"count":count}));
    crate::ext::ext_write(state,&path,&entries)?;
    Ok(())
}

pub(super) fn record_scored_items(state: &mut PlayerState, count: i64) -> RuleResult {
    let path = &["rlv2", "run", "facts", "items"];
    let Some(before) = crate::ext::ext_get_i64(state, path) else { return Ok(()); };
    if count > 0 && state.get(&["rlv2", "current", "player"]).is_some_and(|player|
        player["state"] != "INIT" && player["cursor"]["zone"].as_i64().is_some_and(|zone| zone > 0)) {
        crate::ext::ext_set(state, path, json!(before.saturating_add(count)))?;
    }
    Ok(())
}

fn progress_items(state: &mut PlayerState, current: &Value) -> i64 {
    if let Some(value) = crate::ext::ext_get_i64(state, &["rlv2", "record", "items"]) {
        return value;
    }
    let relic = current["inventory"]["relic"].as_object()
        .map(Map::len)
        .unwrap_or(0);
    let tool = current["inventory"]["exploreTool"].as_object()
        .map(Map::len)
        .unwrap_or(0);
    (relic + tool) as i64
}

fn progress_recruits(state: &mut PlayerState, current: &Value) -> i64 {
    if let Some(value) = crate::ext::ext_get_i64(state, &["rlv2", "record", "recruits"]) {
        return value;
    }
    current["inventory"]["recruit"].as_object()
        .map(|recruit| {
            recruit
                .values()
                .filter(|entry| truthy(entry.get("result")))
                .count()
        })
        .unwrap_or(0) as i64
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_i64().map(|n| n != 0).unwrap_or(true),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Object(map)) => !map.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        _ => false,
    }
}

/// Introduced only on createGame. Older runs retain their original counters.
pub(super) fn start_run_facts(state: &mut PlayerState) -> RuleResult {
    crate::ext::ext_set(state, &["rlv2", "run", "facts"], json!({
        "items":0, "scoredRecruits":0
    }))?;
    Ok(())
}

pub(super) fn record_opening(state: &mut PlayerState, inventory: &Value, group: &str) -> RuleResult {
    let (_, relics) = relic_and_band(inventory);
    crate::ext::ext_set(state, &["rlv2", "run", "initialRecruitGroup"], json!(group))?;
    crate::ext::ext_set(state, &["rlv2", "run", "initial", "relics"], json!(relics))?;
    Ok(())
}

pub(super) fn record_recruit(
    state: &mut PlayerState, pkg: &Package,
    current: &Value,
    ticket: &Value,
    result: &Value,
    cost: i64,
) -> RuleResult {
    // A committed hire or promotion counts at the action that produced it,
    // independently of whether the presentation adapter emits a history row.
    let initial = ticket["from"] == "initial" || current["player"]["state"] == "INIT";
    if result["isCure"] != true && !initial && current["player"]["cursor"]["zone"].as_i64().is_some_and(|z| z > 0)
        && common::member_profession(pkg, result).is_some() {
        let path = &["rlv2", "run", "facts", "scoredRecruits"];
        if let Some(n) = crate::ext::ext_get_i64(state, path) {
            crate::ext::ext_set_i64(state, path, n.saturating_add(1))?;
        }
    }
    if current["game"]["theme"].as_str().and_then(Topic::parse)
        .is_some_and(|topic| !topic.profile().settlement.summary.trace_recruit_record)
    {
        return Ok(());
    }
    let (key, entry) = if result["isUpgrade"] == true {
        ("upgrades", json!({"charId":result["charId"], "cost":cost}))
    } else {
        ("recruits", json!({"charId":result["charId"], "type":result["type"], "cost":cost}))
    };
    let index;
    let path: &[&str] = if initial {
        &["rlv2", "run", "initial", key]
    } else {
        let Some(step) = current["player"]["trace"].as_array().and_then(|trace| trace.len().checked_sub(1)) else {
            return Ok(());
        };
        index = step.to_string();
        &["rlv2", "run", "steps", &index, key]
    };
    let mut entries: Vec<Value> = crate::ext::ext_read(state, path)?.unwrap_or_default();
    entries.push(entry);
    crate::ext::ext_write(state, path, &entries)?;
    Ok(())
}

/// 原生 detailStr 使用 zlib；没有该次访问的业务收据就不补写细项。
fn build_detail_str(
    state: &mut PlayerState,
    theme: &str,
    brief: &Value,
    record: &Value,
) -> RuleResult<String> {
    let troop_chars = record
        .get("troopChars")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let mut object = Map::new();
    object.insert("brief".into(), brief.clone());
    object.insert("troopChars".into(), troop_chars);
    let profile = Topic::parse(theme).ok_or_else(invalid)?.profile();
    if !profile.settlement.hooks.history(state, brief, record, &mut object) {
        let current = state.get(&["rlv2", "current"]).ok_or_else(common::no_run)?;
        let trace = current["player"]["trace"].as_array().map(Vec::as_slice).unwrap_or_default();
        let map = &current["map"];
        let initial = crate::ext::ext_get(state, &["rlv2", "run", "initial"]).unwrap_or_default();
        let group = crate::ext::ext_get(state, &["rlv2", "run", "initialRecruitGroup"]);
        object.insert(
            "initial".into(),
            json!({
                "mode": brief["mode"],
                "band": brief["band"],
                "relics": initial["relics"].as_array().map(Vec::as_slice).unwrap_or_default(),
                "support": initial["support"].str_or_empty(),
                "recruitSet": group,
                "recruits": initial["recruits"].as_array().map(Vec::as_slice).unwrap_or_default(),
                "upgrades": initial["upgrades"].as_array().map(Vec::as_slice).unwrap_or_default(),
            }),
        );
        let success = brief.field_i64("success").unwrap_or(0);
        let end_zone = brief.field_str("endZoneId")
            .unwrap_or_default();
        let history = crate::ext::ext_get(state, &["rlv2", "run", "steps"]).unwrap_or_default();
        let purchases = crate::ext::ext_get(state, &["rlv2", "run", "endingDetails", "purchase"]).unwrap_or_default();
        let completed = crate::ext::ext_get(state, &["rlv2", "run", "completedVisits"]).unwrap_or_default();
        let mut ordinal = std::collections::BTreeMap::new();
        let visits: Vec<_> = trace.iter().map(|step| {
            let zone = step["zone"].i64_or_zero();
            let (x,y) = (step["position"]["x"].i64_or_zero(), step["position"]["y"].i64_or_zero());
            let n = ordinal.entry((zone,x,y)).or_insert(0_usize);
            *n += 1;
            format!("{zone}:{x}:{y}:{n}")
        }).collect();
        let mut zones = Vec::new();
        for zone in trace_zone_order(trace) {
            let base = record_zone(map, zone);
            let zone_id = base.field_str("zoneId")
                .unwrap_or_default()
                .to_string();
            let pass = end_zone.is_empty() || zone_id != end_zone;
            let entries: Vec<_> = trace
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.field_i64("zone") == Some(zone))
                .collect();
            let last = entries.len().saturating_sub(1);
            let steps: Vec<Value> = entries
                .into_iter()
                .enumerate()
                .map(|(index, (trace_index, entry))| {
                    let x = entry["position"]["x"].i64_or_zero();
                    let y = entry["position"]["y"].i64_or_zero();
                    let receipt = completed.get(&visits[trace_index]);
                    let node_type = receipt.and_then(|r| r.field_i64("type"))
                        .or_else(|| trace_node(map, entry).and_then(|node| node.field_i64("type"))).unwrap_or(0);
                    let failed_tail = success != 1
                        && !end_zone.is_empty()
                        && zone_id == end_zone
                        && index == last;
                    let mut step = json!({
                        "index": format!("{}", x * 100 + y),
                        "position": { "x": x, "y": y },
                        "type": node_type,
                        "pass": receipt.is_some() || !failed_tail,
                    });
                    let detail = &history[trace_index.to_string()];
                    for key in ["battle", "recruits", "upgrades", "scenes", "shop", "got", "alchemy", "module"] {
                        if let Some(value) = detail.get(key) {
                            step[key] = value.clone();
                        }
                    }
                    let buys: Vec<_> = purchases[trace_index.to_string()].array_items().filter_map(|row| {
                        let id = row.field_str("id")?;
                        let cost = row.field_i64("paid")?;
                        Some(json!({"id":id,"cost":cost}))
                    }).collect();
                    if !buys.is_empty() {
                        if !step["shop"].is_object() { step["shop"] = json!({}); }
                        step["shop"]["buys"] = Value::Array(buys);
                    }
                    step
                })
                .collect();
            zones.push(json!({
                "index": base.get("index").cloned().unwrap_or(json!(zone)),
                "zoneId": zone_id,
                "variation": base.get("variation").cloned().unwrap_or_else(|| json!([])),
                "pass": pass,
                "steps": steps,
                "snapRecruits": [],
                "snapSettleCover": [],
            }));
        }
        object.insert("zones".into(), Value::Array(zones));
    }
    let bytes = serde_json::to_vec(&object)?;
    Ok(BASE64.encode(zlib_stored(&bytes)))
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    out.push(0x78);
    out.push(0x01);
    let mut offset = 0usize;
    if data.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
    }
    while offset < data.len() {
        let chunk = (data.len() - offset).min(0xffff);
        let last = offset + chunk == data.len();
        out.push(if last { 0x01 } else { 0x00 });
        let len = chunk as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(&data[offset..offset + chunk]);
        offset += chunk;
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn adler32(data: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for byte in data {
        a = (a + u32::from(*byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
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

fn record_i64(record: &Value, key: &str) -> i64 {
    record.get(key).and_then(Value::as_i64).unwrap_or(0)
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

const EVENT_TYPE_ENUM: &str = "enum__Torappu_RoguelikeEventType";

pub struct SettleSummary {
    pub theme: String,
    pub brief: Value,
    pub record: Value,
    frozen: FrozenScore,
    cause: &'static str,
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
        crate::ext::ext_write(state, &["rlv2", "run", "terminalScore"], &self.frozen)?;
        crate::ext::ext_set(state, &["rlv2", "run", "terminalCause"], json!(self.cause))?;
        state.save_part(RunSection::Record, json!({"brief": self.brief}))?;
        Ok(())
    }
}

/// 官服 702 从绀碧摇篮返回第五层终战，endZoneId 仍按首次到达顺序取末层 zone_7。
pub(in crate::rlv2) fn build_summary(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    outcome: RunTermination<'_>,
) -> RuleResult<SettleSummary> {
    let success = outcome.success();
    common::require_current_settlement_policy(state, pkg)?;
    let current = state.get(&["rlv2", "current"]).ok_or_else(common::no_run)?;
    let theme = current_theme(&current).ok_or_else(invalid)?;
    let rules = Topic::parse(&theme).ok_or_else(invalid)?.profile().settlement;
    let game = current.get("game").cloned().unwrap_or_else(|| json!({}));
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
    let cnt_battle_normal = run_counter(state, &["rlv2", "run", "battles", "normal"]);
    let cnt_battle_elite = run_counter(state, &["rlv2", "run", "battles", "elite"]);
    let cnt_battle_boss = run_counter(state, &["rlv2", "run", "battles", "boss"]);
    let cnt_kill_enemy = run_counter(state, &["rlv2", "run", "killEnemy"]);
    let cnt_shop_buy = run_counter(state, &["rlv2", "run", "shopBuy"])
        .max(crate::rlv2::ending_details::purchase_count(state)?);
    let cnt_upgrade_char = run_counter(state, &["rlv2", "run", "upgradeChar"]);
    let cnt_protect_box = run_counter(state, &["rlv2", "run", "protectBox"]);

    let level = property.field_i64("level").unwrap_or(0);
    let hp = property["hp"]["current"].i64_or_zero();
    let gold = property.field_i64("gold").unwrap_or(0);
    let population_cost = property["population"]["cost"].i64_or_zero();
    let population_max = property["population"]["max"].i64_or_zero();
    // A streak is not a lifetime count. Legacy runs can only contribute their
    // retained, completed battle facts; never invent a perfect from the final streak.
    let perfect_battle = crate::ext::ext_get_i64(state, &["rlv2", "run", "perfectBattle"])
        .unwrap_or_else(|| crate::ext::ext_get(state, &["rlv2", "run", "steps"]).unwrap_or_default()
            .object_values().filter(|s| s["battle"]["prefect"].as_i64() == Some(1)).count() as i64);

    let (band, relic_list) = relic_and_band(&inventory);
    let explore_tools = slot_id_list(inventory.get("exploreTool"));

    let zone_order = trace_zone_order(&trace);
    let cnt_zone = zone_order.len() as i64;
    let zones: Vec<Value> = zone_order
        .iter()
        .map(|zone| record_zone(&map, *zone))
        .collect();
    let mut cnt_arrived_node_type = Map::new();
    for entry in &trace {
        let node_type = trace_node(&map, entry)
            .and_then(|node| node.get("type"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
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
    let cnt_recruit_char = troop_chars.len() as i64
        + run_counter(state, &["rlv2", "run", "retiredMercenaries"]);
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

    let ending = match outcome {
        RunTermination::Victory(id) => {
            if theme == "rogue_6" {
                let detail = pkg.rogue_detail(&theme).or_internal("缺少结局主题定义")?;
                RuleError::internal_if(detail.dict_record("Endings", id).is_none(), "本场实际结局不在当前主题原包")?;
            }
            id
        }
        _ => "",
    };
    let mode = game.field_str("mode")
        .unwrap_or("NORMAL")
        .to_string();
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
    let shares = mode == "NORMAL" && super::runtime::opening::activity::supports_seeds(pkg, &theme);
    let seed = if shares || rules.summary.seed_and_failure {
        crate::ext::ext_get(state, &["rlv2","run","seed"]).filter(|v|v.as_str().is_some_and(|s|!s.is_empty()))
            .or_else(|| if shares && !super::runtime::opening::activity::is_seeded(state) { super::random::RunRandom::share_current(state, &theme, mode_grade).map(Value::String) } else { None })
    } else { None };
    if let Some(token) = seed {
        brief.insert("seed".into(), token);
    } else if rules.summary.seed_and_failure {
        brief.insert("seed".into(), json!(""));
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
    record.insert("cntBattleNormal".into(), json!(cnt_battle_normal));
    record.insert("cntBattleElite".into(), json!(cnt_battle_elite));
    record.insert("cntBattleBoss".into(), json!(cnt_battle_boss));
    record.insert("cntArrivedNode".into(), json!(trace.len() as i64));
    record.insert("cntRecruitChar".into(), json!(cnt_recruit_char));
    record.insert("cntUpgradeChar".into(), json!(cnt_upgrade_char));
    record.insert("cntKillEnemy".into(), json!(cnt_kill_enemy));
    record.insert("cntShopBuy".into(), json!(cnt_shop_buy));
    record.insert("cntPerfectBattle".into(), json!(perfect_battle));
    record.insert("cntProtectBox".into(), json!(cnt_protect_box));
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
    let settlement_mode = game["mode"].as_str().or_bad_request("集成战略对局缺少模式")?;
    let brief = Value::Object(brief);
    let frozen = FrozenScore::capture(state, pkg, &theme, settlement_mode, game["modeGrade"].i64_or_zero(),
        &record, &brief, success, &current)?;
    Ok(SettleSummary { theme, brief, record, frozen, cause: outcome.cause() })
}

/// missionBp 只含委托新增收益，常规探索和实践者报酬分别列在 score 与 monthTeam。
pub fn build_settle_outer(
    outer_before: &Value, outer_after: &Value, mission_samples: i64, relic_samples: i64,
) -> Value {
    let point_after = outer_get_i64(outer_after, "bp", "point");
    let gp = outer_get_i64(outer_after, "buff", "pointOwned")
        - outer_get_i64(outer_before, "buff", "pointOwned");
    let mut result = json!({
        "mission": {
            "before": outer_mission_list(outer_before),
            "after": outer_mission_list(outer_after),
        },
        "missionBp": bp_entry(point_after - relic_samples - mission_samples, point_after - relic_samples),
        "relicBp": bp_entry(point_after - relic_samples, point_after),
        "totemBp": bp_entry(point_after, point_after),
        "relicUnlock": [],
        "totemUnlock": [],
        "gp": gp,
    });
    let mut unlocked = Vec::new();
    for field in ["relic", "activeTool"] {
        for (id, row) in outer_after["collect"][field].object_entries() {
            if (id.starts_with("rogue_2_")
                || field == "relic" && (id.starts_with("rogue_4_") || id.starts_with("rogue_5_")))
                && row["state"].as_i64() == Some(2)
                && outer_before["collect"][field][id]["state"].as_i64() != Some(2)
            {
                unlocked.push(id);
            }
        }
    }
    result["relicUnlock"] = json!(unlocked);
    if let Some(rows) = outer_after["collect"]["scrap"].as_object()
    {
        let previous = outer_before["collect"]["scrap"].as_object();
        let unlocked = rows
            .iter()
            .filter_map(|(id, item)| {
                let attained = |item: &Value| item.field_i64("state") == Some(2);
                (attained(item) && !previous.and_then(|rows| rows.get(id)).is_some_and(attained))
                    .then_some(id)
            })
            .collect::<Vec<_>>();
        result["scrapUnlock"] = json!(unlocked);
    }
    result
}

fn bp_entry(before: i64, after: i64) -> Value {
    json!({ "cnt": after - before, "from": before, "to": after })
}

/// 局外本月委托槽位 → mission 列表（结算协议下发 MissionItem 的 id，不是槽位）。
fn outer_mission_list(outer: &Value) -> Vec<Value> {
    outer["mission"]["list"].as_array()
        .map(|slots| {
            slots
                .iter()
                .map(|slot| slot.get("mission").cloned().unwrap_or(Value::Null))
                .collect()
        })
        .unwrap_or_default()
}

fn run_counter(state: &mut PlayerState, path: &[&str]) -> i64 {
    crate::ext::ext_get_i64(state, path).unwrap_or(0)
}

fn slot_number(key: &str) -> i64 {
    let digits: String = key
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().unwrap_or(0)
}

fn slot_ids(object: Option<&Value>) -> Vec<String> {
    let map = some_or!(object.and_then(Value::as_object), return Vec::new());
    let mut slots: Vec<&String> = map.keys().collect();
    slots.sort_by_key(|key| slot_number(key));
    slots
        .into_iter()
        .filter_map(|slot| map[slot].field_str("id"))
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect()
}

fn slot_id_list(object: Option<&Value>) -> Vec<String> {
    match object {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.field_str("id"))
            .map(str::to_string)
            .collect(),
        other => slot_ids(other),
    }
}

/// 官服 702 的分队占用藏品槽，但 record.relicList 排除分队 ID。
fn relic_and_band(inventory: &Value) -> (String, Vec<String>) {
    let relic = inventory.get("relic");
    let mut band = String::new();
    if let Some(map) = relic.and_then(Value::as_object) {
        let mut slots: Vec<&String> = map.keys().collect();
        slots.sort_by_key(|key| slot_number(key));
        for slot in slots {
            let id = some_or!(map[slot].field_str("id"), continue);
            if band.is_empty() && id.split('_').any(|seg| seg == "band") {
                band = id.to_string();
            }
        }
    }
    let relics = slot_ids(relic)
        .into_iter()
        .filter(|id| !is_band_relic(id))
        .collect();
    (band, relics)
}

fn is_band_relic(id: &str) -> bool {
    id.split('_').any(|seg| seg == "band")
}

fn trace_zone_order(trace: &[Value]) -> Vec<i64> {
    let mut order = Vec::new();
    for entry in trace {
        if let Some(zone) = entry.field_i64("zone") {
            if !order.contains(&zone) {
                order.push(zone);
            }
        }
    }
    order
}

fn trace_node<'a>(map: &'a Value, entry: &Value) -> Option<&'a Value> {
    let zone = entry.field_i64("zone")?;
    let x = entry["position"]["x"].i64_or_zero();
    let y = entry["position"]["y"].i64_or_zero();
    let nodes = map
        .get("zones")?
        .get(zone.to_string().as_str())?
        .get("nodes")?;
    if let Some(node) = nodes.get(format!("{}", x * 100 + y).as_str()) {
        return Some(node);
    }
    nodes.as_object()?.values().find(|node| {
        node["pos"]["x"].as_i64() == Some(x)
            && node["pos"]["y"].as_i64() == Some(y)
    })
}

fn record_zone(map: &Value, zone: i64) -> Value {
    let key = zone.to_string();
    let Some(zone_value) = map.get("zones").and_then(|zones| zones.get(&key)) else {
        return json!({
            "index": zone,
            "zoneId": format!("zone_{zone}"),
            "variation": [],
        });
    };
    json!({
        "index": zone_value.get("index").and_then(Value::as_i64).unwrap_or(zone),
        "zoneId": zone_value
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("zone_{zone}")),
        "variation": zone_value.get("variation").cloned().unwrap_or_else(|| json!([])),
    })
}

fn collect_troop_chars(troop: &Value) -> Vec<Value> {
    let chars = some_or!(troop.field_object("chars"), return Vec::new());
    let mut slots: Vec<&String> = chars.keys().collect();
    slots.sort_by_key(|key| slot_number(key));
    slots
        .into_iter()
        .map(|slot| {
            let char = &chars[slot];
            json!({
                "instId": char
                    .get("instId")
                    .map(value_text)
                    .unwrap_or_else(|| slot.clone()),
                "charId": char.get("charId").and_then(Value::as_str).unwrap_or(""),
                "type": char.get("type").and_then(Value::as_str).unwrap_or("NORMAL"),
                "upgradePhase": char.get("upgradePhase").and_then(Value::as_i64).unwrap_or(0),
                "evolvePhase": char.get("evolvePhase").and_then(Value::as_i64).unwrap_or(0),
                "level": char.get("level").and_then(Value::as_i64).unwrap_or(1),
            })
        })
        .collect()
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn inner_mission_fields(player: &Value) -> (bool, Value) {
    // 702 抓包：player.innerMission 是数组 [{tmpl, progress}]，brief.innerMission=true、
    // innerMissionProcess 取首个委托的 progress。
    match player.get("innerMission") {
        Some(Value::Array(items)) if !items.is_empty() => {
            let progress = items[0]
                .get("progress")
                .cloned()
                .or_else(|| player.get("innerMissionProcess").cloned())
                .unwrap_or(Value::Null);
            (true, progress)
        }
        Some(Value::Object(mission)) if !mission.is_empty() => (
            true,
            mission.get("progress").cloned().unwrap_or(Value::Null),
        ),
        Some(Value::Bool(true)) => (
            true,
            player
                .get("innerMissionProcess")
                .cloned()
                .unwrap_or(Value::Null),
        ),
        _ => (false, Value::Null),
    }
}

/// player.nodeMission → 官方 record.nodeMission（`{任务 id: state}` 映射；702 抓包）。
/// 已是映射形状的存档原样保留；缺失给空映射。
fn node_mission_map(player: &Value) -> Value {
    let Some(mission) = player.get("nodeMission") else {
        return json!({});
    };
    if let (Some(id), Some(state)) = (
        mission.field_str("id"),
        mission.get("state"),
    ) {
        let mut map = Map::new();
        map.insert(id.to_string(), state.clone());
        return Value::Object(map);
    }
    match mission {
        Value::Object(_) => mission.clone(),
        _ => json!({}),
    }
}

/// rogue_2 charBuff：编队干员身上的 mutation 列表（charBuff 数组）按编队序去重
/// （264 抓包 record.charBuff=["rogue_2_mutation_2"]，706 为空）。
fn char_buff_list(troop: &Value) -> Vec<String> {
    let chars = some_or!(troop.field_object("chars"), return Vec::new());
    let mut slots: Vec<&String> = chars.keys().collect();
    slots.sort_by_key(|key| slot_number(key));
    let mut out: Vec<String> = Vec::new();
    for slot in slots {
        let buffs = some_or!(chars[slot].field_array("charBuff"), continue);
        for buff in buffs {
            let Some(id) = buff.as_str() else { continue };
            if !id.is_empty() && !out.iter().any(|seen| seen == id) {
                out.push(id.to_string());
            }
        }
    }
    out
}
