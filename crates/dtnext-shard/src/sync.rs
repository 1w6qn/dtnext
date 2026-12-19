//! 账号同步的活动刷新、WAL 提交顺序与一次性推送。

use super::*;
use crate::activities::side_story::act55side;
use crate::player_ops::sync::AccountSync;
use crate::resources::ShardResources;
use serde_json::{Value, json};

impl ShardWorker {
    fn refresh_online_activities(&mut self, uid: &str, ts: i64) -> Result<(), ShardError> {
        self.refresh_crisis_v2(uid, ts)?;
        self.refresh_wolumonde(uid, ts)?;
        self.refresh_act5d0(uid, ts)?;
        self.refresh_act5d1(uid, ts)?;
        self.refresh_act12side(uid, ts)?;
        self.refresh_act24side(uid, ts)?;
        self.refresh_act25side(uid, ts)?;
        self.refresh_act27side(uid, ts)?;
        self.refresh_act13d5(uid, ts)?;
        self.refresh_act13side(uid, ts)?;
        self.refresh_act17side(uid, ts)?;
        self.refresh_act19side(uid, ts)?;
        self.refresh_act20side(uid, ts)?;
        self.refresh_act29side(uid, ts)?;
        self.refresh_act32side(uid, ts)?;
        self.refresh_act9d0(uid, ts)?;
        self.refresh_default_activity(uid, ts)?;
        self.refresh_act21side(uid, ts)?;
        self.refresh_act3d0(uid, ts)?;
        self.refresh_act35side(uid, ts)?;
        self.refresh_act36side(uid, ts)?;
        self.refresh_act38side(uid, ts)?;
        self.refresh_act42side(uid, ts)?;
        self.refresh_act44side(uid, ts)?;
        self.refresh_act45side(uid, ts)?;
        self.refresh_act46side(uid, ts)?;
        self.refresh_act54side(uid, ts)?;
        self.refresh_story_collections(uid, ts)?;
        self.refresh_arcade(uid, ts)?;
        self.refresh_football(uid, ts)?;
        self.refresh_halfidle(uid, ts)?;
        self.refresh_mainline_bp(uid, ts)?;
        self.refresh_main_buff(uid, ts)?;
        self.refresh_mainss(uid, ts)?;
        Ok(())
    }

    fn refresh_online_modes(&mut self, uid: &str, ts: i64) -> Result<(), ShardError> {
        self.refresh_vec_break(uid, ts)?;
        self.refresh_boss_rush(uid, ts)?;
        self.refresh_act_dp(uid, ts)?;
        self.refresh_act42d0(uid, ts)?;
        self.refresh_act12d6(uid, ts)?;
        self.refresh_multiplay(uid, ts)?;
        self.refresh_multiplay_v3(uid, ts)?;
        self.refresh_multiplay_verify2(uid, ts)?;
        self.refresh_team_quest(uid, ts)?;
        self.refresh_interlock(uid, ts)?;
        self.refresh_arkodc(uid, ts)?;
        Ok(())
    }

    pub(super) fn sync_data(&mut self, uid: &str, ts: i64, accept_gzip: bool, phase_now: i64) -> ShardResult {
        // 先确保状态已物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        let state = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
        if dtnext_rules::onboarding::pending(state) && self.resources.package.is_some() {
            self.commit_user_request_checked(uid, ts, persist::OP_NEW_ROLE_SYNC, |player, package| {
                let package = package.ok_or_else(|| ShardError::internal("开局内容包不可用"))?;
                dtnext_rules::onboarding::initialize(&mut player.player, package, ts)?;
                Ok(())
            })?;
        }
        self.refresh_backflow(uid, ts, true)?;
        self.refresh_retro(uid, ts)?;
        self.refresh_sandbox_v2(uid, ts)?;
        self.refresh_sandbox_v3(uid, ts)?;
        self.refresh_online_activities(uid, ts)?;
        self.refresh_fifth_anniv(uid, ts)?;
        self.refresh_online_modes(uid, ts)?;
        self.refresh_autochess(uid, ts, phase_now)?;
        self.refresh_autochess_verify1(uid, ts)?;
        self.refresh_enemy_duel(uid, ts)?;
        self.refresh_mission_only(uid, ts)?;
        self.refresh_collection(uid, ts)?;
        self.refresh_recruit_only(uid, ts)?;
        self.refresh_float_parade(uid, ts)?;
        self.commit_account_sync(uid, ts, AccountSync::Data { accept_gzip, phase_now })
    }

