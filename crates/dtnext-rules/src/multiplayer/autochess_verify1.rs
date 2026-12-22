use progression::medals;
mod pool;
pub(crate) mod progression;
mod run;

use std::collections::BTreeMap;
use std::sync::Arc;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use serde::Deserialize;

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

/// Historical activity types have changed field names between client schemas.
/// Only accept an exact ID and the required shape from the selected package;
/// current activities with similar names and standalone extracts are not inputs.
pub(super) fn native_activity(package: &Package, id: &str, required: &str) -> Option<Value> {
    let details = package.root_record(ACTIVITY_TABLE, dtnext_rules_core::tables::ACTIVITY_CLASS)?
        .table("Activity")?;
    let class = package.class(details.class_name())?;
    let mut matches = class.fields.iter().filter_map(|field| {
        let row = details.dict_record(&field.name, id)?;
        row.has(required).then_some(row)
    });
    let row = matches.next()?;
    if matches.next().is_some() { return None; }
    row.json()
}

impl Catalog {
    fn get(package: &Package) -> RuleResult<Arc<Self>> {
        let entry = package.cached_projection(|| -> RuleResult<Arc<Self>> {
            let row = native_activity(package, ID, "CharShopChessDatas")
                .or_bad_request("当前原包没有首期卫戍协议活动表，请选择该期原包")?;
            let activity = serde_json::from_value::<Activity>(row)
                .map_err(|err| RuleError::bad_request(format!("当前原包的首期卫戍协议不完整：{err}")))?;
            let (group, rows) = dtnext_rules_core::mission::activity_missions(package, ID)
                .or_bad_request("当前原包缺少首期卫戍协议任务组")?;
            let missions = rows.into_iter().map(|row| serde_json::from_value::<progression::Mission>(
                json!({"id":row.id,"template":row.template,"param":row.param,"rewards":row.rewards})
            )).collect::<Result<Vec<_>, _>>()
                .map_err(|err| RuleError::bad_request(format!("当前原包卫戍任务定义无效：{err}")))?;
            if missions.is_empty() || missions.len() != group.mission_ids.len() {
                return Err(RuleError::bad_request("当前原包卫戍任务组不完整"));
            }
            Ok(Arc::new(Self { activity, missions }))
        });
        entry.as_ref().clone()
    }

    fn window(package: &Package) -> Option<(i64, i64, i64)> {
        let row = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ID)?;
        if package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, row.i64("Type")?) != Some(FAMILY) {
            return None;
        }
        let (start, end, reward_end) = (row.i64("StartTime")?, row.i64("EndTime")?, row.i64("RewardEndTime")?);
        (start <= end && end <= reward_end).then_some((start, end, reward_end))
    }

    fn playing(&self, package: &Package, now: i64) -> bool {
        Self::window(package).is_some_and(|(start, end, _)| (start..=end).contains(&now))
    }

    fn rewarding(&self, package: &Package, now: i64) -> bool {
        Self::window(package).is_some_and(|(start, _, end)| (start..=end).contains(&now))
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
    Catalog::window(package).is_some_and(|(start, _, end)| (start..=end).contains(&now))
        && Catalog::get(package).is_ok()
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if !reward_open(package, now) { return Ok(()); }
    let catalog = &*Catalog::get(package)?;
    progression::refresh(state, catalog, now)
}

pub fn assist_candidate(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let catalog = &*Catalog::get(package)?;
    RuleError::reject_if(args["actId"] != ID || !catalog.playing(package, now), "卫戍协议未开放")?;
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
) -> RuleResult<Value> {
    let catalog = &*Catalog::get(package)?;
    RuleError::reject_if(args["actId"] != ID || !catalog.rewarding(package, now), "卫戍协议未开放")?;
    RuleError::reject_if(!super::autochess::season::has_entry_clear(state), "卫戍协议需要通关主线 1-10")?;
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
            RuleError::reject_if(state.contains(RUN), "正在模拟，无法调整卫戍棋池")?;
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
    row[field].str_or_empty()
}

fn number(row: &Value, field: &str) -> i64 {
    row[field].i64_or_zero()
}

fn required_text<'a>(row: &'a Value, field: &str) -> RuleResult<&'a str> {
    row[field]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("卫戍协议缺少 {field}")))
}
