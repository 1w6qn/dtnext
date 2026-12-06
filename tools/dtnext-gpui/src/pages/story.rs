use std::path::PathBuf;

use anyhow::{Context as _, Result, ensure};
use gpui::{Context, Div, Entity, ParentElement, Styled, Window, div};
use gpui_component::{
    Disableable,
    button::Button,
    input::{Input, InputEvent, InputState},
};
use serde::Deserialize;

use crate::{
    Desktop, backend, input,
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
}

#[derive(Deserialize)]
struct Catalog {
    stories: Vec<StoryEntry>,
}

#[derive(Deserialize)]
struct Transcript {
    id: String,
    text: String,
}

pub(crate) struct Stories {
    query: Entity<InputState>,
    root: Option<PathBuf>,
    entries: Vec<StoryEntry>,
    loaded: bool,
    page: usize,
    chapter: Option<Transcript>,
    chapter_page: usize,
    busy: bool,
    error: Option<String>,
}

impl Stories {
    pub(crate) fn keep_installation(&mut self, installed: Option<&str>) {
        if self.root.as_deref().is_some_and(|root| {
            installed.is_none_or(|path| !crate::path_text(root).eq_ignore_ascii_case(path))
        }) || installed.is_none() {
            self.root = None;
            self.loaded = false;
            self.entries.clear();
            self.chapter = None;
            self.error = None;
        }
    }

    pub(crate) fn new(window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let query = input(window, cx, "搜索剧情名称或 ID", String::new());
        cx.subscribe(&query, |ui, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                ui.stories.page = 0;
                cx.notify();
            }
        })
        .detach();
        Self {
            query,
            root: None,
            entries: Vec::new(),
            loaded: false,
            page: 0,
            chapter: None,
            chapter_page: 0,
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
                cmd.args(["--id", &entry.id]);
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
            if entry.is_some() {
                Ok(Reply::Transcript(serde_json::from_slice(&result.stdout)?))
            } else {
                Ok(Reply::Catalog(serde_json::from_slice(&result.stdout)?))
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
                        ui.stories.entries = catalog.stories;
                        ui.stories.loaded = true;
                        ui.stories.page = 0;
                        ui.stories.chapter = None;
                    }
                    Ok(Reply::Transcript(chapter)) => {
                        ui.stories.chapter = Some(chapter);
                        ui.stories.chapter_page = 0;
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
        let mut view = card(
            cx,
            "剧情阅读",
            "只读取已安装的游戏资源，不登录，也不修改游戏。",
        );
        if state.busy {
            view = view.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("正在读取本机剧情…"),
            );
        }
        if let Some(error) = &state.error {
            view = view.child(div().text_sm().text_color(p.warning).child(error.clone()));
        }
        if let Some(chapter) = &state.chapter {
            const LINES: usize = 80;
            let page_count = chapter.text.lines().count().div_ceil(LINES).max(1);
            let page = state.chapter_page.min(page_count - 1);
            return view
                .child(
                    button("story-back", "返回剧情目录", false, true).on_click(cx.listener(
                        |ui, _, _, cx| {
                            ui.stories.chapter = None;
                            cx.notify();
                        },
                    )),
                )
                .child(div().text_lg().child(chapter.id.clone()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            button("story-lines-prev", "上一页", false, page > 0).on_click(
                                cx.listener(move |ui, _, _, cx| {
                                    ui.stories.chapter_page = page.saturating_sub(1);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(div().child(format!("{} / {page_count}", page + 1)))
                        .child(
                            button("story-lines-next", "下一页", false, page + 1 < page_count)
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.stories.chapter_page = (page + 1).min(page_count - 1);
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div().flex().flex_col().gap_2().children(
                        chapter
                            .text
                            .lines()
                            .skip(page * LINES)
                            .take(LINES)
                            .map(|line| div().child(line.to_owned())),
                    ),
                );
        }
        view = view
            .child(self.render_game_source(cx))
            .child(
                button(
                    "story-scan",
                    if state.loaded {
                        "刷新剧情目录"
                    } else {
                        "读取剧情目录"
                    },
                    true,
                    !state.busy && self.game_directory(cx).is_some(),
                )
                .on_click(cx.listener(|ui, _, _, cx| ui.story_request(None, cx))),
            );
        if !state.loaded {
            return view;
        }
        let query = state.query.read(cx).value().to_lowercase();
        let matches: Vec<_> = state
            .entries
            .iter()
            .filter(|e| {
                e.id.to_lowercase().contains(&query)
                    || e.title.to_lowercase().contains(&query)
                    || e.category.to_lowercase().contains(&query)
            })
            .collect();
        const PAGE: usize = 24;
        let pages = matches.len().div_ceil(PAGE).max(1);
        let page = state.page.min(pages - 1);
        view.child(Input::new(&state.query))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(format!(
                        "{} 篇 · {} / {pages}",
                        matches.len(),
                        page + 1
                    )))
                    .child(
                        button("story-prev", "上一页", false, page > 0).on_click(cx.listener(
                            move |ui, _, _, cx| {
                                ui.stories.page = page.saturating_sub(1);
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button("story-next", "下一页", false, page + 1 < pages).on_click(
                            cx.listener(move |ui, _, _, cx| {
                                ui.stories.page = (page + 1).min(pages - 1);
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .children((matches.is_empty()).then(|| div().text_sm().child("没有匹配的剧情。")))
            .children(
                matches
                    .into_iter()
                    .skip(page * PAGE)
                    .take(PAGE)
                    .enumerate()
                    .map(|(index, entry)| {
                        let item = entry.clone();
                        let title = if item.title.is_empty() {
                            item.id.clone()
                        } else {
                            item.title.clone()
                        };
                        Button::new(("story-entry", index))
                            .label(title)
                            .disabled(state.busy)
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.story_request(Some(item.clone()), cx)
                            }))
                    }),
            )
    }
}
