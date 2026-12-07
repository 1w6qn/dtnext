//! Local private-server social console. All writes go through the game social state machine.
use anyhow::{Context as _, Result, ensure};
use gpui::{
    App, Context, Div, Entity, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Desktop, Page, backend, input, path_text,
    reports::Report,
    tasks::TaskCommand,
    window::{bounded_results, button, card},
};

const PAGE_SIZE: usize = 16;
const UID: &str = "1";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Friends,
    Incoming,
    Outgoing,
}

#[derive(Clone)]
enum Edit {
    Alias(String),
    Delete(String),
}

#[derive(Deserialize)]
struct Peer {
    uid: String,
    name: Option<String>,
    #[serde(default)]
    alias: String,
    #[serde(default)]
    star: bool,
}

impl Peer {
    fn display_name(&self) -> &str {
        self.name
            .as_deref()
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.uid)
    }
}

#[derive(Deserialize)]
struct Snapshot {
    friends: Vec<Peer>,
    incoming: Vec<Peer>,
    outgoing: Vec<Peer>,
}

pub(crate) struct FriendsPage {
    query: Entity<InputState>,
    target: Entity<InputState>,
    alias: Entity<InputState>,
    snapshot: Option<(u32, Snapshot)>,
    tab: Tab,
    page: usize,
    edit: Option<Edit>,
    notice: Option<String>,
}

impl FriendsPage {
    pub(crate) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            query: input(window, cx, "搜索昵称、备注或 UID", String::new()),
            target: input(window, cx, "输入对方 UID", String::new()),
            alias: input(window, cx, "备注（留空即清除）", String::new()),
            snapshot: None,
            tab: Tab::Friends,
            page: 0,
            edit: None,
            notice: None,
        }
    }
}

enum Action {
    Read,
    Send(String),
    Accept(String),
    Reject(String),
    Delete(String),
    Alias(String, String),
}

impl Action {
    fn parts(&self) -> (&'static str, Option<&str>, Option<&str>) {
        match self {
            Self::Read => ("read", None, None),
            Self::Send(uid) => ("send", Some(uid), None),
            Self::Accept(uid) => ("accept", Some(uid), None),
            Self::Reject(uid) => ("reject", Some(uid), None),
            Self::Delete(uid) => ("delete", Some(uid), None),
            Self::Alias(uid, alias) => ("alias", Some(uid), Some(alias)),
        }
    }
}

fn valid_uid(uid: &str) -> bool {
    (1..=64).contains(&uid.len())
        && uid
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-'))
}

impl Desktop {
    pub(crate) fn observe_friends(&self, cx: &mut Context<Self>) {
        cx.subscribe(&self.friends.query, |ui, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                ui.friends.page = 0;
                ui.friends.edit = None;
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&self.friends.target, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
    }

    pub(crate) fn refresh_friends(&mut self, cx: &mut Context<Self>) {
        if self.service.as_ref().is_some_and(|server| !server.stopping) {
            self.friends_action(Action::Read, cx);
        }
    }

    fn friends_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        self.friends.notice = None;
        let result = self.prepare_friends_action(action);
        self.start_task(result, cx);
    }

    fn prepare_friends_action(&self, action: Action) -> Result<TaskCommand> {
        let server = self
            .service
            .as_ref()
            .filter(|server| !server.stopping)
            .context("请先在此窗口启动本机私服")?;
        let (kind, target, alias) = action.parts();
        ensure!(
            kind == "read" || server.writable,
            "当前管理面为只读，请启用存档写入后重启本机服务"
        );
        ensure!(
            target.is_none_or(|target| valid_uid(target) && target != UID),
            "请输入有效的其他玩家 UID"
        );
        ensure!(
            alias.is_none_or(
                |alias| alias.chars().count() <= 32 && !alias.chars().any(char::is_control)
            ),
            "备注最多 32 字，不能包含控制字符"
        );
        let mut cmd = backend::desktop_script(&self.repo, "gpui/friends.ps1")?;
        cmd.args(["-Kind", kind, "-Uid", UID, "-ServiceId"])
            .arg(server.id().to_string())
            .arg("-ManagePort")
            .arg(server.manage_port.to_string())
            .arg("-ServiceWork")
            .arg(path_text(&server.work));
        if let Some(target) = target {
            cmd.arg("-Target").arg(target);
        }
        // Pass nickname as data, not script source; explicit empty alias is represented by omission.
        if let Some(alias) = alias.filter(|alias| !alias.is_empty()) {
            let hex: String = alias
                .as_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            cmd.arg("-AliasHex").arg(hex);
        }
        let output = backend::report_dir(&self.repo, "friends")?;
        Ok(TaskCommand::json(
            cmd,
            output,
            Report::OnSuccess(Self::receive_friends),
        ))
    }

