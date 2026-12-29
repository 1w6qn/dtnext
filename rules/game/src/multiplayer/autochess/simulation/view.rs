use super::*;

impl Run {
    pub(super) fn team_info(&self) -> Value {
        json!({"teamId": self.team_id, "serverAddress": self.address, "serverToken": self.team_token})
    }

    pub(super) fn scene_info(&self) -> Value {
        json!({"sceneId": self.scene_id, "address": self.address, "token": self.scene_token})
    }

    pub(super) fn battle_info(&self) -> Value {
        if super::super::data::is_legacy_activity(&self.activity_id) {
            let finished = self.phase == Phase::Finished;
            return json!({
                "sceneId": self.scene_id,
                "address": if finished { "" } else { self.address.as_str() },
                "token": if finished { "" } else { self.scene_token.as_str() },
                "modeId": self.mode_id, "endTime": self.legacy_reconnect_until.unwrap_or(0),
                "curRound": self.round,
            });
        }
        json!({
            "modeId": self.mode_id, "gameId": self.scene_id, "curRound": self.round,
            "status": if self.phase == Phase::Finished { 2 } else { 1 },
        })
    }

    pub(super) fn view(&self, team: bool, data: &AutoChessData) -> Value {
        let current = self.rounds.get(&self.round);
        let scene = if team && !self.phase.is_lobby() && self.phase != Phase::Finished {
            self.scene_info()
        } else {
            json!({})
        };
        let season = data.season(&self.activity_id, &self.version_id);
        let boss_hp = current
            .zip(season)
            .map_or(0, |(row, season)| row.health(season, &self.mode_id));
        let hidden_boss = self
            .rounds
            .values()
            .filter(|row| row.is_boss())
            .nth(1)
            .map_or("", |row| row.boss_id.as_str());
        let promotion_progress = season.filter(|_| !data.is_legacy()).and_then(|season| {
            let skill_id =
                self.effects
                    .directive_id(season, &self.band_id, self.round, &self.economy);
            let info = season["effectInfoDataDict"].get(skill_id)?;
            let tag = info["showTag"].as_str()?;
            // PC value/target passive counters are separate from active directive
            // uses. Only project the promotion mechanic we can derive from play.
            if tag != "value_target" {
                return None;
            }
            let band = self.effects.directive_band(season, &self.band_id);
            let (limit, _) = super::super::effects::round_promotion_bonus(season, band).ok()??;
            let [used, limit] = self.economy.promotion_progress(limit)?;
            Some(json!({"tag":tag, "used":used, "limit":limit}))
        });
        let mut view = json!({
            "phase": self.phase, "uid": self.uid, "profile": self.profile,
            "bannedBonds": season.and_then(|season| season["modeDataDict"][&self.mode_id].get("inactiveBondIdList")),
            "modeId": self.mode_id, "versionId": self.version_id, "stageId": self.stage_id,
            "stageSeed": self.stage_seed, "skinId": self.skin_id,
            "sceneId": self.scene_id, "scene": scene, "bossId": self.boss_id,
            "enemyTypes": self.enemy_types, "bandId": self.band_id, "round": self.round,
            "passRound": self.pass_round, "gameCode": self.game_code, "hp": self.hp,
            "bossHp": boss_hp, "hiddenBossId": hidden_boss, "deadline": self.deadline,
            "startTs": self.start_ts, "endTs": self.end_ts,
            "modeRange": self.mode_range, "matchFlag": self.match_flag,
            "current": current, "squad": self.squad, "diy": self.diy, "economy": self.economy,
            "bossRecord": self.boss_record, "enemyPlan": self.enemy_plan,
            "specialPreparation": self.special_preparation,
            "bounties": self.bounties.iter().filter(|bounty| bounty.active(self.round)).map(|row| json!({
                "effectInstanceId":row.effect_instance_id,"enemyId":row.effect.enemy_id,
                "count":row.effect.count,"coin":row.effect.coin,"fixedPosition":row.fixed_position.unwrap_or(-1)
            })).collect::<Vec<_>>(),
            "playerSkill": season.map(|season| self.effects.skill_status(season, &self.band_id, &self.mode_id, self.round, &self.economy)),
            "skillBondMaxAdd": self.effects.skill_bond_max_add(),
            "battleSpecialEffects": self.effects.battle_skill_effects(),
            "roundCoinCost": self.effects.round_coin_cost(),
            "boss": self.boss.as_ref().map(|boss| json!({
                "history": boss.history, "lastSavedStep": boss.last_saved_step(),
            })),
            "maxDeployment": season.map_or(0, |row| self.economy.max_deployment(row)),
        });
        if !team
            && self.phase == Phase::Battle
            && self.boss.is_some()
            && self.mode_id.starts_with("mode_single_")
            && self.is_regulation()
        {
            if let Some(end) = boss_force_end_ts(data, &self.mode_id, self.round, self.deadline) {
                view["bossForceEndTs"] = json!(end);
            }
        }
        if let Some(season) = season.filter(|_| !data.is_legacy()) {
            let progress = self
                .effects
                .round_refresh_garrison_progress(season, &self.economy);
            if !progress.is_empty() {
                view["roundRefreshGarrisonProgress"] = json!(progress);
            }
        }
        if let Some(progress) = promotion_progress {
            view["effectProgress"] = progress;
        }
        view["streak"] = json!(self.unchanged_rounds);
        view["hpNotChangedStreak"] = json!(self.unchanged_rounds);
        view["hpChangedStreak"] = json!(self.damaged_rounds);
        view["bossDamage"] = json!(self
            .boss
            .as_ref()
            .map_or(0, |b| b.initial_hp.saturating_sub(b.hp).max(0)));
        if let (Some(draft), Some(season)) = (&self.opening_bonds, season) {
            let mode = &season["modeDataDict"][&self.mode_id];
            view["currentOptionId"] = json!(draft.selected);
            view["bannedBonds"] = json!(draft.selected_bans(mode));
        }
        view["contentHash"] = json!(self.content_hash);
        let global_effects = self.effects.global_battle_effects();
        if !global_effects.is_empty() || !self.effects.battle_tactics.is_empty() {
            view["globalBattleEffects"] = json!(global_effects);
        }
        if self.phase == Phase::Preparation {
            if let Some(choice) = self.effects.directive_choice() {
                view["selfChoice"] = json!(choice);
            }
        }
        view
    }
}

