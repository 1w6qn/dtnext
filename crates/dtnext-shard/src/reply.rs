use crate::*;

impl ShardWorker {
    pub(super) fn equipment_mission_push(missions: &[dtnext_rules::EquipMissionAdvance]) -> Option<Vec<u8>> {
        let mission_ids: Vec<&str> = missions
            .iter()
            .filter(|mission| mission.value >= mission.target)
            .map(|mission| mission.mission_id.as_str())
            .collect();
        if mission_ids.is_empty() {
            return None;
        }
        Some(
            serde_json::json!([{
                "path": "equipmentMission",
                "payload": { "idList": mission_ids },
            }])
            .to_string()
            .into_bytes(),
        )
    }

    /// 手拼 depot 详情响应：凭证体 + playerDataDelta（详情端点没有可展开的 response layout）。
    pub(super) fn depot_merged_body(body: serde_json::Value, part: &str) -> Result<Vec<u8>, ShardError> {
        let mut body = body;
        let delta: serde_json::Value = dtnext_json::from_str(&format!("{{{part}}}"))?;
        let map = body
            .as_object_mut()
            .ok_or_else(|| ShardError::internal("depot 响应体不是对象"))?;
        map.insert("playerDataDelta".to_string(), delta);
        serde_json::to_vec(&body).map_err(ShardError::from)
    }

    pub(super) fn take_player_delta_part(&mut self, uid: &str) -> String {
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.take_delta_part()
    }

    pub(super) fn granted_items_json(items: &[dtnext_rules::GrantedItem]) -> Result<Vec<u8>, ShardError> {
        let values: Vec<serde_json::Value> = items.iter().map(|item| item.to_json()).collect();
        serde_json::to_vec(&values).map_err(ShardError::from)
    }
}
