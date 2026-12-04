//! 账号同步的活动刷新、WAL 提交顺序与一次性推送。

use super::*;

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

    pub(super) fn sync_data(&mut self, uid: &str, ts: i64, accept_gzip: bool) -> ShardResult {
        // 先确保状态已物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        self.refresh_backflow(uid, ts, true)?;
        self.refresh_retro(uid, ts)?;
        self.refresh_sandbox_v2(uid, ts)?;
        self.refresh_sandbox_v3(uid, ts)?;
        self.refresh_online_activities(uid, ts)?;
        self.refresh_fifth_anniv(uid, ts)?;
        self.refresh_online_modes(uid, ts)?;
        self.refresh_autochess(uid, ts)?;
        self.refresh_autochess_verify1(uid, ts)?;
        self.refresh_enemy_duel(uid, ts)?;
        self.refresh_mission_only(uid, ts)?;
        self.refresh_collection(uid, ts)?;
        self.refresh_recruit_only(uid, ts)?;
        self.refresh_float_parade(uid, ts)?;
        let resources = self.resources.clone();
        self.commit_user_request_checked(uid, ts, OP_ACTIVITY_CHECKIN, |player, package| {
            if let Some(package) = package {
                dtnext_rules::activity_checkin::refresh(
                    &mut player.player,
                    package,
                    ts,
                    |id| resources.checkin_totals.totals(id),
                    &resources.switch_releases,
                )
                .map_err(ShardError::from)?;
            }
            Ok(ShardReply {
                bytes: Bytes::new(),
                gzip: false,
            })
        })?;
        let newspaper_push = self.refresh_act55side(uid, ts)?;
        let building_push = self.refresh_building_push(uid, ts)?;
        let tower_push = self.refresh_tower_push(uid, ts)?;
        let system_push = self.refresh_system_push(uid, ts)?;
        let should_send_notice = self
            .players
            .get(uid)
            .is_some_and(|player| !player.sent_server_notice);
        let notice = should_send_notice.then(|| self.resources.server_notice.clone());
        let sync_push = merge_account_push([
            notice,
            newspaper_push,
            system_push,
            building_push,
            tower_push,
        ])?;
        self.log_record(ts, uid, OP_SYNC_DATA, &[]);
        let package = self.resources.package.clone();
        let mut finished_medals: Vec<String> = Vec::new();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        // 凭证区月度轮转**不放在 syncData**：官方存档（2026-11-11 抓取）证明登录/同步不推进
        // `shop.LS.curShopId`（存档仍是 10 月编号 90），轮转发生在列表/购买请求时；
        // 这里只在列表端点与购买端点执行（见 shop_list / buy_store_good）。
        // 信用商店每日 04:00 重置购买记录并把 curShopId 指向当天。
        if let Err(err) = dtnext_rules::credit_shop_refresh_daily(&mut player.player, ts) {
            tracing::warn!(uid, error = %err, "refresh credit shop on syncData failed");
        }
        // 任务引擎的周期重置/进度回算 + 勋章回算：两者合并在一个门控里（`sync_refresh`）。
        // 稳态（无状态变化、未跨日、距上次刷新 <60s）整段跳过：勋章逐枚回算约占 syncData 的 12ms。
        if let Some(package) = package.as_deref() {
            match dtnext_rules::refresh_sync(&mut player.player, package, ts) {
                // 本轮首次点亮且带 MedalRewardGroup 的勋章随 syncData 响应下发 medalFinish
                // （客户端 PlayerInitResponse.pushMessage 是正式字段；官服只在 rewardMedal 推这类章）。
                // 重放路径不推，见 apply_record。
                Ok(refresh) => finished_medals = refresh.medals.finished_ids,
                Err(err) => {
                    tracing::warn!(uid, error = %err, "refresh missions and medals on syncData failed")
                }
            }
        }
        let reply =
            player.sync_data_response(ts, accept_gzip, &finished_medals, sync_push.as_deref());
        if should_send_notice {
            player.sent_server_notice = true;
        }
        Ok(reply)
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
        let newspaper_push = self.refresh_act55side(uid, ts)?;
        let resources = self.resources.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if let Some(package) = resources.package.as_deref().filter(|package| {
            dtnext_rules::activity_checkin::needs_status_refresh(
                &mut player.player,
                package,
                ts,
                &resources.switch_releases,
            )
        }) {
            return self.commit_user_request_checked(uid, ts, OP_ACTIVITY_CHECKIN, |player, _| {
                dtnext_rules::activity_checkin::refresh_status(
                    &mut player.player,
                    package,
                    ts,
                    &resources.switch_releases,
                )?;
                Ok(player.sync_status_reply(ts, newspaper_push.as_deref()))
            });
        }
        Ok(player.sync_status_reply(ts, newspaper_push.as_deref()))
    }

    pub(super) fn sync_push_message(&mut self, uid: &str, ts: i64) -> ShardResult {
        self.refresh_crisis_v2(uid, ts)?;
        let newspaper_push = self.refresh_act55side(uid, ts)?;
        let building_push = self.refresh_building_push(uid, ts)?;
        let tower_push = self.refresh_tower_push(uid, ts)?;
        let system_push = self.refresh_system_push(uid, ts)?;
        let sync_push =
            merge_account_push([newspaper_push, system_push, building_push, tower_push])?;
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        Ok(player.sync_push_message_reply(ts, sync_push.as_deref()))
    }
}

fn merge_account_push<const N: usize>(
    groups: [Option<Bytes>; N],
) -> Result<Option<Bytes>, ShardError> {
    let mut groups = groups.into_iter().flatten();
    let Some(first) = groups.next() else {
        return Ok(None);
    };
    let Some(second) = groups.next() else {
        return Ok(Some(first));
    };
    let mut events = Vec::new();
    for group in [first, second].into_iter().chain(groups) {
        events.extend(
            serde_json::from_slice::<Vec<serde_json::Value>>(&group)
                .map_err(|err| ShardError::internal(err.to_string()))?,
        );
    }
    let bytes = serde_json::to_vec(&events).map_err(|err| ShardError::internal(err.to_string()))?;
    Ok(Some(bytes.into()))
}