#[derive(Clone, Copy)]
pub(super) enum SceneNotice {
    ShopLevel(i64),
    BossDamage { before: u64, after: u64, total: i32 },
    PerfectBattle,
}

fn scene_notice_code(shared: &Value, notice: SceneNotice) -> Option<i16> {
    shared["broadcastList"]
        .as_array()?
        .iter()
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            let kind = row["type"].as_i64()?;
            let code = i16::try_from(row["idCode"].as_i64()?)
                .ok()
                .filter(|code| *code > 0)?;
            let param = row["paramList"][0].as_str();
            let priority = match notice {
                SceneNotice::ShopLevel(level)
                    if kind == 2
                        && id.starts_with("comment_shop_level_")
                        && param.and_then(|x| x.parse::<i64>().ok()) == Some(level) =>
                {
                    0.0
                }
                SceneNotice::BossDamage {
                    before,
                    after,
                    total,
                } if kind == 3
                    && id.starts_with("comment_boss_hit_")
                    && total > 0
                    && after > before =>
                {
                    let threshold = param?
                        .parse::<f64>()
                        .ok()
                        .filter(|x| *x > 0.0 && *x < 1.0)?;
                    let hp = threshold * f64::from(total);
                    if ((before as f64) > hp) || ((after as f64) <= hp) {
                        return None;
                    }
                    threshold
                }
                SceneNotice::PerfectBattle if kind == 8 && id == "comment_perfect_battle" => 0.0,
                _ => return None,
            };
            Some((priority, code))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, code)| code)
}

pub(super) fn attach_scene_notice(view: &mut Value, data: &AutoChessData, notice: Option<SceneNotice>) {
    let Some(notice) = notice.filter(|_| !data.is_legacy()) else {
        return;
    };
    if let Some(code) = scene_notice_code(&data.shared, notice) {
        let (kind, level) = match notice {
            SceneNotice::ShopLevel(level) => ("shopLevel", Some(level)),
            SceneNotice::BossDamage { .. } => ("bossDamage", None),
            SceneNotice::PerfectBattle => ("perfectBattle", None),
        };
        // Transient response, not persisted or returned by sync/rejoin.
        view["sceneNotice"] = json!({"code": code, "kind": kind, "level": level});
    }
}

pub(super) fn attach_golden_char_broadcasts(
    view: &mut Value,
    data: &AutoChessData,
    merges: impl Iterator<Item = (u8, CharacterMerge)>,
) {
    if data.is_legacy() {
        return;
    }
    if let Some(code) = data.shared["broadcastList"]
        .array_items()
        .find(|row| row["id"] == "comment_golden_char" && row["type"] == 1)
        .and_then(|row| row["idCode"].as_i64())
        .and_then(|code| i16::try_from(code).ok())
    {
        let events = merges.map(|(seat, merge)| json!({
            "seat": seat, "code": code, "chessIdentifier": merge.chess_identifier, "positions": merge.positions,
        })).collect::<Vec<_>>();
        if !events.is_empty() {
            view["goldenCharBroadcasts"] = json!(events);
        }
    }
}

pub(super) fn solo_view(
    run: &Run,
    team: bool,
    package: &Package,
    data: &AutoChessData,
    season: &Value,
) -> Value {
    let mut view = run.view(team, data);
    if let Some(draft) = &run.opening_bonds {
        if run.phase.is_lobby() {
            view["bannedOptions"] = draft.options(
                package,
                &data.shared,
                season,
                &season["modeDataDict"][&run.mode_id],
                &run.squad,
            );
        } else if !team {
            view["bannedUnits"] = draft.selected_units();
        }
    }
    view
}
