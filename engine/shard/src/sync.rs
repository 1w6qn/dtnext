use super::*;
use crate::activities::refresh;
use crate::commit::PlayerRequest;
use crate::player_ops::sync::{AccountSync, StatusModules};
use crate::resources::ShardResources;
use serde_json::Value;

impl ShardWorker {
    pub(super) fn account_sync(&mut self, uid: &str, ts: i64, kind: AccountSync) -> ShardResult {
        let mut forbidden = None;
        match &kind {
            AccountSync::Data { phase_now, .. } => {
                self.player_mut(uid).map_err(anyhow_to_shard)?;
                self.refresh_group(uid, ts, refresh::LOGIN_START)?;
                self.refresh_retro(uid, ts)?;
                self.refresh_sandboxes(uid, ts)?;
                self.refresh_online_activities(uid, ts, refresh::LOGIN_ACTIVITIES)?;
                self.refresh_autochess(uid, ts, *phase_now)?;
                self.refresh_group(uid, ts, refresh::LOGIN_END)?;
            }
            AccountSync::Status(modules) => {
                self.refresh_group(uid, ts, refresh::STATUS_START)?;
                if modules.refresh(StatusModules::ACTIVITIES) {
                    self.refresh_retro(uid, ts)?;
                    self.refresh_online_activities(uid, ts, &[])?;
                } else if modules.requested(StatusModules::CRISIS) {
                    self.refresh_crisis_v2(uid, ts)?;
                }
                if modules.requested(StatusModules::UNREAD_MAILS) {
                    self.mail_deliver_rewards(uid, ts)?;
                }
                if modules.requested(StatusModules::FORBIDDEN) {
                    forbidden = Some(self.forbidden_purchases(uid));
                }
                self.refresh_group(uid, ts, refresh::STATUS_END)?;
            }
            AccountSync::Push => self.refresh_crisis_v2(uid, ts)?,
        }
        self.request(uid, ts, OP_SYNC_DATA).commit_account_sync(kind, forbidden)
    }

    fn refresh_retro(&mut self, uid: &str, now: i64) -> ShardResult<()> {
        let Some(package) = self.resources.package.clone() else { return Ok(()) };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if let Some(mut prepared) = dtnext_rules::retro_refresh::prepare_refresh(
            &mut player.player, &package, now, &mut player.checked_retro,
        )? {
            prepared.record_rule("rules::retro_refresh::prepare_refresh");
            self.request(uid, now, persist::OP_RETRO_REFRESH).commit_state(prepared)?;
        }
        Ok(())
    }

    fn refresh_sandboxes(&mut self, uid: &str, now: i64) -> ShardResult<()> {
        let resources = self.resources.clone();
        self.request(uid, now, persist::OP_SANDBOX_V2).commit_refresh(
            "rules::sandbox_v2::refresh",
            resources.package.as_deref().zip(resources.sandbox_v2.as_ref()),
            |player, (package, content)| {
                dtnext_rules::sandbox_v2::refresh(&mut player.player, package, content, uid, now)
                    .map_err(anyhow_to_shard)
            },
        )?;
        self.request(uid, now, persist::OP_SANDBOX_V3).commit_refresh(
            "rules::sandbox_v3::refresh",
            resources.sandbox_v3.as_ref(),
            |player, content| dtnext_rules::sandbox_v3::refresh(&mut player.player, content, now).map_err(anyhow_to_shard),
        )
    }
}

