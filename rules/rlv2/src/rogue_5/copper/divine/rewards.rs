use dtnext_rules_core::prelude::*;

use super::super::{document, occupied_groups, offer_coin, random_coin, records, THEME};
use super::{Outcome, Settlement};
use crate::rlv2::{portal, random, rng_below, RunRewards, SeededRng};

impl Settlement<'_> {
    pub(super) fn grant_draw(&mut self, outcome: &Outcome) -> RuleResult {
        for (id, count) in &outcome.items {
            self.grant(id, *count)?;
        }
        if outcome.coins > 0 {
            let module = document(self.pkg, "Copper").or_internal("通宝内容缺失")?;
            let coins = records(&module, "CopperData");
            let mut rng = SeededRng::new(random::keyed(self.state, self.current, "divine-coin", self.event));
            let mut occupied = occupied_groups(self.current, &coins);
            for _ in 0..outcome.coins {
                let id = random_coin(self.pkg, &coins, "pool_reroll_copper", &mut occupied, &mut rng)
                    .or_internal("投钱检定的随机通宝内容缺失")?;
                offer_coin(
                    self.state,
                    self.pkg,
                    self.current,
                    self.player,
                    id,
                    self.now,
                )?;
            }
        }
        self.grant_ticket(outcome.tickets)
    }

    pub(super) fn grant(&mut self, item: &str, count: i64) -> RuleResult {
        if item == "rogue_5_sky_ap" {
            portal::change_sky_ap(self.current, self.player, count)?;
        } else {
            RunRewards::new(self.pkg, THEME, self.detail, self.now).give(
                self.state,
                self.player,
                self.current,
                item,
                count,
            )?;
        }
        Ok(())
    }

    pub(super) fn grant_ticket(&mut self, professions: usize) -> RuleResult {
        if professions == 0 {
            return Ok(());
        }
        let suffixes: &[&str] = if professions >= 2 {
            &["double_2", "double_3"]
        } else {
            &dtnext_rules_core::character::OperatorProfession::ALL.map(|role| role.ticket)
        };
        let roll = random::keyed(self.state, self.current, "divine-ticket", self.event);
        let suffix = suffixes[rng_below(&mut SeededRng::new(roll), suffixes.len())];
        let id = format!("rogue_5_recruit_ticket_{suffix}");
        self.grant(&id, 1)
    }

    fn stash_limit(&self) -> RuleResult<i64> {
        self.detail
            .table("GameConst")
            .and_then(|row| row.i64("RecruitStashMaxNum"))
            .filter(|&max| max > 0)
            .or_bad_request("原包缺少留存招募券上限")
    }

    pub(super) fn expand_stash(&mut self) -> RuleResult {
        let max = self.stash_limit()?;
        let inventory = &mut self.current["inventory"];
        let limit = inventory["stashRecruitLimit"].i64_or_zero();
        inventory["stashRecruitLimit"] = json!(limit.saturating_add(1).min(max));
        self.grant_ticket(1)
    }

    pub(super) fn refill_stash(&mut self, replace: bool, rng: &mut SeededRng) -> RuleResult {
        let max = self.stash_limit()?;
        let inventory = &mut self.current["inventory"];
        let cap = inventory["stashRecruitLimit"].i64_or_zero().clamp(0, max) as usize;
        let stash = inventory["stashRecruit"]
            .as_array_mut()
            .or_internal("界园暂存招募券状态缺失")?;
        let count = if replace {
            let count = stash.len();
            stash.clear();
            count
        } else {
            cap.saturating_sub(stash.len())
        };
        let pool: Vec<_> = records(self.detail, "StashableTickets")
            .into_values()
            .filter_map(|entry| entry.str("StashedTicketId"))
            .filter(|id| !id.is_empty())
            .collect();
        RuleError::internal_if(count > 0 && pool.is_empty(), "界园缺少可暂存的招募券配置")?;
        stash.extend((0..count).map(|_| json!(pool[rng_below(rng, pool.len())])));
        Ok(())
    }
}
