use dtnext_rules_core::prelude::*;
use dtnext_rules_core::random::{RandomSource, SeededRng};

use super::super::{
    agent, copper_replacement, document, gain_wrath, offer_coin, records, GOLD, TICKET,
};
use super::choices::{qualifies_for_yan_gate, shield_trade, trial_choice, trial_payment};
use super::Settlement;
use crate::rlv2::economy::{ResourceQuote, SpendKind};
use crate::rlv2::{difficulty_effects, random, rogue_5_combat, rogue_5_mechanics, run_counter_add};

pub(in crate::rlv2) fn followup(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
    now: i64,
    event: &str,
    pushes: &mut Vec<Value>,
) -> RuleResult<bool> {
    RuleError::reject_if(
        choice == "choice_ro5_lokk56_2" && !qualifies_for_yan_gate(pkg, current),
        "需要招募至少四名炎国阵营干员",
    )?;
    let mut settlement = Settlement {
        state,
        pkg,
        detail,
        current,
        player,
        now,
        event,
    };
    if settlement.replace_coin(choice)? {
        return Ok(true);
    }
    let mut rng = SeededRng::new(random::keyed(
        settlement.state, settlement.current, "divine-reward", &format!("{choice}|{event}"),
    ));
    let relics = relic_count(choice);
    if relics > 0 {
        if matches!(
            choice,
            "choice_ro5_lokk56_4" | "choice_ro5_lokk56_12" | "choice_ro5_lokk56_13"
        ) {
            settlement.gain_hidden_wrath()?;
        }
        settlement.grant_relics(&mut rng, relics)?;
        return Ok(true);
    }
    settlement.apply_choice(choice, &mut rng, pushes)
}

fn relic_count(choice: &str) -> usize {
    match choice {
        "choice_ro5_spband_1" | "choice_ro5_spband1_1" | "choice_ro5_lokk56_20" => 1,
        "choice_ro5_lokk16_2"
        | "choice_ro5_lokk56_4"
        | "choice_ro5_lokk56_11"
        | "choice_ro5_lokk56_12"
        | "choice_ro5_lokk56_13" => 2,
        "choice_ro5_res6_4" | "choice_ro5_res6_13" | "choice_ro5_heaven3_4" => 1,
        "choice_ro5_ent3_10" | "choice_ro5_ent3_13" => 2,
        "choice_ro5_ent3_22" | "choice_ro5_ent3_25" | "choice_ro5_spband_57" => 3,
        "choice_ro5_ent3_35" | "choice_ro5_ent3_37" => 6,
        _ if trial_choice(choice, 12) => 1,
        _ if trial_choice(choice, 1)
            && !matches!(choice, "choice_ro5_lokk16_1" | "choice_ro5_lokk56_1") =>
        {
            2
        }
        _ => 0,
    }
}

