use super::*;

impl EffectState {
    pub(super) fn use_on_character(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        effect: &Buff<'_>,
        skill_id: &str,
        character: &Character,
        rng: &mut StdRng,
    ) -> RuleResult {
        match effect.key {
            "skill_sell_char_bond_layer" => {
                self.sell_for_bond_layers(context, economy, character)?
            }
            "skill_act_bond_grow_garr_cnt" => {
                self.grant_character_bond_layers(context, economy, effect, skill_id, character)?;
            }
            "skill_trigger_garr_event" => {
                if effect.text("event")? != "SERVER_GAIN" {
                    return Err(effect.invalid_parameter("event"));
                }
                for _ in 0..effect.number("count")? {
                    garrison::on_gain(context, character, economy, self)?;
                }
            }
            "skill_upgrade_char" => economy.promote_character(context, character.inst_id)?,
            "skill_copy_char_with_equip" => {
                economy.copy_character_for_skill(context, character.inst_id)?
            }
            "skill_layer_limit_grow_round" => {
                self.skill_bond_max_add
                    .insert(character.inst_id, i16::from(context.round));
            }
            "skill_garr_event_extra_exec" => {
                let count = u8::try_from(effect.number("count")?)
                    .map_err(|_| effect.invalid_parameter("count"))?;
                if effect.text("event")? != "SERVER_PREP_FIN" || count == 0 {
                    return Err(effect.invalid_parameter("event"));
                }
                self.extra_preparation_end = Some((character.inst_id, count));
            }
            "skill_mark_char_inst_tag" => {
                self.mark_battle_effect(
                    context.season,
                    effect,
                    character.inst_id,
                    BattleSkillTarget::Character,
                )?;
            }
            "skill_transform_char_up_tier" => {
                let tier = (character_tier(context.season, &character.chess_id)? + 1).min(6);
                let mut candidates = context.tier_rewards(economy, tier)?;
                candidates
                    .retain(|good| good.chess_id != normal_id(context.season, &character.chess_id));
                let candidate = candidates.choose(rng).ok_or_else(unavailable)?;
                economy.transform_character_for_skill(
                    context,
                    character.inst_id,
                    &candidate.chess_id,
                )?;
            }
            "skill_remove_gain_bond_char" if effect.number("in_shop")? == 0 => {
                let tier = character_tier(context.season, &character.chess_id)?;
                let bond = effect.text("bond")?;
                let candidates = context.bond_rewards(economy, tier, bond)?;
                let candidate = candidates.choose(rng).ok_or_else(unavailable)?;
                economy.remove_and_grant_for_skill(
                    context,
                    character.inst_id,
                    &candidate.chess_id,
                )?;
            }
            _ => return Err(unavailable()),
        }
        Ok(())
    }

    fn sell_for_bond_layers(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        character: &Character,
    ) -> RuleResult {
        let tier = character_tier(context.season, &character.chess_id)?;
        self.operate_economy(
            context,
            economy,
            "destroyChess",
            &json!({
                "instId": character.inst_id, "chessType": CHAR,
            }),
        )?;
        let activated: Vec<_> = economy
            .bonds
            .iter()
            .filter(|(_, status)| status.is_active)
            .map(|(id, _)| id.clone())
            .collect();
        economy.grant_bond_layers(context, activated, tier)
    }

    fn grant_character_bond_layers(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        effect: &Buff<'_>,
        skill_id: &str,
        character: &Character,
    ) -> RuleResult {
        let bonds: Vec<_> = economy
            .character_bond_ids(context.season, character)
            .into_iter()
            .filter(|id| {
                economy
                    .bonds
                    .get(*id)
                    .is_some_and(|status| status.is_active)
            })
            .collect();
        let layers = effect
            .number("initial_count")?
            .min(effect.number("max_count")?);
        economy.grant_bond_layers(context, bonds, layers)?;
        let skill = &context.season["skillInfoDataDict"][skill_id];
        self.progress_mut(skill_id).available_round = context
            .round
            .saturating_add(byte(&skill["skillAvailCount"]));
        Ok(())
    }
}
