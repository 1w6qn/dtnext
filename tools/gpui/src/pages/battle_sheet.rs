//! Render only planner JSON, not the native client's stage state.
use std::collections::BTreeMap;

use anyhow::{Context as _, Result, ensure};
use gpui::{Context, Div, FontWeight, ParentElement, Styled, div, px, prelude::FluentBuilder};
use gpui_component::{Sizable, button::ButtonVariants};
use serde_json::Value;

use crate::{Desktop, appearance::Palette, window::{button, card}};

#[derive(Clone)]
struct Cue {
    tick: u64,
    label: String,
    tile: Option<(usize, usize, &'static str)>,
}

#[derive(Clone)]
pub(crate) struct Sheet {
    title: String,
    note: String,
    summary: String,
    success: bool,
    cells: Vec<Vec<u8>>,
    steps: Vec<Cue>,
    pub(crate) rechecked: bool,
}

fn direction(s: &str) -> &'static str {
    match s {
        "up" => "↑", "right" => "→", "down" => "↓", "left" => "←", _ => "?",
    }
}

fn explanation(stop: &str) -> &'static str {
    match stop {
        "deadline" => "达到时间预算",
        "exhausted" => "已用完候选次数，不代表无解",
        "unsupported" => "当前模型不支持或关卡资源不完整",
        "infeasible" => "当前约束下未找到可行动作",
        "perfect" => "零漏敌后停止搜索",
        _ => "搜索已停止",
    }
}

impl Sheet {
    pub(crate) fn parse(v: &Value) -> Result<(Self, Vec<String>)> {
        ensure!(v["client_verified"] == false && v["stage"].is_string()
            && v.get("plan").is_some_and(|p| p.is_null() || p.is_object()), "不是离线规划报告");
        let fps = v["frames_per_second"].as_u64().filter(|f| (1..=240).contains(f)).context("缺少有效的帧率")?;
        let plan = &v["plan"];
        let stop = v["stop"].as_str().context("缺少停止原因")?;
        let quality = v["quality"].as_str();
        let protected = v["reason"] == "protected_or_unharmful_target";
        let status = match quality {
            Some("perfect") => "模型零漏敌",
            Some("cleared") => "模型通过 · 有漏敌",
            Some("partial") => "未通过 · 仅供诊断",
            _ => "没有可复验的方案",
        };
        let code = v["code"].as_str().filter(|s| !s.is_empty()).unwrap_or_else(|| v["stage"].as_str().unwrap_or("—"));
        let title = format!("{code}  {}  ·  {status}", v["name"].as_str().unwrap_or_default());
        let mut lines = vec![format!("{} · 耗时 {:.2} ms · 加载资源 {:.2} ms · 尝试 {} 次",
            explanation(stop), v["elapsed_us"].as_u64().unwrap_or(0) as f64 / 1000.,
            v["catalog_us"].as_u64().unwrap_or(0) as f64 / 1000., v["attempts"].as_u64().unwrap_or(0))];
        if let Some(reason) = v["reason"].as_str() { lines.push(format!("原因：{reason}")); }
        if let Some(warnings) = v["warnings"].as_array() {
            for warning in warnings.iter().filter_map(Value::as_str).take(24) {
                lines.push(format!("模型限制：{warning}"));
            }
        }
        let map = v["map"].as_array().context("缺少地图")?;
        let cells: Vec<_> = map.iter().filter_map(Value::as_str).map(|row| row.as_bytes().to_vec()).collect();
        let width = cells.first().map_or(0, Vec::len);
        ensure!(cells.len() == map.len() && cells.iter().all(|row| row.len() == width && row.is_ascii()),
            "地图行长度不一致");
        let mut steps = Vec::new();
        let summary = if plan.is_object() {
            ensure!(!cells.is_empty() && width > 0 && plan["fingerprint"].is_string(), "方案缺少地图或指纹");
            let outcome = &plan["outcome"];
            let end = outcome["end"].as_str().context("方案缺少终局")?;
            ensure!(matches!((quality, end), (Some("perfect"), "perfect") | (Some("cleared"), "cleared")
                | (Some("partial"), "defeat" | "timeout" | "stalled")), "方案与终局不一致");
            let guide = v["guide"].as_array().context("缺少部署表")?;
            let deploys = plan["actions"].as_array().context("缺少部署记录")?;
            let skills = plan["skills"].as_array().context("缺少技能记录")?;
            ensure!(guide.len() == deploys.len() && deploys.len() + skills.len() <= 100_000, "操作表长度不符");
            let mut names = BTreeMap::new();
            for (idx, (action, label)) in deploys.iter().zip(guide).enumerate() {
                let id = action["operator"].as_str().context("缺少干员 ID")?;
                let tick = action["tick"].as_u64().context("缺少部署时间")?;
                let row = action["row"].as_u64().context("部署行无效")? as usize;
                let col = action["col"].as_u64().context("部署列无效")? as usize;
                let arrow = direction(action["facing"].as_str().unwrap_or_default());
                ensure!(row < cells.len() && col < width && arrow != "?"
                    && label["id"] == id && label["tick"] == tick, "部署表与方案不一致");
                let name = label["name"].as_str().unwrap_or(id);
                names.insert(id, name);
                steps.push(Cue { tick, tile: Some((row, col, arrow)), label: format!(
                    "部署 {} · {name}  ({row}, {col}) {arrow}", idx + 1) });
            }
            for skill in skills {
                let id = skill["operator"].as_str().context("缺少开技对象")?;
                let tick = skill["tick"].as_u64().context("缺少开技时间")?;
                let name = names.get(id).copied().unwrap_or(id);
                steps.push(Cue { tick, tile: None, label: format!("开启技能 · {name}") });
            }
            steps.sort_by_key(|step| step.tick);
            for cue in &mut steps {
                cue.label = format!("{:02}:{:02}+{:02}   {}", cue.tick / fps / 60,
                    cue.tick / fps % 60, cue.tick % fps, cue.label);
            }
            lines.push(format!("{} 帧/秒 · 坐标从左下角起算，按（行，列）排列。", fps));
            lines.extend(steps.iter().take(768).map(|cue| cue.label.clone()));
            if steps.len() > 768 { lines.push("完整操作请查看报告目录中的 report.json。".into()); }
            format!("击杀 {}/{}　漏敌 {}　阵亡 {}　部署 {}　开技 {}",
                outcome["kills"], outcome["expected"], outcome["leaked"], outcome["deaths"], deploys.len(), skills.len())
        } else {
            ensure!(quality.is_none(), "未提供方案，不能标为已通过");
            v["hint"].as_str().or_else(|| {
                if protected {
                    Some("本关含需保护的单位，当前模型无法判断它们能否存活。没有生成部署方案。")
                } else {
                    v["reason"].as_str()
                }
            }).unwrap_or(explanation(stop)).chars().take(210).collect()
        };
        let cells = if width <= 32 && cells.len() <= 24 { cells } else {
            lines.push("地图较大，请按坐标核对部署与开技时间。".into());
            Vec::new()
        };
        let note = if protected { "以下只展示关卡基础地形。增加时间预算不能补足这项机制。" }
            else if stop == "unsupported" { "未开始搜索，未执行游戏操作。请检查关卡资源与模型限制。" }
            else if plan.is_null() { "没有执行游戏操作；可调整资源或预算后重试。" }
            else { "离线模型 · 未经真实客户端复验" }.to_owned();
        Ok((Self { title, note, summary, success: matches!(quality, Some("perfect" | "cleared")),
            cells, steps, rechecked: false }, lines))
    }

