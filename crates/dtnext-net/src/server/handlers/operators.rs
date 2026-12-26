use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_shard::player_ops;

crate::bindings::forward_commands! {
    operators => request {
        change_mark_star(req) prepare {
            let serde_json::Value::Object(marks) = req.set else {
                return bad_request();
            };
        } => player_ops::operators::ChangeMarkStar { marks };
        upgrade_char(req) prepare {
            let exp_mats = match aggregate_exp_materials(&req.exp_mats) {
                Some(mats) => mats,
                None => return bad_request(),
            };
        } => player_ops::operators::UpgradeChar {
            char_inst_id: req.char_inst_id,
            exp_mats,
        };
        evolve_char_use_item(req) =>
            player_ops::operators::EvolveCharUseItem {
                char_inst_id: req.char_inst_id,
                item_id: req.item_id,
                inst_id: req.inst_id.unwrap_or_default(),
            };
        upgrade_char_level_max_use_item(req) =>
            player_ops::operators::UpgradeCharLevelMaxUseItem {
                char_inst_id: req.char_inst_id,
                item_id: req.item_id,
                inst_id: req.inst_id.unwrap_or_default(),
            };
        upgrade_specialized_skill_use_item(req) =>
            player_ops::operators::UpgradeSpecializedSkillUseItem {
                char_inst_id: req.char_inst_id,
                skill_index: req.skill_index,
                item_id: req.item_id,
                inst_id: req.inst_id.unwrap_or_default(),
            };
        lock_char(req) => player_ops::operators::LockChar {
            char_inst_ids: req.char_inst_ids.unwrap_or_default(),
        };
        sell_char(req) => player_ops::operators::SellChar {
            char_inst_ids: req.char_inst_ids.unwrap_or_default(),
        };
        char_build_complete_upgrade_specialization(_) =>
            player_ops::building::CompleteUpgradeSpecialization {
                char_inst_id: None,
                target_skill: None,
            };
    };
    [player_ops::operators] { change_char_template, evolve_char, }
    [player_ops::collection] { char_build_addon_story_unlock as AddonStoryUnlock, }
    [player_ops::building] { char_build_upgrade_specialization as UpgradeSpecialization, }
}

fn aggregate_exp_materials(value: &serde_json::Value) -> Option<Vec<(String, i64)>> {
    if value.is_null() {
        return Some(Vec::new());
    }
    let items = value.as_array()?;
    let mut out: Vec<(String, i64)> = Vec::new();
    for item in items {
        let id = item.get("id").and_then(serde_json::Value::as_str)?;
        let count = item.get("count").and_then(serde_json::Value::as_i64)?;
        if count <= 0 {
            return None;
        }
        match out.iter_mut().find(|(existing, _)| existing == id) {
            Some((_, total)) => *total = total.checked_add(count)?,
            None => out.push((id.to_string(), count)),
        }
    }
    Some(out)
}
