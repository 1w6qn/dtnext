mod medals;
mod pool;
pub(crate) mod progression;
mod run;

use std::sync::OnceLock;

use dtnext_data::Package;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::RuleError;

pub use progression::claim_milestones;

pub const ID: &str = "act1vautochess";
pub const FAMILY: &str = "AUTOCHESS_VERIFY1";
const PATH: &[&str] = &["activity", FAMILY, ID];
const EXT: &[&str] = &["dnExt", "autochessVerify1"];
const TRAINING: &str = "mode_training";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Catalog {
    start_time: i64,
    end_time: i64,
    reward_end_time: i64,
    pub(crate) activity: Value,
    pub(crate) missions: Vec<Value>,
}

impl Catalog {
    pub(crate) fn get() -> Result<&'static Self, RuleError> {
        static CATALOG: OnceLock<Result<Catalog, String>> = OnceLock::new();
        CATALOG
            .get_or_init(|| {
                dtnext_json::from_str(include_str!(
                    "../../../../data/autochess-verify1/act1vautochess.json"
                ))
                .map_err(|error| error.to_string())
            })
            .as_ref()
            .map_err(|error| RuleError::internal(format!("卫戍协议内容无效 {error}")))
    }

    fn window(&self, package: &Package) -> Option<(i64, i64, i64)> {
        if let Some(row) = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ID) {
            if package.enum_name("enum__Torappu_ActivityType", row.i64("Type")?) != Some(FAMILY) {
                return None;
            }
            let start = row.i64("StartTime")?;
            let end = row.i64("EndTime")?;
            let reward_end = row.i64("RewardEndTime")?;
            return (start <= end && end <= reward_end).then_some((start, end, reward_end));
        }
        Some((self.start_time, self.end_time, self.reward_end_time))
    }

    pub(crate) fn playing(&self, package: &Package, now: i64) -> bool {
        self.window(package)
            .is_some_and(|(start, end, _)| (start..=end).contains(&now))
    }

    pub(crate) fn rewarding(&self, package: &Package, now: i64) -> bool {
        self.window(package)
            .is_some_and(|(start, _, end)| (start..=end).contains(&now))
    }

    fn constants(&self) -> &Value {
        &self.activity["constData"]
    }
}

pub fn reward_open(package: &Package, now: i64) -> bool {
    Catalog::get().is_ok_and(|catalog| catalog.rewarding(package, now))
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let catalog = Catalog::get()?;
    if !catalog.rewarding(package, now) {
        return Ok(());
    }
    let mut activity = state
        .get(PATH)
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    for (key, value) in progression::initial(catalog, now)?
        .as_object()
        .ok_or_else(|| RuleError::internal("卫戍协议初始进度无效"))?
    {
        if activity[key].is_null() {
            activity[key] = value.clone();
        }
    }
    if activity["chessPool"].is_null() {
        activity["chessPool"] = json!({});
    }
    if !state.contains(&[EXT[0], EXT[1], "run"]) {
        activity["game"] = Value::Null;
    }
    state.set_value(PATH, activity)?;
    progression::refresh(state, now)?;
    Ok(())
}

pub fn assist_candidate(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let catalog = Catalog::get()?;
    if args["actId"] != ID || !catalog.playing(package, now) {
        return Err(invalid("卫戍协议未开放"));
    }
    pool::assist_candidate(state, package, catalog, uid, args)
}

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    action: &str,
    args: &Value,
    seed: i32,
    battle_id: &str,
) -> Result<Value, RuleError> {
    let catalog = Catalog::get()?;
    if args["actId"] != ID || !catalog.rewarding(package, now) {
        return Err(invalid("卫戍协议未开放"));
    }
    if !super::autochess::season::has_entry_clear(state) {
        return Err(invalid("卫戍协议需要通关主线 1-10"));
    }
    if !catalog.playing(package, now) && !matches!(action, "settleGame" | "syncChessPool") {
        return Err(invalid("卫戍协议作战时间已结束"));
    }
    refresh(state, package, now)?;
    match action {
        "syncChessPool" => {
            let (mut changed, diy_changed) = pool::refresh(state, package, catalog)?;
            changed.extend(diy_changed);
            Ok(json!({"changed":changed}))
        }
        "getFriendCharAssistList" => Ok(json!({"assistList":args["assistList"]})),
        "setChessPoolDeploy"
        | "setChessPoolDiyChar"
        | "removeChessPoolChar"
        | "setChessPoolAssist" => {
            if state.contains(&[EXT[0], EXT[1], "run"]) {
                return Err(invalid("正在模拟，无法调整卫戍棋池"));
            }
            pool::execute(state, package, catalog, action, args)
        }
        "startGame" => {
            pool::refresh(state, package, catalog)?;
            run::start(state, catalog, now, required_text(args, "modeId")?, seed)
        }
        "chooseBand" => run::choose_band(state, catalog, now, required_text(args, "bandId")?),
        "settleGame" => run::settle(state, package, catalog, now, args),
        _ => run::command(state, package, catalog, now, action, args, battle_id),
    }
}

fn text<'a>(row: &'a Value, field: &str) -> &'a str {
    row[field].as_str().unwrap_or_default()
}

fn number(row: &Value, field: &str) -> i64 {
    row[field].as_i64().unwrap_or_default()
}

fn required_text<'a>(row: &'a Value, field: &str) -> Result<&'a str, RuleError> {
    row[field]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("卫戍协议缺少 {field}")))
}

fn invalid(message: &'static str) -> RuleError {
    RuleError::bad_request(message)
}
