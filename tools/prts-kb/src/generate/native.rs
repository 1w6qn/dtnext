use anyhow::{ensure, Context, Result};
use chrono::{Datelike, TimeZone, Utc};
use dtnext_data::{record::strings, Package};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
pub(super) fn date(t: i64) -> Option<chrono::NaiveDate> {
    Some(
        Utc.timestamp_opt(t.checked_add(8 * 3600)?, 0)
            .single()?
            .date_naive(),
    )
}
#[derive(Debug, Clone, PartialEq, Ord, Eq, PartialOrd)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub ty: String,
}
pub struct Skin {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub via: String,
    pub first: i64,
}
pub struct Edition {
    pub id: String,
    pub name: String,
    pub start: i64,
    pub shop: String,
    pub wallets: BTreeMap<String, String>,
}
impl Edition {
    pub fn titles(&self) -> Vec<String> {
        let mut plain = self.name.trim();
        let rerun = self.id.ends_with("sre") || plain.ends_with("复刻");
        if rerun {
            plain = plain
                .trim_end_matches("复刻")
                .trim_end_matches([' ', '·', '・'])
        }
        let mut n = BTreeSet::new();
        if rerun {
            if let Some(d) = date(self.start) {
                n.insert(format!("{plain}{}", d.year()));
                if plain.ends_with(|c: char| c.is_ascii_digit()) {
                    n.insert(format!("{plain} {}", d.year()));
                }
            }
        } else {
            n.insert(plain.to_owned());
        }
        n.extend(
            n.clone()
                .into_iter()
                .filter(|x| x.contains('·'))
                .map(|x| x.replace('·', "")),
        );
        n.into_iter().collect()
    }
}
pub struct Native {
    pub items: BTreeMap<String, Item>,
    pub operators: BTreeMap<String, BTreeSet<String>>,
    pub names: BTreeMap<String, BTreeSet<Item>>,
    pub skins: BTreeMap<(String, String), Vec<Skin>>,
    pub editions: BTreeMap<String, Edition>,
    pub cc: BTreeMap<(String, String), String>,
    pub stage: BTreeMap<String, BTreeSet<String>>,
    pub vouchers: BTreeMap<String, String>,
    pub identity: BTreeMap<String, (String, String, String)>,
}
fn index(n: &mut BTreeMap<String, BTreeSet<Item>>, id: &str, name: &str, ty: &str) {
    if !name.is_empty() {
        n.entry(name.to_owned()).or_default().insert(Item {
            id: id.into(),
            name: name.into(),
            ty: ty.into(),
        });
    }
}
impl Native {
    pub fn read(p: &Package, old_drops: &Value) -> Result<Self> {
        let mut operators: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut chars = BTreeMap::new();
        for (id, r) in p.indexed_records("character_table", "Characters") {
            let id = std::str::from_utf8(id)?;
            if id.starts_with("char_") {
                if let Some(n) = r.str("Name") {
                    operators
                        .entry(n.to_string())
                        .or_default()
                        .insert(id.to_owned());
                    chars.insert(id.to_string(), n.to_owned());
                }
            }
        }
        let mut names = BTreeMap::new();
        let mut items = BTreeMap::new();
        for (id, r) in p.indexed_records("item_table", "Items") {
            let id = std::str::from_utf8(id)?;
            if let (Some(n), Some(ty)) = (
                r.str("Name"),
                p.enum_name(
                    dtnext_data::enums::ITEM_TYPE,
                    r.i64("ItemType").unwrap_or(0),
                ),
            ) {
                index(&mut names, id, n, ty);
                items.insert(
                    id.to_owned(),
                    Item {
                        id: id.into(),
                        name: n.into(),
                        ty: ty.into(),
                    },
                );
            }
        }
        let mut skins: BTreeMap<(String, String), Vec<Skin>> = BTreeMap::new();
        for (id, r) in p.indexed_records("skin_table", "CharSkins") {
            let id = std::str::from_utf8(id)?;
            if !id.contains('@') {
                continue;
            }
            let Some((d, owner)) = r
                .table("DisplaySkin")
                .zip(r.str("CharId").and_then(|id| chars.get(id)))
            else {
                continue;
            };
            let Some(n) = d.str("SkinName") else { continue };
            index(&mut names, id, n, "CHAR_SKIN");
            skins
                .entry((owner.clone(), n.into()))
                .or_default()
                .push(Skin {
                    id: id.to_owned(),
                    name: n.into(),
                    owner: owner.clone(),
                    via: d.str("ObtainApproach").unwrap_or("").to_owned(),
                    first: d.i64("GetTime").unwrap_or(0),
                });
        }
        let furniture = p
            .root_record("building_data", "clz_Torappu_BuildingData")
            .and_then(|r| r.table("CustomData"))
            .context("原包缺少基建表")?;
        for row in furniture.records("Furnitures") {
            if let Some((id, n)) = row
                .str("Key")
                .zip(row.table("Value").and_then(|r| r.str("Name")))
            {
                index(&mut names, id, n, "FURN");
            }
        }
        let mut cc = BTreeMap::new();
        for (generation, t, c) in [
            ("v1", "crisis_table", "SeasonInfo"),
            ("v2", "crisis_v2_table", "SeasonInfoDataMap"),
        ] {
            for (id, r) in p.indexed_records(t, c) {
                if let Some(n) = r.str("Name") {
                    cc.insert(
                        (generation.to_owned(), std::str::from_utf8(id)?.to_owned()),
                        format!("危机合约/{n}"),
                    );
                }
            }
        }
        let mut evidence: BTreeSet<&str> = old_drops["fixed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["edition"].as_str())
            .collect();
        evidence.extend(
            old_drops["eventTokens"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(s, _)| s.as_str()),
        );
        let mut editions = BTreeMap::new();
        for (id, r) in p.indexed_records("activity_table", "BasicInfo") {
            let id = std::str::from_utf8(id)?;
            let Some(name) = r.str("Name") else { continue };
            let shop = r.str("TemplateShopId").unwrap_or("");
            let wallets = strings(p.record_string_list("activity_table", "ActivityItems", id))
                .filter_map(|i| Some((i.to_string(), items.get(i)?.name.clone())))
                .collect::<BTreeMap<_, _>>();
            if shop.is_empty() && wallets.is_empty() && !evidence.contains(id) {
                continue;
            }
            let start = r.i64("StartTime").unwrap_or(0);
            if start <= 0 {
                continue;
            }
            editions.insert(
                id.to_owned(),
                Edition {
                    id: id.into(),
                    name: name.into(),
                    start,
                    shop: shop.into(),
                    wallets,
                },
            );
        }
        let mut stage: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (id, r) in p.indexed_records("stage_table", "Stages") {
            if let Some(code) = r.str("Code") {
                let id = std::str::from_utf8(id)?;
                if !id.ends_with("#f#") {
                    stage.entry(code.to_owned()).or_default().insert(id.into());
                }
            }
        }
        let mut vouchers = BTreeMap::new();
        let mut identity = BTreeMap::new();
        for (id, _) in p.indexed_records("item_table", "CharVoucherItems") {
            let id = std::str::from_utf8(id)?;
            if let Some(item) = items.get(id) {
                if item.ty == "VOUCHER_PICK"
                    || item.ty == "VOUCHER_CRP"
                    || id.starts_with("voucher_item_")
                    || id.starts_with("voucher_class_")
                {
                    vouchers.insert(id.into(), item.name.clone());
                    if let Some(r) = p.record("item_table", "Items", id) {
                        identity.insert(
                            id.into(),
                            (
                                item.name.clone(),
                                r.str("IconId").unwrap_or("").into(),
                                r.str("Description").unwrap_or("").into(),
                            ),
                        );
                    }
                }
            }
        }
        ensure!(
            !operators.is_empty()
                && !items.is_empty()
                && !skins.is_empty()
                && !editions.is_empty()
                && !stage.is_empty(),
            "原包缺少业务索引"
        );
        Ok(Self {
            items,
            operators,
            names,
            skins,
            editions,
            cc,
            stage,
            vouchers,
            identity,
        })
    }
    pub fn find_skin(&self, owner: &str, name: &str) -> Option<&Skin> {
        let owner = owner
            .trim_end_matches("（近卫）")
            .trim_end_matches("（医疗）")
            .trim_end_matches("(近卫)")
            .trim_end_matches("(医疗)");
        let list = self.skins.get(&(owner.to_owned(), name.to_owned()))?;
        let [s] = &list[..] else { return None };
        Some(s)
    }
    pub fn find_operator(&self, name: &str) -> Option<&String> {
        let ids = self.operators.get(name)?;
        (ids.len() == 1).then(|| ids.first()).flatten()
    }
}
