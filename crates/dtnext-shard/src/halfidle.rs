use dtnext_rules::halfidle::{self, Action, Upgrade};
use serde_json::to_vec;

use super::{persist, random_battle_id, response, ShardError, ShardReply, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_halfidle(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_HALFIDLE, halfidle::refresh)
    }

    pub(super) fn halfidle_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        action: Action,
    ) -> ShardResult {
        self.commit_event_request(uid, now, persist::OP_HALFIDLE, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("次生预案内容包不可用"))?;
            let battle_id = if matches!(action, Action::Start { .. }) {
                random_battle_id()
            } else {
                String::new()
            };
            let body = halfidle::apply(
                &mut player.player,
                package,
                now,
                activity_id,
                &action,
                rand::random(),
                &battle_id,
            )?;
            let delta = player.take_delta_part();
            let delta = delta.as_bytes();
            let field = |key: &str| encode(&body[key]);
            let number = |key: &str| body[key].as_i64().unwrap_or(0);
            let bytes = match action {
                Action::Start { .. } => {
                    response::halfidle_battle_start_body(0, &field("battleId")?, delta)
                }
                Action::Finish { .. } => response::halfidle_battle_finish_body(
                    0,
                    b"0",
                    b"0",
                    &field("firstRewards")?,
                    &field("unlockStages")?,
                    b"[]",
                    b"[]",
                    false,
                    b"{}",
                    &field("charLvUp")?,
                    number("bossState"),
                    number("progress"),
                    number("milestoneAdd"),
                    &field("items")?,
                    None,
                    delta,
                ),
                Action::RefreshProduct => response::halfidle_refresh_product_body(delta),
                Action::Harvest => response::halfidle_harvest_body(
                    number("milestoneAdd"),
                    &field("items")?,
                    None,
                    delta,
                ),
                Action::UnlockTech(_) => response::halfidle_unlock_tech_body(
                    &field("items")?,
                    &field("traps")?,
                    None,
                    delta,
                ),
                Action::RecruitNormal { .. } => response::halfidle_recruit_normal_body(
                    &field("newChar")?,
                    &field("oldChar")?,
                    number("ticketCount"),
                    delta,
                ),
                Action::RecruitDirect { .. } => {
                    response::halfidle_recruit_direct_body(&field("charId")?, delta)
                }
                Action::Upgrade { kind, .. } => {
                    let character = field("charId")?;
                    match kind {
                        Upgrade::Level => response::halfidle_upgrade_char_body(
                            &character,
                            number("currentLvl"),
                            delta,
                        ),
                        Upgrade::Skill => response::halfidle_upgrade_skill_body(
                            &character,
                            number("currentLvl"),
                            delta,
                        ),
                        Upgrade::Evolve => response::halfidle_evolve_char_body(
                            &character,
                            number("currentEvolvePhase"),
                            &field("item")?,
                            None,
                            delta,
                        ),
                    }
                }
                Action::ReplaceRate { .. } => response::halfidle_replace_rate_body(None, delta),
                Action::SetAssist { .. } => response::halfidle_set_assist_char_body(delta),
            };
            Ok(ShardReply::plain(bytes))
        })
    }

    pub(super) fn halfidle_claim(
        &mut self,
        uid: &str,
        now: i64,
        milestone: Option<&str>,
    ) -> ShardResult {
        self.commit_event_request(uid, now, persist::OP_HALFIDLE, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("次生预案内容包不可用"))?;
            let claimed = halfidle::claim(&mut player.player, package, now, milestone)?;
            let items = encode(&claimed.items)?;
            let delta = player.take_delta_part();
            let bytes = if milestone.is_some() {
                response::activity_reward_milestone_body(&items, None, delta.as_bytes())
            } else {
                response::activity_reward_all_milestone_body(
                    &encode(&claimed.milestones)?,
                    &items,
                    None,
                    delta.as_bytes(),
                )
            };
            Ok(ShardReply::plain(bytes))
        })
    }
}

fn encode<T: serde::Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, ShardError> {
    to_vec(value).map_err(|error| ShardError::internal(error.to_string()))
}