impl Settlement<'_> {
    fn apply_choice(
        &mut self,
        choice: &str,
        rng: &mut SeededRng,
        pushes: &mut Vec<Value>,
    ) -> RuleResult<bool> {
        match choice {
            "choice_ro5_spband_33"
            | "choice_ro5_spband1_27"
            | "choice_ro5_spband_34"
            | "choice_ro5_spband1_28"
            | "choice_ro5_spband_35"
            | "choice_ro5_spband1_29" => {
                self.reroll_coins(choice, rng, pushes)?;
            }
            "choice_ro5_spband_2" | "choice_ro5_spband1_2" => self.grant_ticket(1)?,
            "choice_ro5_spband_49" | "choice_ro5_spband1_37" => {
                self.grant_relics(rng, 3)?;
                self.grant("rogue_5_population", 3)?;
                self.grant(TICKET, 3)?;
            }
            "choice_ro5_ent3_1" | "choice_ro5_ent3_8" => self.grant(GOLD, -10)?,
            "choice_ro5_ent3_14" | "choice_ro5_ent3_20" => self.grant(GOLD, -20)?,
            "choice_ro5_ent3_26" | "choice_ro5_ent3_32" => self.grant(GOLD, -50)?,
            "choice_ro5_ticket_1" | "choice_ro5_spband_10" | "choice_ro5_spband1_9" => {
                self.expand_stash()?
            }
            "choice_ro5_ticket_4" | "choice_ro5_spband_13" | "choice_ro5_spband1_12" => {
                self.refill_stash(false, rng)?
            }
            "choice_ro5_ticket_6" => self.refill_stash(true, rng)?,
            "choice_ro5_ticket_8" | "choice_ro5_spband_16" | "choice_ro5_spband1_15" => {
                self.grant(GOLD, 4)?;
                self.grant_ticket(1)?;
            }
            "choice_ro5_heaven5_8" => {
                self.grant(GOLD, 10)?;
                self.grant(TICKET, 1)?;
            }
            "choice_ro5_heaven3_6" | "choice_ro5_heaven3_7" => {
                let cost = self.player["property"]["gold"].i64_or_zero().clamp(0, 5);
                self.grant(GOLD, -cost)?;
                self.grant("rogue_5_relic_final_3", 1)?;
            }
            "choice_ro5_sacrifice1_29" | "choice_ro5_spband_46" | "choice_ro5_spband1_34" => {
                self.swap_relics(rng)?
            }
            _ if trial_choice(choice, 7) => self.grant(GOLD, 10)?,
            _ if trial_payment(choice) => self.grant(GOLD, -5)?,
            _ if trial_choice(choice, 8) => self.trade_shield(choice)?,
            _ if trial_choice(choice, 10) => {
                self.grant("rogue_5_sky_ap", -1)?;
                crate::rlv2::training::spent(self.state, self.current, "spZoneSteps", 1)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn replace_coin(&mut self, choice: &str) -> RuleResult<bool> {
        let Some(row) = self.detail.dict_record("Choices", choice) else {
            return Ok(false);
        };
        let alias = row
            .table("DisplayData")
            .and_then(|data| data.nonempty_str("ItemId"));
        let description = row
            .str("Description")
            .filter(|text| text.ends_with("获得并替换通宝"));
        let (Some(alias), Some(text)) = (alias, description) else {
            return Ok(false);
        };
        let module = document(self.pkg, "Copper").or_bad_request("原包缺少通宝置换目录")?;
        RuleError::reject_if(
            copper_replacement(&module, alias).is_none(),
            "原包缺少选项指定的通宝置换映射",
        )?;
        let gold = self.player["property"]["gold"].i64_or_zero().max(0);
        let cost = match text {
            "获得并替换通宝" => 0,
            "失去<@ro5.lose>所有</>源石锭，获得并替换通宝" => gold,
            "失去<@ro5.lose>一半</>源石锭，获得并替换通宝" => gold / 2 + gold % 2,
            _ => {
                return Err(RuleError::bad_request(
                    "原包通宝置换的成本语义不明；未扣除资产",
                ))
            }
        };
        ResourceQuote::single(SpendKind::Gold, cost)?.pay_parts(self.player, self.current)?;
        if cost > 0 {
            run_counter_add(self.state, &["goldSpent"], cost);
        }
        offer_coin(
            self.state,
            self.pkg,
            self.current,
            self.player,
            alias,
            self.now,
        )?;
        Ok(true)
    }

    fn gain_hidden_wrath(&mut self) -> RuleResult {
        let phase = difficulty_effects::current(self.pkg, self.current).count("wrath.phase");
        let wrath_data = document(self.pkg, "Wrath").or_bad_request("当前内容缺少岁时")?;
        let hidden = wrath_data
            .table("ModuleConsts")
            .and_then(|row| row.nonempty_str("HiddenWrathType"))
            .or_bad_request("当前内容缺少隐藏岁时类型")?;
        let mut rows =
            dtnext_data::record::key_values(wrath_data.list("WrathData")).filter(|(_, row)| {
                row.str("Group") == Some(hidden)
                    && row.i64("Level") == Some(phase)
                    && row.bool("IsPacified") == Some(false)
            });
        let (wrath, _) = rows.next().or_bad_request("当前内容缺少本档隐藏岁时")?;
        if rows.next().is_some() {
            return Err(RuleError::bad_request("当前内容不能唯一确定隐藏岁时"));
        }
        gain_wrath(self.state, self.pkg, self.current, wrath)
    }

    fn grant_relics(&mut self, rng: &mut SeededRng, count: usize) -> RuleResult {
        let relics = rogue_5_mechanics::pick_relics(
            self.state,
            self.detail,
            self.current,
            false,
            rng.next_f64().to_bits(),
            count,
        )?;
        for id in relics {
            self.grant(&id, 1)?;
        }
        Ok(())
    }

    fn reroll_coins(
        &mut self,
        choice: &str,
        rng: &mut SeededRng,
        pushes: &mut Vec<Value>,
    ) -> RuleResult {
        let pool = match choice {
            "choice_ro5_spband_34" | "choice_ro5_spband1_28" => {
                let gold = self.player["property"]["gold"].i64_or_zero();
                self.grant(GOLD, -gold)?;
                "pool_reroll_copper_high"
            }
            "choice_ro5_spband_35" | "choice_ro5_spband1_29" => {
                let before = self.player["property"]["hp"]["current"].i64_or_zero();
                self.grant("rogue_5_hp", -5)?;
                let paid =
                    before.saturating_sub(self.player["property"]["hp"]["current"].i64_or_zero());
                rogue_5_combat::record_hp_cost(self.pkg, self.current, paid);
                "pool_reroll_copper_low"
            }
            _ => "",
        };
        let gained = agent::reroll_coins(
            self.state,
            self.pkg,
            self.current,
            self.player,
            pool,
            rng,
            self.now,
        )?;
        pushes.extend(
            gained
                .into_iter()
                .map(|id| crate::rlv2::push::message("rlv2GotRandCopper", json!({"id": id}))),
        );
        Ok(())
    }

    fn swap_relics(&mut self, rng: &mut SeededRng) -> RuleResult {
        let catalog = records(self.detail, "Items");
        let slots: Vec<_> = self.current["inventory"]["relic"]
            .object_entries()
            .filter_map(|(slot, item)| {
                let id = item["id"].as_str()?;
                (catalog.get(id)?.i64("Type") == Some(9) && !id.starts_with("rogue_5_relic_final_"))
                    .then(|| slot.clone())
            })
            .collect();
        let replacements = rogue_5_mechanics::pick_relics(
            self.state,
            self.detail,
            self.current,
            false,
            rng.next_f64().to_bits(),
            slots.len(),
        )?;
        RuleError::reject_if(
            replacements.len() != slots.len(),
            "批量交换没有足够可用的收藏品",
        )?;
        for (slot, replacement) in slots.into_iter().zip(replacements) {
            self.current["inventory"]["relic"]
                .as_object_mut()
                .or_internal("界园收藏品状态缺失")?
                .remove(&slot);
            self.state.remove_value_with_delta(&[
                "rlv2",
                "current",
                "inventory",
                "relic",
                &slot,
            ])?;
            self.grant(&replacement, 1)?;
        }
        Ok(())
    }

    fn trade_shield(&mut self, choice: &str) -> RuleResult {
        let (hp, shield) = self
            .detail
            .dict_record("Choices", choice)
            .and_then(|row| row.nonempty_str("Description"))
            .and_then(shield_trade)
            .or_bad_request("原包无法确认生命上限与护盾交换")?;
        ResourceQuote::single(SpendKind::HpMax { clamp: true }, hp)?
            .pay_parts(self.player, self.current)?;
        self.grant("rogue_5_shield", shield)
    }
}
