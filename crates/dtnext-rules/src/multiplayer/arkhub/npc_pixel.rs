use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

use super::{configuration, write, ACTIVITY_ID};
use crate::RuleError;

pub fn grant_npc_duel_pixel(
    state: &mut PlayerState,
    package: &Package,
    npc_battle_id: i64,
) -> Result<Option<String>, RuleError> {
    let Some(pixel) = npc_duel_pixel(package, npc_battle_id) else {
        return Ok(None);
    };
    let path = ["dnExt", "arkhub", "npcPixelArts", pixel];
    if state.get(&path).is_some() {
        return Ok(None);
    }
    write(state, &path, json!(true))?;
    Ok(Some(pixel.to_owned()))
}

fn npc_duel_pixel(package: &Package, npc_battle_id: i64) -> Option<&str> {
    let actors = package
        .record("arkvent_table", "ArkventDataMap", ACTIVITY_ID)?
        .table("TaskData")?;
    let reward_id = actors.records("ActorData")
        .filter_map(|entry| entry.table("Value"))
        .flat_map(|actor| actor.records("ActorTriggerOperations"))
        .flat_map(|entry| entry.records("Value"))
        .filter(|op| op.str("OperationTemplate") == Some("StartArkdexNPCDuel"))
        .find_map(|op| {
            let params = op.list("OperationParams")?;
            let id = params.find_by_str("Key", "arkdexNpcBattleId")?.str("Value")?;
            if id.parse::<i64>().ok()? != npc_battle_id {
                return None;
            }
            params.find_by_str("Key", "awardId")?.str("Value")
        })?;
    let activity = configuration(package)?;
    let reward = activity.dict_record("RewardDataDict", reward_id)?;
    let pixels = activity.table("ModuleData")?.table("ArkdexModule")?.list("NpcPixelData")?;
    reward.records("ItemList")
        .filter_map(|item| item.str("ItemId"))
        .find(|id| pixels.find_by_str("Key", id).is_some())
}