    pub(super) fn sync_status(&mut self, uid: &str, ts: i64) -> ShardResult {
        self.refresh_backflow(uid, ts, false)?;
        self.refresh_campaign_return_training(uid, ts)?;
        self.refresh_autochess_verify1(uid, ts)?;
        self.refresh_online_activities(uid, ts)?;
        self.refresh_online_modes(uid, ts)?;
        self.refresh_enemy_duel(uid, ts)?;
        self.refresh_recruit_only(uid, ts)?;
        self.refresh_float_parade(uid, ts)?;
        self.commit_account_sync(uid, ts, AccountSync::Status)
    }

    pub(super) fn sync_push_message(&mut self, uid: &str, ts: i64) -> ShardResult {
        self.refresh_crisis_v2(uid, ts)?;
        self.commit_account_sync(uid, ts, AccountSync::Push)
    }

    fn commit_account_sync(&mut self, uid: &str, ts: i64, kind: AccountSync) -> ShardResult {
        let resources = self.resources.clone();
        self.commit_user_request_checked(uid, ts, OP_SYNC_DATA, |player, package| {
            let state = &mut player.player;
            if matches!(kind, AccountSync::Data { .. } | AccountSync::Status) {
                dtnext_rules::construction::repair_empty_training_room(state)?;
            }
            if !matches!(kind, AccountSync::Push) {
                dtnext_rules::refresh_ap_clock(state, package, ts)?;
            }
            dtnext_rules::clue::refresh_received_clue_day(state, ts)?;
            // An already-open client may return home before a full login.
            // Reconcile the same completed-room slots in its normal status delta.
            let project_friend_assist = if matches!(kind, AccountSync::Status) {
                dtnext_rules::initialize_friend_assist_slots(state, package)?;
                let contract = package
                    .and_then(|p| p.root_record("gamedata_const", "clz_Torappu_GameDataConsts"))
                    .and_then(|row| row.list("FriendAssistRarityLimit"))
                    .filter(|list| (0..list.len()).all(|i| list.i64(i).is_some()))
                    .map_or(0, |list| list.len());
                should_project_friend_assist(state, contract)
            } else { false };
            let mut messages = Vec::new();
            if matches!(kind, AccountSync::Data { .. }) {
                dtnext_rules::repair_legacy_empty_instances(state, package)?;
                dtnext_rules::story_review::ensure_initialized(state)?;
                dtnext_rules::settings::initialize_building_assist_slots(state)?;
                dtnext_rules::initialize_friend_assist_slots(state, package)?;
                player.sync_cache.refresh_recal_rune(state, &resources.recal_rune, ts)?;
                if let Some(package) = package {
                    dtnext_rules::activity_checkin::refresh(state, package, ts,
                        |id| resources.checkin_totals.totals(id), &resources.switch_releases,
                    )?;
                }
                if !player.sent_server_notice {
                    let notice: Vec<Value> = dtnext_json::from_slice(&resources.server_notice)?;
                    messages.extend(notice);
                    player.sent_server_notice = true;
                }
            }

            if let Some(package) = package.filter(|p| dtnext_rules::act55side::rewarding(p, ts)) {
                let unlocks = dtnext_rules::act55side::refresh(state, package, ts, None)?;
                dtnext_rules::mission::refresh_act55side_missions(state, package, ts)?;
                act55side::append_unlock_messages(&mut messages, &unlocks);
            }
            if matches!(kind, AccountSync::Status) {
                if let Some(package) = package.filter(|p| {
                    dtnext_rules::activity_checkin::needs_status_refresh(state, p, ts, &resources.switch_releases)
                }) {
                    dtnext_rules::activity_checkin::refresh_status(state, package, ts, &resources.switch_releases)?;
                }
            } else {
                collect_account_push(state, &mut player.sync_cache, &resources, ts, &mut messages)?;
            }
            if matches!(kind, AccountSync::Data { .. }) {
                // 凭证区月度轮转仅在商店列表与购买端点执行。
                dtnext_rules::credit_shop_refresh_daily(state, ts)?;
                if let Some(package) = resources.package.as_ref() {
                    let medals = dtnext_rules::refresh_sync(
                        state, package, ts, &mut player.sync_cache,
                    )?.medals.finished_ids;
                    messages.extend(dtnext_rules::battle::continuous::take_previous_session_notices(state)?);
                    if !medals.is_empty() {
                        messages.push(json!({"path":"medalFinish", "payload":{"idList":medals}}));
                    }
                }
            }
            let push = (!messages.is_empty()).then(|| serde_json::to_vec(&messages)).transpose()?;
            let push = push.as_deref();
            Ok(match kind {
                AccountSync::Data { accept_gzip, .. } => player.sync_data_response(ts, accept_gzip, push),
                AccountSync::Status => player.sync_status_reply(ts, push, project_friend_assist),
                AccountSync::Push => player.sync_push_message_reply(ts, push),
            })
        })
    }
}

