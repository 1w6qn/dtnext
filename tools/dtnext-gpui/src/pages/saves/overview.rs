mod details;
mod squads;
mod rogue;
mod base;
mod stronghold;

use gpui::{
    App, Context, Div, Entity, InteractiveElement, ParentElement, StatefulInteractiveElement,
    Styled, StyledImage, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Desktop, Field, Page, backend,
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
    DrawHistory,
    Replays,
    Shop,
    Rogue,
    Base,
    Stronghold,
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
    draw_query: Entity<InputState>,
    draw_page: usize,
    item_kind: Option<String>,
    profession: Option<String>,
    branch: Option<String>,
    sort: OperatorSort,
    ascending: bool,
    squad_query: Entity<InputState>,
    squad_picker_page: usize,
    squad_draft: Option<SquadDraft>,
    replay_query: Entity<InputState>,
    replay_page: usize,
    replay_journal: Option<String>,
    operator_detail: Option<u64>,
    shop_filter: Option<String>,
    shop_page: usize,
    rogue: rogue::RogueView,
    base: base::BaseView,
    stronghold: stronghold::StrongholdView,
    stronghold_value: Entity<InputState>,
}

impl Library {
    pub(super) fn stage_choices(&self, query: &str) -> Vec<crate::search_select::Candidate> {
        use crate::search_select::{Candidate, matches};
        self.catalog.stage_names.iter()
            .filter(|(id, title)| matches(query, id, title))
            .take(128)
            .map(|(id, title)| Candidate::new(id.clone(), format!("{title} · {id}")))
            .collect()
    }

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
            draw_query: input(window, cx, "搜索卡池或干员", String::new()),
            draw_page: 0,
            item_kind: None,
            profession: None,
            branch: None,
            sort: OperatorSort::default(),
            ascending: false,
            squad_query: input(window, cx, "搜索已拥有的干员", String::new()),
            squad_picker_page: 0,
            squad_draft: None,
            replay_query: input(window, cx, "搜索关卡", String::new()),
            replay_page: 0,
            replay_journal: None,
            operator_detail: None,
            shop_filter: None,
            shop_page: 0,
            rogue: rogue::RogueView::default(),
            base: base::BaseView::default(),
            stronghold: stronghold::StrongholdView::default(),
            stronghold_value: input(window, cx, "输入数值", String::new()),
        }
    }
    pub(super) fn observe(&self, cx: &mut Context<Desktop>) {
        for (tab, field) in [
            (Tab::Items, &self.item_query),
            (Tab::Operators, &self.operator_query),
            (Tab::DrawHistory, &self.draw_query),
            (Tab::Replays, &self.replay_query),
        ] {
            cx.subscribe(field, move |ui, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    ui.saves.library.set_detail_page(tab, 0);
                    cx.notify();
                }
            })
            .detach();
        }
        cx.subscribe(&self.stronghold_value, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        }).detach();
        cx.subscribe(&self.squad_query, |ui, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                ui.saves.library.squad_picker_page = 0;
                cx.notify();
            }
        })
        .detach();
    }

    fn set_detail_page(&mut self, tab: Tab, page: usize) {
        match tab {
            Tab::Items => self.item_page = page,
            Tab::Operators => self.operator_page = page,
            Tab::DrawHistory => self.draw_page = page,
            Tab::Replays => self.replay_page = page,
            Tab::Shop => self.shop_page = page,
            _ => {}
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.overview = None;
        self.item_page = 0;
        self.operator_page = 0;
        self.draw_page = 0;
        self.squad_draft = None;
        self.replay_journal = None;
        self.operator_detail = None;
        self.rogue = rogue::RogueView::default();
        self.base = base::BaseView::default();
        self.stronghold = stronghold::StrongholdView::default();
    }
}

