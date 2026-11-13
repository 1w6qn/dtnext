//! 集成战略结算（/rlv2/gameSettle 规则层，切片 185 阶段 1）。
//!
//! 阶段 1 只做纯结算函数：不接网（契约/net/shard/WAL 由阶段 2 负责），不改 rlv2.rs。
//! 输入是 current.player.pending 里的 GAME_SETTLE（官方 battleFinish / giveUpGame 在
//! current.record 里写 {brief,record} + pending 后，结算端点消费它），输出是结算响应需要的
//! 三块：game（brief/record/score[/challenge]）、outer（主题五节全量）、delta_sections。
//!
//! 证据优先级：
//! 1. 官服抓包 D:/develop/DoctorateTs/reference/tmp/rlv2_gameSettle_res_*.json +
//!    rlv2_gameSettle_response{264,706}.json（6 对 pre→settle，逐字段复算，见 tmp/s186/NOTES.md）；
//! 2. 2.7.71 真实存档 D:/develop/DoctorateTs/data/user/databases/1.json（outer 各节形状与上限）；
//! 3. 参考实现 D:/develop/DoctorateTs/app/game/modules/roguelike/settle.ts（exploreBreakdown 口径）；
//! 4. 内容包 roguelike_topic_table（Details.<theme>.Difficulties 的 ScoreFactor、Milestones 的
//!    TokenNum 上限；一律现读，不写死主题常量）。
//!
//! 已知 WEAK（无源处，等阶段 2/3 再修）：
//! - buff 效率 6/6 抓包都是 1.2000000000000002，来源不明（参考实现非 rogue_6 为 1），先常量化；
//! - buff.score 上限按真实存档实测常量（rogue_2=22400 / rogue_3=20000 / rogue_1 按 22400）；
//! - buff.pointOwned 结算后不变（6/6 gp=0；官方非满科技树会涨，阶段 D）；
//! - HARD 难度在内容包 Difficulties 里没有 ModeDifficulty=3 行，2125 抓包 factor=1.2，等于
//!   普通难度 Grade=4 的 1.2：先按「HARD 回退到 (NORMAL, 4)」处理（单样本 WEAK）；
//! - detailStr 用纯 Rust zlib stored block（0x78 0x01，不压缩）而不是 deflate：客户端 inflate
//!   能解，但体积大于官方；rules 的依赖里只有 base64 没有 flate2，阶段 2 若要压缩再评估依赖；
//! - detailStr 结构只能 best-effort：current 里没有官方 steps 级数据，zones[].steps 先留空；
//! - game.challenge 只按 mode==CHALLENGE 生成空 items + mission{before=brief.innerMission,...}，
//!   706 单样本；
//! - record 不改写（官方还写 modeCnt/endingCnt/stageCnt/bandCnt/collect/history，阶段 D）。
//!
//! 行尾沿用仓库约定 CRLF；本文件不引入新依赖。

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::RuleError;

const RLV2_TABLE: &str = "roguelike_topic_table";
const RLV2_DETAILS: &str = "Details";
const RLV2_MODULES: &str = "Modules";

/// 结算响应的 outer 主题固定五节（官方 playerDataDelta 即使值没变也强制下发）。
const OUTER_SECTIONS: [&str; 5] = ["bank", "buff", "bp", "collect", "record"];

/// 通过层数档位分（下标 = 通过层数，>7 按 7 截取）。rogue_6 第 1 档为 40（参考实现实测）。
const ZONE_SCORES: [i64; 8] = [0, 30, 80, 150, 270, 400, 550, 650];
/// 通过层数档位分（黑流树海 / rogue_6）：第 1 档 40，其余同上。
const ZONE_SCORES_ROGUE6: [i64; 8] = [0, 40, 80, 150, 270, 400, 550, 650];

/// buff 效率常量：6/6 抓包都是 1.2000000000000002（比 1.2 大 1 ulp，1.0 + 0.2 在 f64 里
/// 恰好等于 1.2，拼不出抓包的浮点形状，故直接用字面量）。来源未知，WEAK。
const BUFF_EFFICIENCY: f64 = 1.2000000000000002;

