//! `/rlv2/gameSettle` 消费 GAME_SETTLE，生成 game、outer 与 delta_sections。
//!
//! 证据优先级：
//! 1. 官服抓包 D:/develop/DoctorateTs/reference/tmp/rlv2_gameSettle_res_*.json +
//!    rlv2_gameSettle_response{264,706}.json（6 对 pre→settle，逐字段复算，见 tmp/s186/NOTES.md）；
//! 2. 2.7.71 真实存档 D:/develop/DoctorateTs/data/user/databases/1.json（outer 各节形状与上限）；
//! 3. 参考实现 D:/develop/DoctorateTs/app/game/modules/roguelike/settle.ts（exploreBreakdown 口径）；
//! 4. 内容包 roguelike_topic_table（Details.<theme>.Difficulties 的 ScoreFactor、Milestones 的
//!    TokenNum 上限；一律现读，不写死主题常量）。
//!
//! 样本限制与实现取舍：
//! - buff 效率 6/6 抓包都是 1.2000000000000002，来源不明（参考实现非 rogue_6 为 1），先常量化；
//! - 水月与萨米 buff.score 上限按客户端的内容包公式计算；其他主题保留原实测上限；
//! - 萨米、界园及黑流树海常规行动按内容包比例累计成长点。
//! - HARD 难度在内容包 Difficulties 里没有 ModeDifficulty=3 行，2125 抓包 factor=1.2，等于
//!   普通难度 Grade=4 的 1.2：先按「HARD 回退到 (NORMAL, 4)」处理（单样本 WEAK）；
//! - detailStr 用未压缩的 zlib stored block，客户端可解码，体积大于官服样本。
//! - detailStr 按 player.trace 合并本局采集的战斗和招募，未采集的场景与商店细项省略。
//! - game.challenge 只按 mode==CHALLENGE 生成空 items + mission{before=brief.innerMission,...}，
//!   706 单样本；
//! - 黑流树海另结算生命游戏、源流样本、本月委托与实践者报酬。
//!
//! 行尾沿用仓库约定 CRLF；本文件不引入新依赖。

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Map, Value, json};

use crate::RuleError;
use super::common::{default_ending, mode_id};
use super::{RLV2_DETAILS, RLV2_TABLE};

/// 通过层数档位分（下标 = 通过层数，>7 按 7 截取）。rogue_6 第 1 档为 40（参考实现实测）。
const ZONE_SCORES: [i64; 8] = [0, 30, 80, 150, 270, 400, 550, 650];
/// 通过层数档位分（黑流树海 / rogue_6）：第 1 档 40，其余同上。
const ZONE_SCORES_ROGUE6: [i64; 8] = [0, 40, 80, 150, 270, 400, 550, 650];

/// buff 效率常量：6/6 抓包都是 1.2000000000000002（比 1.2 大 1 ulp，1.0 + 0.2 在 f64 里
/// 恰好等于 1.2，拼不出抓包的浮点形状，故直接用字面量）。来源未知，WEAK。
const BUFF_EFFICIENCY: f64 = 1.2000000000000002;

/// 水月与萨米：常规结算视图用成长点总量乘得分兑换比计算累计上限。
fn buff_score_cap(pkg: &Package, theme: &str) -> Option<i64> {
    if !matches!(theme, "rogue_2" | "rogue_3") {
        return Some(22400); // 其他主题保留原实测上限。
    }
    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme)?;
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