impl PlayerRequest<'_> {
    fn commit_account_sync(self, kind: AccountSync, forbidden: Option<Value>) -> ShardResult {
        let ts = self.now();
        self.commit_with(|receipt, player, package| {
            let resources = receipt.resources();
            // 外层已处理周期、跨玩家投递和实时玩法。仅复用同秒、同版本、无写入且无推送的账号结算。
            if let AccountSync::Data { accept_gzip, .. } = kind {
                if player.account_settled(ts) {
                    return Ok(player.sync_data_response(ts, accept_gzip, None, true));
                }
            }
            let state = &mut player.player;
            let version = state.version();
            if let Some(package) = package {
                dtnext_rules::credit_shop::settle_daily_carryover(state, package, ts)?;
                dtnext_rules::limited_shop::settle_expired_contracts(state, package, ts)?;
            }
            if matches!(kind, AccountSync::Data { .. } | AccountSync::Status(_)) {
                dtnext_rules::construction::repair_empty_training_room(state)?;
            }
            if !matches!(kind, AccountSync::Push) {
                dtnext_rules::refresh_ap_clock(state, package, ts)?;
                if let Some(gacha) = resources.gacha.as_deref() {
                    gacha.refresh_player(state, ts)?;
                }
            }
            if !matches!(&kind, AccountSync::Status(m) if !m.refresh(StatusModules::CLUES | StatusModules::BUILDING)) {
                dtnext_rules::clue::refresh_received_clue_day(state, ts)?;
            }
            let project_friend_assist = if let AccountSync::Status(modules) = &kind {
                dtnext_rules::sync_refresh::refresh_status(state, package, ts)?;
                if modules.requested(StatusModules::BUILDING) {
                    dtnext_rules::building_timeline::tick_elapsed(
                        state, resources.building_tick(), ts, dtnext_rules::building_timeline::CURRENT_VERSION,
                    ).map_err(anyhow_to_shard)?;
                }
                if modules.refresh(StatusModules::USER_CARD) {
                    dtnext_rules::initialize_friend_assist_slots(state, package)?;
                }
                let contract = package
                    .and_then(|p| p.root("gamedata_const"))
                    .and_then(|row| row.list("FriendAssistRarityLimit"))
                    .filter(|list| (0..list.len()).all(|i| list.i64(i).is_some()))
                    .map_or(0, |list| list.len());
                modules.refresh(StatusModules::USER_CARD) && should_project_friend_assist(state, contract)
            } else { false };
            let mut messages = Vec::new();
            use dtnext_rules::activity_checkin::{self, CheckinSync};
            let read_shared_totals = std::cell::Cell::new(false);
            let refresh_checkins = |state: &mut PlayerState, package, sync| {
                activity_checkin::refresh(state, package, ts, sync, |id| {
                    read_shared_totals.set(true);
                    resources.checkin_totals.totals(id)
                }, &resources.switch_releases)
            };
            if matches!(kind, AccountSync::Data { .. }) {
                dtnext_rules::story_review::ensure_initialized(state)?;
                if let Some(package) = package {
                    dtnext_rules::construction::sync_base(state, package, ts)?;
                    if state.object_len(&["building", "roomSlots"]).is_some_and(|len| len > 0) {
                        crate::building::initialize_current_building_skill_scope(state, resources, ts)?;
                    }
                }
                dtnext_rules::settings::initialize_building_assist_slots(state)?;
                dtnext_rules::initialize_friend_assist_slots(state, package)?;
                player.sync_cache.refresh_recal_rune(state, &resources.recal_rune, ts)?;
                if let Some(package) = package {
                    refresh_checkins(state, package, CheckinSync::Login)?;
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
                messages.extend(unlocks.messages());
            }
            if let AccountSync::Status(modules) = &kind {
                if let Some(package) = package {
                    if modules.refresh(StatusModules::ACTIVITIES) {
                        dtnext_rules::retro_refresh::sync_status(state, ts)?;
                        refresh_checkins(state, package, CheckinSync::Status)?;
                    }
                    messages.extend(dtnext_rules::system_push::take_status(state)?);
                    if modules.refresh(StatusModules::MEDALS) {
                        let medals = player.sync_cache.refresh_medals(state, package, ts)?;
                        messages.extend(crate::activities::push::medal_finish(&medals.finished_ids));
                    }
                }
            } else {
                collect_account_push(state, &mut player.sync_cache, resources, ts, &mut messages)?;
            }
            if matches!(kind, AccountSync::Data { .. }) {
                // 凭证区月度轮转仅在商店列表与购买端点执行。
                dtnext_rules::credit_shop_refresh_daily(state, ts)?;
                if let Some(package) = resources.package.as_ref() {
                    let medals = dtnext_rules::refresh_sync(
                        state, package, ts, &mut player.sync_cache,
                    )?.medals.finished_ids;
                    messages.extend(dtnext_rules::battle::continuous::take_previous_session_notices(state)?);
                    messages.extend(crate::activities::push::medal_finish(&medals));
                }
            }
            let push = (!messages.is_empty()).then(|| serde_json::to_vec(&messages)).transpose()?;
            let push = push.as_deref();
            // 其他玩家可以在同一秒内更新全服签到、投票计数，不受本玩家版本约束。
            let settled = !read_shared_totals.get() && state.version() == version;
            Ok(match kind {
                AccountSync::Data { accept_gzip, .. } => player.sync_data_response(ts, accept_gzip, push, settled),
                AccountSync::Status(modules) => {
                    let mut result = serde_json::Map::new();
                    if modules.requested(StatusModules::ANNOUNCEMENTS) {
                        let (version, popup) = dtnext_rules::web_portal::announcement_versions(
                            package, &resources.server_notice, ts,
                        );
                        result.insert(StatusModules::ANNOUNCEMENTS.to_string(), serde_json::json!({
                            "announcementVersion": version, "announcementPopUpVersion": popup,
                        }));
                    }
                    if modules.requested(StatusModules::PURCHASES) {
                        let goods = modules.good_id_map.as_deref().unwrap_or(&Value::Null);
                        let status = resources.shop.purchase_state(
                            state, goods, package, resources.gacha.as_deref(), ts,
                        );
                        result.insert(StatusModules::PURCHASES.to_string(), serde_json::json!({
                            "goodPurchaseState": status,
                        }));
                    }
                    if let Some(blocked) = forbidden {
                        result.insert(StatusModules::FORBIDDEN.to_string(), blocked);
                    }
                    player.sync_status_reply(ts, &serde_json::to_vec(&result)?, push, project_friend_assist)
                }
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
        building = dtnext_rules::building_push::refresh(state, package, now)?;
        tower = cache.refresh_tower_push(state, package, now)?;
    }
    messages.extend(dtnext_rules::push_refresh::refresh(
        state, resources.package.as_deref(), resources.crisis.as_deref(), Some(resources.shop.as_ref()),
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
