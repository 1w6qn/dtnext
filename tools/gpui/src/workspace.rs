//! The shell owns only navigation and presentation. A shortcut always opens the
//! same page as its full route; never let it submit a job or change a save.
mod receipts;
pub(crate) use receipts::feedback_build;
use gpui::{
    Context, Div, FontWeight, ParentElement, Pixels,
    Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
    scroll::ScrollableElement,
};

use crate::{
    Desktop, Page,
    game_ui::glyph,
    window::button,
};

const SIDEBAR_WIDTH: f32 = 194.;
const MAX_PAGE_WIDTH: f32 = 1176.;
pub(crate) const SHELL_WIDTH: f32 = MAX_PAGE_WIDTH + SIDEBAR_WIDTH;

struct Group {
    name: &'static str,
    pages: &'static [Page],
}

const MAIN: &[Group] = &[
    Group { name: "游戏", pages: &[Page::Launch, Page::History, Page::Story, Page::Server] },
    Group { name: "存档与账号", pages: &[Page::SaveLibrary, Page::Backups, Page::Official, Page::Friends] },
    Group { name: "规划与回放", pages: &[Page::Planner, Page::Solve, Page::Replay] },
];
const SETTINGS: &[Group] = &[
    Group { name: "常规", pages: &[Page::Install, Page::Connections, Page::Appearance] },
    Group { name: "本机管理", pages: &[Page::Client, Page::Releases, Page::Maintenance] },
];
const MANAGEMENT: &[Group] = &[
    Group { name: "本机管理", pages: &[Page::Releases, Page::Server] },
    Group { name: "存档与规划", pages: &[Page::SaveLibrary, Page::Backups, Page::Planner] },
];

impl Page {
    pub(crate) fn navigation_page(self) -> Self {
        if self == Self::Versions { Self::Maintenance } else { self }
    }

    pub(crate) fn in_settings(self) -> bool {
        SETTINGS.iter().any(|group| group.pages.contains(&self.navigation_page()))
    }
}

impl Desktop {
    fn directory(&self) -> impl Iterator<Item = &'static Group> {
        let (primary, settings): (&[Group], &[Group]) = if self.management_only {
            (MANAGEMENT, &[])
        } else {
            (MAIN, SETTINGS)
        };
        primary.iter().chain(settings)
    }

    pub(crate) fn group_name(&self, page: Page) -> &'static str {
        self.directory().find(|group| group.pages.contains(&page.navigation_page())).map_or("", |group| group.name)
    }

    pub(crate) fn navigation_order(&self, page: Page) -> usize {
        self.directory().flat_map(|group| group.pages).position(|&item| item == page.navigation_page()).unwrap_or(usize::MAX)
    }
}

#[derive(Default)]
pub(crate) struct Workspace {
    pub(crate) ledger: receipts::Ledger,
    trail: Vec<Page>,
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
        self.rail = w >= 948. && self.height >= 630.;
        let w = if self.rail { w - SIDEBAR_WIDTH } else { w };
        self.header_width = w.min(MAX_PAGE_WIDTH);
        let cap: f32 = match page {
            Page::History | Page::SaveLibrary | Page::Launch => MAX_PAGE_WIDTH,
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
            Self::Install => "game-ui/settings.svg",
            Self::Connections => "game-ui/server.svg",
            Self::Appearance => "game-ui/appearance.svg",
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
    pub(crate) fn page_available(&self, page: Page) -> bool {
        !self.management_only || MANAGEMENT.iter().any(|group| group.pages.contains(&page))
    }

    fn navigation_groups(&self) -> &'static [Group] {
        if self.management_only { MANAGEMENT }
        else if self.page.in_settings() { SETTINGS }
        else { MAIN }
    }

    fn exit_settings(&self) -> Page {
        self.workspace.trail.iter().rev().copied().find(|page| !page.in_settings()).unwrap_or(Page::Launch)
    }

