use super::PlayerWorker;
use crate::{anyhow_to_shard, business_error, ShardReply, ShardResult};
use dtnext_contract::{errors, response};
use dtnext_data::Package;
use dtnext_rules::{FurnitureIndex, SynthesisOutcome};

fn workshop_material(id: &str, count: i64) -> Option<serde_json::Value> {
    (count > 0).then(|| serde_json::json!({"type": 3, "id": id, "count": count}))
}

impl PlayerWorker {
    /// 加工结果直接投影已结算的主产物、副产物和心情返还，不重新计算或发放。
    pub(crate) fn workshop_synthesis_reply(&mut self, outcome: &SynthesisOutcome) -> ShardResult {
        tracing::info!(
            item = outcome.item_id.as_deref(),
            applied = outcome.applied,
            "workshopSynthesis applied"
        );
        let results = outcome.item_id.as_deref().and_then(|id| workshop_material(id, outcome.gained));
        let additional: Vec<_> = outcome.bonus.iter()
            .filter_map(|(id, count)| workshop_material(id, *count))
            .collect();
        let results = serde_json::to_vec(&results)?;
        let additional = serde_json::to_vec(&additional)?;
        let part = self.take_delta_part();
        Ok(ShardReply::plain(response::workshop_synthesis_body(
            &results,
            &additional,
            outcome.ap_restore,
            part.as_bytes(),
        )))
    }

    pub(crate) fn upgrade_diy_level_response(&mut self, now: i64) -> ShardResult {
        let outcome =
            dtnext_rules::upgrade_diy_level(&mut self.player, now).map_err(anyhow_to_shard)?;
        tracing::info!(
            changed = outcome.changed,
            event_building = outcome.event_building,
            "upgradeDiyLevel"
        );
        Ok(self.delta_reply(response::upgrade_diy_level_body))
    }

    pub(crate) fn workshop_decomposition_response(
        &mut self,
        furni_id: &str,
        times: i64,
        furniture: &FurnitureIndex,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::decompose_furniture(&mut self.player, furniture, furni_id, times)
                .map_err(anyhow_to_shard)?;
        tracing::info!(
            furni = furni_id,
            times,
            applied = outcome.applied,
            product = %outcome.product_id,
            count = outcome.product_count,
            "workshopDecomposition"
        );
        // 客户端直接用 results 展示家具零件的实际入账数量。
        let results = if outcome.applied {
            workshop_material(&outcome.product_id, outcome.product_count)
        } else {
            None
        };
        self.json_delta_reply(&results, response::workshop_decomposition_body)
    }

    pub(crate) fn save_diy_preset_solution_response(
        &mut self,
        payload: &serde_json::Value,
        furniture: &FurnitureIndex,
    ) -> ShardResult {
        let outcome = dtnext_rules::save_diy_preset_solution(&mut self.player, furniture, payload)
            .map_err(anyhow_to_shard)?;
        tracing::info!(
            key = outcome.key,
            applied = outcome.applied,
            unknown = outcome.unknown_furniture.len(),
            invalid = outcome.invalid,
            "saveDiyPresetSolution"
        );
        Ok(self.delta_reply(response::save_diy_preset_solution_body))
    }

    pub(crate) fn change_diy_solution_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        solution: &serde_json::Value,
        furniture: &FurnitureIndex,
    ) -> ShardResult {
        let outcome = dtnext_rules::diy::change_diy_solution_at(
            &mut self.player,
            furniture,
            room_slot_id,
            solution,
            self.package.as_deref(),
            now,
        )
        .map_err(anyhow_to_shard)?;
        tracing::info!(
            slot = outcome.slot_id,
            applied = outcome.applied,
            comfort = outcome.comfort,
            "changeDiySolution"
        );
        Ok(self.delta_reply(response::change_diy_solution_body))
    }

    pub(crate) fn change_bgm_response(
        &mut self,
        now: i64,
        music_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::change_bgm(&mut self.player, package, now, music_id)?;
        if let Some(reject) = outcome.reject {
            tracing::warn!(music = music_id, reject = ?reject, "changeBGM rejected");
            return Err(business_error(errors::BGM_UNKNOWN));
        }
        tracing::info!(
            music = music_id,
            changed = outcome.changed,
            "changeBGM applied"
        );
        Ok(self.delta_reply(response::change_bgm_body))
    }

    pub(crate) fn get_thumbnail_url_response(&mut self, solution_ids: &[i64]) -> ShardResult {
        // 回包只含 URL，无缩略图的方案也要占位，保持与请求顺序一致。
        let urls: Vec<String> = solution_ids
            .iter()
            .map(|id| {
                self.player
                    .get_str(&["building", "diyPresetSolutions", &id.to_string(), "thumbnail"])
                    .unwrap_or_default()
            })
            .collect();
        let urls = serde_json::to_vec(&urls)?;
        Ok(ShardReply::plain(response::get_thumbnail_url_body(
            &urls,
            dtnext_contract::encode::EMPTY_DELTA,
        )))
    }
}