    pub(crate) fn render(&self, p: Palette, step: usize, width: f32, cx: &Context<Desktop>) -> Div {
        let index = step.min(self.steps.len().saturating_sub(1));
        let mut out = card(cx, self.title.clone(), if self.rechecked {
            "独立模型复演一致 · 未经真实客户端复验".to_owned()
        } else { self.note.clone() })
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD)
                .text_color(if self.success { p.good } else { p.warning }).child(self.summary.clone()));
        if let Some(row) = self.cells.first().filter(|row| !row.is_empty()) {
            let columns = row.len();
            let size = ((width - 50.) / columns as f32).min(280. / self.cells.len() as f32).clamp(8., 36.);
            let mut placed = BTreeMap::new();
            let mut n = 0;
            for (i, item) in self.steps.iter().take(index + 1).enumerate() {
                if let Some((r, c, arrow)) = item.tile {
                    n += 1;
                    placed.insert((r, c), (n, arrow, i == index));
                }
            }
            let mut board = div().flex().flex_col().items_center();
            for (r, tiles) in self.cells.iter().enumerate() {
                let mut line = div().flex().flex_none();
                for (c, tile) in tiles.iter().enumerate() {
                    let pos = (self.cells.len() - 1 - r, c);
                    let (color, ink, label) = if let Some((order, arrow, current)) = placed.get(&pos) {
                        let text = if size >= 27. { format!("{order}{arrow}") } else { arrow.to_string() };
                        if *current { (p.primary, p.on_primary, text) } else { (p.selected, p.accent, text) }
                    } else {
                        match tile {
                            b'R' => (p.danger.opacity(0.2), p.danger, "入".to_owned()),
                            b'B' => (p.good.opacity(0.2), p.good, "终".to_owned()),
                            b'h' => (p.border.opacity(0.52), p.muted, String::new()),
                            b'g' | b'+' => (p.surface, p.muted, String::new()),
                            b'.' => (p.surface.opacity(0.6), p.muted, "·".to_owned()),
                            _ => (p.background, p.muted, String::new()),
                        }
                    };
                    line = line.child(div().size(px(size)).flex_none().flex().items_center().justify_center()
                        .border_1().border_color(p.panel).rounded_sm().bg(color).text_color(ink)
                        .text_size(px((size * 0.44).clamp(7., 14.))).font_weight(FontWeight::SEMIBOLD).child(label));
                }
                board = board.child(line);
            }
            out = out.child(board)
                .child(div().text_xs().text_color(p.muted).child(if self.steps.is_empty() {
                    "入＝出敌点　终＝保护点　浅色＝高台　深色＝地面。只看地形，不代表部署建议。"
                } else {
                    "入＝出敌点　终＝保护点　数字是部署顺序，箭头是朝向；不推断存活状态。"
                }));
        }
        let Some(cue) = self.steps.get(index) else { return out };
        out.child(div().flex().flex_wrap().items_center().gap_2()
            .child(button("plan-prev", "上一步", false, index > 0).small().outline()
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.battle.step = index.saturating_sub(1);
                    cx.notify();
                })))
            .child(div().text_sm().text_color(p.muted).child(format!("{} / {}", index + 1, self.steps.len())))
            .child(button("plan-next", "下一步", false, index + 1 < self.steps.len()).small().outline()
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.battle.step = index + 1;
                    cx.notify();
                })))
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(cue.label.clone()))
            .when(self.steps.len() > 2, |bar| bar.child(
                button("plan-rewind", "回到首步", false, index != 0).small().ghost()
                    .on_click(cx.listener(|ui, _, _, cx| { ui.battle.step = 0; cx.notify(); })),
            )))
    }
}
