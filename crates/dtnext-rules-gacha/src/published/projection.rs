use dtnext_rules_core::prelude::*;
use serde::Serialize;

use super::{Kind, Members, Projection, Published, Scope};
use crate::{
    character_rarity, native_text, PoolInfo, CHARACTER_TABLE, CHARS_CONTAINER, FIVE_STAR,
    ITEMS_CONTAINER, ITEM_TABLE, SIX_STAR,
};

impl Projection {
    pub(super) fn new(scope: Scope, members: Members) -> Self {
        Self {
            rule: Published {
                scope,
                kind: Kind::Plain,
            },
            members,
            rate_ups: Vec::new(),
            weights: Vec::new(),
            limited: Vec::new(),
            notes: Vec::new(),
        }
    }

    pub(super) fn rate_up(&mut self, rank: i64, ids: &[impl Serialize], share: f64) {
        if ids.is_empty() {
            return;
        }
        self.rate_ups.push(json!({
            "rarityRank": rank,
            "charIdList": ids,
            "count": ids.len(),
            "percent": share / ids.len() as f64,
        }));
    }

    pub(super) fn publish(
        mut self,
        package: &Package,
        pool: &PoolInfo,
    ) -> Option<(Value, Published)> {
        let classic = pool.rule_type.starts_with("CLASSIC") || pool.rule_type == "FESCLASSIC";
        self.validate_members(package, classic)?;
        let objects = self.objects(pool);
        let detail = json!({
            "gachaObjGroups": null,
            "availCharInfo": {"perAvailList": tier_rows(&self.members)},
            "upCharInfo": {"perCharList": self.rate_ups},
            "limitedChar": self.limited,
            "weightUpCharInfoList": self.weights,
            "gachaObjList": objects,
        });
        Some((detail, self.rule))
    }

    fn validate_members(&mut self, package: &Package, classic: bool) -> Option<()> {
        for (rank, ids) in &mut self.members {
            ids.sort_unstable();
            ids.dedup();
            if ids.is_empty() {
                return None;
            }
            for id in ids {
                let row = package.record(CHARACTER_TABLE, CHARS_CONTAINER, id)?;
                if character_rarity(&row) != Some(*rank)
                    || row.bool("IsNotObtainable") == Some(true)
                {
                    return None;
                }
                if classic {
                    let token = row.nonempty_str("ClassicPotentialItemId")?;
                    package.record(ITEM_TABLE, ITEMS_CONTAINER, token)?;
                }
            }
        }
        (self.members.len() == 4).then_some(())
    }

    fn objects(&self, pool: &PoolInfo) -> Vec<Value> {
        let family = match self.rule.scope {
            Scope::Standard => "标准",
            Scope::Classic => "中坚",
            Scope::Pool => "本期独立",
        };
        let mut objects = vec![
            native_text::text(0, "本地历史规则推导"),
            native_text::render("UP_CHAR"),
            native_text::render("AVAIL_CHAR"),
            native_text::text(
                5,
                &format!(
                    "六星基础出率2%；连续50抽未出六星，从第51抽起每抽增加2个百分点，上限100%。{family}保底，获得六星即重置。"
                ),
            ),
        ];
        if pool.guarantee_five {
            objects.push(native_text::text(5, "前10抽至少获得一名五星或以上干员。"));
        }
        match self.rule.kind {
            Kind::Double => objects.push(native_text::text(
                5,
                "本期累计150抽以后，下一个六星为本期双UP之一；累计300抽以后，下一个六星为另一名，各一次。",
            )),
            Kind::Single => objects.push(native_text::text(
                5,
                "连续150抽未获六星UP后，下一名六星为本期UP，仅一次。",
            )),
            Kind::Plain => {}
        }
        objects.extend(self.notes.iter().map(|note| native_text::text(5, note)));
        objects
    }
}

fn tier_rows(members: &Members) -> Vec<Value> {
    members
        .iter()
        .rev()
        .map(|(&rank, ids)| {
            let total = match rank {
                SIX_STAR => 0.02,
                FIVE_STAR => 0.08,
                3 => 0.5,
                _ => 0.4,
            };
            json!({"rarityRank": rank, "charIdList": ids, "totalPercent": total})
        })
        .collect()
}
