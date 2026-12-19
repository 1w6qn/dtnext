//! Rule-based preparation policy. Its plan contains only native actions and
//! never guesses combat outcomes, player identities or hidden shop rolls.

use super::*;
use crate::autochess::economy::Position;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role { Front, Ranged, Support, Other }

pub(super) fn traits(package: &Package, season: &Value, squad: &Value, chess: &str) -> (Role, bool, Option<String>) {
    let normal = season["chessNormalIdLookupDict"][chess].as_str().unwrap_or(chess);
    let configured = &season["charChessDataDict"][normal];
    let char_id = squad[normal]["charId"].as_str().or_else(|| configured["charId"].as_str());
    let role = char_id.and_then(|id| package.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
        .and_then(|row| row.i64("Profession"))
        .and_then(|p| package.enum_name("enum__Torappu_ProfessionCategory", p));
    let role = match role {
        Some("TANK" | "WARRIOR" | "PIONEER") => Role::Front,
        Some("SNIPER" | "CASTER") => Role::Ranged,
        Some("MEDIC" | "SUPPORT") => Role::Support,
        _ => Role::Other,
    };
    (role, chess != normal, char_id.map(str::to_owned))
}

fn role_weight(role: Role, roles: [usize; 3]) -> i32 {
    match role {
        Role::Front if roles[0] == 0 => 12,
        Role::Ranged if roles[1] == 0 => 9,
        Role::Support if roles[2] == 0 && roles[0] != 0 => 5,
        Role::Front | Role::Ranged => 3,
        Role::Support => 1,
        Role::Other => 0,
    }
}

fn role_counts(package: &Package, season: &Value, squad: &Value, economy: &Economy, field_only: bool) -> [usize; 3] {
    let mut result = [0; 3];
    for (&id, unit) in &economy.characters {
        if field_only && !economy.positions.get(&id)
            .is_some_and(|position| economy.board_cells.battlefield.contains(&position.position)) {
            continue;
        }
        match traits(package, season, squad, &unit.chess_id).0 {
            Role::Front => result[0] += 1,
            Role::Ranged => result[1] += 1,
            Role::Support => result[2] += 1,
            Role::Other => {}
        }
    }
    result
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Plan {
    policy: &'static str,
    reserve: i32,
    pub(super) after_visible_actions_coin: i32,
    actions: Vec<Move>,
    ready_recommended: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Move {
    action: &'static str,
    args: Value,
    reason: &'static str,
}

fn apply(
    effects: &mut EffectState, economy: &mut Economy, context: &EffectContext<'_>,
    script: &mut Vec<Move>, action: &'static str, args: Value, reason: &'static str,
    reserve: i32,
) -> bool {
    let mut tested = economy.clone();
    let mut agent = effects.clone();
    if agent.operate_economy(context, &mut tested, action, &args).is_err() || tested.coin < reserve {
        return false;
    }
    *economy = tested;
    *effects = agent;
    script.push(Move { action, args, reason });
    true
}

fn cell_rank(cell: i32, front: bool, column_mid: i32) -> (i32, i32, i32) {
    let row = cell >> 16;
    let column = cell & 0xffff;
    (-row * if front { 1 } else { -1 }, (column - column_mid).abs(), cell)
}

/// Read-only lookahead on one seat. An eventual authorized seat driver can
/// execute the returned actions using its own normal action endpoint.
pub(super) fn prepare_plan(
    run: &Run, package: &Package, data: &AutoChessData, season: &Value,
    ally_cells: &BTreeSet<i32>, ally_priority: &BTreeSet<String>,
) -> Plan {
    let context = EffectContext {
        data, season, mode_id: &run.mode_id, squad: &run.squad, band_id: &run.band_id, round: run.round,
    };
    let mut economy = run.economy.clone();
    let mut effects = run.effects.clone();
    let mut actions = Vec::<Move>::new();
    let reserve = match (economy.deployment_count(), run.hp) {
        (0, _) | (_, 0..=3) => 0,
        (1, _) => 1,
        (_, 4..=7) => 2,
        _ => 3,
    }.min(economy.coin.max(0));

    // Buy from offers the seat can see. Favor missing roles and imminent
    // merges. Shared-pool overlap matters only on nonessential high tiers.
    let mut declined = BTreeSet::new();
    for _ in 0..4 {
        let roles = role_counts(package, season, &run.squad, &economy, false);
        let mut offers = economy.goods.values()
            .filter(|good| good.chess_type == 0 && !declined.contains(&good.slot_id)
                && good.price >= 0 && economy.coin.saturating_sub(good.price) >= reserve)
            .map(|good| {
                let (role, elevated, char_id) = traits(package, season, &run.squad, &good.chess_id);
                let copies = economy.characters.values().filter(|unit| unit.chess_id == good.chess_id).count();
                let overlap = char_id.is_some_and(|id| ally_priority.contains(&id))
                    && (elevated || good.price >= 3);
                let score = role_weight(role, roles) + if copies == 2 { 14 } else { copies.min(1) as i32 * 3 }
                    + i32::from(elevated) * 3 - good.price - i32::from(overlap) * 4;
                (std::cmp::Reverse(score), good.slot_id, score, copies)
            }).collect::<Vec<_>>();
        offers.sort_unstable();
        let Some((_, slot, score, copies)) = offers.first().copied() else { break; };
        if score <= 0 && !economy.characters.is_empty() { break; }
        declined.insert(slot);
        // Internal request IDs don't contain any remote credentials. Distinct
        // per round, deterministic, and only serialized on the preview.
        let request = 1_000_000_i32.saturating_add(i32::from(run.round) * 1_000)
            .saturating_add(slot);
        apply(&mut effects, &mut economy, &context, &mut actions, "shopBuy",
            json!({"slotId":slot,"isSpecial":false,"requestId":request}),
            if copies == 2 { "completeMerge" } else { "coverTeamRole" }, reserve);
    }

    while economy.deployment_count() < economy.max_deployment(season) && actions.len() < 12 {
        let roles = role_counts(package, season, &run.squad, &economy, true);
        let candidate = economy.characters.iter().filter(|(id, _)| {
            economy.positions.get(id).is_some_and(|p| economy.board_cells.character_bench.contains(&p.position))
        }).map(|(&id, unit)| {
            let (role, elevated, _) = traits(package, season, &run.squad, &unit.chess_id);
            (std::cmp::Reverse(role_weight(role, roles) + i32::from(elevated) * 6), id, role)
        }).min_by_key(|&(score, id, _)| (score, id));
        let Some((_, id, role)) = candidate else { break; };
        let occupied: BTreeSet<_> = economy.positions.values().filter(|p| p.chess_type == 0)
            .chain(economy.field_tokens()).map(|p| p.position).collect();
        let mid = economy.board_cells.battlefield.iter().map(|p| *p & 0xffff)
            .min().zip(economy.board_cells.battlefield.iter().map(|p| *p & 0xffff).max())
            .map_or(0, |(first, last)| first.saturating_add(last) / 2);
        let target = economy.board_cells.battlefield.iter().copied()
            .filter(|cell| !ally_cells.contains(cell) && !occupied.contains(cell))
            .min_by_key(|&cell| cell_rank(cell, role == Role::Front, mid));
        let Some(position) = target else { break; };
        let mut positions = economy.field_tokens().to_vec();
        positions.push(Position { inst_id: id, position, direction: 1, chess_type: 0 });
        let deploy_count = economy.deployment_count() + 1;
        if !apply(&mut effects, &mut economy, &context, &mut actions, "changePosition",
            json!({"positions":positions,"deployCount":deploy_count}), "fillOwnedBoard", reserve) { break; }
    }

    let ready = role_counts(package, season, &run.squad, &economy, true);
    if economy.deployment_count() >= 2 && ready[0] > 0 && ready[1] > 0
        && economy.coin.saturating_sub(economy.upgrade_price) >= reserve.saturating_add(1) {
        apply(&mut effects, &mut economy, &context, &mut actions, "shopUpgrade",
            json!({}), "upgradeFromSurplus", reserve);
    } else if economy.deployment_count() < 2 && !economy.goods.values().any(|good| good.is_frozen)
        && (economy.free_refresh_cnt > 0 || economy.coin.saturating_sub(economy.refresh_price) >= reserve) {
        // Ends the plan: never expose or plan against next randomized offers.
        apply(&mut effects, &mut economy, &context, &mut actions, "shopRefresh",
            json!({}), "oneRefreshForCoverage", reserve);
    }
    Plan {
        policy: "coverage-v1",
        reserve,
        after_visible_actions_coin: economy.coin,
        ready_recommended: economy.deployment_count() > 0
            && !actions.last().is_some_and(|item| item.action == "shopRefresh"),
        actions,
    }
}

impl Plan {
    /// A user may explicitly apply the current plan through the existing
    /// paused-round CAS gate. Never accepts a client-supplied action list.
    pub(super) fn apply_economy(
        &self, run: &mut Run, package: &Package, data: &AutoChessData, season: &Value,
    ) -> Result<usize, RuleError> {
        if self.actions.is_empty() {
            return Ok(0);
        }
        for step in &self.actions {
            if step.action == "shopBuy"
                && step.args["requestId"].as_i64().and_then(|n| i32::try_from(n).ok())
                    .is_none_or(|id| run.purchases.contains_key(&id))
            {
                return Err(RuleError::bad_request("规则 AI 招募队列已经改变"));
            }
            super::operate_economy(run, package, data, season, step.action, &step.args)?;
        }
        if run.economy.coin != self.after_visible_actions_coin || run.economy.coin < self.reserve {
            return Err(RuleError::bad_request("规则 AI 计划已过期"));
        }
        Ok(self.actions.len())
    }
}