mod read_model;
use read_model::*;
mod details;
mod catalog_jobs;
mod replay_browser;
mod squad_edit;
mod squads;
mod rogue;
mod base;
mod stronghold;

use gpui::{
    App, Context, Div, Entity, InteractiveElement, ParentElement, StatefulInteractiveElement,
    ScrollHandle, Styled, StyledImage, Window, div, point, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    scroll::ScrollableElement,
};

use serde::Deserialize;
use serde_json::Value;
use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

use crate::{
    Desktop, Field, Page, backend,
    game_ui::glyph,
    input, path_text,
    reports::Report,
    save_profiles::{Profiles, Template},
    tasks::TaskCommand,
    visual::badge,
    window::{bounded_results, button, card, secondary_menu},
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
    source: Option<OverviewSource>,
    overview: Option<Overview>,
    list_cache: RefCell<ListCache>,
    tab: Tab,
    edit: Edit,
    name: Entity<InputState>,
    notice: Option<String>,
    catalog_jobs: catalog_jobs::CatalogJobs,
    overview_revision: u64,
    catalog_revision: u64,
    catalog: DisplayCatalog,
    item_query: Entity<InputState>,
    operator_query: Entity<InputState>,
    operator_phase: Option<i64>,
    item_page: usize,
    operator_page: usize,
    draw_query: Entity<InputState>,
    draw_page: usize,
    item_kind: Option<&'static str>,
    item_sort: ItemSort,
    item_scroll: ScrollHandle,
    profession: Option<String>,
    branch: Option<String>,
    sort: OperatorSort,
    ascending: bool,
    squad_query: Entity<InputState>,
    squad_picker_page: usize,
    squad_draft: Option<squad_edit::Draft>,
    squad_serial: u64,
    squad_notice: Option<&'static str>,
    replay_query: Entity<InputState>,
    replay_page: usize,
    replay_browser: replay_browser::Browser,
    operator_detail: Option<u64>,
    shop_filter: Option<String>,
    shop_page: usize,
    rogue: rogue::RogueView,
    base: base::BaseView,
    stronghold: stronghold::StrongholdView,
    stronghold_value: Entity<InputState>,
}

#[derive(PartialEq, Eq)]
struct OverviewSource {
    slot: String,
    package: Option<PathBuf>,
    service: Option<u32>,
}

impl Library {
    pub(super) fn stage_choices(&self, query: &str) -> Vec<crate::search_select::Candidate> {
        use crate::search_select::{Candidate, SearchQuery};
        let query = SearchQuery::new(query);
        self.catalog.stage_names.iter()
            .filter(|(id, title)| query.matches(id, title))
            .take(128)
            .map(|(id, title)| Candidate::new(id.clone(), format!("{title} · {id}")))
            .collect()
    }

    pub(super) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            source: None,
            overview: None,
            list_cache: RefCell::new(ListCache::default()),
            tab: Tab::default(),
            edit: Edit::default(),
            name: input(window, cx, "输入新名称", String::new()),
            notice: None,
            catalog_jobs: catalog_jobs::CatalogJobs::default(),
            overview_revision: 0,
            catalog_revision: 0,
            catalog: DisplayCatalog::default(),
            item_query: input(window, cx, "搜索物品名称或 ID", String::new()),
            operator_query: input(window, cx, "搜索干员名称或 ID", String::new()),
            operator_phase: None,
            item_page: 0,
            operator_page: 0,
            draw_query: input(window, cx, "搜索卡池或干员", String::new()),
            draw_page: 0,
            item_kind: None,
            item_sort: ItemSort::default(),
            item_scroll: ScrollHandle::new(),
            profession: None,
            branch: None,
            sort: OperatorSort::default(),
            ascending: false,
            squad_query: input(window, cx, "搜索已拥有的干员", String::new()),
            squad_picker_page: 0,
            squad_draft: None,
            squad_serial: 0,
            squad_notice: None,
            replay_query: input(window, cx, "查关卡、版本或录像编号", String::new()),
            replay_page: 0,
            replay_browser: replay_browser::Browser::default(),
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
            Tab::Items => {
                self.item_page = page;
                self.item_scroll.set_offset(point(px(0.), px(0.)));
            }
            Tab::Operators => self.operator_page = page,
            Tab::DrawHistory => self.draw_page = page,
            Tab::Replays => self.replay_page = page,
            Tab::Shop => self.shop_page = page,
            _ => {}
        }
    }

    fn display_revision(&self) -> (u64, u64) {
        (self.overview_revision, self.catalog_revision)
    }

    fn clear_catalog(&mut self) {
        self.catalog_revision = self.catalog_revision.wrapping_add(1);
        self.catalog = DisplayCatalog::default();
        self.list_cache.get_mut().clear();
        self.item_kind = None;
        self.profession = None;
        self.branch = None;
        self.set_detail_page(Tab::Items, 0);
        self.set_detail_page(Tab::Operators, 0);
    }

    fn clear_slot_filters(&mut self, window: &mut Window, cx: &mut Context<Desktop>) {
        self.item_kind = None;
        self.operator_phase = None;
        self.profession = None;
        self.branch = None;
        self.shop_filter = None;
        for query in [
            &self.item_query,
            &self.operator_query,
            &self.draw_query,
            &self.replay_query,
            &self.squad_query,
        ] {
            if !query.read(cx).value().is_empty() {
                query.update(cx, |field, cx| field.set_value(String::new(), window, cx));
            }
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.source = None;
        self.overview = None;
        self.overview_revision = self.overview_revision.wrapping_add(1);
        self.notice = None;
        self.list_cache.get_mut().clear();
        self.set_detail_page(Tab::Items, 0);
        self.operator_page = 0;
        self.draw_page = 0;
        const RETIRED: &str = "原存档或服务已切换，旧编队草稿不再可提交；如曾提交，请回原存档查看。";
        if self.squad_draft.take().is_some_and(|draft| draft.dirty()) {
            self.squad_notice = Some(RETIRED);
        } else if self.squad_notice != Some(RETIRED) {
            // Do not show a saved/conflict receipt belonging to the discarded overview.
            self.squad_notice = None;
        }
        self.replay_page = 0;
        self.replay_browser = replay_browser::Browser::default();
        self.operator_detail = None;
        self.shop_page = 0;
        self.rogue = rogue::RogueView::default();
        self.base = base::BaseView::default();
        self.stronghold = stronghold::StrongholdView::default();
    }
}

