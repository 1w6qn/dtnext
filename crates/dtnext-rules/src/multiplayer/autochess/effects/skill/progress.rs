use super::*;

impl DirectiveProgress {
    fn usage(&self, skill: &Value, round_uses: u8) -> (u8, u8) {
        let count = byte(&skill["skillAvailCount"]);
        // FBO 保留客户端的枚举数值，JSON 使用枚举名。
        let availability = &skill["skillAvailType"];
        match (availability.as_i64(), availability.as_str()) {
            (Some(3), _) | (_, Some("COOLDOWN")) => (self.uses, 0),
            (Some(2), _) | (_, Some("ALL_LIMIT")) => (self.uses, count),
            (Some(1), _) | (_, Some("ROUND_RESET")) => (round_uses, count),
            _ => (round_uses, 0),
        }
    }

    fn cost(&self, season: &Value, id: &str, skill: &Value) -> u8 {
        let growth = buffs(season, id)
            .find(|effect| effect.key == "skill_cost_grow_per_use")
            .and_then(|effect| effect.number("count").ok())
            .unwrap_or(0)
            .saturating_mul(i32::from(self.uses));
        i32::from(byte(&skill["skillCost"]))
            .saturating_add(growth)
            .saturating_sub(self.cost_discount)
            .clamp(0, i32::from(u8::MAX)) as u8
    }
}

