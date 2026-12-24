use super::*;
use gpui_component::scroll::{Scrollbar, ScrollbarShow};
use std::collections::BTreeMap;

type Pos = (i64, i64);
type Node<'a> = (&'a str, &'a Value);

#[derive(Default)]
pub(super) struct Preview {
    zone: Option<i64>,
    selected: Option<Pos>,
    scroll: ScrollHandle,
}

pub(super) struct Floor<'a> {
    pub zone: i64,
    pub nodes: BTreeMap<Pos, Node<'a>>,
    pub selected: Node<'a>,
    pub cells: &'a Value,
}

fn position(pos: &Value) -> Option<Pos> {
    Some((pos["x"].as_i64()?, pos["y"].as_i64()?))
}

pub(super) fn hidden(node: &Value) -> bool {
    node["visibility"].as_i64().is_some_and(|v| v != 0) || node["type"] == 256
}

fn name(node: &Value) -> &'static str {
    if hidden(node) {
        return "迷雾";
    }
    match node["type"].as_i64() {
        Some(1) => "普通作战",
        Some(2) => "紧急作战",
        Some(4) => "首领",
        Some(8 | 4096 | 2097152) => "商店",
        Some(16) => "休整",
        Some(32) => "不期而遇",
        Some(64) => "宝箱",
        Some(128) => "娱乐",
        Some(512) => "许愿",
        Some(1024) => "献祭",
        Some(2048) => "任务",
        Some(8192) => "通道",
        Some(32768 | 65536) => "剧情",
        Some(131072) => "思绪解读",
        Some(262144) => "对决",
        Some(4194304) => "隧道",
        Some(8388608) => "出口",
        Some(16777216) => "撤离",
        Some(33554432) => "应急助力",
        Some(67108864) => "瞭望塔",
        Some(134217728) => "居民据点",
        Some(268435456) => "空地",
        _ => "特殊",
    }
}

pub(super) fn coord(pos: &Value) -> String {
    format!("({},{})", pos["x"], pos["y"])
}

impl Preview {
    pub(super) fn render<'a>(
        &self,
        current: &'a Value,
        catalog: &Value,
        p: Palette,
        cx: &Context<Console>,
    ) -> (Div, Option<Floor<'a>>) {
        let cursor = &current["player"]["cursor"];
        let zones = &current["map"]["zones"];
        let mut keys: Vec<i64> =
            zones.as_object().into_iter().flatten().filter_map(|(key, _)| key.parse().ok()).collect();
        keys.sort_unstable();
        let active = cursor["zone"].as_i64().filter(|z| keys.contains(z));
        let Some(zone) = self.zone.filter(|z| keys.contains(z)).or(active).or_else(|| keys.first().copied())
        else {
            return (label("尚未进入地图。", 13., p.muted), None);
        };
        let key = zone.to_string();
        let area = &zones[&key];
        let zone_id = string(&area["id"]);
        let mut header = row()
            .gap(px(8.))
            .flex_wrap()
            .child(bold("地图预览", 15., p.text))
            .child(label(format!("区域 {zone}  ·  {zone_id}"), 13., p.muted).flex_1().truncate());
        if active.is_some() {
            header = header.child(command("map-locate", "", "定位当前", false, p, cx, |app, _, _| {
                app.players.rogue_map = Self::default();
            }));
        }
        let mut body = col().gap(px(8.)).min_w_0().child(header);
        if keys.len() > 1 {
            let mut tabs = row().gap(px(5.)).flex_wrap();
            for (i, z) in keys.into_iter().enumerate() {
                let title = if Some(z) == active { format!("{z} · 当前") } else { z.to_string() };
                let tab = row()
                    .h(px(28.))
                    .px(px(10.))
                    .rounded(px(7.))
                    .bg(if z == zone { p.primary } else { p.surface })
                    .child(label(title, 13., if z == zone { p.on_primary } else { p.accent }));
                tabs = tabs.child(click(("map-zone", i), tab, cx, move |app, _, _| {
                    app.players.rogue_map = Self { zone: Some(z), ..Self::default() };
                }));
            }
            body = body.child(tabs);
        }
        let nodes: BTreeMap<_, _> = area["nodes"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(id, node)| Some((position(&node["pos"])?, (id.as_str(), node))))
            .collect();
        let here = position(&cursor["position"]).filter(|_| active == Some(zone));
        let chosen = self
            .selected
            .filter(|_| self.zone == Some(zone))
            .and_then(|pos| nodes.get_key_value(&pos))
            .or_else(|| here.and_then(|pos| nodes.get_key_value(&pos)))
            .or_else(|| nodes.first_key_value());
        let Some((&selected, &entry)) = chosen else {
            return (body.child(label("此区域没有可显示的节点。", 13., p.muted)), None);
        };
        let cells = &current["module"]["gridZone"]["zones"][zone_id]["nodes"];
        let sky = &current["module"]["sky"]["zones"][&key]["nodes"];
        let floor = Floor { zone, nodes, selected: entry, cells };
        let grid = current["game"]["theme"] == "rogue_6" || sky.is_object();
        let layout = Layout::new(&floor, grid);
        let edges = layout.edges(&floor, selected);
        let has_locks = edges.iter().any(|edge| edge.locked);
        let mut chart = div().relative().mx_auto().w(layout.width).h(layout.height).flex_shrink_0().child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    for edge in edges {
                        edge.paint(bounds.origin, window, p);
                    }
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        );
        for (i, (&pos, &(id, node))) in floor.nodes.iter().enumerate() {
            let visited = node.get("fts").is_some() || cells[id]["state"] == 2 || sky[id]["state"] == 3;
            let center = layout.centers[&pos];
            let tile = tile_for(node, here == Some(pos), visited, pos == selected, p)
                .absolute()
                .left(center.x - px(W / 2.))
                .top(center.y - px(H / 2.));
            chart = chart.child(click(("map-node", i), tile, cx, move |app, _, _| {
                let map = &mut app.players.rogue_map;
                map.zone = Some(zone);
                map.selected = Some(pos);
            }));
        }
        if self.scroll.bounds().size.width == px(0.) {
            self.scroll.set_offset(point((px(DX * 1.5) - layout.centers[&selected].x).min(px(0.)), px(0.)));
        }
        let mut scroller = row().id("map-scroll").size_full().overflow_x_scroll().track_scroll(&self.scroll);
        scroller.style().restrict_scroll_to_axis = Some(true);
        let viewport = div()
            .relative()
            .w_full()
            .min_w_0()
            .h(layout.height)
            .rounded(px(10.))
            .bg(p.background)
            .child(scroller.child(chart))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::horizontal(&self.scroll).scrollbar_show(ScrollbarShow::Always)),
            );
        let mut legend = row()
            .gap(px(12.))
            .flex_wrap()
            .child(label("点击节点查看去向", 12., p.muted))
            .child(bold("高亮显示所选节点的连线", 12., p.accent));
        if has_locks {
            legend = legend.child(bold("虚线需解锁", 12., p.warning));
        }
        body = body.child(viewport).child(legend).child(details(entry.1, catalog, p));
        (body, Some(floor))
    }
}

