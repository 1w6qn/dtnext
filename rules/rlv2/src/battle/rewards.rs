pub(crate) mod award;
pub(crate) mod claim;

use super::{LevelRow, experience::Experience, policy::finish::{FinishInput, Resolution}};
use crate::{battle_reward, common::pending_event, content};
use dtnext_rules_core::prelude::*;

pub(crate) struct RewardPhase<'a, 'b, 'p> {
    pub state: &'a mut PlayerState,
    pub pkg: &'a crate::Context<'p>,
    pub battle: &'a FinishInput<'b>,
    pub result: &'a Resolution,
    pub player: &'a mut Value,
    pub pushes: &'a mut Vec<Value>,
    pub current: Value,
    pub before_level: i64,
    pub perfect: bool,
    pub detail: &'a Record<'a>,
    pub groups: Vec<Value>,
}

pub(crate) trait RewardRules: Sync {
    fn level_rows(&self, p: &RewardPhase<'_, '_, '_>) -> RuleResult<Vec<LevelRow>> { super::player_level_table(p.detail) }
    fn draws_earn_experience(&self) -> bool { false }
    fn experience(&self, _p: &mut RewardPhase<'_, '_, '_>) -> RuleResult<Experience> { Ok(Experience::default()) }
    fn apply_gain(&self, _p: &mut RewardPhase<'_, '_, '_>, _property: &mut Value, _earn: &mut Value) -> RuleResult { Ok(()) }
    fn reward_effects(&self, _p: &mut RewardPhase<'_, '_, '_>, _earn: &mut Value) -> RuleResult { Ok(()) }
    fn won(&self, p: &mut RewardPhase<'_, '_, '_>) -> RuleResult<Vec<Value>> {
        let mut groups = std::mem::take(&mut p.groups);
        battle_reward::append_recruit_ticket_rewards(p.state, p.pkg, p.detail, &p.current, p.battle, &mut groups)?;
        Ok(groups)
    }
    fn drawn(&self, p: &mut RewardPhase<'_, '_, '_>) -> RuleResult<Vec<Value>> { Ok(std::mem::take(&mut p.groups)) }
    fn show(&self) -> &'static str { "1" }
}

/// Add options only to a collectible reward that has already been rolled.
/// The caller supplies that group's actual pool and an independent RNG.
pub(crate) fn extend_collectible_choices<'a>(
    pkg: &Package, current: &Value, items: &mut Vec<Value>,
    pool: impl IntoIterator<Item = &'a str>, config: Option<&crate::RunPoolConfig>,
    rng: &mut crate::SeededRng,
) {
    use crate::{PoolKind, pool_index};
    let Some(theme) = current["game"]["theme"].as_str() else { return; };
    if items.is_empty() { return; }
    let count = content::inventory_buffs(pkg, current, theme, false)
        .filter(|buff| buff.key == "battle_extra_relic")
        .filter_map(|buff| buff.num("count"))
        .filter(|n| n.is_finite() && n.fract() == 0.0 && *n > 0.0)
        .fold(0usize, |sum, n| sum.saturating_add(n as usize));
    if count == 0 { return; }

    let mut shown = items.iter().filter_map(|item| item.field_str("id"))
        .map(|id| content::effective_relic_id(pkg, current, id).to_owned())
        .collect::<std::collections::BTreeSet<_>>();
    let mut remaining: Vec<String> = pool.into_iter()
        .filter(|id| !shown.contains(content::effective_relic_id(pkg, current, id)))
        .map(str::to_owned).collect();
    let mut sub = items.iter().filter_map(|item| item.field_i64("sub")).max().unwrap_or(-1);
    for _ in 0..count.min(remaining.len()) {
        let Some(index) = pool_index(rng, &remaining, config, PoolKind::ItemRelic) else { break; };
        let id = remaining.remove(index);
        let public = content::effective_relic_id(pkg, current, &id).to_owned();
        remaining.retain(|id| content::effective_relic_id(pkg, current, id) != public);
        if shown.insert(public) {
            sub = sub.saturating_add(1);
            items.push(json!({"id":id,"count":1,"sub":sub}));
        }
    }
}

impl RewardPhase<'_, '_, '_> {
    /// Build the one public pending event, after resource and level effects have been projected.
    pub(super) fn event(mut self, rules: &dyn RewardRules, seq: i64, earn: Value) -> RuleResult<Value> {
        let mut groups = if self.result.verdict.special.is_draw(self.battle.outcome) {
            rules.drawn(&mut self)?
        } else if self.result.victory {
            rules.won(&mut self)?
        } else {
            Vec::new()
        };
        // 只在抽取后投影当前难度的公开藏品 ID，保持奖池和随机顺序。
        if matches!(self.battle.theme, "rogue_3" | "rogue_4" | "rogue_5") {
            for item in groups.iter_mut()
                .flat_map(|group| group["items"].as_array_mut().into_iter().flatten())
            {
                let Some(id) = item.field_str("id") else { continue; };
                let variant = content::effective_relic_id(self.pkg, &self.current, id);
                if variant != id {
                    item["id"] = json!(variant);
                }
            }
        }
        Ok(pending_event("BATTLE_REWARD", seq, json!({"battleReward":{
            "earn":earn, "rewards":groups, "show":rules.show(), "state":0,
        }})))
    }
}
