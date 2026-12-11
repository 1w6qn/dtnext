//! Data projected from native AVG control paths; prose and localized option labels are unused.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use anyhow::{Context as _, Result, ensure};
use serde::Deserialize;
use serde_json::Value;

use super::Context;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Menu {
    topic: String,
    orders: Vec<Order>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Order {
    when_reserved: bool,
    path: Vec<String>,
    rift: String,
}

pub(super) struct Rules(BTreeMap<String, Menu>);

fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'#'))
}

impl Rules {
    fn decode(raw: &[u8]) -> Result<Self> {
        let scripts: BTreeMap<String, Menu> =
            dtnext_json::from_slice(raw).context("invalid sandbox rift AVG order rules")?;
        for (key, menu) in &scripts {
            let mut paths = BTreeSet::new();
            ensure!(
                token(key)
                    && token(&menu.topic)
                    && !menu.orders.is_empty()
                    && menu.orders.len() <= 64,
                "invalid sandbox rift AVG menu {key}"
            );
            for order in &menu.orders {
                ensure!(
                    (1..=16).contains(&order.path.len())
                        && order.path.iter().all(|step| token(step))
                        && token(&order.rift)
                        && paths.insert((order.when_reserved, order.path.as_slice())),
                    "invalid or repeated sandbox rift AVG order {key}"
                );
            }
        }
        Ok(Self(scripts))
    }

    pub(super) fn load(ctx: &Context<'_>) -> Arc<Self> {
        const AUDITED: &[u8] =
            include_bytes!("../../../../../../data/rule-data/sandbox-rift-revisits.json");
        ctx.package.cached_projection(|| {
            match Self::decode(
                ctx.package
                    .rule_data("sandbox-rift-revisits")
                    .unwrap_or(AUDITED),
            ) {
                Ok(rules) => rules,
                Err(error) => {
                    // Cached per exact Package: report once and never block unrelated NPCs.
                    tracing::warn!(%error, "disabled Sandbox fixed-rift revisit menu");
                    Self(BTreeMap::new())
                }
            }
        })
    }

    fn resolve<'a>(&'a self, ctx: &Context<'_>, key: &str) -> Option<&'a Menu> {
        // The dialog row holds a resource path, while the exporter keys the
        // graph by the TextAsset name. Keep the exact topic binding as well.
        let native_script = ctx.data["dialogData"][key]["avgId"].as_str()?;
        let (folder, asset_name) = native_script.rsplit_once('/')?;
        self.0.get(asset_name).filter(|menu| {
            menu.topic == ctx.topic && folder.split('/').any(|segment| segment == ctx.topic)
        })
    }

    pub(super) fn enabled_for_npc(&self, ctx: &Context<'_>, id: &str) -> bool {
        ctx.data["npcData"][id]["dialogIds"]
            .as_object()
            .is_some_and(|bindings| {
                bindings
                    .values()
                    .filter_map(Value::as_str)
                    .any(|id| self.resolve(ctx, id).is_some())
            })
    }

    pub(super) fn npc<'a>(&self, ctx: &'a Context<'_>) -> Option<&'a str> {
        let mut matches = ctx.data["npcData"]
            .as_object()?
            .keys()
            .filter(|npc| self.enabled_for_npc(ctx, npc));
        let npc = matches.next()?.as_str();
        matches.next().is_none().then_some(npc)
    }

    pub(super) fn select<'a>(
        &'a self,
        ctx: &Context<'_>,
        npc: &str,
        interaction: &Value,
    ) -> Option<&'a str> {
        let ord = interaction["dialogue"].as_i64()?.to_string();
        let binding = ctx.data["npcData"][npc]["dialogIds"][ord.as_str()].as_str()?;
        let selected = interaction["choice"].as_array()?;
        let (signal, predicates) = selected.split_first()?;
        let signal = signal.as_str().filter(|signal| !signal.is_empty())?;
        let replacing = ctx.save["riftInfo"]["reservation"].is_object();
        let fixed = ctx.data["fixedRiftData"].as_object()?;
        let first = fixed.keys().min()?;
        let menu = self.resolve(ctx, binding)?;
        menu.orders
            .iter()
            .find(|order| {
                order.when_reserved == replacing
                    && order.rift != *first
                    && fixed.get(&order.rift).is_some_and(Value::is_object)
                    && predicates.len() == order.path.len()
                    && predicates
                        .iter()
                        .zip(&order.path)
                        .all(|(actual, expected)| {
                            actual
                                .as_str()
                                .and_then(|actual| actual.strip_prefix(signal))
                                .and_then(|rest| rest.strip_prefix('-'))
                                == Some(expected.as_str())
                        })
            })
            .map(|order| order.rift.as_str())
    }
}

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

/// Match the unique official market in the active main map, not a literal node ID.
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
                && row["type"].as_str().or_else(|| {
                    ctx.package
                        .enum_name("enum__Torappu_SandboxV2NodeType", row["type"].as_i64()?)
                }) == Some("MARKET")
        });
    let (node, _) = markets.next()?;
    markets.next().is_none().then_some(node.as_str())
}
