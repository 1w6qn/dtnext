//! 技能专精和完成后的响应。

use super::PlayerWorker;
use crate::{ShardError, ShardReply, ShardResult};
use bytes::Bytes;
use dtnext_contract::response;
use dtnext_data::Package;

impl PlayerWorker {
    /// 模块 #2：/building/upgradeSpecialization（规则拒绝时返回空 delta，状态不变）。
    pub(crate) fn upgrade_specialization_response(
        &mut self,
        now: i64,
        char_inst_id: Option<i64>,
        skill_index: Option<i64>,
        target_level: Option<i64>,
        instant: bool,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = match package {
            Some(package) => {
                let request = dtnext_rules::UpgradeRequest {
                    char_inst_id,
                    skill_index,
                    target_level,
                };
                dtnext_rules::upgrade_specialization(
                    &mut self.player,
                    package,
                    now,
                    &request,
                    instant,
                )
                .map_err(ShardError::from)?
            }
            None => dtnext_rules::SpecUpgradeOutcome {
                reject: Some(dtnext_rules::SpecReject::NoCondition),
                ..dtnext_rules::SpecUpgradeOutcome::default()
            },
        };
        tracing::info!(
            applied = outcome.applied,
            reject = ?outcome.reject,
            char_inst_id = outcome.char_inst_id,
            target_skill = outcome.target_skill,
            target_level = outcome.target_level,
            instant = outcome.instant,
            complete_time = outcome.complete_time,
            "upgradeSpecialization"
        );
        if outcome.reject == Some(dtnext_rules::SpecReject::TargetLevelMismatch) {
            return Err(dtnext_rules::RuleError::bad_request("专精目标已变化，请刷新训练报价").into());
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_specialization_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/completeUpgradeSpecialization（规则拒绝时返回空 delta）。
    pub(crate) fn complete_upgrade_specialization_response(
        &mut self,
        now: i64,
        char_inst_id: Option<i64>,
        target_skill: Option<i64>,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = match package {
            Some(package) => dtnext_rules::complete_upgrade_specialization(
                &mut self.player,
                package,
                now,
                char_inst_id,
                target_skill,
            )
            .map_err(ShardError::from)?,
            None => dtnext_rules::SpecCompleteOutcome {
                reject: Some(dtnext_rules::SpecReject::NoCondition),
                ..dtnext_rules::SpecCompleteOutcome::default()
            },
        };
        tracing::info!(
            applied = outcome.applied,
            reject = ?outcome.reject,
            char_inst_id = outcome.char_inst_id,
            target_skill = outcome.target_skill,
            settled_level = outcome.settled_level,
            wisdom_points = outcome.wisdom_points,
            "completeUpgradeSpecialization"
        );
        if !outcome.applied {
            return Err(dtnext_rules::RuleError::bad_request("没有可领取的专精训练，请刷新训练室").into());
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::complete_upgrade_specialization_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }
}
