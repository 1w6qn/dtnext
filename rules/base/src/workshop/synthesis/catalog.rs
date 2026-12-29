use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaCost {
    pub id: String,
    pub ty: i64,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraOutcomeItem {
    pub item_id: String,
    pub item_count: i64,
    pub weight: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkshopFormula {
    pub formula_id: String,
    pub item_id: String,
    pub count: i64,
    pub gold_cost: i64,
    /// 每次合成的心情消耗（raw AP）。
    pub ap_cost: i64,
    pub buff_type: String,
    pub formula_type: String,
    pub costs: Vec<FormulaCost>,
    pub require_rooms: Vec<UnlockRoom>,
    pub require_stages: Vec<UnlockStage>,
    pub extra_outcome_rate: f64,
    pub extra_outcome_group: Vec<ExtraOutcomeItem>,
}

pub struct WorkshopCatalog {
    pub formulas: HashMap<String, WorkshopFormula>,
    pub(crate) bonus: HashMap<String, Vec<String>>,
    pub(super) items: ItemCatalog,
    pub(super) names: Arc<CharNameIndex>,
}

impl WorkshopCatalog {
    pub fn load(package: &Package) -> Arc<Self> {
        package.cached_projection(|| Self {
            formulas: load_workshop_formulas(package),
            bonus: load_workshop_bonus(package),
            items: load_item_catalog(package),
            names: load_char_names(package),
        })
    }
}

fn load_workshop_formulas(package: &Package) -> HashMap<String, WorkshopFormula> {
    crate::formula::load(
        package,
        WORKSHOP_FORMULAS_FIELD,
        "skip malformed workshop formula",
        |id, ty, count| Some(FormulaCost { id, ty, count }),
        |fields, row| Some(WorkshopFormula {
            formula_id: fields.formula_id,
            item_id: fields.item_id,
            count: fields.count,
            gold_cost: row.i64("GoldCost")?,
            ap_cost: row.i64("ApCost")?,
            buff_type: row.nonempty_str("BuffType")?.to_owned(),
            formula_type: row.enum_name("FormulaType", FORMULA_TYPE_ENUM)?.to_owned(),
            costs: fields.costs,
            require_rooms: fields.require_rooms,
            require_stages: fields.require_stages,
            extra_outcome_rate: f64::from(row.f32("ExtraOutcomeRate")?),
            extra_outcome_group: crate::formula::entries(row, "ExtraOutcomeGroup", |item| {
                Some(ExtraOutcomeItem {
                    item_id: item.nonempty_str("ItemId")?.to_owned(),
                    item_count: item.i64("ItemCount").filter(|&n| n > 0)?,
                    weight: item.i64("Weight").filter(|&n| n > 0)?,
                })
            })?,
        }),
    )
}

pub fn formula_unlocked(state: &mut PlayerState, formula: &WorkshopFormula) -> bool {
    crate::formula_unlock::requirements_satisfied(
        state,
        &formula.require_rooms,
        &formula.require_stages,
    )
}

const WORKSHOP_BONUS_FIELD: &str = "WorkshopBonus";

fn load_workshop_bonus(package: &Package) -> HashMap<String, Vec<String>> {
    let mut out = HashMap::new();
    let root = some_or!(package.root(BUILDING_TABLE), return out);
    let list = some_or!(root.list(WORKSHOP_BONUS_FIELD), return out);
    for entry in list.records() {
        let char_id = some_or!(entry.str("Key"), continue);
        let ids: Vec<_> = dtnext_data::record::strings(entry.list("Value")).map(str::to_owned).collect();
        if !ids.is_empty() {
            out.insert(char_id.to_string(), ids);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemInfo {
    pub name: String,
    pub rarity: i64,
}

/// 指定掉落按物品中文名替换，触发档位取 Items.Rarity。
#[derive(Debug, Clone, Default)]
pub struct ItemCatalog {
    by_id: HashMap<String, ItemInfo>,
    by_name: HashMap<String, String>,
}

impl ItemCatalog {
    pub fn rarity(&self, item_id: &str) -> Option<i64> {
        self.by_id.get(item_id).map(|info| info.rarity)
    }

    /// 物品中文名 → itemId；同名时取索引中先出现的一条。
    pub fn id_by_name(&self, name: &str) -> Option<&str> {
        self.by_name.get(name).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }
}

fn load_item_catalog(package: &Package) -> ItemCatalog {
    let mut catalog = ItemCatalog::default();
    for (item_id, record) in package.records(ITEM_TABLE, ITEMS_CONTAINER) {
        let name = some_or!(record.str("Name"), continue);
        let rarity = some_or!(record.enum_value("Rarity"), continue);
        catalog.by_id.insert(
            item_id.to_string(),
            ItemInfo {
                name: name.to_string(),
                rarity,
            },
        );
        catalog
            .by_name
            .entry(name.to_string())
            .or_insert_with(|| item_id.to_string());
    }
    catalog
}

/// 具名条件只给出中文名，异格共用译名时取索引首条。
#[derive(Debug, Clone, Default)]
pub struct CharNameIndex {
    by_name: HashMap<String, String>,
    by_id: HashMap<String, String>,
}

impl CharNameIndex {
    pub fn id_by_name(&self, name: &str) -> Option<&str> {
        self.by_name.get(name).map(String::as_str)
    }

    pub fn name_of(&self, char_id: &str) -> Option<&str> {
        self.by_id.get(char_id).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }
}

pub(crate) fn load_char_names(package: &Package) -> Arc<CharNameIndex> {
    package.cached_projection(|| {
        let mut catalog = CharNameIndex::default();
        for (char_id, row) in package.records(CHARACTER_TABLE, CHARS_CONTAINER) {
            let Some(name) = row.nonempty_str("Name") else { continue };
            catalog.by_name.entry(name.to_owned()).or_insert_with(|| char_id.to_owned());
            catalog.by_id.insert(char_id.to_owned(), name.to_owned());
        }
        catalog
    })
}
