use super::client_preview_win::{Rect, Target, Thumbnail};
use crate::window::button;
use anyhow::{Result, bail};
use gpui::{
    App, AppContext, Bounds, Context, FocusHandle, InteractiveElement, MouseButton, ParentElement,
    Pixels, Point, Render, Styled, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions, canvas, div, point, prelude::FluentBuilder, px, size,
};
use gpui_component::{Root, Theme};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::RefCell, collections::BTreeSet, path::Path, rc::Rc, time::Duration};

pub(super) fn open(pid: u32, directory: &Path, cx: &mut App) -> Result<WindowHandle<Root>> {
    let target = Target::attach(pid, &directory.join("Arknights.exe"))?;
    let bounds = Bounds::centered(None, size(px(960.), px(630.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(490.), px(360.))),
            titlebar: Some(TitlebarOptions {
                title: Some("DoctorateNext · 游戏画面".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        move |window, cx| {
            let view = cx.new(|cx| Preview::new(target, window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        },
    )
}

#[derive(Clone, Copy)]
struct Frame {
    rect: Rect,
    size: (i32, i32),
    scale: f32,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Ready((i32, i32)),
    Hidden,
    Closed,
    Error,
}
struct Session {
    target: Target,
    thumbnail: Result<Thumbnail>,
    frame: Option<Frame>,
    draw_error: bool,
    enabled: bool,
    sent: u16,
    keys: BTreeSet<u32>,
    last: (i32, i32),
}
impl Session {
    fn status(&self) -> Status {
        if !self.target.alive() {
            return Status::Closed;
        }
        if self.thumbnail.is_err() || self.draw_error {
            return Status::Error;
        }
        self.target.size().map_or(Status::Hidden, Status::Ready)
    }
    fn draw(&mut self, bounds: Bounds<Pixels>, scale: f32) {
        let cast = |v: Pixels| (f32::from(v) * scale).round() as i32;
        let far = bounds.origin + point(bounds.size.width, bounds.size.height);
        let area = Rect {
            left: cast(bounds.origin.x),
            top: cast(bounds.origin.y),
            right: cast(far.x),
            bottom: cast(far.y),
        };
        let frame = self.target.size().and_then(|(w, h)| {
            Some(Frame {
                rect: area.fit(w, h)?,
                size: (w, h),
                scale,
            })
        });
        if let Ok(thumb) = &mut self.thumbnail {
            self.draw_error = !thumb.update(frame.map(|f| f.rect));
        }
        self.frame = if self.draw_error || self.thumbnail.is_err() {
            None
        } else {
            frame
        };
        if self.frame.is_none() {
            self.stop();
        }
    }
    fn map(&self, point: Point<Pixels>) -> Option<(i32, i32)> {
        let f = self.frame?;
        if self.target.size() != Some(f.size) {
            return None;
        }
        f.rect.map(
            (f32::from(point.x) * f.scale).floor() as i32,
            (f32::from(point.y) * f.scale).floor() as i32,
            f.size.0,
            f.size.1,
        )
    }
    fn stop(&mut self) {
        self.enabled = false;
        for mouse in BUTTONS {
            self.up(mouse, None);
        }
        for key in std::mem::take(&mut self.keys) {
            self.target.key(key, false, false);
        }
    }
    fn down(&mut self, mouse: MouseButton, pos: (i32, i32)) {
        let Some((bit, code, _)) = button_messages(mouse) else {
            return;
        };
        if self.sent & bit != 0 {
            return;
        }
        if self.target.mouse(code, self.sent | bit, pos) {
            self.sent |= bit;
            self.last = pos;
        } else {
            self.stop();
        }
    }
    fn up(&mut self, mouse: MouseButton, pos: Option<(i32, i32)>) {
        let Some((bit, _, code)) = button_messages(mouse) else {
            return;
        };
        if self.sent & bit != 0 {
            self.sent &= !bit;
            self.target.mouse(code, self.sent, pos.unwrap_or(self.last));
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}
const BUTTONS: [MouseButton; 3] = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];
fn button_messages(mouse: MouseButton) -> Option<(u16, u32, u32)> {
    Some(match mouse {
        MouseButton::Left => (1, 0x201, 0x202),
        MouseButton::Right => (2, 0x204, 0x205),
        MouseButton::Middle => (16, 0x207, 0x208),
        _ => return None,
    })
}
fn virtual_key(key: &str) -> Option<u32> {
    Some(match key {
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "enter" => 0x0d,
        "space" => 0x20,
        "tab" => 0x09,
        "backspace" => 0x08,
        name if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() => {
            u32::from(name.as_bytes()[0].to_ascii_uppercase())
        }
        _ => return None,
    })
}
fn thumbnail(window: &Window, target: &Target) -> Result<Thumbnail> {
    let h = HasWindowHandle::window_handle(window)
        .map_err(|_| anyhow::anyhow!("无法读取预览窗口句柄"))?;
    let RawWindowHandle::Win32(raw) = h.as_raw() else {
        bail!("游戏画面预览仅支持 Windows");
    };
    Thumbnail::new(raw.hwnd.get() as *mut _, target)
}
struct Preview {
    session: Rc<RefCell<Session>>,
    focus: FocusHandle,
    status: Status,
}
impl Preview {
    fn new(target: Target, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let thumbnail = thumbnail(window, &target);
        let session = Session {
            target,
            thumbnail,
            frame: None,
            draw_error: false,
            enabled: false,
            sent: 0,
            keys: BTreeSet::new(),
            last: (0, 0),
        };
        let status = session.status();
        let focus = cx.focus_handle();
        cx.on_focus_out(&focus, window, |view, _, _, cx| {
            view.session.borrow_mut().stop();
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.session.borrow_mut().stop();
                cx.notify();
            }
        })
        .detach();
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let Ok(keep) = weak.update(cx, |view, cx| {
                    let status = view.session.borrow().status();
                    if view.status != status {
                        view.status = status;
                        if !matches!(status, Status::Ready(_)) {
                            view.session.borrow_mut().stop();
                        }
                        cx.notify();
                    }
                    status != Status::Closed
                }) else {
                    break;
                };
                if !keep {
                    break;
                }
            }
        })
        .detach();
        Self {
            session: Rc::new(RefCell::new(session)),
            focus,
            status,
        }
    }
}
impl Render for Preview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = Theme::global(cx);
        let (bg, fg, muted, surface) = (
            theme.background,
            theme.foreground,
            theme.muted_foreground,
            theme.muted,
        );
        let enabled = self.session.borrow().enabled;
        let ready = matches!(self.status, Status::Ready(_));
        let summary = match self.status {
            Status::Ready((w, h)) => format!(
                "{} · {w} × {h}",
                if enabled {
                    "输入已启用"
                } else {
                    "仅看画面"
                }
            ),
            Status::Hidden => "游戏已最小化或窗口尚未就绪".into(),
            Status::Closed => "原游戏窗口已关闭，请重新打开预览".into(),
            Status::Error => self
                .session
                .borrow()
                .thumbnail
                .as_ref()
                .err()
                .map(|e| e.to_string())
                .unwrap_or_else(|| "Windows 暂时无法显示此游戏窗口".into()),
        };
        let session = self.session.clone();
        let picture = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                session.borrow_mut().draw(bounds, window.scale_factor());
            },
        )
        .size_full();
        let mut stage = div()
            .id("preview-surface")
            .track_focus(&self.focus)
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(surface)
            .child(picture)
            .when(!ready, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_4()
                        .left_4()
                        .right_4()
                        .text_sm()
                        .text_color(muted)
                        .child(summary.clone()),
                )
            })
            .on_mouse_move(
                cx.listener(|view, event: &gpui::MouseMoveEvent, window, _| {
                    let mut s = view.session.borrow_mut();
                    if s.enabled && window.is_window_active() && s.sent != 0 {
                        if let Some(pos) = s.map(event.position) {
                            s.last = pos;
                            s.target.mouse(0x200, s.sent, pos);
                        }
                    }
                }),
            )
            .on_scroll_wheel(
                cx.listener(|view, event: &gpui::ScrollWheelEvent, window, cx| {
                    let s = view.session.borrow();
                    if s.enabled && window.is_window_active() {
                        if let Some(pos) = s.map(event.position) {
                            let value = f32::from(event.delta.pixel_delta(px(24.)).y);
                            if value != 0. {
                                s.target
                                    .wheel(if value > 0. { 120 } else { -120 }, s.sent, pos);
                                cx.stop_propagation();
                            }
                        }
                    }
                }),
            )
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                let mut s = view.session.borrow_mut();
                if !s.enabled || !window.is_window_active() || !view.focus.is_focused(window) {
                    return;
                }
                if matches!(event.keystroke.key.as_str(), "escape" | "esc") {
                    s.stop();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                let mods = event.keystroke.modifiers;
                if mods.control
                    || mods.alt
                    || mods.platform
                    || mods.shift
                    || s.target.size().is_none()
                {
                    return;
                }
                if let Some(key) = virtual_key(&event.keystroke.key) {
                    let repeat = s.keys.contains(&key);
                    if s.target.key(key, true, repeat) {
                        s.keys.insert(key);
                    } else {
                        s.stop();
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
            }))
            .on_key_up(cx.listener(|view, event: &gpui::KeyUpEvent, _, cx| {
                let mut s = view.session.borrow_mut();
                if let Some(key) = virtual_key(&event.keystroke.key) {
                    if s.keys.remove(&key) {
                        s.target.key(key, false, false);
                        cx.stop_propagation();
                    }
                }
            }));
        for mouse in BUTTONS {
            stage = stage
                .on_mouse_down(
                    mouse,
                    cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
                        let mut s = view.session.borrow_mut();
                        if s.enabled && window.is_window_active() {
                            if let Some(pos) = s.map(event.position) {
                                s.down(mouse, pos);
                                drop(s);
                                view.focus.focus(window);
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }
                    }),
                )
                .on_mouse_up(
                    mouse,
                    cx.listener(move |view, event: &gpui::MouseUpEvent, _, _| {
                        let mut s = view.session.borrow_mut();
                        let pos = s.map(event.position);
                        s.up(mouse, pos);
                    }),
                )
                .on_mouse_up_out(
                    mouse,
                    cx.listener(move |view, _, _, _| {
                        view.session.borrow_mut().up(mouse, None);
                    }),
                );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(bg)
            .text_color(fg)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(
                        button(
                            "preview-toggle",
                            if enabled {
                                "停止输入"
                            } else {
                                "启用输入"
                            },
                            enabled,
                            ready,
                        )
                        .on_click(cx.listener(|view, _, window, cx| {
                            let mut s = view.session.borrow_mut();
                            if s.enabled {
                                s.stop();
                            } else if matches!(s.status(), Status::Ready(_)) && s.frame.is_some() {
                                s.enabled = true;
                                drop(s);
                                view.focus.focus(window);
                            }
                            cx.notify();
                        })),
                    )
                    .child(div().text_sm().child(summary)),
            )
            .child(stage)
            .child(div().text_sm().text_color(muted).child(if enabled {
                "鼠标和常用键只发给当前游戏窗口。Esc 或切出预览会停止输入。"
            } else {
                "仅预览，不保存画面。需要操作时请先启用输入。"
            }))
    }
}