fn tile_for(node: &Value, here: bool, visited: bool, selected: bool, p: Palette) -> Div {
    let (bg, fg) = if selected {
        (p.primary, p.on_primary)
    } else if here {
        (p.secondary_container, p.on_secondary_container)
    } else if hidden(node) || visited {
        (p.panel, p.muted)
    } else {
        (p.surface, p.text)
    };
    let border = if here {
        p.good
    } else if selected {
        p.primary
    } else {
        p.border.opacity(0.55)
    };
    let status = if here {
        "当前"
    } else if visited {
        "已访"
    } else if node["zone_end"] == true {
        "层尾"
    } else {
        ""
    };
    col()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(bg)
        .w(px(W))
        .h(px(H))
        .border_1()
        .when(here, |d| d.border_2())
        .border_color(border)
        .child(bold(name(node), 13., fg).line_height(px(18.)))
        .child(label(format!("{status}{}", coord(&node["pos"])), 11., fg).line_height(px(15.)))
}

fn details(node: &Value, catalog: &Value, p: Palette) -> Div {
    let mut line = row().gap(px(8.)).flex_wrap().child(bold(
        format!("{}  {}", coord(&node["pos"]), name(node)),
        14.,
        p.text,
    ));
    if node["zone_end"] == true {
        line = line.child(label("层尾", 13., p.accent));
    }
    if !hidden(node)
        && let Some(stage) = node["stage"].as_str()
    {
        let title = string(&catalog["stages"][node["type"].to_string()][stage]);
        if !title.is_empty() && title != stage {
            line = line.child(label(title.to_owned(), 13., p.text));
        }
        line = line.child(label(stage.to_owned(), 13., p.muted));
    }
    let edges = list(&node["next"]);
    let mut targets = row().gap(px(8.)).flex_wrap().child(label(
        if edges.is_empty() { "无后续连线" } else { "通向" },
        13.,
        p.muted,
    ));
    for edge in edges {
        let locked = edge["key"] == true;
        let text = format!("{}{}", coord(edge), if locked { " 锁定" } else { "" });
        targets = targets.child(label(text, 13., if locked { p.warning } else { p.accent }));
    }
    col().gap(px(4.)).child(line).child(targets)
}

