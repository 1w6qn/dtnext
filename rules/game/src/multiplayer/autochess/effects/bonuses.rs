use super::*;

pub(in super::super) fn harmony_bonus(season: &Value) -> RuleResult<i32> {
    let effect = season["bondInfoDict"]["maniShip"]["effectId"].str_or_empty();
    buffs(season, effect)
        .find(|buff| buff.key == "other_bond_add_trigger_cnt")
        .or_internal("缺少卫戍协议调和人数加成")?
        .number("count")
}

#[derive(Default)]
pub(in super::super) struct MiracleRefresh {
    pub same_tier: bool,
    pub free_basis_points: usize,
}

pub(in super::super) fn miracle_refresh(
    season: &Value,
    economy: &Economy,
) -> RuleResult<MiracleRefresh> {
    let mut refresh = MiracleRefresh::default();
    let id = "miraShip";
    let bond = some_or!(
        economy.bonds.get(id).filter(|bond| bond.is_active),
        return Ok(refresh)
    );
    let layers = bond
        .stack_persist_cnt
        .saturating_add(bond.stack_tmp_cnt)
        .clamp(0, MAX_BOND_LAYERS);
    let peak = economy
        .bond_peaks
        .get(id)
        .copied()
        .unwrap_or(0)
        .max(i64::from(layers));
    let effect = some_or!(
        season["bondInfoDict"][id]["effectId"].as_str(),
        return Ok(refresh)
    );
    for buff in buffs(season, effect) {
        match buff.key {
            "bond_refresh_shop_next_free" => {
                let chance =
                    buff.probability("baseprob")? + f64::from(layers) * buff.probability("prob")?;
                refresh.free_basis_points = (chance.min(1.0) * 10_000.0).round() as usize;
            }
            "bond_layer_shop_same_tier" => {
                refresh.same_tier = peak >= i64::from(buff.number("layer")?)
            }
            _ => {}
        }
    }
    Ok(refresh)
}

pub(in super::super) fn is_round_projection(season: &Value, chess_id: &str) -> bool {
    let effect = some_or!(
        season["trapChessDataDict"][chess_id]["effectId"].as_str(),
        return false
    );
    buffs(season, effect).any(|row| row.key == "equip_round_start_upgrade_char")
}

pub(in super::super) fn round_promotion_bonus(
    season: &Value,
    band_id: &str,
) -> RuleResult<Option<(u8, u8)>> {
    let Some(effect) =
        band_buffs(season, band_id).find(|effect| effect.key == "promote_char_extra_award")
    else {
        return Ok(None);
    };
    Ok(Some((
        effect.positive_byte("n")?,
        effect.positive_byte("count")?,
    )))
}

pub(in super::super) fn round_equipment_bonus(
    season: &Value,
    band_id: &str,
) -> RuleResult<Option<(u8, u8)>> {
    let Some(buff) =
        band_buffs(season, band_id).find(|buff| buff.key == "promote_equip_extra_award")
    else {
        return Ok(None);
    };
    if buff.number("select_count")? != 1 {
        return Err(buff.invalid_parameter("select_count"));
    }
    Ok(Some((
        buff.positive_byte("n")?,
        buff.positive_byte("count")?,
    )))
}

#[derive(Clone, Copy)]
pub(in super::super) struct MysteryCustomer<'a> {
    pub effect_id: &'a str,
    buff: Buff<'a>,
}

pub(in super::super) fn mystery_customer<'a, 'b>(
    season: &'a Value,
    mut bands: impl Iterator<Item = &'b str>,
) -> Option<MysteryCustomer<'a>> {
    bands.find_map(|band| {
        let effect_id = band_effect(season, band);
        let buff = buffs(season, effect_id)
            .find(|buff| buff.key == "round_start_all_player_change_enemy_2")?;
        Some(MysteryCustomer { effect_id, buff })
    })
}

impl<'a> MysteryCustomer<'a> {
    pub(in super::super) fn replacements<'b>(
        self,
        round: u8,
        seed: i32,
        waves: impl DoubleEndedIterator<Item = (usize, &'b str)> + Clone,
    ) -> RuleResult<(Vec<(usize, &'a str)>, u8)> {
        let buff = self.buff;
        if i32::from(round) < buff.number("round")? {
            return Ok((Vec::new(), 0));
        }
        let coin =
            u8::try_from(buff.number("count")?).map_err(|_| buff.invalid_parameter("count"))?;
        let pool: Vec<_> = buff
            .text("enemylist")?
            .split(',')
            .filter(|id| !id.is_empty())
            .collect();
        if pool.is_empty() {
            return Err(buff.invalid_parameter("enemylist"));
        }
        // 303 模板已有目标时只绑定原组，不能再追加另一轮替换。
        let existing: Vec<_> = waves
            .clone()
            .filter_map(|(index, key)| {
                pool.iter()
                    .copied()
                    .find(|&id| id == key)
                    .map(|id| (index, id))
            })
            .collect();
        if !existing.is_empty() {
            return Ok((existing, coin));
        }
        let lower = buff.probability("minweight")?;
        let upper = buff.probability("maxweight")?;
        // 规程黑板的 min=0 可能省略 value。两档权重按本服累计阈值解释。
        let min = buff
            .parameter("min")
            .ok_or_else(|| buff.invalid_parameter("min"))?;
        if min["value"].as_f64().unwrap_or(0.0) != 0.0 || buff.number("max")? != 2 {
            return Err(buff.invalid_parameter("max"));
        }
        if lower > upper {
            return Err(buff.invalid_parameter("minweight"));
        }
        let mut rng =
            StdRng::seed_from_u64((u64::from(seed as u32) << 8) ^ u64::from(round) ^ 0x6475_636b);
        let roll = rng.gen::<f64>();
        if roll < lower {
            return Ok((Vec::new(), 0));
        }
        let enemy = pool[rng.gen_range(0..pool.len())];
        let groups = 1 + usize::from(roll >= upper);
        let mut selected: Vec<_> = waves
            .rev()
            .take(groups)
            .map(|(index, _)| (index, enemy))
            .collect();
        selected.reverse();
        Ok((selected, coin))
    }
}
