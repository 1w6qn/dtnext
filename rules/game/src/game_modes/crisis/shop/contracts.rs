use std::sync::{Arc, LazyLock};

use dtnext_rules_core::character::char_row;
use dtnext_rules_core::prelude::*;

use super::ShopVersion;
use crate::act38side::{shop_currency, ORIGINAL};
use crate::shop::history::Progress;

pub(crate) const ERATO_PROGRESS: &str = "char_erato_progress";
const ERATO_CERT: &str = "OLD4";
const ERATO: &str = "char_4043_erato";

const TIERS: usize = 6;
const CHARACTERS: [(&str, &str); 4] = [
    ("OLD1", "char_252_bibeak"),
    ("OLD2", "char_336_folivo"),
    ("OLD3", "char_402_tuye"),
    (ERATO_CERT, ERATO),
];

impl ShopVersion {
    pub(super) fn tier_prices(self) -> &'static [i64; TIERS] {
        match self {
            Self::V1 => &[300, 100, 120, 140, 160, 200],
            Self::V2 => &[980, 60, 80, 100, 120, 130],
        }
    }
}

#[derive(Clone)]
pub(super) struct Contract {
    cert: &'static str,
    character: &'static str,
    token: String,
    pub(super) progress_id: String,
}

impl Contract {
    fn all(package: &Package) -> Arc<Vec<Self>> {
        package.cached_projection(|| {
            CHARACTERS
                .into_iter()
                .filter_map(|(cert, character)| {
                    let token = package
                        .character(character)?
                        .nonempty_str("PotentialItemId")?;
                    Some(Self {
                        cert,
                        character,
                        token: token.to_owned(),
                        progress_id: format!("char_{}_progress", character.rsplit('_').next()?),
                    })
                })
                .collect()
        })
    }

    pub(super) fn for_character(package: &Package, id: &str) -> Option<Self> {
        Self::all(package)
            .iter()
            .find(|contract| contract.character == id)
            .cloned()
    }

    fn paths(&self) -> impl Iterator<Item = [&str; 4]> {
        let activity = (self.cert == ERATO_CERT).then(|| {
            let (shop, _) = shop_currency(ORIGINAL).expect("狂欢夜集市首开货币");
            ["tshop", shop, "progressInfo", ERATO_PROGRESS]
        });
        [
            ["shop", "HS", "progressInfo", self.cert],
            ["shop", "CLASSIC", "progressInfo", self.cert],
            ShopVersion::V1.progress_path(&self.progress_id),
            ShopVersion::V2.progress_path(&self.progress_id),
        ].into_iter().chain(activity)
    }

    pub(super) fn reward(&self, order: i64) -> (&str, &'static str) {
        if order == 1 {
            (self.character, "CHAR")
        } else {
            (&self.token, "MATERIAL")
        }
    }

    pub(super) fn tiers(&self, version: ShopVersion) -> Value {
        let tiers = version
            .tier_prices()
            .iter()
            .enumerate()
            .map(|(index, price)| {
                let order = index as i64 + 1;
                let (id, kind) = self.reward(order);
                json!({
                    "item": {"id": id, "type": kind, "count": 1},
                    "displayName": null, "order": order, "price": price,
                })
            })
            .collect();
        Value::Array(tiers)
    }

    pub(super) fn order(&self, state: &mut PlayerState) -> i64 {
        let potential = state
            .get_i64(&["dexNav", "character", self.character, "charInstId"])
            .and_then(|id| char_row(state, id))
            .filter(|row| row.get_str("charId").as_deref() == Some(self.character))
            .map(|row| row.get_i64_or_zero("potentialRank"))
            .or_else(|| {
                let key = state.character_key(self.character)?;
                Some(state.get_i64_or_zero(&["troop", "chars", &key, "potentialRank"]))
            });
        let owned = potential.map_or(1, |rank| {
            2 + rank.saturating_add(state.inventory_count(&self.token)).clamp(0, TIERS as i64 - 1)
        });
        self.paths().fold(owned, |order, path| {
            let Some(row) = state.object_row(&path) else { return order };
            let recorded = if row.get_i64_or_zero("count") > 0 {
                TIERS as i64 + 1
            } else {
                row.get_i64_or_zero("order").clamp(1, TIERS as i64 + 1)
            };
            order.max(recorded)
        })
    }

    fn sync(&self, state: &mut PlayerState, initialize_crisis: bool) -> RuleResult<bool> {
        let order = self.order(state);
        if order <= 1 {
            return Ok(false);
        }
        let progress = Progress::from_order(order, TIERS);
        let mut value = None;
        let mut changed = false;
        for path in self.paths() {
            match path[0] {
                "tshop" if !state.object_row(&path[..2]).is_some_and(|shop| shop.is_object()) => continue,
                "crisis" | "crisisV2" if !initialize_crisis && !state.contains(&path) => continue,
                _ => {}
            }
            if state.object_row(&path).is_some_and(|row| {
                row.field_count() == Some(2)
                    && row.get_i64("order") == Some(progress.order)
                    && row.get_i64("count") == Some(progress.count)
            }) {
                continue;
            }
            changed |= state.set_value(&path, &*value.get_or_insert_with(|| progress.value()))?;
        }
        Ok(changed)
    }
}

pub(crate) fn shared_contract_order(
    state: &mut PlayerState,
    package: Option<&Package>,
    cert: &str,
    tiers: &[Value],
) -> Option<i64> {
    let contracts = Contract::all(package?);
    let contract = contracts.iter().find(|contract| {
        contract.cert == cert
            && tiers.len() == TIERS
            && tiers[0]["item"]["id"] == contract.character
            && tiers[1..]
                .iter()
                .all(|row| row["item"]["id"] == contract.token)
    })?;
    Some(contract.order(state))
}

// 活动刷新在没有内容包时仍须同步既有兑换记录。
static FIREWORK_CONTRACT: LazyLock<Contract> = LazyLock::new(|| Contract {
    cert: ERATO_CERT,
    character: ERATO,
    token: "p_char_4043_erato".into(),
    progress_id: ERATO_PROGRESS.into(),
});

pub(crate) fn erato_order(state: &mut PlayerState) -> i64 {
    FIREWORK_CONTRACT.order(state)
}

pub fn refresh_firework_exchange(state: &mut PlayerState) -> RuleResult<bool> {
    FIREWORK_CONTRACT.sync(state, false)
}

pub fn refresh_contracts(state: &mut PlayerState, package: Option<&Package>) -> RuleResult {
    if let Some(package) = package {
        for contract in Contract::all(package).iter() {
            contract.sync(state, true)?;
        }
    }
    Ok(())
}
