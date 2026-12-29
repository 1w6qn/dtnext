use std::sync::Arc;

use anyhow::{Context, Result};
use dtnext_rules::{GachaTables, PayTables, ShopTables, TemplateShopTables, VoucherTable};

use super::{config_section, GACHA_DETAIL, LOG_TARGET, VOUCHER};
use crate::ShardOptions;

pub(super) struct Shops {
    pub(super) voucher: Option<Arc<VoucherTable>>,
    pub(super) release_match: Option<bool>,
    pub(super) shop: Arc<ShopTables>,
    pub(super) template_shop: Arc<TemplateShopTables>,
    pub(super) pay: Option<Arc<PayTables>>,
}

fn voucher(options: &ShardOptions) -> Result<Option<Arc<VoucherTable>>> {
    let table = if !options.custom_gameplay_inputs && options.package.is_some() {
        Some(VoucherTable::native_shop_choices(include_bytes!(
            "../../../../data/depot/voucher.json"
        )))
    } else {
        options
            .content_configs
            .get(VOUCHER)
            .map(Vec::as_slice)
            .map(VoucherTable::from_json)
    };
    Ok(table.transpose().context("解析凭证表")?.map(Arc::new))
}

pub(super) fn shops(options: &ShardOptions) -> Result<Shops> {
    let package = options.package.as_deref();
    let released = package.is_some_and(|pkg| pkg.release.is_some());
    let voucher = voucher(options)?;
    let source = config_section(&options.content_configs, "shop/");
    let mut shop = ShopTables::from_source(&source, voucher.clone())?;
    if let Some(package) = package {
        if options.custom_gameplay_inputs {
            shop.bind_skin_windows(package)?;
        } else {
            shop.load_restored_local_shelves(package)?;
        }
    }
    let release_match = if shop.original_catalog() && released {
        Some(true)
    } else {
        (options.custom_gameplay_inputs && !source.is_empty() && released).then_some(false)
    };
    let template_shop = Arc::new(match package {
        Some(pkg) if !options.custom_gameplay_inputs => TemplateShopTables::original(pkg)?,
        pkg => {
            TemplateShopTables::from_source(&source, pkg.filter(|_| release_match != Some(false)))?
        }
    });
    let pay = PayTables::from_source(&source)?.map(Arc::new);
    tracing::info!(
        target: LOG_TARGET,
        loaded = shop.loaded_lists(),
        shops = template_shop.shop_count(),
        products = pay.as_ref().map(|t| t.product_count()),
        "shop tables loaded"
    );
    Ok(Shops {
        voucher,
        release_match,
        shop: Arc::new(shop),
        template_shop,
        pay,
    })
}

pub(super) fn gacha(options: &ShardOptions) -> Result<Option<Arc<GachaTables>>> {
    let Some(package) = options.package.as_deref() else {
        return Ok(None);
    };
    let tables = match options.content_configs.get(GACHA_DETAIL) {
        Some(bytes) => {
            let detail = dtnext_json::from_slice(bytes).context("解析寻访详情表")?;
            Arc::new(GachaTables::load_with_detail(package, Some(&detail))?)
        }
        None => GachaTables::native(package)?,
    };
    tracing::info!(
        target: LOG_TARGET,
        pools = tables.pool_count(),
        details = tables.detail_count(),
        "gacha static tables loaded"
    );
    Ok(Some(tables))
}
