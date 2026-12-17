//! The shell owns only navigation and presentation. A shortcut always opens the
//! same page as its full route; never let it submit a job or change a save.
use gpui::{
    Context, Div, FontWeight, ParentElement, Pixels,
    Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Sizable,
    button::{Button, ButtonVariants},
};

use crate::{
    Desktop, Page,
    game_ui::glyph,
    window::{button, secondary_menu},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Bar {
    #[default]
    Wide,
    Condensed,
    Menu,
}

#[derive(Default)]
pub(crate) struct Workspace {
    trail: Vec<Page>,
    pub(crate) report: Option<Page>,
    pub(crate) bar: Bar,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl Workspace {
    pub(crate) fn enter(&mut self, from: Page, to: Page) {
        self.report = None;
        if from == to { return; }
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
        self.bar = if w < 736. { Bar::Menu } else if w < 1040. { Bar::Condensed } else { Bar::Wide };
        let cap: f32 = match page {
            Page::History | Page::SaveLibrary | Page::Launch | Page::Tools => 1096.,
            Page::Client | Page::Server | Page::Releases | Page::Backups => 888.,
            _ => 764.,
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
    pub(crate) fn sections(&self) -> [Page; 5] {
        if self.management_only {
            [Page::Releases, Page::Server, Page::SaveLibrary, Page::Backups, Page::Planner]
        } else {
            [Page::Tools, Page::Launch, Page::SaveLibrary, Page::History, Page::Official]
        }
    }

    fn choose_root(&mut self, page: Page, cx: &mut Context<Self>) {
        self.finder.close();
        self.workspace.report = None;
        if page == Page::SaveLibrary {
            self.open_save_section(crate::pages::saves::Section::Status, cx);
        } else {
            self.navigate(page, cx);
        }
        self.workspace.trail.clear();
        cx.notify();
    }

    pub(crate) fn active_section(&self) -> Page {
        if self.management_only || self.page == self.page.section() {
            return self.page;
        }
        self.workspace.trail.iter().rev().copied().find(|page| page.section() == *page)
            .unwrap_or_else(|| self.page.section())
    }

    fn navigation_tab(&self, page: Page, cx: &Context<Self>) -> Button {
        let p = self.appearance.palette();
        let selected = page == self.active_section() && !self.finder.open;
        let wide = self.workspace.bar == Bar::Wide;
        let ink = if selected { p.accent } else { p.text };
        Button::new(page.title()).ghost().compact().tooltip(page.title()).rounded_md()
            .h(px(34.)).px(px(if wide { 12. } else { 9. }))
            .when(selected, |b| b.bg(p.selected))
            .when(wide, |b| b.child(glyph(page.icon(), ink, 18.)))
            .child(div().whitespace_nowrap().text_sm()
                .text_color(ink)
                .when(selected, |t| t.font_weight(FontWeight::BOLD))
                .child(page.title()))
            .on_click(cx.listener(move |ui, _, _, cx| ui.choose_root(page, cx)))
    }

    fn light_switch(&self, cx: &Context<Self>) -> Button {
        use crate::appearance::Appearance;
        let p = self.appearance.palette();
        let light = self.appearance.is_light();
        Button::new("quick-appearance").ghost().compact()
            .tooltip(if light { "切换深色" } else { "切换浅色" })
            .child(glyph(if light { "game-ui/moon.svg" } else { "game-ui/sun.svg" }, p.muted, 19.))
            .on_click(cx.listener(|ui, _, window, cx| {
                let theme = if ui.appearance.is_light() { Appearance::DeepSea } else { Appearance::Daylight };
                ui.apply_appearance(theme, window, cx);
            }))
    }

    pub(crate) fn navigation(&self, cx: &Context<Self>) -> Div {
        let p = self.appearance.palette();
        let menu = self.workspace.bar == Bar::Menu;
        let wide = self.workspace.bar == Bar::Wide;
        let short = self.workspace.height < 510.;
        let entry = if self.management_only { Page::Releases } else { Page::Tools };
        let brand = if self.management_only { "本机管理" } else { "DTNext" };
        let body = div().flex().w_full().max_w(px(1320.)).min_w_0().items_center().gap_1()
            .px(px(if wide { 22. } else { 10. }))
            .child(Button::new("brand-home").ghost().compact().tooltip(entry.title())
                .child(div().size(px(27.)).rounded_md().bg(p.primary)
                    .flex().items_center().justify_center()
                    .child(glyph("game-ui/brand.svg", p.on_primary, 21.)))
                .when(wide || (menu && self.workspace.width >= 540.), |b| b
                    .child(div().text_base().font_weight(FontWeight::BOLD).text_color(p.text).child(brand)))
                .on_click(cx.listener(move |ui, _, _, cx| ui.choose_root(entry, cx))))
            .when(!menu, |bar| bar.child(div().mx_2().h(px(18.)).w(px(1.)).bg(p.border.opacity(0.45)))
                .children(self.sections().map(|page| self.navigation_tab(page, cx))))
            .when(menu, |bar| {
                let choices = self.sections().into_iter().map(|p| (p, p.title().to_owned(), true)).collect();
                let active = self.active_section();
                bar.child(secondary_menu("sections", format!("{} ▾", active.title()), choices, Some(active), cx,
                    |ui, page, _, cx| ui.choose_root(page, cx)))
            })
            .child(div().flex_1().min_w_0())
            .child(Button::new("find-command").ghost().compact()
                .tooltip("查找功能 · Ctrl + K")
                .child(glyph("icons/search.svg", p.muted, 18.))
                .when(wide || menu && self.workspace.width >= 510., |b| b
                    .child(div().text_sm().text_color(p.muted).child("查找"))
                    .child(div().rounded_sm().px_1().border_1().border_color(p.border.opacity(0.55))
                        .text_xs().text_color(p.muted).child("Ctrl K")))
                .on_click(cx.listener(|ui, _, window, cx| {
                    if ui.finder.open { ui.close_finder(window, cx); } else { ui.open_finder(window, cx); }
                })))
            .when(!self.management_only, |bar| bar.child(
                Button::new("open-settings").ghost().compact().tooltip("设置")
                    .when(self.active_section() == Page::Settings, |b| b.bg(p.selected))
                    .child(glyph("game-ui/settings.svg", p.text, 19.))
                    .when(wide, |b| b.child(div().text_sm().text_color(p.text).child("设置")))
                    .on_click(cx.listener(|ui, _, _, cx| ui.choose_root(Page::Settings, cx))),
            ))
            .child(self.light_switch(cx));
        div().flex().flex_none().justify_center().items_center().w_full()
            .h(px(if short { 44. } else { 56. })).bg(p.panel)
            .border_b_1().border_color(p.border.opacity(0.3)).child(body)
    }

    pub(crate) fn remember_result(&mut self) {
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
        if show_back.is_none() && self.page.section() == self.page && !self.report_available() {
            return None;
        }
        let title = if self.finder.open { "查找功能" } else if self.showing_report() { "最近结果" } else { self.page.title() };
        let disable_back = !self.finder.open && self.page == Page::History
            && self.history_return_label().is_some() && self.tasks.busy();
        Some(div().flex_none().flex().items_center().gap_2().min_w_0()
            .h(px(if self.workspace.height < 520. { 36. } else { 44. }))
            .px(px(self.workspace.inset()))
            .when_some(show_back, |row, label| row.child(
                button("workspace-back", label, false, !disable_back)
                    .ghost().compact().tooltip(format!("返回{label} · Alt + ←"))
                    .child(glyph("game-ui/back.svg", p.accent, 15.))
                    .on_click(cx.listener(|ui, _, window, cx| ui.workspace_back(window, cx))),
            ))
            .when(show_back.is_some(), |row| row.child(div().flex_none().w(px(1.)).h(px(14.)).bg(p.border)))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text).child(title))
            .when(!self.finder.open && self.report_available() && !self.showing_report(), |row| row.child(
                button("open-tool-result", "最近结果", false, true).small().outline()
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.workspace.report = Some(ui.page);
                        cx.notify();
                    })),
            )))
    }

    pub(crate) fn workspace_scroll_key(&self) -> usize {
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
