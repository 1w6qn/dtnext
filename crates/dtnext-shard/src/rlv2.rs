use crate::commit::PlayerRequest;
use crate::persist::*;
use crate::player_ops::rlv2::Rlv2Rogue4Command;
use dtnext_rules::rlv2::context as rogue_context;
use dtnext_rules::rlv2::inspection::{Action, Observation};
use dtnext_rules::rlv2::PushSnapshot;
use super::*;

#[derive(Clone, Copy)]
enum PushPolicy {
    Skip,
    Transition,
    Version,
}

pub(super) struct Effects<'a> {
    pushes: PushPolicy,
    observation: Option<(Action, Option<&'a str>)>,
}

impl<'a> Effects<'a> {
    pub(super) const PLAIN: Self = Self { pushes: PushPolicy::Skip, observation: None };
    pub(super) const PUSHES: Self = Self { pushes: PushPolicy::Transition, observation: None };
    pub(super) const PUSH_ON_CHANGE: Self = Self { pushes: PushPolicy::Version, observation: None };

    pub(super) fn observe(self, action: Action, selected: Option<&'a str>) -> Self {
        Self { observation: Some((action, selected)), ..self }
    }
}

// 规则的变化标志只控制补充推送，旅程仍按玩家版本变化独立记录。
pub(super) struct TransitionReply(pub bool, pub ShardReply);

impl From<ShardReply> for TransitionReply {
    fn from(reply: ShardReply) -> Self {
        Self(true, reply)
    }
}

pub(super) fn require_package(package: Option<&Package>) -> ShardResult<&Package> {
    package.ok_or_else(|| ShardError::unavailable("内容包未加载，无法处理集成战略请求"))
}

impl PlayerRequest<'_> {
    pub(super) fn commit_rlv2<R: Into<TransitionReply>>(
        self,
        effects: Effects<'_>,
        action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult<R>,
    ) -> ShardResult {
        let now = self.now();
        self.commit_action(|player, package| {
            let package = require_package(package)?;
            let snapshot = match effects.pushes {
                PushPolicy::Skip => None,
                _ => PushSnapshot::capture(&mut player.player),
            };
            let observation = effects.observation.map(|(kind, selected)| {
                (Observation::capture(&mut player.player), kind, selected)
            });
            let version = player.player.version();
            let TransitionReply(transition, reply) = action(player, package)?.into();
            let changed = player.player.version() != version;
            if let Some((before, kind, selected)) = observation.filter(|_| changed) {
                before.record(&mut player.player, &package.content_hash, now, kind, selected)?;
            }
            let push = match effects.pushes {
                PushPolicy::Skip => false,
                PushPolicy::Transition => transition,
                PushPolicy::Version => changed,
            };
            match snapshot {
                Some(snapshot) if push => attach_transition_pushes(reply, snapshot, &mut player.player, package),
                _ => Ok(reply),
            }
        })
    }
}

impl ShardWorker {
    pub(super) fn rlv2_copper(
        &mut self,
        uid: &str,
        now: i64,
        command: dtnext_rules::rlv2::CopperCommand,
    ) -> ShardResult {
        use dtnext_rules::rlv2::CopperCommand;

        self.request(uid, now, OP_RLV2_COPPER).commit_rlv2(Effects::PUSHES,
            |player, package| {
                let draw = dtnext_rules::rlv2::copper_command(&mut player.player, &rogue_context(package), now, &command)?;
                let part = player.take_delta_part();
                let delta = part.as_bytes();
                let bytes = match command {
                    CopperCommand::Redraw { .. } => {
                        let copper = serde_json::to_vec(&draw.copper)?;
                        let divine = serde_json::to_vec(&draw.divine_event_id)?;
                        let reasons = serde_json::to_vec(&draw.hit_reason)?;
                        let exchange = serde_json::to_vec(&draw.exchange_info)?;
                        response::rlv2_copper_redraw_body(None, &copper, &divine, &reasons, &exchange, delta)
                    }
                    CopperCommand::ConfirmDraw => response::rlv2_copper_confirm_draw_body(None, delta),
                    CopperCommand::Change { .. } => response::rlv2_copper_change_body(None, delta),
                    CopperCommand::Gild { .. } => response::rlv2_copper_gild_body(None, delta),
                };
                Ok(ShardReply::plain(bytes))
            })
    }

