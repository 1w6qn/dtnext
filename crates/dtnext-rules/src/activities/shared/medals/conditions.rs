//! 从活动状态与事件基线读取专属模板的当前进度。

use super::*;

impl Editions<'_> {
    pub(crate) fn halfidle_stages(
        &self,
        state: &mut PlayerState,
        wanted: &[String],
        param: &[String],
    ) -> Option<Derived> {
        if !crate::halfidle::missions::active(state, self.pkg, self.now) {
            return None;
        }
        let target = param_num(param, 2, wanted.len() as i64);
        let saved = crate::halfidle::missions::Progress::read(state);
        let progress = wanted.iter().filter(|id| saved.killed_boss(id)).count() as i64;
        Some(Derived::Progress { progress, target })
    }

    pub(crate) fn mission_list(
        &self,
        raw: &str,
        claimed_ids: &HashSet<String>,
    ) -> (i64, i64) {
        let original = raw.starts_with("13sreActivity_")
            && crate::act13side::reward_period_id(self.pkg, self.now) == Some(crate::act13side::ORIGINAL);
        let mut total = 0;
        let mut hits = 0;
        for id in raw.split(';').filter(|id| !id.is_empty()) {
            total += 1;
            let claimed = if original {
                id.strip_prefix("13sreActivity_").is_some_and(|suffix| {
                    claimed_ids.contains(&format!("13sideActivity_{suffix}"))
                })
            } else {
                claimed_ids.contains(id)
            };
            hits += i64::from(claimed);
        }
        (hits, total)
    }

    pub(crate) fn evaluate(
        &self,
        state: &mut PlayerState,
        template: &str,
        param: &[String],
        baselines: &HashMap<&str, i64>,
    ) -> Option<Derived> {
        let (pkg, now) = (self.pkg, self.now);
        match template {
            "Act1HalfidleUpgradeChar" => {
                if param.first().map(String::as_str) != Some(crate::halfidle::ID)
                    || !crate::halfidle::missions::active(state, pkg, now)
                {
                    return None;
                }
                let target = param.get(1)?.parse::<i64>().ok()?;
                let phase = param.get(3)?.parse::<i64>().ok()?;
                let progress = crate::halfidle::missions::Progress::read(state).elite_count(phase);
                Some(Derived::Progress { progress, target })
            }
            crate::act35side::MEDAL_TEMPLATE => Some(Derived::Progress {
                progress: crate::act35side::cleared_courses(state, pkg, param.first()?)?,
                target: param_num(param, 1, 0),
            }),
            activity::act44side::MEDAL_TEMPLATE => {
                let target = param_num(param, 1, 0);
                let id = param.first()?;
                let (progress, target) = if crate::act27side::is_activity(id) {
                    crate::act27side::medal_progress(state, pkg, now, target)?
                } else {
                    crate::act44side::medal_progress(state, pkg, now, id, target)?
                };
                (target > 0).then_some(Derived::Progress { progress, target })
            }
            activity::act42side::MEDAL_TEMPLATE => Some(Derived::Progress {
                progress: crate::act42side::medal_progress(state, pkg, now)?,
                target: param_num(param, 1, 0),
            }),
            crate::act13d5::MEDAL_TEMPLATE => Some(Derived::Progress {
                progress: crate::act9d0::read_count(state, pkg, param.first()?)?,
                target: param_num(param, 1, 0),
            }),
            ARKODC_VAR_MEDAL => {
                let topic = param.first().filter(|topic| !topic.is_empty())?;
                let variable = param.get(1).filter(|variable| !variable.is_empty())?;
                let target = param_num(param, 2, 0);
                let progress = state.get_i64(&["arkodc", "topics", topic, "varSeqs", variable])?;
                (target > 0).then_some(Derived::Progress { progress, target })
            }
            "Act1ArcadeCollectAllBadge" => {
                crate::arcade::has_all_badges(state, pkg, now, param.first()?).map(Derived::Flag)
            }
            dtnext_rules_core::medal::FOOTBALL_TEMPLATE => {
                let activity = param.first()?;
                let target = param.get(1)?.parse::<i64>().ok()?;
                let net = param.get(2)?.parse::<i64>().ok()?;
                if target <= 0 || net <= 0 {
                    return None;
                }
                let progress = crate::football::medal_progress(state, pkg, activity, net, param.get(3)?)?;
                Some(Derived::Progress { progress, target })
            }
            "ActivityEnemyDuelRank" => {
                let activity = param.first()?;
                let limit = param.get(1)?.parse::<i64>().ok()?;
                let target = param.get(2)?.parse::<i64>().ok()?;
                let progress = crate::enemy_duel::rank_progress(state, activity, limit)?;
                (target > 0).then_some(Derived::Progress { progress, target })
            }
            crate::act55side::MEDAL_ALL => {
                crate::act55side::completed_all(state, pkg, param.first()?).map(Derived::Flag)
            }
            crate::act55side::MEDAL_SCORE => {
                let score = crate::act55side::high_score(state, param.first()?, param.get(1)?)?;
                let target = param.get(2)?.parse::<i64>().ok()?;
                Some(Derived::Flag(score >= target))
            }
            crate::act29side::MEDAL_FORMS | crate::act29side::MEDAL_DAILY => {
                let id = param.first()?.as_str();
                let target = param.get(1)?.parse::<i64>().ok()?;
                let progress = if template == crate::act29side::MEDAL_FORMS {
                    crate::act29side::discovered_forms(state, pkg, id)?
                } else {
                    crate::act29side::daily_completed(state, id)
                        .max(crate::activities::missions::saved_tuning_completions(state, pkg, id))
                };
                (target > 0).then_some(Derived::Progress { progress, target })
            }
            "ActivityCostAgenda" => {
                let configured = param.first()?.as_str();
                let id = crate::act13side::reward_period_id(pkg, now)?;
                if !matches!(configured, crate::act13side::ORIGINAL | crate::act13side::RERUN) {
                    return None;
                }
                let target = if id == crate::act13side::ORIGINAL {
                    50
                } else {
                    param.get(1)?.parse::<i64>().ok()?
                };
                let progress = crate::act13side::agenda_spent(state, id)
                    .max(crate::act13side::agenda_spent(state, crate::act13side::ORIGINAL));
                Some(Derived::Progress { progress, target })
            }
            "ActivityReachPrestigeLevel" => {
                let configured = param.first()?.as_str();
                let id = crate::act13side::reward_period_id(pkg, now)?;
                if !matches!(configured, crate::act13side::ORIGINAL | crate::act13side::RERUN) {
                    return None;
                }
                let target = param.get(1)?.parse::<i64>().ok()?;
                let progress = crate::act13side::prestige_count(state, pkg, id, param.get(2)?)?;
                Some(Derived::Progress { progress, target })
            }
            "ActivityCoinCost" => consumption::evaluate(self, baselines, state, param),
            "ActivityHoldTaichi" if activity::act9d0::rewarding(pkg, param.first()?, now) => {
                counter_progress(baselines, state, template, param, param_num(param, 1, 0))
            }
            "ActivityKilledTotal" | "ActivityCutTree" | "ActivityConfinementTotal"
            | "Act25SideSimpleEventAtLeast" => {
                counter_progress(baselines, state, template, param, param_num(param, 2, 0))
            }
            "ActivityBattleHeal" | activity::act46side::MEDAL_TEMPLATE => {
                counter_progress(baselines, state, template, param, param_num(param, 1, 0))
            }
            "ActVecBreakV2SimpleEventAtLeast" => {
                counter_progress(baselines, state, template, param, param_num(param, 3, 0))
            }
            _ => self.progress(state, template, param)
                .map(|(progress, target)| Derived::Progress { progress, target }),
        }
    }

    fn progress(
        &self,
        state: &mut PlayerState,
        template: &str,
        param: &[String],
    ) -> Option<(i64, i64)> {
        let (pkg, now) = (self.pkg, self.now);
        match template {
            crate::act38side::MEDAL_TEMPLATE => Some((
                crate::act38side::medal_progress(state, pkg, now, param.first()?)?,
                param_num(param, 1, 0),
            )),
            "ActivityUnlockSiracusaArea" => {
                // param = [分号分隔的区域 id 清单, 目标数量]；`siracusaMap.area` 里值 > 0 的区域
                // 视为已解锁（真实档 9/9，与官服 val=[[9,9]] 零差异）。
                let wanted = split_stat_list(param.first().map(String::as_str).unwrap_or(""));
                if wanted.is_empty() {
                    return None;
                }
                let target = match param_num(param, 1, 0) {
                    value if value > 0 => value,
                    _ => wanted.len() as i64,
                };
                let Some(Value::Object(area)) = state.get(&["siracusaMap", "area"]) else {
                    return None;
                };
                let progress = wanted
                    .iter()
                    .filter(|id| area.get(id.as_str()).and_then(Value::as_i64).unwrap_or(0) > 0)
                    .count() as i64;
                Some((progress, target))
            }
            "Act25SideFinInvestigation" => {
                let edition = self.lone_trail?;
                let target = param_num(param, 0, 0);
                (target > 0).then(|| (crate::act25side::completed_areas(state, edition), target))
            }
            "ActivityLikeOperaComment" => {
                // param = [目标点赞数]；进度 = `siracusaMap.opera.like` 的键数（真实档 10/10）。
                let target = param_num(param, 0, 0);
                if target <= 0 {
                    return None;
                }
                let Some(Value::Object(like)) = state.get(&["siracusaMap", "opera", "like"]) else {
                    return None;
                };
                Some((like.len() as i64, target))
            }
            "ActivityTechTreeActive" => {
                crate::act17side::medal_group(pkg, now)?;
                let wanted = split_stat_list(param.first().map(String::as_str).unwrap_or(""));
                if wanted.is_empty() {
                    return None;
                }
                let target = match param_num(param, 1, 0) {
                    value if value > 0 => value,
                    _ => wanted.len() as i64,
                };
                let Some(Value::Object(trees)) = state.get(&["deepSea", "techTrees"]) else {
                    return None;
                };
                let progress = wanted
                    .iter()
                    .filter(|id| trees.get(id.as_str()).and_then(|tree| tree["state"].as_i64()) == Some(2))
                    .count() as i64;
                Some((progress, target))
            }
            "ActivityTreasureGain" => {
                let wanted = split_stat_list(param.first().map(String::as_str).unwrap_or(""));
                if wanted.is_empty() {
                    return None;
                }
                let target = match param_num(param, 1, 0) {
                    value if value > 0 => value,
                    _ => wanted.len() as i64,
                };
                let progress = crate::act17side::medal_treasure_count(state, pkg, now, &wanted)?;
                Some((progress, target))
            }
            "CharmUnlock" => {
                // param = [分号分隔的标志物 id 清单, 目标数量]；官服语义是**活动期内新解锁**的标志物数，
                // 不是拥有量：真实存档 `charm.charms` 恰好 48 键 = 清单全部 id（值全为 1），官服 val
                // 却是 [[1,48]] fts=-1（2026-11-12 官服存档对拍）。按拥有量回算会把这两枚一律点亮，
                // 属于确定性误达成。存档里没有「获得时间」、本仓也没有解锁标志物的事件端点 ⇒
                // 无法重算，退出回算保留存档原值（等有事件源再按活动窗口累加）。
                None
            }
            "GainCarAccessories" => None,
            "ActivityFinishCharCardTask" => {
                // param = [目标角色数]；进度 = `siracusaMap.card` 里「全部任务环 state==3」的角色数
                // （真实档 10/10，与第二枚官服 val=[[10,10]] 一致；第一枚官服 [[7,7]] 是事件时点
                // 冻结值——回算只会更高，已达成条目因 `fts>0` 冻结不受影响，记 WEAK）。
                let target = param_num(param, 0, 0);
                if target <= 0 {
                    return None;
                }
                let Some(Value::Object(cards)) = state.get(&["siracusaMap", "card"]) else {
                    return None;
                };
                let mut progress = 0i64;
                for card in cards.values() {
                    let Some(rings) = card.get("taskRing").and_then(Value::as_object) else {
                        continue;
                    };
                    if rings.is_empty() {
                        continue;
                    }
                    let finished = rings
                        .values()
                        .all(|ring| ring.get("state").and_then(Value::as_i64).unwrap_or(0) >= 3);
                    if finished {
                        progress += 1;
                    }
                }
                Some((progress, target))
            }
            "ActVecBreakV2PassStageBeforeTime" => {
                // param = [活动 id, 通关门槛, 分号分隔的核心突破关卡清单, 截止时间戳]；语义是
                // 「在活动开始一周内 3★ 完成全部核心突破关」，因此目标 = 清单关数（数据没有单独的目标位）。
                // 截止时间之后的同步不再处理：既不可能再达成，也不把已有 val 改小（进度只增不减由
                // refresh 保证，这里直接返回 None 保留存档原值）。
                let gate = param_num(param, 1, 3).max(2);
                let wanted = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
                if wanted.is_empty() {
                    return None;
                }
                let deadline = param
                    .get(3)
                    .and_then(|raw| raw.trim().parse::<i64>().ok())
                    .unwrap_or(0);
                if deadline > 0 && now > deadline {
                    return None;
                }
                if state.get(&["dungeon", "stages"]).is_none() {
                    return None;
                }
                let progress = wanted
                    .iter()
                    .filter(|id| {
                        state
                            .get_i64(&["dungeon", "stages", id.as_str(), "state"])
                            .unwrap_or(0)
                            >= gate
                    })
                    .count() as i64;
                Some((progress, wanted.len() as i64))
            }
            "ActVecBreakV2PassStageWithBuff" => {
                // param = [通关门槛, 分号分隔的核心突破关卡清单, 目标数量, 分号分隔的允许补给 rune 清单]；
                // 语义「活动期间 3★ 完成全部核心突破关，且首通时携带的战备补给都在允许集合内」。
                // 本仓在 vec_break 进攻首通时把开战瞬间的 activatedBuff 快照写进
                // dnExt.vecBreak.medalClear.<stageId>，这里只做集合判定：
                // - 缺记录（旧档 / 非 vecBreak 路径通关）= 未达成，不回算；
                // - 快照越界 = 该关永久不计（重打不是首通，官服同样不可补救）。
                let mut index = 0usize;
                while index < param.len() && param[index].trim().parse::<i64>().is_err() {
                    index += 1;
                }
                let wanted = split_stat_list(param.get(index + 1).map(String::as_str).unwrap_or(""));
                let allowed = split_stat_list(param.get(index + 3).map(String::as_str).unwrap_or(""));
                if wanted.is_empty() || allowed.is_empty() {
                    return None;
                }
                let target = match param_num(param, index + 2, 0) {
                    value if value > 0 => value,
                    _ => wanted.len() as i64,
                };
                let progress = wanted
                    .iter()
                    .filter(|id| {
                        crate::vec_break::stored_medal_clear(state, id)
                            .map(|snapshot| {
                                snapshot
                                    .iter()
                                    .all(|rune| allowed.iter().any(|known| known == rune))
                            })
                            .unwrap_or(false)
                    })
                    .count() as i64;
                Some((progress, target))
            }
            _ => None,
        }
    }
}

