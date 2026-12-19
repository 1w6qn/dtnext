//! A local companion shares one real solo board, never a network seat.
//! Only the trusted desktop control can enable it and only loopback
//! preparation can drive it. All normal battle and settlement rules stay put.

use super::*;
use super::super::economy::Position;
use crate::autochess::simulation::ai_teammate::{self, Role};

const BUDGET: i32 = 2;
const CELLS: usize = 2;

fn chess_family<'a>(season: &'a Value, id: &'a str) -> &'a str {
    season["chessNormalIdLookupDict"][id].as_str().unwrap_or(id)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Companion {
    pub(super) enabled: bool,
    budget: i32,
    cells: Vec<i32>,
    #[serde(default)]
    assigned: BTreeSet<i32>,
    last_round: Option<u8>,
    #[serde(default)]
    spent: i32,
}

impl Companion {
    fn allowed(run: &Run, data: &AutoChessData) -> bool {
        !data.is_legacy() && run.uid == "1" && run.mode_id.starts_with("mode_single_")
            && super::super::data::is_regulation_version(&run.version_id)
            && run.rounds.get(&run.round).is_some_and(|round| round.boss_id.is_empty())
            && run.special_preparation.is_none() && run.hp > 0
    }

    pub(super) fn enable(run: &Run, data: &AutoChessData) -> Option<Self> {
        if !Self::allowed(run, data) { return None; }
        let board = &run.economy.board_cells.battlefield;
        let rear = board.iter().map(|p| p >> 16).min()?;
        let cells: Vec<_> = board.iter().copied().filter(|p| p >> 16 == rear).take(CELLS).collect();
        (cells.len() == CELLS).then_some(Self {
            enabled: true, budget: BUDGET, cells, assigned: BTreeSet::new(), last_round: None, spent: 0,
        })
    }

    pub(super) fn disable(&mut self) {
        self.enabled = false;
        self.assigned.clear();
    }

    pub(super) fn view(&self) -> Value {
        json!({"enabled":self.enabled,"budget":self.budget,"cells":self.cells,
            "assigned":self.assigned,"lastRound":self.last_round,"spent":self.spent})
    }
}

/// Native player moves always win. A move or rotation of an assistant
/// piece releases the local ownership hint without preventing the action.
pub(super) fn player_positions(run: &Run) -> BTreeMap<i32, (i32, u8)> {
    run.local_companion.iter().flat_map(|agent| &agent.assigned).filter_map(|id| {
        let position = run.economy.positions.get(id)?;
        Some((*id, (position.position, position.direction)))
    }).collect()
}

pub(super) fn release_player_moves(run: &mut Run, before: BTreeMap<i32, (i32, u8)>) {
    let Some(agent) = &mut run.local_companion else { return; };
    agent.assigned.retain(|id| {
        run.economy.positions.get(id).is_some_and(|p| {
            before.get(id).is_none_or(|prior| *prior == (p.position, p.direction))
        })
    });
}

pub(super) fn prepare(run: &mut Run, package: &Package, data: &AutoChessData, season: &Value) -> bool {
    if !Companion::allowed(run, data) || run.phase != Phase::Preparation { return false; }
    let Some(mut companion) = run.local_companion.take() else { return false; };
    if !companion.enabled || companion.last_round == Some(run.round) {
        run.local_companion = Some(companion);
        return false;
    }
    companion.last_round = Some(run.round);
    companion.spent = 0;
    // A piece touched by the player is theirs to keep. Never move it back.
    companion.assigned.retain(|id| run.economy.positions.get(id)
        .is_some_and(|pos| companion.cells.contains(&pos.position) && run.economy.characters.contains_key(id)));
    let occupied: BTreeSet<_> = run.economy.positions.values().filter(|p| p.chess_type == 0)
        .chain(run.economy.field_tokens()).map(|p| p.position).collect();
    let target = companion.cells.iter().copied()
        .find(|p| run.economy.board_cells.battlefield.contains(p) && !occupied.contains(p));
    // Always leave the human at least one deploy allowance and one coin.
    let occupied_slots = run.economy.deployment_count();
    let slot_cap = run.economy.max_deployment(season);
    let enough_slots = occupied_slots < slot_cap
        && (occupied_slots > companion.assigned.len() || occupied_slots + 1 < slot_cap);
    let affordable = companion.budget.clamp(0, BUDGET).min(run.economy.coin.saturating_sub(1));
    if let Some(target) = target.filter(|_| enough_slots && affordable > 0
        && run.economy.pending_character_upgrades == 0 && run.economy.special_goods.is_empty())
    {
        let mut goods = run.economy.goods.values().filter_map(|good| {
            if good.chess_type != 0 || good.is_frozen || !(1..=affordable).contains(&good.price) {
                return None;
            }
            // Avoid not just a completed merge but any purchase from a
            // family in the player's reserve, so later auto-merges cannot eat it.
            let normal_id = chess_family(season, &good.chess_id);
            if run.economy.characters.iter().any(|(id, piece)| {
                !companion.assigned.contains(id) && chess_family(season, &piece.chess_id) == normal_id
            }) { return None; }
            let role = ai_teammate::traits(package, season, &run.squad, &good.chess_id).0;
            let score = match role { Role::Ranged => 3, Role::Support => 2, Role::Front => 1, Role::Other => 0 };
            Some((std::cmp::Reverse(score), good.price, good.slot_id))
        }).collect::<Vec<_>>();
        goods.sort_unstable();
        for (_, _, slot) in goods {
            if let Some((id, spent)) = acquire(run, package, data, season, &companion, slot, target, affordable) {
                companion.assigned.insert(id);
                companion.spent = spent;
                break;
            }
        }
    }
    run.local_companion = Some(companion);
    true
}

fn acquire(
    run: &mut Run, package: &Package, data: &AutoChessData, season: &Value,
    companion: &Companion, slot: i32, target: i32, budget: i32,
) -> Option<(i32, i32)> {
    let request = 2_000_000 + i32::from(run.round) * 1000 + slot;
    if run.purchases.contains_key(&request) { return None; }
    let before = (run.economy.clone(), run.effects.clone(), run.purchases.clone(), run.specialist_acquisitions);
    let quoted = run.economy.goods.get(&slot)?.price;
    let purchase = json!({"slotId":slot,"isSpecial":false,"requestId":request});
    let proposed = (|| {
        operate_economy(run, package, data, season, "shopBuy", &purchase).ok()?;
        let new: Vec<_> = run.economy.characters.keys().copied()
            .filter(|id| !before.0.characters.contains_key(id))
            .collect();
        let [id] = new.as_slice() else { return None; };
        let mut positions = run.economy.field_tokens().to_vec();
        // Ordinary shop insertion may repack the bench. Restore any existing
        // player positions in the same checked packet before adding our piece.
        positions.extend(before.0.positions.iter().filter_map(|(id, prior)| {
            (!companion.assigned.contains(id)
                && run.economy.positions.get(id).is_some_and(|actual| {
                    (actual.position, actual.direction) != (prior.position, prior.direction)
                })).then_some(*prior)
        }));
        positions.push(Position { inst_id:*id, position:target, direction:1, chess_type:0 });
        let deploy = run.economy.deployment_count() + 1;
        operate_economy(run, package, data, season, "changePosition",
            &json!({"positions":positions,"deployCount":deploy})).ok()?;
        // Native effects may fire after a purchase. Respect the hard budget
        // and never commit if anyone else's unit or placement changed.
        let spent = before.0.coin.saturating_sub(run.economy.coin).max(0)
            .max(run.effects.round_coin_cost().saturating_sub(before.1.round_coin_cost()))
            .max(quoted);
        if spent > budget || !run.economy.special_goods.is_empty()
            || run.economy.coin < 1
            || !run.economy.positions.get(id).is_some_and(|p| p.position == target)
            || before.0.characters.iter().filter(|(id, _)| !companion.assigned.contains(id))
                .any(|(id, piece)| {
                    run.economy.characters.get(id).is_none_or(|actual| {
                        piece.inst_id != actual.inst_id || piece.chess_id != actual.chess_id
                            || piece.chess_identifier != actual.chess_identifier
                            || piece.equip_inst_ids != actual.equip_inst_ids || piece.sold_price != actual.sold_price
                    }) || before.0.positions.get(id).map(|p|(p.position,p.direction))
                        != run.economy.positions.get(id).map(|p| (p.position,p.direction))
                })
        { return None; }
        Some((*id, spent))
    })();
    if proposed.is_none() {
        (run.economy, run.effects, run.purchases, run.specialist_acquisitions) = before;
    }
    proposed
}
