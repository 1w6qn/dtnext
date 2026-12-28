use super::*;
use crate::player_ops::battle::NativeQuestAssist;
use continuous::AutoDeploy;
use dtnext_rules::ext::{ext_get, ext_set, ext_write};
use dtnext_rules::{BattleStartOptions, StandardBattleStartOutcome as Outcome};
use serde_json::json;

mod receipt;

pub(crate) struct StartEntry<'a> {
    pub stage: &'a str,
    pub start_ts: Option<i64>,
    pub squad: &'a Value,
    pub options: BattleStartOptions<'a>,
    pub provider_uid: Option<&'a str>,
    pub provider_is_friend: bool,
    pub native_assist: Option<&'a NativeQuestAssist>,
    pub six_star_tags: Option<&'a [String]>,
    pub act24_id: Option<&'a str>,
    pub auto_deploy: Option<AutoDeploy>,
}

impl ShardWorker {
    pub(crate) fn quest_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        mut entry: StartEntry<'_>,
    ) -> ShardResult {
        let package = self.resources.package.clone();
        let battle_id = training_battle_id(now, uid);
        entry.stage = entry.stage.trim();
        entry.start_ts = entry.start_ts.filter(|ts| *ts > 0);
        let start_key = entry.receipt_key();
        if let Some(key) = &start_key {
            if let Some(reply) = self.previous_quest_start(uid, &entry, key)? {
                return Ok(reply);
            }
        }
        let mut prepared = self.prepare_quest_start(uid, &entry)?;
        let outcome = entry.start(&mut prepared, package.as_deref(), now, &battle_id)?;
        if outcome.result == 0 {
            entry.record_start(&mut prepared, uid, package.as_deref(), &outcome)?;
        }
        let battle_id = serde_json::to_vec(&outcome.battle_id)?;
        let act24 = entry.act24_id.is_some();
        let reply = if outcome.result == 0 {
            let reply = entry.success_reply(&mut prepared, &outcome, &battle_id, start_key)?;
            let operation = activity::start_operation(
                &outcome.stage_id,
                package.as_deref(),
                now,
                entry.options.is_retro,
                entry.auto_deploy.is_some(),
                act24,
            );
            let write = PlayerWrite::new(now, operation, AppendDurability::Flush)
                .with_battle(BattleTrace::start(&outcome, entry.auto_deploy));
            let phase = Ready { write, counter: None };
            QuestBattle { uid, now, candidate: prepared, phase }.commit(self)?;
            reply
        } else {
            Self::start_reply(
                &outcome,
                &battle_id,
                act24,
                &self.take_player_delta_part(uid)?,
            )
        };
        tracing::info!(
            stage_id = entry.stage,
            result = outcome.result,
            "quest battleStart"
        );
        Ok(reply)
    }

    fn prepare_quest_start(
        &mut self,
        uid: &str,
        entry: &StartEntry<'_>,
    ) -> ShardResult<PlayerState> {
        if entry.stale_assist() {
            return Err(
                RuleError::bad_request("助战栏位、关系或练度已变化，请刷新列表重新选择").into(),
            );
        }
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if let Some(build) = entry.native_assist.and_then(|a| a.build.as_ref()) {
            if dtnext_rules::battle::squad_char_stats(&mut player.player, entry.squad)
                .iter()
                .any(|(id, _, _)| *id == build.base)
            {
                return Err(RuleError::bad_request("与本次编队干员重复，请重新选择助战").into());
            }
        }
        Ok(player.player.fork())
    }
}

fn rejected() -> Outcome {
    Outcome {
        result: 1,
        ..Default::default()
    }
}

impl StartEntry<'_> {
    fn stale_assist(&self) -> bool {
        self.native_assist.is_some_and(|assist| assist.stale)
    }

    fn start(
        &self,
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
        battle_id: &str,
    ) -> ShardResult<Outcome> {
        if let Some(id) = self.act24_id {
            let package = package.ok_or_else(|| ShardError::unavailable("狩猎活动内容包不可用"))?;
            dtnext_rules::act24side::check_battle_start(
                state,
                package,
                now,
                id,
                self.stage,
                self.options.is_replay,
            )?;
        } else if dtnext_rules::act24side::is_stage(self.stage) {
            return Err(RuleError::bad_request("请使用狩猎活动战斗入口").into());
        }
        let outcome = if let Some(tags) = self.six_star_tags.filter(|tags| !tags.is_empty()) {
            if self.auto_deploy.is_some() || self.act24_id.is_some() {
                return Ok(rejected());
            }
            dtnext_rules::battle::six_star_battle_start(
                state,
                package,
                now,
                self.stage,
                &self.options,
                self.squad,
                battle_id,
                tags,
            )?
        } else if let Some(mode) = self.auto_deploy {
            continuous::start(
                state,
                package,
                now,
                self.stage,
                &self.options,
                self.squad,
                battle_id,
                mode,
            )?
        } else {
            dtnext_rules::standard_battle_start(
                state,
                package,
                now,
                self.stage,
                &self.options,
                self.squad,
                battle_id,
            )?
        };
        Ok(outcome)
    }

    fn record_start(
        &self,
        state: &mut PlayerState,
        uid: &str,
        package: Option<&Package>,
        outcome: &Outcome,
    ) -> ShardResult<()> {
        if let (Some(id), Some(package)) = (self.act24_id, package) {
            dtnext_rules::act24side::prepare_battle(
                state,
                package,
                id,
                &outcome.stage_id,
                self.options.is_replay,
            )?;
        }
        set_pending(state, "entry", json!("quest"))?;
        if let Some(provider) = self
            .provider_uid
            .filter(|value| !value.is_empty() && *value != uid)
        {
            set_pending(state, "providerUid", json!(provider))?;
            set_pending(state, "providerIsFriend", json!(self.provider_is_friend))?;
        }
        if let Some(tags) = self.six_star_tags {
            set_pending(state, "sixStarTags", json!(tags))?;
        }
        Ok(())
    }
}

fn set_pending(state: &mut PlayerState, field: &str, value: Value) -> ShardResult<()> {
    ext_set(state, &["battle", "pendingBattle", field], value)?;
    Ok(())
}