#[derive(Default)]
struct ListCache {
    items: Option<ItemIndex>,
    operators: Option<Vec<SearchText>>,
    item_selection: Option<((String, Option<&'static str>, ItemSort), Rc<ItemSelection>)>,
    operator_selection: Option<(OperatorFilter, Rc<OperatorSelection>)>,
}

impl ListCache {
    fn clear(&mut self) { *self = Self::default(); }
}

struct SearchText { id: String, name: String, alias: String }
impl SearchText {
    fn new(id: &str, name: &str) -> Self {
        Self { id: id.to_lowercase(), name: name.to_lowercase(), alias: String::new() }
    }

    fn operator(op: &Operator, name: &str) -> Self {
        let mut text = Self::new(&op.id, name);
        text.alias = op.active_id().to_lowercase();
        text
    }

    fn matches(&self, words: &[&str]) -> bool {
        words.iter().all(|word| self.id.contains(word) || self.name.contains(word) || self.alias.contains(word))
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ItemSort { #[default] Name, CountHigh, CountLow }

impl ItemSort {
    const ALL: [(Self, &'static str); 3] = [
        (Self::Name, "名称"), (Self::CountHigh, "数量从多到少"), (Self::CountLow, "数量从少到多"),
    ];

    fn title(self) -> &'static str { Self::ALL.into_iter().find(|(key, _)| *key == self).unwrap().1 }
}

struct ItemIndex {
    entries: Vec<(SearchText, &'static str)>,
    kinds: Rc<[&'static str]>,
}

struct ItemSelection {
    indices: Vec<usize>,
    kinds: Rc<[&'static str]>,
}

#[derive(PartialEq, Eq)]
struct OperatorFilter {
    query: String,
    phase: Option<i64>,
    profession: Option<String>,
    branch: Option<String>,
    sort: OperatorSort,
    ascending: bool,
}

struct OperatorSelection {
    indices: Vec<usize>,
    professions: Vec<(Option<String>, String)>,
    branches: std::collections::BTreeMap<String, String>,
}

impl Library {
    fn selected_items(&self, overview: &Overview, query: String) -> Rc<ItemSelection> {
        let mut cache = self.list_cache.borrow_mut();
        let key = (query, self.item_kind, self.item_sort);
        let rows = overview.items.as_deref().unwrap_or_default();
        if let Some((previous, selection)) = &cache.item_selection {
            if previous == &key { return selection.clone(); }
        }
        let words: Vec<_> = key.0.split_whitespace().collect();
        let items = cache.items.get_or_insert_with(|| {
            let mut kinds = std::collections::BTreeSet::new();
            let entries = rows.iter().map(|item| {
                let kind = self.catalog.item_types.get(&item.id)
                    .map_or("类型未知", |kind| item_kind(kind));
                kinds.insert(kind);
                (SearchText::new(&item.id, label(&self.catalog.items, &item.id)), kind)
            }).collect();
            ItemIndex { entries, kinds: kinds.into_iter().collect() }
        });
        let mut indices: Vec<_> = items.entries.iter().enumerate().filter_map(|(index, (text, kind))| {
            (self.item_kind.is_none_or(|selected| selected == *kind)
                && text.matches(&words)).then_some(index)
        }).collect();
        indices.sort_unstable_by(|&a, &b| {
            let a_id = &rows[a].id;
            let b_id = &rows[b].id;
            let order = match self.item_sort {
                ItemSort::Name => std::cmp::Ordering::Equal,
                ItemSort::CountHigh => rows[b].count.cmp(&rows[a].count),
                ItemSort::CountLow => rows[a].count.cmp(&rows[b].count),
            };
            order.then_with(|| items.entries[a].0.name.cmp(&items.entries[b].0.name))
                .then_with(|| a_id.cmp(b_id)).then_with(|| a.cmp(&b))
        });
        let selection = Rc::new(ItemSelection { indices, kinds: items.kinds.clone() });
        cache.item_selection = Some((key, selection.clone()));
        selection
    }

    fn selected_operators(&self, overview: &Overview, query: String) -> Rc<OperatorSelection> {
        let mut cache = self.list_cache.borrow_mut();
        let key = OperatorFilter {
            query, phase: self.operator_phase, profession: self.profession.clone(),
            branch: self.branch.clone(), sort: self.sort, ascending: self.ascending,
        };
        if let Some((previous, selection)) = &cache.operator_selection {
            if previous == &key { return selection.clone(); }
        }
        let operators = cache.operators.get_or_insert_with(|| {
            overview.operators.iter()
                .map(|op| SearchText::operator(op, op.presentation(&self.catalog).0)).collect()
        });
        let words: Vec<_> = key.query.split_whitespace().collect();
        let mut kinds = std::collections::BTreeSet::new();
        let mut branch_names = std::collections::BTreeMap::new();
        let mut matches = Vec::new();
        for (index, op) in overview.operators.iter().enumerate() {
            let (name, detail) = op.presentation(&self.catalog);
            let profession = detail.and_then(|d| d.profession.as_deref());
            if let Some(kind) = profession {
                kinds.insert(kind);
            }
            if key.profession.as_deref().is_some_and(|kind| profession != Some(kind)) {
                continue;
            }
            let branch = detail.and_then(|d| d.branch.as_deref());
            if let Some(id) = branch {
                branch_names.insert(id, detail.and_then(|d| d.branch_name.as_deref()).unwrap_or(id));
            }
            if key.phase.is_none_or(|phase| op.phase == Some(phase))
                && key.branch.as_deref().is_none_or(|kind| branch == Some(kind))
                && operators[index].matches(&words)
            {
                matches.push((index, name, detail.and_then(|d| d.stars)));
            }
        }
        let professions = std::iter::once((None, "全部职业".into())).chain(
            kinds.into_iter().map(|kind| (Some(kind.to_owned()), profession_name(kind).to_owned()))
        ).collect();
        let branches = branch_names.into_iter().map(|(id, name)| (id.to_owned(), name.to_owned())).collect();
        matches.sort_by(|(a, a_name, a_stars), (b, b_name, b_stars)| {
            let (a, b) = (&overview.operators[*a], &overview.operators[*b]);
            let name = || a_name.cmp(b_name);
            let order = match key.sort {
                OperatorSort::Name => if key.ascending { name() } else { name().reverse() },
                OperatorSort::Rarity => optional_order(*a_stars, *b_stars, key.ascending),
                OperatorSort::Level => optional_order(a.level.map(|lv| (lv, a.exp.unwrap_or(0))), b.level.map(|lv| (lv, b.exp.unwrap_or(0))), key.ascending),
                OperatorSort::Phase => optional_order(a.phase.map(|phase| (phase, a.level.unwrap_or(0))), b.phase.map(|phase| (phase, b.level.unwrap_or(0))), key.ascending),
                OperatorSort::Potential => optional_order(a.potential, b.potential, key.ascending),
                OperatorSort::Trust => optional_order(a.favor_point.map(|n| (n * 1000.0) as i64), b.favor_point.map(|n| (n * 1000.0) as i64), key.ascending),
                OperatorSort::Skill => optional_order(a.skill_level, b.skill_level, key.ascending),
                OperatorSort::Acquired => optional_order(a.gain_time, b.gain_time, key.ascending),
            };
            order.then_with(name).then_with(|| a.id.cmp(&b.id)).then_with(|| a.instance_id.cmp(&b.instance_id))
        });
        let indices = matches.into_iter().map(|(index, _, _)| index).collect();
        let selection = Rc::new(OperatorSelection { indices, professions, branches });
        cache.operator_selection = Some((key, selection.clone()));
        selection
    }
}

fn label<'a>(catalog: &'a std::collections::BTreeMap<String, String>, id: &'a str) -> &'a str {
    catalog.get(id).map_or(id, String::as_str)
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

fn result_count(count: usize, total: usize) -> String {
    if count == total { format!("共 {total} 项") } else { format!("筛选出 {count} 项（共 {total} 项）") }
}

fn picker<T: Clone + PartialEq + 'static>(
    id: &'static str,
    label: String,
    choices: Vec<(T, String)>,
    selected: T,
    revision: Option<(u64, u64)>,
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
                                if revision.is_none_or(|rev| ui.current_save_source() && ui.saves.library.display_revision() == rev) {
                                    set(&mut ui.saves.library, value.clone());
                                }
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
    pub(crate) fn block_squad_exit(&mut self, action: &str, cx: &mut Context<Self>) -> bool {
        if !self.saves.library.squad_draft.as_ref().is_some_and(squad_edit::Draft::blocks_exit) {
            return false;
        }
        self.saves.library.tab = Tab::Squads;
        self.saves.library.edit = Edit::None;
        self.open_save_overview(cx);
        self.saves.library.notice = Some(format!(
            "编队草稿尚未处理。请先保存、核对或取消，再{action}。"
        ));
        cx.notify();
        true
    }

    pub(crate) fn open_save_overview(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::SaveLibrary {
            self.saves.library.edit = Edit::None;
            self.saves.library.notice = None;
            if !self.tasks.busy() && self.saves.library.overview.is_none() {
                self.saves.library.source = None;
            }
            self.navigate(Page::SaveLibrary, cx);
        }
    }

    fn edit_profiles(
        &mut self,
        window: &mut Window,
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
                    if self.connections.target == crate::pages::remote_launch::LaunchTarget::Local {
                        self.clear_launch_target_status();
                    }
                    self.saves.library.clear_slot_filters(window, cx);
                    self.saves.invalidate_preview();
                    self.ensure_save_overview(cx);
                }
            }
            Err(err) => self.saves.library.notice = Some(format!("{err:#}")),
        }
        cx.notify();
    }

    fn display_source(&self) -> Option<catalog_jobs::Source> {
        let release = self.release().ok()?;
        Some(catalog_jobs::Source { release: release.id.clone(), package: release.package.clone() })
    }

    fn display_catalog_ready(&self) -> bool {
        self.display_source().is_some_and(|source| self.saves.library.catalog_jobs.loaded_for(&source))
    }

    fn save_operator_art(&self, operator: &Operator, cx: &App) -> crate::presentation::artwork::SaveImage {
        self.save_portrait(operator.portrait_id(&self.saves.library.catalog), operator.phase, self.display_catalog_ready(), cx)
    }

    pub(crate) fn load_save_display_catalog(&mut self, cx: &mut Context<Self>) {
        self.read_display_catalog(false, cx);
    }

    pub(crate) fn drop_save_display_catalog(&mut self) {
        let lib = &mut self.saves.library;
        if lib.catalog_jobs.clear() {
            lib.clear_catalog();
        }
    }

    fn read_display_catalog(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let Some(source) = self.display_source() else {
            self.drop_save_display_catalog();
            return;
        };
        let lib = &mut self.saves.library;
        let Some(ticket) = lib.catalog_jobs.begin(source, refresh) else { return; };
        lib.clear_catalog();
        let repo = self.repo.clone();
        let catalog_package = ticket.source.package.clone();
        let task = cx.background_executor().spawn(async move {
            let mut cmd = backend::tool_command(&repo, "server", &["tmp", "gpui-build"]).ok()?;
            cmd.arg("--save-display-catalog").arg(path_text(&catalog_package));
            let output = cmd.output().ok()?;
            if !output.status.success() || output.stdout.len() > 4 * 1024 * 1024 {
                return None;
            }
            let catalog = dtnext_json::from_slice::<DisplayCatalog>(&output.stdout).ok()?;
            let expected = catalog_package.file_name()?.to_str()?;
            (backend::hex64(expected) && catalog.content_hash.as_deref() == Some(expected)).then_some(catalog)
        });
        cx.spawn(async move |weak, cx| {
            let catalog = task.await;
            let _ = weak.update(cx, |ui, cx| {
                let desired = ui.display_source();
                let lib = &mut ui.saves.library;
                if lib.catalog_jobs.finish(&ticket, desired.as_ref(), catalog.is_some()) {
                    if let Some(catalog) = catalog {
                        lib.catalog = catalog;
                        lib.catalog_revision = lib.catalog_revision.wrapping_add(1);
                        lib.set_detail_page(Tab::Items, 0);
                        lib.set_detail_page(Tab::Operators, 0);
                    }
                    lib.list_cache.get_mut().clear();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save_overview_source(&self) -> OverviewSource {
        OverviewSource {
            slot: self.profiles.active().id.clone(),
            package: self.release().ok().map(|release| release.package.clone()),
            service: self.service.as_ref().map(crate::service::LocalService::id),
        }
    }

    pub(crate) fn ensure_save_overview(&mut self, cx: &mut Context<Self>) {
        self.read_save_overview(false, cx);
    }

    fn current_save_source(&self) -> bool {
        self.saves.library.source.as_ref() == Some(&self.save_overview_source())
            && self.service.as_ref().is_none_or(|s| {
                !s.stopping && s.work == self.profiles.active().work_dir(&self.repo)
            })
    }

    fn read_save_overview(&mut self, refresh: bool, cx: &mut Context<Self>) {
        if self.page != Page::SaveLibrary || self.profile_error.is_some() {
            return;
        }
        let source = self.save_overview_source();
        let lib = &mut self.saves.library;
        if lib.source.as_ref().is_some_and(|previous| previous != &source) {
            lib.invalidate();
        }
        self.ensure_save_artwork(refresh && !self.tasks.busy(), cx);
        self.read_display_catalog(refresh && !self.tasks.busy(), cx);
        if self.tasks.busy()
            || self.service.as_ref().is_some_and(|s| s.stopping)
            || (!refresh && self.saves.library.source.is_some())
        {
            return;
        }
        if refresh && self.saves.library.squad_draft.as_ref().is_some_and(|draft| draft.dirty()) {
            self.saves.library.notice = Some("编队草稿仍在。请到「队伍与物资 → 编队」保存、核对或取消，再刷新存档。".into());
            cx.notify();
            return;
        }
        // 手动重读会换掉房间确认和录像所依据的快照。
        self.saves.library.invalidate();
        self.saves.library.source = Some(source);
        let prepared = (|| {
            if let Some(service) = &self.service {
                anyhow::ensure!(self.current_save_source(), "本机服务与所选档位不符");
                let mut cmd = backend::desktop_script(&self.repo, "gpui/save-overview.ps1")?;
                cmd.arg("-ServiceId")
                    .arg(service.id().to_string())
                    .arg("-ManagePort")
                    .arg(service.manage_port.to_string())
                    .arg("-ServiceWork")
                    .arg(path_text(&service.work));
                return Ok(Some(TaskCommand::json(
                    cmd,
                    backend::report_dir(&self.repo, "save-overview")?,
                    Report::OnSuccess(Self::apply_save_overview),
                )));
            }
            let slot = self.profiles.active();
            let repo = self.repo.clone();
            let template = slot.template.maxed() && !slot.work_dir(&repo).try_exists()?;
            let (path, flag, report) = if template {
                (
                    self.release()?.package.clone(),
                    "--preview-maxed-save",
                    "save-template",
                )
            } else {
                let path = slot.snapshot_path(&repo);
                if !path.try_exists()? {
                    return Ok(None);
                }
                (path, "--inspect-save-snapshot", "save-overview")
            };
            let directory = backend::report_dir(&repo, report)?;
            Ok(Some(TaskCommand::deferred_json(
                move || {
                    if !template {
                        let verified = backend::local(&path_text(&path))?;
                        anyhow::ensure!(
                            verified == path && verified.is_file(),
                            "存档路径指向其他位置"
                        );
                    }
                    let mut cmd = backend::tool_command(&repo, "server", &["tmp", "gpui-build"])?;
                    cmd.arg(flag).arg(path_text(&path));
                    Ok(cmd)
                },
                directory,
                Report::OnSuccess(if template { Self::apply_save_template } else { Self::apply_save_overview }),
            )))
        })();
        match prepared {
            Ok(None) => {
                self.saves.library.overview = Some(Overview::default());
                self.saves.library.list_cache.get_mut().clear();
                cx.notify();
            }
            Ok(Some(command)) => {
                self.start_task(Ok(command.with_read_timeout(Duration::from_secs(12))), cx);
            }
            Err(error) => self.start_task(Err(error), cx),
        }
    }

    fn apply_save_overview(&mut self, result: &Value) -> anyhow::Result<Vec<String>> {
        self.accept_save_overview(result, if self.service.is_some() { "live" } else { "snapshot" })
    }

    fn apply_save_template(&mut self, result: &Value) -> anyhow::Result<Vec<String>> {
        anyhow::ensure!(self.service.is_none() && self.profiles.active().template.maxed(),
            "开局模板已变化，请刷新");
        self.accept_save_overview(result, "template")
    }

    fn accept_save_overview(&mut self, result: &Value, source: &str) -> anyhow::Result<Vec<String>> {
        anyhow::ensure!(self.current_save_source(), "存档来源已变化，请刷新");
        let overview = Overview::from_report(result)?;
        anyhow::ensure!(overview.source == source && (!overview.found || result["uid"] == "1"),
            "存档报告来源或玩家不匹配，请刷新");
        let info = overview.receipt();
        let lib = &mut self.saves.library;
        lib.overview = Some(overview);
        lib.overview_revision = lib.overview_revision.wrapping_add(1);
        lib.list_cache.get_mut().clear();
        lib.item_scroll.set_offset(point(px(0.), px(0.)));
        Ok(vec![info.into()])
    }

    pub(crate) fn apply_copied_save(&mut self, result: &Value) -> anyhow::Result<Vec<String>> {
        if result["copied"] == true {
            self.saves.library.invalidate();
        }
        Ok(crate::reports::preview(result, 120))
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
                                cx.listener(|ui, _, window, cx| {
                                    ui.edit_profiles(window, cx, |p, repo| p.create(repo, Template::Normal))
                                }),
                            ),
                        )
                        .child(
                            button("save-new-maxed", "满配测试开局", false, can_edit).on_click(
                                cx.listener(|ui, _, window, cx| {
                                    ui.edit_profiles(window, cx, |p, repo| p.create(repo, Template::Maxed))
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
                                .on_click(cx.listener(|ui, _, window, cx| {
                                    let name = ui.saves.library.name.read(cx).value().to_string();
                                    ui.edit_profiles(window, cx, |p, _| p.rename_active(&name));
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
                        .on_click(cx.listener(|ui, _, window, cx| {
                            ui.edit_profiles(window, cx, |p, repo| p.trash_active(repo))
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
                                            .on_click(cx.listener(move |ui, _, window, cx| {
                                                ui.edit_profiles(window, cx, |p, _| p.restore(&id))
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

    pub(crate) fn save_workspace_section(&self) -> usize {
        let lib = &self.saves.library;
        if lib.edit == Edit::None { lib.tab as usize } else { 9 + lib.edit as usize }
    }

    pub(crate) fn inventory_workspace(&self) -> bool {
        let lib = &self.saves.library;
        lib.edit == Edit::None && lib.tab == Tab::Items
            && lib.overview.as_ref().is_some_and(|value| value.found && value.items.is_some())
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
        let mut short_name: String = active.name.chars().take(16).collect();
        if active.name.chars().count() > 16 { short_name.push('…'); }
        let chooser = secondary_menu(
            "save-slot-menu", format!("{short_name} ▾"),
            self.profiles.slots.iter().filter(|s| !s.removed)
                .map(|slot| (slot.id.clone(), slot.name.clone(), can_edit && slot.id != active.id))
                .collect(),
            Some(active.id.clone()), cx,
            |ui, id, window, cx| ui.edit_profiles(window, cx, |profiles, _| profiles.select(&id)),
        );
        let mut actions = vec![
            (Some(Edit::Add), "新建存档".into(), can_edit),
            (Some(Edit::Rename), "重命名".into(), can_edit),
            (Some(Edit::Trash), "移入回收区…".into(), can_edit),
            (Some(Edit::Recycle), "回收区".into(), true),
            (None, "备份与导入".into(), !busy),
        ];
        if self.service.is_some() && !stopping {
            actions.push((Some(Edit::None), "正常停服".into(), !busy));
        }
        let management = secondary_menu(
            "save-manage-menu", "管理 ▾", actions,
            (lib.edit != Edit::None).then_some(Some(lib.edit)), cx,
            |ui, action, win, cx| {
                let Some(edit) = action else { ui.navigate(Page::Backups, cx); return; };
                if edit == Edit::None {
                    if ui.service.as_ref().is_some_and(|service| !service.stopping) { ui.local_service(cx); }
                    return;
                }
                if edit == Edit::Rename {
                    let name = ui.profiles.active().name.clone();
                    ui.saves.library.name.update(cx, |input, cx| input.set_value(name, win, cx));
                }
                ui.saves.library.notice = None;
                ui.saves.library.edit = edit;
            },
        );
        let groups: [(&str, &str, &[(Tab, &str)]); 3] = [
            ("save-team-menu", "队伍与物资", &[(Tab::Items, "仓库"), (Tab::Operators, "干员"), (Tab::Squads, "编队")]),
            ("save-record-menu", "记录与商店", &[(Tab::DrawHistory, "寻访记录"), (Tab::Replays, "录像"), (Tab::Shop, "商店")]),
            ("save-progress-menu", "玩法进度", &[(Tab::Base, "基建"), (Tab::Rogue, "集成战略"), (Tab::Stronghold, "卫戍协议")]),
        ];
        let nav = div().flex().flex_wrap().gap_2().flex_none()
            .child(button("save-status", "概览", false, true)
                .when(lib.tab == Tab::Status && lib.edit == Edit::None, |button| button.outline())
                .on_click(cx.listener(|ui, _, _, cx| {
                    ui.saves.library.tab = Tab::Status;
                    ui.saves.library.edit = Edit::None;
                    cx.notify();
                })))
            .children(groups.map(|(id, title, entries)| {
                let selected = (lib.edit == Edit::None).then_some(lib.tab);
                secondary_menu(id, format!("{title} ▾"), entries.iter().map(|(key, label)|
                        (*key, (*label).to_owned(), true)).collect(), selected, cx,
                    |ui, tab, _, _| {
                        ui.saves.library.tab = tab;
                        ui.saves.library.edit = Edit::None;
                    })
            }));
        div().flex().flex_col().w_full().min_w(px(0.)).gap_2()
            .when(self.inventory_workspace(), |view| view.flex_1().min_h(px(0.)))
            .child(div().flex().flex_wrap().items_center().gap_2().flex_none()
                .child(glyph("game-ui/save.svg", p.accent, 30.))
                .child(chooser).child(management)
                .child(button("save-catalog-refresh", "刷新", false, !busy && !stopping)
                    .on_click(cx.listener(|ui, _, _, cx| ui.read_save_overview(true, cx)))))
            .when_some(active.official_origin("1"), |page, uid| {
                page.child(div().flex().flex_wrap().gap_2().items_center()
                    .child(div().text_sm().text_color(p.accent).child(format!(
                        "官服导入 · 独立副本 · 来源 UID {}", crate::pages::official::masked_uid(uid))))
                    .when(!self.management_only, |row| row.child(
                        button("save-official-source", "前往官服账号", false, true)
                            .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Official, cx))))))
            })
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
            .child(nav)
            .child(if lib.edit == Edit::None { self.render_save_detail(cx) }
                else { self.render_library_editor(can_edit, cx) })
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
        self.save_pager(tab, page, pages, result_count(count, total), cx)
    }

    fn save_pager(&self, tab: Tab, page: usize, pages: usize, count: String, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap_2()
            .pt_1()
            .items_center()
            .child(div().flex_1().min_w_0().text_sm().text_color(self.appearance.palette().muted)
                .child(if pages > 1 { format!("{count} · 第 {} / {pages} 页", page + 1) } else { count }))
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
                if self.tasks.busy() && lib.source.is_none() {
                    "当前任务结束后将读取存档。".to_owned()
                } else if relevant && self.tasks.busy() {
                    "正在读取存档…".to_owned()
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
        let section: Option<(&str, &[&str])> = match lib.tab {
            Tab::DrawHistory => Some(("寻访记录", &["dnExt"])),
            Tab::Replays => Some(("录像", &["dungeon", "dnExt"])),
            Tab::Shop => Some(("商店", &["shop"])),
            Tab::Rogue => Some(("集成战略", &["rlv2"])),
            Tab::Base => Some(("基建", &["building"])),
            Tab::Stronghold => Some(("卫戍协议", &["autochessPerm"])),
            _ => None,
        };
        if let Some((title, parts)) = section
            && let Some(reason) = v.snapshot_issue(parts)
        {
            return card(cx, title, reason);
        }
        let source = match v.source.as_str() {
            "live" => "来自本机服务 · 手动刷新",
            "template" => "满配开局预览 · 首次启动才会写入存档",
            _ => "本机存档快照 · 只读",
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
                let query = lib.item_query.read(cx).value().trim().to_lowercase();
                let Some(items) = v.items.as_deref() else {
                    return card(cx, "仓库暂不可读", "点「刷新」重试；停服后可读取本机存档快照。");
                };
                let selection = lib.selected_items(v, query);
                let matches = &selection.indices;
                let (page, pages) = page_bounds(lib.item_page, matches.len());
                let category = lib.item_kind.unwrap_or("全部");
                let revision = lib.display_revision();
                let item_sort = picker(
                    "warehouse-sort", format!("排序：{} ▾", lib.item_sort.title()),
                    ItemSort::ALL.map(|(sort,title)| (sort,title.to_owned())).into(),
                    lib.item_sort, Some(revision), cx,
                    |lib, value| { lib.item_sort = value; lib.set_detail_page(Tab::Items, 0); },
                );
                let filter = secondary_menu("warehouse-kind-menu", format!("类型：{category} ▾"),
                    std::iter::once(None).chain(selection.kinds.iter().copied().map(Some))
                        .map(|kind| (kind, kind.unwrap_or("全部物品").to_owned(), true)).collect(),
                    Some(lib.item_kind), cx,
                    move |ui, key, _, _| {
                        if ui.current_save_source() && ui.saves.library.display_revision() == revision {
                            ui.saves.library.item_kind = key;
                            ui.saves.library.set_detail_page(Tab::Items, 0);
                        }
                    });
                let mut grid = div().w_full().flex_none().flex().flex_wrap().gap_2();
                if matches.is_empty() {
                    grid = grid.child(div().text_sm().text_color(p.muted).py_3().child(if items.is_empty() {
                        "此存档暂无库存物品。"
                    } else {
                        "没有匹配的物品。试试更换关键词或类型。"
                    }));
                } else {
                    grid = grid.children(matches.iter().skip(page * DETAIL_PAGE_SIZE).take(DETAIL_PAGE_SIZE).map(|index| {
                        let i = &items[*index];
                        let icon = label(&lib.catalog.item_icons, &i.id);
                        let preview = self.save_item_art(icon, &i.id, self.display_catalog_ready(), cx);
                        div().w(px(184.)).max_w_full().min_h(px(48.)).px_2().py_1()
                            .flex().items_center().gap_2().border_b_1().border_color(p.border)
                            .child(div().size(px(32.)).flex_none().flex().items_center().justify_center()
                                .child(match preview.image {
                                    Some(image) => div().size_full().child(gpui::img(image).size_full().object_fit(gpui::ObjectFit::Contain)),
                                    None => div().child(glyph("game-ui/base.svg", p.muted, 17.)),
                                }))
                            .child(div().flex_1().min_w_0().flex().flex_col()
                                .child(div().text_sm().child(label(&lib.catalog.items, &i.id).to_owned()))
                                .child(div().text_xs().text_color(p.muted).child(
                                    if preview.reference { format!("×{} · 本机参考", i.count) } else { format!("×{}", i.count) },
                                )))
                    }));
                }
                let summary = if matches.len() == items.len() {
                    format!("共 {} 种物品", items.len())
                } else { format!("筛选出 {} / {} 种物品", matches.len(), items.len()) };
                let source = match v.source.as_str() {
                    "template" => "满配开局预览 · 尚未写入",
                    "live" => "本机服务 · 刷新时读取",
                    _ => "存档快照 · 只读",
                };
                div().w_full().flex_1().min_h(px(0.)).flex().flex_col().gap_2()
                    .rounded_lg().bg(p.panel).p_3()
                    .child(div().flex().flex_none().flex_wrap().items_center().gap_2()
                        .child(div().text_lg().child("仓库"))
                        .when(!self.display_catalog_ready(), |line| line.child(div().text_xs().text_color(p.muted).child("内容目录未就绪，暂按物品 ID 显示")))
                        .child(div().text_xs().text_color(p.muted).child(source))
                        .when_some(v.read_at.as_ref().filter(|_| v.source != "template"), |line, time| {
                            line.child(div().text_xs().text_color(p.muted)
                                .child(format!("读取于 {}", time.format("%H:%M"))))
                        }))
                    .child(div().text_xs().text_color(p.muted).child(self.save_art_status(crate::assets::Kind::Items, cx)))
                    .child(div().flex().flex_none().flex_wrap().items_center().gap_2()
                        .child(div().flex_1().min_w(px(160.)).child(Input::new(&lib.item_query).w_full().cleanable(true)))
                        .child(filter).child(item_sort))
                    .child(div().relative().flex_1().min_h(px(82.)).min_w_0()
                        .child(div().id("warehouse-items").size_full().flex().flex_col().pr_2()
                            .overflow_y_scroll().track_scroll(&lib.item_scroll).child(grid))
                        .vertical_scrollbar(&lib.item_scroll))
                    .child(self.save_pager(Tab::Items, page, pages, summary, cx))
            }
            Tab::Operators => {
                if v.operator_count.is_none() && v.operators.is_empty() {
                    return card(cx, "干员暂不可读", "点「刷新」重试；停服后可以查看最近保存的快照。");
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
                let revision = lib.display_revision();
                let selection = lib.selected_operators(v, query);
                let matches = &selection.indices;
                let profession_options = selection.professions.clone();
                let branches = &selection.branches;
                let branch_options = std::iter::once((None, "全部子职业".to_owned()))
                    .chain(branches.iter().map(|(id, name)| (Some(id.clone()), name.clone())))
                    .collect();
                let (page, pages) = page_bounds(lib.operator_page, matches.len());
                card(cx, "干员", source)
                    .when(!self.display_catalog_ready(), |panel| panel.child(div().text_sm().text_color(p.muted).child("内容目录未就绪，暂按干员形态 ID 显示。")))
                    .child(div().text_xs().text_color(p.muted).child(self.save_art_status(crate::assets::Kind::Operators, cx)))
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
                                "operator-phase",
                                format!("精英：{} ▾", match lib.operator_phase {
                                    Some(0) => "未精英", Some(1) => "精英一", Some(2) => "精英二", _ => "全部",
                                }),
                                [(None, "全部"), (Some(0), "未精英"), (Some(1), "精英一"), (Some(2), "精英二")]
                                    .map(|(phase, title)| (phase, title.to_owned())).into(),
                                lib.operator_phase, Some(revision), cx,
                                |lib, value| { lib.operator_phase = value; lib.operator_page = 0; },
                            ))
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
                                Some(revision), cx,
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
                                        .map(|id| branches.get(id).map(String::as_str).unwrap_or(id))
                                        .unwrap_or("全部")
                                ),
                                branch_options,
                                lib.branch.clone(),
                                Some(revision), cx,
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
                                Some(revision), cx,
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
                    .child(bounded_results(("save-operator-results", page), if matches.is_empty() {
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
                                .iter().copied()
                                .skip(page * DETAIL_PAGE_SIZE)
                                .take(DETAIL_PAGE_SIZE)
                                .enumerate()
                                .map(|(index, op)| {
                                    let op = &v.operators[op];
                                    let instance = op.instance_id;
                                    let (name, meta) = op.presentation(&lib.catalog);
                                    let form = (op.active_id() != op.id).then(|| meta.and_then(|meta| meta.branch_name.as_deref())
                                        .unwrap_or_else(|| op.active_id()).to_owned());
                                    let portrait = self.save_operator_art(op, cx);
                                    Button::new(("save-operator-card", index))
                                        .min_h(px(58.))
                                        .h_auto()
                                        .tooltip(format!("{name} · {}", op.active_id()))
                                        .disabled(instance.is_none())
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            if ui.current_save_source() && ui.saves.library.display_revision() == revision {
                                                ui.saves.library.operator_detail = instance;
                                                cx.notify();
                                            }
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
                                                    portrait.image,
                                                    p,
                                                    38.,
                                                ))
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .flex_1()
                                                        .flex()
                                                        .flex_col()
                                                        .child(div().child(name.to_owned()))
                                                        .when(portrait.reference, |card| {
                                                            card.child(div().text_xs().text_color(p.muted).child("本机参考"))
                                                        })
                                                        .when_some(form, |card, form| card.child(
                                                            div().text_xs().text_color(p.muted).child(form),
                                                        ))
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
                    }))
                    .child(self.save_page_controls(
                        Tab::Operators,
                        page,
                        pages,
                        matches.len(),
                        v.operator_count.unwrap_or(v.operators.len()),
                        cx,
                    ))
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
                    .child(bounded_results(("save-draw-results", page), div().flex().flex_col().gap_2()
                    .children(matches.is_empty().then(|| {
                        div().child(if history.is_empty() {
                            "本机服暂无已记录的寻访。"
                        } else {
                            "没有匹配的寻访记录。"
                        })
                    }))
                    .children(matches.iter().copied().skip(page * 16).take(16).map(|entry| {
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
                    }))))
                    .child(self.save_page_controls(
                        Tab::DrawHistory,
                        page,
                        pages,
                        matches.len(),
                        history.len(),
                        cx,
                    ))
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
