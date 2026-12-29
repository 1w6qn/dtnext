use super::*;

#[derive(Default)]
pub(super) struct FurnitureOffers {
    pub(super) pieces: BTreeMap<String, Value>,
    pub(super) sets: BTreeMap<(String, i64), Value>,
}

impl FurnitureOffers {
    pub(super) fn add(
        &mut self,
        t: &ShopTables,
        building: Option<Record<'_>>,
        recommendation: &Recommendation<'_>,
        id: &str,
    ) -> RuleResult {
        let Some((building, param)) = building.zip(
            recommendation
                .template
                .and_then(|p| p.table("NormalFurnParam")),
        ) else {
            return Ok(());
        };
        let Some(theme) = param
            .nonempty_str("FurnPackId")
            .and_then(|id| building.dict_record("Themes", id))
        else {
            return Ok(());
        };
        let mut goods = Vec::new();
        let mut members = Vec::new();
        let mut event = Vec::new();
        let mut decor = 0;
        let ids = theme
            .list("Furnitures")
            .or_internal("家具主题缺少成员列表")?;
        for i in 0..ids.len() {
            let fid = ids.str(i).or_internal("主题家具编号无效")?;
            let piece = building
                .dict_record("Furnitures", fid)
                .or_internal("主题家具缺少对应配置")?;
            let group = building
                .dict_record("Groups", piece.require_str("GroupId")?)
                .or_internal("主题家具缺少对应套件")?;
            let section = group.require_str("Name")?;
            let sequence = group.require_i64("SortId")?;
            let quantity = piece
                .i64("Quantity")
                .filter(|n| *n > 0)
                .or_internal("主题家具件数无效")?;
            decor += piece.require_i64("Comfort")? * quantity;
            if !piece.require_str("ObtainApproach")?.contains("家具商店") {
                event.push(json!({
                    "furniId": fid,
                    "name": piece.str("Name"),
                    "count": quantity,
                    "set": section,
                    "sequence": sequence,
                }));
                continue;
            }
            let Some((dia, coin)) = price(t, fid) else {
                return Ok(());
            };
            let good_id = format!("{id}_{fid}_{}", recommendation.start);
            goods.push(json!({
                "goodId": good_id,
                "furniId": fid,
                "shopDisplay": 1,
                "displayName": piece.str("Name"),
                "priceCoin": coin,
                "priceDia": dia,
                "discount": 0,
                "originPriceCoin": coin,
                "originPriceDia": dia,
                "saleBegin": recommendation.start,
                "end": recommendation.end,
                "count": if piece.require_i64("IsOnly")? > 0 { quantity } else { -1 },
                "sequence": sequence,
            }));
            members.push(json!({
                "goodId": good_id,
                "count": quantity,
                "set": section,
                "sequence": sequence,
            }));
        }
        if members.is_empty() || members.len() != param.require_i64("Count")? as usize {
            return Ok(());
        }
        let groups = theme.list("Groups").or_internal("家具主题缺少套件列表")?;
        for i in 0..groups.len() {
            let group = groups
                .str(i)
                .and_then(|id| building.dict_record("Groups", id))
                .or_internal("家具主题套件无效")?;
            decor += group.require_i64("Comfort")?;
        }
        for good in goods {
            self.pieces
                .insert(good["goodId"].str_or_empty().to_owned(), good);
        }
        self.sets.insert(
            (id.to_owned(), recommendation.start),
            json!({
                "packageId": id,
                "icon": format!("icon_furngroup_{id}"),
                "name": theme.str("Name"),
                "description": theme.str("Desc"),
                "sequence": recommendation.order,
                "saleBegin": recommendation.start,
                "saleEnd": recommendation.end,
                "decoration": decor,
                "goodList": members,
                "eventGoodList": event,
                "imageList": [],
            }),
        );
        Ok(())
    }
}

fn price(t: &ShopTables, id: &str) -> Option<(i64, i64)> {
    let quote = &t.exchange_facts["furniturePrices"][id];
    let archived = t.furni["goods"].array_items().find(|q| q["furniId"] == id);
    quote[0].as_i64().zip(quote[1].as_i64()).or_else(|| {
        let row = archived?;
        row["priceDia"].as_i64().zip(row["priceCoin"].as_i64())
    })
}
