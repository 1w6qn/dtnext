//! 保全派驻分片适配：规则调用、WAL 记录与响应组装。

use super::*;

impl ShardWorker {
    /// 模块 #18：/tower/createGame（WAL op=134；未知塔/无层 → 200 result:1）。
    pub(super) fn tower_create_game(
        &mut self,
        uid: &str,
        now: i64,
        tower: &str,
        is_hard: bool,
    ) -> ShardResult {
        let applied = {
            let package = self.resources.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::create_game(&mut player.player, package.as_deref(), tower, is_hard, now)
                .map_err(ShardError::from)?
        };
        if applied {
            let payload = serde_json::to_vec(&serde_json::json!({
                "tower": tower,
                "isHard": is_hard,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_TOWER_CREATE_GAME, &payload);
        }
        tracing::info!(tower, is_hard, applied, "towerCreateGame");
        let part = self.tower_part(uid);
        tower_plain_body(applied, &part)
    }

    /// 模块 #18：/tower/initGodCard（WAL op=135）。
    pub(super) fn tower_init_god_card(
        &mut self,
        uid: &str,
        now: i64,
        god_card_id: &str,
    ) -> ShardResult {
        {
            let package = self.resources.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::init_god_card(&mut player.player, package.as_deref(), god_card_id)
                .map_err(ShardError::from)?;
        }
        let payload = serde_json::to_vec(&serde_json::json!({ "godCardId": god_card_id }))
            .unwrap_or_default();
        self.log_record(now, uid, OP_TOWER_INIT_GOD_CARD, &payload);
        tracing::info!(god_card_id, "towerInitGodCard");
        let part = self.tower_part(uid);
        tower_plain_body(true, &part)
    }

    /// 模块 #18：/tower/initGame（WAL op=136）。
    pub(super) fn tower_init_game(
        &mut self,
        uid: &str,
        now: i64,
        strategy: &str,
        tactical: &serde_json::Value,
    ) -> ShardResult {
        {
            let package = self.resources.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::init_game(&mut player.player, package.as_deref(), strategy, tactical)
                .map_err(ShardError::from)?;
        }
        let payload = serde_json::to_vec(&serde_json::json!({
            "strategy": strategy,
            "tactical": tactical,
        }))
        .unwrap_or_default();
        self.log_record(now, uid, OP_TOWER_INIT_GAME, &payload);
        tracing::info!(strategy, "towerInitGame");
        let part = self.tower_part(uid);
        tower_plain_body(true, &part)
    }

    /// 模块 #18：/tower/initCard（WAL op=137；空槽位 → 200 result:1）。
    pub(super) fn tower_init_card(
        &mut self,
        uid: &str,
        now: i64,
        slots: &serde_json::Value,
    ) -> ShardResult {
        let slots = tower_slots(slots);
        let applied = {
            let package = self.resources.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::init_card(&mut player.player, package.as_deref(), &slots)
                .map_err(ShardError::from)?
        };
        if applied {
            let payload = serde_json::to_vec(&serde_json::json!({
                "slots": slots
                    .iter()
                    .map(|slot| serde_json::json!({
                        "charInstId": slot.char_inst_id,
                        "skillIndex": slot.skill_index,
                        "currentEquip": slot.current_equip,
                    }))
                    .collect::<Vec<_>>(),
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_TOWER_INIT_CARD, &payload);
        }
        tracing::info!(slots = slots.len(), applied, "towerInitCard");
        let part = self.tower_part(uid);
        tower_plain_body(applied, &part)
    }

    /// 模块 #18：/tower/battleStart（WAL op=138；登记战斗凭证）。
    pub(super) fn tower_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
    ) -> ShardResult {
        {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::battle_start(&mut player.player, stage_id).map_err(ShardError::from)?;
        }
        let payload =
            serde_json::to_vec(&serde_json::json!({ "stageId": stage_id })).unwrap_or_default();
        self.log_record(now, uid, OP_TOWER_BATTLE_START, &payload);
        tracing::info!(stage_id, "towerBattleStart");
        let part = self.tower_part(uid);
        tower_plain_body(true, &part)
    }

    /// 模块 #18：/tower/battleFinish（WAL op=139；只记解密结论 + 种子）。
    pub(super) fn tower_battle_finish(&mut self, uid: &str, now: i64, data: &str) -> ShardResult {
        let seed = self.tower_seed_for(uid, now, "battleFinish");
        let package = self.resources.package.clone();
        let login_time = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::login_time_of(&mut player.player)
        };
        let outcome = {
            let player = self
                .players
                .get_mut(uid)
                .expect("player entry was just ensured");
            dtnext_rules::battle_finish(
                &mut player.player,
                package.as_deref(),
                login_time,
                data,
                seed,
            )
            .map_err(ShardError::from)?
        };
        if !outcome.decrypt_failed {
            // WAL 只记解密结论：trap 存 [id, alias] 对；drop/reward/isNewRecord 由同种子重放重现。
            let trap: Vec<serde_json::Value> = outcome
                .trap
                .iter()
                .map(|trap| serde_json::json!([trap.id, trap.alias]))
                .collect();
            let payload = serde_json::to_vec(&serde_json::json!({
                "completeState": outcome.complete_state,
                "trap": trap,
                "seed": seed,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_TOWER_BATTLE_FINISH, &payload);
        }
        tracing::info!(
            passed = outcome.passed,
            decrypt_failed = outcome.decrypt_failed,
            "towerBattleFinish"
        );
        let trap_json = serde_json::to_vec(
            &outcome
                .trap
                .iter()
                .map(dtnext_rules::TrapInfo::to_json)
                .collect::<Vec<_>>(),
        )
        .map_err(|err| ShardError::internal(err.to_string()))?;
        let drop_json = serde_json::to_vec(
            &outcome
                .drop
                .iter()
                .map(dtnext_rules::TallyDrop::to_json)
                .collect::<Vec<_>>(),
        )
        .map_err(|err| ShardError::internal(err.to_string()))?;
        let reward_json = serde_json::to_vec(&outcome.reward.to_json())
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.tower_part(uid);
        Self::tower_bytes(response::tower_battle_finish_body(
            &drop_json,
            outcome.is_new_record,
            &trap_json,
            &reward_json,
            b"[]",
            b"\"\"",
            part.as_bytes(),
        ))
    }

    /// 模块 #18：/tower/recruit（WAL op=140；每层两轮，第二轮回 STANDBY）。
    pub(super) fn tower_recruit(
        &mut self,
        uid: &str,
        now: i64,
        char_id: &str,
        give_up: bool,
    ) -> ShardResult {
        let seed = self.tower_seed_for(uid, now, "recruit");
        {
            let package = self.resources.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::recruit(
                &mut player.player,
                package.as_deref(),
                char_id,
                give_up,
                now,
                seed,
            )
            .map_err(ShardError::from)?;
        }
        let payload = serde_json::to_vec(&serde_json::json!({
            "charId": char_id,
            "giveUp": give_up,
            "seed": seed,
        }))
        .unwrap_or_default();
        self.log_record(now, uid, OP_TOWER_RECRUIT, &payload);
        tracing::info!(char_id, give_up, "towerRecruit");
        let part = self.tower_part(uid);
        tower_plain_body(true, &part)
    }

    /// 模块 #18：/tower/chooseSubGodCard（WAL op=141）。
    pub(super) fn tower_choose_sub_god_card(
        &mut self,
        uid: &str,
        now: i64,
        sub_god_card_id: &str,
    ) -> ShardResult {
        {
            let package = self.resources.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::choose_sub_god_card(
                &mut player.player,
                package.as_deref(),
                sub_god_card_id,
            )
            .map_err(ShardError::from)?;
        }
        let payload = serde_json::to_vec(&serde_json::json!({ "subGodCardId": sub_god_card_id }))
            .unwrap_or_default();
        self.log_record(now, uid, OP_TOWER_CHOOSE_SUB_GOD_CARD, &payload);
        tracing::info!(sub_god_card_id, "towerChooseSubGodCard");
        let part = self.tower_part(uid);
        tower_plain_body(true, &part)
    }

    /// 模块 #18：/tower/settleGame（WAL op=142；结算后清空对局）。
    pub(super) fn tower_settle_game(&mut self, uid: &str, now: i64) -> ShardResult {
        let outcome = {
            let package = self.resources.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::settle_game(&mut player.player, package.as_deref(), now)
                .map_err(ShardError::from)?
        };
        let part = self.tower_part(uid);
        if !is_empty_part(&part) {
            self.log_record(now, uid, OP_TOWER_SETTLE_GAME, b"{}");
        }
        tracing::info!(
            cleared_layers = outcome.cleared_layers,
            granted = outcome.granted.len(),
            "towerSettleGame"
        );
        Self::tower_bytes(response::tower_settle_game_body(now, part.as_bytes()))
    }

    /// 模块 #18：/tower/layerReward（WAL op=143）。
    pub(super) fn tower_layer_reward(
        &mut self,
        uid: &str,
        now: i64,
        tower: Option<&str>,
        layers: &serde_json::Value,
    ) -> ShardResult {
        let items = {
            let package = self.resources.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::layer_reward(
                &mut player.player,
                package.as_deref(),
                tower,
                Some(layers),
                now,
            )
            .map_err(ShardError::from)?
        };
        let part = self.tower_part(uid);
        if !is_empty_part(&part) {
            let payload = serde_json::to_vec(&serde_json::json!({
                "tower": tower,
                "layers": layers,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_TOWER_LAYER_REWARD, &payload);
        }
        tracing::info!(
            layers = layers.as_array().map(|list| list.len()).unwrap_or(0),
            items = items.len(),
            "towerLayerReward"
        );
        let js = Self::granted_items_json(&items)?;
        Self::tower_bytes(response::tower_layer_reward_body(&js, part.as_bytes()))
    }

    /// 模块 #18：/tower/seasonMissonsAward（WAL op=144）。
    pub(super) fn tower_season_mission_award(
        &mut self,
        uid: &str,
        now: i64,
        mission_ids: &[String],
    ) -> ShardResult {
        let items = {
            let package = self.resources.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let wanted = if mission_ids.is_empty() {
                None
            } else {
                Some(mission_ids)
            };
            dtnext_rules::season_mission_award(&mut player.player, package.as_deref(), wanted, now)
                .map_err(ShardError::from)?
        };
        let part = self.tower_part(uid);
        if !items.is_empty() {
            let payload = serde_json::to_vec(&serde_json::json!({ "missionIds": mission_ids }))
                .unwrap_or_default();
            self.log_record(now, uid, OP_TOWER_SEASON_MISSION_AWARD, &payload);
        }
        tracing::info!(
            mission_ids = mission_ids.len(),
            items = items.len(),
            "towerSeasonMissionAward"
        );
        let js = Self::granted_items_json(&items)?;
        Self::tower_bytes(response::tower_season_missons_award_body(
            &js,
            part.as_bytes(),
        ))
    }

    /// 模块 #18：/tower/sweepGame（WAL op=145；需 canSweep，itemId 可省略）。
    pub(super) fn tower_sweep_game(
        &mut self,
        uid: &str,
        now: i64,
        tower: Option<&str>,
        is_hard: Option<bool>,
        item_id: Option<&str>,
    ) -> ShardResult {
        let outcome = {
            let package = self.resources.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::sweep_game(
                &mut player.player,
                package.as_deref(),
                tower,
                is_hard,
                item_id,
                now,
            )
            .map_err(ShardError::from)?
        };
        let part = self.tower_part(uid);
        if outcome.ok {
            let payload = serde_json::to_vec(&serde_json::json!({
                "tower": tower,
                "isHard": is_hard,
                "itemId": item_id,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_TOWER_SWEEP_GAME, &payload);
        }
        tracing::info!(ok = outcome.ok, tower = %outcome.tower, "towerSweepGame");
        if !outcome.ok {
            return tower_plain_body(false, &part);
        }
        let reward = serde_json::to_vec(&outcome.reward.to_json())
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let tower_json = serde_json::to_vec(&serde_json::json!(outcome.tower))
            .map_err(|err| ShardError::internal(err.to_string()))?;
        Self::tower_bytes(response::tower_sweep_game_body(
            &reward,
            now,
            &tower_json,
            outcome.is_hard,
            outcome.best,
            part.as_bytes(),
        ))
    }
    /// 随机种子：WAL 序号 + now + tag 的 FNV-1a；重放不重算（种子已记入 payload）。
    fn tower_seed_for(&mut self, uid: &str, now: i64, tag: &str) -> u64 {
        let seq = match self.store.as_ref() {
            Some(store) => store.next_seq(),
            None => {
                self.synthesis_seq = self.synthesis_seq.wrapping_add(1);
                self.synthesis_seq
            }
        };
        dtnext_rules::tower_seed(uid, seq, now, tag)
    }
}

/// 把 initCard 的 `slots` JSON 解析成规则层结构（缺元素/类型错一律跳过，由规则层校验空表）。
pub(super) fn tower_slots(value: &serde_json::Value) -> Vec<dtnext_rules::TowerSlot> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|slot| {
                    Some(dtnext_rules::TowerSlot {
                        char_inst_id: slot.get("charInstId")?.as_i64()?,
                        skill_index: slot.get("skillIndex").and_then(serde_json::Value::as_i64),
                        current_equip: slot
                            .get("currentEquip")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}
