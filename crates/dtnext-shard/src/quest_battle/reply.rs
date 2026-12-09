use super::*;
use crate::activities::{
    push,
    side_story::{act24side, act29side, act35side, act36side, act38side, act44side, act46side, act55side},
};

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

    pub(super) fn quest_finish_reply(
        &mut self,
        uid: &str,
        entry: &FinishEntry<'_>,
        continued: Option<continuous::Continued>,
        mut outcome: StandardBattleFinishOutcome,
        activities: BattleActivities,
        activity_notices: Vec<Value>,
    ) -> ShardResult {
        if entry.continuing {
            return match continued {
                Some(receipt) => {
                    self.quest_continue_reply(uid, &receipt.battle_id, receipt.ap_fail_return, None)
                }
                None => self.quest_continue_reply(uid, "", 0, None),
            };
        }
        tracing::info!(
            stage_id = outcome.stage_id.as_deref().unwrap_or(""),
            applied = outcome.applied,
            result = outcome.result,
            complete_state = outcome.complete_state,
            "quest battleFinish"
        );
        let push_message = Self::quest_finish_push(&mut outcome, activities, activity_notices)?;
        if let Some(id) = entry.act24_id {
            let part = self.tower_part(uid);
            let push_message =
                act24side::with_unlock_push(push_message, id, &outcome.act24side.unlocked_tools)?;
            let regular = Self::granted_items_json(&outcome.act24side.regular)?;
            let first = Self::granted_items_json(&outcome.act24side.first)?;
            let meal = Self::granted_items_json(&outcome.act24side.meal)?;
            let ticket_refund = outcome
                .item_return
                .as_ref()
                .map(|item| serde_json::to_vec(&[item.to_json()]))
                .transpose()
                .map_err(|error| ShardError::internal(error.to_string()))?;
            return Self::tower_bytes(response::act24side_battle_finish_body(
                outcome.result,
                outcome.ap_fail_return,
                ticket_refund.as_deref(),
                &serde_json::to_vec(&outcome.exp_scale).unwrap_or_default(),
                &serde_json::to_vec(&outcome.gold_scale).unwrap_or_default(),
                &Self::granted_items_json(&outcome.rewards)?,
                &Self::granted_items_json(&outcome.first_rewards)?,
                &serde_json::to_vec(&outcome.unlock_stages).unwrap_or_default(),
                &Self::granted_items_json(&outcome.unusual_rewards)?,
                &Self::granted_items_json(&outcome.additional_rewards)?,
                &Self::granted_items_json(&outcome.furniture_rewards)?,
                b"[]",
                false,
                b"[]",
                push_message.as_deref(),
                &regular,
                &first,
                &meal,
                part.as_bytes(),
            ));
        }
        self.quest_finish_receipt(uid, &outcome, push_message.as_deref(), None)
    }

    fn quest_finish_push(
        outcome: &mut StandardBattleFinishOutcome,
        activities: BattleActivities,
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
            push::append_encoded(push_message, activities.volcano_unlocks)?;
        let push_message = act38side::with_unlock_push(push_message, &outcome.firework_unlocks)?;
        let push_message =
            act44side::with_unlock_push(push_message, outcome.informant_unlock.as_deref())?;
        let mut activity_push = activity_notices;
        activity_push.extend(std::mem::take(&mut outcome.tarot.push));
        activity_push.extend(std::mem::take(&mut outcome.lone_trail_push));
        activity_push.extend(std::mem::take(&mut outcome.gunsmith_push));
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
        act36side::with_unlock_push(push_message, &outcome.act36side_unlock)
    }

    pub(super) fn quest_reply_delta(&mut self, uid: &str, cached: Option<&str>) -> String {
        let player = self.players.get_mut(uid).expect("quest player was loaded");
        cached
            .filter(|delta| {
                dtnext_json::from_str::<Value>(delta).is_ok_and(|body| {
                    receipt::cached_delta_current(&mut player.player, &body["playerDataDelta"])
                })
            })
            .and_then(player::delta_part)
            .unwrap_or_else(|| player.take_delta_part())
    }

    pub(super) fn quest_continue_reply(
        &mut self,
        uid: &str,
        battle_id: &str,
        ap_fail_return: i64,
        cached_delta: Option<&str>,
    ) -> ShardResult {
        let part = self.quest_reply_delta(uid, cached_delta);
        let id = serde_json::to_vec(battle_id)
            .map_err(|error| ShardError::internal(error.to_string()))?;
        Self::tower_bytes(response::quest_battle_continue_body(
            i64::from(!battle_id.is_empty()),
            &id,
            ap_fail_return,
            part.as_bytes(),
        ))
    }

    pub(super) fn quest_finish_receipt(
        &mut self,
        uid: &str,
        outcome: &dtnext_rules::StandardBattleFinishOutcome,
        push_message: Option<&[u8]>,
        cached_delta: Option<&str>,
    ) -> ShardResult {
        let part = self.quest_reply_delta(uid, cached_delta);
        Self::tower_bytes(Self::quest_finish_receipt_bytes(
            outcome,
            push_message,
            &part,
        )?)
    }

    pub(super) fn quest_finish_receipt_bytes(
        outcome: &dtnext_rules::StandardBattleFinishOutcome,
        push_message: Option<&[u8]>,
        part: &str,
    ) -> Result<Vec<u8>, ShardError> {
        let exp_scale = serde_json::to_vec(&outcome.exp_scale).unwrap_or_default();
        let gold_scale = serde_json::to_vec(&outcome.gold_scale).unwrap_or_default();
        let unlock_stages = serde_json::to_vec(&outcome.unlock_stages).unwrap_or_default();
        let ticket_refund = outcome
            .item_return
            .as_ref()
            .map(|item| serde_json::to_vec(&[item.to_json()]))
            .transpose()
            .map_err(|error| ShardError::internal(error.to_string()))?;
        Ok(response::quest_battle_finish_body(
            outcome.result,
            outcome.ap_fail_return,
            ticket_refund.as_deref(),
            &exp_scale,
            &gold_scale,
            &Self::granted_items_json(&outcome.rewards)?,
            &Self::granted_items_json(&outcome.first_rewards)?,
            &unlock_stages,
            &Self::granted_items_json(&outcome.unusual_rewards)?,
            &Self::granted_items_json(&outcome.additional_rewards)?,
            &Self::granted_items_json(&outcome.furniture_rewards)?,
            b"[]",
            false,
            b"[]",
            push_message,
            part.as_bytes(),
        ))
    }

    fn quest_battle_finish_shell(&mut self, uid: &str, result: i64, act24: bool) -> ShardResult {
        let part = self.tower_part(uid);
        if act24 {
            return Self::tower_bytes(response::act24side_battle_finish_body(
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
            ));
        }
        Self::tower_bytes(response::quest_battle_finish_body(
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
            part.as_bytes(),
        ))
    }
}