    pub(super) fn rlv2_create_game(
        &mut self,
        uid: &str,
        now: i64,
        theme: &str,
        mode: &str,
        mode_grade: i64,
        predefined_id: Option<&str>,
        activity_id: Option<&str>,
    ) -> ShardResult {
        let args = dtnext_rules::rlv2::CreateGameArgs {
            theme: theme.to_string(),
            mode: mode.to_string(),
            mode_grade,
            predefined_id: predefined_id.map(str::to_string),
            activity_id: activity_id.map(str::to_string),
        };
        let reply = self.request(uid, now, OP_RLV2_CREATE_GAME).commit_rlv2(
            Effects::PLAIN.observe(Action::Start, None),
            |player, package| {
                let custom = package.allows_custom_rlv2_rules()
                    .then(|| package.rule_input::<dtnext_rules::rlv2::catalog::Catalog>())
                    .flatten().map(|catalog| catalog.custom_inputs());
                let map_config = custom.and_then(|inputs| inputs.maps.for_theme(theme));
                let pool_config = custom.and_then(|inputs| inputs.pools.for_theme(theme));
                let pushes = dtnext_rules::rlv2::create_game(
                    &mut player.player,
                    &rogue_context(package),
                    now,
                    &args,
                    map_config,
                    pool_config,
                )?;
                player.json_delta_reply(&pushes, response::rlv2_create_game_body)
            },
        )?;
        tracing::info!(theme, mode, mode_grade, "rlv2 createGame");
        Ok(reply)
    }

