use super::*;

pub(super) struct DiceRewards {
    pub(super) wish: Option<Vec<Value>>,
    pub(super) royal: Option<Vec<Value>>,
    story: bool,
}

impl DiceRewards {
    pub(super) fn needs_scene_roll(&self) -> bool {
        self.royal.is_some() || self.story
    }
}

impl SceneChoice<'_> {
    pub(super) fn settle(
        &mut self,
        draft: &mut ChoiceDraft<'_>,
        route: &SceneRoute,
        portal: Option<&Portal>,
        vision_choice_fee: bool,
        projected: encounter::ProjectedChoice,
        safe_house: Option<Vec<(String, i64)>>,
    ) -> RuleResult<(ChoiceCostReceipt, DiceRewards)> {
        let mut additional_rewards = projected.into_rewards();
        let mut dice = self.preview(&mut additional_rewards, safe_house.is_some())?;
        let rogue_1_node = if self.theme == "rogue_1" {
            cursor_node(&draft.current)
                .and_then(|cursor| cursor.node["type"].as_i64())
                .unwrap_or(0)
        } else {
            0
        };
        let carnival = (rogue_1_node == 128
            && routes::carnival_active(draft.state, &draft.current))
        .then(|| draft.player["property"].clone());
        let divine_applied = self.theme == "rogue_5"
            && coin::resolve_trial(
                draft.state,
                self.pkg,
                self.detail,
                &mut draft.current,
                &mut draft.player,
                self.id,
                self.now,
                self.event_index,
                &mut draft.outcome.push_messages,
            )?;
        if divine_applied {
            additional_rewards.clear();
        }
        let rogue_4_wish_all =
            self.theme == Topic::Rogue4.id() && routes::unconditional_wish(self.id);
        let is_wish = matches!(self.row.ty, CHOICE_WISH | CHOICE_WISH_ALL) && !rogue_4_wish_all;
        if is_wish {
            if self.theme == Topic::Rogue2.id() {
                // 祈愿必须兑现已展示的单件收藏品。
                let has_item = matches!(additional_rewards.as_slice(), [item]
                if item["count"].as_i64() == Some(1) && item["id"].as_str()
                    .and_then(|id| content::roguelike_item_type(self.detail, id)) == Some("RELIC"));
                RuleError::reject_if(!has_item, "得偿所愿选项缺少已展示的收藏品")?;
            }
            dice.wish = Some(additional_rewards);
            return Ok((ChoiceCostReceipt::default(), dice));
        }

        let cost_receipt = self.pay(
            draft,
            route,
            portal,
            vision_choice_fee,
            rogue_1_node,
            divine_applied,
        )?;
        if let Some(before) = carnival {
            routes::carnival_record_payment(
                draft.state,
                &draft.current,
                &before,
                &draft.player["property"],
            )?;
        }
        if self.theme == Topic::Rogue1.id()
            && self.event_type == "SCENE"
            && cost_receipt.paid_gold > 0
        {
            if let Some(scene_id) = self.scene["id"].as_str() {
                crate::ending_details::note_paid_choice(
                    draft.state,
                    self.pkg,
                    &draft.current,
                    scene_id,
                    self.id,
                    cost_receipt.paid_gold,
                )?;
            }
        }
        let redeemed = self.theme == Topic::Rogue1.id()
            && routes::carnival_redeem(
                draft.state,
                self.pkg,
                self.detail,
                &draft.current,
                &mut draft.player,
                self.id,
            )?;
        let trade_failed =
            trade_failed(draft.state, &draft.current, self.id, &self.row.description, self.event_index)?;
        if trade_failed || redeemed {
            additional_rewards.clear();
        }
        let skip_fixed = divine_applied || trade_failed || redeemed || dice.needs_scene_roll();
        self.grant_rewards(
            draft,
            route,
            additional_rewards,
            safe_house,
            skip_fixed,
            redeemed,
            rogue_1_node,
        )?;
        if matches!(self.id, "choice_bottle3_2" | "choice_ro5_market_2" | "choice_ro5_market_4"
            | "choice_ro5_market_10" | "choice_ro5_market_12")
        {
            RuleError::reject_if(draft.outcome.items.is_empty(), "当前没有可兑换的收藏品")?;
        }
        Ok((cost_receipt, dice))
    }

    fn preview(
        &self,
        additional_rewards: &mut Vec<Value>,
        safe_house: bool,
    ) -> RuleResult<DiceRewards> {
        if safe_house {
            // 安全屋的六种固定奖励均覆盖旧菜单预览。
            additional_rewards.clear();
        }
        if rewards::dual_recruit_choice(self.theme, &self.row) {
            RuleError::reject_if(
                !rewards::valid_dual_recruit_offer(self.detail, self.theme, additional_rewards),
                "原包未给出本次双职业招募候选，未扣除资源",
            )?;
        }
        let royal_choice = self.theme == Topic::Rogue2.id() && rolls::royal_choice(self.id);
        let story_dice = self.theme == Topic::Rogue2.id() && rolls::is_story_dice_choice(self.id);
        if story_dice {
            // 剧情骰的奖励池由实际结果决定。
            additional_rewards.clear();
        }
        let royal = royal_choice.then(|| std::mem::take(additional_rewards));
        if self.theme == Topic::Rogue4.id() && rewards::grants_story_reward(self.id) {
            additional_rewards.clear();
        }
        Ok(DiceRewards {
            wish: None,
            royal,
            story: story_dice,
        })
    }

    fn pay(
        &mut self,
        draft: &mut ChoiceDraft<'_>,
        route: &SceneRoute,
        portal: Option<&Portal>,
        vision_choice_fee: bool,
        rogue_1_node: i64,
        divine_applied: bool,
    ) -> RuleResult<ChoiceCostReceipt> {
        let mut cost_receipt = ChoiceCostReceipt::default();
        if let Some(relic) = routes::story_relic_cost(self.id) {
            routes::consume_story_relic(draft.state, &mut draft.current, relic)?;
            if self.theme == Topic::Rogue3.id() {
                routes::sync_vision_cap(&mut draft.current, self.pkg);
            }
        } else if let Some(cost) =
            scene::authored_idea_cost(&self.row).filter(|_| self.theme == Topic::Rogue4.id())
        {
            let item =
                scene::authored_idea_id(self.detail).or_bad_request("原包未确认该选项所需构想")?;
            crate::rogue_4_mechanics::consume_item(&mut draft.current, item, cost)?;
        } else if self.theme == "rogue_5" && self.id == "choice_ro5_market_32" {
            let cost = scene::garden_instrument_cost(&self.row)
                .or_bad_request("原包未确认追忆仪的生命上限费用")?;
            pay_choice_resource(
                &mut draft.player,
                &mut draft.current,
                SpendKind::HpMax { clamp: true },
                cost,
                "目标生命上限不足",
            )?;
        } else if self.theme == "rogue_5" && routes::garden_pacify_fee(&self.row).is_some() {
            routes::apply_garden_pacification(
                draft.state,
                self.pkg,
                &mut draft.current,
                &mut draft.player,
                self.scene["id"].as_str().unwrap_or_default(),
                &self.row,
            )?;
        } else if !divine_applied
            && !(self.theme == "rogue_5" && self.id == "choice_ro5_market_39")
            && self.has_described_fee(route, portal.is_some(), vision_choice_fee, rogue_1_node)
        {
            if matches!(portal, Some(Portal::GridPayment)) {
                draft.outcome.push_messages.extend(scrap::consume_by_kind(
                    self.pkg,
                    &mut draft.current,
                    scrap::Kind::Move,
                    1,
                    None,
                )?);
            } else if !matches!(portal, Some(Portal::GridEntry))
                && !routes::archive_choice_cost(
                    draft.state,
                    self.pkg,
                    &mut draft.current,
                    &mut draft.player,
                    self.id,
                )?
                && !routes::uses_idea_instead(self.id)
                && !(rogue_1_node == 128 && routes::theater_act(&draft.current) == 13)
            {
                self.charge(draft, &mut cost_receipt)?;
            }
            if self.theme == "rogue_2"
                && self.scene["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("scene_ro2_ent1_"))
            {
                if let Some(next) =
                    routes::printer_followup(draft.state, &draft.current, self.id, self.event_index)?
                {
                    self.row.next_scene = next.to_owned();
                }
            }
        }
        Ok(cost_receipt)
    }

    fn has_described_fee(
        &self,
        route: &SceneRoute,
        is_portal: bool,
        vision_choice_fee: bool,
        rogue_1_node: i64,
    ) -> bool {
        route.authored_chance
            || (self.theme == "rogue_1" && self.id == "choice_bottle3_2")
            || (self.theme == "rogue_5" && self.id.starts_with("choice_ro5_market_")
                && incident_has_cost(&self.row.description))
            || self.event_type == "GAME_INIT_SUPPORT"
            || rogue_1_node == 128
            || (route.incident
                && (self.theme == "rogue_1" || incident_has_cost(&self.row.description)))
            || vision_choice_fee
            || (self.id.starts_with("choice_ro4_ent3_") && incident_has_cost(&self.row.description))
            || (self.theme == "rogue_2"
                && self.event_type == "SCENE"
                && (tagged_loss(&self.row.description).is_some() || self.id == "choice_ro2_5_1"))
            || (self.theme == "rogue_2"
                && (self.id == "choice_ro2_teleport_1"
                    || self.scene["id"]
                        .as_str()
                        .is_some_and(routes::is_archive_story)))
            || is_portal
            || (self.theme == Topic::Rogue3.id()
                && (self.id.starts_with("choice_ro3_ex2_")
                    || self.row.description.contains("坍缩值")))
            || (self.theme == "rogue_5"
                && matches!(self.id, "choice_ro5_bosslokk_4" | "choice_ro5_heaven3_1"))
            || (self.theme == "rogue_6"
                && (self.row.description.contains("零件箱容量")
                    || matches!(self.id, "choice_ro6_final1_8" | "choice_ro6_final1_10")))
    }

    pub(super) fn charge(
        &self,
        draft: &mut ChoiceDraft<'_>,
        receipt: &mut ChoiceCostReceipt,
    ) -> RuleResult {
        let cost = DescribedCost::read(self.theme, &self.row.description);
        apply_choice_cost(
            cost,
            draft.state,
            self.pkg,
            self.theme,
            &mut draft.current,
            &mut draft.player,
            &self.row,
            &mut draft.outcome.push_messages,
            receipt,
        )?;
        crate::collection::nonbattle_hp_loss(draft.state, self.theme, receipt.paid_hp);
        if self.theme == Topic::Rogue5.id() && receipt.paid_hp > 0 {
            routes::record_copper_hp_cost(self.pkg, &mut draft.current, receipt.paid_hp);
        }
        Ok(())
    }
}
