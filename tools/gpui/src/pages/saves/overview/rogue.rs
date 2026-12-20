use super::{Overview, label};
use crate::{Desktop, visual::badge, window::{button, card}};
use gpui::{
    Context, Div, InteractiveElement, ParentElement, PathBuilder, StatefulInteractiveElement,
    Styled, canvas, div, point, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct RogueView {
    zone: Option<i64>,
    node: Option<(i64, i64)>,
    plan: Vec<(i64, i64)>,
    revision: Option<u64>,
    show_journey: bool,
    journey_page: usize,
}

impl RogueView {
    fn planned(&self, revision: u64, zone: i64) -> &[(i64,i64)] {
        if self.revision == Some(revision) && self.zone == Some(zone) { &self.plan } else { &[] }
    }

    fn focus(&mut self, revision: u64, zone: i64, node: Option<(i64,i64)>) {
        if self.revision != Some(revision) || self.zone != Some(zone) { self.plan.clear(); }
        self.revision = Some(revision);
        self.zone = Some(zone);
        self.node = node;
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Run {
    active: bool,
    theme: Option<String>,
    mode: Option<String>,
    grade: Option<i64>,
    state: Option<String>,
    current_zone: Option<i64>,
    level: Option<i64>,
    hp: Option<i64>,
    max_hp: Option<i64>,
    gold: Option<i64>,
    shield: Option<i64>,
    hope: Option<i64>,
    used_hope: Option<i64>,
    capacity: Option<i64>,
    operators: Option<i64>,
    relics: Option<i64>,
    steps: Option<i64>,
    #[serde(default)]
    limited: bool,
    #[serde(default)]
    zones: Vec<Zone>,
    #[serde(default)]
    can_plan: bool,
    #[serde(default)]
    at_entrance: bool,
    journey: Option<Journey>,
    journey_status: Option<String>,
}
#[derive(Deserialize)]
struct Journey {
    theme: String,
    package: String,
    partial: bool,
    ended: bool,
    entries: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    number: u64,
    at: i64,
    kind: String,
    item: Option<String>,
    point: Option<(i64, i64, i64)>,
}

impl Entry {
    fn verb(&self) -> &'static str {
        match self.kind.as_str() {
            "start" => "开始探索",
            "move" => "经过节点",
            "enterBattle" => "开战",
            "victory" => "战斗胜利",
            "defeat" => "战斗失败",
            "reward" => "领取奖励",
            "event" => "处理事件",
            "branch" => "选择分支",
            "dice" => "骰子选择",
            "shop" => "商店操作",
            "zone" => "区域奖励",
            "recruitSet" => "招募组合",
            "recruit" => "招募",
            "temporary" => "临时招募",
            "assist" => "借用助战",
            "band" => "选择分队",
            "relic" => "获得藏品",
            "lostRelic" => "移除藏品",
            "leave" => "放弃探索",
            "finish" => "完成结算",
            _ => "探索记录",
        }
    }
}

impl Run {
    fn verification(&self) -> &'static str {
        match self.journey_status.as_deref() {
            Some("versionMismatch") => "内容包已变化。请切回原版本，勿按旧记录续走。",
            Some("mismatch") => "主题或开局与当前存档不同，已隔离旧记录。",
            Some("invalid") => "记录格式无法核对。",
            Some("matched") => "主题和内容包一致。",
            Some("partial") => "只保留部分历程，当前记录与服务内容包一致。",
            Some("offline") => "离线快照，连接原服务后再核对内容包。",
            Some("tooLarge") => "记录超过展示限制，未载入。",
            _ => "尚无可核对的开局记录。",
        }
    }
}
#[derive(Deserialize)]
struct Zone {
    key: i64,
    id: Option<String>,
    index: Option<i64>,
    special: bool,
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    x: i64,
    y: i64,
    kind: i64,
    hidden: bool,
    battle_fog: bool,
    visited: bool,
    current: bool,
    end: bool,
    stage: Option<String>,
    next: Vec<Edge>,
}
#[derive(Deserialize)]
struct Edge {
    x: i64,
    y: i64,
    key: bool,
}

impl Zone {
    fn title(&self) -> String {
        if self.special
            || self
                .id
                .as_deref()
                .is_some_and(|id| id.starts_with("zone_s_"))
        {
            self.index
                .filter(|n| (1..=10).contains(n))
                .map_or_else(|| "特殊区域".into(), |n| format!("第 {n} 层 · 特殊区域"))
        } else if let Some(index) = self.index.filter(|n| (1..=10).contains(n)) {
            format!("第 {index} 层")
        } else if (1000..=1005).contains(&self.key) {
            format!("第 {} 层", self.key - 999)
        } else if (1..=10).contains(&self.key) {
            format!("第 {} 层", self.key)
        } else {
            format!("区域 {}", self.key)
        }
    }
}

impl Node {
    fn label(&self) -> (&'static str, &'static str) {
        if self.hidden {
            return if self.battle_fog {
                ("?", "迷雾 · 战斗")
            } else {
                ("?", "未揭示")
            };
        }
        match self.kind {
            1 => ("战", "普通作战"),
            2 => ("险", "紧急作战"),
            4 => ("首", "首领作战"),
            8 | 2_097_152 => ("商", "商店"),
            16 => ("休", "休整"),
            32 => ("遇", "不期而遇"),
            64 => ("宝", "宝藏"),
            128 => ("闲", "娱乐"),
            512 => ("愿", "得偿所愿"),
            1024 => ("祭", "祭祀"),
            2048 => ("遣", "远征"),
            4096 => ("商", "商店作战"),
            8192 | 4_194_304 => ("门", "传送"),
            32_768 | 65_536 => ("事", "剧情事件"),
            131_072 => ("炼", "炼化"),
            262_144 => ("决", "决斗"),
            8_388_608 => ("出", "出口"),
            16_777_216 => ("路", "通道"),
            33_554_432 => ("援", "应急助力"),
            67_108_864 => ("雨", "观雨"),
            134_217_728 => ("据", "居民据点"),
            268_435_456 => ("空", "空地"),
            _ => ("·", "节点"),
        }
    }
}

fn theme_name(id: &str) -> &str {
    match id {
        "rogue_1" => "傀影与猩红孤钻",
        "rogue_2" => "水月与深蓝之树",
        "rogue_3" => "探索者的银凇止境",
        "rogue_4" => "萨卡兹的无终奇语",
        "rogue_5" => "界园志异",
        "rogue_6" => "沉沦者的黑流树海",
        _ => id,
    }
}

impl Desktop {
    fn rogue_journey(&self, run: &Run, cx: &mut Context<Self>) -> Div {
        let palette = self.appearance.palette();
        let Some(log) = &run.journey else {
            return div().text_sm().text_color(palette.muted).child(run.verification());
        };
        let view = &self.saves.library.rogue;
        let catalog = &self.saves.library.catalog;
        const PER_PAGE: usize = 8;
        let pages = log.entries.len().div_ceil(PER_PAGE).max(1);
        let page = view.journey_page.min(pages - 1);
        let visible = view.show_journey || !run.active;
        let intro = div().flex().flex_wrap().items_center().gap_2()
            .when(run.active, |bar| bar.child(
                button("rogue-toggle-log", if visible { "收起历程" } else { "本局历程" }, false, true)
                    .on_click(cx.listener(|ui, _, _, cx| {
                        let view = &mut ui.saves.library.rogue;
                        view.show_journey = !view.show_journey;
                        view.journey_page = 0;
                        cx.notify();
                    }))))
            .child(div().text_sm().text_color(palette.muted).child(run.verification()));
        let panel = div().flex().flex_col().gap_1().child(intro);
        if !visible { return panel; }
        let rows = log.entries.iter().rev().skip(page * PER_PAGE).take(PER_PAGE).map(|row| {
            let item = row.item.as_deref().map(|id| {
                let name = catalog.operators.get(id).or_else(|| catalog.items.get(id))
                    .or_else(|| catalog.stage_names.get(id)).map_or(id, String::as_str);
                format!(" · {name}")
            }).unwrap_or_default();
            let position = row.point.map_or_else(String::new, |(key, x, y)| {
                let zone = run.zones.iter().find(|zone| zone.key == key);
                let floor = zone.map_or_else(|| format!("区域 {key}"), Zone::title);
                format!(" · {floor} ({x}, {y})")
            });
            let time = if row.at == 0 { "旧轨迹".to_owned() } else {
                chrono::DateTime::from_timestamp(row.at, 0)
                    .map(|t| t.with_timezone(&chrono::Local).format("%m-%d %H:%M:%S").to_string())
                    .unwrap_or_default()
            };
            div().text_sm().child(format!("#{}  {}  {}{item}{position}", row.number, time, row.verb()))
        });
        panel
            .child(div().text_sm().child(format!("{} · {} · 包 {}{}",
                theme_name(&log.theme), if log.ended { "上次探索" } else { "进行中" },
                log.package, if log.partial { " · 部分记录" } else { "" })))
            .child(div().flex().flex_col().gap_1().children(rows))
            .when(pages > 1, |panel| panel.child(div().flex().flex_wrap().gap_2().items_center()
                .child(button("rogue-older", "更早", false, page + 1 < pages)
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.saves.library.rogue.journey_page = (page + 1).min(pages - 1);
                        cx.notify();
                    })))
                .child(div().text_sm().child(format!("{} / {pages}", page + 1)))
                .child(button("rogue-newer", "较新", false, page > 0)
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.saves.library.rogue.journey_page = page.saturating_sub(1);
                        cx.notify();
                    })))))
    }

    fn rogue_branches(&self, run: &Run, zone: &Zone, cx: &mut Context<Self>) -> Div {
        let palette = self.appearance.palette();
        let view = &self.saves.library.rogue;
        let provenance = if run.journey.as_ref().is_some_and(|journey| !journey.partial)
            && !matches!(run.journey_status.as_deref(), Some("versionMismatch" | "mismatch")) {
            "首层种子由服务端按生成时间、主题和难度派生。迷雾与随机结果不会提前公开。"
        } else {
            "本局原始种子来源尚未核实。迷雾与随机结果不会提前公开。"
        };
        let panel = div().flex().flex_col().gap_2()
            .child(div().text_xs().text_color(palette.muted).child(provenance));
        if run.current_zone != Some(zone.key) || !run.can_plan || run.limited
            || matches!(run.journey_status.as_deref(), Some("versionMismatch" | "mismatch" | "invalid")) {
            return panel.child(div().text_sm().text_color(palette.muted).child(
                "仅在当前层地图完整、等待移动且没有版本冲突时预选路线。"));
        }
        let key = zone.key;
        let revision = self.saves.library.overview_revision;
        let plan = view.planned(revision,key);
        let current = zone.nodes.iter().find(|node| node.current);
        let last = plan.last().and_then(|at| zone.nodes.iter().find(|n| (n.x, n.y) == *at)).or(current);
        let entry_x = zone.nodes.iter().map(|n| n.x).min();
        let choices = zone.nodes.iter().filter_map(|node| {
            let pos = (node.x, node.y);
            if node.current || node.visited || plan.contains(&pos) { return None; }
            let locked = if let Some(origin) = last {
                origin.next.iter().find(|e| (e.x, e.y) == pos)?.key
            } else if run.at_entrance && entry_x == Some(node.x) {
                false
            } else {
                return None;
            };
            Some((node, locked))
        }).collect::<Vec<_>>();
        let path = plan.iter().filter_map(|pos| {
            let node = zone.nodes.iter().find(|n| (n.x, n.y) == *pos)?;
            Some(format!("{} ({}, {})", node.label().1, node.x, node.y))
        }).collect::<Vec<_>>().join(" → ");
        let buttons = choices.iter().enumerate().map(|(index, (node, locked))| {
            let pos = (node.x, node.y);
            let kind = node.label().1;
            let step = plan.len();
            let previous = plan.last().copied();
            let costs = if *locked { " · 锁路，需核对消耗" } else { "" };
            let stage = node.stage.as_deref().filter(|_| !node.hidden)
                .map(|id| format!(" · {}", label(&self.saves.library.catalog.stage_names, id)))
                .unwrap_or_default();
            Button::new(("rogue-plan", index)).label(format!("{kind} ({}, {}){costs}", node.x, node.y))
                .tooltip(format!("{kind}{stage}{costs}"))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if ui.saves.library.overview_revision != revision {return;}
                    let view = &mut ui.saves.library.rogue;
                    let path = view.planned(revision,key);
                    if path.len() == step && path.last().copied() == previous {
                        view.focus(revision,key,Some(pos));
                        view.plan.push(pos);
                        cx.notify();
                    }
                }))
        });
        panel
            .child(div().text_sm().child("点击分支预选，地图编号表示顺序。仅使用公开连线，实际消耗和移动请回游戏确认，刷新存档将清除预选。"))
            .when(!plan.is_empty(), |panel| panel
                .child(div().text_sm().text_color(palette.accent).child(path))
                .child(div().flex().flex_wrap().gap_2()
                    .child(button("rogue-undo", "退一步", false, true)
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if ui.saves.library.overview_revision != revision {return;}
                            let view = &mut ui.saves.library.rogue;
                            if view.planned(revision,key).is_empty() {return;}
                            view.plan.pop();
                            view.node = view.plan.last().copied();
                            cx.notify();
                        })))
                    .child(button("rogue-reset", "重选", false, true)
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if ui.saves.library.overview_revision != revision {return;}
                            let view = &mut ui.saves.library.rogue;
                            if view.planned(revision,key).is_empty() {return;}
                            view.plan.clear();
                            view.node = None;
                            cx.notify();
                        })))))
            .when(choices.is_empty(), |panel| panel.child(div().text_sm().text_color(palette.muted)
                .child("没有更多可见的后续连线。")))
            .child(div().flex().flex_wrap().gap_2().children(buttons))
    }

    pub(super) fn render_rogue(
        &self,
        overview: &Overview,
        source: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(run) = &overview.rogue else {
            return card(
                cx,
                "未能读取集成战略",
                "点「刷新存档」重试；如本机服务仍在运行，请确认它已更新。",
            );
        };
        if !run.active {
            return card(
                cx,
                "没有进行中的探索",
                "此存档开始集成战略后，地图和当前进度会显示在这里。",
            ).child(self.rogue_journey(run, cx));
        }
        let p = self.appearance.palette();
        let view = &self.saves.library.rogue;
        let phase = match run.state.as_deref() {
            Some("INIT") => "开局准备",
            Some("WAIT_MOVE") => "等待移动",
            Some("PENDING") => "有待处理事件",
            Some("ENDING") => "结算中",
            _ => "探索状态未识别",
        };
        let mode = match run.mode.as_deref() {
            Some("NORMAL") => "普通",
            Some("EASY") => "简单",
            Some("MONTH_TEAM") => "月度小队",
            Some("CHALLENGE") => "挑战",
            Some(other) => other,
            None => "模式未知",
        };
        let mut stats = Vec::new();
        stats.push(badge(p, "状态", phase, p.text));
        if let Some(grade) = run.grade {
            stats.push(badge(p, "难度档", grade.to_string(), p.text));
        }
        if let Some(hp) = run.hp {
            let value = run
                .max_hp
                .filter(|max| *max > 0)
                .map_or_else(|| hp.to_string(), |m| format!("{hp} / {m}"));
            stats.push(badge(p, "目标生命", value, p.good));
        }
        if let Some(hope) = run.hope {
            let value = run.used_hope.map_or_else(
                || hope.to_string(),
                |used| format!("{} / {hope}", hope.saturating_sub(used).max(0)),
            );
            stats.push(badge(p, "希望", value, p.accent));
        }
        for (name, count) in [
            ("源石锭", run.gold),
            ("护盾", run.shield),
            ("指挥等级", run.level),
            ("编队上限", run.capacity),
            ("已招募", run.operators),
            ("藏品", run.relics),
            ("行动力", run.steps),
        ] {
            if let Some(count) = count {
                stats.push(badge(p, name, count.to_string(), p.text));
            }
        }
        let revision = self.saves.library.overview_revision;
        let zone = view
            .zone
            .filter(|_| view.revision == Some(revision))
            .or(run.current_zone)
            .and_then(|key| run.zones.iter().find(|z| z.key == key))
            .or_else(|| run.zones.iter().find(|z| Some(z.key) == run.current_zone))
            .or_else(|| run.zones.first());
        let panel = card(
            cx,
            theme_name(run.theme.as_deref().unwrap_or("集成战略")).to_owned(),
            format!("{mode} · {source}"),
        )
        .child(div().flex().flex_wrap().gap_2().children(stats))
        .child(self.rogue_journey(run, cx))
        .when(run.limited, |panel| {
            panel.child(
                div()
                    .text_sm()
                    .text_color(p.warning)
                    .child("存档地图超出可显示范围，部分区域未载入。"),
            )
        });
        let Some(zone) = zone else {
            return panel.when(!run.limited, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child("首个区域尚未生成。"),
                )
            });
        };
        let is_current = |zone: &Zone| Some(zone.key) == run.current_zone;
        let chosen = view
            .node
            .filter(|_| view.revision == Some(revision) && view.zone == Some(zone.key))
            .and_then(|pos| zone.nodes.iter().find(|n| (n.x, n.y) == pos))
            .or_else(|| zone.nodes.iter().find(|n| n.current));
        let chosen_coords = chosen.map(|n| (n.x, n.y));
        let floor_tabs = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(run.zones.iter().map(|z| {
                let key = z.key;
                let name = if is_current(z) {
                    format!("{} · 当前", z.title())
                } else {
                    z.title()
                };
                let b = Button::new(("rogue-zone", key as u64)).label(name);
                let b = crate::window::choice(b, key == zone.key, cx);
                b.on_click(cx.listener(move |ui, _, _, cx| {
                    if ui.saves.library.overview_revision != revision {return;}
                    ui.saves.library.rogue.focus(revision,key,None);
                    cx.notify();
                }))
            }));
        let details = if let Some(node) = chosen {
            let (_, kind) = node.label();
            let progress = if node.current {
                "当前位置"
            } else if node.visited {
                "已到访"
            } else {
                "未到访"
            };
            let stage = node
                .stage
                .as_deref()
                .map(|id| label(&self.saves.library.catalog.stage_names, id).to_owned());
            let route_count = node
                .next
                .iter()
                .filter(|e| zone.nodes.iter().any(|n| (n.x, n.y) == (e.x, e.y)))
                .count();
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded(px(16.))
                .bg(p.surface)
                .child(div().child(format!(
                    "{kind} · {progress}{}",
                    if node.end { " · 区域终点" } else { "" }
                )))
                .when_some(stage, |d, stage| {
                    d.child(div().text_sm().text_color(p.text).child(stage))
                })
                .child(div().text_sm().text_color(p.muted).child(format!(
                    "坐标 {}, {} · {} 条出边",
                    node.x, node.y, route_count
                )))
        } else {
            div()
                .text_sm()
                .text_color(p.muted)
                .child("点地图节点看类型、关卡与到访状态。")
        };
        panel
            .child(floor_tabs)
            .when(!zone.nodes.is_empty(), |d| d.child(self.rogue_branches(run, zone, cx)))
            .when(!zone.nodes.is_empty(), |d| {
                d.child(self.draw_rogue_map(zone, chosen_coords, cx))
            })
            .when(zone.nodes.is_empty(), |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child("此区域暂无可显示的节点。"),
                )
            })
            .when(!zone.nodes.is_empty(), |d| d.child(details))
    }

    fn draw_rogue_map(
        &self,
        zone: &Zone,
        chosen: Option<(i64, i64)>,
        cx: &mut Context<Self>,
    ) -> Div {
        const COL: f32 = 67.;
        const ROW: f32 = 54.;
        const PAD: f32 = 17.;
        const SIZE: f32 = 36.;
        let p = self.appearance.palette();
        let revision = self.saves.library.overview_revision;
        let steps = self.saves.library.rogue.planned(revision,zone.key).iter().copied()
            .enumerate().map(|(index,pos)| (pos,index+1)).collect::<BTreeMap<_,_>>();
        let xs: BTreeSet<_> = zone.nodes.iter().map(|n| n.x).collect();
        let ys: BTreeSet<_> = zone.nodes.iter().map(|n| n.y).collect();
        let width = 2. * PAD + SIZE + COL * xs.len().saturating_sub(1) as f32;
        let height = 2. * PAD + SIZE + ROW * ys.len().saturating_sub(1) as f32;
        let xs: BTreeMap<_, _> = xs
            .into_iter()
            .enumerate()
            .map(|(i, x)| (x, PAD + COL * i as f32))
            .collect();
        let ys: BTreeMap<_, _> = ys
            .into_iter()
            .enumerate()
            .map(|(i, y)| (y, PAD + ROW * i as f32))
            .collect();
        let coords = |x, y| Some((*xs.get(&x)?, *ys.get(&y)?));
        let nodes: BTreeMap<_, _> = zone
            .nodes
            .iter()
            .map(|node| ((node.x, node.y), node))
            .collect();
        let edges = zone
            .nodes
            .iter()
            .flat_map(|node| {
                node.next
                    .iter()
                    .filter_map(|edge| {
                        let target = *nodes.get(&(edge.x, edge.y))?;
                        if (node.x, node.y) == (edge.x, edge.y) {
                            return None;
                        }
                        let from = coords(node.x, node.y)?;
                        let to = coords(edge.x, edge.y)?;
                        let origin = (node.x, node.y);
                        let number = steps.get(&(edge.x,edge.y)).copied();
                        let planned = number.is_some_and(|n| {
                            (node.current && n == 1) || steps.get(&origin).is_some_and(|i| *i + 1 == n)
                        });
                        let highlighted = planned || (steps.is_empty() && node.current) || chosen == Some(origin);
                        Some((from, to, highlighted, planned, edge.key, target.hidden))
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let paths = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                for ((ax, ay), (bx, by), highlighted, planned, locked, hidden) in edges {
                    let mut stroke = PathBuilder::stroke(px(if planned { 3.6 } else if highlighted { 2.5 } else { 1.4 }));
                    let pt = |x, y| bounds.origin + point(px(x + SIZE / 2.), px(y + SIZE / 2.));
                    let a = pt(ax, ay);
                    let b = pt(bx, by);
                    if locked || hidden {
                        for step in 0..8 {
                            let start = step as f32 / 8.;
                            let end = (step as f32 + 0.55) / 8.;
                            stroke.move_to(a + (b - a) * start);
                            stroke.line_to(a + (b - a) * end);
                        }
                    } else {
                        stroke.move_to(a);
                        stroke.line_to(b);
                    }
                    if let Ok(path) = stroke.build() {
                        window.paint_path(
                            path,
                            if locked {
                                p.warning
                            } else if highlighted {
                                p.accent
                            } else {
                                p.muted
                            },
                        );
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let key = zone.key;
        let chips = zone
            .nodes
            .iter()
            .filter_map(|n| {
                let pos = (n.x, n.y);
                let (x, y) = coords(n.x, n.y)?;
                let (icon, name) = n.label();
                let active = chosen == Some(pos);
                let step = steps.get(&pos);
                let marker = if n.current { "◎" } else if n.visited && !active { "✓" } else { icon };
                let b = Button::new(("rogue-node", ((n.x + 512) * 1025 + n.y + 512) as u64))
                    .label(step.map_or_else(|| marker.to_owned(), |n| n.to_string()))
                    .tooltip(format!("{name} · {}, {}", n.x, n.y))
                    .w(px(SIZE))
                    .h(px(SIZE));
                let b = if n.current || active || step.is_some() { b.primary() } else { b };
                Some(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .child(b.on_click(cx.listener(move |ui, _, _, cx| {
                            if ui.saves.library.overview_revision != revision {return;}
                            ui.saves.library.rogue.focus(revision,key,Some(pos));
                            cx.notify();
                        }))),
                )
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id(("rogue-map", zone.key as u64))
                    .w_full()
                    .max_h(px(335.))
                    .overflow_scroll()
                    .rounded(px(18.))
                    .bg(p.background)
                    .child(
                        div()
                            .relative()
                            .w(px(width))
                            .h(px(height))
                            .child(paths)
                            .children(chips),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("◎ 当前　✓ 已到访　? 未揭示"),
            )
    }
}
