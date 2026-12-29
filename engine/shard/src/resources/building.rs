use std::sync::Arc;

use dtnext_data::Package;
use dtnext_rules::building_timeline::ProductionTables;
use dtnext_rules::{ClueConstants, FurnitureIndex, TradingConstants};

use super::LOG_TARGET;

#[derive(Default)]
pub(crate) struct BuildingTables {
    pub(crate) production: Arc<ProductionTables>,
    pub(crate) clue: Option<Arc<ClueConstants>>,
    pub(crate) furniture: Arc<FurnitureIndex>,
    pub(crate) max_favor: Option<i64>,
}

impl BuildingTables {
    pub(crate) fn input_capacity(&self) -> crate::ShardResult<i64> {
        self.production.input_capacity
            .ok_or_else(|| crate::ShardError::unavailable("内容包缺少制造站投料容量"))
    }

    pub(crate) fn max_favor(&self) -> crate::ShardResult<i64> {
        self.max_favor
            .ok_or_else(|| crate::ShardError::unavailable("内容包缺少信赖上限"))
    }

    pub(crate) fn trading(&self) -> crate::ShardResult<&TradingConstants> {
        self.production.trading.as_ref()
            .ok_or_else(|| crate::ShardError::unavailable("内容包缺少贸易站规则"))
    }

    pub(super) fn load(package: Option<&Package>) -> anyhow::Result<Self> {
        let Some(package) = package else {
            return Ok(Self::default());
        };
        dtnext_rules::workshop_synth::WorkshopCatalog::load(package);
        Ok(Self {
            production: ProductionTables::load(package),
            clue: match dtnext_rules::load_clue_constants(package) {
                Ok(constants) => Some(constants),
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %error, content_hash = %package.content_hash, "线索功能不可用");
                    None
                }
            },
            furniture: Arc::new(dtnext_rules::load_furniture_index(package)?),
            max_favor: dtnext_rules::load_max_favor(package),
        })
    }
}
