use super::*;
use crate::combat::FinishFields;
use serde_json::json;

// 提交前编码所有可能失败的字段。战后刷新仍需参与本次 delta，因此最后才拼装信封。
pub(super) enum FinishReply {
    Continue { result: i64, id: Vec<u8>, ap_fail_return: i64 },
    Finish {
        fields: FinishFields,
        ticket_refund: Option<Vec<u8>>,
        extra: Option<Vec<u8>>,
        hunt: Option<[Vec<u8>; 3]>,
    },
}

impl FinishReply {
    fn continuation(battle_id: &str, ap_fail_return: i64) -> ShardResult<Self> {
        Ok(Self::Continue {
            result: i64::from(!battle_id.is_empty()),
            id: serde_json::to_vec(battle_id)?,
            ap_fail_return,
        })
    }

    pub(super) fn prepare(
        entry: &FinishEntry<'_>,
        continued: Option<continuous::Continued>,
        outcome: &StandardBattleFinishOutcome,
    ) -> ShardResult<Self> {
        if entry.continuing {
            return match continued {
                Some(receipt) => Self::continuation(&receipt.battle_id, receipt.ap_fail_return),
                None => Self::continuation("", 0),
            };
        }
        let (hunt, extra) = if entry.act24_id.is_some() {
            let rewards = &outcome.act24side;
            (Some([
                serde_json::to_vec(&rewards.regular)?,
                serde_json::to_vec(&rewards.first)?,
                serde_json::to_vec(&rewards.meal)?,
            ]), None)
        } else {
            (None, outcome.six_star_extra.as_ref().map(serde_json::to_vec).transpose()?)
        };
        Ok(Self::Finish {
            fields: FinishFields::encode(outcome)?,
            ticket_refund: outcome.item_return.as_ref().map(|item| serde_json::to_vec(&[item])).transpose()?,
            extra,
            hunt,
        })
    }

    pub(super) fn body(&self, push_message: Option<&[u8]>, part: &str) -> Vec<u8> {
        match self {
            Self::Continue { result, id, ap_fail_return } => response::quest_battle_continue_body(
                *result, id, *ap_fail_return, part.as_bytes(),
            ),
            Self::Finish {
                fields, ticket_refund,
                hunt: Some([regular, first, meal]), ..
            } => response::act24side_battle_finish_body(
                fields.result,
                fields.ap_fail_return,
                ticket_refund.as_deref(),
                &fields.exp_scale,
                &fields.gold_scale,
                &fields.rewards,
                &fields.first_rewards,
                &fields.unlock_stages,
                &fields.unusual_rewards,
                &fields.additional_rewards,
                &fields.furniture_rewards,
                b"[]",
                false,
                b"[]",
                push_message,
                regular,
                first,
                meal,
                part.as_bytes(),
            ),
            Self::Finish { fields, ticket_refund, extra, hunt: None } => response::quest_battle_finish_body(
                fields.result,
                fields.ap_fail_return,
                ticket_refund.as_deref(),
                &fields.exp_scale,
                &fields.gold_scale,
                &fields.rewards,
                &fields.first_rewards,
                &fields.unlock_stages,
                &fields.unusual_rewards,
                &fields.additional_rewards,
                &fields.furniture_rewards,
                b"[]",
                false,
                b"[]",
                push_message,
                extra.as_deref(),
                part.as_bytes(),
            ),
        }
    }
}

impl ShardWorker {
    pub(super) fn reject_quest_finish(
        &mut self,
        uid: &str,
        entry: &FinishEntry<'_>,
    ) -> ShardResult {
        if entry.continuing {
            self.quest_continue_reply(uid, "", 0, None)
        } else {
            let reply = FinishReply::Finish {
                fields: FinishFields::rejected(),
                ticket_refund: None,
                extra: None,
                hunt: entry.act24_id.map(|_| std::array::from_fn(|_| b"[]".to_vec())),
            };
            let delta = self.take_player_delta_part(uid);
            Ok(ShardReply::plain(reply.body(None, &delta)))
        }
    }

    pub(super) fn quest_finish_messages(
        act24_id: Option<&str>,
        outcome: &mut StandardBattleFinishOutcome,
        activities: &mut BattleActivities,
        activity_notices: Vec<Value>,
    ) -> Vec<Value> {
        let mut messages = Vec::new();
        messages.extend(push::equipment_mission(&outcome.equip_missions));
        messages.extend(push::activity_unlock("act46sideOuterOpen", activities.outer_open.as_deref()));
        push::append_stage_unlocks(
            &mut messages,
            outcome.carving_unlock.as_deref(),
            &outcome.newspaper_unlocks,
            std::mem::take(&mut activities.volcano_unlocks),
            &outcome.firework_unlocks,
            outcome.informant_unlock.as_deref(),
        );
        messages.extend(activity_notices);
        messages.append(&mut outcome.tarot.push);
        messages.append(&mut outcome.activity_push);
        messages.append(&mut outcome.act45side_push);
        messages.extend(outcome.arkodc_push.take());
        for (domain, traps) in [
            (dtnext_rules::act32side::ID, &outcome.trap_unlocks),
            (dtnext_rules::act46side::TRAP_DOMAIN, &outcome.snow_trap_unlocks),
        ] {
            messages.extend(traps.iter().map(|trap| json!({
                "path": "templateTrapUnlock",
                "payload": {"domainId": domain, "trapId": trap.id, "isFirst": trap.is_first},
            })));
        }
        messages.extend(push::activity_unlock("act29sideUnlockSystem", outcome.tuning_unlock.as_deref()));
        if !outcome.act36side_unlock.is_empty() {
            messages.push(json!({"path": "act36sideUnlockHandBook", "payload": outcome.act36side_unlock}));
        }
        if let Some(id) = act24_id {
            messages.extend(outcome.act24side.unlocked_tools.iter().map(|tool| json!({
                "path": "act24sideUnlockTool",
                "payload": {"activityId": id, "toolId": tool},
            })));
        }
        messages
    }

    pub(super) fn quest_reply_delta<'a>(&mut self, uid: &str, cached: Option<&'a str>) -> std::borrow::Cow<'a, str> {
        let player = self.players.get_mut(uid).expect("quest player was loaded");
        cached
            .filter(|delta| {
                dtnext_json::from_str::<Value>(delta).is_ok_and(|body| {
                    receipt::cached_delta_current(&mut player.player, &body["playerDataDelta"])
                })
            })
            .and_then(player::delta_fields_from_envelope)
            .map(std::borrow::Cow::Borrowed)
            .unwrap_or_else(|| std::borrow::Cow::Owned(player.take_delta_part()))
    }

    pub(super) fn quest_continue_reply(
        &mut self,
        uid: &str,
        battle_id: &str,
        ap_fail_return: i64,
        cached_delta: Option<&str>,
    ) -> ShardResult {
        let reply = FinishReply::continuation(battle_id, ap_fail_return)?;
        let part = self.quest_reply_delta(uid, cached_delta);
        Ok(ShardReply::plain(reply.body(None, &part)))
    }
}