/// 战斗结算先写回区域和创伤干预状态，再按本场助战与挑战结果计算进度。
pub(crate) struct Act42D0Battle<'a> {
    pub activity_id: &'a str,
    pub completed_challenges: i64,
    pub assist_pass: bool,
}

impl Act42D0Battle<'_> {
    pub(crate) fn includes(&self, def: &MedalDef) -> bool {
        matches!(
            def.template.as_str(),
            "Act42D0UnlockArea" | "Act42D0UseAssistPassStage" | "Act42D0FinishChallenge"
        ) && def.params.first().is_some_and(|id| id == self.activity_id)
    }

    pub(crate) fn progress(
        &self,
        state: &mut PlayerState,
        def: &MedalDef,
        previous: i64,
    ) -> Option<(i64, i64)> {
        Some(match def.template.as_str() {
            "Act42D0UnlockArea" => {
                let area_id = def.params.get(1)?;
                let unlocked = state
                    .get(&["activity", "TYPE_ACT42D0", self.activity_id, "areas", area_id])
                    .is_some_and(|area| area.is_object());
                (i64::from(unlocked), 1)
            }
            "Act42D0UseAssistPassStage" => (
                previous.saturating_add(i64::from(self.assist_pass)),
                param_num(&def.params, 1, 0),
            ),
            "Act42D0FinishChallenge" => (self.completed_challenges, param_num(&def.params, 1, 0)),
            _ => return None,
        })
    }
}
