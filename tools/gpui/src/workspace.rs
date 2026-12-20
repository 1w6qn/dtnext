//! The shell owns only navigation and presentation. A shortcut always opens the
//! same page as its full route; never let it submit a job or change a save.
mod receipts;
pub(crate) use receipts::feedback_build;
use gpui::{
    Animation, AnimationExt, Context, Div, FontWeight, ParentElement, Pixels,
    Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
};

use crate::{
    Desktop, Page,
    game_ui::glyph,
    window::{button, secondary_menu},
};

const RAIL_WIDTH: f32 = 92.;
const MAX_PAGE_WIDTH: f32 = 1176.;

#[derive(Default)]
pub(crate) struct Workspace {
    pub(crate) ledger: receipts::Ledger,
    trail: Vec<Page>,
    last: std::collections::BTreeMap<Page, Page>,
    pub(crate) scrolls: std::collections::BTreeMap<usize, gpui::ScrollHandle>,
    pub(crate) report: Option<Page>,
    pub(crate) rail: bool,
    header_width: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl Workspace {
    pub(crate) fn enter(&mut self, from: Page, to: Page) {
        self.report = None;
        self.ledger.close();
        if from == to { return; }
        if from != Page::Tools { self.last.insert(from.section(), from); }
        if let Some(index) = self.trail.iter().position(|&page| page == to) {
            self.trail.truncate(index);
        } else {
            self.trail.push(from);
        }
    }

    pub(crate) fn measure(&mut self, page: Page, window: &Window) {
        let size = window.viewport_size();
        let w = f32::from(size.width);
        self.height = f32::from(size.height);
        self.rail = w >= 840. && self.height >= 570.;
        let w = if self.rail { w - RAIL_WIDTH } else { w };
        self.header_width = w.min(MAX_PAGE_WIDTH);
        let cap: f32 = match page {
            Page::History | Page::SaveLibrary | Page::Launch | Page::Tools => MAX_PAGE_WIDTH,
            Page::Client | Page::Server | Page::Releases | Page::Backups => 888.,
            _ => 820.,
        };
        self.width = cap.min(w).max(0.);
    }

    pub(crate) fn inset(&self) -> f32 {
        if self.width < 646. || self.height < 520. { 12. } else { 20. }
    }

    pub(crate) fn content_width(&self) -> f32 {
        (self.width - 2. * self.inset()).max(0.)
    }

    pub(crate) fn columns(&self, min: f32, max: u16) -> u16 {
        (((self.content_width() + 10.) / (min + 10.)) as u16).clamp(1, max.max(1))
    }
}

impl Page {
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Self::Launch => "game-ui/play.svg",
            Self::SaveLibrary => "game-ui/save.svg",
            Self::Official => "game-ui/operator.svg",
            Self::History => "game-ui/history.svg",
            Self::Tools => "game-ui/tools.svg",
            Self::Settings => "game-ui/settings.svg",
            Self::Backups => "game-ui/backup.svg",
            Self::Planner => "game-ui/base.svg",
            Self::Solve => "game-ui/battle.svg",
            Self::Replay => "game-ui/replay.svg",
            Self::Friends => "game-ui/friends.svg",
            Self::Story => "game-ui/story.svg",
            Self::Client => "game-ui/client.svg",
            Self::Server => "game-ui/server.svg",
            Self::Releases => "game-ui/package.svg",
            Self::Versions => "game-ui/layers.svg",
            Self::Maintenance => "game-ui/tools.svg",
        }
    }
}