    fn receive_friends(&mut self, value: &Value) -> Result<Vec<String>> {
        let owner = value["serviceId"]
            .as_u64()
            .and_then(|id| u32::try_from(id).ok())
            .context("好友回执缺少服务标识")?;
        ensure!(
            self.service
                .as_ref()
                .is_some_and(|server| server.id() == owner && !server.stopping),
            "本机服务已切换，好友结果已丢弃"
        );
        let saved = value["saved"].as_bool().unwrap_or(false);
        let snapshot = if value["snapshot"].is_null() {
            ensure!(saved, "好友列表数据缺失");
            None
        } else {
            Some((
                owner,
                serde_json::from_value(value["snapshot"].clone()).context("好友列表格式错误")?,
            ))
        };
        self.friends.edit = None;
        self.friends.snapshot = snapshot;
        let msg = if self.friends.snapshot.is_none() {
            "已提交好友操作，但未能重读列表，请刷新核对。"
        } else if saved {
            "好友操作已保存。"
        } else {
            "好友列表已刷新。"
        };
        self.friends.notice = Some(msg.into());
        Ok(vec![msg.into()])
    }

    pub(crate) fn render_friends(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.friends;
        let p = self.appearance.palette();
        let server = self.service.as_ref().filter(|s| !s.stopping);
        let busy = self.tasks.busy();
        let write = server.is_some_and(|s| s.writable) && !busy;
        let mut view = card(cx, "好友", "本机私服 · 好友和申请").child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button(
                        "friends-refresh",
                        "刷新列表",
                        false,
                        server.is_some() && !busy,
                    )
                    .on_click(cx.listener(|ui, _, _, cx| ui.refresh_friends(cx))),
                )
                .when_some(state.notice.as_ref(), |row, msg| {
                    row.child(div().text_sm().child(msg.clone()))
                }),
        );
        let Some(server) = server else {
            return view
                .child("请先启动本机私服并在游戏内登录，再回来查看好友。")
                .child(
                    button("friends-open-server", "打开服务端", true, true)
                        .on_click(cx.listener(|ui, _, _, cx| ui.open_server_overview(cx))),
                );
        };
        view = view.child(format!(
            "账号 UID {UID} · {}",
            if server.writable {
                "可编辑"
            } else {
                "只读"
            }
        ));
        if !server.writable {
            view = view
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child("允许存档写入后，才能发申请或修改好友。"),
                )
                .child(
                    button("friends-writable-settings", "打开服务端设置", false, true)
                        .on_click(cx.listener(|ui, _, _, cx| ui.open_server_settings(cx))),
                );
        }
        let Some((_, data)) = state.snapshot.as_ref().filter(|(id, _)| *id == server.id()) else {
            return view.child(if busy && self.tasks.origin == Some(Page::Friends) {
                "正在读取好友列表…"
            } else {
                "点「刷新列表」读取当前账号的好友。"
            });
        };
        let target = state.target.read(cx).value().trim().to_owned();
        view = view
            .when(server.writable, |view| {
                view.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(236.))
                                .child(Input::new(&state.target).w_full()),
                        )
                        .child(
                            button(
                                "friend-send",
                                "发送申请",
                                true,
                                write && valid_uid(&target) && target != UID,
                            )
                            .on_click(cx.listener(
                                move |ui, _, _, cx| {
                                    ui.friends_action(Action::Send(target.clone()), cx)
                                },
                            )),
                        ),
                )
            })
            .child(
                div().flex().flex_wrap().gap_2().children(
                    [
                        (
                            Tab::Friends,
                            "friends-tab-list",
                            format!("好友 {}", data.friends.len()),
                        ),
                        (
                            Tab::Incoming,
                            "friends-tab-in",
                            format!("收到申请 {}", data.incoming.len()),
                        ),
                        (
                            Tab::Outgoing,
                            "friends-tab-out",
                            format!("发出申请 {}", data.outgoing.len()),
                        ),
                    ]
                    .map(|(tab, id, label)| {
                        button(id, label, state.tab == tab, true).on_click(cx.listener(
                            move |ui, _, _, cx| {
                                ui.friends.tab = tab;
                                ui.friends.page = 0;
                                ui.friends.edit = None;
                                cx.notify();
                            },
                        ))
                    }),
                ),
            )
            .child(
                div()
                    .w_full()
                    .max_w(px(340.))
                    .child(Input::new(&state.query).w_full()),
            );
        let peers = match state.tab {
            Tab::Friends => &data.friends,
            Tab::Incoming => &data.incoming,
            Tab::Outgoing => &data.outgoing,
        };
        let query = state.query.read(cx).value().trim().to_lowercase();
        let mut filtered: Vec<_> = peers
            .iter()
            .filter(|peer| {
                query.is_empty()
                    || peer.uid.to_lowercase().contains(&query)
                    || peer.alias.to_lowercase().contains(&query)
                    || peer.display_name().to_lowercase().contains(&query)
            })
            .collect();
        filtered.sort_by_key(|peer| !peer.star);
        if filtered.is_empty() {
            return view.child(if peers.is_empty() {
                match state.tab {
                    Tab::Friends => {
                        if server.writable {
                            "还没有好友。用对方的 UID 发送申请。"
                        } else {
                            "还没有好友。"
                        }
                    }
                    Tab::Incoming => "暂无收到的好友申请。",
                    Tab::Outgoing => "暂无等待对方处理的申请。",
                }
            } else {
                "没有匹配的记录。"
            });
        }
        let pages = filtered.len().div_ceil(PAGE_SIZE);
        let page = state.page.min(pages - 1);
        let pager = div()
                .flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(div().text_sm().text_color(p.muted).child(format!(
                    "{} 条 · {} / {pages} 页",
                    filtered.len(),
                    page + 1
                )))
                .child(
                    button("friends-prev", "上一页", false, page > 0).on_click(cx.listener(
                        move |ui, _, _, cx| {
                            ui.friends.page = page.saturating_sub(1);
                            ui.friends.edit = None;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button("friends-next", "下一页", false, page + 1 < pages).on_click(
                        cx.listener(move |ui, _, _, cx| {
                            ui.friends.page = page + 1;
                            ui.friends.edit = None;
                            cx.notify();
                        }),
                    ),
                );
        view.child(bounded_results(("friends-results", page), div().flex().flex_col().gap_2().children(
            filtered
                .into_iter()
                .skip(page * PAGE_SIZE)
                .take(PAGE_SIZE)
                .enumerate()
                .map(|(index, peer)| {
                    let uid = peer.uid.clone();
                    let other = uid.clone();
                    let alias = peer.alias.clone();
                    let controls = match state.tab {
                        Tab::Friends => div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                Button::new(("friend-alias", index))
                                    .label("编辑备注")
                                    .disabled(!write)
                                    .on_click(cx.listener(
                                        move |ui, _, window: &mut Window, cx| {
                                            ui.friends.alias.update(cx, |input, cx| {
                                                input.set_value(alias.clone(), window, cx)
                                            });
                                            ui.friends.edit = Some(Edit::Alias(uid.clone()));
                                            cx.notify();
                                        },
                                    )),
                            )
                            .child(
                                Button::new(("friend-delete", index))
                                    .label("删除")
                                    .disabled(!write)
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.friends.edit = Some(Edit::Delete(other.clone()));
                                        cx.notify();
                                    })),
                            ),
                        Tab::Incoming => div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                Button::new(("friend-accept", index))
                                    .label("接受")
                                    .primary()
                                    .disabled(!write)
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.friends_action(Action::Accept(uid.clone()), cx);
                                    })),
                            )
                            .child(
                                Button::new(("friend-reject", index))
                                    .label("拒绝")
                                    .disabled(!write)
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.friends_action(Action::Reject(other.clone()), cx);
                                    })),
                            ),
                        Tab::Outgoing => div().text_sm().text_color(p.muted).child("等待对方处理"),
                    };
                    let inline_editor = state.edit.as_ref().filter(|edit| {
                        matches!(edit, Edit::Alias(id) | Edit::Delete(id) if id == &peer.uid)
                    }).map(|edit| {
                        let editor = match edit {
                            Edit::Alias(uid) => {
                                let uid = uid.clone();
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .items_center()
                                    .child(div().w_full().max_w(px(232.)).child(Input::new(&state.alias).w_full()))
                                    .child(
                                        button("friend-save-alias", "保存备注", true, write).on_click(
                                            cx.listener(move |ui, _, _, cx| {
                                                let alias = ui.friends.alias.read(cx).value().trim().to_owned();
                                                ui.friends_action(Action::Alias(uid.clone(), alias), cx);
                                            }),
                                        ),
                                    )
                            }
                            Edit::Delete(uid) => {
                                let uid = uid.clone();
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .items_center()
                                    .child(format!("移除 {}（UID {uid}）？双方的好友关系都会解除。", peer.display_name()))
                                    .child(
                                        button("friend-confirm-delete", "确认删除", true, write).on_click(
                                            cx.listener(move |ui, _, _, cx| {
                                                ui.friends_action(Action::Delete(uid.clone()), cx);
                                            }),
                                        ),
                                    )
                            }
                        };
                        editor.child(
                            button("friend-cancel-edit", "取消", false, !busy).on_click(
                                cx.listener(|ui, _, _, cx| {
                                    ui.friends.edit = None;
                                    cx.notify();
                                }),
                            ),
                        )
                    });
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(p.surface)
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(140.))
                                .child(if peer.alias.is_empty() {
                                    peer.display_name().to_owned()
                                } else {
                                    format!("{} · {}", peer.alias, peer.display_name())
                                })
                                .child(div().text_xs().text_color(p.muted).child(format!(
                                    "UID {}{}",
                                    peer.uid,
                                    if peer.star { " · 星标" } else { "" }
                                ))),
                        )
                        .when((server.writable || state.tab == Tab::Outgoing) && inline_editor.is_none(), |row| row.child(controls))
                        .children(inline_editor.map(|editor| div().w_full().child(editor)))
                }),
        ))).child(pager)
    }
}
