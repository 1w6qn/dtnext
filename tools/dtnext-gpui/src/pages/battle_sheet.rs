//! Render only planner JSON, not the native client's stage state.
use std::collections::BTreeMap;

use anyhow::{Context as _, Result, ensure};
use gpui::{Context, Div, FontWeight, ParentElement, InteractiveElement, StatefulInteractiveElement, Styled, div, px, prelude::FluentBuilder};
use gpui_component::{Sizable, button::ButtonVariants};
use serde_json::Value;

use crate::{Desktop, appearance::Palette, window::{button, card, secondary_menu}};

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
    pub(crate) editable: bool,
    pub(crate) diff: Option<String>,
    pub(crate) edit_error: Option<String>,
    guide: Vec<Value>,
    alternatives: Vec<Value>,
    locked: Vec<(usize,usize,&'static str)>,
    end_tick: u64,
    lock_tick: u64,
    diagnostic: Option<String>,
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
        "edited" => "单步改动已复演，未重新搜索",
        "paused" => "已暂停 · 仅保留已复验结果",
        "first_clear" => "已返回第一份模型通过的方案，可继续改善",
        _ => "搜索已停止",
    }
}

impl Sheet {
    pub(crate) fn len(&self) -> usize { self.steps.len() }

    pub(crate) fn annotate(&mut self, source: &str) {
        self.note = format!("{source} · {}",self.note);
    }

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
                outcome["kills"], outcome["expected"], outcome["leaked"], outcome["deaths"],
                deploys.len()+plan["observation"]["committed"].as_array().map_or(0,Vec::len),
                skills.len()+plan["observation"]["skills"].as_array().map_or(0,Vec::len))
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
        let leak = &v["review"]["first_leak"];
        let goal=leak["goal"].as_array().filter(|v|v.len()==2).map_or_else(String::new,|tile|format!(" · 终点 ({},{})",tile[0],tile[1]));
        let diagnostic = leak["tick"].as_u64().map(|tick| format!(
            "首漏 {:02}:{:02}+{:02}（第 {tick} 帧）{goal} · 费用 {} · 空位 {} · 敌人剩余生命 {}。{}",
            tick/fps/60,tick/fps%60,tick%fps,leak["dp"],leak["slots"],leak["hp"],
            leak["advice"].as_str().unwrap_or("先看漏敌前的部署。")));
        if let Some(msg) = &diagnostic {lines.insert(0,msg.clone());}
        let locked = plan["observation"]["committed"].as_array().into_iter().flatten()
            .filter_map(|op| Some((usize::try_from(op["row"].as_u64()?).ok()?,
                usize::try_from(op["col"].as_u64()?).ok()?, direction(op["facing"].as_str()?))))
            .collect::<Vec<_>>();
        let note = if locked.is_empty() {note} else {format!("{note} · 开局锁定至 {} 帧，图上「锁」为已部署步骤",plan["observation"]["tick"])};
        Ok((Self { title, note, summary, success: matches!(quality, Some("perfect" | "cleared")),
            cells, steps, rechecked: false, editable: false, diff: None, edit_error: None,
            guide: v["guide"].as_array().cloned().unwrap_or_default(),
            alternatives: v["review"]["alternatives"].as_array().filter(|arr| arr.len()<=2048).cloned().unwrap_or_default(),
            end_tick: plan["outcome"]["tick"].as_u64().unwrap_or(0),
            lock_tick: plan["observation"]["tick"].as_u64().unwrap_or(0), diagnostic, locked }, lines))
    }

    fn edit_controls(&self,cue:&Cue,p:Palette,cx:&Context<Desktop>)->Div {
        let tick=cue.tick;
        let mut pane=div().flex().flex_col().gap_2();
        if let Some((row,col,_))=cue.tile
            && let Some(op)=self.guide.iter().find(|g|g["tick"]==tick)
        {
            let terrain=match self.cells.iter().rev().nth(row).and_then(|r|r.get(col)) {
                Some(b'g')=>1_u64, Some(b'h')=>2, Some(b'+')=>3,_=>0,
            };
            let available=op["available_dp"].as_u64().unwrap_or(0);
            let id=op["id"].as_str().unwrap_or_default();
            let potential=op["potential_rank"].as_u64().map_or_else(||"未提供".into(),|r|r.saturating_add(1).to_string());
            let skill=op["skill"].as_u64().map_or_else(||"无技能".to_owned(),|n|format!("S{n} Lv.{}",op["skill_level"]));
            let favor=op["favor_points"].as_u64().map_or_else(||"未提供".to_owned(),|n|n.to_string());
            let module=op["module"]["id"].as_str().map_or_else(||"无".to_owned(),|name|format!("{} Lv.{}",name,op["module"]["level"]));
            pane=pane.child(div().text_xs().text_color(p.muted).child(format!(
                "点格移位 · 部署时费用 {available} / 需要 {} · 精{} Lv.{} · {skill} · 潜能 {potential} · 信赖点 {favor} · 模组 {module}",
                op["cost"],op["phase"],op["level"])));
            let choices:Vec<_>=self.alternatives.iter().filter_map(|candidate|{
                let new_id=candidate["id"].as_str()?;
                let cost=candidate["cost"].as_u64()?;
                let valid=terrain & candidate["tile"].as_u64()? !=0;
                let reason=if !valid {" · 站位不符"} else if cost>available {" · 费用不足"} else {""};
                Some((new_id.to_owned(),format!("{} · {cost} 费 · 精{} Lv.{}{reason}",
                    candidate["name"].as_str().unwrap_or(new_id),candidate["phase"],candidate["level"]),
                    valid && cost<=available && new_id!=id))
            }).collect();
            let mut tools=div().flex().flex_wrap().items_center().gap_2();
            if !choices.is_empty(){
                tools=tools.child(secondary_menu("plan-swap","换人",choices,None,cx,move|ui,id,_,cx|{
                    ui.move_plan_step(tick,vec!["--operator".into(),id],cx);
                }));
            }
            for (key,dir) in [("plan-up","up"),("plan-left","left"),("plan-right","right"),("plan-down","down")]{
                tools=tools.child(button(key,direction(dir),op["facing"]==dir,op["facing"]!=dir).small()
                    .on_click(cx.listener(move|ui,_,_,cx|ui.move_plan_step(tick,vec!["--facing".into(),dir.into()],cx))));
            }
            pane=pane.child(tools);
        }
        let mut line=div().flex().flex_wrap().items_center().gap_2();
        for (key,delta) in [("plan-less-30",-30i64),("plan-less-1",-1),("plan-more-1",1),("plan-more-30",30)]{
            let target=tick.saturating_add_signed(delta);
            let preview = self.guide.iter().find(|g|g["tick"]==tick).and_then(|op| {
                if delta>=0 {return None}
                let have=op["earlier_dp"][delta.unsigned_abs().to_string()].as_u64()?;
                let need=op["cost"].as_u64()?;
                (have<need).then(||format!("提前 {} 帧时只有 {have} 费，需要 {need} 费。",delta.unsigned_abs()))
            });
            let conflict=self.steps.iter().any(|other|other.tick==target);
            let label=if preview.is_some() {format!("{delta:+} 帧 · 缺费")} else if conflict {format!("{delta:+} 帧 · 冲突")} else {format!("{delta:+} 帧")};
            line=line.child(button(key,label,false,target>self.lock_tick && target<=self.end_tick).small().ghost()
                .on_click(cx.listener(move|ui,_,_,cx|{
                    if conflict {ui.reject_plan_edit("这一帧已有动作，请错开一帧。",cx);}
                    else if let Some(reason)=&preview {ui.reject_plan_edit(reason,cx);}
                    else {ui.move_plan_step(tick,vec!["--tick".into(),target.to_string()],cx);}
                })));
        }
        pane.child(line.child(button("plan-lock","锁到这一步续算",false,tick<self.end_tick).small().outline()
            .on_click(cx.listener(move|ui,_,_,cx|ui.lock_plan_prefix(tick,cx))))
            .child(button("plan-practice-check","去演习核对",false,self.success).small().outline()
                .on_click(cx.listener(|ui,_,_,cx|ui.go_to_practice(cx)))))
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
            for &(row,col,arrow) in &self.locked {
                placed.insert((row,col),(0usize,arrow,false));
            }
            let mut n = 0;
            let editing = self.steps.get(index).filter(|step| self.editable && step.tile.is_some())
                .and_then(|cue| self.guide.iter().find(|entry|entry["tick"]==cue.tick)
                    .map(|entry| (cue.tick,entry["tile"].as_u64().unwrap_or(0),entry)));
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
                        let text = if *order==0 {format!("锁{arrow}")} else if size >= 27. { format!("{order}{arrow}") } else { arrow.to_string() };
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
                    let cell=div().size(px(size)).flex_none().flex().items_center().justify_center()
                        .border_1().border_color(p.panel).rounded_sm().bg(color).text_color(ink)
                        .text_size(px((size * 0.44).clamp(7., 14.))).font_weight(FontWeight::SEMIBOLD).child(label);
                    if let Some((frame,allowed,op))=editing {
                        let occupied=op["occupied"].as_array().is_some_and(|list|list.iter()
                            .any(|tile|tile[0].as_u64()==Some(pos.0 as u64)&&tile[1].as_u64()==Some(pos.1 as u64)));
                        let unchanged=op["row"].as_u64()==Some(pos.0 as u64)&&op["col"].as_u64()==Some(pos.1 as u64);
                        let terrain = match tile {b'g'=>1,b'h'=>2,b'+'=>3,_=>0};
                        line=line.child(cell.id(("plan-cell",r*columns+c)).cursor_pointer()
                            .hover(move |style| style.border_color(if !occupied && terrain & allowed !=0 {p.accent}else{p.warning}))
                            .on_click(cx.listener(move |ui,_,_,cx| {
                                if unchanged { return; }
                                if occupied {
                                    ui.reject_plan_edit("这一步执行时，该格已有干员占用。",cx);
                                    return;
                                }
                                if terrain & allowed == 0 {
                                    ui.reject_plan_edit("该格不可部署或站位类型不符；请选择高台、地面或两用格。",cx);
                                    return;
                                }
                                ui.move_plan_step(frame,vec!["--row".into(),pos.0.to_string(),"--col".into(),pos.1.to_string()],cx);
                            })));
                    } else { line=line.child(cell); }
                }
                board = board.child(line);
            }
            out = out.child(board)
                .child(div().text_xs().text_color(p.muted).child(if self.steps.is_empty() && self.locked.is_empty() {
                    "入＝出敌点　终＝保护点　浅色＝高台　深色＝地面。只看地形，不代表部署建议。"
                } else {
                    "入＝出敌点　终＝保护点　数字是部署顺序，箭头是朝向；不推断存活状态。"
                }));
        }
        if let Some(msg)=&self.diagnostic {
            out = out.child(div().text_sm().text_color(p.warning).child(msg.clone()));
        }
        if let Some(msg)=&self.diff {
            out=out.child(div().text_sm().text_color(p.text).child(msg.clone()))
                .child(div().flex().flex_wrap().gap_2()
                    .child(button("plan-adopt","设为主解",true,true).small()
                        .on_click(cx.listener(|ui,_,_,cx|ui.choose_plan(true,cx))))
                    .child(button("plan-original","回到主解",false,true).small()
                        .on_click(cx.listener(|ui,_,_,cx|ui.choose_plan(false,cx)))));
        }
        let Some(cue) = self.steps.get(index) else {
            if self.editable && self.success && !self.locked.is_empty() {
                out=out.child(button("plan-practice-locked","去演习核对",false,true).small().outline()
                    .on_click(cx.listener(|ui,_,_,cx|ui.go_to_practice(cx))));
            }
            if let Some(message)=&self.edit_error {
                out=out.child(div().text_sm().text_color(p.warning).child(message.clone()));
            }
            return out;
        };
        if self.editable {
            out=out.child(self.edit_controls(cue,p,cx));
            if let Some(message)=&self.edit_error {
                out=out.child(div().text_sm().text_color(p.warning).child(message.clone()));
            }
        }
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