pub(crate) fn clear_current(state: &mut PlayerState) -> Result<(), RuleError> {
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

/// 结算响应与强制下发的 outer 节名。
pub struct GameSettleOutcome {
    pub theme: String,
    pub game: Value,
    pub outer: Value,
    pub mission_samples: i64,
    pub relic_samples: i64,
    pub sp_operator_info: Vec<Value>,
}

/// 消费 current.player.pending 里的 GAME_SETTLE，返回结算响应三段，并清空 current。
///
/// 失败模式：
/// - current 为空 / 无 current.game 主题（无对局）→ 400「当前没有进行中的集成战略对局」；
/// - current 存在但 pending 里没有 GAME_SETTLE → 400「当前没有待结算的集成战略对局」；
/// - GAME_SETTLE 的 content/result/brief/record 形状不对 → 400「结算数据无效」。
///
/// 成功时副作用：outer.<theme>.{bp.point,buff.score} 记账、clear dnExt.rlv2.truth、
/// current 八节置 null（与官方响应 playerDataDelta 一致）。record 不改写（阶段 D）。
pub fn game_settle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<GameSettleOutcome, RuleError> {
    let mut candidate = state.fork();
    let outcome = game_settle_inner(&mut candidate, pkg, now)?;
    *state = candidate;
    Ok(outcome)
}

fn game_settle_inner(
    state: &mut PlayerState, pkg: &Package, now: i64,
) -> Result<GameSettleOutcome, RuleError> {
    let current = state.get(&["rlv2", "current"]).ok_or_else(no_run)?;
    if current.is_null() {
        return Err(no_run());
    }
    let player = current.get("player").ok_or_else(no_run)?;
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let settle = pending
        .iter()
        .find(|event| event.get("type").and_then(Value::as_str) == Some("GAME_SETTLE"))
        .ok_or_else(|| RuleError::bad_request("当前没有待结算的集成战略对局"))?;
    let content = settle.get("content").ok_or_else(invalid)?;
    let success = content.get("success").and_then(Value::as_i64).unwrap_or(0);
    // detailStr / popReport 由调用方（battleFinish/giveUpGame）生成，结算只校验存在性，
    // 不改写：官方结算响应里没有这两个键。
    let _detail_str = content.get("detailStr");
    let _pop_report = content.get("popReport");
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
            brief
                .get("theme")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .ok_or_else(invalid)?;
    let mode = brief
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("NORMAL")
        .to_string();
    let mode_grade = brief.get("modeGrade").and_then(Value::as_i64).unwrap_or(0);

    // ---- outer 结算前快照 ----
    let outer_before = state
        .get(&["rlv2", "outer", &theme])
        .unwrap_or_else(|| Value::Object(Map::new()));
    let mut outer = ensure_outer_sections(outer_before);
    if theme == "rogue_1" {
        crate::rlv2::phantom::endings::settle(
            state, pkg, &current, &mut outer, &brief, &record, success == 1,
        )?;
        crate::rlv2::phantom::opening::sync_modes(pkg, &mut outer, now);
    }
    if theme == "rogue_2" && success == 1 {
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme)
            .ok_or_else(|| RuleError::internal("水月与深蓝之树主题缺失"))?;
        crate::rlv2::caerula::story::record_clear(state, &detail, &mut outer, &brief, now)?;
    }
    if theme == "rogue_6" {
        crate::rlv2::blackstream::progress::settle(state, pkg, &mut outer, &current, &brief, success == 1, now)?;
    }
    if theme == "rogue_3" {
        crate::rlv2::sami::progress::settle(state, pkg, &mut outer, &current, &brief, success == 1, now)?;
    }
    if theme == "rogue_4" {
        crate::rlv2::sarkaz::progress::settle(state, pkg, &mut outer, &current, &brief, success == 1, now)?;
    }
    if theme == "rogue_6" && mode == "NORMAL" {
        crate::rlv2::blackstream::opening::settle_normal_opening(
            state, &current, &mut outer, mode_grade, success == 1,
        )?;
        if let Some(Value::Object(discovered)) =
            crate::ext::ext_get(state, &["rlv2", "run", "scrapDiscovered"])
        {
            for id in discovered.keys() {
                outer["collect"]["scrap"][id] = json!({"state":2,"progress":[]});
            }
        }
    }
    if theme == "rogue_5" && mode == "NORMAL" {
        crate::rlv2::jiyuan::progress::settle_normal(state, pkg, &mut outer, &brief, success == 1, now);
    }
    let bp_from = outer_get_i64(&outer, "bp", "point");
    let buff_score_before = outer_get_i64(&outer, "buff", "score");
    let point_owned_before = outer_get_i64(&outer, "buff", "pointOwned");

    // ---- score ----
    let growth_score_cap = buff_score_cap(pkg, &theme);
    let mut score = build_score(
        state, pkg, &theme, &mode, mode_grade, &record, &brief, success, &current, &outer,
        growth_score_cap,
    )?;
    let score_i64 = score.get("score").and_then(Value::as_i64).unwrap_or(0);
    let ordinary_rewards = theme != "rogue_5" || mode == "NORMAL";
    let bp_gain = if ordinary_rewards {
        score.pointer("/bp/cnt").and_then(Value::as_i64).unwrap_or(0)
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
        if matches!(theme.as_str(), "rogue_1" | "rogue_3" | "rogue_4" | "rogue_5" | "rogue_6") {
            bp.insert("cnt".into(), json!(bp_to - bp_from));
        }
    }
    let mut buff_score_after = if matches!(theme.as_str(), "rogue_4" | "rogue_5" | "rogue_6") {
        buff_score_before.saturating_add(if mode == "NORMAL" { score_i64 } else { 0 })
    } else if theme == "rogue_2" && mode != "NORMAL" {
        buff_score_before
    } else {
        advance_buff_score(buff_score_before, score_i64, growth_score_cap)
    };
    score["accumulation"] = json!([buff_score_before, buff_score_after]);

    if theme == "rogue_1" && bp_to > bp_from {
        let ratio = pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
            .and_then(|root| root.table("Constant")?.f32("OuterBuffTokenRatio"))
            .map(|ratio| ratio as i64)
            .filter(|ratio| *ratio > 0)
            .unwrap_or(10);
        let path = ["rlv2", "progress", &theme, "candleRemainder"];
        let remainder = crate::ext::ext_get_i64(state, &path).unwrap_or(bp_from % ratio);
        let candles = remainder.saturating_add(bp_to - bp_from);
        let available = crate::rlv2::development::remaining_growth_cost(
            pkg, &theme, outer.pointer("/buff/unlocked"), now,
        )
        .saturating_sub(point_owned_before)
        .max(0);
        let earned = (candles / ratio).min(available);
        let after = point_owned_before.saturating_add(earned);
        crate::ext::ext_set_i64(state, &path, candles % ratio)?;
        outer["buff"]["pointOwned"] = json!(after);
        score["gp"] = json!(earned);
        score["gpChange"] = json!([point_owned_before, after]);
    }

    if matches!(theme.as_str(), "rogue_2" | "rogue_3" | "rogue_4" | "rogue_5" | "rogue_6") && mode == "NORMAL" {
        let growth_left =
            crate::rlv2::development::remaining_growth_cost(pkg, &theme, outer.pointer("/buff/unlocked"), now);
        let ratio = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, &theme)
            .and_then(|detail| detail.table("GameConst"))
            .and_then(|constants| constants.i64("GpScoreRatio"))
            .filter(|ratio| *ratio > 0)
            .unwrap_or(200);
        let path = ["rlv2", "progress", &theme, "operatorRemainder"];
        let saved = if matches!(theme.as_str(), "rogue_2" | "rogue_3" | "rogue_4") {
            buff_score_before.max(0) % ratio
        } else {
            crate::ext::ext_get_i64(state, &path).unwrap_or(0).max(0)
        };
        if theme == "rogue_4" {
            let cost = outer_get_i64(&outer, "buff", "pointCost");
            let score_cap = growth_left.saturating_add(cost).saturating_mul(ratio);
            buff_score_after = buff_score_after.min(score_cap).max(buff_score_before);
            score["accumulation"] = json!([buff_score_before, buff_score_after]);
        }
        let available = growth_left.saturating_sub(point_owned_before).max(0);
        let total = saved.saturating_add(score_i64.max(0));
        let earned = (total / ratio).min(available);
        let point_owned = point_owned_before.saturating_add(earned);
        let remainder = if earned == available {
            0
        } else {
            total % ratio
        };
        if theme != "rogue_3" {
            crate::ext::ext_set_i64(state, &path, remainder)?;
        }
        outer["buff"]["pointOwned"] = json!(point_owned);
        score["gp"] = json!(earned);
        score["gpChange"] = json!([point_owned_before, point_owned]);
        if theme == "rogue_6" && success == 1 {
            let unlocked = outer.pointer("/buff/unlocked");
            let bonus = [21, 58, 62, 63, 64].into_iter().filter(|i| {
                unlocked.and_then(|rows| rows.get(format!("rogue_6_outbuff_{i}")))
                    .is_some_and(|value| value.as_i64().unwrap_or(0) > 0 || value.as_bool() == Some(true))
            }).count() as i64 * 5;
            if bonus != 0 {
                let cap = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme)
                    .and_then(|detail| detail.table("GameConst"))
                    .and_then(|row| row.i64("BankMaxGold")).unwrap_or(999);
                let current = outer_get_i64(&outer, "bank", "current");
                let after = current.saturating_add(bonus).min(cap).max(current);
                outer["bank"]["current"] = json!(after);
                outer["bank"]["record"] = json!(outer_get_i64(&outer, "bank", "record").max(after));
            }
        }
    }
    let mut final_points = bp_to;
    let mut mission_samples = 0;
    let mut relic_samples = 0;
    let mut month_team = None;
    let mut sami_challenge = None;
    if theme == "rogue_3" {
        if mode == "MONTH_TEAM" {
            month_team = crate::rlv2::sami::modes::settle_month_team(
                state, pkg, &mut outer, &current, bp_from, bp_cap.unwrap_or(i64::MAX), now,
            )?;
            final_points = month_team.as_ref().and_then(|team| team.pointer("/bp/to"))
                .and_then(Value::as_i64).unwrap_or(bp_from);
        } else if mode == "CHALLENGE" {
            sami_challenge = crate::rlv2::sami::modes::settle_challenge(state, pkg, &mut outer, &current, now)?;
        }
    }
    let mut phantom_challenge = None;
    if theme == "rogue_1" {
        let predefined = crate::rlv2::phantom::opening::settle_predefined(
            state, pkg, &current, &mut outer, now,
        )?;
        if mode == "MONTH_TEAM" {
            month_team = predefined;
            final_points = month_team.as_ref().and_then(|team| team.pointer("/bp/to"))
                .and_then(Value::as_i64).unwrap_or(bp_from);
        } else if mode == "CHALLENGE" {
            phantom_challenge = predefined;
        }
    }
    let mut sarkaz_challenge = None;
    let mut caerula_challenge = None;
    let mut jiyuan_challenge = None;
    if matches!(theme.as_str(), "rogue_4" | "rogue_5" | "rogue_6") {
        let start = current.pointer("/game/start").and_then(Value::as_i64).unwrap_or(now);
        let cap = bp_cap.unwrap_or(i64::MAX);
        if mode == "NORMAL" {
            mission_samples = crate::rlv2::monthly::settle_missions(
                state, pkg, now, start, &theme, &mut outer, &record, success == 1, cap.saturating_sub(bp_to).max(0),
            )?;
            final_points = bp_to.saturating_add(mission_samples);
        } else if mode == "MONTH_TEAM" {
            let id = current.pointer("/game/predefined").and_then(Value::as_str).unwrap_or_default();
            month_team = crate::rlv2::monthly::settle_practitioner(state, pkg, now, start, &theme, id, &mut outer, bp_from, cap)?;
            final_points = month_team.as_ref().and_then(|team| team.pointer("/bp/to")).and_then(Value::as_i64).unwrap_or(bp_from);
        } else if theme == "rogue_4" && mode == "CHALLENGE" {
            sarkaz_challenge = Some(crate::rlv2::sarkaz::progress::settle_challenge(
                state, pkg, &current, &mut outer, &brief, &record, success == 1, now,
            )?);
        } else if theme == "rogue_5" && mode == "CHALLENGE" {
            jiyuan_challenge = crate::rlv2::jiyuan::progress::settle_challenge(
                state, pkg, &current, &mut outer, now,
            )?;
        }
    }
    if theme == "rogue_6" {
        crate::rlv2::blackstream::relic_archive::settle(
            state, pkg, &mut outer, &current, &brief, &record, success == 1, now,
        )?;
    }
    if theme == "rogue_2" {
        let collected = crate::rlv2::caerula::progress::settle(
            state, pkg, &mut outer, &current, &brief, &record, success == 1, now,
        )?;
        relic_samples = collected.saturating_mul(crate::rlv2::caerula::progress::COLLECTION_SAMPLES)
            .min(bp_cap.unwrap_or(i64::MAX).saturating_sub(final_points).max(0));
        final_points = final_points.saturating_add(relic_samples);
        crate::rlv2::caerula::modes::sync_outer(pkg, &mut outer, now);
        if mode == "MONTH_TEAM" {
            month_team = crate::rlv2::caerula::modes::settle_month_team(
                state, pkg, now, &mut outer, &current, bp_from, bp_cap.unwrap_or(i64::MAX),
            )?;
            final_points = month_team.as_ref().and_then(|team| team.pointer("/bp/to"))
                .and_then(Value::as_i64).unwrap_or(bp_from);
        } else if mode == "CHALLENGE" {
            caerula_challenge = crate::rlv2::caerula::modes::settle_challenge(state, pkg, now, &mut outer, &brief)?;
        }
    }
    // ---- 写入局外结算态 ----
    if let Some(bp) = outer.get_mut("bp").and_then(Value::as_object_mut) {
        bp.insert("point".into(), json!(final_points));
    }
    if let Some(buff) = outer.get_mut("buff").and_then(Value::as_object_mut) {
        buff.insert("score".into(), json!(buff_score_after));
    }
    state.set_value(&["rlv2", "outer", &theme], outer.clone())?;
    if theme == "rogue_2" {
        crate::medal_progress::settle_rl02_medals(state, pkg, now)?;
    }
    if theme == "rogue_4" && matches!(mode.as_str(), "NORMAL" | "MONTH_TEAM") {
        crate::medal_progress::settle_rl04_medals(state, pkg, now, &record)?;
    }
    if theme == "rogue_6" && success == 1 {
        crate::medal_progress::settle_rl06_ending_medals(state, pkg, now)?;
    }
    if theme == "rogue_5" && mode == "NORMAL" && success == 1 {
        crate::rlv2::jiyuan::mechanics::record_ending(state, &brief)?;
    }
    crate::rlv2::training::settle(state, &current, &brief, success == 1)?;
    crate::mission::sync_special_training(state, pkg)?;
    let sp_operator_info = if crate::rlv2::training::owned_at_start(state, &theme) {
        crate::special_operator::settle_exp(state, pkg, now, &theme, &mode, score_i64)?
    } else {
        Vec::new()
    };
    crate::mission::on_rlv2_settled(state, pkg, now, &theme)?;
    crate::rlv2::collection::settle(state, pkg, now, &theme, &mode, &brief, success == 1)?;

    // ---- game ----
    let mut game = Map::new();
    game.insert("brief".into(), brief.clone());
    game.insert("record".into(), record.clone());
    if ordinary_rewards && !(theme == "rogue_3" && mode != "NORMAL")
        && !(matches!(theme.as_str(), "rogue_1" | "rogue_2" | "rogue_4" | "rogue_6") && mode == "MONTH_TEAM"
        || theme == "rogue_4" && mode == "CHALLENGE")
    {
        game.insert("score".into(), score);
    }
    if let Some(month_team) = month_team {
        game.insert("monthTeam".into(), month_team);
    }
    if let Some(challenge) = phantom_challenge.or(sarkaz_challenge).or(caerula_challenge).or(jiyuan_challenge).or(sami_challenge) {
        game.insert("challenge".into(), challenge);
    } else if mode == "CHALLENGE" {
        game.insert(
            "challenge".into(),
            json!({
                "items": [],
                "mission": {
                    "before": brief.get("innerMission").and_then(Value::as_bool).unwrap_or(false),
                    "complete": false,
                    "process": Value::Null,
                },
            }),
        );
    }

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

