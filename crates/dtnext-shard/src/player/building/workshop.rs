//! 加工产出、家具分解和 DIY 投影。

use super::PlayerWorker;
use crate::{anyhow_to_shard, business_error, ShardError, ShardReply, ShardResult};
use bytes::Bytes;
use dtnext_contract::{errors, response};
use dtnext_data::Package;
use dtnext_rules::{FurnitureIndex, SynthesisOutcome};

impl PlayerWorker {
    /// 加工结果直接投影已结算的主产物、副产物和心情返还，不重新计算或发放。
    pub(crate) fn workshop_synthesis_reply(&mut self, outcome: &SynthesisOutcome) -> ShardReply {
        tracing::info!(
            item = outcome.item_id.as_deref(),
            applied = outcome.applied,
            "workshopSynthesis applied"
        );
        let bundle = |id: &str, count| serde_json::json!({"type": 3, "id": id, "count": count});
        let results = match outcome.item_id.as_deref() {
            Some(id) if outcome.gained > 0 => serde_json::to_vec(&bundle(id, outcome.gained))
                .unwrap_or_else(|_| b"null".to_vec()),
            _ => b"null".to_vec(),
        };
        let additional: Vec<_> = outcome
            .bonus
            .iter()
            .filter(|(_, count)| *count > 0)
            .map(|(id, count)| bundle(id, *count))
            .collect();
        let additional = serde_json::to_vec(&additional).unwrap_or_else(|_| b"[]".to_vec());
        let part = self.take_delta_part();
        ShardReply {
            bytes: Bytes::from(response::workshop_synthesis_body(
                &results,
                &additional,
                outcome.ap_restore,
                part.as_bytes(),
            )),
            gzip: false,
        }
    }

    /// 模块 #2：/building/upgradeDiyLevel（刷 event.building，不扣费）。
    pub(crate) fn upgrade_diy_level_response(&mut self, now: i64) -> ShardResult {
        let outcome =
            dtnext_rules::upgrade_diy_level(&mut self.player, now).map_err(anyhow_to_shard)?;
        tracing::info!(
            changed = outcome.changed,
            event_building = outcome.event_building,
            "upgradeDiyLevel"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_diy_level_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/workshopDecomposition。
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
        // 原生分解回调直接用 results 的实际入账数量生成奖励展示，而不是流水增量。
        // 同版家具分解主产物为家具零件（MATERIAL）；不重新计算或再次入账。
        let results = if outcome.applied && outcome.product_count > 0 {
            serde_json::to_vec(&serde_json::json!({
                "type": 3,
                "id": outcome.product_id,
                "count": outcome.product_count,
            }))
            .unwrap_or_else(|_| b"null".to_vec())
        } else {
            b"null".to_vec()
        };
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::workshop_decomposition_body(&results, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/saveDiyPresetSolution。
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
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::save_diy_preset_solution_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/changeDiySolution。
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
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_diy_solution_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// /building/changeBGM：未知或锁定音乐保持本机原有 400 拒绝响应格式。
    pub(crate) fn change_bgm_response(
        &mut self,
        now: i64,
        music_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::change_bgm(&mut self.player, package, now, music_id)
            .map_err(ShardError::from)?;
        if let Some(reject) = outcome.reject {
            tracing::warn!(music = music_id, reject = ?reject, "changeBGM rejected");
            return Err(business_error(errors::BGM_UNKNOWN));
        }
        tracing::info!(
            music = music_id,
            changed = outcome.changed,
            "changeBGM applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_bgm_body(part.as_bytes())),
            gzip: false,
        })
    }

    pub(crate) fn get_thumbnail_url_response(&mut self, solution_ids: &[i64]) -> ShardResult {
        // The response is a list of strings without IDs; keep its positions aligned
        // with the request even when a preset does not have a thumbnail.
        let urls: Vec<String> = solution_ids
            .iter()
            .map(|id| {
                self.player
                    .get_str(&["building", "diyPresetSolutions", &id.to_string(), "thumbnail"])
                    .unwrap_or_default()
            })
            .collect();
        let urls = serde_json::to_vec(&urls).map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(response::get_thumbnail_url_body(
                &urls,
                dtnext_contract::encode::EMPTY_DELTA,
            )),
            gzip: false,
        })
    }
}
