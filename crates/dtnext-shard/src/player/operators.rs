//! 干员养成、装备与编队信息响应。

use super::PlayerWorker;
use crate::{ShardError, ShardReply, ShardResult};
use bytes::Bytes;
use dtnext_contract::response;
use dtnext_data::Package;
use dtnext_rules::char_growth::with_building_growth;
use dtnext_state::PlayerState;

pub(crate) fn apply_char_template(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    template_id: &str,
) -> Result<bool, dtnext_rules::RuleError> {
    let outcome = dtnext_rules::change_char_template(state, package, char_inst_id, template_id)?;
    if outcome.changed {
        if let (Some(package), Some(clock)) = (package, dtnext_rules::accrue::building_clock(state)) {
            dtnext_rules::recompute_char_scales_at(state, Some(package), clock)?;
        }
    }
    Ok(outcome.changed)
}

impl PlayerWorker {
    /// 模块 #5：/charBuild/setDefaultSkill 的规则处理（默认技能 / -1 清空）。
    pub(crate) fn set_default_skill_response(
        &mut self,
        char_inst_id: i64,
        default_skill_index: i64,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::set_default_skill(&mut self.player, char_inst_id, default_skill_index)
                .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            default_skill_index,
            changed = outcome.changed,
            "setDefaultSkill"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_default_skill_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/upgradeSkill 的规则处理（逐档累计扣费）。
    pub(crate) fn upgrade_skill_response(
        &mut self,
        now: i64,
        char_inst_id: i64,
        target_level: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::upgrade_skill(&mut self.player, package, now, char_inst_id, target_level)
                .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            target_level,
            changed = outcome.changed,
            "upgradeSkill"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_skill_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/changeCharSkin 的规则处理。
    pub(crate) fn change_char_skin_response(
        &mut self,
        char_inst_id: i64,
        skin_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::change_char_skin(&mut self.player, package, char_inst_id, skin_id)
                .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            skin = %skin_id,
            changed = outcome.changed,
            "changeCharSkin"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_char_skin_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/changeCharTemplate 的规则处理。
    pub(crate) fn change_char_template_response(
        &mut self,
        char_inst_id: i64,
        template_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let changed = apply_char_template(&mut self.player, package, char_inst_id, template_id)?;
        tracing::info!(
            char_inst_id,
            template = %template_id,
            changed,
            "changeCharTemplate"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_char_template_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/changeSkinSpState 的规则处理。
    pub(crate) fn change_skin_sp_state_response(
        &mut self,
        skin_id: &str,
        is_special: bool,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::change_skin_sp_state(&mut self.player, package, skin_id, is_special)
                .map_err(ShardError::from)?;
        tracing::info!(
            skin = %skin_id,
            is_special,
            changed = outcome.changed,
            "changeSkinSpState"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_skin_sp_state_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/boostPotential 的规则处理（result 字段 + delta）。
    pub(crate) fn boost_potential_response(
        &mut self,
        now: i64,
        char_inst_id: i64,
        item_id: &str,
        target_rank: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::boost_potential(
            &mut self.player,
            package,
            now,
            char_inst_id,
            item_id,
            target_rank,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            item = %item_id,
            changed = outcome.changed,
            "boostPotential"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::boost_potential_body(
                outcome.result,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/setCharVoiceLan 的规则处理。
    pub(crate) fn set_char_voice_lan_response(
        &mut self,
        char_list: &[i64],
        voice_lan: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::set_char_voice_lan(&mut self.player, package, char_list, voice_lan)
                .map_err(ShardError::from)?;
        tracing::info!(
            count = char_list.len(),
            voice_lan = %voice_lan,
            changed = outcome.changed,
            "setCharVoiceLan"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_char_voice_lan_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/batchSetCharVoiceLan 的规则处理。
    pub(crate) fn batch_set_char_voice_lan_response(
        &mut self,
        voice_lan: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::batch_set_char_voice_lan(&mut self.player, package, voice_lan)
            .map_err(ShardError::from)?;
        tracing::info!(voice_lan = %voice_lan, changed = outcome.changed, "batchSetCharVoiceLan");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::batch_set_char_voice_lan_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/char/changeMarkStar 的规则处理。
    pub(crate) fn change_mark_star_response(
        &mut self,
        marks: &serde_json::Map<String, serde_json::Value>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::change_mark_star(&mut self.player, marks).map_err(ShardError::from)?;
        tracing::info!(
            count = marks.len(),
            changed = outcome.changed,
            "changeMarkStar"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_mark_star_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/upgradeChar 的规则处理。
    pub(crate) fn upgrade_char_response(
        &mut self,
        now: i64,
        char_inst_id: i64,
        exp_mats: &[(String, i64)],
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = with_building_growth(&mut self.player, package, char_inst_id, now, |state| {
            dtnext_rules::upgrade_char(state, package, now, char_inst_id, exp_mats)
        })
        .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            mats = exp_mats.len(),
            changed = outcome.changed,
            "upgradeChar"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/evolveChar 的规则处理。
    pub(crate) fn evolve_char_response(
        &mut self,
        now: i64,
        char_inst_id: i64,
        dest_evolve_phase: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = with_building_growth(&mut self.player, package, char_inst_id, now, |state| {
            dtnext_rules::evolve_char(state, package, now, char_inst_id, dest_evolve_phase)
        })
        .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            dest_evolve_phase,
            changed = outcome.changed,
            "evolveChar"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::evolve_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/evolveCharUseItem 的规则处理。
    pub(crate) fn evolve_char_use_item_response(
        &mut self,
        char_inst_id: i64,
        item_id: &str,
        inst_id: &str,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = with_building_growth(&mut self.player, package, char_inst_id, now, |state| {
            dtnext_rules::evolve_char_use_item(
                state,
                package,
                char_inst_id,
                item_id,
                Some(inst_id),
                now,
            )
        })
        .map_err(ShardError::from)?;
        tracing::info!(char_inst_id, item = %item_id, changed = outcome.changed, "evolveCharUseItem");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::evolve_char_use_item_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/upgradeCharLevelMaxUseItem 的规则处理。
    pub(crate) fn upgrade_char_level_max_use_item_response(
        &mut self,
        char_inst_id: i64,
        item_id: &str,
        inst_id: &str,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = with_building_growth(&mut self.player, package, char_inst_id, now, |state| {
            dtnext_rules::upgrade_char_level_max_use_item(
                state,
                package,
                char_inst_id,
                item_id,
                Some(inst_id),
                now,
            )
        })
        .map_err(ShardError::from)?;
        tracing::info!(char_inst_id, item = %item_id, changed = outcome.changed, "upgradeCharLevelMaxUseItem");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_char_level_max_use_item_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/upgradeSpecializedSkillUseItem 的规则处理。
    pub(crate) fn upgrade_specialized_skill_use_item_response(
        &mut self,
        char_inst_id: i64,
        skill_index: i64,
        item_id: &str,
        inst_id: &str,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::upgrade_specialized_skill_use_item(
            &mut self.player,
            package,
            char_inst_id,
            skill_index,
            item_id,
            Some(inst_id),
            now,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            skill_index,
            item = %item_id,
            changed = outcome.changed,
            "upgradeSpecializedSkillUseItem"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_specialized_skill_use_item_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/setEquipment 的规则处理。
    pub(crate) fn set_equipment_response(
        &mut self,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::set_equipment(
            &mut self.player,
            package,
            char_inst_id,
            template_id,
            equip_id,
        )
        .map_err(ShardError::from)?;
        tracing::info!(char_inst_id, equip = %equip_id, changed = outcome.changed, "setEquipment");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_equipment_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/unlockEquipment 的规则处理。
    pub(crate) fn unlock_equipment_response(
        &mut self,
        now: i64,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::unlock_equipment(
            &mut self.player,
            package,
            now,
            char_inst_id,
            template_id,
            equip_id,
        )
        .map_err(ShardError::from)?;
        tracing::info!(char_inst_id, equip = %equip_id, changed = outcome.changed, "unlockEquipment");
        if outcome.result != 0 {
            return Err(dtnext_rules::RuleError::bad_request("无法解锁该模组：请检查干员、解锁条件与材料").into());
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::unlock_equipment_body(
                outcome.result,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/upgradeEquipment 的规则处理。
    pub(crate) fn upgrade_equipment_response(
        &mut self,
        now: i64,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
        target_level: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::upgrade_equipment(
            &mut self.player,
            package,
            now,
            char_inst_id,
            template_id,
            equip_id,
            target_level,
        )
        .map_err(ShardError::from)?;
        tracing::info!(char_inst_id, equip = %equip_id, target_level, changed = outcome.changed, "upgradeEquipment");
        if outcome.result != 0 {
            return Err(dtnext_rules::RuleError::bad_request("无法升级该模组：请检查目标等级、信赖与材料").into());
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_equipment_body(
                outcome.result,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/lockChar 的校验（空操作，恒空增量）。
    pub(crate) fn lock_char_response(&mut self, char_inst_ids: &[i64]) -> ShardResult {
        dtnext_rules::validate_char_instances(&mut self.player, char_inst_ids)
            .map_err(ShardError::from)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::lock_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/sellChar 的校验（空操作，恒空增量）。
    pub(crate) fn sell_char_response(&mut self, char_inst_ids: &[i64]) -> ShardResult {
        dtnext_rules::validate_char_instances(&mut self.player, char_inst_ids)
            .map_err(ShardError::from)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::sell_char_body(part.as_bytes())),
            gzip: false,
        })
    }
}