    fn open_menu_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if page == Page::Server {
            self.open_server_overview(cx);
        } else {
            self.navigate(page, cx);
        }
    }

    fn sidebar_link(&self, page: Page, dense: bool, cx: &Context<Self>) -> Button {
        let p = self.appearance.palette();
        let selected = page == self.page.navigation_page() && !self.finder.open && !self.workspace.ledger.open;
        let ink = if selected { p.accent } else { p.text };
        Button::new(("destination", page as usize)).ghost().compact().rounded_full().border_0()
            .w_full().justify_start().h(px(if dense { 36. } else { 42. })).px_4()
            .when(selected, |b| b.bg(p.selected))
            .child(glyph(page.icon(), if selected { ink } else { p.muted }, 21.))
            .child(div().ml_1().text_sm().text_color(ink)
                .when(selected, |label| label.font_weight(FontWeight::BOLD))
                .child(page.title()))
            .on_click(cx.listener(move |ui, _, _, cx| ui.open_menu_page(page, cx)))
    }

    pub(crate) fn navigation(&self, cx: &Context<Self>) -> Div {
        let p = self.appearance.palette();
        let settings = !self.management_only && self.page.in_settings();
        let home = if self.management_only { Page::Releases } else { Page::Launch };
        let brand = if self.management_only { "本机管理" } else { "DTNext" };
        let title = if settings {
            Button::new("exit-settings").ghost().rounded_full().h(px(46.)).w_full().justify_start()
                .child(glyph("game-ui/back.svg", p.accent, 22.))
                .child(div().text_lg().font_weight(FontWeight::BOLD).text_color(p.text).child("设置"))
                .tooltip(format!("返回{}", self.exit_settings().title()))
                .on_click(cx.listener(|ui, _, _, cx| ui.navigate(ui.exit_settings(), cx)))
        } else {
            Button::new("brand-home").ghost().rounded_full().h(px(46.)).w_full().justify_start()
                .child(div().relative().size(px(36.)).flex().items_center().justify_center()
                    .child(glyph("game-ui/bloom.svg", p.primary, 36.).absolute())
                    .child(glyph("game-ui/brand.svg", p.on_primary, 24.)))
                .child(div().text_lg().font_weight(FontWeight::BOLD).text_color(p.text).child(brand))
                .on_click(cx.listener(move |ui, _, _, cx| ui.navigate(home, cx)))
        };
        let dense = self.workspace.height < 720.;
        div().flex().flex_none().flex_col().w(px(SIDEBAR_WIDTH)).px_3().py_3()
            .child(title)
            .child(div().flex_1().min_h_0()
                .child(div().flex().flex_col().gap(px(if dense { 8. } else { 16. })).pt_2()
                    .children(self.navigation_groups().iter().map(|group| {
                        div().flex_none().flex().flex_col().gap(px(2.))
                            .child(div().px_4().py_1().text_xs().font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.muted).child(group.name))
                            .children(group.pages.iter().map(|&page| self.sidebar_link(page, dense, cx)))
                    })))
                .overflow_y_scrollbar())
            .when(!self.management_only && !settings, |bar| bar.child(
                Button::new("nav-settings").ghost().rounded_full().w_full().justify_start().h(px(44.))
                    .child(glyph("game-ui/settings.svg", p.muted, 21.))
                    .child(div().ml_1().text_sm().text_color(p.text).child("设置"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Install, cx))),
            ))
    }

    fn navigation_menu(&self, cx: &Context<Self>) -> impl gpui::IntoElement {
        let owner = cx.weak_entity();
        let current = self.page.navigation_page();
        let groups = self.navigation_groups();
        let exit = (!self.management_only && current.in_settings()).then(|| self.exit_settings());
        let show_settings = !self.management_only && !current.in_settings();
        let menu_height = (self.workspace.height - 76.).clamp(180., 480.);
        Button::new("navigation-menu").compact().rounded_full().h(px(36.)).px_3()
            .label(current.title()).dropdown_caret(true)
            .dropdown_menu(move |mut menu, _, _| {
                let destination = |label: &'static str, page| {
                    let owner = owner.clone();
                    PopupMenuItem::new(label).checked(current == page).on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |ui, cx| {
                            if exit == Some(page) {
                                ui.navigate(page, cx);
                            } else {
                                ui.open_menu_page(page, cx);
                            }
                        });
                    })
                };
                if let Some(page) = exit {
                    menu = menu.item(destination("返回主菜单", page)).separator();
                }
                for group in groups {
                    menu = menu.label(group.name);
                    for &page in group.pages {
                        menu = menu.item(destination(page.title(), page));
                    }
                }
                if show_settings {
                    menu = menu.separator().item(destination("设置", Page::Install));
                }
                menu.scrollable(true).max_h(px(menu_height))
            })
    }

    fn light_switch(&self, cx: &Context<Self>) -> Button {
        use crate::appearance::Appearance;
        let light = self.appearance.is_light();
        Button::new("quick-appearance").ghost().compact().rounded_full().size(px(40.))
            .tooltip(if light { "切换深色" } else { "切换浅色" })
            .child(glyph(if light { "game-ui/moon.svg" } else { "game-ui/sun.svg" }, self.appearance.palette().muted, 21.))
            .on_click(cx.listener(|ui, _, window, cx| {
                let theme = if ui.appearance.is_light() { Appearance::DeepSea } else { Appearance::Daylight };
                ui.apply_appearance(theme, window, cx);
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
        if self.workspace.ledger.open { return Some(self.page.title()); }
        if self.showing_report() { return Some("操作"); }
        if self.reading_chapter() { return Some("剧情目录"); }
        if self.page == Page::History && let Some(label) = self.history_return_label() {
            return Some(label);
        }
        if self.page == Page::SaveLibrary && let Some(label) = self.save_return_label() {
            return Some(label);
        }
        if self.workspace.rail && !self.management_only && self.page.in_settings() {
            return None;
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
        } else if self.reading_chapter() {
            self.back_to_chapters(cx);
        } else if self.page == Page::History && self.history_return_label().is_some() {
            self.back_to_history(cx);
        } else if self.page == Page::SaveLibrary && self.save_return_label().is_some() {
            self.back_to_save(cx);
        } else if let Some(target) = self.workspace.trail.last().copied() {
            self.navigate(target, cx);
        }
    }

    pub(crate) fn workspace_header(&self, cx: &Context<Self>) -> Div {
        let p = self.appearance.palette();
        let show_back = self.return_label();
        let title = if self.finder.open { "查找功能" } else if self.workspace.ledger.open { "操作记录" } else if self.showing_report() { "最近结果" } else { self.page.title() };
        let disable_back = !self.finder.open && !self.workspace.ledger.open && self.page == Page::History
            && self.history_return_label().is_some() && self.tasks.busy();
        let browsing = !self.finder.open && !self.workspace.ledger.open;
        let wide = self.workspace.rail;
        let width = self.workspace.header_width - self.workspace.inset() * 2.;
        let current = self.page;
        let recent = self.tasks.origin.filter(|&page| current == Page::Launch && self.page_available(page)
            && matches!(page, Page::Solve | Page::Replay | Page::Planner) && !self.tasks.busy()
            && self.tasks.results.get(&page).is_some_and(|result| result.visual.is_some()));
        let result = if self.report_available() && !self.showing_report() { Some(current) } else { recent };
        let show_text = width >= 710. && result.is_none();
        div().flex_none().flex().items_center().gap_2().min_w_0().w_full().max_w(px(MAX_PAGE_WIDTH))
            .h(px(if wide { 68. } else if self.workspace.height < 520. { 46. } else { 56. }))
            .px(px(self.workspace.inset()))
            .when(!wide && browsing, |row| row.child(self.navigation_menu(cx)))
            .when_some(show_back, |row, label| row.child(
                Button::new("workspace-back").ghost().compact().rounded_full().h(px(36.))
                    .disabled(disable_back).tooltip(format!("返回{label} · Alt + ←"))
                    .child(glyph("game-ui/back.svg", p.accent, 21.))
                    .when(wide && browsing, |b| b.child(div().text_sm().text_color(p.muted).child(label)))
                    .on_click(cx.listener(|ui, _, window, cx| ui.workspace_back(window, cx))),
            ))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::BOLD).text_xl()
                .text_color(p.text).child(if !browsing || self.showing_report() { title } else { "" }))
            .when(browsing, |row| row
                .when_some(result, |row, page| row.child(
                    button("open-tool-result", if page == current || !wide { "最近结果".into() }
                        else { format!("{}结果", page.title()) }, false, true).small()
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if ui.page != page { ui.navigate(page, cx); }
                            if ui.report_available() { ui.workspace.report = Some(page); }
                            cx.notify();
                        }))))
                .child(self.search_button(show_text, cx))
                .child(Button::new("open-receipts").ghost().compact().rounded_full().h(px(40.))
                    .tooltip("操作记录与脱敏诊断 · Ctrl + J")
                    .child(glyph("game-ui/backup.svg", p.muted, 21.))
                    .when(show_text, |b| b.child(div().text_sm().text_color(p.muted).child("操作记录")))
                    .on_click(cx.listener(|ui, _, _, cx| ui.toggle_ledger(cx)))))
            .child(self.light_switch(cx))
    }

    pub(crate) fn workspace_scroll_key(&self) -> usize {
        if self.workspace.ledger.open { return 64 * self.page as usize + 62; }
        let tab = match self.page {
            Page::SaveLibrary => self.save_workspace_section(),
            Page::History => self.history_workspace_section(),
            Page::Story => usize::from(self.reading_chapter()),
            Page::Official => self.official.workspace_section(),
            Page::Releases => self.resource_tab as usize,
            Page::Client => self.client_panel as usize,
            Page::Server => self.server_page.workspace_section(),
            Page::Solve => self.battle.tab as usize,
            Page::Replay => self.replay_import as usize,
            _ => 0,
        };
        64 * self.page as usize + if self.showing_report() { 63 } else { tab }
    }

    pub(crate) fn viewport_list_height(&self, overhead: f32) -> Pixels {
        px((self.workspace.height - overhead).clamp(130., 610.))
    }
}