impl EffectState {
    pub(in crate::multiplayer::autochess) fn directive_id<'a>(
        &self,
        season: &'a Value,
        band_id: &str,
        round: u8,
        economy: &Economy,
    ) -> &'a str {
        self.resolve_skill(season, band_id, round, economy).0
    }

    pub fn skill_status<'a>(
        &self,
        season: &'a Value,
        band_id: &str,
        mode_id: &str,
        round: u8,
        economy: &Economy,
    ) -> PlayerSkillStatus<'a> {
        let (id, unlock_progress, unlock_target) =
            self.resolve_skill(season, band_id, round, economy);
        let skill = &season["skillInfoDataDict"][id];
        let progress = self.directive_progress.get(id).copied().unwrap_or_default();
        let round_uses = self
            .round_directive_uses
            .get(id)
            .copied()
            .unwrap_or_default();
        let (used_count, limit) = progress.usage(skill, round_uses);
        let cost = progress.cost(season, id, skill);
        let skill_band = skill["bandId"].as_str().unwrap_or(band_id);
        let yan_summons = skill_band == "band_yan2"
            && buffs(season, "bondeffect_yan")
                .find_map(|buff| buff.number("power_bond_char_cnt").ok())
                .is_some_and(|threshold| {
                    economy
                        .bonds
                        .get("yanShip")
                        .is_some_and(|bond| bond.char_cnt >= threshold)
                });
        PlayerSkillStatus {
            id,
            active: (skill["skillType"] == 2 || skill["skillType"] == "ACTIVE")
                && active_skill(season, id).is_some()
                && !yan_summons
                && self.directive_choice.is_none()
                && (economy.special_goods.is_empty()
                    || skill["isUnusableAtSpecialRecruit"] != true)
                && (skill_band != "band_protect"
                    || season["modeDataDict"][mode_id]["modeType"] == "MULTI"
                    || season["modeDataDict"][mode_id]["modeType"] == 2)
                && round >= progress.available_round
                && (limit == 0 || used_count < limit),
            cost,
            used_count,
            limit,
            available_round: progress.available_round,
            unlock_progress,
            unlock_target,
        }
    }

    fn resolve_skill<'a>(
        &self,
        season: &'a Value,
        band_id: &str,
        round: u8,
        economy: &Economy,
    ) -> (&'a str, i32, i32) {
        let effect = self
            .selected_directive
            .as_deref()
            .and_then(|id| season["skillInfoDataDict"].as_object()?.get_key_value(id))
            .map_or_else(|| band_effect(season, band_id), |(id, _)| id.as_str());
        self.resolve_skill_from(season, effect, round, economy)
    }

    pub(super) fn resolve_skill_from<'a>(
        &self,
        season: &'a Value,
        mut effect: &'a str,
        round: u8,
        economy: &Economy,
    ) -> (&'a str, i32, i32) {
        let mut seen = BTreeSet::new();
        while seen.insert(effect) {
            let skill = &season["skillInfoDataDict"][effect];
            let args = &skill["unlockParam"];
            let target = |index: usize| args[index].as_str()?.parse::<i32>().ok();
            let progress = match skill["unlockType"].as_str() {
                Some("band_skill_load_by_round") => Some((i32::from(round), target(0))),
                Some("band_skill_load_by_shop_lv") => Some((economy.shop_level, target(0))),
                Some("band_skill_load_by_coin_cost") => Some((
                    self.previous_coin_cost.saturating_add(self.round_coin_cost),
                    target(0),
                )),
                Some("band_skill_load_by_bond_act_count") => args[0].as_str().map(|bond| {
                    (
                        economy.bonds.get(bond).map_or(0, |status| status.char_cnt),
                        target(1),
                    )
                }),
                _ => None,
            };
            let Some((progress, Some(target))) = progress else {
                break;
            };
            let unlocked = some_or!(
                skill["unlockEffectId"].as_str().filter(|id| !id.is_empty()),
                break
            );
            if progress < target {
                return (effect, progress, target);
            }
            effect = unlocked;
        }
        (effect, 0, 0)
    }

    pub(in super::super) fn finish_skill_preparation(
        &mut self,
        season: &Value,
        band_id: &str,
        round: u8,
        economy: &Economy,
    ) -> RuleResult {
        let id = self.directive_id(season, band_id, round, economy);
        for effect in
            buffs(season, id).filter(|effect| effect.key == "skill_cost_round_grow_reset_on_use")
        {
            let progress = self.progress_mut(id);
            progress.cost_discount = progress
                .cost_discount
                .saturating_add(effect.number("delta")?);
        }
        Ok(())
    }

    pub(in super::super) fn discount_skill_for_purchase(
        &mut self,
        context: &EffectContext<'_>,
        economy: &Economy,
        purchased: &ShopGood,
    ) -> RuleResult {
        let season = context.season;
        let id = self.directive_id(season, context.band_id, context.round, economy);
        for effect in
            buffs(season, id).filter(|effect| effect.key == "skill_cost_reduce_on_buy_bond")
        {
            if economy
                .intrinsic
                .has_bond(season, &purchased.chess_id, effect.text("bond")?)
            {
                let progress = self.progress_mut(id);
                progress.cost_discount = progress
                    .cost_discount
                    .saturating_add(effect.number("count")?);
            }
        }
        Ok(())
    }

    pub(super) fn spend_skill(
        &mut self,
        economy: &mut Economy,
        status: &PlayerSkillStatus<'_>,
    ) -> RuleResult {
        let cost = i32::from(status.cost);
        economy.spend(cost)?;
        self.round_coin_cost = self.round_coin_cost.saturating_add(cost);
        let progress = self.progress_mut(status.id);
        progress.uses = progress.uses.saturating_add(1);
        let uses = self
            .round_directive_uses
            .entry(status.id.to_owned())
            .or_default();
        *uses = uses.saturating_add(1);
        Ok(())
    }

    pub(super) fn progress_mut(&mut self, id: &str) -> &mut DirectiveProgress {
        self.directive_progress.entry(id.to_owned()).or_default()
    }

    pub(super) fn skill_rng(&self, round: u8, id: &str) -> StdRng {
        let uses = self
            .directive_progress
            .get(id)
            .map_or(0, |progress| progress.uses);
        let seed = (u64::from(self.seed as u32) << 16) | (u64::from(round) << 8) | u64::from(uses);
        StdRng::seed_from_u64(seed)
    }
}
