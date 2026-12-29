use crate::{common, mode_id, seed, CreateGameArgs};
use dtnext_rules_core::prelude::*;

const KIND: &str = "SEED_MODE";
const ALPHABET: &[u8] = b"0123456789AEIOUaeiou";
const LENGTH: usize = 18;
const DEADLINE: &[&str] = &["rlv2", "run", "seedDeadline"];
const SHARE: &[&str] = &["rlv2", "run", "shareCode"];

#[repr(i64)]
enum ResultCode {
    Success = 0,
    InvalidLength = 1,
    InvalidCharset = 2,
    FunctionClose = 4,
    Fail = 6,
}

fn activities<'a>(detail: &Record<'a>) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    dtnext_data::record::key_values(detail.table("Activity").and_then(|a| a.list("BasicDatas")))
        .filter(|(id, row)| row.str("Id") == Some(*id)
            && row.enum_name("Type", "enum__Torappu_RoguelikeActivityType") == Some(KIND)
            && row.bool("IsPresentSeedMode") == Some(true))
}

fn open(row: &Record<'_>, now: i64) -> bool {
    matches!((row.i64("StartTime"), row.i64("EndTime")),
        (Some(start), Some(end)) if (start..=end).contains(&now))
}

pub(crate) fn changes<'a>(detail: &Record<'a>) -> impl Iterator<Item = i64> + 'a {
    activities(detail).flat_map(|(_, row)| [
        row.i64("StartTime"), row.i64("EndTime").and_then(|n| n.checked_add(1)),
    ]).flatten()
}

fn unlocked(outer: &Value, id: &str, row: &Record<'_>) -> bool {
    let start = row.i64("StartTime").unwrap_or(i64::MAX);
    outer["activity"][KIND][id]["unlockState"]["state"].i64_or_zero() > 0
        || outer["record"]["history"].array_items().any(|r| {
            r["mode"] == "NORMAL" && r["endTs"].i64_or_zero() >= start && !r["seed"].str_or_empty().is_empty()
        })
}

pub(crate) fn sync(outer: &mut Value, detail: &Record<'_>, now: i64, finished: Option<&Value>) {
    for (id, row) in activities(detail) {
        let played = finished.is_some_and(|game| game["activity"] == id);
        if !open(&row, now) && !played {
            if outer["activity"][KIND][id]["seed"].as_str().is_some_and(|s| !s.is_empty()) {
                outer["activity"][KIND][id]["seed"] = json!("");
            }
            continue;
        }
        let eligible = finished.is_some_and(|game| {
            game["mode"] == "NORMAL" && open(&row, game["start"].i64_or_zero())
        }) || unlocked(outer, id, &row);
        let entry = &mut outer["activity"][KIND][id];
        let previous = entry["unlockState"]["state"].i64_or_zero();
        let next = previous.max(if played { 2 } else { i64::from(eligible) });
        if entry["unlockState"].is_null() || next != previous {
            entry["unlockState"] = json!({"state": next, "progress": null});
        }
        if played || entry["seed"].is_null() {
            entry["seed"] = json!("");
        }
    }
}

fn parse(code: &str, theme: &str) -> Result<i64, ResultCode> {
    let mut parts = code.split(',');
    let token = parts.next().unwrap_or_default();
    if token.chars().count() != LENGTH { return Err(ResultCode::InvalidLength); }
    if !token.bytes().all(|c| ALPHABET.contains(&c)) { return Err(ResultCode::InvalidCharset); }
    if parts.next() != Some(theme) { return Err(ResultCode::Fail); }
    let grade = parts.next().ok_or(ResultCode::Fail)?;
    let n = grade.parse::<i64>().map_err(|_| ResultCode::Fail)?;
    if n < 0 || grade != n.to_string() || parts.next().is_some() { return Err(ResultCode::Fail); }
    Ok(n)
}

