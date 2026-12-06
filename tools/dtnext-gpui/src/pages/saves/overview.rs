use gpui::{
    App, Context, Div, Entity, InteractiveElement, ParentElement, StatefulInteractiveElement,
    Styled, StyledImage, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Desktop, Page, backend,
    game_ui::glyph,
    input, path_text,
    reports::Report,
    save_profiles::{Profiles, Template},
    tasks::TaskCommand,
    visual::badge,
    window::{button, card},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Status,
    Items,
    Operators,
    Squads,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Edit {
    #[default]
    None,
    Add,
    Rename,
    Trash,
    Recycle,
}

pub(super) struct Library {
    overview: Option<Overview>,
    tab: Tab,
    edit: Edit,
    name: Entity<InputState>,
    notice: Option<String>,
    catalog_path: Option<std::path::PathBuf>,
    catalog: DisplayCatalog,
    item_query: Entity<InputState>,
    operator_query: Entity<InputState>,
    operator_phase: Option<i64>,
    item_page: usize,
    operator_page: usize,
}

impl Library {
    pub(super) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            overview: None,
            tab: Tab::default(),
            edit: Edit::default(),
            name: input(window, cx, "输入新名称", String::new()),
            notice: None,
            catalog_path: None,
            catalog: DisplayCatalog::default(),
            item_query: input(window, cx, "搜索物品名称或 ID", String::new()),
            operator_query: input(window, cx, "搜索干员名称或 ID", String::new()),
            operator_phase: None,
            item_page: 0,
            operator_page: 0,
        }
    }
    pub(super) fn observe(&self, cx: &mut Context<Desktop>) {
        for (tab, field) in [
            (Tab::Items, &self.item_query),
            (Tab::Operators, &self.operator_query),
        ] {
            cx.subscribe(field, move |ui, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    ui.saves.library.set_detail_page(tab, 0);
                    cx.notify();
                }
            })
            .detach();
        }
    }

    fn set_detail_page(&mut self, tab: Tab, page: usize) {
        match tab {
            Tab::Items => self.item_page = page,
            Tab::Operators => self.operator_page = page,
            _ => {}
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.overview = None;
        self.item_page = 0;
        self.operator_page = 0;
    }
}

#[derive(Default, Deserialize)]
struct DisplayCatalog {
    items: std::collections::BTreeMap<String, String>,
    #[serde(default, rename = "itemIcons")]
    item_icons: std::collections::BTreeMap<String, String>,
    operators: std::collections::BTreeMap<String, String>,
}

