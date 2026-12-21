use dtnext_rules::halfidle::{self, Action, Upgrade};
use crate::activities::response_field;
use crate::reply::required_i64;

use super::{persist, random_battle_id, response, ShardError, ShardResult, ShardWorker};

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
        self.commit_package_request(uid, now, persist::OP_HALFIDLE, "次生预案内容包不可用", |player, package| {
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
            let field = |key: &str| response_field(&body, "次生预案", key);
            let number = |key: &str| required_i64(&body, "次生预案", key);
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
                    number("bossState")?,
                    number("progress")?,
                    number("milestoneAdd")?,
                    &field("items")?,
                    None,
                    delta,
                ),
                Action::RefreshProduct => response::halfidle_refresh_product_body(delta),
                Action::Harvest => response::halfidle_harvest_body(
                    number("milestoneAdd")?,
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
                    number("ticketCount")?,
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
                            number("currentLvl")?,
                            delta,
                        ),
                        Upgrade::Skill => response::halfidle_upgrade_skill_body(
                            &character,
                            number("currentLvl")?,
                            delta,
                        ),
                        Upgrade::Evolve => response::halfidle_evolve_char_body(
                            &character,
                            number("currentEvolvePhase")?,
                            &field("item")?,
                            None,
                            delta,
                        ),
                    }
                }
                Action::ReplaceRate { .. } => response::halfidle_replace_rate_body(None, delta),
                Action::SetAssist { .. } => response::halfidle_set_assist_char_body(delta),
            };
            Ok(bytes)
        })
    }

    pub(super) fn halfidle_claim(
        &mut self,
        uid: &str,
        now: i64,
        milestone: Option<&str>,
    ) -> ShardResult {
        self.commit_package_request(uid, now, persist::OP_HALFIDLE, "次生预案内容包不可用", |player, package| {
            let claimed = halfidle::claim(&mut player.player, package, now, milestone)?;
            player.milestone_body(milestone.is_none(), &claimed.milestones, &claimed.items, &[])
        })
    }
}
