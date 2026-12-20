use std::{
    fs,
    io::Read,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, ensure};
use gpui::{
    Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, Window,
    div, prelude::FluentBuilder, px,
};
use serde::{Deserialize, Serialize};
use gpui_component::{Sizable, button::ButtonVariants};
use serde_json::Value;

use crate::{
    Desktop, Field, Page, backend, path_text,
    reports::Report,
    tasks::TaskCommand,
    window::{button, card, menu_with_trigger},
};

const LIMIT: usize = 16;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum LaunchTarget {
    #[default]
    Local,
    Official,
    Custom(usize),
}

#[derive(Clone, Serialize, Deserialize)]
struct Profile {
    name: String,
    origin: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Editor {
    New,
    Edit(usize),
}

#[derive(Default)]
pub(crate) struct Connections {
    pub(crate) target: LaunchTarget,
    custom: Vec<Profile>,
    editing: Option<Editor>,
    remove: Option<usize>,
    message: Option<String>,
    pub(crate) status: Option<String>,
    pub(crate) verified_version: Option<(String, String, String)>,
}

impl Connections {
    fn targets(&self) -> impl Iterator<Item = (LaunchTarget, String)> + '_ {
        [
            (LaunchTarget::Local, "本机私服".to_owned()),
            (LaunchTarget::Official, "官服".to_owned()),
        ]
        .into_iter()
        .chain(self.custom.iter().enumerate().map(|(index, profile)| {
            (LaunchTarget::Custom(index), format!("{} · 第三方", profile.name))
        }))
    }

    fn path(repo: &Path) -> std::path::PathBuf {
        repo.join("run/native-gpui/servers.json")
    }

    pub(crate) fn load(repo: &Path) -> Self {
        let mut bytes = Vec::new();
        let custom = fs::File::open(Self::path(repo))
            .ok()
            .and_then(|file| file.take(16_385).read_to_end(&mut bytes).ok())
            .filter(|size| *size <= 16_384)
            .and_then(|_| dtnext_json::from_slice::<Vec<Profile>>(&bytes).ok())
            .unwrap_or_default()
            .into_iter()
            .take(LIMIT)
            .filter_map(|p| profile(&p.name, &p.origin).ok())
            .collect();
        Self {
            custom,
            ..Self::default()
        }
    }

