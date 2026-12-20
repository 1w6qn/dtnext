use crate::*;
use serde_json::Value;

pub(super) fn required_i64(value: &Value, action: &str, field: &str) -> ShardResult<i64> {
    value[field].as_i64().ok_or_else(|| {
        ShardError::internal(format!("{action} requires an integer {field}"))
    })
}

impl ShardReply {
    pub(super) fn json_with_delta(
        body: &Value,
        player: &mut PlayerState,
        forced: &[&[&str]],
        invalid_body: &'static str,
    ) -> ShardResult {
        let fields = body.as_object().ok_or_else(|| ShardError::internal(invalid_body))?;
        let mut bytes = Vec::with_capacity(128);
        bytes.push(b'{');
        for (name, value) in fields {
            if name == "playerDataDelta" {
                continue;
            }
            serde_json::to_writer(&mut bytes, name)?;
            bytes.push(b':');
            serde_json::to_writer(&mut bytes, value)?;
            bytes.push(b',');
        }
        bytes.extend_from_slice(br#""playerDataDelta":{"#);
        player.write_delta_fields(&mut bytes, forced);
        bytes.extend_from_slice(b"}}");
        Ok(Self::plain(bytes))
    }
}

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

    pub(super) fn take_player_delta_part(&mut self, uid: &str) -> String {
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.take_delta_part()
    }
}
