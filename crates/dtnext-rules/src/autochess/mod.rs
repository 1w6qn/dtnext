pub mod appearance;
mod boss;
pub mod chess_pool;
pub mod data;
mod economy;
mod effects;
pub mod hidden_boss;
mod special_preparation;
pub mod simulation;
pub mod season;
pub mod shop;
mod training;

pub use data::AutoChessData;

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
    let (activity_id, version_id) = season::active_version(data, now)?;
    let request_activity = args.get("actId").or_else(|| args.get("activityId"));
    if request_activity.is_some_and(|value| value.as_str() != Some(activity_id)) {
        return Err(RuleError::bad_request("卫戍协议序列不可用"));
    }
    season::check_entry(state)?;
    let (changed, diy_changed) = season::refresh(state, package, data, now)?;
    match action {
        "syncInfo" => Ok(json!({
            "changed": changed,
            "diyChanged": diy_changed,
            "battleInfo": simulation::battle_info(state, activity_id)?,
        })),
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
        _ => Err(RuleError::bad_request("卫戍协议命令不可用")),
    }
}
