//! All portraits and counts belong to the selected save, never the last task.
use super::*;
use gpui::FontWeight;

impl Desktop {
    pub(super) fn save_dashboard(&self, v: &Overview, source: &'static str, cx: &Context<Self>) -> Div {
        let p = self.appearance.palette();
        let lib = &self.saves.library;
        let name = v.name.as_deref().filter(|s| !s.is_empty()).unwrap_or("本机玩家");
        let stage = v.stage.as_deref().filter(|id| !id.is_empty())
            .map(|id| label(&lib.catalog.stage_names, id)).unwrap_or("—");
        let stamina = match (v.ap, v.max_ap) {
            (Some(ap), Some(max)) if ap >= 0 && max > 0 =>
                crate::visual::progress(p, "理智", ap as usize, max as usize),
            _ => div().text_sm().child(format!("理智  {} / {}", number(v.ap), number(v.max_ap))),
        };
        let player = div().flex().flex_col().min_w_0().gap_2()
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().text_2xl().font_weight(FontWeight::BOLD).child(name.to_owned()))
                .child(div().px_2().py_1().rounded_md().text_sm().font_weight(FontWeight::SEMIBOLD)
                    .bg(p.selected).text_color(p.accent).child(format!("Lv. {}", number(v.level))))
                .child(div().text_sm().text_color(p.muted).child(format!("经验 {}", number(v.exp)))))
            .child(div().text_sm().child(format!("主线  {stage}"))).child(stamina);
        let status = div().rounded_lg().bg(p.panel).p_4().flex().flex_col().gap_3()
            .child(div().grid().grid_cols(self.workspace.columns(300., 2)).gap_4()
                .child(player).child(div().grid().grid_cols(2).gap_2().children([
                    badge(p, "龙门币", number(v.gold), p.text),
                    badge(p, "合成玉", number(v.orundum), p.text),
                    badge(p, "信用", number(v.social_point), p.text),
                    badge(p, "招聘许可", number(v.recruit_license), p.text),
                ])))
            .child(div().flex().flex_wrap().gap_2().text_xs().text_color(p.muted)
                .child(source)
                .when_some(v.read_at.as_ref().filter(|_| v.source != "template"), |row, stamp|
                    row.child(format!("读取于 {}", stamp.format("%H:%M:%S")))));
        let stat = |value: Option<usize>, unit: &str| value.map_or_else(|| "未读取".into(), |n| format!("{n} {unit}"));
        let stats = [
            ("overview-operators", Tab::Operators, "干员", "game-ui/operator.svg", stat(v.operator_count, "名")),
            ("overview-items", Tab::Items, "仓库", "game-ui/package.svg", stat(v.items.as_ref().map(Vec::len), "种物品")),
            ("overview-squads", Tab::Squads, "编队", "game-ui/friends.svg", stat(v.squads.as_ref().map(Vec::len), "支队伍")),
            ("overview-recordings", Tab::Replays, "录像", "game-ui/replay.svg", stat(v.replays.as_ref().map(Vec::len), "条记录")),
        ];
        let columns = if self.workspace.columns(180., 4) >= 4 { 4 } else { self.workspace.columns(140., 2) };
        let mut rows = div().flex().flex_col().min_w_0().gap_3().child(status)
            .child(div().grid().grid_cols(columns).gap_2().children(stats.map(|(id, tab, title, icon, count)| {
                Button::new(id).compact().w_full().min_w_0().h(px(62.)).rounded_lg().bg(p.panel)
                    .child(glyph(icon, p.accent, 24.))
                    .child(div().flex().flex_col().items_start()
                        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().text_xs().text_color(p.muted).child(count)))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.open_save_section(tab, cx)))
            })));
        let revision = lib.display_revision();
        let cap = self.workspace.columns(98., 8);
        if !v.operators.is_empty() {
            rows = rows.child(div().flex().flex_col().gap_2()
                .child(div().flex().flex_wrap().items_center().justify_between().gap_1()
                    .child(crate::window::section_heading(p, "在册干员"))
                    .child(div().text_xs().text_color(p.muted).child(self.save_art_status(crate::assets::Kind::Operators, cx))))
                .child(div().grid().grid_cols(cap).gap_2()
                    .children(v.operators.iter().take(usize::from(cap)).enumerate().map(|(i, op)| {
                        let instance = op.instance_id;
                        let art = self.save_operator_art(op, cx);
                        let name = op.presentation(&lib.catalog).0;
                        Button::new(("overview-operator", i)).w_full().min_w_0().compact().h_auto().py_2().rounded_lg()
                            .bg(p.panel).disabled(instance.is_none()).tooltip(format!("{name} · Lv.{}", number(op.level)))
                            .child(div().flex().flex_col().min_w_0().gap_1().items_center()
                                .child(crate::game_ui::operator_thumb(art.image, p, 52.))
                                .child(div().max_w(px(86.)).truncate().text_xs().child(name.to_owned()))
                                .when(art.reference, |tile| tile.child(div().text_xs().text_color(p.muted).child("本机参考"))))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if ui.current_save_source() && ui.saves.library.display_revision() == revision {
                                    ui.open_save_section(Tab::Operators, cx);
                                    ui.saves.library.operator_detail = instance;
                                    ui.saves.library.detail_from_status = true;
                                    cx.notify();
                                }
                            }))
                    }))));
        }
        rows
    }
}
