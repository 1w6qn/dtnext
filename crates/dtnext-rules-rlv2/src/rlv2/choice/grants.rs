use super::*;

impl SceneChoice<'_> {
    pub(super) fn grant_rewards(
        &self,
        draft: &mut ChoiceDraft<'_>,
        route: &SceneRoute,
        mut additional_rewards: Vec<Value>,
        safe_house: Option<Vec<(String, i64)>>,
        skip_fixed: bool,
        redeemed: bool,
        rogue_1_node: i64,
    ) -> RuleResult {
        let previewed_rewards = !additional_rewards.is_empty();
        let mut deterministic_items = if skip_fixed {
            Vec::new()
        } else if let Some(rewards) = safe_house
            .or_else(|| rewards::encounter_fixed_rewards(self.id))
            .or_else(|| {
                rewards::exchange_reward(
                    draft.state,
                    self.detail,
                    &draft.current,
                    self.id,
                    self.now,
                )
            })
        {
            rewards
        } else if let Some(rewards) = coin::story_rewards(self.id) {
            additional_rewards.clear();
            rewards
        } else if previewed_rewards && self.row.item_id.is_empty() {
            Vec::new()
        } else {
            choice_deterministic_items(
                draft.state,
                self.pkg,
                &draft.current,
                &draft.player,
                self.theme,
                self.detail,
                &self.row,
                self.id,
                previewed_rewards,
                self.now,
                self.pool,
            )?
        };
        if self.theme == "rogue_2" {
            rewards::add_commission_rewards(
                draft.state,
                self.pkg,
                self.detail,
                &draft.current,
                self.id,
                self.event_index,
                &mut deterministic_items,
            );
            if !previewed_rewards {
                if let Some(relic) = rewards::encounter_relic(draft.state, &draft.current, self.id, self.event_index) {
                    deterministic_items.retain(|(id, _)| !id.starts_with("rogue_2_relic_"));
                    add_choice_reward(&mut deterministic_items, relic.into(), 1);
                }
            }
        }
        if self.theme == Topic::Rogue5.id() {
            self.garden_rewards(draft, &mut deterministic_items, &mut additional_rewards)?;
        }
        if self.theme == Topic::Rogue6.id() {
            self.grid_rewards(draft, route.quiet_room, &mut deterministic_items)?;
        }
        if self.theme == "rogue_1" && !redeemed {
            rewards::theater_rewards(
                draft.state,
                self.detail,
                &mut draft.current,
                rogue_1_node,
                &mut deterministic_items,
                &mut additional_rewards,
                self.event_index,
            );
        }
        let random_support = deterministic_items.is_empty()
            && self.event_type == "GAME_INIT_SUPPORT"
            && self.row.func_icon.ends_with("_unknown");
        if random_support {
            // 内容包未提供开局支援的随机收藏品池。
            let pool = self.rules.relics.pool(
                draft.state,
                self.pkg,
                self.detail,
                &draft.current,
                self.theme,
                "relic",
                self.now,
                rewards::PoolPhase::Support,
            )?;
            if !pool.is_empty() {
                let mut rng =
                    SeededRng::new(crate::rlv2::random::keyed(
                        draft.state, &draft.current, "support", self.event_index,
                    ));
                let pick = rng_below(&mut rng, pool.len());
                deterministic_items.push((pool[pick.min(pool.len() - 1)].clone(), 1));
            }
        }
        draft.outcome.push_messages.extend(
            ChoiceGrants {
                fixed: deterministic_items,
                previewed: additional_rewards,
                random_support,
            }
            .apply(
                draft.state,
                self.pkg,
                self.theme,
                self.detail,
                &mut draft.player,
                &mut draft.current,
                self.now,
                &mut draft.outcome.items,
            )?,
        );
        Ok(())
    }

    fn garden_rewards(
        &self,
        draft: &mut ChoiceDraft<'_>,
        deterministic_items: &mut Vec<(String, i64)>,
        additional_rewards: &mut Vec<Value>,
    ) -> RuleResult {
        if self.row.item_id == "rogue_5_feature_rest_levelcharlimit" {
            deterministic_items.clear();
            add_inventory_relic(draft.state, &mut draft.current, &self.row.item_id, self.now)?;
        }
        if let Some((item, count)) = coin::sky_entry_ap(self.detail, &self.row.item_id) {
            // 基础烛火同时出现在描述与一次性入口效果中，以内容包效果的数量为准。
            deterministic_items.retain(|(id, _)| id != &self.row.item_id && id != &item);
            add_choice_reward(deterministic_items, item, count);
        }
        if self.id == "choice_ro5_heaven3_1" {
            add_choice_reward(deterministic_items, "rogue_5_relic_final_3".into(), 1);
        }
        if self.id == "choice_ro5_spband_43"
            && self.row.ty == 4
            && self.row.item_id == "rogue_5_relic_spband_1"
        {
            let ap = self
                .pkg
                .rogue_module(Topic::Rogue5.id())
                .and_then(|module| module.table("Sky"))
                .and_then(|sky| sky.table("ModuleConsts"))
                .and_then(|row| row.nonempty_str("SkyApItemId"))
                .or_bad_request("原包缺少岁兽残识烛火资源")?;
            // 描述中的 6 指进入时获得的烛火，入口效果由藏品负责发放。
            deterministic_items.retain(|(id, _)| id != ap && id != &self.row.item_id);
            additional_rewards.retain(|item| {
                item.field_str("id")
                    .is_none_or(|id| id != ap && id != self.row.item_id)
            });
            deterministic_items.push((self.row.item_id.clone(), 1));
        }
        Ok(())
    }

    fn grid_rewards(
        &self,
        draft: &mut ChoiceDraft<'_>,
        quiet_room: bool,
        deterministic_items: &mut Vec<(String, i64)>,
    ) -> RuleResult {
        if matches!(self.id, "choice_ro6_normal3_1" | "choice_ro6_normal3_2")
            && !deterministic_items
                .iter()
                .any(|(id, _)| id == "rogue_6_next_weather_1")
        {
            add_choice_reward(deterministic_items, "rogue_6_next_weather_1".into(), 1);
        }
        let road_end = self.id.starts_with("choice_ro6_final");
        let road_path = self.id.starts_with("choice_ro6_evacuate");
        for (count, effect) in description_get_effects(&self.row.description) {
            let kind = if effect.contains("加工品") {
                Some(scrap::Kind::Move)
            } else if effect.contains("自然物") {
                Some(scrap::Kind::Goods)
            } else {
                None
            };
            let pool = match kind {
                Some(scrap::Kind::Move) if road_end && grid::exit_scrap_disabled(self.pkg, &draft.current) => continue,
                Some(scrap::Kind::Move) if road_end => Some("road_end"),
                Some(scrap::Kind::Move) if road_path => Some("road_path"),
                Some(scrap::Kind::Move) if quiet_room && effect.contains("珍贵的加工品") => Some("rare_vehicle"),
                _ => None,
            };
            if let Some(pool) = pool {
                use crate::rlv2::rogue_6::reward_pools;
                let mut rng = reward_pools::rng(draft.state, &draft.current, &format!("{pool}|{}", self.event_index));
                let item = reward_pools::draw_scrap(self.pkg, self.detail, pool, &mut rng)?;
                add_choice_reward(deterministic_items, item, 1);
            } else if let Some(kind) = kind {
                let count = count
                    .trim_end_matches('件')
                    .parse::<i64>()
                    .unwrap_or(1)
                    .clamp(1, 8);
                for n in 0..count {
                    let seed = crate::rlv2::random::keyed(
                        draft.state, &draft.current, "rogue_6.choice-scrap",
                        &format!("{}|{}|{n}", self.id, self.event_index),
                    );
                    if let Some(item) = scrap::random_id(self.pkg, |ty| ty == kind, seed) {
                        add_choice_reward(deterministic_items, item, 1);
                    }
                }
            }
        }
        Ok(())
    }
}
