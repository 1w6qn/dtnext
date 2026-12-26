use super::*;

impl EffectState {
    pub(in crate::multiplayer::autochess) fn retain_character_targets(
        &mut self,
        economy: &Economy,
    ) {
        let present = |id: &i32| economy.characters.contains_key(id);
        self.skill_bond_max_add.retain(|id, _| present(id));
        self.extra_preparation_end = self.extra_preparation_end.filter(|(id, _)| present(id));
        self.battle_skill_effects.retain(|effect| {
            effect.target_type != BattleSkillTarget::Character || present(&effect.effect_param)
        });
    }

    pub(crate) fn skill_bond_max_add(&self) -> &BTreeMap<i32, i16> {
        &self.skill_bond_max_add
    }

    pub(crate) fn battle_skill_effects(&self) -> &[BattleSkillEffect] {
        &self.battle_skill_effects
    }

    pub(in super::super) fn activate_seat_tactics(&mut self, economy: &Economy) {
        if self.battle_tactics.is_empty() {
            return;
        }
        let mut bench = 0;
        let mut rows = BTreeMap::<i32, usize>::new();
        for id in economy.characters.keys() {
            let Some(position) = economy.positions.get(id) else {
                continue;
            };
            let cell = position.position;
            if economy.board_cells.character_bench.contains(&cell) {
                bench += 1;
            } else if economy.board_cells.battlefield.contains(&cell) {
                *rows.entry(cell >> 16).or_default() += 1;
            }
        }
        let largest_row = rows.values().copied().max().unwrap_or(0);
        for (id, tactic) in &self.battle_tactics {
            let active = match *tactic {
                BattleTactic::Global => continue,
                BattleTactic::BenchAtLeast(count) => bench >= count,
                BattleTactic::BenchAtMost(count) => bench <= count,
                BattleTactic::SameRowAtLeast(count) => largest_row >= count,
            };
            if active {
                self.battle_skill_effects.push(BattleSkillEffect {
                    effect_id: id.clone(),
                    effect_param: 0,
                    target_type: BattleSkillTarget::Seat,
                });
            }
        }
    }

    pub(super) fn mark_battle_effect(
        &mut self,
        season: &Value,
        effect: &Buff<'_>,
        parameter: i32,
        target_type: BattleSkillTarget,
    ) -> RuleResult {
        let id = effect.text("tag")?;
        if season["effectInfoDataDict"][id]["effectId"] != id {
            return Err(effect.invalid_parameter("tag"));
        }
        let mark = BattleSkillEffect {
            effect_id: id.to_string(),
            effect_param: parameter,
            target_type,
        };
        if self.battle_skill_effects.contains(&mark) {
            return Err(unavailable());
        }
        self.battle_skill_effects.push(mark);
        Ok(())
    }

    pub(in super::super) fn preparation_bond_triggers(&self, event: &str, inst_id: i32) -> usize {
        match self.extra_preparation_end {
            Some((target, count)) if event == "SERVER_PREP_FIN" && inst_id == target => {
                1 + usize::from(count)
            }
            _ => 1,
        }
    }
}
