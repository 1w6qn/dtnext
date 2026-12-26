use super::*;

pub(super) struct Shop<'a> {
    pub(super) multi: bool,
    pub(super) data: &'a AutoChessData,
    pub(super) season: &'a Value,
    pub(super) mode: &'a Value,
    levels: &'a Map<String, Value>,
    pub(super) max_level: i32,
    pub(super) squad: &'a Map<String, Value>,
}

impl<'a> Shop<'a> {
    pub(super) fn for_effect(context: &EffectContext<'a>) -> RuleResult<Self> {
        Self::new(context.data, context.season, context.mode_id, context.squad)
    }

    pub(super) fn new(
        data: &'a AutoChessData,
        season: &'a Value,
        mode_id: &str,
        squad: &'a Value,
    ) -> RuleResult<Self> {
        let levels = object(&season["shopLevelDataDict"][mode_id])?;
        let max_level = levels
            .keys()
            .filter_map(|id| id.parse().ok())
            .max()
            .or_internal("缺少卫戍协议商店等级")?;
        Ok(Self {
            multi: mode_id.starts_with("mode_multi_"),
            data,
            season,
            mode: &season["modeDataDict"][mode_id],
            levels,
            max_level,
            squad: object(squad)?,
        })
    }

    pub(super) fn level(&self, level: i32) -> RuleResult<&Value> {
        self.levels
            .get(&level.to_string())
            .or_bad_request("卫戍协议商店等级不可用")
    }

    pub(super) fn char_price(&self, id: &str) -> RuleResult<&Value> {
        let normal = normal_id(self.season, id);
        let tier = number(&self.season["charShopChessDatas"][normal], "chessLevel")?;
        price_by_tier(self.season, id, tier)
    }

    pub(super) fn characters(&self, level: i32, exact: bool) -> RuleResult<Vec<ShopGood>> {
        let rows = object(&self.season["charShopChessDatas"])?;
        let mut pool = Vec::new();
        let mut slots: Vec<_> = self.squad.keys().collect();
        slots.sort_unstable();
        for id in slots {
            let shop_row = some_or!(rows.get(id), continue);
            let tier = number(shop_row, "chessLevel")?;
            if tier > level
                || (exact && tier != level)
                || shop_row["isHidden"].as_bool() == Some(true)
                || text_opt(&self.squad[id], "charId").is_none()
            {
                continue;
            }
            let row = &self.season["charChessDataDict"][id];
            if self.bonds_exclude(row) {
                continue;
            }
            let price = number(self.char_price(id)?, "purchasePrice")?;
            pool.push(offer(id, row, CHAR, price)?);
        }
        Ok(pool)
    }

    fn bonds_exclude(&self, row: &Value) -> bool {
        let bonds = some_or!(row["bondIds"].as_array(), return false);
        let disabled = some_or!(self.mode["inactiveBondIdList"].as_array(), return false);
        let core = bonds.iter().filter(|id| {
            id.as_str().is_some_and(|id| {
                self.data.shared["bondInfoDict"][id]["isPower"].as_bool() == Some(true)
            })
        });
        let mut core = core.peekable();
        if core.peek().is_some() {
            return core.all(|id| disabled.contains(id));
        }
        !bonds.is_empty() && bonds.iter().all(|id| disabled.contains(id))
    }

    pub(super) fn equipment(&self, level: i32) -> RuleResult<Vec<ShopGood>> {
        equipment_candidates(self.season, level)
    }
}

pub(super) fn equipment_candidates(season: &Value, level: i32) -> RuleResult<Vec<ShopGood>> {
    let rows = object(&season["trapShopChessDatas"])?;
    let mut slots: Vec<_> = rows.keys().collect();
    slots.sort_unstable();
    let mut pool = Vec::new();
    for id in slots {
        let shop_row = &rows[id];
        if number(shop_row, "itemLevel")? > level || shop_row["hideInShop"].as_bool() == Some(true)
        {
            continue;
        }
        let row = &season["trapChessDataDict"][id];
        let price = number(row, "purchasePrice")?;
        pool.push(offer(id, row, EQUIP, price)?);
    }
    Ok(pool)
}

pub(super) fn offer(id: &str, row: &Value, chess_type: u8, price: i32) -> RuleResult<ShopGood> {
    Ok(ShopGood {
        slot_id: 0,
        chess_id: id.to_string(),
        chess_identifier: number(row, "identifier")?,
        chess_type,
        price,
        is_frozen: false,
    })
}