/// buff.score 上限（真实存档实测已触顶值；内容包没有直接字段，WEAK）。
fn buff_score_cap(theme: &str) -> i64 {
    match theme {
        "rogue_2" => 22400,
        "rogue_3" => 20000,
        _ => 22400,
    }
}

/// 结算结果：响应 game / outer 与阶段 2 需要强制下发的 outer 节名。
pub struct GameSettleOutcome {
    pub theme: String,
    pub game: Value,
    pub outer: Value,
    pub delta_sections: Vec<String>,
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
    _now: i64,
) -> Result<GameSettleOutcome, RuleError> {
    let current = state
        .get(&["rlv2", "current"])
        .ok_or_else(no_run)?;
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
        .or_else(|| brief.get("theme").and_then(Value::as_str).map(str::to_string))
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
    let bp_from = outer_get_i64(&outer, "bp", "point");
    let buff_score_before = outer_get_i64(&outer, "buff", "score");
    let point_owned_before = outer_get_i64(&outer, "buff", "pointOwned");

    // ---- score ----
    let mut score = build_score(
        state, pkg, &theme, &mode, mode_grade, &record, success, &current, &outer,
    )?;
    let score_i64 = score.get("score").and_then(Value::as_i64).unwrap_or(0);
    let bp_gain = score
        .get("bp")
        .and_then(|bp| bp.get("cnt"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let bp_cap = milestone_cap(pkg, &theme);
    let bp_to = match bp_cap {
        Some(cap) => bp_from.saturating_add(bp_gain).min(cap),
        None => bp_from.saturating_add(bp_gain),
    };
    if let Some(bp) = score.get_mut("bp").and_then(Value::as_object_mut) {
        bp.insert("to".into(), json!(bp_to));
    }
    let buff_score_after = (buff_score_before.saturating_add(score_i64))
        .min(buff_score_cap(&theme));

    // ---- 写 outer 两节（其余三节保持原值，阶段 2 强制下发）----
    if let Some(bp) = outer.get_mut("bp").and_then(Value::as_object_mut) {
        bp.insert("point".into(), json!(bp_to));
    }
    if let Some(buff) = outer.get_mut("buff").and_then(Value::as_object_mut) {
        buff.insert("score".into(), json!(buff_score_after));
    }
    state.set_value(&["rlv2", "outer", &theme], outer.clone())?;

    // ---- game ----
    let mut game = Map::new();
    game.insert("brief".into(), brief.clone());
    game.insert("record".into(), record.clone());
    game.insert("score".into(), score);
    if mode == "CHALLENGE" {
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

    // ---- 清 current（八节 null，与官方响应一致）----
    let _ = point_owned_before;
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
    // 迷雾真相与新局无关（giveUp / createGame 也清），避免下一局复用旧 shadow。
    let _ = crate::ext::ext_remove(state, &["rlv2", "truth"]);

    Ok(GameSettleOutcome {
        theme,
        game: Value::Object(game),
        outer,
        delta_sections: OUTER_SECTIONS.iter().map(|name| name.to_string()).collect(),
    })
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
    success: i64,
    current: &Value,
    outer: &Value,
) -> Result<Value, RuleError> {
    let cnt_zone = record_i64(record, "cntZone");
    let zone_tier = (cnt_zone - if success == 1 { 0 } else { 1 }).clamp(0, 7) as usize;
    let table = if theme == "rogue_6" {
        ZONE_SCORES_ROGUE6
    } else {
        ZONE_SCORES
    };
    let zone_score = table[zone_tier];
    let steps = if record.get("cntArrivedNode").and_then(Value::as_i64).is_some() {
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
    let items = progress_items(state, current);
    let recruits = progress_recruits(state, current);
    let detail = json!([
        [zone_tier as i64, zone_score],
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
    let bp_cnt = (score as f64 * BUFF_EFFICIENCY).floor() as i64;
    let accumulation_after = buff_score_before
        .saturating_add(score)
        .min(buff_score_cap(theme));
    Ok(json!({
        "detail": detail,
        "scoreFactor": factor_json(factor),
        "score": score,
        "buff": BUFF_EFFICIENCY,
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

/// ModeId 数值（schema enum Torappu.RoguelikeTopicMode；与 rlv2.rs 的私有 mode_id 同口径，
/// 阶段 1 不改 rlv2.rs，故本地重复一份，阶段 2 再合并）。
fn mode_id(mode: &str) -> i64 {
    match mode {
        "EASY" => 1,
        "NORMAL" => 2,
        "HARD" => 3,
        "MONTH_TEAM" => 5,
        "CHALLENGE" => 6,
        _ => 2,
    }
}

/// 内容包 Milestones 的 TokenNum 最大值（bp.point 上限）；无 Milestones 返回 None。
fn milestone_cap(pkg: &Package, theme: &str) -> Option<i64> {
    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme)?;
    let rows = detail.list("Milestones")?;
    let mut cap: Option<i64> = None;
    for index in 0..rows.len() {
        let Some(row) = rows.table(index) else {
            continue;
        };
        let Some(token) = row.i64("TokenNum") else {
            continue;
        };
        cap = Some(cap.map_or(token, |current| current.max(token)));
    }
    cap
}

/// 物品计数（行 5）：优先 dnExt.rlv2.record.items（阶段 2 由局内写路径累加），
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
        .map(|recruit| recruit.values().filter(|entry| truthy(entry.get("result"))).count())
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

/// 生成 detailStr：base64(zlib(JSON))。
///
/// 官方 backend 用 deflate；rules 依赖里没有 flate2，这里用 zlib 合法但**不压缩**的 stored
/// block（0x78 0x01 + stored + adler32），客户端 inflate 能解。结构只能 best-effort：
/// - rogue_1/3/4/5：{brief,troopChars,initial,zones}；
/// - rogue_2：{brief,troopChars,san,virtue,mutation,dice,special}；
/// zones 的 steps 级数据当前 current 没有，先留空数组（WEAK，阶段 2/3 补）。
pub fn build_detail_str(theme: &str, brief: &Value, record: &Value) -> String {
    let troop_chars = record
        .get("troopChars")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let mut object = Map::new();
    object.insert("brief".into(), brief.clone());
    object.insert("troopChars".into(), troop_chars);
    if theme == "rogue_2" {
        object.insert("san".into(), json!({ "end": 0, "zone": [] }));
        object.insert("virtue".into(), json!([]));
        object.insert("mutation".into(), json!({ "id": "", "chars": [] }));
        object.insert("dice".into(), json!([]));
        object.insert("special".into(), json!({}));
    } else {
        object.insert(
            "initial".into(),
            json!({
                "mode": brief.get("mode").cloned().unwrap_or(Value::Null),
                "band": brief.get("band").cloned().unwrap_or(Value::Null),
                "relics": [],
                "support": false,
                "recruitSet": Value::Null,
                "recruits": [],
                "upgrades": [],
            }),
        );
        let zones = record
            .get("zones")
            .and_then(Value::as_array)
            .map(|zones| {
                zones
                    .iter()
                    .map(|zone| {
                        json!({
                            "index": zone.get("index").cloned().unwrap_or(json!(0)),
                            "zoneId": zone.get("zoneId").cloned().unwrap_or(Value::Null),
                            "variation": zone.get("variation").cloned().unwrap_or_else(|| json!([])),
                            "pass": false,
                            "steps": [],
                            "snapRecruits": [],
                            "snapSettleCover": [],
                        })
                    })
                    .collect::<Vec<Value>>()
            })
            .unwrap_or_default();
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

// RLV2_MODULES 暂未使用（vision/上限读取在 rlv2.rs 侧），保留常量便于阶段 2 增补。
#[allow(dead_code)]
const _RLV2_MODULES: &str = RLV2_MODULES;