impl Desktop {
    pub(crate) fn sections(&self) -> &'static [Page] {
        if self.management_only {
            &[Page::Releases, Page::Server, Page::SaveLibrary, Page::Backups, Page::Planner]
        } else {
            &[Page::Launch, Page::Planner, Page::Replay, Page::Settings]
        }
    }

    fn scene_name(&self, page: Page) -> &'static str {
        if self.management_only { return page.title(); }
        match page {
            Page::Launch => "游戏",
            Page::Planner => "规划",
            Page::Replay => "记录",
            Page::Settings => "设置",
            _ => page.title(),
        }
    }

    fn scene_pages(&self) -> &'static [Page] {
        match self.page.section() {
            Page::Launch => &[Page::Launch, Page::SaveLibrary, Page::History, Page::Story, Page::Friends],
            Page::Planner => &[Page::Planner, Page::Solve],
            Page::Replay => &[Page::Replay, Page::Official, Page::Backups],
            _ => &[Page::Settings, Page::Client, Page::Releases, Page::Server, Page::Versions, Page::Maintenance],
        }
    }

    fn choose_root(&mut self, scene: Page, cx: &mut Context<Self>) {
        let page = if self.management_only || scene == self.page.section() || scene == Page::Launch {
            scene
        } else {
            self.workspace.last.get(&scene).copied().filter(|p| p.section() == scene).unwrap_or(scene)
        };
        self.finder.close();
        self.workspace.report = None;
        self.navigate(page, cx);
        self.workspace.trail.clear();
        cx.notify();
    }

    pub(crate) fn active_section(&self) -> Page {
        if self.management_only || self.page == Page::Tools { self.page } else { self.page.section() }
    }

    fn target_caption(&self) -> String {
        use crate::pages::remote_launch::LaunchTarget;
        let slot = self.profiles.active();
        if self.management_only || self.connections.target == LaunchTarget::Local {
            if self.profile_error.is_some() { return "本机 · 存档不可读".into(); }
            let kind = slot.display_kind();
            if self.workspace.width < 485. { return format!("本机 · {kind}"); }
            return format!("本机私服 · {kind}");
        }
        if self.connections.target == LaunchTarget::Official { "官服 · 原客户端".into() }
        else { "第三方服".into() }
    }

    fn rail_item(&self, page: Page, cx: &Context<Self>) -> Button {
        let p = self.appearance.palette();
        let selected = page == self.active_section() && !self.finder.open;
        let ink = if selected { p.accent } else { p.muted };
        let icon = div().flex().items_center().justify_center().rounded_full().h(px(34.)).w(px(60.))
            .when(selected, |d| d.bg(p.selected))
            .child(glyph(page.icon(), ink, 23.));
        let label = if page == Page::Tools { "工具箱" } else { self.scene_name(page) };
        Button::new(("rail", page as usize)).ghost().compact().w(px(80.)).h(px(66.))
            .rounded(px(22.)).border_0().tooltip(page.title())
            .child(div().flex().flex_col().items_center().gap_1()
                .map(|d| if selected {
                    d.child(icon.with_animation(("rail-entry", page as usize),
                        Animation::new(std::time::Duration::from_millis(260)),
                        |el, t| el.w(px(34. + 26. * (1. - (1. - t).powi(3))))))
                } else { d.child(icon) })
                .child(div().text_size(px(13.)).text_color(ink)
                    .when(selected, |d| d.font_weight(FontWeight::BOLD))
                    .child(label)))
            .on_click(cx.listener(move |ui, _, _, cx| {
                if page == Page::Tools { ui.navigate(page, cx); } else { ui.choose_root(page, cx); }
            }))
    }

    fn search_button(&self, expanded: bool, cx: &Context<Self>) -> Button {
        let p = self.appearance.palette();
        Button::new("find-command").compact().ghost().rounded_full().border_0().h(px(40.))
            .bg(p.surface).tooltip("查找功能 · Ctrl + K")
            .child(glyph("icons/search.svg", p.muted, 21.))
            .when(expanded, |b| b.px_4()
                .child(div().text_sm().text_color(p.muted).child("查找功能"))
                .child(div().ml_2().text_xs().text_color(p.muted).child("Ctrl K")))
            .on_click(cx.listener(|ui, _, window, cx| {
                if ui.finder.open { ui.close_finder(window, cx); } else { ui.open_finder(window, cx); }
            }))
    }

    pub(crate) fn navigation(&self, cx: &Context<Self>) -> Div {
        use crate::appearance::Appearance;
        let p = self.appearance.palette();
        let rail = self.workspace.rail;
        let light = self.appearance.is_light();
        let entry = if self.management_only { Page::Releases } else { Page::Launch };
        let active = self.active_section();
        let size = if rail { 46. } else { 34. };
        let brand = || Button::new("brand-home").ghost().compact().rounded_full().border_0()
            .size(px(size)).tooltip(if self.management_only { "本机管理" } else { "DoctorateNext" })
            .child(div().relative().size(px(size)).flex().items_center().justify_center()
                .child(glyph("game-ui/bloom.svg", p.primary, size).absolute())
                .child(glyph("game-ui/brand.svg", p.on_primary, size * 0.66)))
            .on_click(cx.listener(move |ui, _, _, cx| ui.choose_root(entry, cx)));
        div().flex().flex_none().items_center().gap_1()
            .when(rail, |bar| bar.flex_col().w(px(RAIL_WIDTH)).py_4()
                .child(div().mb_4().child(brand()))
                .children(self.sections().iter().map(|&page| self.rail_item(page, cx)))
                .when(!self.management_only, |bar| bar.child(self.rail_item(Page::Tools, cx)))
                .child(div().flex_1()))
            .when(!rail, |bar| {
                let choices = self.sections().iter().map(|&p| (p, self.scene_name(p).to_owned(), true)).collect();
                bar.h(px(if self.workspace.height < 520. { 44. } else { 54. })).px_3()
                    .child(brand())
                    .child(secondary_menu("sections", self.scene_name(active), choices, Some(active), cx,
                        |ui, page, _, cx| ui.choose_root(page, cx)))
                    .child(div().flex_1().min_w_0())
                    .child(self.search_button(false, cx))
                    .when(!self.management_only, |bar| bar.child(Button::new("open-tools").ghost().rounded_full()
                        .compact().tooltip("工具箱").child(glyph(Page::Tools.icon(), p.text, 20.))
                        .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Tools, cx)))))
            })
            .when(self.page != Page::Launch || self.finder.open || self.workspace.ledger.open, |bar| bar.child(
                Button::new("scope-always-visible").ghost().compact().rounded_full().size(px(40.))
                    .tooltip(if self.management_only || self.connections.target == crate::pages::remote_launch::LaunchTarget::Local {
                        format!("{} · {}", self.target_caption(), self.profiles.active().name)
                    } else { self.target_caption() })
                    .child(glyph(Page::SaveLibrary.icon(), p.accent, 21.))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        if ui.management_only || ui.connections.target == crate::pages::remote_launch::LaunchTarget::Local {
                            ui.open_save_overview(cx);
                        } else { ui.navigate(Page::Launch, cx); }
                    }))))
            .child(Button::new("quick-appearance").ghost().compact().rounded_full().size(px(40.))
                .tooltip(if light { "切换深色" } else { "切换浅色" })
                .child(glyph(if light { "game-ui/moon.svg" } else { "game-ui/sun.svg" }, p.muted, 22.))
                .on_click(cx.listener(|ui, _, window, cx| {
                    let theme = if ui.appearance.is_light() { Appearance::DeepSea } else { Appearance::Daylight };
                    ui.apply_appearance(theme, window, cx);
                })))
    }

    pub(crate) fn remember_result(&mut self) {
        self.end_receipt();
        let visual = self.tasks.visual.is_some();
        self.tasks.remember_tool_result();
        if self.tasks.origin == Some(self.page)
            && visual && self.report_available() && !self.finder.open
        {
            self.workspace.report = Some(self.page);
        }
    }

    pub(crate) fn report_available(&self) -> bool {
        matches!(self.page, Page::Planner | Page::Replay | Page::Solve | Page::Maintenance
            | Page::Versions | Page::Client | Page::Official | Page::Releases)
            && !(self.page == Page::Solve && self.battle.tab != crate::pages::battle_plan::Tab::Offline)
            && !(self.page == Page::Replay && self.replay_import)
            && self.tasks.results.contains_key(&self.page)
    }

    pub(crate) fn showing_report(&self) -> bool {
        self.workspace.report == Some(self.page) && self.report_available()
    }

    fn return_label(&self) -> Option<&'static str> {
        if self.finder.open { return Some(self.page.title()); }
        if self.workspace.ledger.open { return Some("返回"); }
        if self.showing_report() { return Some("操作"); }
        if self.page == Page::History && let Some(label) = self.history_return_label() {
            return Some(label);
        }
        if self.page == Page::SaveLibrary && let Some(label) = self.save_return_label() {
            return Some(label);
        }
        self.workspace.trail.last().copied().map(Page::title)
    }

    pub(crate) fn workspace_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finder.open {
            self.close_finder(window, cx);
        } else if self.workspace.ledger.open {
            self.workspace.ledger.close();
            cx.notify();
        } else if self.showing_report() {
            self.workspace.report = None;
            cx.notify();
        } else if self.page == Page::History && self.history_return_label().is_some() {
            self.back_to_history(cx);
        } else if self.page == Page::SaveLibrary && self.save_return_label().is_some() {
            self.back_to_save(cx);
        } else if let Some(target) = self.workspace.trail.last().copied() {
            self.navigate(target, cx);
        }
    }

    pub(crate) fn workspace_header(&self, cx: &Context<Self>) -> Option<Div> {
        let p = self.appearance.palette();
        let show_back = self.return_label();
        let title = if self.finder.open { "查找功能" } else if self.workspace.ledger.open { "操作记录" } else if self.showing_report() { "最近结果" } else { self.page.title() };
        let disable_back = !self.finder.open && !self.workspace.ledger.open && self.page == Page::History
            && self.history_return_label().is_some() && self.tasks.busy();
        let browsing = !self.finder.open && !self.workspace.ledger.open;
        let wide = self.workspace.rail;
        let short = self.workspace.height < 520.;
        let pages = self.scene_pages();
        let width = self.workspace.header_width - self.workspace.inset() * 2.;
        let page_menu = !self.management_only && browsing && self.page != Page::Tools;
        let tabs = page_menu && !short && width >= if pages.len() > 5 { 840. } else { 700. };
        let search_label = width >= 890. && pages.len() <= 5 && !self.report_available();
        Some(div().flex_none().flex().items_center().gap_2().min_w_0().w_full().max_w(px(MAX_PAGE_WIDTH))
            .h(px(if wide { 76. } else if short { 40. } else { 52. }))
            .px(px(self.workspace.inset()))
            .when_some(show_back, |row, label| row.child(
                Button::new("workspace-back").ghost().compact().rounded_full().size(px(36.))
                    .disabled(disable_back).tooltip(format!("返回{label} · Alt + ←"))
                    .child(glyph("game-ui/back.svg", p.accent, 21.))
                    .on_click(cx.listener(|ui, _, window, cx| ui.workspace_back(window, cx))),
            ))
            .when(tabs, |row| row.child(div().flex().items_center().gap(px(3.))
                .children(pages.iter().enumerate().map(|(index, &page)| {
                    let selected = self.page == page;
                    Button::new(("scene-page", page as usize)).compact().ghost().border_0()
                        .h(px(40.)).px_3().rounded(px(6.)).bg(p.surface)
                        .when(index == 0, |b| b.rounded_l_full())
                        .when(index + 1 == pages.len(), |b| b.rounded_r_full())
                        .when(selected, |b| b.rounded_full().primary().bg(p.primary))
                        .child(div().text_sm().whitespace_nowrap()
                            .text_color(if selected { p.on_primary } else { p.text })
                            .when(selected, |tab| tab.font_weight(FontWeight::SEMIBOLD))
                            .child(page.title()))
                        .on_click(cx.listener(move |ui, _, _, cx| ui.navigate(page, cx)))
                }))))
            .when(page_menu && !tabs, |row| {
                let choices = pages.iter().copied().map(|page| (page, page.title().to_owned(), true)).collect();
                row.child(secondary_menu("select-scene-page", self.page.title(), choices, Some(self.page), cx,
                    |ui, page, _, cx| ui.navigate(page, cx)))
            })
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::BOLD).text_xl()
                .text_color(p.text).child(if self.management_only || !browsing { title } else { "" }))
            .when(wide && !self.finder.open, |row| row.child(self.search_button(search_label, cx)))
            .when(browsing, |row| row.child(
                Button::new("open-receipts").ghost().compact().rounded_full().h(px(40.))
                    .tooltip("操作记录与脱敏诊断 · Ctrl + J")
                    .child(glyph("game-ui/backup.svg", p.muted, 21.))
                    .when(!wide || width >= 952. && !self.report_available(), |b| b
                        .child(div().text_sm().text_color(p.muted).child("操作记录")))
                    .on_click(cx.listener(|ui, _, _, cx| ui.toggle_ledger(cx))),
            ))
            .when(browsing && self.report_available() && !self.showing_report(), |row| row.child(
                button("open-tool-result", "最近结果", false, true).small()
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.workspace.report = Some(ui.page);
                        cx.notify();
                    })),
            )))
    }

    pub(crate) fn workspace_scroll_key(&self) -> usize {
        if self.workspace.ledger.open { return 64 * self.page as usize + 62; }
        let tab = match self.page {
            Page::SaveLibrary => self.save_workspace_section(),
            Page::History => self.history_workspace_section(),
            Page::Official => self.official.workspace_section(),
            Page::Settings => self.settings_tab as usize,
            Page::Releases => self.resource_tab as usize,
            Page::Client => self.client_panel as usize,
            Page::Server => self.server_page.workspace_section(),
            Page::Solve => self.battle.tab as usize,
            Page::Replay => self.replay_import as usize,
            Page::Tools => self.finder.directory_key(),
            _ => 0,
        };
        64 * self.page as usize + if self.showing_report() { 63 } else { tab }
    }

    pub(crate) fn viewport_list_height(&self, overhead: f32) -> Pixels {
        px((self.workspace.height - overhead).clamp(130., 610.))
    }
}
