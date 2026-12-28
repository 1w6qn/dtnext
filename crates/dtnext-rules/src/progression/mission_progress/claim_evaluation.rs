//! Mission evaluation and claiming share parsed mission records, not eligibility or mutations.

pub(super) mod claims {
    use dtnext_rules_core::some_or;
    use super::super::*;

    pub(crate) enum ClaimReward {
        Standard(MissionProgress),
        Special { recipient: String, amount: i64 },
    }

    pub(crate) fn claim_reward(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        meta: &MissionDef,
    ) -> Option<ClaimReward> {
        use dtnext_rules_core::mission::{claim_progress, ClaimGate};

        let mut special_recipient = None;
        let progress = claim_progress(
            state, pkg, meta,
            |state| match meta.ty.as_str() {
                "DAILY" if meta.mission_group != daily_mission_group(pkg, now) => ClaimGate::Expired,
                WEEKLY_MISSION_TYPE if !weekly_open(pkg, meta, now) => ClaimGate::Expired,
                SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE => {
                    if !active_special_operator_weekly(pkg, now, &meta.id) {
                        return ClaimGate::Expired;
                    }
                    if !special_operator_board_unlocked(state, pkg) {
                        return ClaimGate::Locked;
                    }
                    special_recipient = crate::special_operator::pinned_recipient(state, pkg);
                    if special_recipient.is_some() { ClaimGate::Open } else { ClaimGate::Locked }
                }
                _ => ClaimGate::Open,
            },
        )?;
        let Some(recipient) = special_recipient else {
            return Some(ClaimReward::Standard(progress));
        };
        let amount = meta.rewards.iter()
            .filter(|reward| reward.item_type == "SO_CHAR_EXP" && reward.count > 0)
            .fold(0i64, |sum, reward| sum.saturating_add(reward.count));
        if amount == 0 || !crate::special_operator::can_gain_exp(state, pkg, &recipient) {
            return None;
        }
        Some(ClaimReward::Special { recipient, amount })
    }

    pub(crate) enum PeriodClaim {
        PointsOnly,
        ExchangeTiers,
    }

    pub(crate) const MISSION_CLAIM_RULE: &str = "确认并领取已完成的任务";

    pub(crate) fn mark_progress_claimed(
        state: &mut PlayerState,
        meta: &MissionDef,
        progress: MissionProgress,
    ) -> RuleResult {
        if progress.write(state, meta, MISSION_STATE_CLAIMED)? {
            state.record_rule(MISSION_CLAIM_RULE);
        }
        Ok(())
    }

    pub(crate) fn mark_group_claimed(
        state: &mut PlayerState,
        path: &[&str],
        out: &mut MissionOutcome,
    ) -> RuleResult {
        crate::reward_claim::mark(state, path, 1, "组内全部任务已领取，领取任务组奖励")?;
        out.group_rewards = out.reward_items.clone();
        out.changed = true;
        Ok(())
    }

    pub(crate) fn confirm_standard(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        meta: MissionDef,
        progress: MissionProgress,
        out: &mut MissionOutcome,
        period_claim: PeriodClaim,
        rules: &MissionRules,
    ) -> RuleResult {
        mark_progress_claimed(state, &meta, progress)?;
        out.changed = true;
        let mut rewards: Vec<RewardBundle> = Vec::new();
        match meta.ty.as_str() {
            "DAILY" | "WEEKLY" => {
                let is_weekly = meta.ty == "WEEKLY";
                let period = RewardPeriod::current(pkg, now, is_weekly);
                let mut points = state.get_i64_or_zero(&period.balance())
                    .saturating_add(meta.periodical_point);
                state.set_i64(&period.balance(), points)?;
                // 原生单领响应不携带物品；保留档位供其独立的兑换入口展示。
                // 批量确认有 items 回执，可在同一次事务中兑换。
                let tiers = if matches!(period_claim, PeriodClaim::ExchangeTiers) && !period.group.is_empty() {
                    period_rewards_for_group(pkg, is_weekly, &period.group, now)?
                } else {
                    Vec::new()
                };
                for (_, reward_def) in tiers {
                    match claim_period_tier(state, &period, &reward_def, Some(points))? {
                        TierClaim::AlreadyClaimed => continue,
                        TierClaim::Insufficient => break,
                        TierClaim::Claimed(remaining) => {
                            points = remaining;
                            rewards.extend(reward_def.rewards);
                        }
                    }
                }
            }
            _ => rewards.extend(meta.rewards),
        }
        (rules.grant)(state, pkg, now, &rewards, out, &meta.ty)?;
        complete_rewardless_group(state, pkg, &meta.mission_group)?;
        if meta.ty == "MAIN" {
            if let Some(next_meta) = next_main_mission(state, pkg, &meta.id) {
                if activate_mission(state, &next_meta, None)? {
                    refresh_mission(state, pkg, &next_meta)?;
                }
            }
        }
        if meta.ty == "SUB" && !meta.mission_group.is_empty() {
            ensure_group(state, pkg, &meta.mission_group)?;
        }
        unlock_ready_missions(state, pkg, rules)?;
        if meta.have_sub_mission_to_unlock || matches!(meta.ty.as_str(), "MAIN" | "SUB") {
            sync_sub_missions(state, pkg)?;
        }
        Ok(())
    }

