use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::super::{active, current, truthy, Context, BLACKSTREAM};
use super::{construct, map, nodes, num, rows, table, text, Pos};

fn point(pos: Pos) -> Value {
    json!({"x":pos.0, "y":pos.1})
}

fn describe(kind: i64, battle: bool, start: bool, grid: bool) -> (&'static str, &'static str) {
    match kind {
        4 => ("boss", "险路恶敌"),
        262144 => ("battle", "狭路相逢"),
        8 | 4096 => ("shop", "诡意行商"),
        32 => ("event", "不期而遇"),
        268435456 if start || !grid => ("start", "起点"),
        268435456 => ("other", "空地"),
        8388608 if grid => ("other", "险路尽头"),
        16777216 if grid => ("other", "险路小径"),
        2097152 if grid => ("shop", "秘境行商"),
        33554432 if grid => ("shop", "应急助力"),
        4194304 if grid => ("other", "曲折密道"),
        8192 if grid => ("other", "误入奇境"),
        _ if battle => ("battle", "作战"),
        _ => ("other", "节点"),
    }
}

fn layers<'a>(
    theme: &'a Value,
    layer: i64,
    trace: &[Value],
) -> (Vec<Value>, Option<&'a str>, usize) {
    let reached = trace
        .iter()
        .map(|row| map::layer_of(&row["zone"]))
        .max()
        .unwrap_or(layer)
        .max(layer);
    let names: BTreeMap<_, _> = rows(&theme["zones"])
        .iter()
        .filter_map(|zone| {
            let n = text(&zone["id"])
                .strip_prefix("zone_")?
                .parse::<i64>()
                .ok()?;
            (n > 0).then_some((n, text(&zone["name"])))
        })
        .collect();
    let hidden = names.keys().filter(|&&n| n > reached).count();
    let layers = names
        .iter()
        .map(
            |(&n, &name)| json!({"layer":n, "name":name, "current":n==layer, "reached":n<=reached}),
        )
        .collect();
    (layers, names.get(&layer).copied(), hidden)
}