fn jiyuan_passed_with_sky_return(
    state: &mut PlayerState, pkg: &Package, current: &Value, brief: &Value, success: i64,
) -> Option<i64> {
    if current.pointer("/game/mode").and_then(Value::as_str) != Some("NORMAL")
        || brief["mode"].as_str() != Some("NORMAL")
        || brief["over"].as_bool() != Some(true)
        || brief["success"].as_i64() != Some(success)
        || !matches!(success, 0 | 1)
    {
        return None;
    }
    let zone = current.pointer("/player/cursor/zone")?.as_i64()?;
    let key = zone.to_string();
    let base_id = format!("zone_{zone}");
    let map = current.pointer("/map/zones")?.as_object()?;
    let ordinary = map.get(&key)?;
    let id = ordinary["id"].as_str()?;
    if zone <= 0
        || ordinary["index"].as_i64() != Some(zone)
        || ordinary.get("type").is_some()
        || (id != base_id.as_str() && id != format!("{base_id}_b").as_str())
        || brief["endZoneId"].as_str() != Some(base_id.as_str())
    {
        return None;
    }

    // 天途额外层分只计入已核实的返回路径。
    let sky = current.pointer("/module/sky/zones")?.as_object()?;
    let private = crate::ext::ext_get(state, &["rlv2", "run", "sky"])?;
    let private_maps = private.get("maps")?.as_object()?;
    if private.get("entry").is_some() || sky.is_empty() || sky.len() != private_maps.len()
        || sky.contains_key(&key)
    {
        return None;
    }
    let mut sky_ids = Vec::with_capacity(sky.len());
    for (key, row) in sky {
        let authored_id = row["id"].as_str()?;
        let visible = map.get(key)?;
        let index = key.parse::<i64>().ok()?;
        let origin = private_maps.get(key)?["origin"].as_i64()?.to_string();
        if visible["id"].as_str() != Some(authored_id)
            || visible["type"].as_str() != Some("SP")
            || visible["index"].as_i64() != Some(index)
            || row["ap"].as_i64() != Some(0)
            || !row["nodes"].get(origin.as_str()).is_some_and(Value::is_object)
            || !visible["nodes"].get(origin.as_str()).is_some_and(Value::is_object)
        {
            return None;
        }
        sky_ids.push(authored_id);
    }

    let bonus = super::development::jiyuan_sky_return_bonus(pkg, &sky_ids)?;
    let entered = crate::ext::ext_get(state, &["rlv2", "run", "enteredZones"])?;
    let entered = entered.as_object()?;
    let passed = match crate::ext::ext_get(state, &["rlv2", "run", "passedZones"]) {
        Some(value) => value.as_i64()?,
        None if zone == 1 => 0,
        None => return None,
    };
    if entered.len() != usize::try_from(passed).ok()?.checked_add(1)?
        || !entered.contains_key("zone_1")
        || !entered.contains_key(&base_id)
        || entered.values().any(|n| n.as_i64() != Some(1))
    {
        return None;
    }
    if success == 1 {
        let (_, _, _, _, _, node) = super::choice::cursor_node_with_index(current)?;
        if node["zone_end"].as_bool() != Some(true)
            || super::jiyuan_mechanics::continues(current, zone)
            || super::training::jiyuan_ending(pkg, node["stage"].as_str()?)?.as_str()
                != brief["ending"].as_str()?
        {
            return None;
        }
    }
    Some(passed.saturating_add(success).saturating_add(bonus))
}

