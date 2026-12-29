use super::*;
use gpui_component::scroll::{Scrollbar, ScrollbarShow};
use std::collections::{BTreeMap, BTreeSet};

type Pos = (i64, i64);
type Node<'a> = (&'a str, &'a Value);

#[derive(Default)]
pub(in crate::window::console::players) struct Preview {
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

pub(super) fn display_name<'a>(value: &'a Value, id: &str) -> Option<&'a str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty() && *s != id)
}

fn name<'a>(node: &Value, catalog: &'a Value) -> &'a str {
    if hidden(node) {
        return tr("迷雾");
    }
    let kind = node["type"].to_string();
    if let Some(title) = display_name(&catalog["nodeNames"][&kind], &kind) {
        return title;
    }
    match node["type"].as_i64() {
        Some(1) => tr("普通作战"),
        Some(2) => tr("紧急作战"),
        Some(4) => tr("首领"),
        Some(8 | 4096 | 2097152) => tr("商店"),
        Some(16) => tr("休整"),
        Some(32) => tr("不期而遇"),
        Some(64) => tr("宝箱"),
        Some(128) => tr("娱乐"),
        Some(512) => tr("许愿"),
        Some(1024) => tr("献祭"),
        Some(2048) => tr("派遣"),
        Some(8192) => tr("通道"),
        Some(16384) => tr("地区委托"),
        Some(32768 | 65536) => tr("剧情"),
        Some(131072) => tr("去伪存真"),
        Some(262144) => tr("狭路相逢"),
        Some(524288) => tr("指点迷津"),
        Some(1048576) => tr("误入奇境"),
        Some(4194304) => tr("曲折密道"),
        Some(8388608) => tr("险路尽头"),
        Some(16777216) => tr("险路小径"),
        Some(33554432) => tr("应急助力"),
        Some(67108864) => tr("羽瞰点"),
        Some(134217728) => tr("“居民”据点"),
        Some(268435456) => tr("林间空地"),
        _ => tr("特殊"),
    }
}

pub(super) fn coord(pos: &Value) -> String {
    tr_format!("第{}列第{}行", "Col {} row {}", pos["x"].as_u64().unwrap_or_default() + 1, pos["y"].as_u64().unwrap_or_default() + 1)
}

fn area_title(area: &Value, catalog: &Value, order: usize) -> String {
    let id = string(&area["id"]);
    display_name(&catalog["zoneNames"][id], id)
        .map(str::to_owned)
        .unwrap_or_else(|| tr_format!("区域 {}", "Zone {}", order + 1))
}

#[derive(Default)]
struct Trail {
    visits: BTreeMap<Pos, Vec<usize>>,
    steps: BTreeSet<(Pos, Pos)>,
}

