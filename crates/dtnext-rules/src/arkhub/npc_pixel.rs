use dtnext_data::{Package, Record};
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
    let reward_id = records(actors, "ActorData")
        .filter_map(|entry| entry.table("Value"))
        .flat_map(|actor| records(actor, "ActorTriggerOperations"))
        .flat_map(|entry| records(entry, "Value"))
        .filter(|op| op.str("OperationTemplate") == Some("StartArkdexNPCDuel"))
        .find_map(|op| {
            let id = string_entry(op, "OperationParams", "arkdexNpcBattleId")?.str("Value")?;
            if id.parse::<i64>().ok()? != npc_battle_id {
                return None;
            }
            string_entry(op, "OperationParams", "awardId")?.str("Value")
        })?;
    let activity = configuration(package)?;
    let reward = string_entry(activity, "RewardDataDict", reward_id)?.table("Value")?;
    let pixels = activity.table("ModuleData")?.table("ArkdexModule")?;
    records(reward, "ItemList")
        .filter_map(|item| item.str("ItemId"))
        .find(|id| string_entry(pixels, "NpcPixelData", id).is_some())
}

fn records<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = Record<'a>> {
    record
        .list(field)
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
}

fn string_entry<'a>(record: Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    records(record, field).find(|row| row.str("Key") == Some(key))
}
