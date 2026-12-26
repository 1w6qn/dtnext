use super::*;

impl EffectState {
    pub(in super::super) fn open_directive_choice(
        &mut self,
        context: &EffectContext<'_>,
        economy: &Economy,
    ) -> RuleResult {
        let season = context.season;
        let Some(effect) = band_buffs(season, context.band_id)
            .find(|buff| buff.key == "gain_band_skill_from_pool_in_prep")
        else {
            return Ok(());
        };
        let id = effect.text("choice_event")?;
        self.open_skill_choice(context, economy, id, 2, None)
    }

    pub(in super::super) fn open_die_choice(
        &mut self,
        context: &EffectContext<'_>,
        economy: &Economy,
        id: &str,
        inst_id: i32,
    ) -> RuleResult {
        RuleError::reject_if(
            self.directive_choice.is_some(),
            "请先完成当前卫戍协议指令选择",
        )?;
        self.open_skill_choice(context, economy, id, 3, Some(inst_id))
    }

    fn open_skill_choice(
        &mut self,
        context: &EffectContext<'_>,
        economy: &Economy,
        id: &str,
        count: usize,
        die: Option<i32>,
    ) -> RuleResult {
        let season = context.season;
        let choice = &season["effectChoiceInfoDict"][id];
        RuleError::internal_if(
            choice["choiceEventId"] != id || choice["choiceType"] != 5,
            "无效的卫戍协议指令选择事件",
        )?;
        let pool = self.shuffled_directives(context, economy, die)?;
        RuleError::reject_if(pool.len() < count, "卫戍协议可替换的随机指令不足")?;
        self.directive_choice = Some(DirectiveChoice {
            id: id.to_owned(),
            options: pool
                .into_iter()
                .take(count)
                .enumerate()
                .map(|(slot, id)| PreparationSlot {
                    unit_id: id.to_owned(),
                    slot_id: slot as u8,
                    price: 0,
                })
                .collect(),
        });
        Ok(())
    }

    fn shuffled_directives<'a>(
        &self,
        context: &EffectContext<'a>,
        economy: &Economy,
        die: Option<i32>,
    ) -> RuleResult<Vec<&'a str>> {
        let season = context.season;
        let bands = season["bandDataListDict"]
            .as_object()
            .or_internal("卫戍协议缺少随机指令来源")?;
        let current = self.directive_id(season, context.band_id, context.round, economy);
        let multi = context.mode_id.starts_with("mode_multi_");
        let mut pool = BTreeSet::new();
        for (band_id, band) in bands {
            if (die.is_none() && band_id == context.band_id)
                || (!multi && band_id == "band_protect")
                || band["inactiveModeIdList"]
                    .as_array()
                    .is_some_and(|modes| modes.iter().any(|mode| mode == context.mode_id))
            {
                continue;
            }
            let (mut skill_id, _, _) = self.resolve_skill_from(
                season,
                band_effect(season, band_id),
                context.round,
                economy,
            );
            // 锁定的占位指令可沿解锁链查找。已有可用低阶指令时保留当前等级。
            if !supported_random_directive(season, skill_id) {
                if let Some(unlocked) = season["skillInfoDataDict"][skill_id]["unlockEffectId"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                {
                    skill_id = self
                        .resolve_skill_from(season, unlocked, context.round, economy)
                        .0;
                }
            }
            if skill_id != current && supported_random_directive(season, skill_id) {
                pool.insert(skill_id);
            }
        }
        let mut pool: Vec<_> = pool.into_iter().collect();
        let seed = (u64::from(self.seed as u32) << 8) | u64::from(context.round);
        let seed = seed ^ 0x736b_696c_6c32 ^ die.map_or(0, |id| u64::from(id as u32) << 32);
        pool.shuffle(&mut StdRng::seed_from_u64(seed));
        Ok(pool)
    }

    pub(in crate::multiplayer::autochess) fn directive_choice(&self) -> Option<&DirectiveChoice> {
        self.directive_choice.as_ref()
    }

    pub(in crate::multiplayer::autochess) fn pick_directive(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        args: &Value,
    ) -> RuleResult {
        let slot = args["slotId"]
            .as_u64()
            .and_then(|n| u8::try_from(n).ok())
            .or_bad_request("无效的卫戍协议指令槽位")?;
        let choice = self
            .directive_choice
            .as_ref()
            .or_bad_request("没有待选的卫戍协议指令")?;
        let option = choice
            .options
            .iter()
            .find(|option| option.slot_id == slot)
            .or_bad_request("卫戍协议指令选项不存在")?;
        let mut effects = self.clone();
        let mut next = economy.clone();
        effects.selected_directive = Some(option.unit_id.clone());
        effects.directive_choice = None;
        let band = effects.directive_band(context.season, context.band_id);
        next.reset_promotion_bonuses(context.data, context.season, band)?;
        self.commit_shop(context, economy, effects, next, false)
    }
}

fn supported_random_directive(season: &Value, id: &str) -> bool {
    let kind = &season["skillInfoDataDict"][id]["skillType"];
    if *kind == 2 || *kind == "ACTIVE" {
        return active_skill(season, id).is_some();
    }
    // PC 2.8.01 会把被动指令的技能状态 ID 当作符文，额外下发战斗效果可能重复生成战地医疗。
    (*kind == 1 || *kind == "PASSIVE")
        && id == "aceffect_band_61"
        && buffs(season, id).any(|effect| effect.key == "auto_chess_change_map")
}
