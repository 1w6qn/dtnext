use super::super::shop::{character_prices, character_tier};
use super::super::{no_stack, MAX_BOND_LAYERS};
use super::*;
use std::collections::BTreeSet;

pub(in super::super) fn preparation_bonds(
    season: &Value,
    economy: &Economy,
    bonds: &mut BTreeMap<String, BondStatus>,
    event: &str,
    effects: &EffectState,
) -> RuleResult<i32> {
    let mut preparation = Preparation {
        season,
        economy,
        effects,
        board: economy.deployed().collect(),
        bench: economy
            .characters
            .values()
            .filter(|unit| economy.in_reserve(unit.inst_id))
            .collect(),
        bonds,
        next_round_coin: 0,
    };
    for unit in economy.characters.values() {
        for effect in preparation_effects(season, economy, effects, unit, event) {
            preparation.apply(unit, event, &effect)?;
        }
    }
    Ok(preparation.next_round_coin)
}

struct Preparation<'a> {
    season: &'a Value,
    economy: &'a Economy,
    effects: &'a EffectState,
    board: Vec<&'a Character>,
    bench: Vec<&'a Character>,
    bonds: &'a mut BTreeMap<String, BondStatus>,
    next_round_coin: i32,
}

impl Preparation<'_> {
    fn apply(&mut self, unit: &Character, event: &str, effect: &Buff<'_>) -> RuleResult {
        let season = self.season;
        let economy = self.economy;
        match effect
            .parameter("conditionkey")
            .and_then(|row| row["valueStr"].as_str())
        {
            None => {}
            Some("character_target_inboard") if economy.is_deployed(unit.inst_id) => {}
            _ => return Ok(()),
        }
        match effect.key {
            "SERVER_ADD_BOND" => {
                add_named_layers(
                    season,
                    self.bonds,
                    effect.text("bond")?,
                    effect.number("count")?,
                );
            }
            "SERVER_ADD_BOND_CHESS_ALL" => {
                let count = effect.number("count")?;
                add_layers(
                    season,
                    self.bonds,
                    economy.intrinsic.ids(season, &unit.chess_id),
                    count,
                );
            }
            "SERVER_ONCE_GOLD"
                if event == "SERVER_PREP_FIN"
                    && (economy.is_deployed(unit.inst_id) || economy.in_reserve(unit.inst_id)) =>
            {
                let count = effect.number("count")?;
                if count < 0 {
                    return Err(effect.invalid_parameter("count"));
                }
                self.next_round_coin = self.next_round_coin.saturating_add(count);
            }
            "SERVER_ADD_BOND_METHOD" => self.add_by_method(unit, effect)?,
            "SERVER_ADD_BOND_BOARD_EQUIP_CHAR" => {
                let equipped = self
                    .board
                    .iter()
                    .filter(|unit| !unit.equip_inst_ids.is_empty())
                    .count();
                let layers = (equipped as i32).saturating_mul(effect.number("count")?);
                add_named_layers(season, self.bonds, effect.text("bond")?, layers);
            }
            "SERVER_ADD_BOND_BOARD_SELL_PRICE" => {
                let value = self
                    .board
                    .iter()
                    .map(|unit| unit.sold_price)
                    .fold(0_i32, i32::saturating_add);
                let layers = value
                    .saturating_mul(effect.number("multi")?)
                    .min(effect.number("max")?);
                add_named_layers(season, self.bonds, effect.text("bond")?, layers);
            }
            "SERVER_ADD_REFRESH_CNT_MULTIPLIER_BOND_LAYER" => {
                let refreshes = i32::try_from(self.effects.round_refreshes).unwrap_or(i32::MAX);
                let layers = refreshes
                    .saturating_mul(effect.number("multiplier")?)
                    .min(effect.number("max_layer")?);
                add_named_layers(season, self.bonds, effect.text("bond")?, layers);
            }
            "SERVER_ADD_BOND_IN_HAND" => {
                let layers = effect.number("count")?;
                for reserve_unit in &self.bench {
                    add_layers(
                        season,
                        self.bonds,
                        economy.intrinsic.ids(season, &reserve_unit.chess_id),
                        layers,
                    );
                }
            }
            "SERVER_ADD_BOND_ROUND_COIN_COST" => {
                let interval = effect.positive("count")?;
                let layers = (self.effects.round_coin_cost / interval)
                    .saturating_mul(effect.number("layer")?)
                    .min(effect.number("max")?);
                add_named_layers(season, self.bonds, effect.text("bond")?, layers);
            }
            "SERVER_ADD_BOND_POSITION" => self.add_by_position(unit, effect)?,
            "SERVER_ADD_BOND_POSITION_COUNT_SELL_PRICE" => {
                self.add_by_position_price(unit, effect)?
            }
            "SERVER_ADD_BOND_ACTIVATED_MOST_LAYER" => self.add_to_highest(effect)?,
            _ => {}
        }
        Ok(())
    }

    fn add_by_method(&mut self, unit: &Character, effect: &Buff<'_>) -> RuleResult {
        let season = self.season;
        let economy = self.economy;
        let names = effect.text("bond")?;
        let count = match effect.text("add_method")? {
            "hand_count" => self.bench.len() as i32,
            "round_gain_char" => self.effects.round_gained_characters,
            "same_row" => same_row_count(economy, unit),
            "same_bond_diff_lv" => {
                let faction = names.split(',').next().unwrap_or("");
                let tiers = self
                    .board
                    .iter()
                    .filter(|unit| economy.intrinsic.has_bond(season, &unit.chess_id, faction))
                    .map(|unit| character_tier(season, &unit.chess_id))
                    .collect::<Result<BTreeSet<_>, _>>()?;
                tiers.len() as i32
            }
            _ => return Ok(()),
        };
        let mut layers = count.saturating_mul(effect.number("multi")?);
        if effect.parameter("max").is_some() {
            layers = layers.min(effect.number("max")?);
        }
        add_named_layers(season, self.bonds, names, layers);
        Ok(())
    }

    fn add_by_position(&mut self, unit: &Character, effect: &Buff<'_>) -> RuleResult {
        let season = self.season;
        let economy = self.economy;
        let distance = match effect.text("dir")? {
            "front" => 1,
            "behind" => -1,
            _ => return Ok(()),
        };
        let adjacent = relative_unit(economy, unit, distance);
        let ids = std::iter::once(unit)
            .chain(adjacent)
            .flat_map(|target| economy.intrinsic.ids(season, &target.chess_id))
            .collect::<BTreeSet<_>>();
        let count = effect.number("count")?;
        add_layers(season, self.bonds, ids, count);
        Ok(())
    }

    fn add_by_position_price(&mut self, unit: &Character, effect: &Buff<'_>) -> RuleResult {
        let season = self.season;
        let economy = self.economy;
        let adjacent = relative_unit(economy, unit, 1);
        let multiplier = effect.number("multi")?;
        for target in std::iter::once(unit).chain(adjacent) {
            let layer = target.sold_price.saturating_mul(multiplier);
            add_layers(
                season,
                self.bonds,
                economy.intrinsic.ids(season, &target.chess_id),
                layer,
            );
        }
        Ok(())
    }

    fn add_to_highest(&mut self, effect: &Buff<'_>) -> RuleResult {
        let season = self.season;
        let highest = self
            .bonds
            .iter_mut()
            .filter(|(id, status)| status.is_active && !no_stack(season, id))
            .max_by_key(|(_, status)| {
                let layers = (status.stack_persist_cnt + status.stack_tmp_cnt).min(MAX_BOND_LAYERS);
                (layers, std::cmp::Reverse(status.bond_identifier))
            });
        if let Some((id, status)) = highest {
            add_activated_bond_layer(season, id, status, effect.number("count")?);
        }
        Ok(())
    }
}

