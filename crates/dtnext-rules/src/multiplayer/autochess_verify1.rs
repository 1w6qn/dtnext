mod medals;
mod pool;
pub(crate) mod progression;
mod run;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use dtnext_data::Package;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::RuleError;

pub use progression::claim_milestones;

pub const ID: &str = "act1vautochess";
pub const FAMILY: &str = "AUTOCHESS_VERIFY1";
const PATH: &[&str] = &["activity", FAMILY, ID];
const EXT: &[&str] = &["dnExt", "autochessVerify1"];
const RUN: &[&str] = &[EXT[0], EXT[1], "run"];
const TRAINING: &str = "mode_training";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Catalog {
    start_time: i64,
    end_time: i64,
    reward_end_time: i64,
    activity: Activity,
    missions: Vec<progression::Mission>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Activity {
    const_data: Constants,
    mode_data_list: Vec<progression::Mode>,
    base_reward_data_dict: BTreeMap<String, Vec<progression::DamageReward>>,
    mile_stone_list: Vec<progression::Milestone>,
    shop_level_data_dict: BTreeMap<String, Vec<ShopLevel>>,
    band_data_list_dict: Map<String, Value>,
    stage_datas_dict: Map<String, Value>,
    force_data_list_dict: Map<String, Value>,
    char_shop_chess_datas: Map<String, Value>,
    trap_shop_chess_datas: Map<String, Value>,
    effect_info_data_dict: Map<String, Value>,
    effect_buff_info_data_dict: Value,
    force_level_detailed_data_dict: Value,
    char_chess_data_dict: Value,
    trap_chess_data_dict: Value,
    chess_normal_id_lookup_dict: Value,
    char_faction_dict: Value,
    diy_chess_slot_data_dict: Value,
    cultivate_effect_list: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Constants {
    chess_sold_price: i64,
    shop_refresh_price: i64,
    bonus_round: i64,
    max_deck_cnt: i64,
    max_chess_cnt: i64,
    delta_shop_upgrade_price: i64,
    shield_to_dmg_scale: i64,
    spell_cnt_limit: i64,
    cost_player_hp_limit: i64,
    additional_award_count1: i64,
    additional_award_count2: i64,
    milestone_id: String,
    start_cd: i64,
    borrow_count: usize,
    daily_mission_param: i64,
    daily_mission_reward_count: i64,
    special_rescuit_ids: [String; 5],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShopLevel {
    shop_level: i64,
    initial_upgrade_price: i64,
    chess_count: i64,
    item_count: i64,
    base_shield_value: i64,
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
            if package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, row.i64("Type")?)
                != Some(FAMILY)
            {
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

    fn shop_level(&self, mode: &str, level: i64) -> Option<&ShopLevel> {
        self.activity
            .shop_level_data_dict
            .get(mode)?
            .iter()
            .find(|row| row.shop_level == level)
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
    progression::refresh(state, catalog, now)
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
        return Err(RuleError::bad_request("卫戍协议未开放"));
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
        return Err(RuleError::bad_request("卫戍协议未开放"));
    }
    if !super::autochess::season::has_entry_clear(state) {
        return Err(RuleError::bad_request("卫戍协议需要通关主线 1-10"));
    }
    if !catalog.playing(package, now) && !matches!(action, "settleGame" | "syncChessPool") {
        return Err(RuleError::bad_request("卫戍协议作战时间已结束"));
    }
    progression::refresh(state, catalog, now)?;
    match action {
        "syncChessPool" => {
            let changed = pool::refresh(state, package, catalog)?;
            Ok(json!({"changed":changed}))
        }
        "getFriendCharAssistList" => Ok(json!({"assistList":args["assistList"]})),
        "setChessPoolDeploy"
        | "setChessPoolDiyChar"
        | "removeChessPoolChar"
        | "setChessPoolAssist" => {
            if state.contains(RUN) {
                return Err(RuleError::bad_request("正在模拟，无法调整卫戍棋池"));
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