#[derive(Default, Deserialize)]
struct DisplayCatalog {
    items: std::collections::BTreeMap<String, String>,
    #[serde(default, rename = "itemIcons")]
    item_icons: std::collections::BTreeMap<String, String>,
    operators: std::collections::BTreeMap<String, String>,
    #[serde(default, rename = "itemTypes")]
    item_types: std::collections::BTreeMap<String, String>,
    #[serde(default, rename = "operatorDetails")]
    operator_details: std::collections::BTreeMap<String, OperatorDetails>,
    #[serde(default, rename = "stageNames")]
    stage_names: std::collections::BTreeMap<String, String>,
    #[serde(default, rename = "skillNames")]
    skill_names: std::collections::BTreeMap<String, String>,
    #[serde(default, rename = "moduleNames")]
    module_names: std::collections::BTreeMap<String, String>,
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
    draw_history: Option<Vec<DrawBatch>>,
    replays: Option<Vec<SavedReplay>>,
    shop_status: Option<Value>,
    rogue: Option<rogue::Run>,
    building: Option<Value>,
    stronghold: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Operator {
    id: String,
    level: Option<i64>,
    phase: Option<i64>,
    instance_id: Option<u64>,
    current_tmpl: Option<String>,
    exp: Option<i64>,
    potential: Option<i64>,
    favor_point: Option<f64>,
    skill_level: Option<i64>,
    gain_time: Option<i64>,
    skin: Option<String>,
    current_equip: Option<String>,
    #[serde(default)]
    skills: Vec<OwnedSkill>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OwnedSkill {
    id: String,
    unlock: Option<bool>,
    specialize_level: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedReplay {
    stage_id: String,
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
    #[serde(rename = "memberInstances")]
    member_instances: Option<Vec<Option<u64>>>,
}

struct SquadDraft {
    id: String,
    original: Vec<Option<u64>>,
    slots: Vec<Option<u64>>,
    active: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DrawBatch {
    ts: i64,
    pool_id: String,
    pool_name: String,
    chars: Vec<DrawOperator>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DrawOperator {
    id: String,
    name: String,
    stars: Option<i64>,
    is_new: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct OperatorDetails {
    profession: Option<String>,
    branch: Option<String>,
    branch_name: Option<String>,
    stars: Option<i64>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum OperatorSort {
    Name,
    #[default]
    Rarity,
    Level,
    Phase,
    Potential,
    Trust,
    Skill,
    Acquired,
}
impl OperatorSort {
    const OPTIONS: [(Self, &'static str); 8] = [
        (Self::Name, "名称"),
        (Self::Rarity, "稀有度"),
        (Self::Level, "等级"),
        (Self::Phase, "精英阶段"),
        (Self::Potential, "潜能"),
        (Self::Trust, "信赖"),
        (Self::Skill, "技能等级"),
        (Self::Acquired, "获得时间"),
    ];
}

fn profession_name(key: &str) -> &str {
    match key {
        "PIONEER" => "先锋",
        "WARRIOR" => "近卫",
        "TANK" => "重装",
        "SNIPER" => "狙击",
        "CASTER" => "术师",
        "MEDIC" => "医疗",
        "SUPPORT" => "辅助",
        "SPECIAL" => "特种",
        _ => key,
    }
}

fn optional_order<T: Ord>(a: Option<T>, b: Option<T>, ascending: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (Some(a), Some(b)) => {
            if ascending {
                a.cmp(&b)
            } else {
                b.cmp(&a)
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn shop_name(key: &str) -> &str {
    match key {
        "LS" => "资质凭证区",
        "HS" => "高级凭证区",
        "CLASSIC" => "通用凭证区",
        "SOCIAL" => "信用交易所",
        "GP" => "组合包",
        "SKIN" => "时装商店",
        "FURNI" => "家具商店",
        "REP" => "情报凭证区",
        "EPGS" => "采购凭证区",
        "LMTGS" => "寻访数据契约区",
        "ES" => "额外商店",
        _ => key,
    }
}

fn item_kind(kind: &str) -> &'static str {
    match kind {
        "MATERIAL" => "养成素材",
        "CARD_EXP" | "SO_CHAR_EXP" => "作战记录",
        "AP_SUPPLY" | "AP_ITEM" | "AP_BASE" | "AP_GAMEPLAY" => "理智道具",
        "TKT_RECRUIT" | "TKT_INST_FIN" => "公招道具",
        "ITEM_PACK" | "GIFTPACKAGE_TKT" | "MATERIAL_ISSUE_VOUCHER" => "礼包与补给",
        _ if kind.contains("GACHA") || kind.starts_with("CLASSIC_FES_PICK") => "寻访道具",
        _ if kind.starts_with("ACTIVITY_")
            || kind.ends_with("_COIN")
            || kind.starts_with("RETURN_") =>
        {
            "活动与代币"
        }
        _ if kind.starts_with("VOUCHER_") || kind.starts_with("OPTIONAL_VOUCHER") => "兑换券",
        _ => "其他",
    }
}

fn picker<T: Clone + PartialEq + 'static>(
    id: &'static str,
    label: String,
    choices: Vec<(T, String)>,
    selected: T,
    cx: &Context<Desktop>,
    set: impl Fn(&mut Library, T) + Clone + 'static,
) -> impl gpui::IntoElement {
    let owner = cx.weak_entity();
    Button::new(id)
        .label(label)
        .dropdown_menu(move |mut menu, _, _| {
            for (value, title) in &choices {
                let (owner, set, value) = (owner.clone(), set.clone(), value.clone());
                menu = menu.item(
                    PopupMenuItem::new(title.clone())
                        .checked(value == selected)
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |ui, cx| {
                                set(&mut ui.saves.library, value.clone());
                                cx.notify();
                            });
                        }),
                );
            }
            menu
        })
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

    pub(crate) fn load_save_display_catalog(&mut self, cx: &mut Context<Self>) {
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
        self.saves.library.stronghold.reset_editor();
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
                    ).with_read_timeout(std::time::Duration::from_secs(12))));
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
            ).with_read_timeout(std::time::Duration::from_secs(12))))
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
                                    ))
                                    .when(slot.official_origin("1").is_some(), |row|
                                        row.child(div().text_xs().child("官服导入"))),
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
                button("save-catalog-back", "返回开始游戏", false, true)
                    .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Launch, cx))),
            )
            .child(
                button("save-catalog-refresh", "刷新存档", true, !busy && !stopping)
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
            .w_full()
            .min_w(px(0.))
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
            .when_some(active.official_origin("1"), |page, uid| {
                page.child(div().flex().flex_wrap().gap_2().items_center()
                    .child(div().text_sm().text_color(p.accent).child(format!(
                        "官服导入 · 独立副本 · 来源 UID {}", crate::pages::official::masked_uid(uid))))
                    .child(button("save-official-source", "前往官服账号", false, true)
                        .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Official, cx)))))
            })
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
                        (Tab::DrawHistory, "save-draw-history", "寻访记录"),
                        (Tab::Replays, "save-replays", "录像"),
                        (Tab::Shop, "save-shop", "商店"),
                        (Tab::Rogue, "save-rogue", "集成战略"),
                        (Tab::Base, "save-base", "基建"),
                        (Tab::Stronghold, "save-stronghold", "卫戍协议"),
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
                    .w_full()
                    .min_w(px(0.))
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
                    "正在读取存档…".to_owned()
                } else if relevant && !self.tasks.status.is_empty() {
                    self.tasks.status.clone()
                } else {
                    "点「刷新存档」读取当前存档。".into()
                },
            );
        };
        if !v.found {
            return card(cx, "尚未开始", "此档暂无玩家进度。开始游戏后会在此显示。");
        }
        let source = match v.source.as_str() {
            "live" => "本机服务 · 刷新后更新",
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
                let Some(items) = v.items.as_deref() else {
                    return card(cx, "仓库暂不可读", "点「刷新存档」重试；停服后可以查看最近保存的快照。");
                };
                if items.is_empty() {
                    return card(cx, "仓库为空", "此存档暂无库存物品。");
                }
                let matches: Vec<_> = items
                    .iter()
                    .filter(|item| {
                        lib.item_kind.as_deref().is_none_or(|kind| {
                            kind == item_kind(label(&lib.catalog.item_types, &item.id))
                        }) && matches_query(&query, &item.id, label(&lib.catalog.items, &item.id))
                    })
                    .collect();
                let (page, pages) = page_bounds(lib.item_page, matches.len());
                card(cx, "仓库", source)
                    .child(
                        div().flex().flex_col().items_start().gap_1()
                            .child(div().text_sm().text_color(p.muted).child("搜索物品"))
                            .child(
                                div().w(px(300.)).max_w_full().flex_none().child(
                                    Input::new(&lib.item_query).w(px(300.)).max_w_full().cleanable(true),
                                ),
                            ),
                    )
                    .child(div().flex().flex_wrap().gap_2().children(
                        std::iter::once(None)
                            .chain(items.iter()
                                .map(|item| item_kind(label(&lib.catalog.item_types, &item.id)))
                                .collect::<std::collections::BTreeSet<_>>()
                                .into_iter().map(Some))
                            .enumerate()
                            .map(|(index, kind)| {
                                let pick = Button::new(("save-item-kind", index))
                                    .label(kind.unwrap_or("全部种类"));
                                let pick = if lib.item_kind.as_deref() == kind { pick.primary() } else { pick };
                                pick.on_click(cx.listener(move |ui, _, _, cx| {
                                    let lib = &mut ui.saves.library;
                                    lib.item_kind = kind.map(str::to_owned);
                                    lib.item_page = 0;
                                    cx.notify();
                                }))
                            }),
                    ))
                    .child(self.save_page_controls(
                        Tab::Items,
                        page,
                        pages,
                        matches.len(),
                        items.len(),
                        cx,
                    ))
                    .child(if matches.is_empty() {
                        div().child("没有符合筛选条件的物品。")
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
                                                .child(div().text_sm().child(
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
                if v.operator_count.is_none() && v.operators.is_empty() {
                    return card(cx, "干员暂不可读", "点「刷新存档」重试；停服后可以查看最近保存的快照。");
                }
                if v.operators.is_empty() {
                    return card(cx, "尚无干员", "获得干员后会在这里显示。");
                }
                if let Some(op) = lib
                    .operator_detail
                    .and_then(|id| v.operators.iter().find(|op| op.instance_id == Some(id)))
                {
                    return self.render_operator_info(op, source, cx);
                }
                let query = lib.operator_query.read(cx).value().to_lowercase();
                let details = |op: &Operator| {
                    op.current_tmpl
                        .as_deref()
                        .and_then(|id| lib.catalog.operator_details.get(id))
                        .or_else(|| lib.catalog.operator_details.get(&op.id))
                };
                let profession_options: Vec<_> = std::iter::once((None, "全部职业".into()))
                    .chain(
                        v.operators
                            .iter()
                            .filter_map(|op| details(op)?.profession.as_deref())
                            .collect::<std::collections::BTreeSet<_>>()
                            .into_iter()
                            .map(|kind| (Some(kind.to_owned()), profession_name(kind).to_owned())),
                    )
                    .collect();
                let branches: std::collections::BTreeMap<_, _> = v
                    .operators
                    .iter()
                    .filter_map(|op| {
                        let d = details(op)?;
                        if !lib
                            .profession
                            .as_deref()
                            .is_none_or(|kind| d.profession.as_deref() == Some(kind))
                        {
                            return None;
                        }
                        let key = d.branch.as_deref()?;
                        Some((key, d.branch_name.as_deref().unwrap_or(key)))
                    })
                    .collect();
                let branch_options = std::iter::once((None, "全部子职业".to_owned()))
                    .chain(
                        branches
                            .iter()
                            .map(|(&id, &name)| (Some(id.to_owned()), name.to_owned())),
                    )
                    .collect();
                let mut matches: Vec<_> = v
                    .operators
                    .iter()
                    .filter(|op| {
                        let d = details(op);
                        lib.operator_phase
                            .is_none_or(|phase| op.phase == Some(phase))
                            && lib.profession.as_deref().is_none_or(|key| {
                                d.and_then(|d| d.profession.as_deref()) == Some(key)
                            })
                            && lib
                                .branch
                                .as_deref()
                                .is_none_or(|key| d.and_then(|d| d.branch.as_deref()) == Some(key))
                            && matches_query(&query, &op.id, label(&lib.catalog.operators, &op.id))
                    })
                    .collect();
                matches.sort_by(|a, b| {
                    let name = || {
                        label(&lib.catalog.operators, &a.id)
                            .cmp(label(&lib.catalog.operators, &b.id))
                    };
                    let order = match lib.sort {
                        OperatorSort::Name => {
                            if lib.ascending {
                                name()
                            } else {
                                name().reverse()
                            }
                        }
                        OperatorSort::Rarity => optional_order(
                            details(a).and_then(|d| d.stars),
                            details(b).and_then(|d| d.stars),
                            lib.ascending,
                        ),
                        OperatorSort::Level => optional_order(
                            a.level.map(|lv| (lv, a.exp.unwrap_or(0))),
                            b.level.map(|lv| (lv, b.exp.unwrap_or(0))),
                            lib.ascending,
                        ),
                        OperatorSort::Phase => optional_order(
                            a.phase.map(|phase| (phase, a.level.unwrap_or(0))),
                            b.phase.map(|phase| (phase, b.level.unwrap_or(0))),
                            lib.ascending,
                        ),
                        OperatorSort::Potential => {
                            optional_order(a.potential, b.potential, lib.ascending)
                        }
                        OperatorSort::Trust => optional_order(
                            a.favor_point.map(|n| (n * 1000.0) as i64),
                            b.favor_point.map(|n| (n * 1000.0) as i64),
                            lib.ascending,
                        ),
                        OperatorSort::Skill => {
                            optional_order(a.skill_level, b.skill_level, lib.ascending)
                        }
                        OperatorSort::Acquired => {
                            optional_order(a.gain_time, b.gain_time, lib.ascending)
                        }
                    };
                    order
                        .then_with(name)
                        .then_with(|| a.id.cmp(&b.id))
                        .then_with(|| a.instance_id.cmp(&b.instance_id))
                });
                let (page, pages) = page_bounds(lib.operator_page, matches.len());
                card(cx, "干员", source)
                    .child(
                        div()
                            .w_full()
                            .child(Input::new(&lib.operator_query).w_full()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(picker(
                                "operator-profession",
                                format!(
                                    "职业：{} ▾",
                                    lib.profession
                                        .as_deref()
                                        .map(profession_name)
                                        .unwrap_or("全部")
                                ),
                                profession_options,
                                lib.profession.clone(),
                                cx,
                                |lib, key| {
                                    lib.profession = key;
                                    lib.branch = None;
                                    lib.operator_page = 0;
                                },
                            ))
                            .child(picker(
                                "operator-subprofession",
                                format!(
                                    "子职业：{} ▾",
                                    lib.branch
                                        .as_deref()
                                        .map(|id| branches.get(id).copied().unwrap_or(id))
                                        .unwrap_or("全部")
                                ),
                                branch_options,
                                lib.branch.clone(),
                                cx,
                                |lib, key| {
                                    lib.branch = key;
                                    lib.operator_page = 0;
                                },
                            ))
                            .child(picker(
                                "operator-sort",
                                format!(
                                    "排序：{} ▾",
                                    OperatorSort::OPTIONS
                                        .iter()
                                        .find(|(value, _)| *value == lib.sort)
                                        .unwrap()
                                        .1
                                ),
                                OperatorSort::OPTIONS
                                    .map(|(value, name)| (value, name.to_owned()))
                                    .into(),
                                lib.sort,
                                cx,
                                |lib, sort| {
                                    lib.sort = sort;
                                    lib.ascending = sort == OperatorSort::Name;
                                    lib.operator_page = 0;
                                },
                            ))
                            .child(
                                button(
                                    "operator-sort-direction",
                                    if lib.ascending {
                                        "升序 ↑"
                                    } else {
                                        "降序 ↓"
                                    },
                                    false,
                                    true,
                                )
                                .on_click(cx.listener(
                                    |ui, _, _, cx| {
                                        ui.saves.library.ascending = !ui.saves.library.ascending;
                                        ui.saves.library.operator_page = 0;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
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
                                .enumerate()
                                .map(|(index, op)| {
                                    let instance = op.instance_id;
                                    Button::new(("save-operator-card", index))
                                        .min_h(px(58.))
                                        .h_auto()
                                        .tooltip(label(&lib.catalog.operators, &op.id).to_owned())
                                        .disabled(instance.is_none())
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            ui.saves.library.operator_detail = instance;
                                            cx.notify();
                                        }))
                                        .child(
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
                                                            div().child(
                                                                label(
                                                                    &lib.catalog.operators,
                                                                    &op.id,
                                                                )
                                                                .to_owned(),
                                                            ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(p.muted)
                                                                .child(format!(
                                                                    "精英 {} · Lv.{}",
                                                                    number(op.phase),
                                                                    number(op.level)
                                                                )),
                                                        ),
                                                ),
                                        )
                                }),
                        )
                    })
            }
            Tab::DrawHistory => {
                let panel = card(
                    cx,
                    "寻访记录",
                    "仅记录本机服升级后的成功寻访，最多保留最近 2,000 抽。",
                );
                let Some(history) = &v.draw_history else {
                    return panel.child(if v.source == "template" {
                        "尚未开始寻访。"
                    } else {
                        "未读到寻访记录；请使用新版服务并刷新。"
                    });
                };
                let query = lib.draw_query.read(cx).value().to_lowercase();
                let matches: Vec<_> = history
                    .iter()
                    .rev()
                    .filter(|entry| {
                        matches_query(&query, &entry.pool_id, &entry.pool_name)
                            || entry
                                .chars
                                .iter()
                                .any(|row| matches_query(&query, &row.id, &row.name))
                    })
                    .collect();
                let pages = matches.len().div_ceil(16).max(1);
                let page = lib.draw_page.min(pages - 1);
                panel
                    .child(div().w_full().child(Input::new(&lib.draw_query).w_full()))
                    .child(self.save_page_controls(
                        Tab::DrawHistory,
                        page,
                        pages,
                        matches.len(),
                        history.len(),
                        cx,
                    ))
                    .children(matches.is_empty().then(|| {
                        div().child(if history.is_empty() {
                            "本机服暂无已记录的寻访。"
                        } else {
                            "没有匹配的寻访记录。"
                        })
                    }))
                    .children(matches.into_iter().skip(page * 16).take(16).map(|entry| {
                        let time = chrono::DateTime::from_timestamp(entry.ts, 0)
                            .map(|ts| {
                                ts.with_timezone(&chrono::Local)
                                    .format("%Y-%m-%d %H:%M:%S")
                                    .to_string()
                            })
                            .unwrap_or_else(|| "时间未知".into());
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .p_2()
                            .rounded_md()
                            .bg(p.surface)
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(entry.pool_name.clone())
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(p.muted)
                                            .child(format!("{time} · {} 抽", entry.chars.len())),
                                    ),
                            )
                            .child(div().flex().flex_wrap().gap_2().children(
                                entry.chars.iter().map(|row| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(crate::game_ui::operator_thumb(
                                            self.operator_art(&row.id, None),
                                            p,
                                            25.,
                                        ))
                                        .child(div().text_sm().child(format!("{}{}{}", row.name,
                                        row.stars.map_or_else(String::new, |n| format!(" · {n}★")),
                                        if row.is_new { " · 新" } else { "" })))
                                }),
                            ))
                    }))
            }
            Tab::Squads => self.render_squad_overview(v, source, cx),
            Tab::Replays => self.render_saved_replays(v, source, cx),
            Tab::Shop => self.render_shop_status(v, source, cx),
            Tab::Rogue => self.render_rogue(v, source, cx),
            Tab::Base => self.render_base(v, source, cx),
            Tab::Stronghold => self.render_stronghold(v, source, cx),
        }
    }
}