pub fn set_seed(
    state: &mut PlayerState, pkg: &Package, now: i64, theme: &str, id: &str, code: &str,
) -> RuleResult<i64> {
    let detail = common::theme_detail(pkg, theme)?;
    let Some((_, row)) = activities(&detail).find(|(key, _)| *key == id) else {
        return Ok(ResultCode::FunctionClose as i64);
    };
    if !open(&row, now) || !common::topic_open(state, pkg, theme, now) {
        return Ok(ResultCode::FunctionClose as i64);
    }
    let outer = state.get(&["rlv2", "outer", theme]).unwrap_or_default();
    if common::current_theme(state).is_some() || !unlocked(&outer, id, &row) {
        return Ok(ResultCode::Fail as i64);
    }
    let code = code.trim();
    if code.is_empty() {
        if !outer["activity"][KIND][id]["seed"].str_or_empty().is_empty() {
            state.set_value(&["rlv2", "outer", theme, "activity", KIND, id, "seed"], json!(""))?;
        }
        return Ok(ResultCode::Success as i64);
    }
    let grade = match parse(code, theme) {
        Ok(n) => n,
        Err(result) => return Ok(result as i64),
    };
    if !common::difficulty_open(&detail, "NORMAL", grade, now) {
        return Ok(ResultCode::Fail as i64);
    }
    let entry = &outer["activity"][KIND][id];
    let status = entry["unlockState"]["state"].i64_or_zero().max(1);
    let next = json!({"unlockState":{"state":status,"progress":null},"seed":code});
    if *entry != next {
        state.set_value(&["rlv2", "outer", theme, "activity", KIND, id], next)?;
    }
    Ok(ResultCode::Success as i64)
}

pub(crate) struct Preset {
    token: String,
    end: i64,
}

pub(crate) fn select(
    state: &mut PlayerState, detail: &Record<'_>, args: &CreateGameArgs, now: i64,
) -> RuleResult<Option<Preset>> {
    let Some(id) = args.activity_id.as_deref().filter(|id| !id.is_empty()) else { return Ok(None); };
    let (_, row) = activities(detail).find(|(key, _)| *key == id)
        .or_bad_request("当前主题没有该预设参数活动")?;
    RuleError::reject_if(!open(&row, now), "预设参数活动不在开放时段")?;
    RuleError::reject_if(row.enum_value("ValidMode") != Some(mode_id(&args.mode)), "预设参数不适用于当前模式")?;
    let outer = state.get(&["rlv2", "outer", &args.theme]).unwrap_or_default();
    RuleError::reject_if(!unlocked(&outer, id, &row), "常规行动探索一次后解锁预设参数")?;
    let code = outer["activity"][KIND][id]["seed"].as_str().filter(|s| !s.is_empty())
        .or_bad_request("请先设置预设参数")?;
    parse(code, &args.theme).map_err(|_| RuleError::bad_request("保存的预设参数无效"))?;
    Ok(Some(Preset { token: code[..LENGTH].to_owned(), end: row.require_i64("EndTime")? }))
}

impl Preset {
    pub(crate) fn activate(self, state: &mut PlayerState, game: &Value) -> RuleResult<u64> {
        crate::ext::ext_set_i64(state, DEADLINE, self.end)?;
        share(state, game, &self.token)
    }
}

pub(crate) fn ordinary(
    state: &mut PlayerState, detail: &Record<'_>, game: &Value, entropy: u64,
) -> RuleResult<u64> {
    let start = detail.table("DetailConst").and_then(|c| c.i64("HistoricalRecordsStartTime"));
    if game["mode"] != "NORMAL" || !start.is_some_and(|t| t > 0 && game["start"].i64_or_zero() >= t) {
        return Ok(entropy);
    }
    let mut rng = crate::SeededRng::new(entropy);
    let token: String = (0..LENGTH)
        .map(|_| ALPHABET[crate::random::rng_below(&mut rng, ALPHABET.len())] as char)
        .collect();
    share(state, game, &token)
}

fn share(state: &mut PlayerState, game: &Value, token: &str) -> RuleResult<u64> {
    let theme = game["theme"].str_or_empty();
    // 难度后缀用于界面的一键设置，实际难度由本次开局决定。
    let code = format!("{token},{theme},{}", game["modeGrade"]);
    crate::ext::ext_set(state, SHARE, json!(code))?;
    Ok(seed(0, theme, token))
}

pub(crate) fn finish(state: &mut PlayerState) -> RuleResult {
    crate::ext::ext_remove(state, DEADLINE)?;
    Ok(())
}

pub fn preset_expired(state: &mut PlayerState, now: i64) -> bool {
    crate::ext::ext_get_i64(state, DEADLINE).is_some_and(|end| now > end)
}

pub fn expire_preset(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    if !preset_expired(state, now) { return Ok(()); }
    let game = state.get(&["rlv2", "current", "game"]).ok_or_else(common::no_run)?;
    crate::give_up_game(state, pkg, now)?;
    let path = ["rlv2", "outer", game["theme"].str_or_empty(), "activity", KIND, game["activity"].str_or_empty(), "seed"];
    state.set_value(&path, json!(""))?;
    Ok(())
}

pub(crate) fn share_code(state: &mut PlayerState) -> Option<String> {
    crate::ext::ext_get_str(state, SHARE)
}

pub(crate) fn enabled(game: &Value) -> bool {
    game["activity"].as_str().is_some_and(|id| !id.is_empty())
}