fn label<'a>(catalog: &'a std::collections::BTreeMap<String, String>, id: &'a str) -> &'a str {
    catalog.get(id).map_or(id, String::as_str)
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Overview {
    found: bool,
    source: String,
    name: Option<String>,
    level: Option<i64>,
    exp: Option<i64>,
    gold: Option<i64>,
    orundum: Option<i64>,
    ap: Option<i64>,
    max_ap: Option<i64>,
    social_point: Option<i64>,
    recruit_license: Option<i64>,
    stage: Option<String>,
    operator_count: Option<usize>,
    #[serde(default)]
    operators: Vec<Operator>,
    items: Option<Vec<Item>>,
    squads: Option<Vec<Squad>>,
    #[serde(default)]
    squad_defaults: bool,
}

#[derive(Deserialize)]
struct Operator {
    id: String,
    level: Option<i64>,
    phase: Option<i64>,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    count: i64,
}

#[derive(Deserialize)]
struct Squad {
    id: String,
    name: Option<String>,
    members: Vec<Option<String>>,
}

const DETAIL_PAGE_SIZE: usize = 48;

fn matches_query(query: &str, id: &str, name: &str) -> bool {
    query
        .split_whitespace()
        .all(|word| id.to_lowercase().contains(word) || name.to_lowercase().contains(word))
}

fn page_bounds(page: usize, matches: usize) -> (usize, usize) {
    let pages = matches.div_ceil(DETAIL_PAGE_SIZE).max(1);
    (page.min(pages - 1), pages)
}

fn number(value: Option<i64>) -> String {
    value.map_or_else(|| "—".into(), |n| n.to_string())
}

impl Desktop {
    pub(crate) fn open_save_overview(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::SaveLibrary {
            self.saves.library.edit = Edit::None;
            self.saves.library.notice = None;
            self.navigate(Page::SaveLibrary, cx);
            self.read_save_overview(cx);
        }
    }

    fn edit_profiles(
        &mut self,
        cx: &mut Context<Self>,
        action: impl FnOnce(&mut Profiles, &std::path::Path) -> anyhow::Result<()>,
    ) {
        if self.tasks.busy() || self.service.is_some() || self.profile_error.is_some() {
            return;
        }
        let before = self.profiles.active().id.clone();
        match self
            .profiles
            .update(&self.repo, |profiles| action(profiles, &self.repo))
        {
            Ok(()) => {
                self.saves.library.edit = Edit::None;
                self.saves.library.notice = None;
                if before != self.profiles.active().id {
                    self.saves.invalidate_preview();
                    self.read_save_overview(cx);
                }
            }
            Err(err) => self.saves.library.notice = Some(format!("{err:#}")),
        }
        cx.notify();
    }

    fn load_save_display_catalog(&mut self, cx: &mut Context<Self>) {
        let Ok(package) = self.release().map(|r| r.package.clone()) else {
            return;
        };
        if self.saves.library.catalog_path.as_ref() == Some(&package) {
            return;
        }
        self.saves.library.catalog_path = Some(package.clone());
        self.saves.library.catalog = DisplayCatalog::default();
        let Ok(mut cmd) = backend::tool_command(&self.repo, "server", &["tmp", "gpui-build"])
        else {
            return;
        };
        cmd.arg("--save-display-catalog").arg(path_text(&package));
        let task = cx.background_executor().spawn(async move {
            let output = cmd.output().ok()?;
            if !output.status.success() || output.stdout.len() > 4 * 1024 * 1024 {
                return None;
            }
            serde_json::from_slice::<DisplayCatalog>(&output.stdout).ok()
        });
        cx.spawn(async move |weak, cx| {
            if let Some(catalog) = task.await {
                let _ = weak.update(cx, |ui, cx| {
                    if ui.saves.library.catalog_path.as_ref() == Some(&package) {
                        ui.saves.library.catalog = catalog;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn read_save_overview(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy()
            || self.page != Page::SaveLibrary
            || self.profile_error.is_some()
            || self.service.as_ref().is_some_and(|s| s.stopping)
        {
            return;
        }
        self.load_save_display_catalog(cx);
        self.saves.library.overview = None;
        let cmd = (|| {
            let mut cmd = if let Some(service) = &self.service {
                let mut cmd = backend::desktop_script(&self.repo, "gpui/save-overview.ps1")?;
                cmd.arg("-ServiceId")
                    .arg(service.id().to_string())
                    .arg("-ManagePort")
                    .arg(service.manage_port.to_string())
                    .arg("-ServiceWork")
                    .arg(path_text(&service.work));
                cmd
            } else {
                let slot = self.profiles.active();
                if slot.template.maxed() && !slot.work_dir(&self.repo).try_exists()? {
                    let mut cmd =
                        backend::tool_command(&self.repo, "server", &["tmp", "gpui-build"])?;
                    cmd.arg("--preview-maxed-save")
                        .arg(path_text(&self.release()?.package));
                    return Ok(Some(TaskCommand::json(
                        cmd,
                        backend::report_dir(&self.repo, "save-template")?,
                        Report::OnSuccess(Self::apply_save_overview),
                    )));
                }
                let path = self.profiles.active().snapshot_path(&self.repo);
                if !path.try_exists()? {
                    self.saves.library.overview = Some(Overview::default());
                    cx.notify();
                    return Ok(None);
                }
                let verified = backend::local(&path_text(&path))?;
                anyhow::ensure!(
                    verified == path && verified.is_file(),
                    "存档路径指向其他位置"
                );
                let mut cmd = backend::tool_command(&self.repo, "server", &["tmp", "gpui-build"])?;
                cmd.arg("--inspect-save-snapshot").arg(path_text(&verified));
                cmd
            };
            cmd.current_dir(&self.repo);
            Ok(Some(TaskCommand::json(
                cmd,
                backend::report_dir(&self.repo, "save-overview")?,
                Report::OnSuccess(Self::apply_save_overview),
            )))
        })();
        match cmd {
            Ok(None) => {}
            Ok(Some(command)) => self.start_task(Ok(command), cx),
            Err(error) => self.start_task(Err(error), cx),
        }
    }

    fn apply_save_overview(&mut self, result: &Value) -> anyhow::Result<Vec<String>> {
        let overview: Overview = serde_json::from_value(result.clone())?;
        let info = if overview.source == "template" {
            "满配开局预览已生成，尚未写入存档"
        } else if overview.found {
            "存档已读取"
        } else {
            "新存档 · 尚未开始"
        };
        if self.page == Page::SaveLibrary {
            self.saves.library.overview = Some(overview);
        }
        Ok(vec![info.into()])
    }

    fn render_library_editor(&self, can_edit: bool, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let lib = &self.saves.library;
        let selected = self.profiles.active();
        let panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(p.surface);
        let content =
            match lib.edit {
                Edit::None => return div(),
                Edit::Add => panel.child("选择新存档的开局模板").child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            button("save-new-normal", "普通开局", false, can_edit).on_click(
                                cx.listener(|ui, _, _, cx| {
                                    ui.edit_profiles(cx, |p, repo| p.create(repo, Template::Normal))
                                }),
                            ),
                        )
                        .child(
                            button("save-new-maxed", "满配测试开局", false, can_edit).on_click(
                                cx.listener(|ui, _, _, cx| {
                                    ui.edit_profiles(cx, |p, repo| p.create(repo, Template::Maxed))
                                }),
                            ),
                        ),
                ),
                Edit::Rename => panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(div().flex_1().min_w(px(145.)).child(Input::new(&lib.name)))
                        .child(
                            button("save-catalog-rename-apply", "保存名称", true, can_edit)
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    let name = ui.saves.library.name.read(cx).value().to_string();
                                    ui.edit_profiles(cx, |p, _| p.rename_active(&name));
                                })),
                        ),
                ),
                Edit::Trash => panel
                    .child(format!(
                        "将「{}」移入回收区？存档文件会保留。",
                        selected.name
                    ))
                    .child(
                        button(
                            "save-catalog-trash-apply",
                            "确认移入回收区",
                            false,
                            can_edit,
                        )
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.edit_profiles(cx, |p, repo| p.trash_active(repo))
                        })),
                    ),
                Edit::Recycle => panel
                    .child("回收区")
                    .when(!self.profiles.slots.iter().any(|s| s.removed), |d| {
                        d.child("回收区为空。")
                    })
                    .child(
                        div()
                            .id("save-recycle-rows")
                            .max_h(px(90.))
                            .overflow_y_scroll()
                            .children(self.profiles.slots.iter().filter(|s| s.removed).map(
                                |slot| {
                                    let id = slot.id.clone();
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(div().text_sm().child(slot.name.clone()))
                                        .child(
                                            Button::new(gpui::SharedString::from(format!(
                                                "restore-{id}"
                                            )))
                                            .label("恢复")
                                            .disabled(!can_edit)
                                            .on_click(cx.listener(move |ui, _, _, cx| {
                                                ui.edit_profiles(cx, |p, _| p.restore(&id))
                                            })),
                                        )
                                },
                            )),
                    ),
            };
        content.child(div().flex().child(
            button("save-catalog-edit-cancel", "收起", false, true).on_click(cx.listener(
                |ui, _, _, cx| {
                    ui.saves.library.edit = Edit::None;
                    ui.saves.library.notice = None;
                    cx.notify();
                },
            )),
        ))
    }

    pub(crate) fn render_save_library(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        if let Some(error) = &self.profile_error {
            return card(cx, "无法打开存档库", error.clone());
        }
        let busy = self.tasks.busy();
        let stopping = self.service.as_ref().is_some_and(|s| s.stopping);
        let can_edit = !busy && self.service.is_none();
        let active = self.profiles.active();
        let lib = &self.saves.library;
        let chooser = div()
            .id("save-catalog-slots")
            .max_h(px(88.))
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(
                self.profiles
                    .slots
                    .iter()
                    .filter(|s| !s.removed)
                    .map(|slot| {
                        let selected = active.id == slot.id;
                        let id = slot.id.clone();
                        Button::new(gpui::SharedString::from(format!("choose-{id}")))
                            .disabled(!can_edit || selected)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(glyph(
                                        if slot.template.maxed() {
                                            "game-ui/battle.svg"
                                        } else {
                                            "game-ui/save.svg"
                                        },
                                        p.accent,
                                        19.,
                                    ))
                                    .child(format!(
                                        "{}{}",
                                        if selected { "当前 · " } else { "" },
                                        slot.name
                                    )),
                            )
                            .when(selected, |b| b.primary())
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.edit_profiles(cx, |p, _| p.select(&id))
                            }))
                    }),
            );
        let actions = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                button("save-catalog-back", "返回开始游戏", true, true)
                    .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Launch, cx))),
            )
            .child(
                button("save-catalog-refresh", "刷新", false, !busy && !stopping)
                    .on_click(cx.listener(|ui, _, _, cx| ui.read_save_overview(cx))),
            )
            .child(
                button("save-catalog-backups", "备份与导入", false, !busy)
                    .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Backups, cx))),
            )
            .when(self.service.is_some() && !stopping, |d| {
                d.child(
                    button("save-catalog-stop", "正常停服", false, !busy)
                        .on_click(cx.listener(|ui, _, _, cx| ui.local_service(cx))),
                )
            });
        let mutations = div().flex().flex_wrap().gap_2().children(
            [
                ("save-catalog-add", "＋ 新建", Edit::Add),
                ("save-catalog-rename", "重命名", Edit::Rename),
                ("save-catalog-trash", "删除…", Edit::Trash),
                ("save-catalog-recycle", "回收区", Edit::Recycle),
            ]
            .map(|(id, label, edit)| {
                button(id, label, false, can_edit || edit == Edit::Recycle).on_click(cx.listener(
                    move |ui, _, win, cx| {
                        if edit == Edit::Rename {
                            let name = ui.profiles.active().name.clone();
                            ui.saves
                                .library
                                .name
                                .update(cx, |inpt, cx| inpt.set_value(name, win, cx));
                        }
                        ui.saves.library.notice = None;
                        ui.saves.library.edit = if ui.saves.library.edit == edit {
                            Edit::None
                        } else {
                            edit
                        };
                        cx.notify();
                    },
                ))
            }),
        );
        div()
            .flex()
            .flex_col()
            .h_full()
            .min_h(px(0.))
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(glyph("game-ui/save.svg", p.accent, 30.))
                    .child(div().text_xl().child("存档")),
            )
            .child(actions)
            .child(chooser)
            .child(mutations)
            .when(self.service.is_some(), |d| {
                d.child(div().text_sm().text_color(p.muted).child(if stopping {
                    "正在保存进度并停服…"
                } else {
                    "游戏连接着这个存档。停服后才能切换或整理。"
                }))
            })
            .when_some(lib.notice.as_ref(), |d, msg| {
                d.child(div().text_sm().text_color(p.danger).child(msg.clone()))
            })
            .child(self.render_library_editor(can_edit, cx))
            .child(
                div().flex().flex_wrap().gap_2().children(
                    [
                        (Tab::Status, "save-status", "概览"),
                        (Tab::Items, "save-items", "仓库"),
                        (Tab::Operators, "save-operators", "干员"),
                        (Tab::Squads, "save-squads", "编队"),
                    ]
                    .map(|(tab, id, title)| {
                        button(id, title, lib.tab == tab, true).on_click(cx.listener(
                            move |ui, _, _, cx| {
                                ui.saves.library.tab = tab;
                                cx.notify();
                            },
                        ))
                    }),
                ),
            )
            .child(
                div()
                    .id(("save-detail", lib.tab as usize))
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .child(self.render_save_detail(cx)),
            )
    }

    fn save_page_controls(
        &self,
        tab: Tab,
        page: usize,
        pages: usize,
        count: usize,
        total: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .child(div().flex_1().text_sm().child(if pages > 1 {
                format!("{count} / {total} · 第 {} / {pages} 页", page + 1)
            } else {
                format!("{count} / {total}")
            }))
            .when(pages > 1, |row| {
                row.child(
                    button("save-detail-prev", "上一页", false, page > 0).on_click(cx.listener(
                        move |ui, _, _, cx| {
                            ui.saves
                                .library
                                .set_detail_page(tab, page.saturating_sub(1));
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button("save-detail-next", "下一页", false, page + 1 < pages).on_click(
                        cx.listener(move |ui, _, _, cx| {
                            ui.saves
                                .library
                                .set_detail_page(tab, (page + 1).min(pages - 1));
                            cx.notify();
                        }),
                    ),
                )
            })
    }

    fn render_save_detail(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let lib = &self.saves.library;
        let Some(v) = &lib.overview else {
            let relevant = self.tasks.origin == Some(Page::SaveLibrary);
            return card(
                cx,
                "存档内容",
                if relevant && self.tasks.busy() {
                    "正在读取…".to_owned()
                } else if relevant && !self.tasks.status.is_empty() {
                    self.tasks.status.clone()
                } else {
                    "点「刷新」读取当前存档。".into()
                },
            );
        };
        if !v.found {
            return card(cx, "尚未开始", "此档暂无玩家进度。开始游戏后会在此显示。");
        }
        let source = match v.source.as_str() {
            "live" => "实时 · 只读",
            "template" => "满配开局预览 · 首次启动才会写入存档",
            _ => "上次保存 · 只读",
        };
        match lib.tab {
            Tab::Status => card(
                cx,
                v.name.clone().unwrap_or_else(|| "本机玩家".into()),
                source,
            )
            .child(div().flex().flex_wrap().gap_2().children([
                badge(p, "等级", number(v.level), p.accent),
                badge(p, "经验", number(v.exp), p.text),
                badge(
                    p,
                    "主线进度",
                    v.stage.clone().unwrap_or_else(|| "—".into()),
                    p.text,
                ),
                badge(
                    p,
                    "理智",
                    format!("{} / {}", number(v.ap), number(v.max_ap)),
                    p.text,
                ),
                badge(p, "龙门币", number(v.gold), p.text),
                badge(p, "合成玉", number(v.orundum), p.text),
                badge(p, "信用", number(v.social_point), p.text),
                badge(p, "招聘许可", number(v.recruit_license), p.text),
            ])),
            Tab::Items => {
                let query = lib.item_query.read(cx).value().to_lowercase();
                let items = v.items.as_deref().unwrap_or_default();
                let matches: Vec<_> = items
                    .iter()
                    .filter(|item| {
                        matches_query(&query, &item.id, label(&lib.catalog.items, &item.id))
                    })
                    .collect();
                let (page, pages) = page_bounds(lib.item_page, matches.len());
                card(cx, "仓库", source)
                    .child(Input::new(&lib.item_query))
                    .child(self.save_page_controls(
                        Tab::Items,
                        page,
                        pages,
                        matches.len(),
                        items.len(),
                        cx,
                    ))
                    .child(if matches.is_empty() {
                        div().child(if v.items.is_none() {
                            "暂无可读的仓库数据。"
                        } else if items.is_empty() {
                            "暂无库存物品。"
                        } else {
                            "没有符合筛选条件的物品。"
                        })
                    } else {
                        div().flex().flex_wrap().gap_2().children(
                            matches
                                .into_iter()
                                .skip(page * DETAIL_PAGE_SIZE)
                                .take(DETAIL_PAGE_SIZE)
                                .map(|i| {
                                    let icon = label(&lib.catalog.item_icons, &i.id);
                                    let preview = self.item_art(icon).or_else(|| {
                                        (icon != i.id).then(|| self.item_art(&i.id)).flatten()
                                    });
                                    div()
                                        .w(px(192.))
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .p_2()
                                        .rounded_md()
                                        .bg(p.surface)
                                        .child(
                                            div()
                                                .w(px(34.))
                                                .h(px(34.))
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(match preview {
                                                    Some(image) => div().size_full().child(
                                                        gpui::img(image)
                                                            .size_full()
                                                            .object_fit(gpui::ObjectFit::Contain),
                                                    ),
                                                    None => div().child(glyph(
                                                        "game-ui/base.svg",
                                                        p.accent,
                                                        18.,
                                                    )),
                                                }),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .child(div().text_sm().truncate().child(
                                                    label(&lib.catalog.items, &i.id).to_owned(),
                                                ))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(p.muted)
                                                        .child(format!("×{}", i.count)),
                                                ),
                                        )
                                }),
                        )
                    })
            }
            Tab::Operators => {
                let query = lib.operator_query.read(cx).value().to_lowercase();
                let matches: Vec<_> = v
                    .operators
                    .iter()
                    .filter(|op| {
                        lib.operator_phase
                            .is_none_or(|phase| op.phase == Some(phase))
                            && matches_query(&query, &op.id, label(&lib.catalog.operators, &op.id))
                    })
                    .collect();
                let (page, pages) = page_bounds(lib.operator_page, matches.len());
                card(cx, "干员", source)
                    .child(Input::new(&lib.operator_query))
                    .child(
                        div().flex().flex_wrap().gap_2().children(
                            [
                                (None, "全部"),
                                (Some(0), "未精英"),
                                (Some(1), "精英一"),
                                (Some(2), "精英二"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(index, (phase, name))| {
                                Button::new(("operator-phase", index))
                                    .label(name)
                                    .when(lib.operator_phase == phase, |button| button.primary())
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.saves.library.operator_phase = phase;
                                        ui.saves.library.operator_page = 0;
                                        cx.notify();
                                    }))
                            }),
                        ),
                    )
                    .child(self.save_page_controls(
                        Tab::Operators,
                        page,
                        pages,
                        matches.len(),
                        v.operator_count.unwrap_or(v.operators.len()),
                        cx,
                    ))
                    .child(if matches.is_empty() {
                        div().child(if v.operator_count == Some(0) {
                            "尚无干员。"
                        } else if v.operators.is_empty() {
                            "暂无可读的干员数据。"
                        } else {
                            "没有符合筛选条件的干员。"
                        })
                    } else {
                        div().flex().flex_wrap().gap_2().children(
                            matches
                                .into_iter()
                                .skip(page * DETAIL_PAGE_SIZE)
                                .take(DETAIL_PAGE_SIZE)
                                .map(|op| {
                                    div()
                                        .w(px(158.))
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .p_2()
                                        .rounded_md()
                                        .bg(p.surface)
                                        .child(crate::game_ui::operator_thumb(
                                            self.operator_art(&op.id, op.phase),
                                            p,
                                            38.,
                                        ))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div().truncate().child(
                                                        label(&lib.catalog.operators, &op.id)
                                                            .to_owned(),
                                                    ),
                                                )
                                                .child(div().text_xs().text_color(p.muted).child(
                                                    format!(
                                                        "精英 {} · Lv.{}",
                                                        number(op.phase),
                                                        number(op.level)
                                                    ),
                                                )),
                                        )
                                }),
                        )
                    })
            }
            Tab::Squads => card(
                cx,
                "编队",
                if v.squad_defaults {
                    "空编队预览 · 下次启动本机服务时初始化"
                } else {
                    source
                },
            )
            .child(match &v.squads {
                Some(squads) if squads.is_empty() => div()
                    .child("旧档还未初始化编队。重新启动本机服务会补齐空编队，不会替换已有成员。"),
                Some(squads) => {
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(squads.iter().map(|squad| {
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .p_2()
                                .rounded_md()
                                .bg(p.surface)
                                .child(
                                    div().text_sm().child(
                                        squad
                                            .name
                                            .as_ref()
                                            .filter(|n| !n.is_empty())
                                            .cloned()
                                            .unwrap_or_else(|| match squad.id.parse::<u32>() {
                                                Ok(id @ 0..=3) => format!("编队 {}", id + 1),
                                                _ => format!("编队 {}", squad.id),
                                            }),
                                    ),
                                )
                                .child(div().flex().flex_wrap().gap_1().children(
                                    squad.members.iter().enumerate().map(|(index, member)| {
                                        div()
                                            .p_1()
                                            .rounded_md()
                                            .bg(p.panel)
                                            .text_sm()
                                            .text_color(if member.is_some() {
                                                p.text
                                            } else {
                                                p.muted
                                            })
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .when_some(member.as_deref(), |tile, id| {
                                                tile.child(crate::game_ui::operator_thumb(
                                                    self.operator_art(id, None),
                                                    p,
                                                    26.,
                                                ))
                                            })
                                            .child(format!(
                                                "{:02} {}",
                                                index + 1,
                                                member
                                                    .as_deref()
                                                    .map(|id| label(&lib.catalog.operators, id))
                                                    .unwrap_or("空位")
                                            ))
                                    }),
                                ))
                        }))
                }
                None => div().child("暂无可读的编队数据；可停服后重读快照。"),
            }),
        }
    }
}
