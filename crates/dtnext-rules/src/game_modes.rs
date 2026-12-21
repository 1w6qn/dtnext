pub mod boss_rush;
pub mod crisis;
pub mod recal_rune;
pub mod rune;
mod sandbox_push;
pub mod sandbox_v2;
pub mod sandbox_v3;
pub mod tower;
pub mod training_ground;

fn sandbox_items(
    package: &dtnext_data::Package,
    items: serde_json::Value,
) -> anyhow::Result<serde_json::Map<String, serde_json::Value>> {
    use anyhow::Context as _;
    use dtnext_rules_core::tables::SANDBOX_ITEM_TYPE;

    let serde_json::Value::Object(mut items) = items else {
        anyhow::bail!("缺少生息演算道具表");
    };
    for (id, row) in &mut items {
        let kind = package.enum_text(SANDBOX_ITEM_TYPE, &row["itemType"])
            .with_context(|| format!("生息演算道具 {id} 的类型无效"))?;
        row["itemType"] = kind.into();
    }
    Ok(items)
}