    pub(crate) fn confirm_group(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        group_id: &str,
        rules: &MissionRules,
    ) -> RuleResult<MissionOutcome> {
        let mut out = MissionOutcome::default();
        if state.get_i64_or_zero(&["mission", "missionGroups", group_id])
            != 0
        {
            return Ok(out);
        }
        let group = some_or!(load_group(pkg, group_id), return Ok(out));
        if !group_unlocked(state, &group) || !group.is_open(now) || !group_tasks_claimed(state, pkg, &group) {
            return Ok(out);
        }
        (rules.grant)(state, pkg, now, &group.rewards, &mut out, &group.ty)?;
        mark_group_claimed(state, &["mission", "missionGroups", group_id], &mut out)?;
        seed_following_guide_groups(state, pkg, group_id)?;
        sync_sub_missions(state, pkg)?;
        unlock_ready_missions(state, pkg, rules)?;
        Ok(out)
    }

    enum TierClaim {
        AlreadyClaimed,
        Insufficient,
        Claimed(i64),
    }

    fn claim_period_tier(
        state: &mut PlayerState,
        period: &RewardPeriod,
        reward: &PeriodRewardDef,
        current_points: Option<i64>,
    ) -> RuleResult<TierClaim> {
        let claimed = ["mission", "missionRewards", "rewards", period.bucket, &reward.id];
        if state.get_i64_or_zero(&claimed) != 0 {
            return Ok(TierClaim::AlreadyClaimed);
        }
        let balance = period.balance();
        let points = current_points.unwrap_or_else(|| state.get_i64_or_zero(&balance));
        if points < reward.cost {
            return Ok(TierClaim::Insufficient);
        }
        let remaining = points - reward.cost;
        state.set_i64(&balance, remaining)?;
        crate::reward_claim::mark(state, &claimed, 1, "消耗周期任务积分兑换档位奖励")?;
        Ok(TierClaim::Claimed(remaining))
    }

    pub(crate) fn exchange_rewards(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        reward_id: &str,
        rules: &MissionRules,
    ) -> RuleResult<MissionOutcome> {
        let mut out = MissionOutcome::default();
        let (period, reward_def) = some_or!(RewardPeriod::for_reward(pkg, now, reward_id), return Ok(out));
        match claim_period_tier(state, &period, &reward_def, None)? {
            TierClaim::AlreadyClaimed => {
                // 已领取：把奖励内容原样回显（客户端据此停止重试，不重复发货）。
                for reward in &reward_def.rewards {
                    merge_item(&mut out.items, crate::grant::granted_item(reward));
                }
                return Ok(out);
            }
            TierClaim::Insufficient => return Ok(out),
            TierClaim::Claimed(_) => {}
        }
        (rules.grant)(state, pkg, now, &reward_def.rewards, &mut out, period.bucket)?;
        out.changed = true;
        Ok(out)
    }
}

pub(super) mod evaluation {
    use dtnext_rules_core::some_or;
    use dtnext_rules_core::character::assist_rarity_limit;
    use dtnext_rules_core::mission::{counter_or_stage_progress, diy_comfort_value};
    use dtnext_rules_core::tables::UNIEQUIP_TABLE;
    use super::super::*;

