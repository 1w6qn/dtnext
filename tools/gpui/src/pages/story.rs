use std::path::PathBuf;

use anyhow::{Context as _, Result, ensure};
use gpui::{
    Context, Div, Entity, FontWeight, InteractiveElement, ParentElement, ScrollHandle,
    StatefulInteractiveElement, Styled, Window, div, point, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement,
};
use serde::Deserialize;

use crate::{
    Desktop, Page, backend, game_ui::glyph, input,
    window::{button, card},
};

#[derive(Clone, Deserialize)]
struct StoryEntry {
    id: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    bundle: String,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    stories: Vec<StoryEntry>,
    missing_bundles: usize,
    unreadable_bundles: usize,
    source_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Transcript {
    id: String,
    title: String,
    sha256: String,
    source_id: String,
    text: String,
}

pub(crate) struct Stories {
    query: Entity<InputState>,
    activity: Option<(String, String)>,
    root: Option<PathBuf>,
    entries: Vec<StoryEntry>,
    source_id: String,
    notice: Option<String>,
    loaded: bool,
    page: usize,
    chapter: Option<Transcript>,
    chapter_page: usize,
    catalog_scroll: ScrollHandle,
    chapter_scroll: ScrollHandle,
    busy: bool,
    error: Option<String>,
}

impl Stories {
    fn set_page(&mut self, page: usize) {
        self.page = page;
        self.catalog_scroll.set_offset(point(px(0.), px(0.)));
    }

    fn set_chapter_page(&mut self, page: usize) {
        self.chapter_page = page;
        self.chapter_scroll.set_offset(point(px(0.), px(0.)));
    }
    pub(crate) fn keep_installation(&mut self, installed: Option<&str>) {
        if self.root.as_deref().is_some_and(|root| {
            installed.is_none_or(|path| !crate::path_text(root).eq_ignore_ascii_case(path))
        }) || installed.is_none() {
            self.root = None;
            self.loaded = false;
            self.entries.clear();
            self.source_id.clear();
            self.notice = None;
            self.chapter = None;
            self.error = None;
        }
    }

    pub(crate) fn new(window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let query = input(window, cx, "搜索章节、关卡、篇名或 ID", String::new());
        cx.subscribe(&query, |ui, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                ui.stories.set_page(0);
                cx.notify();
            }
        })
        .detach();
        Self {
            query,
            activity: None,
            root: None,
            entries: Vec::new(),
            source_id: String::new(),
            notice: None,
            loaded: false,
            page: 0,
            chapter: None,
            chapter_page: 0,
            catalog_scroll: ScrollHandle::new(),
            chapter_scroll: ScrollHandle::new(),
            busy: false,
            error: None,
        }
    }
}

enum Reply {
    Catalog(Catalog),
    Transcript(Transcript),
}

impl Desktop {
    pub(crate) fn story_busy(&self) -> bool {
        self.stories.busy
    }

    pub(crate) fn open_activity_story(&mut self, id: &str, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.stories.busy { return; }
        self.stories.activity = Some((id.to_owned(), title.to_owned()));
        self.stories.query.update(cx, |input, cx| input.set_value(title.to_owned(), window, cx));
        self.stories.chapter = None;
        self.stories.set_page(0);
        self.stories.error = None;
        self.navigate(Page::Story, cx);
    }

    pub(crate) fn ensure_story_catalog(&mut self, cx: &mut Context<Self>) {
        if !self.stories.loaded && !self.stories.busy && self.game_directory(cx).is_some() {
            self.story_request(None, cx);
        }
    }

    pub(crate) fn reading_chapter(&self) -> bool {
        self.page == Page::Story && self.stories.chapter.is_some()
    }

    pub(crate) fn back_to_chapters(&mut self, cx: &mut Context<Self>) {
        self.stories.chapter = None;
        cx.notify();
    }