    fn save(repo: &Path, profiles: &[Profile]) -> Result<()> {
        let path = Self::path(repo);
        fs::create_dir_all(path.parent().context("缺少配置目录")?)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let tmp = path.with_extension(format!("{}.{now}.tmp", std::process::id()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        let result = (|| -> Result<()> {
            serde_json::to_writer(&mut file, profiles)?;
            file.sync_all()?;
            Ok(())
        })();
        drop(file);
        let result = result.and_then(|()| fs::rename(&tmp, path).context("无法保存服务器配置"));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }

    pub(crate) fn label(&self) -> &str {
        match self.target {
            LaunchTarget::Local => "本机私服",
            LaunchTarget::Official => "官服",
            LaunchTarget::Custom(i) => {
                self.custom.get(i).map_or("第三方服", |p| p.name.as_str())
            }
        }
    }

    pub(crate) fn origin(&self) -> Option<&str> {
        if let LaunchTarget::Custom(i) = self.target {
            self.custom.get(i).map(|p| p.origin.as_str())
        } else {
            None
        }
    }
}

fn profile(name: &str, input: &str) -> Result<Profile> {
    let name = name.trim();
    ensure!(
        !name.is_empty() && name.chars().count() <= 32 && !name.chars().any(char::is_control),
        "名称须为 1–32 个可见字符"
    );
    Ok(Profile { name: name.to_owned(), origin: checked_origin(input)? })
}

pub(crate) fn checked_origin(input: &str) -> Result<String> {
    let error = "请输入第三方服 HTTPS 域名，可带端口，不要带路径、账号或密钥";
    let authority = input.trim().strip_prefix("https://").context(error)?;
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => {
            ensure!(
                !port.starts_with('0') && port.bytes().all(|b| b.is_ascii_digit()),
                "{error}"
            );
            (
                host,
                Some(
                    port.parse::<u16>()
                        .ok()
                        .filter(|p| *p != 0)
                        .context(error)?,
                ),
            )
        }
        None => (authority, None),
    };
    let host = host.to_ascii_lowercase();
    ensure!(
        host.len() <= 253
            && host.contains('.')
            && host.bytes().any(|b| b.is_ascii_alphabetic())
            && host.split('.').all(|part| !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')),
        "{error}"
    );
    ensure!(
        !["hypergryph.com", "hycdn.cn", "localhost"]
            .into_iter()
            .any(|domain| host == domain
                || host.strip_suffix(domain).is_some_and(|p| p.ends_with('.'))),
        "官服请用内置配置，第三方服不接受官服域名或 localhost"
    );
    let origin = match port {
        Some(p) if p != 443 => format!("https://{host}:{p}"),
        _ => format!("https://{host}"),
    };
    ensure!(reqwest::Url::parse(&origin)?.domain() == Some(host.as_str()), "{error}");
    Ok(origin)
}

impl Desktop {
    pub(crate) fn select_launch_target(&mut self, target: LaunchTarget, cx: &mut Context<Self>) {
        if !self.tasks.busy() {
            self.connections.target = target;
            self.connections.editing = None;
            self.connections.remove = None;
            self.connections.message = None;
            self.connections.status = None;
            self.clear_launch_target_status();
            if target == LaunchTarget::Local && self.page == Page::Launch {
                self.find_existing_server(cx);
            }
            cx.notify();
        }
    }

    fn edit_connection(&mut self, editor: Editor, window: &mut Window, cx: &mut Context<Self>) {
        let (name, origin) = match editor {
            Editor::New => (String::new(), String::new()),
            Editor::Edit(i) => match self.connections.custom.get(i) {
                Some(p) => (p.name.clone(), p.origin.clone()),
                None => return,
            },
        };
        self.remote_name
            .update(cx, |field, cx| field.set_value(name, window, cx));
        self.remote_origin
            .update(cx, |field, cx| field.set_value(origin, window, cx));
        self.connections.editing = Some(editor);
        self.connections.remove = None;
        self.connections.message = None;
        cx.notify();
    }

    fn save_connection(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let result = (|| -> Result<_> {
            let editor = self.connections.editing.context("没有正在编辑的配置")?;
            let entry = profile(
                &self.value(Field::RemoteName, cx),
                &self.value(Field::RemoteOrigin, cx),
            )?;
            let mut profiles = self.connections.custom.clone();
            let index = match editor {
                Editor::New => {
                    ensure!(profiles.len() < LIMIT, "最多保存 {LIMIT} 条第三方服配置");
                    profiles.len()
                }
                Editor::Edit(i) => i,
            };
            ensure!(
                !profiles
                    .iter()
                    .enumerate()
                    .any(|(i, p)| i != index && p.name == entry.name),
                "已有同名的第三方服配置"
            );
            if index == profiles.len() {
                profiles.push(entry);
            } else {
                *profiles.get_mut(index).context("配置已变化，请重新选择")? = entry;
            }
            Connections::save(&self.repo, &profiles)?;
            Ok((index, profiles))
        })();
        match result {
            Ok((i, profiles)) => {
                self.connections.custom = profiles;
                self.select_launch_target(LaunchTarget::Custom(i), cx);
            }
            Err(err) => self.connections.message = Some(format!("{err:#}")),
        }
        cx.notify();
    }

    fn remove_connection(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.connections.remove != Some(index) {
            return;
        }
        let mut profiles = self.connections.custom.clone();
        if index >= profiles.len() {
            return;
        }
        profiles.remove(index);
        match Connections::save(&self.repo, &profiles) {
            Ok(()) => {
                self.connections.custom = profiles;
                self.select_launch_target(LaunchTarget::Local, cx);
            }
            Err(err) => self.connections.message = Some(format!("{err:#}")),
        }
        cx.notify();
    }

    pub(crate) fn launch_target_picker(&self, cx: &Context<Self>) -> Div {
        let p = self.appearance.palette();
        let label = if self.connections.target == LaunchTarget::Local { "本机私服" } else { "切换服务器" };
        let trigger = button("change-launch-target", label, false, !self.tasks.busy())
            .small().ghost().h(px(34.)).bg(p.panel).text_color(p.accent).tooltip("切换服务器")
            .when(self.connections.target == LaunchTarget::Local && self.profile_error.is_none()
                && self.profiles.active_slot().is_some(), |b| b.rounded_r(px(5.)));
        if self.tasks.busy() {
            return div().child(trigger.dropdown_caret(true));
        }
        let mut choices: Vec<_> = self.connections.targets()
            .map(|(target, name)| (Some(target), name, true))
            .collect();
        choices.push((None, "管理服务器…".to_owned(), true));
        div().child(menu_with_trigger(
            trigger, choices, Some(Some(self.connections.target)), cx,
            |ui, target, _, cx| {
                if ui.tasks.busy() { return; }
                if let Some(target) = target {
                    if target != ui.connections.target {
                        ui.select_launch_target(target, cx);
                    }
                } else {
                    ui.navigate(Page::Connections, cx);
                }
            },
        ))
    }

    pub(crate) fn render_connections(&self, cx: &mut Context<Self>) -> Div {
        let idle = !self.tasks.busy();
        let model = &self.connections;
        let p = self.appearance.palette();
        let list = div()
            .id("launch-connections")
            .max_h(px(202.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .children(
                model.targets()
                .enumerate()
                .map(|(i, (target, label))| {
                    use gpui_component::{Disableable, button::Button};
                    let chosen = model.target == target;
                    let ink = if chosen { p.accent } else { p.muted };
                    crate::window::choice(Button::new(("launch-profile", i)), chosen, cx)
                        .justify_start().w_full().min_w_0().h(px(48.)).px_4()
                        .disabled(!idle)
                        .when(!chosen, |b| b.bg(p.surface))
                        .tooltip(label.clone())
                        .child(crate::game_ui::glyph(if chosen { "icons/check.svg" } else { Page::Server.icon() }, ink, 21.))
                        .child(div().min_w_0().truncate().text_color(ink).child(label))
                        .on_click(
                            cx.listener(move |ui, _, _, cx| ui.select_launch_target(target, cx)),
                        )
                }),
            );
        let mut view = match model.editing {
            Some(Editor::New) => card(cx, "添加第三方服", ""),
            Some(Editor::Edit(_)) => card(cx, "编辑服务器", ""),
            None => card(cx, "服务器列表", "选中后，在启动页进入该服务器。")
                .child(list),
        };
        if model.editing.is_some() {
            view = view
                .child(self.row("显示名称", Field::RemoteName, None, cx))
                .child(self.row("HTTPS 地址", Field::RemoteOrigin, None, cx))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button("profile-save", "保存并选中", true, idle)
                                .on_click(cx.listener(|ui, _, _, cx| ui.save_connection(cx))),
                        )
                        .child(button("profile-cancel", "取消", false, idle).on_click(
                            cx.listener(|ui, _, _, cx| {
                                ui.connections.editing = None;
                                ui.connections.message = None;
                                cx.notify();
                            }),
                        )),
                );
        } else if let (LaunchTarget::Custom(i), Some(origin)) = (model.target, model.origin()) {
            view = view.child(div().text_sm().text_color(p.muted).child(origin.to_owned()));
            if model.remove == Some(i) {
                view = view.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .child("只移除这条连接配置，不影响任何存档。"),
                        )
                        .child(
                            button("profile-confirm-remove", "确认移除", false, idle).on_click(
                                cx.listener(move |ui, _, _, cx| ui.remove_connection(i, cx)),
                            ),
                        )
                        .child(
                            button("profile-cancel-remove", "取消", false, idle).on_click(
                                cx.listener(|ui, _, _, cx| {
                                    ui.connections.remove = None;
                                    cx.notify();
                                }),
                            ),
                        ),
                );
            } else {
                view = view.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button("profile-edit", "编辑", false, idle).on_click(cx.listener(
                                move |ui, _, w, cx| ui.edit_connection(Editor::Edit(i), w, cx),
                            )),
                        )
                        .child(button("profile-remove", "移除…", false, idle).on_click(
                            cx.listener(move |ui, _, _, cx| {
                                ui.connections.remove = Some(i);
                                cx.notify();
                            }),
                        )),
                );
            }
        }
        view.when(model.editing.is_none() && model.remove.is_none(), |d| {
            d.child(
                div().flex().child(
                    button(
                        "profile-add",
                        "添加第三方服",
                        true,
                        idle && model.custom.len() < LIMIT,
                    )
                    .on_click(cx.listener(|ui, _, w, cx| ui.edit_connection(Editor::New, w, cx))),
                ),
            )
        })
        .when_some(model.message.as_ref(), |d, message| {
            d.child(div().text_sm().text_color(p.warning).child(message.clone()))
        })
    }

    pub(crate) fn run_remote_client(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.page != Page::Launch {
            return;
        }
        let Some(target) = self.connections.origin().map(str::to_owned) else {
            return;
        };
        self.connections.status = None;
        self.launch.cancel_guided();
        let job = (|| -> Result<_> {
            let game = self.require_game_directory(cx)?;
            let mut cmd = backend::desktop_job(&self.repo, "client-remote")?;
            cmd.args(["-Origin", &target]);
            cmd.arg("-GameDir").arg(path_text(&game));
            Ok(
                TaskCommand::mutation(cmd, backend::report_dir(&self.repo, "client-remote")?)
                    .with_report(Report::OnSuccess(Self::receive_remote_launch)),
            )
        })();
        self.start_task(job, cx);
    }

    fn receive_remote_launch(&mut self, value: &Value) -> Result<Vec<String>> {
        ensure!(
            value["kind"] == "third-party-launch",
            "第三方服启动回执无效"
        );
        let address = value["endpoint"].as_str().context("启动回执缺少地址")?;
        let pid = value["pid"]
            .as_u64()
            .filter(|p| *p > 0)
            .context("启动回执缺少进程")?;
        let text =
            format!("已启动第三方服客户端 · {address} · PID {pid}。连接情况请在客户端状态页确认。");
        let pc = value["clientVersion"].as_str().context("启动回执缺少客户端版本")?;
        let resource = value["resourceVersion"].as_str().context("启动回执缺少资源版本")?;
        if self.connections.origin() == Some(address) {
            self.connections.verified_version = Some((address.to_owned(), pc.to_owned(), resource.to_owned()));
        }
        self.connections.status = Some(text.clone());
        Ok(vec![text])
    }
}