    fn char_rarity(pkg: &Package, char_id: &str) -> i64 {
        let rec = some_or!(pkg.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id), return 0);
        // 内容包的 Rarity 是整数枚举（TIER_1=0 … TIER_6=5），任务参数用 1 基星级（4/5/6）。
        if let Some(rarity) = rec.i64("Rarity") {
            return rarity + 1;
        }
        let rarity = some_or!(rec.str("Rarity"), return 0);
        match rarity.rsplit_once('_') {
            Some((_, digits)) => digits.parse::<i64>().unwrap_or(0),
            None => 0,
        }
    }

    fn has_char_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
        if meta.param.len() < 5 {
            return -1;
        }
        let need_phase = int_or(&meta.param[2], 0);
        let need_level = int_or(&meta.param[3], 1);
        let need_rarity = int_or(&meta.param[4], -1);
        let profession = meta.param.get(5).map_or("ALL", String::as_str);
        let Some(chars) = state.object_rows(&["troop", "chars"]) else { return 0 };
        chars.filter(|(_, row)| {
            let level = row.get_i64("level").unwrap_or_default();
            let phase = row.get_i64("evolvePhase").unwrap_or_default();
            // 精英化后等级归 1；更高阶段已跨过低阶段的等级门槛。
            if (phase, level) < (need_phase, need_level) {
                return false;
            }
            let Some(id) = row.get_str("charId") else { return false };
            // 三星养成返还指定的是三星干员，四/五星不能代替。
            (need_rarity <= 0 || char_rarity(pkg, &id) == need_rarity)
                && (profession == "ALL" || dtnext_rules_core::character::char_profession(pkg, &id).as_deref() == Some(profession))
        }).count() as i64
    }

    // HasEquipment 按符合条件的模组数计，同一干员可贡献多次。
    fn has_equipment_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
        if meta.param.len() < 4 {
            return -1;
        }
        let numbers = |param: &str| param.split('^').filter_map(|value| value.parse().ok()).collect::<Vec<i64>>();
        let rarities = numbers(&meta.param[1]);
        let levels = numbers(&meta.param[2]);
        let chars = some_or!(state.object_rows(&["troop", "chars"]), return 0);
        let mut matched = 0;
        for (_, row) in chars {
            if row.get_i64("evolvePhase").unwrap_or_default() < 2 {
                continue;
            }
            let char_id = some_or!(row.get_str("charId"), continue);
            let rarity = char_rarity(pkg, &char_id);
            if !rarities.is_empty() && !rarities.contains(&rarity) {
                continue;
            }
            let equip = some_or!(row.get_value("equip"), continue);
            for (equip_id, entry) in equip.object_entries() {
                if entry.field_i64("locked") != Some(0) {
                    continue;
                }
                let def = some_or!(pkg.record(UNIEQUIP_TABLE, "EquipDict", equip_id), continue);
                // INITIAL 是精二默认的干员证章；只有真正解锁的 ADVANCED 模组才计数。
                if def.i64("Type") != Some(1) || def.str("CharId") != Some(char_id.as_ref()) {
                    continue;
                }
                let level = entry["level"].i64_or_zero();
                if levels.is_empty() || levels.contains(&level) {
                    matched += 1;
                }
            }
        }
        matched
    }

    fn has_room_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
        if meta.param.len() < 4 {
            return -1;
        }
        let need_level = int_or(&meta.param[2], 1);
        let room_type = &meta.param[3];
        let Some(slots) = state.object_rows(&["building", "roomSlots"]) else { return 0 };
        slots.filter(|(_, room)| {
            room.get_str("roomId").as_deref().unwrap_or_default() == room_type.as_str()
                && room.get_i64("level").unwrap_or_default() >= need_level
                && room.get_i64("state") == Some(2)
        }).count() as i64
    }

    /// 历史存档可能保留空栏、已锁栏或失效实例，任务回算只计实际在岗的不同干员。
    fn configured_assist_count(state: &mut PlayerState, package: &Package) -> i64 {
        let Some(Value::Array(entries)) = state.get(&["social", "assistCharList"]) else {
            return 0;
        };
        let unlocked = dtnext_rules_base::meeting_board::completed_friend_assist_slots(state)
            .min(assist_rarity_limit(Some(package)).len());
        entries.iter().take(unlocked)
            .filter_map(|entry| entry["charInstId"].as_i64())
            .filter(|id| state.contains(&["troop", "chars", &id.to_string(), "charId"]))
            .collect::<HashSet<_>>().len() as i64
    }

    /// 从存档回算模板进度；返回 -1 表示该模板无法状态回算（保持原值）。
    pub(crate) fn evaluate_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
        if let Some(value) = counter_or_stage_progress(state, meta) {
            return value;
        }
        match meta.template.as_str() {
            "UpgradeChar" | "EvolveChar" if param_at(meta, 0) == "1" => growth_count(state, meta),
            "UpgradeSpecialization" if param_at(meta, 0) == "1" => mastery_attained(state, meta),
            "HasChar" => has_char_value(state, pkg, meta),
            "HasRoom" => has_room_value(state, meta),
            "SetAssistCharList" if param_at(meta, 0) == "1" => {
                configured_assist_count(state, pkg).min(target_of(meta))
            }
            "DiyComfort" => diy_comfort_value(state, meta),
            "CharIntimacy" => char_intimacy_value(state, pkg, meta),
            "HasEquipment" => has_equipment_value(state, pkg, meta),
            "UpgradePlayer" if meta.param.len() >= 2 => state.get_i64_or_zero(&["status", "level"])
                .max(0)
                .min(int_or(&meta.param[1], 1).max(1)),
            "GainTeamChar" => completed_power_count(state, pkg),
            _ => -1,
        }
    }

    fn char_intimacy_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
        if meta.param.len() < 3 {
            return -1;
        }
        let need = int_or(&meta.param[2], 0);
        if need <= 0 {
            return -1;
        }
        let Ok(curve) = dtnext_rules_core::favor::FavorCurve::from_package(pkg) else { return -1 };
        let chars = some_or!(state.object_rows(&["troop", "chars"]), return 0);
        let points = chars.map(|(_, row)| dtnext_rules_core::favor::whole_points(row.get_f64("favorPoint").unwrap_or(0.0)));
        curve.percent_counts(points).into_iter()
            .filter(|(percent, _)| *percent >= need)
            .map(|(_, count)| count)
            .sum()
    }

    fn growth_count(state: &mut PlayerState, meta: &MissionDef) -> i64 {
        let Ok(phase) = param_at(meta, 2).parse::<i64>() else { return -1 };
        let level = if meta.template == "UpgradeChar" {
            let Ok(level) = param_at(meta, 3).parse::<i64>() else { return -1 };
            level
        } else {
            0
        };
        let Some(chars) = state.object_rows(&["troop", "chars"]) else { return 0 };
        chars.filter(|(_, row)| {
            row.get_str("charId").is_some_and(|id| !id.is_empty())
                && (row.get_i64("evolvePhase").unwrap_or(0), row.get_i64("level").unwrap_or(1))
                    >= (phase, level)
        }).count() as i64
    }

    /// 专精等级链可能在训练结束后才解锁，切换职业也不应丢失其他模板上的专精。
    fn mastery_attained(state: &mut PlayerState, meta: &MissionDef) -> i64 {
        let Ok(need) = param_at(meta, 1).parse::<i64>() else { return -1 };
        if need <= 0 || saved_value(state, meta) > 0 {
            return -1;
        }
        let reached = |skills: &Value| {
            skills.as_array().is_some_and(|entries| entries.iter().any(|skill| {
                skill.field_i64("specializeLevel").is_some_and(|rank| rank >= need)
            }))
        };
        let Some(mut chars) = state.object_rows(&["troop", "chars"]) else { return 0 };
        i64::from(chars.any(|(_, row)| {
            if row.get_i64("evolvePhase").unwrap_or(0) < 2 {
                return false;
            }
            if let Some(Value::Object(profiles)) = row.get_value("tmpl") {
                if !profiles.is_empty() {
                    return profiles.values().any(|profile| profile.get("skills").is_some_and(reached));
                }
            }
            row.get_value("skills").as_ref().is_some_and(reached)
        }))
    }
}