    fn story_request(&mut self, entry: Option<StoryEntry>, cx: &mut Context<Self>) {
        if self.stories.busy {
            return;
        }
        let result = (|| -> Result<_> {
            let root = self.require_game_directory(cx)?;
            if entry.is_some() {
                ensure!(self.stories.root.as_ref() == Some(&root), "游戏目录已切换，请重新读取剧情目录。");
            }
            let mut cmd =
                backend::tool_command(&self.repo, "data-package", &["tmp", "gpui-build"])?;
            cmd.args([
                "story",
                if entry.is_some() { "read" } else { "list" },
                "--game-dir",
            ])
            .arg(&root);
            if let Some(entry) = &entry {
                cmd.args(["--id", &entry.id, "--sha256", &entry.sha256, "--source-id", &self.stories.source_id]);
                if !entry.bundle.is_empty() {
                    cmd.args(["--bundle", &entry.bundle]);
                }
            }
            Ok((root, cmd))
        })();
        let (root, mut command) = match result {
            Ok(value) => value,
            Err(error) => {
                self.stories.error = Some(format!("{error:#}"));
                cx.notify();
                return;
            }
        };
        if entry.is_none() {
            self.stories.keep_installation(None);
        }
        let source_id = self.stories.source_id.clone();
        self.stories.busy = true;
        self.stories.error = None;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let result = command.output().context("无法启动剧情读取工具")?;
            if !result.status.success() {
                let hint = String::from_utf8_lossy(&result.stderr)
                    .chars()
                    .take(400)
                    .collect::<String>();
                anyhow::bail!("无法读取游戏剧情：{}", hint.trim());
            }
            ensure!(result.stdout.len() <= 24 * 1024 * 1024, "剧情读取结果过大");
            if let Some(selected) = entry {
                let mut chapter: Transcript = dtnext_json::from_slice(&result.stdout)?;
                ensure!(chapter.id == selected.id && chapter.sha256 == selected.sha256
                    && chapter.source_id == source_id, "游戏资源已变化，请刷新剧情目录后重新选择。");
                ensure!(!chapter.text.trim().is_empty(), "此脚本没有可显示的对白或旁白，请选择其他篇目。");
                chapter.title = selected.title;
                Ok(Reply::Transcript(chapter))
            } else {
                let catalog = dtnext_json::from_slice(&result.stdout)
                    .context("剧情目录格式不匹配，请在「项目维护」更新剧情工具。")?;
                Ok(Reply::Catalog(catalog))
            }
        });
        cx.spawn(async move |weak, cx| {
            let result: Result<Reply> = task.await;
            let _ = weak.update(cx, |ui, cx| {
                ui.stories.busy = false;
                if !ui.game_directory(cx).is_some_and(|path| crate::path_text(&root).eq_ignore_ascii_case(&path)) {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(Reply::Catalog(catalog)) => {
                        ui.stories.root = Some(root);
                        ui.stories.notice = (catalog.missing_bundles + catalog.unreadable_bundles > 0).then(|| format!(
                            "本机资源包缺少 {} 个，无法读取 {} 个。目录可能不完整，请更新游戏资源后刷新。",
                            catalog.missing_bundles, catalog.unreadable_bundles));
                        ui.stories.source_id = catalog.source_id;
                        ui.stories.entries = catalog.stories;
                        ui.stories.loaded = true;
                        ui.stories.set_page(0);
                        ui.stories.chapter = None;
                    }
                    Ok(Reply::Transcript(chapter)) => {
                        if ui.stories.source_id != chapter.source_id || ui.stories.root.as_ref() != Some(&root) {
                            cx.notify();
                            return;
                        }
                        ui.stories.chapter = Some(chapter);
                        ui.stories.set_chapter_page(0);
                    }
                    Err(error) => ui.stories.error = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn render_story(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.stories;
        let p = self.appearance.palette();
        let status = div().flex().flex_col().gap_2()
            .when(state.busy, |line| line.child(div().text_sm().text_color(p.muted).child("正在读取本机剧情…")))
            .when_some(state.error.as_ref(), |line, err| line.child(div().text_sm().text_color(p.warning).child(err.clone())));
        if let Some(chapter) = &state.chapter {
            const LINES: usize = 80;
            let pages = chapter.text.lines().count().div_ceil(LINES).max(1);
            let page = state.chapter_page.min(pages - 1);
            let lines = div().w_full().min_w_0().flex_none().flex().flex_col().gap_3().p_5().rounded(px(20.)).bg(p.panel)
                .text_base().line_height(px(28.)).children(
                chapter.text.lines().skip(page * LINES).take(LINES).map(|line| div().child(line.to_owned())));
            let footer = div().flex().flex_wrap().items_center().gap_2()
                .child(div().flex_1().text_sm().text_color(p.muted).child(format!("第 {} / {pages} 页", page + 1)))
                .child(button("story-lines-prev", "上一页", false, page > 0).on_click(
                    cx.listener(move |ui, _, _, cx| { ui.stories.set_chapter_page(page.saturating_sub(1)); cx.notify(); })))
                .child(button("story-lines-next", "下一页", false, page + 1 < pages).on_click(
                    cx.listener(move |ui, _, _, cx| { ui.stories.set_chapter_page(page + 1); cx.notify(); })));
            let title = if chapter.title.is_empty() { &chapter.id } else { &chapter.title };
            return div().flex().flex_col().w_full().min_w_0().gap_3()
                .child(div().w_full().text_xl().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                .child(div().relative().w_full().min_w_0().child(
                    div().id(("story-chapter", page)).w_full().max_h(self.viewport_list_height(212.))
                        .overflow_y_scroll().track_scroll(&state.chapter_scroll).child(lines))
                    .vertical_scrollbar(&state.chapter_scroll))
                .when(pages > 1, |panel| panel.child(footer));
        }
        let has_status = state.busy || state.error.is_some();
        let installed = self.game_directory(cx).is_some();
        let scan = button("story-scan", if state.loaded { "刷新目录" } else { "读取剧情目录" },
            !state.loaded, !state.busy && installed)
            .on_click(cx.listener(|ui, _, _, cx| ui.story_request(None, cx)));
        if !state.loaded {
            return card(cx, "本机剧情", "从游戏目录读取，无需登录，不修改游戏。")
                .when(has_status, |panel| panel.child(status))
                .when(installed && !state.busy, |panel| panel.child(div().flex().child(scan)))
                .child(self.render_game_source(cx));
        }
        let query = state.query.read(cx).value().trim().to_lowercase();
        let activity = state.activity.as_ref().filter(|(_, name)| name.trim().to_lowercase() == query);
        let matches: Vec<_> = state.entries.iter().filter(|e| {
            // Titles are populated from the installed release's story_review_table.
            // Match a complete chapter label or a complete ID segment, never an
            // assumed relationship between a rerun and its original edition.
            if let Some((id, name)) = activity {
                return e.title.split(" · ").next().is_some_and(|chapter| chapter.trim() == name.trim())
                    || e.id.split(['/', '_', '-', '.']).any(|part| part.eq_ignore_ascii_case(id));
            }
            e.id.to_lowercase().contains(&query) || e.title.to_lowercase().contains(&query)
                || e.category.to_lowercase().contains(&query)
        }).collect();
        const PAGE: usize = 24;
        let pages = matches.len().div_ceil(PAGE).max(1);
        let page = state.page.min(pages - 1);
        let count = if pages > 1 { format!("{} 篇 · 第 {} / {pages} 页", matches.len(), page + 1) }
            else { format!("{} 篇", matches.len()) };
        let list = div().flex().flex_col().gap_1()
            .children(matches.is_empty().then(|| div().text_sm().child(if state.entries.is_empty() {
                "本机未找到可读取的剧情，请检查游戏安装或更新资源后刷新。"
            } else if activity.is_some() {
                "本机没有能按章节名或活动编号确认的篇目。可改用关键词查找，无需启动玩法。"
            } else { "没有匹配的剧情，请更换关键词。" })))
            .children(matches.into_iter().skip(page * PAGE).take(PAGE).enumerate().map(|(index, entry)| {
                let item = entry.clone();
                let title = if item.title.is_empty() { item.id.clone() } else { item.title.clone() };
                let tooltip = if title == item.id { title.clone() } else { format!("{title} · {}", item.id) };
                let label = activity.and_then(|(_, name)| title.strip_prefix(name.as_str()))
                    .and_then(|tail| tail.strip_prefix(" · ")).unwrap_or(&title).to_owned();
                Button::new(("story-entry", index)).ghost().tooltip(tooltip)
                    .h(px(48.)).w_full().min_w_0().px_4().rounded(px(12.)).bg(p.panel)
                    .child(glyph(Page::Story.icon(), p.accent, 21.))
                    .child(div().min_w_0().truncate().text_color(p.text).child(label))
                    .justify_start().disabled(state.busy).on_click(cx.listener(move |ui, _, _, cx| {
                        ui.story_request(Some(item.clone()), cx)
                    }))
            }));
        div().w_full().min_w_0().flex().flex_col().gap_3()
            .when(has_status, |panel| panel.child(status))
            .when_some(state.notice.as_ref(), |panel, msg| panel.child(div().text_sm().text_color(p.warning).child(msg.clone())))
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().flex_1().min_w(px(150.)).child(Input::new(&state.query).w_full()
                    .rounded_full().cleanable(true).h(px(44.)).px_4().prefix(glyph("icons/search.svg", p.accent, 20.))))
                .child(scan))
            .child(div().relative().w_full().min_w_0().child(
                div().id(("story-results", page)).w_full().max_h(self.viewport_list_height(210.))
                    .overflow_y_scroll().track_scroll(&state.catalog_scroll).child(list.flex_none().w_full()))
                .vertical_scrollbar(&state.catalog_scroll))
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().flex_grow().text_sm().text_color(p.muted).child(count))
                .when(state.entries.is_empty() || state.notice.is_some(), |bar| bar.child(
                    button("story-source", "游戏安装", false, true).ghost()
                        .on_click(cx.listener(|ui, _, _, cx| ui.open_game_settings(cx)))))
                .when(pages > 1, |bar| bar
                .child(button("story-prev", "上一页", false, page > 0).on_click(
                    cx.listener(move |ui, _, _, cx| { ui.stories.set_page(page.saturating_sub(1)); cx.notify(); })))
                .child(button("story-next", "下一页", false, page + 1 < pages).on_click(
                    cx.listener(move |ui, _, _, cx| { ui.stories.set_page(page + 1); cx.notify(); })))))
    }
}