impl Trail {
    fn read(player: &Value, zone: i64) -> Self {
        let mut trail = Self::default();
        let mut previous = None;
        for (i, step) in list(&player["trace"]).iter().enumerate() {
            let pos = position(&step["position"]).filter(|_| step["zone"] == zone);
            if let Some(at) = pos {
                trail.visits.entry(at).or_default().push(i + 1);
                if let Some(from) = previous {
                    trail.steps.insert((from, at));
                }
            }
            previous = pos;
        }
        trail
    }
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
        if keys.is_empty() {
            return (label(tr("尚未进入地图。"), 13., p.muted), None);
        }
        let active = cursor["zone"].as_i64().and_then(|z| keys.binary_search(&z).ok());
        let index = self.zone.and_then(|z| keys.binary_search(&z).ok()).or(active).unwrap_or(0);
        let zone = keys[index];
        let key = zone.to_string();
        let area = &zones[&key];
        let zone_id = string(&area["id"]);
        let mut header = row()
            .gap(px(8.))
            .flex_wrap()
            .child(bold(tr("地图预览"), 15., p.text))
            .child(label(area_title(area, catalog, index), 13., p.muted).flex_1().truncate());
        if active.is_some() {
            header = header.child(command("map-locate", "", tr("定位当前"), false, p, cx, |app, _, _| {
                app.players.rogue_map = Self::default();
            }));
        }
        let mut body = col().gap(px(8.)).min_w_0().child(header);
        if keys.len() > 1 {
            let mut tabs = row().gap(px(5.)).flex_wrap();
            for (i, z) in keys.into_iter().enumerate() {
                let mut title = area_title(&zones[z.to_string()], catalog, i);
                if Some(i) == active {
                    title.push_str(tr(" · 当前"));
                }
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
        let here = position(&cursor["position"]).filter(|_| active == Some(index));
        let chosen = self
            .selected
            .filter(|_| self.zone == Some(zone))
            .and_then(|pos| nodes.get_key_value(&pos))
            .or_else(|| here.and_then(|pos| nodes.get_key_value(&pos)))
            .or_else(|| nodes.first_key_value());
        let Some((&selected, &entry)) = chosen else {
            return (body.child(label(tr("此区域没有可显示的节点。"), 13., p.muted)), None);
        };
        let cells = &current["module"]["gridZone"]["zones"][zone_id]["nodes"];
        let sky = &current["module"]["sky"]["zones"][&key]["nodes"];
        let floor = Floor { zone, nodes, selected: entry, cells };
        let grid = current["game"]["theme"] == "rogue_6" || sky.is_object();
        let layout = Layout::new(&floor, grid);
        let trail = Trail::read(&current["player"], zone);
        let edges = layout.edges(&floor, selected, &trail);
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
            let step = trail.visits.get(&pos).and_then(|steps| steps.first()).copied();
            let visited = step.is_some() || node.get("fts").is_some() || sky[id]["state"] == 3;
            let status = match step {
                _ if here == Some(pos) => tr("当前").into(),
                Some(n) => tr_format!("第 {n} 步", "Step {n}"),
                None if visited => tr("已访").into(),
                None if node["zone_end"] == true => tr("层尾").into(),
                None => coord(&node["pos"]),
            };
            let center = layout.centers[&pos];
            let tile = tile_for(node, catalog, status, here == Some(pos), visited, pos == selected, p)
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
            .child(row().gap(px(5.)).child(div().w(px(20.)).h(px(4.)).rounded_full().bg(p.good)).child(bold(
                tr("已走路线"),
                12.,
                p.good,
            )))
            .child(bold(tr("选中节点的去向"), 12., p.accent));
        if has_locks {
            legend = legend.child(bold(tr("虚线需解锁"), 12., p.warning));
        }
        let visits = trail.visits.get(&selected).map_or(&[][..], Vec::as_slice);
        body = body.child(viewport).child(legend).child(details(entry.1, catalog, visits, p));
        (body, Some(floor))
    }
}

fn tile_for(
    node: &Value,
    catalog: &Value,
    status: String,
    here: bool,
    visited: bool,
    selected: bool,
    p: Palette,
) -> Div {
    let (bg, fg) = if selected {
        (p.primary, p.on_primary)
    } else if here || visited {
        (p.secondary_container, p.on_secondary_container)
    } else if hidden(node) {
        (p.panel, p.muted)
    } else {
        (p.surface, p.text)
    };
    let border = if here || visited {
        p.good
    } else if selected {
        p.primary
    } else {
        p.border.opacity(0.55)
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
        .child(bold(name(node, catalog).to_owned(), 13., fg).line_height(px(18.)).max_w_full().truncate())
        .child(label(status, 11., fg).line_height(px(15.)).max_w_full().truncate())
}

fn details(node: &Value, catalog: &Value, visits: &[usize], p: Palette) -> Div {
    let mut line = row().gap(px(8.)).flex_wrap().child(bold(
        format!("{}  {}", coord(&node["pos"]), name(node, catalog)),
        14.,
        p.text,
    ));
    if node["zone_end"] == true {
        line = line.child(label(tr("层尾"), 13., p.accent));
    }
    if !hidden(node)
        && let Some(stage) = node["stage"].as_str()
    {
        let title = display_name(&catalog["stageNames"][stage], stage)
            .or_else(|| display_name(&catalog["stages"][node["type"].to_string()][stage], stage));
        if let Some(title) = title {
            line = line.child(label(title.to_owned(), 13., p.text));
        }
    }
    for step in visits {
        line = line.child(label(tr_format!("第 {step} 步", "Step {step}"), 13., p.good));
    }
    let edges = list(&node["next"]);
    let mut targets = row().gap(px(8.)).flex_wrap().child(label(
        if edges.is_empty() { tr("无后续连线") } else { tr("通向") },
        13.,
        p.muted,
    ));
    for edge in edges {
        let locked = edge["key"] == true;
        let text = format!("{}{}", coord(edge), if locked { tr(" 锁定") } else { "" });
        targets = targets.child(label(text, 13., if locked { p.warning } else { p.accent }));
    }
    col().gap(px(4.)).child(line).child(targets)
}

const W: f32 = 88.;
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

    fn edges(&self, floor: &Floor<'_>, selected: Pos, trail: &Trail) -> Vec<Edge> {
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
                    forward: trail.steps.contains(&(from, to)),
                    backward: paired && trail.steps.contains(&(to, from)),
                });
            }
        }
        edges.sort_by_key(|edge| (edge.forward || edge.backward, edge.active));
        edges
    }
}

struct Edge {
    start: Point<Pixels>,
    end: Point<Pixels>,
    locked: bool,
    paired: bool,
    active: bool,
    forward: bool,
    backward: bool,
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
        let walked = self.forward || self.backward;
        let stroke = px(if walked {
            4.
        } else if self.active {
            2.8
        } else {
            1.6
        });
        let color = if walked {
            p.good
        } else if self.locked {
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
        let arrow_at = |window: &mut Window, end: Point<Pixels>, dx: f32, dy: f32| {
            let tip = end - point(px(dx * 2.), px(dy * 2.));
            let base = tip - point(px(dx * 5.), px(dy * 5.));
            let wing = point(px(dy * 4.), px(dx * 4.));
            let mut arrow = PathBuilder::stroke(stroke);
            arrow.move_to(base + wing);
            arrow.line_to(tip);
            arrow.line_to(base - wing);
            if let Ok(head) = arrow.build() {
                window.paint_path(head, color);
            }
        };
        if !self.paired || self.forward {
            arrow_at(window, b, dx, dy);
        }
        if self.backward {
            arrow_at(window, a, -dx, -dy);
        }
    }
}