    pub(super) fn rlv2_move_and_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        to: &serde_json::Value,
        stage_id: Option<&str>,
        squad: &serde_json::Value,
    ) -> ShardResult {
        let queued = to.is_null().then(|| stage_id.unwrap_or_default());
        let effects = if queued.is_some() {
            Effects::PLAIN
        } else {
            Effects::PUSHES.observe(Action::EnterBattle, None)
        };
        self.request(uid, now, OP_RLV2_MOVE_AND_BATTLE_START).commit_rlv2(effects, |player, package| {
            let battle_id = if let Some(stage_id) = queued {
                let before = Observation::capture(&mut player.player);
                let id = dtnext_rules::rlv2::start_queued_battle(
                    &mut player.player, package, now, stage_id, squad,
                )?;
                before.record(&mut player.player, &package.content_hash, now, Action::EnterBattle, Some(stage_id))?;
                id
            } else {
                let id = dtnext_rules::rlv2::move_and_battle_start(
                    &mut player.player, &rogue_context(package), now, to, squad,
                )?;
                tracing::info!(battle_id = %id, "rlv2 moveAndBattleStart");
                id
            };
            player.json_delta_reply(&battle_id, |id, delta| {
                response::rlv2_move_and_battle_start_body(None, id, delta)
            })
        })
    }

    pub(super) fn rlv2_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: &str,
        sky_snapshot: Option<&str>,
    ) -> ShardResult {
        self.request(uid, now, OP_RLV2_BATTLE_FINISH).commit_rlv2(Effects::PUSHES,
            |player, package| {
                let before = Observation::capture(&mut player.player);
                let (report, finish) = dtnext_rules::rlv2::battle_finish_with_data(
                    &mut player.player, &rogue_context(package), now, data, sky_snapshot,
                )?;
                before.record(&mut player.player, &package.content_hash, now,
                    if finish.victory { Action::Victory } else { Action::Defeat }, None)?;
                tracing::info!(
                    complete_state = report.complete_state, victory = finish.victory,
                    final_battle = finish.final_battle, "rlv2 battleFinish"
                );
                player.json_delta_reply(&finish.push_messages, response::rlv2_battle_finish_body)
            })
    }

    /// 委托报酬必须与清理当前局一起提交。
    pub(super) fn rlv2_game_settle(&mut self, uid: &str, now: i64) -> ShardResult {
        self.request(uid, now, OP_RLV2_GAME_SETTLE).commit_rlv2(
            Effects::PLAIN.observe(Action::Finish, None),
            |staged, package| {
                let theme = staged.player.get(&["rlv2", "current", "game", "theme"])
                    .and_then(|value| value.as_str().map(str::to_string));
                let outer_before = theme.as_deref()
                    .and_then(|theme| staged.player.get(&["rlv2", "outer", theme]))
                    .unwrap_or_else(|| serde_json::json!({}));
                let outcome = dtnext_rules::rlv2::settle::game_settle(&mut staged.player, &rogue_context(package), now)?;
                let mut outer = dtnext_rules::rlv2::settle::build_settle_outer(
                    &outer_before, &outcome.outer, outcome.mission_samples, outcome.relic_samples,
                );
                if !outcome.sp_operator_info.is_empty() {
                    outer["spOperatorInfo"] = serde_json::Value::Array(outcome.sp_operator_info);
                }
                let game_bytes = serde_json::to_vec(&outcome.game)?;
                let outer_bytes = serde_json::to_vec(&outer)?;
                let push = dtnext_rules::rlv2::newly_unlocked_challenge(
                    &outcome.theme, &outer_before, &outcome.outer,
                ).map(|event| serde_json::to_vec(&[event])).transpose()?;
                let forced: [&[&str]; 2] = [
                    &["rlv2", "current"],
                    &["rlv2", "outer", outcome.theme.as_str()],
                ];
                let part = staged.take_delta_part_with_forced(&forced);
                Ok(ShardReply::plain(response::rlv2_game_settle_body(
                    &game_bytes, &outer_bytes, part.as_bytes(), push.as_deref(),
                )))
            },
        )
    }

    pub(super) fn rlv2_rogue_4_request(
        &mut self,
        uid: &str,
        now: i64,
        command: Rlv2Rogue4Command,
    ) -> ShardResult {
        use dtnext_rules::rlv2;

        self.request(uid, now, OP_RLV2_ROGUE_4).commit_rlv2(Effects::PUSHES,
            |staged, package| {
                let state = &mut staged.player;
                let (result, encode): (_, fn(Option<&[u8]>, &[u8]) -> Vec<u8>) = match command {
                    Rlv2Rogue4Command::LoseFragment { fragment_index } => (
                        rlv2::lose_fragment(state, package, now, &fragment_index),
                        response::rlv2_lose_fragment_body,
                    ),
                    Rlv2Rogue4Command::UseInspiration { fragment_index } => (
                        rlv2::use_inspiration(state, package, now, &fragment_index),
                        response::rlv2_use_inspiration_body,
                    ),
                    Rlv2Rogue4Command::SetTroopCarry { troop_carry } => (
                        rlv2::set_troop_carry(state, package, now, &troop_carry),
                        response::rlv2_set_troop_carry_body,
                    ),
                    Rlv2Rogue4Command::Alchemy {
                        leave,
                        fragment_index,
                    } => (
                        rlv2::alchemy(state, &rogue_context(package), now, leave, &fragment_index),
                        response::rlv2_alchemy_body,
                    ),
                    Rlv2Rogue4Command::AlchemyReward { index } => (
                        rlv2::alchemy_reward(state, &rogue_context(package), now, index),
                        response::rlv2_alchemy_reward_body,
                    ),
                    Rlv2Rogue4Command::UpgradeNode { node_type } => (
                        rlv2::upgrade_node(state, package, now, &node_type),
                        response::rlv2_upgrade_node_body,
                    ),
                };
                let pushes = result?;
                let pushes = rlv2_optional_push_bytes(&pushes)?;
                Ok(staged.delta_reply(|delta| encode(pushes.as_deref(), delta)))
            })
    }

    pub(super) fn rlv2_grid_zone_move_and_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        route: &serde_json::Value,
        stage_id: &str,
        squad: &serde_json::Value,
    ) -> ShardResult {
        let battle_id = training_battle_id(now, uid);
        self.request(uid, now, OP_RLV2_GRID_ZONE_MOVE_AND_BATTLE_START).commit_rlv2(
            Effects::PUSHES.observe(Action::EnterBattle, Some(stage_id)),
            move |player, package| {
                let pushes = dtnext_rules::rlv2::grid_move_and_battle_start(
                    &mut player.player,
                    &rogue_context(package),
                    now,
                    route,
                    stage_id,
                    squad,
                    &battle_id,
                )?;
                let part = player.take_delta_part();
                let battle_id_bytes = serde_json::to_vec(&battle_id)?;
                Ok(ShardReply::plain(response::rlv2_grid_zone_move_and_battle_start_body(
                    &serde_json::to_vec(&pushes)?,
                    0,
                    &battle_id_bytes,
                    false,
                    0,
                    false,
                    false,
                    part.as_bytes(),
                )))
            },
        )
    }
}

/// 把补充推送并入同一个成功响应，状态与日志均不依赖此表现层消息。
fn attach_transition_pushes(
    mut reply: ShardReply,
    snapshot: PushSnapshot,
    state: &mut dtnext_state::PlayerState,
    package: &Package,
) -> ShardResult {
    let additions = snapshot.after(state, package, || {
        #[derive(serde::Deserialize)]
        struct Envelope {
            #[serde(rename = "pushMessage")]
            pushes: Option<Vec<serde_json::Value>>,
        }
        serde_json::from_slice::<Envelope>(&reply.bytes).map(|body| body.pushes.unwrap_or_default())
    })?;
    reply.attach_pushes(additions, true)?;
    Ok(reply)
}

pub(super) fn rlv2_optional_push_bytes(pushes: &[serde_json::Value]) -> serde_json::Result<Option<Vec<u8>>> {
    (!pushes.is_empty()).then(|| serde_json::to_vec(pushes)).transpose()
}
