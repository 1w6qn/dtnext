use super::*;
use crate::combat::FinishFields;
use crate::activities::{
    push,
    side_story::{act24side, act29side, act35side, act36side, act38side, act44side, act46side, act55side},
};

// 提交前编码所有可能失败的字段。战后刷新仍需参与本次 delta，因此最后才拼装信封。
pub(super) enum FinishReply {
    Continue { result: i64, id: Vec<u8>, ap_fail_return: i64 },
    Finish {
        result: i64,
        ap_fail_return: i64,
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
            result: outcome.result,
            ap_fail_return: outcome.ap_fail_return,
            fields: FinishFields::encode(outcome)?,
            ticket_refund: FinishFields::item_return(outcome)?,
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
                result, ap_fail_return, fields, ticket_refund,
                hunt: Some([regular, first, meal]), ..
            } => response::act24side_battle_finish_body(
                *result,
                *ap_fail_return,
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
            Self::Finish { result, ap_fail_return, fields, ticket_refund, extra, hunt: None } => response::quest_battle_finish_body(
                *result,
                *ap_fail_return,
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
            self.quest_battle_finish_shell(uid, 1, entry.act24_id.is_some())
        }
    }

    pub(super) fn quest_finish_push(
        act24_id: Option<&str>,
        outcome: &mut StandardBattleFinishOutcome,
        activities: &mut BattleActivities,
        activity_notices: Vec<Value>,
    ) -> Result<Option<Vec<u8>>, ShardError> {
        let push_message = act46side::with_outer_open_push(
            Self::equipment_mission_push(&outcome.equip_missions),
            activities.outer_open.as_deref(),
        )?;
        let push_message =
            act35side::with_unlock_push(push_message, outcome.carving_unlock.as_deref())?;
        let push_message = act55side::with_unlock_push(push_message, &outcome.newspaper_unlocks)?;
        let push_message =
            push::append_encoded(push_message, std::mem::take(&mut activities.volcano_unlocks))?;
        let push_message = act38side::with_unlock_push(push_message, &outcome.firework_unlocks)?;
        let push_message =
            act44side::with_unlock_push(push_message, outcome.informant_unlock.as_deref())?;
        let mut activity_push = activity_notices;
        activity_push.extend(std::mem::take(&mut outcome.tarot.push));
        activity_push.extend(std::mem::take(&mut outcome.activity_push));
        activity_push.extend(std::mem::take(&mut outcome.act45side_push));
        activity_push.extend(outcome.arkodc_push.take());
        activity_push.extend(outcome.trap_unlocks.iter().map(|trap| serde_json::json!({
            "path": "templateTrapUnlock",
            "payload": {"domainId": dtnext_rules::act32side::ID, "trapId": &trap.id, "isFirst": trap.is_first},
        })));
        activity_push.extend(outcome.snow_trap_unlocks.iter().map(|trap| serde_json::json!({
            "path": "templateTrapUnlock",
            "payload": {"domainId": dtnext_rules::act46side::TRAP_DOMAIN, "trapId": &trap.id, "isFirst": trap.is_first},
        })));
        let push_message = push::append_encoded(push_message, activity_push)?;
        let push_message =
            act29side::with_unlock_push(push_message, outcome.tuning_unlock.as_deref())?;
        let push = act36side::with_unlock_push(push_message, &outcome.act36side_unlock)?;
        match act24_id {
            Some(id) => act24side::with_unlock_push(push, id, &outcome.act24side.unlocked_tools),
            None => Ok(push),
        }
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

    fn quest_battle_finish_shell(&mut self, uid: &str, result: i64, act24: bool) -> ShardResult {
        let part = self.take_player_delta_part(uid);
        if act24 {
            return Ok(ShardReply::plain(response::act24side_battle_finish_body(
                result,
                0,
                None,
                b"0",
                b"0",
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                false,
                b"[]",
                None,
                b"[]",
                b"[]",
                b"[]",
                part.as_bytes(),
            )));
        }
        Ok(ShardReply::plain(response::quest_battle_finish_body(
            result,
            0,
            None,
            b"0",
            b"0",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            false,
            b"[]",
            None,
            None,
            part.as_bytes(),
        )))
    }
}