fn collect_account_push(
    state: &mut PlayerState, cache: &mut dtnext_rules::sync_refresh::SyncCache,
    resources: &ShardResources, now: i64, messages: &mut Vec<Value>,
) -> Result<(), ShardError> {
    let mut building = Vec::new();
    let mut tower = Vec::new();
    if let Some(package) = resources.package.as_ref() {
        building = dtnext_rules::building_push::refresh(state, package, now, &resources.workshop_formulas)?;
        tower = cache.refresh_tower_push(state, package, now)?;
    }
    messages.extend(dtnext_rules::push_refresh::refresh(
        state, resources.package.as_deref(), resources.crisis.as_deref(), resources.shop.as_deref(),
        resources.system_marquee.as_ref(), now,
    )?);
    messages.extend(building);
    messages.extend(tower);
    Ok(())
}

fn should_project_friend_assist(state: &mut PlayerState, contract: usize) -> bool {
    let completed = dtnext_rules::meeting_board::completed_friend_assist_slots(state).min(contract);
    completed > 0 && state.get(&["social", "assistCharList"]).is_some_and(|value| {
        value.as_array().is_some_and(|entries| {
            entries.len() == completed && entries.iter().all(|v| {
                v.is_null() || v.get("charInstId").and_then(Value::as_i64).is_some_and(|id| id > 0)
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_assist_projection_respects_completed_level_and_preserves_assigned_slots() {
        let mut player = PlayerState::default_minimal();
        let roster = json!([{"charInstId": 7, "skillIndex": 1}, null, null]);
        player.set_value(&["social", "assistCharList"], roster.clone()).unwrap();
        assert!(!should_project_friend_assist(&mut player, 3));
        player.set_value(&["building", "roomSlots"], json!({
            "test": {"roomId":"MEETING", "state":1, "level":3}
        })).unwrap();
        assert!(!should_project_friend_assist(&mut player, 3));
        player.set_value(&["building", "roomSlots"], json!({
            "test": {"roomId":"MEETING", "state":2, "level":3}
        })).unwrap();
        let _ = player.take_delta_fields(&[]);
        assert!(!should_project_friend_assist(&mut player, 0));
        assert!(!should_project_friend_assist(&mut player, 2));
        assert!(should_project_friend_assist(&mut player, 3));
        let delta = player.take_delta_json_with_forced(&[&["social", "assistCharList"]]).unwrap();
        let delta: Value = serde_json::from_str(&delta).unwrap();
        assert_eq!(delta["playerDataDelta"]["modified"]["social"]["assistCharList"], roster);
        assert_eq!(player.get(&["social", "assistCharList"]), Some(roster));
    }
}
