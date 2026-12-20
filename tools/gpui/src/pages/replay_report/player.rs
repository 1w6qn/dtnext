use super::{
    events::{Events, Kind, clock},
    recording::Recording,
};
use crate::{
    Desktop, Field, Page, backend,
    pages::battle_plan,
    window::{button, card, secondary_menu},
};
use anyhow::{Result, ensure};
use gpui::{
    Context, Div, InteractiveElement, ParentElement, RenderImage, StatefulInteractiveElement,
    Styled, StyledImage, div, px,
};
use gpui_component::Sizable;
use serde_json::Value;
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Player {
    epoch: u64,
    session: u64,
    events: Option<Arc<Events>>,
    video: Option<Arc<Recording>>,
    image: Option<Arc<RenderImage>>,
    frame: Option<usize>,
    decoding: bool,
    exporting: bool,
    pub(in crate::pages) choosing_file: bool,
    clipping: bool,
    event_size: u64,
    playing: bool,
    cursor: u64,
    duration: u64,
    item: Option<usize>,
    first: usize,
    last: usize,
    notice: Option<String>,
    exported: Option<PathBuf>,
}

impl battle_plan::Ui {
    pub(crate) fn open_journal(&mut self, v: Option<&Value>) {
        let events = v.and_then(Events::parse);
        let duration = events.as_ref().map_or(0, |e| e.duration_ms);
        let cursor = events
            .as_ref()
            .and_then(|e| e.events.first())
            .map_or(0, |item| item.time_ms);
        let item = events.as_ref().filter(|e| !e.events.is_empty()).map(|_| 0);
        let event_size = events
            .as_ref()
            .and_then(|e| serde_json::to_vec(e).ok())
            .map_or(0, |b| b.len() as u64);
        self.player = Player {
            event_size,
            epoch: self.player.epoch.wrapping_add(1),
            duration,
            cursor,
            item,
            events: events.map(Arc::new),
            ..Default::default()
        };
    }
    pub(crate) fn has_journal(&self) -> bool {
        self.player.events.is_some() || self.player.video.is_some()
    }
}

impl Player {
    fn pause(&mut self) {
        self.playing = false;
        self.session = self.session.wrapping_add(1);
    }
    fn position(&mut self, time: u64) {
        self.cursor = time.min(self.duration);
        self.item = self.events.as_ref().and_then(|events| {
            events
                .events
                .partition_point(|e| e.time_ms <= self.cursor)
                .checked_sub(1)
        });
    }
    fn jump(&self, kind: Kind) -> Option<usize> {
        let events = &self.events.as_ref()?.events;
        let after = self.item.map_or(0, |i| i + 1);
        (after..events.len())
            .chain(0..after)
            .find(|i| events[*i].kind == kind)
    }
}

fn size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / 1048576.)
    } else {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    }
}

enum Export {
    Events(Arc<Events>),
    Video {
        video: Arc<Recording>,
        first: usize,
        last: usize,
        clip: bool,
    },
}
impl Export {
    fn write(self, repo: &Path) -> Result<PathBuf> {
        let dir = backend::report_dir(repo, "replay-export")?;
        let path = dir.join(match self {
            Self::Events(_) => "events.json",
            Self::Video { clip: true, .. } => "clip.avi",
            Self::Video { .. } => "recording.avi",
        });
        let temp = dir.join("writing.partial");
        let file = File::create_new(&temp)?;
        let result = (|| -> Result<()> {
            match self {
                Self::Events(events) => {
                    let mut f = std::io::BufWriter::new(file);
                    serde_json::to_writer(&mut f, events.as_ref())?;
                    f.flush()?;
                    f.get_ref().sync_all()?;
                }
                Self::Video {
                    video, first, last, ..
                } => video.export(file, first, last)?,
            }
            ensure!(!path.exists(), "导出目标已存在");
            std::fs::rename(&temp, &path)?;
            Ok(())
        })();
        if let Err(error) = result {
            let _ = std::fs::remove_file(&temp);
            return Err(error);
        }
        Ok(path)
    }
}