const W: f32 = 70.;
const H: f32 = 44.;
const DX: f32 = W + 34.;
const DY: f32 = H + 26.;

struct Layout {
    centers: BTreeMap<Pos, Point<Pixels>>,
    width: Pixels,
    height: Pixels,
}

impl Layout {
    fn new(floor: &Floor<'_>, grid: bool) -> Self {
        let mut columns = BTreeMap::<i64, Vec<i64>>::new();
        for &(x, y) in floor.nodes.keys() {
            columns.entry(x).or_default().push(y);
        }
        let left = *columns.first_key_value().unwrap().0;
        let top = floor.nodes.keys().map(|pos| pos.1).min().unwrap();
        let rows = columns.values().map(Vec::len).max().unwrap();
        let mut centers = BTreeMap::new();
        let mut width = px(0.);
        let mut height = px(0.);
        for (i, (&x, ys)) in columns.iter().enumerate() {
            for (j, &y) in ys.iter().enumerate() {
                let (col, row) = if grid {
                    (x.abs_diff(left) as f32, y.abs_diff(top) as f32)
                } else {
                    (i as f32, j as f32 + (rows - ys.len()) as f32 / 2.)
                };
                let center = point(px(DX * (col + 0.5)), px(DY * (row + 0.5)));
                width = width.max(center.x + px(DX / 2.));
                height = height.max(center.y + px(DY / 2. + 8.));
                centers.insert((x, y), center);
            }
        }
        Self { centers, width, height }
    }

    fn edges(&self, floor: &Floor<'_>, selected: Pos) -> Vec<Edge> {
        let mut edges = Vec::new();
        for (&from, &(_, node)) in &floor.nodes {
            for edge in list(&node["next"]) {
                let Some(to) = position(edge) else { continue };
                let Some(&(_, dest)) = floor.nodes.get(&to) else { continue };
                let locked = edge["key"] == true;
                let reverse = list(&dest["next"]).iter().find(|back| position(back) == Some(from));
                // 纵向通路可只解锁一个方向，只有两端锁定状态相同才共用一条线。
                let paired = reverse.is_some_and(|back| (back["key"] == true) == locked);
                if paired && from >= to {
                    continue;
                }
                let mut start = self.centers[&from];
                let mut end = self.centers[&to];
                if reverse.is_some() && !paired {
                    let shift = px(if from < to { -6. } else { 6. });
                    if from.0 == to.0 {
                        start.x += shift;
                        end.x += shift;
                    } else {
                        start.y += shift;
                        end.y += shift;
                    }
                }
                edges.push(Edge {
                    start,
                    end,
                    locked,
                    paired,
                    active: from == selected || (paired && to == selected),
                });
            }
        }
        edges.sort_by_key(|edge| edge.active);
        edges
    }
}

struct Edge {
    start: Point<Pixels>,
    end: Point<Pixels>,
    locked: bool,
    paired: bool,
    active: bool,
}

impl Edge {
    fn paint(self, origin: Point<Pixels>, window: &mut Window, p: Palette) {
        let mut a = origin + self.start;
        let mut b = origin + self.end;
        let vertical = a.x == b.x;
        let (dx, dy) = if vertical {
            (0., if a.y < b.y { 1. } else { -1. })
        } else {
            (if a.x < b.x { 1. } else { -1. }, 0.)
        };
        let inset = point(px(dx * W / 2.), px(dy * H / 2.));
        a += inset;
        b -= inset;
        let stroke = px(if self.active { 2.8 } else { 1.6 });
        let color = if self.locked {
            p.warning
        } else if self.active {
            p.primary
        } else {
            p.border
        };
        let mut path = PathBuilder::stroke(stroke);
        if self.locked {
            path = path.dash_array(&[px(5.), px(3.)]);
        }
        path.move_to(a);
        if vertical || a.y == b.y {
            path.line_to(b);
        } else {
            let bend = point((b.x - a.x) * 0.6, px(0.));
            path.cubic_bezier_to(b, a + bend, b - bend);
        }
        if let Ok(line) = path.build() {
            window.paint_path(line, color);
        }
        if !self.paired {
            let tip = b - point(px(dx * 2.), px(dy * 2.));
            let base = tip - point(px(dx * 5.), px(dy * 5.));
            let wing = point(px(dy * 4.), px(dx * 4.));
            let mut arrow = PathBuilder::stroke(stroke);
            arrow.move_to(base + wing);
            arrow.line_to(tip);
            arrow.line_to(base - wing);
            if let Ok(head) = arrow.build() {
                window.paint_path(head, color);
            }
        }
    }
}
