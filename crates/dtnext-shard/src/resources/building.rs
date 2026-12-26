use std::collections::HashMap;
use std::sync::Arc;

use dtnext_data::Package;
use dtnext_rules::{
    BuildingConstants, CharNameIndex, ClueConstants, FurnitureIndex, ItemCatalog, ManufactFormula,
    TradingConstants, WorkshopFormula,
};

use super::LOG_TARGET;

#[derive(Default)]
pub(super) struct BuildingTables {
    pub(super) manufact_formulas: HashMap<String, ManufactFormula>,
    pub(super) manufact_input_capacity: Option<i64>,
    pub(super) building_constants: Option<BuildingConstants>,
    pub(super) trading: Option<TradingConstants>,
    pub(super) clue: Option<ClueConstants>,
    pub(super) furniture: Arc<FurnitureIndex>,
    pub(super) max_favor: Option<i64>,
    pub(super) workshop_formulas: HashMap<String, WorkshopFormula>,
    pub(super) workshop_bonus: HashMap<String, Vec<String>>,
    pub(super) item_catalog: ItemCatalog,
    pub(super) char_names: CharNameIndex,
}

impl BuildingTables {
    pub(super) fn load(package: Option<&Package>) -> anyhow::Result<Self> {
        let Some(package) = package else {
            return Ok(Self::default());
        };
        Ok(Self {
            manufact_formulas: dtnext_rules::load_manufact_formulas(package),
            manufact_input_capacity: dtnext_rules::manufact_input_capacity(package),
            building_constants: dtnext_rules::load_building_constants(package),
            trading: dtnext_rules::load_trading_constants(package),
            clue: match dtnext_rules::load_clue_constants(package) {
                Ok(constants) => Some(constants),
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %error, content_hash = %package.content_hash, "线索功能不可用");
                    None
                }
            },
            furniture: Arc::new(dtnext_rules::load_furniture_index(package)?),
            max_favor: dtnext_rules::load_max_favor(package),
            workshop_formulas: dtnext_rules::load_workshop_formulas(package),
            workshop_bonus: dtnext_rules::load_workshop_bonus(package),
            item_catalog: dtnext_rules::load_item_catalog(package),
            char_names: dtnext_rules::load_char_names(package),
        })
    }
}