/// 组装 score 七字段（detail 7 行 / scoreFactor / score / buff / bp / gp / gpChange /
/// accumulation），顺序与抓包一致（serde_json 默认 BTreeMap，线序由客户端解析，不敏感）。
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
) -> Result<Value, RuleError> {
    let rl06 = theme == "rogue_6";
    // 换层后到首个节点前，trace 尚未包含已进入的新层。
    let passed = crate::ext::ext_get_i64(state, &["rlv2", "run", "passedZones"])
        .unwrap_or(0).saturating_add(i64::from(success == 1));
    let zone_tier = if theme == "rogue_5" && mode == "NORMAL" {
        jiyuan_passed_with_sky_return(state, pkg, current, brief, success).unwrap_or(passed)
    } else if theme == super::sami_story::THEME && mode != "NORMAL" {
        record_i64(record, "cntZone") - i64::from(success != 1)
    } else {
        passed
    }.clamp(0, 7) as usize;
    let table = if theme == "rogue_6" {
        ZONE_SCORES_ROGUE6
    } else {
        ZONE_SCORES
    };
    let zone_score = table[zone_tier];
    let steps = if record
        .get("cntArrivedNode")
        .and_then(Value::as_i64)
        .is_some()
    {
        record_i64(record, "cntArrivedNode")
    } else {
        current
            .pointer("/player/trace")
            .and_then(Value::as_array)
            .map(|trace| trace.len() as i64)
            .unwrap_or(0)
    };
    let normal = record_i64(record, "cntBattleNormal");
    let elite = record_i64(record, "cntBattleElite");
    let boss = record_i64(record, "cntBattleBoss");
    let (steps, items, recruits) = if rl06 {
        let get = |state: &mut PlayerState, key| {
            crate::ext::ext_get_i64(state, &["rlv2", "run", key]).unwrap_or(0)
        };
        (steps.saturating_add(get(state, "emptySteps")), get(state, "items"), get(state, "recruits"))
    } else if theme == "rogue_1" {
        let collected = ["capsuleList", "activeToolList"].into_iter()
            .filter_map(|field| record[field].as_array())
            .map(|items| items.len() as i64)
            .sum::<i64>();
        let relics = crate::ext::ext_get_i64(state, &["rlv2", "run", "items"])
            .unwrap_or_else(|| progress_items(state, current));
        (steps, relics.saturating_add(collected), progress_recruits(state, current))
    } else if matches!(theme, "rogue_4" | "rogue_5") && mode == "NORMAL" {
        // 分队与收藏品共用槽位；战术道具则会覆盖 trap，按实际发放次数计分。
        let obtained = crate::ext::ext_get_i64(state, &["rlv2", "record", "items"])
            .unwrap_or_else(|| {
                let held = record["relicList"].as_array().map_or_else(
                    || relic_and_band(&current["inventory"]).1.len(),
                    Vec::len,
                ) as i64;
                let tools = run_counter(state, &["rlv2", "run", "activeTools"]);
                let lost = lost_traded_relic_count(state, pkg, current);
                held.saturating_add(tools).saturating_add(lost)
            });
        (steps, obtained, progress_recruits(state, current))
    } else {
        (steps, progress_items(state, current), progress_recruits(state, current))
    };
    let detail = json!([
        [if rl06 { zone_tier.min(6) } else { zone_tier } as i64, zone_score],
        [steps, steps],
        [normal, normal.saturating_mul(10)],
        [elite, elite.saturating_mul(20)],
        [boss, boss.saturating_mul(30)],
        [items, items.saturating_mul(5)],
        [recruits, recruits.saturating_mul(2)],
    ]);
    let raw = zone_score
        .saturating_add(steps)
        .saturating_add(normal.saturating_mul(10))
        .saturating_add(elite.saturating_mul(20))
        .saturating_add(boss.saturating_mul(30))
        .saturating_add(items.saturating_mul(5))
        .saturating_add(recruits.saturating_mul(2));
    let factor = score_factor(pkg, theme, mode, mode_grade);
    let score = (raw as f64 * factor).floor() as i64;
    let bp_from = outer_get_i64(outer, "bp", "point");
    let buff_score_before = outer_get_i64(outer, "buff", "score");
    let point_owned = outer_get_i64(outer, "buff", "pointOwned");
    let (efficiency, bp_cnt) = if theme == "rogue_1" {
        let percent = crate::rlv2::development::phantom_efficiency(pkg, outer.pointer("/buff/unlocked"));
        (percent as f64 / 100.0, if matches!(mode, "NORMAL" | "EASY" | "HARD") {
            score.saturating_mul(percent) / 100
        } else {
            0
        })
    } else if theme == "rogue_6" {
        let percent = crate::rlv2::development::sample_efficiency(pkg, current, outer.pointer("/buff/unlocked"));
        (percent as f64 / 100.0, if mode == "NORMAL" { score.saturating_mul(percent) / 100 } else { 0 })
    } else if theme == "rogue_4" {
        let percent = crate::rlv2::sarkaz::progress::sample_efficiency(pkg, current, outer.pointer("/buff/unlocked"));
        (percent as f64 / 100.0, if mode == "NORMAL" { score.saturating_mul(percent) / 100 } else { 0 })
    } else if theme == "rogue_3" {
        let percent = crate::rlv2::sami::progress::sample_efficiency(state, pkg);
        (percent as f64 / 100.0, if mode == "NORMAL" { score.saturating_mul(percent) / 100 } else { 0 })
    } else if theme == "rogue_2" {
        let percent = crate::rlv2::caerula::progress::sample_efficiency(pkg, outer);
        (percent as f64 / 100.0, score.saturating_mul(percent) / 100)
    } else if theme == "rogue_5" && mode == "NORMAL" {
        match crate::rlv2::development::jiyuan_settlement_percent(
            pkg, outer.pointer("/buff/unlocked"), mode_grade,
        )? {
            Some(percent) => (percent as f64 / 100.0, score.saturating_mul(percent) / 100),
            None => (BUFF_EFFICIENCY, (score as f64 * BUFF_EFFICIENCY).floor() as i64),
        }
    } else {
        (BUFF_EFFICIENCY, (score as f64 * BUFF_EFFICIENCY).floor() as i64)
    };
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

/// 难度倍率：Difficulties 里 (ModeDifficulty, Grade) 命中行的 ScoreFactor。
///
/// - Grade=null 的行按 Grade 0 匹配；命中行 ScoreFactor=null → 0.0（706 CHALLENGE 实测）；
/// - 完全没有命中行 → 1.0；
/// - HARD 特例（WEAK）：内容包没有 ModeDifficulty=3 行，2125 抓包 1.2 = 普通难度 Grade 4，
///   先按 (NORMAL, 4) 回退。
fn score_factor(pkg: &Package, theme: &str, mode: &str, mode_grade: i64) -> f64 {
    if theme == "rogue_2" && matches!(mode, "MONTH_TEAM" | "CHALLENGE") {
        return 0.0;
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme) else {
        return 1.0;
    };
    let Some(rows) = detail.list("Difficulties") else {
        return 1.0;
    };
    let want = mode_id(mode);
    if let Some(row) = find_difficulty_row(&rows, want, mode_grade) {
        return match row.f32("ScoreFactor") {
            Some(value) => factor_f64(value),
            None => 0.0,
        };
    }
    if mode == "HARD" {
        if let Some(row) = find_difficulty_row(&rows, mode_id("NORMAL"), 4) {
            return match row.f32("ScoreFactor") {
                Some(value) => factor_f64(value),
                None => 0.0,
            };
        }
    }
    1.0
}

fn find_difficulty_row<'a>(
    rows: &'a dtnext_data::List<'a>,
    mode: i64,
    mode_grade: i64,
) -> Option<Record<'a>> {
    for index in 0..rows.len() {
        let Some(row) = rows.table(index) else {
            continue;
        };
        if row.i64("ModeDifficulty") != Some(mode) {
            continue;
        }
        if row.i64("Grade").unwrap_or(0) != mode_grade {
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
    match current["game"]["theme"].as_str()? {
        "rogue_4" => Some(&["rlv2", "run", "sarkaz", "exchangeScore"]),
        "rogue_5" => Some(&["rlv2", "run", "jiyuan", "exchangeScore"]),
        _ => None,
    }
}

pub(super) fn start_exchange_score(
    state: &mut PlayerState, pkg: &Package, current: &Value,
) -> Result<(), RuleError> {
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

// 两个调用方都在通过内容包可交换性、档位、替代奖励检查并移除原实例后调用。
pub(super) fn mark_traded_relic(
    state: &mut PlayerState, pkg: &Package, current: &Value, id: &str,
) -> Result<(), RuleError> {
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
    score["lost"].as_object().into_iter().flatten()
        .filter(|(id, flag)| flag.as_bool() == Some(true) && !held.is_some_and(|entries| {
            entries.values().any(|item| item["id"].as_str() == Some(id.as_str()))
        }))
        .count() as i64
}

/// 物品计数（行 5）优先取局内累计的 dnExt.rlv2.record.items，
/// 缺失时按参考实现口径回退「藏品键数 + 战术道具键数」。
fn progress_items(state: &mut PlayerState, current: &Value) -> i64 {
    if let Some(value) = crate::ext::ext_get_i64(state, &["rlv2", "record", "items"]) {
        return value;
    }
    let relic = current
        .pointer("/inventory/relic")
        .and_then(Value::as_object)
        .map(Map::len)
        .unwrap_or(0);
    let tool = current
        .pointer("/inventory/exploreTool")
        .and_then(Value::as_object)
        .map(Map::len)
        .unwrap_or(0);
    (relic + tool) as i64
}

/// 招募计数（行 6）：优先 dnExt.rlv2.record.recruits，缺失时回退 inventory.recruit 里
/// result 为真的条数（参考实现 settle.ts exploreBreakdown 同口径）。
fn progress_recruits(state: &mut PlayerState, current: &Value) -> i64 {
    if let Some(value) = crate::ext::ext_get_i64(state, &["rlv2", "record", "recruits"]) {
        return value;
    }
    current
        .pointer("/inventory/recruit")
        .and_then(Value::as_object)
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

pub(super) fn record_opening(
    state: &mut PlayerState,
    inventory: &Value,
    group: &str,
) -> Result<(), RuleError> {
    let (_, relics) = relic_and_band(inventory);
    crate::ext::ext_set(state, &["rlv2", "run", "initialRecruitGroup"], json!(group))?;
    crate::ext::ext_set(state, &["rlv2", "run", "initial", "relics"], json!(relics))?;
    Ok(())
}

pub(super) fn record_recruit(
    state: &mut PlayerState,
    current: &Value,
    ticket: &Value,
    result: &Value,
    cost: i64,
) -> Result<(), RuleError> {
    if current["game"]["theme"] == "rogue_2" {
        return Ok(());
    }
    let (key, entry) = if result["isUpgrade"] == true {
        ("upgrades", json!({"charId":result["charId"], "cost":cost}))
    } else {
        ("recruits", json!({"charId":result["charId"], "type":result["type"], "cost":cost}))
    };
    let index;
    let path: &[&str] = if ticket["from"] == "initial" || current["player"]["state"] == "INIT" {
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

/// 生成 detailStr：base64(zlib(JSON))。
///
/// 官方 backend 用 deflate；rules 依赖里没有 flate2，这里用 zlib 合法但**不压缩**的
/// stored block（0x78 0x01 + stored + adler32），客户端 inflate 能解。
///
/// - 非水月主题：{brief,troopChars,initial,zones}；zones.index/zoneId/variation 取
///   map.zones；pass = zoneId != brief.endZoneId；zones.steps 按 player.trace 生成
///   {index = x*100+y, position, type, pass}；失败局终战层最后一个 step pass=false
///   （官方 6 份样本 4/4）；initial 取开局支援、发券时的藏品和逐次招募记录。
/// - rogue_2：按进入顺序记录各区域初始灯火，骰子只计确认的点数，排异按获得顺序记录实例 ID。
pub fn build_detail_str(
    state: &mut PlayerState,
    theme: &str,
    brief: &Value,
    record: &Value,
) -> String {
    let current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
    let player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let map = current.get("map").cloned().unwrap_or_else(|| json!({}));
    let trace = player
        .get("trace")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let troop_chars = record
        .get("troopChars")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let mut object = Map::new();
    object.insert("brief".into(), brief.clone());
    object.insert("troopChars".into(), troop_chars);
    if theme == "rogue_2" {
        let san_end = brief
            .pointer("/endProperty/san")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let virtue = record
            .get("squadBuff")
            .filter(|value| value.is_array())
            .cloned()
            .unwrap_or_else(|| json!([]));
        super::caerula_progress::history(state, san_end, &mut object);
        object.insert("virtue".into(), virtue);
        object.insert("special".into(), json!({}));
    } else {
        let initial = crate::ext::ext_get(state, &["rlv2", "run", "initial"]).unwrap_or_default();
        let group = crate::ext::ext_get(state, &["rlv2", "run", "initialRecruitGroup"]);
        object.insert(
            "initial".into(),
            json!({
                "mode": brief.get("mode").cloned().unwrap_or(Value::Null),
                "band": brief.get("band").cloned().unwrap_or(Value::Null),
                "relics": initial["relics"].as_array().map(Vec::as_slice).unwrap_or_default(),
                "support": initial["support"].as_str().unwrap_or_default(),
                "recruitSet": group,
                "recruits": initial["recruits"].as_array().map(Vec::as_slice).unwrap_or_default(),
                "upgrades": initial["upgrades"].as_array().map(Vec::as_slice).unwrap_or_default(),
            }),
        );
        let success = brief.get("success").and_then(Value::as_i64).unwrap_or(0);
        let end_zone = brief
            .get("endZoneId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let history = crate::ext::ext_get(state, &["rlv2", "run", "steps"]).unwrap_or_default();
        let mut zones = Vec::new();
        for zone in trace_zone_order(&trace) {
            let base = record_zone(&map, zone);
            let zone_id = base
                .get("zoneId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let pass = end_zone.is_empty() || zone_id != end_zone;
            let entries: Vec<_> = trace
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.get("zone").and_then(Value::as_i64) == Some(zone))
                .collect();
            let last = entries.len().saturating_sub(1);
            let steps: Vec<Value> = entries
                .into_iter()
                .enumerate()
                .map(|(index, (trace_index, entry))| {
                    let x = entry
                        .pointer("/position/x")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let y = entry
                        .pointer("/position/y")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let node_type = trace_node(&map, entry)
                        .and_then(|node| node.get("type"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let failed_tail = success != 1
                        && !end_zone.is_empty()
                        && zone_id == end_zone
                        && index == last;
                    let mut step = json!({
                        "index": format!("{}", x * 100 + y),
                        "position": { "x": x, "y": y },
                        "type": node_type,
                        "pass": !failed_tail,
                    });
                    let detail = &history[trace_index.to_string()];
                    for key in ["battle", "recruits", "upgrades"] {
                        if let Some(value) = detail.get(key) {
                            step[key] = value.clone();
                        }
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
    let bytes = serde_json::to_vec(&Value::Object(object)).unwrap_or_else(|_| b"{}".to_vec());
    BASE64.encode(zlib_stored(&bytes))
}

/// 纯 Rust zlib 容器：2 字节头 + 若干 stored block + adler32 大端。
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

/// zlib adler32。
fn adler32(data: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for byte in data {
        a = (a + u32::from(*byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// 结算前主题 outer 缺节时按 2.7.71 存档形状补最小骨架（正常对局 createGame 已补齐）。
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

fn no_run() -> RuleError {
    RuleError::bad_request("当前没有进行中的集成战略对局")
}

fn invalid() -> RuleError {
    RuleError::bad_request("结算数据无效")
}

// 失败、终战或放弃时写入 GAME_SETTLE 的摘要

/// 干员表（职业统计用）。
const CHARACTER_TABLE: &str = "character_table";
const CHARACTERS_CONTAINER: &str = "Characters";
/// 内容包枚举：节点类型（record.cntArrivedNodeType 的键名）。
const EVENT_TYPE_ENUM: &str = "enum__Torappu_RoguelikeEventType";
/// 内容包枚举：干员职业（record.cntRecruitProfession 的键名）。
const PROFESSION_ENUM: &str = "enum__Torappu_ProfessionCategory";

/// 结算摘要：官方 GAME_SETTLE.content.result 的 brief / record 两段。
pub struct SettleSummary {
    pub theme: String,
    pub brief: Value,
    pub record: Value,
}

impl SettleSummary {
    pub(crate) fn event(&self, state: &mut PlayerState, index: i64) -> Value {
        let detail = build_detail_str(state, &self.theme, &self.brief, &self.record);
        let success = &self.brief["success"];
        json!({
            "index": format!("e_{index}"),
            "type": "GAME_SETTLE",
            "content": {
                "success": success,
                "result": {"brief": self.brief, "record": self.record},
                "detailStr": detail,
                "popReport": success.as_i64() == Some(1),
            },
        })
    }

    /// 抓包 702 的 current.record.brief 与待结算事件使用同一份摘要。
    pub(crate) fn save_brief(self, state: &mut PlayerState) -> Result<(), RuleError> {
        state.set_value(&["rlv2", "current", "record"], json!({"brief": self.brief}))?;
        Ok(())
    }
}

/// 生成 GAME_SETTLE 的 brief/record（battleFinish 失败/终战、giveUpGame 共用）。
///
/// 数据来源只有 rlv2.current（player/map/troop/inventory/buff/module）、
/// dnExt.rlv2.battle.zone（终战所在层）与 dnExt.rlv2.run.*（战斗/击杀等计数）；
/// 同一 state 和业务时间下结算结果确定。
///
/// 口径证据（官服 6 对抓包逐字段复算，见 tmp/s186/NOTES.md）：
/// - cntZone / zones / cntArrivedNode 由 player.trace 推导（6/6）；
/// - cntRecruitChar / cntRecruitFree / cntRecruitAssist / cntRecruitNpc /
///   cntRecruitProfession 由 troop.chars 推导（6/6）；
/// - cntPerfectBattle = dnExt.rlv2.run.perfectBattle（官方与 property.conPerfectBattle 5/6 不符）；
/// - cntBattleNormal/Elite/Boss 与 cntKillEnemy 不能由 trace 推导（官方计数与到达数
///   有 ±1 偏差），故走 dnExt 运行计数；
/// - band = inventory.relic 里分队 id（抓包 706 与 264 佐证）；
/// - 水月通关按首次到达顺序取末层。抓包 702 从绀碧摇篮返回第五层终战，
///   endZoneId 仍与 record.zones 和 san.zone 的末项 zone_7 一致。
pub fn build_summary(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    success: i64,
) -> Result<SettleSummary, RuleError> {
    let current = state.get(&["rlv2", "current"]).ok_or_else(no_run)?;
    let theme = current_theme(&current).ok_or_else(invalid)?;
    let game = current.get("game").cloned().unwrap_or_else(|| json!({}));
    let player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let property = player.get("property").cloned().unwrap_or_else(|| json!({}));
    let cursor = player.get("cursor").cloned().unwrap_or_else(|| json!({}));
    let trace = player
        .get("trace")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let module = current.get("module").cloned().unwrap_or_else(|| json!({}));
    let buff = current.get("buff").cloned().unwrap_or_else(|| json!({}));
    let inventory = current
        .get("inventory")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let map = current.get("map").cloned().unwrap_or_else(|| json!({}));
    let troop = current.get("troop").cloned().unwrap_or_else(|| json!({}));

    // 移动、战斗和招募累计的计数缺失时按 0 处理。
    let battle_zone = crate::ext::ext_get_i64(state, &["rlv2", "battle", "zone"]);
    let cnt_battle_normal = run_counter(state, &["rlv2", "run", "battles", "normal"]);
    let cnt_battle_elite = run_counter(state, &["rlv2", "run", "battles", "elite"]);
    let cnt_battle_boss = run_counter(state, &["rlv2", "run", "battles", "boss"]);
    let cnt_kill_enemy = run_counter(state, &["rlv2", "run", "killEnemy"]);
    let cnt_shop_buy = run_counter(state, &["rlv2", "run", "shopBuy"]);
    let cnt_upgrade_char = run_counter(state, &["rlv2", "run", "upgradeChar"]);
    let cnt_protect_box = run_counter(state, &["rlv2", "run", "protectBox"]);

    // 基础属性。
    let level = property.get("level").and_then(Value::as_i64).unwrap_or(0);
    let hp = property
        .pointer("/hp/current")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let gold = property.get("gold").and_then(Value::as_i64).unwrap_or(0);
    let population_cost = property
        .pointer("/population/cost")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let population_max = property
        .pointer("/population/max")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    // 官方 record.cntPerfectBattle 与 property.conPerfectBattle 不同（6 对抓包 5 例不符：
    // 2045 0/14、2125 0/1、2233 0/3、2403 0/4、264 3/5），以 dnExt 运行计数为准；
    // 旧对局无计数时回退 property（WEAK：旧档的完美战数不可复原）。
    let perfect_battle = crate::ext::ext_get_i64(state, &["rlv2", "run", "perfectBattle"])
        .unwrap_or_else(|| {
            property
                .get("conPerfectBattle")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        });

    // 分队 / 藏品 / 探索工具（inventory.relic 与 inventory.exploreTool 都是槽位对象）。
    let (band, relic_list) = relic_and_band(&inventory);
    let explore_tools = slot_id_list(inventory.get("exploreTool"));

    // trace 推导：层数、层顺序、到达节点类型计数。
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

    // troop.chars 推导：干员列表、招募数、招募类型分布、职业分布。
    let troop_chars = collect_troop_chars(&troop);
    let cnt_recruit_char = troop_chars.len() as i64
        + run_counter(state, &["rlv2", "run", "retiredMercenaries"]);
    let mut cnt_recruit_free = 0i64;
    let mut cnt_recruit_assist = 0i64;
    let mut cnt_recruit_npc = 0i64;
    let mut cnt_recruit_profession = Map::new();
    for item in &troop_chars {
        match item.get("type").and_then(Value::as_str).unwrap_or("NORMAL") {
            "FREE" => cnt_recruit_free += 1,
            "ASSIST" => cnt_recruit_assist += 1,
            "THIRD" | "THIRD_LOW" => cnt_recruit_npc += 1,
            _ => {}
        }
        if let Some(char_id) = item.get("charId").and_then(Value::as_str) {
            if let Some(profession) = char_profession(pkg, char_id, theme == "rogue_1") {
                let next = cnt_recruit_profession
                    .get(&profession)
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                cnt_recruit_profession.insert(profession, json!(next + 1));
            }
        }
    }

    // 主题机制（vision/chaos/totem/squadBuff）。
    let vision = module
        .pointer("/vision/value")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let chaos = module
        .pointer("/chaos/chaosList")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let totem_list: Vec<Value> = module
        .pointer("/totem/totemPiece")
        .and_then(Value::as_array)
        .map(|pieces| {
            pieces
                .iter()
                .filter_map(|piece| piece.get("id").cloned())
                .collect()
        })
        .unwrap_or_default();
    let squad_buff = buff.get("squadBuff").cloned().unwrap_or_else(|| json!([]));

    // 黑流树海的预告目标可变化；实际结局只取当场终战。
    let ending = if success == 1 && theme == "rogue_6" {
        let stage = crate::ext::ext_get(state, &["rlv2", "battle", "stage"]);
        let actual = stage.as_ref().and_then(Value::as_str)
            .and_then(|stage| crate::rlv2::blackstream::story::stage_ending(stage, battle_zone.unwrap_or_default(), &current))
            .ok_or_else(|| RuleError::internal("黑流树海胜利结算没有结局关卡"))?;
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme).ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
        if crate::rlv2::blackstream::scrap::row(&detail, "Endings", actual).is_none() {
            return Err(RuleError::internal("黑流树海结局不在内容包中"));
        }
        actual.to_owned()
    } else if success == 1 && theme == "rogue_2" {
        let stage = crate::ext::ext_get(state, &["rlv2", "battle", "stage"]);
        stage.as_ref().and_then(Value::as_str)
            .and_then(|stage| crate::rlv2::caerula::story::stage_ending(&current, battle_zone.unwrap_or_default(), stage))
            .ok_or_else(|| RuleError::internal("水月与深蓝之树胜利结算没有结局关卡"))?.to_owned()
    } else if success == 1 && theme == "rogue_3" {
        let stage = crate::ext::ext_get(state, &["rlv2", "battle", "stage"]);
        stage.as_ref().and_then(Value::as_str)
            .and_then(|stage| crate::rlv2::sami::story::stage_ending(stage, battle_zone.unwrap_or_default(), &current))
            .ok_or_else(|| RuleError::internal("萨米胜利结算没有结局关卡"))?.to_owned()
    } else if success == 1 {
        player
            .get("toEnding")
            .and_then(Value::as_str)
            .filter(|ending| !ending.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| default_ending(&theme))
    } else {
        String::new()
    };
    let mode = game
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("NORMAL")
        .to_string();
    let mode_grade = game.get("modeGrade").and_then(Value::as_i64).unwrap_or(0);
    let start_ts = game
        .get("start")
        .and_then(Value::as_i64)
        .filter(|start| *start > 0)
        .unwrap_or(now);
    let cursor_zone = cursor.get("zone").and_then(Value::as_i64).unwrap_or(1);
    let ended_zone = if theme == "rogue_2" && success == 1 {
        zone_order.last().copied().or(battle_zone)
    } else {
        battle_zone
    }
    .unwrap_or(cursor_zone);
    let end_zone_id = matches!(theme.as_str(), "rogue_1" | "rogue_4" | "rogue_6")
        .then(|| current["map"]["zones"][ended_zone.to_string()]["id"].as_str())
        .flatten().map(str::to_owned).unwrap_or_else(|| format!("zone_{ended_zone}"));

    // endProperty：公共四键 + 主题附加（证据见函数文档）。
    let mut end_property = Map::new();
    end_property.insert("hp".into(), json!(hp));
    end_property.insert("gold".into(), json!(gold));
    end_property.insert("populationCost".into(), json!(population_cost));
    end_property.insert("populationMax".into(), json!(population_max));
    match theme.as_str() {
        "rogue_2" => {
            let san = super::caerula_combat::light(&current);
            end_property.insert("san".into(), json!(san));
        }
        "rogue_3" => {
            end_property.insert("vision".into(), json!(vision));
            end_property.insert("chaos".into(), chaos.clone());
        }
        _ => {}
    }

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
    if matches!(theme.as_str(), "rogue_4" | "rogue_6") {
        let seed = crate::ext::ext_get(state, &["rlv2","run","seed"]).unwrap_or_else(|| json!(""));
        brief.insert("seed".into(), seed);
        let fail_ending = if theme == "rogue_4" && success == 0 {
            crate::rlv2::sarkaz::rescue::fail_ending(state)
        } else {
            ""
        };
        brief.insert("failEnding".into(), json!(fail_ending));
    }
    brief.insert("endProperty".into(), Value::Object(end_property));
    brief.insert("innerMission".into(), json!(inner_mission));
    brief.insert("innerMissionProcess".into(), inner_mission_process);
    // 官方 rogue_1 / rogue_3 有该键（恒 null），rogue_2 没有（抓包逐键比对）。
    if theme != "rogue_2" {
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
    // 官方 capsuleList 是运行期获得的胶囊 id 数组（2125 期望 ["rogue_1_capsule_3"]，
    // 而 pre buff.capsule=null）=> 取自 dnExt 运行计数（参考 settle.ts:311 progress.capsules）。
    let capsules = crate::ext::ext_get(state, &["rlv2", "run", "capsules"])
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]));
    record.insert("capsuleList".into(), capsules);
    let active_tools = crate::ext::ext_get(state, &["rlv2", "run", "activeToolsList"])
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]));
    record.insert("activeToolList".into(), active_tools);
    if theme == "rogue_1" || theme == "rogue_3" {
        record.insert("exploreToolList".into(), json!(explore_tools));
    }
    record.insert("zones".into(), Value::Array(zones));
    record.insert("nodeMission".into(), node_mission_map(&player));
    match theme.as_str() {
        "rogue_2" => {
            record.insert("squadBuff".into(), squad_buff);
            // 官方 rogue_2 抓包恒 []（WEAK：未找到非空来源）。
            record.insert("charBuff".into(), json!(char_buff_list(&troop)));
        }
        "rogue_3" => {
            record.insert("totemList".into(), json!(totem_list));
        }
        "rogue_6" => {
            for (domain, key) in [
                ("main", "cntWeatherMainGain"),
                ("sub", "cntWeatherSubGain"),
                ("clear", "cntWeatherMainClear"),
            ] {
                let counts = crate::ext::ext_get(state, &["rlv2", "run", "domains", domain])
                    .unwrap_or_else(|| json!({}));
                record.insert(key.into(), counts);
            }
        }
        _ => {}
    }

    Ok(SettleSummary {
        theme,
        brief: Value::Object(brief),
        record: Value::Object(record),
    })
}

/// 结算响应顶层 outer（官方抓包 7 键）。
///
/// mission.before/after 投影委托槽，只有委托的新入账计入 missionBp；
/// 常规探索和实践者报酬分别由 game.score 和 game.monthTeam 展示。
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
        for (id, row) in outer_after["collect"][field].as_object().into_iter().flatten() {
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
    if let Some(rows) = outer_after
        .pointer("/collect/scrap")
        .and_then(Value::as_object)
    {
        let previous = outer_before
            .pointer("/collect/scrap")
            .and_then(Value::as_object);
        let unlocked = rows
            .iter()
            .filter_map(|(id, item)| {
                let attained = |item: &Value| item.get("state").and_then(Value::as_i64) == Some(2);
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
    outer
        .pointer("/mission/list")
        .and_then(Value::as_array)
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

/// 键尾数字（槽位/编队序）：r_12 → 12；非数字结尾排在最前并保持原顺序。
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

/// 槽位对象按槽位数字升序取 id（inventory.relic / inventory.exploreTool）。
fn slot_ids(object: Option<&Value>) -> Vec<String> {
    let Some(map) = object.and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut slots: Vec<&String> = map.keys().collect();
    slots.sort_by_key(|key| slot_number(key));
    slots
        .into_iter()
        .filter_map(|slot| map[slot].get("id").and_then(Value::as_str))
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect()
}

fn slot_id_list(object: Option<&Value>) -> Vec<String> {
    match object {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.get("id").and_then(Value::as_str))
            .map(str::to_string)
            .collect(),
        other => slot_ids(other),
    }
}

/// inventory.relic → (分队 id, 藏品 id 列表)。
/// 分队道具本身也算藏品槽（r_6 等），但官方 record.relicList 不含分队 id（702 抓包逐项比对）。
fn relic_and_band(inventory: &Value) -> (String, Vec<String>) {
    let relic = inventory.get("relic");
    let mut band = String::new();
    if let Some(map) = relic.and_then(Value::as_object) {
        let mut slots: Vec<&String> = map.keys().collect();
        slots.sort_by_key(|key| slot_number(key));
        for slot in slots {
            let Some(id) = map[slot].get("id").and_then(Value::as_str) else {
                continue;
            };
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

/// trace 中层的首次出现顺序。
fn trace_zone_order(trace: &[Value]) -> Vec<i64> {
    let mut order = Vec::new();
    for entry in trace {
        if let Some(zone) = entry.get("zone").and_then(Value::as_i64) {
            if !order.contains(&zone) {
                order.push(zone);
            }
        }
    }
    order
}

/// 按 trace 的 {zone,position} 找 map 节点（index = x*100+y；兜底按 pos 扫）。
fn trace_node<'a>(map: &'a Value, entry: &Value) -> Option<&'a Value> {
    let zone = entry.get("zone").and_then(Value::as_i64)?;
    let x = entry
        .pointer("/position/x")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let y = entry
        .pointer("/position/y")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let nodes = map
        .get("zones")?
        .get(zone.to_string().as_str())?
        .get("nodes")?;
    if let Some(node) = nodes.get(format!("{}", x * 100 + y).as_str()) {
        return Some(node);
    }
    nodes.as_object()?.values().find(|node| {
        node.pointer("/pos/x").and_then(Value::as_i64) == Some(x)
            && node.pointer("/pos/y").and_then(Value::as_i64) == Some(y)
    })
}

/// 结算 record.zones 的一项：map.zones.<zone> 的 id/index/variation。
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

/// troop.chars → 官方 record.troopChars（按编队序号升序，仅 6 个字段）。
fn collect_troop_chars(troop: &Value) -> Vec<Value> {
    let Some(chars) = troop.get("chars").and_then(Value::as_object) else {
        return Vec::new();
    };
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

/// 干员职业枚举名（record.cntRecruitProfession 的键）。
fn char_profession(pkg: &Package, char_id: &str, mask: bool) -> Option<String> {
    let value = pkg
        .record(CHARACTER_TABLE, CHARACTERS_CONTAINER, char_id)?
        .i64("Profession")?;
    if mask {
        let bits = u64::try_from(value).ok()?.trailing_zeros();
        pkg.enum_name("enum__Torappu_ProfessionID", i64::from(bits)).map(str::to_string)
    } else {
        pkg.enum_name(PROFESSION_ENUM, value).map(str::to_string)
    }
}

/// brief.innerMission / innerMissionProcess：局内委托对象 `{tmpl, progress}` 变换为
/// 布尔 + 进度数组（702 抓包：innerMission=true、innerMissionProcess=[33,15]）；
/// 无委托时 false/null。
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
        mission.get("id").and_then(Value::as_str),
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
    let Some(chars) = troop.get("chars").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut slots: Vec<&String> = chars.keys().collect();
    slots.sort_by_key(|key| slot_number(key));
    let mut out: Vec<String> = Vec::new();
    for slot in slots {
        let Some(buffs) = chars[slot].get("charBuff").and_then(Value::as_array) else {
            continue;
        };
        for buff in buffs {
            let Some(id) = buff.as_str() else { continue };
            if !id.is_empty() && !out.iter().any(|seen| seen == id) {
                out.push(id.to_string());
            }
        }
    }
    out
}
