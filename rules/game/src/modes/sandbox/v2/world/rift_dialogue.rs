//! Availability checks derived from native map and rift rows.
use super::Context;

pub(super) fn fixed_cleared(ctx: &Context<'_>) -> bool {
    let Some(fixed) = ctx.data["fixedRiftData"].as_object() else {
        return false;
    };
    let Some(done) = ctx.save["riftInfo"]["fixFinish"].as_array() else {
        return false;
    };
    !fixed.is_empty()
        && fixed.iter().all(|(id, row)| {
            row.is_object() && done.iter().any(|value| value.as_str() == Some(id.as_str()))
        })
}

pub(super) fn market<'a>(ctx: &'a Context<'_>) -> Option<&'a str> {
    let map = ctx.data["gameConst"]["mainMapId"].as_str()?;
    if ctx.save["main"]["game"]["mapId"].as_str() != Some(map) {
        return None;
    }
    let known = ctx.data["mapData"][map]["nodes"].as_object()?;
    let mut markets = ctx.save["main"]["map"]["node"]
        .as_object()?
        .iter()
        .filter(|(id, row)| {
            known.contains_key(id.as_str())
                && row["state"].as_i64().is_some_and(|state| state > 0)
                && ctx.node_type(row) == Some("MARKET")
        });
    let (node, _) = markets.next()?;
    markets.next().is_none().then_some(node.as_str())
}