pub(in super::super) fn end_sale_prices(
    season: &Value,
    economy: &Economy,
    effects: &EffectState,
) -> RuleResult<Vec<(i32, i32)>> {
    let mut prices = Vec::new();
    for unit in economy.deployed() {
        let mut price = unit.sold_price;
        for effect in preparation_effects(season, economy, effects, unit, "SERVER_PREP_FIN")
            .filter(|row| row.key == "SERVER_SELF_SELL_PRICE_DELTA")
        {
            let base = character_prices(season, &unit.chess_id)?["chessSoldPrice"]
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .ok_or_else(|| effect.invalid_parameter("max"))?;
            let limit = base.saturating_add(effect.number("max")?);
            price = price.saturating_add(effect.number("count")?).min(limit);
        }
        if price != unit.sold_price {
            prices.push((unit.inst_id, price));
        }
    }
    Ok(prices)
}

fn preparation_effects<'a>(
    season: &'a Value,
    economy: &Economy,
    effects: &EffectState,
    unit: &Character,
    event: &'a str,
) -> impl Iterator<Item = Buff<'a>> + use<'a> {
    let mut selected = Vec::new();
    for effect in garrison_effects(season, unit, event) {
        if effect.key == "SERVER_FRONT_SAME_EFFECT_PREP_FIN" {
            if let Some(source) = relative_unit(economy, unit, 1) {
                selected.extend(
                    garrison_effects(season, source, event)
                        .filter(|row| row.key != "SERVER_FRONT_SAME_EFFECT_PREP_FIN"),
                );
            }
        } else {
            selected.push(effect);
        }
    }
    let repeats = effects.preparation_triggers(event, unit.inst_id);
    std::iter::repeat_n(selected.into_iter(), repeats).flatten()
}
