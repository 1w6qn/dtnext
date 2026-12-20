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
        let player = div().flex().flex_col().min_w_0().justify_between().gap_3()
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().text_size(px(28.)).font_weight(FontWeight::BOLD).child(name.to_owned()))
                .child(div().px_3().py_1().rounded_full().text_sm().font_weight(FontWeight::SEMIBOLD)
                    .bg(p.primary).text_color(p.on_primary).child(format!("Lv. {}", number(v.level))))
                .child(div().text_sm().text_color(p.muted).child(format!("经验 {}", number(v.exp)))))
            .child(div().flex().items_center().gap_2().text_sm()
                .child(glyph("game-ui/story.svg", p.accent, 20.))
                .child(format!("主线  {stage}")))
            .child(stamina)
            .child(div().flex().flex_wrap().gap_2().text_xs().text_color(p.muted)
                .child(source)
                .when_some(v.read_at.as_ref().filter(|_| v.source != "template"), |row, stamp|
                    row.child(format!("读取于 {}", stamp.format("%H:%M:%S")))));
        let wallet = div().grid().grid_cols(self.workspace.columns(144., 2)).gap_1()
            .rounded(px(20.)).overflow_hidden().children([
                ("龙门币", v.gold, p.secondary_container, p.on_secondary_container),
                ("合成玉", v.orundum, p.tertiary_container, p.on_tertiary_container),
                ("信用", v.social_point, p.surface, p.text),
                ("招聘许可", v.recruit_license, p.surface, p.text),
            ].map(|(title, amount, bg, fg)| {
                div().min_w_0().flex().flex_col().justify_center().gap_1().rounded(px(6.))
                    .bg(bg).text_color(fg).px_4().py_3()
                    .child(div().text_sm().child(title))
                    .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(number(amount)))
            }));
        let status = div().rounded(px(24.)).bg(p.panel).p_5()
            .grid().grid_cols(self.workspace.columns(328., 2)).gap_5()
            .child(player).child(wallet);
        let stat = |value: Option<usize>, unit: &str| value.map_or_else(|| "未读取".into(), |n| format!("{n} {unit}"));
        let stats = [
            ("overview-operators", Tab::Operators, "干员", "game-ui/operator.svg", stat(v.operator_count, "名")),
            ("overview-items", Tab::Items, "仓库", "game-ui/package.svg", stat(v.items.as_ref().map(Vec::len), "种物品")),
            ("overview-squads", Tab::Squads, "编队", "game-ui/friends.svg", stat(v.squads.as_ref().map(Vec::len), "支队伍")),
            ("overview-recordings", Tab::Replays, "录像", "game-ui/replay.svg", stat(v.replays.as_ref().map(Vec::len), "条记录")),
        ];
        let columns = if self.workspace.columns(180., 4) >= 4 { 4 } else { self.workspace.columns(140., 2) };
        let mut rows = div().flex().flex_col().min_w_0().gap_4().child(status)
            .child(div().grid().grid_cols(columns).gap_2().children(stats.map(|(id, tab, title, icon, count)| {
                Button::new(id).ghost().compact().w_full().min_w_0().h_auto().py_3().px_3()
                    .rounded(px(20.)).bg(p.panel).justify_start()
                    .child(div().flex().items_center().justify_center().size(px(40.))
                        .rounded_full().bg(p.selected).child(glyph(icon, p.accent, 22.)))
                    .child(div().flex().flex_col().items_start()
                        .child(div().text_base().text_color(p.text).font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().text_sm().text_color(p.muted).child(count)))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.open_save_section(tab, cx)))
            })));
        let revision = lib.display_revision();
        let cap = self.workspace.columns(110., 8);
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
                        Button::new(("overview-operator", i)).ghost().w_full().min_w_0().compact().h_auto().py_3().rounded(px(20.))
                            .bg(p.panel).disabled(instance.is_none()).tooltip(format!("{name} · Lv.{}", number(op.level)))
                            .child(div().flex().flex_col().min_w_0().gap_1().items_center()
                                .child(crate::game_ui::operator_thumb(art.image, p, 64.).rounded(px(16.)))
                                .child(div().max_w(px(86.)).truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(name.to_owned()))
                                .child(div().text_xs().text_color(p.muted).child(format!("Lv.{}", number(op.level))))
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