impl Desktop {
    pub(crate) fn open_recorded_video(&mut self, cx: &mut Context<Self>) -> bool {
        let source = self.value(Field::Replay, cx);
        if !source.trim().to_ascii_lowercase().ends_with(".avi") {
            return false;
        }
        self.workspace.report = None;
        self.tasks.results.remove(&Page::Replay);
        self.battle.open_journal(None);
        let p = &mut self.battle.player;
        p.notice = Some("正在读取录屏索引…".into());
        let epoch = p.epoch;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |weak, cx| {
            let out = executor
                .spawn(
                    async move { backend::local(&source).and_then(|path| Recording::open(&path)) },
                )
                .await;
            let _ = weak.update(cx, |ui, cx| {
                let state = &mut ui.battle.player;
                if state.epoch != epoch {
                    return;
                }
                match out {
                    Ok(video) => {
                        state.duration = Recording::time(video.count()).saturating_sub(1);
                        state.last = video.count() - 1;
                        state.video = Some(Arc::new(video));
                        state.notice = None;
                        ui.request_picture(cx);
                    }
                    Err(e) => state.notice = Some(format!("无法打开录屏：{e:#}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    fn request_picture(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.battle.player;
        let Some(video) = state.video.clone() else {
            return;
        };
        let n = video.frame(state.cursor);
        if state.decoding || state.frame == Some(n) {
            return;
        }
        state.decoding = true;
        let epoch = state.epoch;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |weak, cx| {
            let image = executor.spawn(async move { video.image(n) }).await;
            let _ = weak.update(cx, |ui, cx| {
                let p = &mut ui.battle.player;
                if p.epoch != epoch {
                    return;
                }
                p.decoding = false;
                match image {
                    Ok(img) => {
                        p.image = Some(Arc::new(RenderImage::new(smallvec::smallvec![img])));
                        p.frame = Some(n);
                        ui.request_picture(cx);
                    }
                    Err(e) => {
                        p.pause();
                        p.image = None;
                        p.frame = None;
                        p.notice = Some(format!("第 {} 帧无法解码：{e:#}", n + 1));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn seek_player(&mut self, ms: u64, index: Option<usize>, cx: &mut Context<Self>) {
        let p = &mut self.battle.player;
        p.pause();
        p.position(ms);
        if let Some(i) = index
            && let Some(item) = p.events.as_ref().and_then(|e| e.events.get(i))
        {
            p.cursor = item.time_ms;
            p.item = Some(i);
        }
        self.request_picture(cx);
        cx.notify();
    }

    fn toggle_player(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.battle.player;
        if p.playing {
            p.pause();
            cx.notify();
            return;
        }
        if p.cursor >= p.duration {
            p.position(0);
        }
        p.session = p.session.wrapping_add(1);
        p.playing = true;
        let (epoch, session, start, base) = (p.epoch, p.session, Instant::now(), p.cursor);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |weak, cx| {
            loop {
                executor.timer(Duration::from_millis(40)).await;
                if !matches!(
                    weak.update(cx, |ui, cx| {
                        let p = &mut ui.battle.player;
                        if p.epoch != epoch || p.session != session || !p.playing {
                            return false;
                        }
                        if ui.page != Page::Replay
                            || ui.replay_import
                            || ui.workspace.report.is_some()
                        {
                            p.pause();
                            cx.notify();
                            return false;
                        }
                        let now = base.saturating_add(start.elapsed().as_millis() as u64);
                        p.position(now);
                        p.playing = now < p.duration;
                        let keep = p.playing;
                        ui.request_picture(cx);
                        cx.notify();
                        keep
                    }),
                    Ok(true)
                ) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn export_replay(&mut self, clip: bool, cx: &mut Context<Self>) {
        let p = &mut self.battle.player;
        if p.exporting {
            return;
        }
        let export = if let Some(video) = &p.video {
            let (first, last) = if clip {
                (p.first, p.last)
            } else {
                (0, video.count() - 1)
            };
            Export::Video {
                video: video.clone(),
                first,
                last,
                clip,
            }
        } else if let Some(events) = &p.events {
            Export::Events(events.clone())
        } else {
            return;
        };
        let title=match &export {
            Export::Events(_) => "导出事件记录",
            Export::Video {clip:true,..} => "导出录像片段",
            Export::Video {clip:false,..} => "导出整局录像",
        };
        p.exporting = true;
        p.notice = Some("正在导出副本，原文件只读…".into());
        p.exported = None;
        let epoch = p.epoch;
        let repo = self.repo.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |weak, cx| {
            let result = executor.spawn(async move { export.write(&repo) }).await;
            let _ = weak.update(cx, |ui, cx| {
                ui.workspace.ledger.record_export(title,&result);
                cx.notify();
                let p = &mut ui.battle.player;
                if p.epoch != epoch {
                    return;
                }
                p.exporting = false;
                match result {
                    Ok(path) => {
                        p.notice = Some("副本已导出。".into());
                        p.exported = Some(path);
                    }
                    Err(error) => p.notice = Some(format!("未导出，原录像未改动：{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn event_player(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.battle.player;
        if self.replay_import || (!self.battle.has_journal() && p.notice.is_none()) {
            return div();
        }
        let colors = self.appearance.palette();
        let mut pane = if let Some(video) = &p.video {
            let mut body = card(
                cx,
                "录屏播放器",
                format!(
                    "AVI · {}×{} · 15 帧/秒 · 无声",
                    video.width, video.height
                ),
            );
            if let Some(image) = &p.image {
                let src: gpui::ImageSource = image.clone().into();
                body = body.child(
                    gpui::img(src)
                        .w_full()
                        .h(px(228.))
                        .object_fit(gpui::ObjectFit::Contain),
                );
            }
            body
        } else if let Some(log) = &p.events {
            let mut body = card(
                cx,
                format!("{} · 事件回放", log.stage),
                if log.omitted == 0 {
                    format!("{} 条事件", log.events.len())
                } else {
                    format!("{} 条事件 · {} 条时间无效或超限", log.events.len(), log.omitted)
                },
            );
            if let Some(i) = p.item {
                let start = i.saturating_sub(1);
                for (n, ev) in log.events.iter().enumerate().skip(start).take(3) {
                    body = body.child(
                        div()
                            .text_sm()
                            .text_color(if n == i { colors.accent } else { colors.muted })
                            .child(ev.caption()),
                    );
                }
            } else {
                body = body.child(div().text_sm().text_color(colors.muted).child(
                    if log.events.is_empty() {
                        "没有带有效时间的事件，可在报告中查看原始记录。"
                    } else {
                        "已定位到首个事件之前。"
                    },
                ));
            }
            body
        } else {
            div().flex().flex_col()
        };
        if self.battle.has_journal() {
            let mut track = div().flex().w_full().gap_1().items_center();
            for n in 0..32usize {
                let time = p.duration * n as u64 / 31;
                let filled = time <= p.cursor;
                let marked = p.events.as_ref().is_some_and(|e| {
                    let from = p.duration * n as u64 / 32;
                    let to = p.duration * (n + 1) as u64 / 32;
                    let i = e.events.partition_point(|entry| entry.time_ms < from);
                    e.events
                        .get(i)
                        .is_some_and(|entry| entry.time_ms < to || n == 31)
                });
                track = track.child(
                    div()
                        .id(("replay-position", n))
                        .flex_1()
                        .min_w_0()
                        .h(px(32.))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .child(div().w_full().rounded_full()
                            .h(px(if marked { 24. } else { 10. }))
                            .bg(if filled { colors.primary } else { colors.border }))
                        .on_click(cx.listener(move |ui, _, _, cx| ui.seek_player(time, None, cx))),
                );
            }
            let next = p.item.map_or(0, |i| i + 1);
            let prior = p.item.and_then(|i| i.checked_sub(1));
            let has_next = p.events.as_ref().is_some_and(|e| next < e.events.len());
            let mut controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    button(
                        "replay-play",
                        if p.playing { "暂停" } else { "播放" },
                        true,
                        p.duration > 0,
                    )
                    .on_click(cx.listener(|ui, _, _, cx| ui.toggle_player(cx))),
                )
                .child(div().text_sm().child(format!(
                    "{} / {}",
                    clock(p.cursor),
                    clock(p.duration)
                )));
            if let Some(v) = &p.video {
                let n = v.frame(p.cursor);
                controls = controls
                    .child(
                        button("replay-prior", "上一帧", false, n > 0)
                            .small()
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.seek_player(Recording::time(n.saturating_sub(1)), None, cx)
                            })),
                    )
                    .child(
                        button("replay-next", "下一帧", false, n + 1 < v.count())
                            .small()
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.seek_player(Recording::time(n + 1), None, cx)
                            })),
                    );
            } else {
                controls = controls
                    .child(
                        button("replay-prior", "上一条", false, prior.is_some())
                            .small()
                            .on_click(
                                cx.listener(move |ui, _, _, cx| ui.seek_player(0, prior, cx)),
                            ),
                    )
                    .child(
                        button("replay-next", "下一条", false, has_next)
                            .small()
                            .on_click(
                                cx.listener(move |ui, _, _, cx| ui.seek_player(0, Some(next), cx)),
                            ),
                    );
            }
            if p.events.is_some() {
                let jumps = [Kind::Deploy, Kind::Skill, Kind::Death, Kind::Leak]
                    .into_iter()
                    .filter_map(|kind| p.jump(kind).map(|at| (at, format!("下次{}", kind.title()), true)))
                    .collect::<Vec<_>>();
                if !jumps.is_empty() {
                    controls = controls.child(secondary_menu(
                        "replay-jump", "跳到事件", jumps, None, cx,
                        |ui, at, _, cx| ui.seek_player(0, Some(at), cx),
                    ));
                }
            }
            pane = pane.child(div().flex().flex_col().gap_2().p_4().rounded(px(20.))
                .bg(colors.surface).child(track).child(controls));
            let mut actions = div().flex().items_center().flex_wrap().gap_2();
            if let Some(v) = &p.video {
                let n = v.frame(p.cursor);
                actions = actions
                    .child(
                        button(
                            "export-video",
                            format!("导出整局 {}", size(v.size(0, v.count() - 1))),
                            false,
                            !p.exporting,
                        )
                        .small()
                        .on_click(cx.listener(|ui, _, _, cx| ui.export_replay(false, cx))),
                    )
                    .child(
                        button("replay-clip", if p.clipping { "收起剪辑" } else { "剪辑片段" }, false, !p.exporting)
                            .small()
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.battle.player.clipping = !ui.battle.player.clipping;
                                cx.notify();
                            })),
                    );
                if p.clipping {
                    actions = actions.child(div().flex().w_full().items_center().flex_wrap().gap_2()
                        .child(
                            button(
                                "picture-a",
                                format!("设为起点 · {}", clock(Recording::time(p.first))),
                                false,
                                !p.exporting,
                            )
                            .small()
                            .outline()
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                let p = &mut ui.battle.player;
                                p.first = n;
                                p.last = p.last.max(n);
                                p.pause();
                                cx.notify();
                            })),
                        )
                        .child(
                            button(
                                "picture-b",
                                format!("设为终点 · {}", clock(Recording::time(p.last))),
                                false,
                                !p.exporting,
                            )
                            .small()
                            .outline()
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                let p = &mut ui.battle.player;
                                p.last = n;
                                p.first = p.first.min(n);
                                p.pause();
                                cx.notify();
                            })),
                        )
                        .child(
                            button(
                                "export-clip",
                                format!("导出片段 {}", size(v.size(p.first, p.last))),
                                false,
                                !p.exporting,
                            )
                            .small()
                            .on_click(cx.listener(|ui, _, _, cx| ui.export_replay(true, cx))),
                        )
                    );
                }
            } else if let Some(log) = &p.events {
                actions = actions.child(
                    button(
                        "export-events",
                        format!("导出事件 JSON {}", size(p.event_size)),
                        false,
                        !p.exporting && !log.events.is_empty(),
                    )
                    .small()
                    .on_click(cx.listener(|ui, _, _, cx| ui.export_replay(false, cx))),
                );
            }
            pane = pane.child(actions);
        }
        if let Some(msg) = &p.notice {
            pane = pane.child(div().text_sm().text_color(colors.muted).child(msg.clone()));
        }
        if let Some(path) = p.exported.clone() {
            pane = pane.child(
                button("replay-locate", "定位导出文件", false, true)
                    .small()
                    .outline()
                    .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path))),
            );
        }
        pane
    }
}
