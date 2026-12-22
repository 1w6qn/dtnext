use crate::rlv2::{battle::{policy::finish::{FinishInput, Resolution, RewardExtras}}, battle_reward, common::pending_event, content};
use dtnext_rules_core::prelude::*;

pub(in crate::rlv2::battle) struct RewardRequest<'a, 'b, 'p> {
    pub state: &'a mut PlayerState,
    pub pkg: &'a crate::Context<'p>,
    pub battle: &'a FinishInput<'b>,
    pub result: &'a Resolution,
    pub player: &'a Value,
    pub before_level: i64,
    pub detail: &'a Record<'a>,
    pub extras: RewardExtras,
}

pub(in crate::rlv2::battle) trait RewardRules: Sync {
    fn won(&self, p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> { ordinary(p) }
    fn drawn(&self, _p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> { Ok(Vec::new()) }
    fn show(&self) -> &'static str { "1" }
}

fn ordinary(p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> {
    let mut groups = Vec::new();
    battle_reward::append_recruit_ticket_rewards(
        p.state, p.pkg, p.detail, p.battle.theme, p.battle.now, p.battle.snapshot["battleId"].str_or_empty(), &mut groups,
    )?;
    Ok(groups)
}

/// Add options only to a collectible reward that has already been rolled.
/// The caller supplies that group's actual pool and an independent RNG.
pub(in crate::rlv2) fn extend_collectible_choices<'a>(
    pkg: &Package, current: &Value, items: &mut Vec<Value>,
    pool: impl IntoIterator<Item = &'a str>, config: Option<&crate::rlv2::RunPoolConfig>,
    rng: &mut crate::rlv2::SeededRng,
) {
    use crate::rlv2::{PoolKind, pool_index};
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

impl RewardRequest<'_, '_, '_> {
    /// Build the one public pending event, after resource and level effects have been projected.
    pub(super) fn event(self, rules: &dyn RewardRules, seq: i64, earn: Value) -> RuleResult<Value> {
        let pkg = self.pkg;
        // The loot choice, weights and RNG remain canonical. Project only
        // the already materialized reward's public native ID for this run.
        let run = matches!(self.battle.theme, "rogue_3" | "rogue_4" | "rogue_5")
            .then(|| self.state.get(&["rlv2", "current", "game"]))
            .flatten()
            .map(|game| json!({"game":game}));
        let mut groups = if self.result.verdict.special.is_draw(self.battle.outcome) {
            rules.drawn(self)?
        } else if self.result.victory {
            rules.won(self)?
        } else {
            Vec::new()
        };
        if let Some(run) = run.as_ref() {
            for item in groups.iter_mut()
                .flat_map(|group| group["items"].as_array_mut().into_iter().flatten())
            {
                let Some(id) = item.field_str("id") else { continue; };
                let variant = content::effective_relic_id(pkg, run, id);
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
