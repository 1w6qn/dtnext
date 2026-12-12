pub mod appearance;
mod boss;
pub mod chess_pool;
pub mod data;
mod device;
mod economy;
mod effects;
mod equipment_stock;
pub mod hidden_boss;
pub mod invitation;
#[cfg(feature = "stronghold-lab")]
pub mod preparation_lab;
mod legacy;
pub(crate) mod regulation_missions;
#[cfg(feature = "stronghold-lab")]
mod lab_waves;
mod special_preparation;
pub mod simulation;
pub mod season;
pub mod save_inspection;
pub mod shop;
mod titles;
mod training;

pub use data::AutoChessData;
pub use legacy::{claim_milestones, LegacyMilestoneClaim};
pub(crate) use legacy::confirm_missions as confirm_legacy_missions;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    template_shop: Option<&crate::TemplateShopTables>,
    now: i64,
    action: &str,
    args: &Value,
    battle_id: &str,
) -> Result<Value, RuleError> {
    let version = if data.is_legacy() && matches!(action, "syncInfo" | "report") {
        data.reward_version(now)
    } else {
        data.active_version(now)
    };
    let (activity_id, version_id) = version
        .ok_or_else(|| RuleError::bad_request("当前没有开放的卫戍协议序列"))?;
    let request_activity = args.get("actId").or_else(|| args.get("activityId"));
    if request_activity.is_some_and(|value| value.as_str() != Some(activity_id)) {
        return Err(RuleError::bad_request("卫戍协议序列不可用"));
    }
    season::check_entry(state, activity_id)?;
    let (changed, diy_changed) = season::refresh_version(
        state, package, data, activity_id, version_id, now,
    )?;
    match action {
        "syncInfo" => {
            let battle_info = if data.is_legacy() {
                simulation::sync_legacy_run(
                    state, activity_id, args["serverAddress"].as_str().unwrap_or_default(), now,
                )?
            } else {
                simulation::battle_info(state, activity_id)?
            };
            Ok(json!({"changed": changed, "diyChanged": diy_changed, "battleInfo": battle_info}))
        }
        "setChessPoolDeploy" | "setChessPoolDiyChar" | "removeChessPoolChar" => {
            chess_pool::execute(state, package, data, activity_id, version_id, action, args)
        }
        "chooseSkin" | "chooseSkinVoice" => {
            appearance::execute(state, package, data, now, action, args)
        }
        "getGoodList" | "buyGood" | "recvAccumulativePrize" => {
            shop::execute(state, package, data, template_shop, now, action, args)
        }
        "startGuideBattle" => training::start(state, data, now, activity_id, version_id, args, battle_id),
        "finishGuideBattle" => training::finish(state, data, now, activity_id, args),
        "report" => report(state, data, activity_id, now, args),
        _ => Err(RuleError::bad_request("卫戍协议命令不可用")),
    }
}

fn report(
    state: &mut PlayerState,
    data: &AutoChessData,
    activity: &str,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let target = args["uid"].as_str().filter(|uid| !uid.is_empty())
        .ok_or_else(|| RuleError::bad_request("缺少卫戍协议举报对象"))?;
    let receipt = state.get(&["dnExt", "autochess", "settlements", activity])
        .filter(|receipt| receipt["roomId"].is_string())
        .ok_or_else(|| RuleError::bad_request("没有可举报的联合模拟"))?;
    let roster = receipt.pointer("/response/gameSettleData/teamInfo").and_then(Value::as_array)
        .ok_or_else(|| RuleError::internal("缺少联合模拟结算成员"))?;
    if !roster.iter().any(|member| member["uid"] == target) {
        return Err(RuleError::bad_request("只能举报本局其他同盟成员"));
    }
    let reasons = args["reasons"].as_array()
        .filter(|reasons| !reasons.is_empty() && reasons.len() <= 8)
        .ok_or_else(|| RuleError::bad_request("无效的卫戍协议举报原因"))?;
    let allowed = data.shared["reportPlayerDataList"].as_array()
        .ok_or_else(|| RuleError::internal("缺少卫戍协议举报原因配置"))?;
    let mut unique = std::collections::BTreeSet::new();
    if !reasons.iter().all(|reason| {
        reason.as_str().is_some_and(|reason| unique.insert(reason)
            && allowed.iter().any(|row| row["id"] == reason))
    }) {
        return Err(RuleError::bad_request("无效的卫戍协议举报原因"));
    }
    let scene = receipt["gameId"].as_str().ok_or_else(|| RuleError::internal("缺少卫戍协议场景"))?;
    let day = now.saturating_add(4 * 3600).div_euclid(86400);
    let root = ["dnExt", "autochess", "reports"];
    let reports = state.get(&root).unwrap_or_else(|| json!({}));
    if reports.get(scene).and_then(|row| row.get(target)).is_some() {
        return Ok(json!({}));
    }
    let count = reports.as_object().into_iter().flatten().filter_map(|(_, row)| row.as_object())
        .flat_map(|row| row.values()).filter(|entry| entry["day"] == day).count();
    let limit = data.shared["constData"]["reportMaxNum"].as_u64()
        .ok_or_else(|| RuleError::internal("缺少卫戍协议举报限制"))?;
    if count as u64 >= limit {
        return Err(RuleError::bad_request("达到卫戍协议当日举报上限"));
    }
    state.set_value(&["dnExt", "autochess", "reports", scene, target], json!({
        "activityId": activity, "reasons": unique, "day": day, "ts": now,
    }))?;
    Ok(json!({}))
}