pub(crate) fn preview(ctx: &Context) -> Value {
    let Some(id) = active(&ctx.data) else {
        return Value::Null;
    };
    let game = current(&ctx.data);
    let theme = table("roguelike")
        .ok()
        .map(|t| &t["themes"][id])
        .unwrap_or(&Value::Null);
    let player = &game["player"];
    let layer = map::layer(game);
    let zone = map::zone(game);
    let graph = &zone["nodes"];
    let grid = map::grid_nodes(game);
    let grid_mode = map::is_grid(game);
    let history = rows(&player["trace"]);
    let (layers, zone_name, hidden_layers) = layers(theme, layer, history);
    let trace: Vec<_> = history
        .iter()
        .filter(|row| map::layer_of(&row["zone"]) == layer)
        .filter_map(|row| Pos::parse(&row["position"]))
        .collect();
    let visited: BTreeSet<_> = trace.iter().copied().collect();
    let cursor = map::position(game);
    let mut infos = nodes(game);
    let recognition = if id == BLACKSTREAM && grid_mode {
        table("blackstream-constructs")
            .ok()
            .and_then(|data| construct::recognize(&mut infos, rows(&data["constructs"]), layer))
    } else {
        None
    };
    let incoming: BTreeSet<_> = infos
        .values()
        .flat_map(|n| {
            rows(&graph[n.id.to_string()]["next"])
                .iter()
                .filter_map(Pos::parse)
        })
        .collect();
    let hidden = |pos: Pos| {
        let key = pos.id().to_string();
        let cell = &grid[&key];
        grid_mode
            && (!cell.is_object() || cell["show"] == false || num(&graph[&key]["visibility"]) != 0)
    };
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut seen = BTreeSet::new();
    let (mut width, mut height) = (1, 1);
    for info in infos.values() {
        let pos = info.pos;
        let key = info.id.to_string();
        let raw = &graph[&key];
        let cell = &grid[&key];
        let kind = cell["content"]["kind"]
            .as_i64()
            .unwrap_or_else(|| num(&raw["type"]));
        let stage = map::stage(raw, cell);
        let stage_name = theme["stages"][stage]
            .as_str()
            .filter(|name| !name.is_empty());
        let battle = map::battle_type(kind) || !stage.is_empty() || (grid_mode && info.battle);
        let start = trace
            .first()
            .map_or_else(|| !incoming.contains(&pos), |p| p == &pos);
        let (category, label) = describe(kind, battle, start, grid_mode);
        let action = map::manual(game, &point(pos)).ok().filter(|a| a.movement());
        let reachable = action.as_ref().is_some_and(|a| {
            !a.starts_battle() || ctx.config["roguelike"]["simulateBattle"] != false
        });
        let mut links = Vec::new();
        for link in rows(&raw["next"]) {
            let Some(to) = Pos::parse(link) else { continue };
            let locked = link["key"] == true;
            let concealed = truthy(&link["hidden"]) || hidden(to);
            if !seen.insert((pos, to, locked, concealed)) {
                continue;
            }
            links.push(json!({"x":to.0,"y":to.1,"key":locked,"hidden":concealed}));
            edges.push(json!({"from":point(pos),"to":point(to),"key":locked,"hidden":concealed}));
        }
        let mut entry = json!({
            "id":key, "x":pos.0, "y":pos.1, "known":raw.is_object(),
            "type":kind, "category":category, "kind":category,
            "label":stage_name.unwrap_or(label), "typeLabel":label, "next":links,
            "current":cursor==Some(pos), "visited":visited.contains(&pos),
            "hidden":hidden(pos), "resolved":info.resolved, "reachable":reachable,
            "zoneEnd":raw["zone_end"]==true, "isExit":info.exit,
            "isShop":category=="shop" || (info.shop && !info.hint),
            "isBattle":battle, "bankHint":info.hint && !info.bank, "isBank":info.bank,
        });
        if !stage.is_empty() {
            entry["stageId"] = json!(stage);
            entry["stageName"] = json!(stage_name.unwrap_or(stage));
        }
        if reachable {
            entry["move"] = json!({"action":"move", "to":point(pos)});
        }
        width = width.max(pos.0 + 1);
        height = height.max(pos.1 + 1);
        nodes.push(entry);
    }
    nodes.sort_by_key(|n| (num(&n["y"]), num(&n["x"])));
    let pending: Vec<_> = rows(&player["pending"])
        .iter()
        .map(|event| text(&event["type"]))
        .collect();
    let mut view = json!({
        "available":!nodes.is_empty(), "accountId":ctx.account.id, "themeId":id,
        "themeName":theme["name"], "gameMode":game["game"]["mode"], "state":player["state"],
        "mode":if grid_mode {"grid"} else {"graph"}, "zone":layer, "zoneIndex":layer-1,
        "zoneId":zone["id"].as_str().map(str::to_owned).unwrap_or_else(|| format!("zone_{layer}")),
        "zoneName":zone_name, "layers":layers, "hiddenLayers":hidden_layers,
        "width":width, "height":height, "nodes":nodes, "edges":edges,
        "cursor":cursor.map(point), "trace":trace.into_iter().map(point).collect::<Vec<_>>(),
        "pending":pending, "stepRemain":game["module"]["gridZone"]["stepRemain"],
        "constructAvailable":recognition.is_some(),
    });
    if nodes.is_empty() {
        view["reason"] = json!("当前层地图尚未生成");
    }
    if let Some(found) = recognition {
        view["constructId"] = json!(found.id);
        view["sourceId"] = json!(found.source);
        view["confidence"] = json!(found.confidence as f64 / 100.0);
        view["matchedNodes"] = json!(found.count);
        view["matchedEdges"] = json!(found.links);
    } else if id == BLACKSTREAM {
        view["constructReason"] = json!("本层节点与连线尚不足以识别构造");
    }
    view
}
