use super::*;

fn target_ids(param: &[String]) -> Option<(Vec<&str>, i64)> {
    let ids: Vec<_> = stat_ids(param.first()?).collect();
    let target = match param_num(param, 1, 0) {
        n if n > 0 => n,
        _ => ids.len() as i64,
    };
    (!ids.is_empty()).then_some((ids, target))
}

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
        let progress = crate::halfidle::missions::killed_boss_count(state, wanted);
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
                let progress = crate::halfidle::missions::elite_count(state, phase);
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
                let (wanted, target) = target_ids(param)?;
                let areas = state.object_row(&["siracusaMap", "area"]).filter(|row| row.is_object())?;
                let progress = wanted.iter().filter(|id| areas.get_i64_or_zero(id) > 0).count() as i64;
                Some((progress, target))
            }
            "Act25SideFinInvestigation" => {
                let edition = self.lone_trail?;
                let target = param_num(param, 0, 0);
                (target > 0).then(|| (crate::act25side::completed_areas(state, pkg, edition), target))
            }
            "ActivityLikeOperaComment" => {
                let target = param_num(param, 0, 0);
                if target <= 0 {
                    return None;
                }
                Some((state.object_len(&["siracusaMap", "opera", "like"])? as i64, target))
            }
            "ActivityTechTreeActive" => {
                crate::act17side::medal_group(pkg, now)?;
                let (wanted, target) = target_ids(param)?;
                let trees = state.object_row(&["deepSea", "techTrees"]).filter(|row| row.is_object())?;
                let progress = wanted.iter().filter(|id| {
                    trees.member(id).and_then(|tree| tree.get_i64("state")) == Some(2)
                }).count() as i64;
                Some((progress, target))
            }
            "ActivityTreasureGain" => {
                let (wanted, target) = target_ids(param)?;
                let progress = crate::act17side::medal_treasure_count(state, pkg, now, &wanted)?;
                Some((progress, target))
            }
            "CharmUnlock" => {
                // 官服存档中持有全部 48 个标志物时进度仍可能为 1。缺少获得时间，不能用当前持有量回算活动期新增数。
                None
            }
            "GainCarAccessories" => None,
            "ActivityFinishCharCardTask" => {
                // 任务全完成的角色数可能超过勋章点亮时的值，已达成进度应冻结。
                let target = param_num(param, 0, 0);
                if target <= 0 {
                    return None;
                }
                let progress = state.object_rows(&["siracusaMap", "card"])?
                    .filter_map(|(_, card)| card.member("taskRing"))
                    .filter(|rings| {
                        rings.field_count().is_some_and(|n| n > 0)
                            && rings.entries().all(|(_, ring)| ring.get_i64_or_zero("state") >= 3)
                    })
                    .count() as i64;
                Some((progress, target))
            }
            "ActVecBreakV2PassStageBeforeTime" => {
                // 目标是截止前完成全部核心突破关，参数未单列数量。截止后保留已有进度。
                let gate = param_num(param, 1, 3).max(2);
                let wanted: Vec<_> = stat_ids(param.get(2)?).collect();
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
                let stages = state.object_row(&["dungeon", "stages"])?;
                let progress = wanted.iter()
                    .filter(|id| stages.member(id).is_some_and(|stage| stage.get_i64_or_zero("state") >= gate))
                    .count() as i64;
                Some((progress, wanted.len() as i64))
            }
            "ActVecBreakV2PassStageWithBuff" => {
                // 只认首次通关时冻结的战备补给。旧档缺少记录或补给越界时不能靠重打补齐。
                let mut index = 0usize;
                while index < param.len() && param[index].trim().parse::<i64>().is_err() {
                    index += 1;
                }
                let wanted: Vec<_> = stat_ids(param.get(index + 1)?).collect();
                let allowed: Vec<_> = stat_ids(param.get(index + 3)?).collect();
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
                                    .all(|rune| allowed.contains(&rune.as_str()))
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
                    .object_row(&["activity", "TYPE_ACT42D0", self.activity_id, "areas", area_id])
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
