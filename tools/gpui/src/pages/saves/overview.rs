mod read_model;
mod refresh;
mod timing;
mod collection;
mod dashboard;
use read_model::*;
mod details;
mod catalog_jobs;
mod replay_browser;
mod draw_history;
mod squad_edit;
mod squads;
mod rogue;
mod base;
mod stronghold;
mod player_journey;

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
pub(crate) enum Tab {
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
    Journey,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Edit {
    #[default]
    None,
    Add,
    Rename,
    Trash,
    Recycle,
    Switch,
}

pub(super) struct Library {
    source: Option<OverviewSource>,
    reader: refresh::Refresh,
    overview: Option<Overview>,
    list_cache: RefCell<ListCache>,
    tab: Tab,
    edit: Edit,
    next_slot: Option<(String, String)>,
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
    draw_sources: draw_history::View,
    item_kind: Option<&'static str>,
    item_sort: ItemSort,
    item_scroll: ScrollHandle,
    operator_scroll: ScrollHandle,
    profession: Option<String>,
    branch: Option<String>,
    sort: OperatorSort,
    ascending: bool,
    squad_query: Entity<InputState>,
    squad_picker_page: usize,
    squad_index: usize,
    squad_draft: Option<squad_edit::Draft>,
    squad_serial: u64,
    squad_notice: Option<&'static str>,
    replay_query: Entity<InputState>,
    replay_page: usize,
    replay_browser: replay_browser::Browser,
    operator_detail: Option<u64>,
    detail_from_status: bool,
    shop_filter: Option<String>,
    shop_page: usize,
    rogue: rogue::RogueView,
    base: base::BaseView,
    stronghold: stronghold::StrongholdView,
    journey: player_journey::JourneyView,
    journey_query: Entity<InputState>,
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
            reader: Default::default(),
            overview: None,
            list_cache: RefCell::new(ListCache::default()),
            tab: Tab::default(),
            edit: Edit::default(),
            next_slot: None,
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
            draw_sources: Default::default(),
            item_kind: None,
            item_sort: ItemSort::default(),
            item_scroll: ScrollHandle::new(),
            operator_scroll: ScrollHandle::new(),
            profession: None,
            branch: None,
            sort: OperatorSort::default(),
            ascending: false,
            squad_query: input(window, cx, "搜索已拥有的干员", String::new()),
            squad_picker_page: 0,
            squad_index: 0,
            squad_draft: None,
            squad_serial: 0,
            squad_notice: None,
            replay_query: input(window, cx, "查关卡、版本或录像编号", String::new()),
            replay_page: 0,
            replay_browser: replay_browser::Browser::default(),
            operator_detail: None,
            detail_from_status: false,
            shop_filter: None,
            shop_page: 0,
            rogue: rogue::RogueView::default(),
            base: base::BaseView::default(),
            stronghold: stronghold::StrongholdView::default(),
            journey: player_journey::JourneyView::default(),
            journey_query: input(window, cx, "查关卡、干员或材料", String::new()),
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
        cx.subscribe(&self.journey_query, |ui, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                ui.saves.library.journey.page = 0;
                cx.notify();
            }
        }).detach();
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
            Tab::Operators => {
                self.operator_page = page;
                self.operator_scroll.set_offset(point(px(0.), px(0.)));
            }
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
        self.reader = refresh::Refresh::default();
        self.overview = None;
        self.overview_revision = self.overview_revision.wrapping_add(1);
        self.notice = None;
        self.list_cache.get_mut().clear();
        self.set_detail_page(Tab::Items, 0);
        self.set_detail_page(Tab::Operators, 0);
        self.draw_page = 0;
        self.draw_sources = Default::default();
        self.squad_index = 0;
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
        self.detail_from_status = false;
        self.shop_page = 0;
        self.rogue = rogue::RogueView::default();
        self.base = base::BaseView::default();
        self.stronghold = stronghold::StrongholdView::default();
        self.journey = player_journey::JourneyView::default();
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
    button(id, label.trim_end_matches(" ▾").to_owned(), false, true)
        .dropdown_caret(true)
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.scrollable(true).max_h(px(260.)).max_w(px(320.));
            for (value, title) in &choices {
                let (owner, set, value) = (owner.clone(), set.clone(), value.clone());
                menu = menu.item(
                    PopupMenuItem::new(title.clone())
                        .checked(value == selected)
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |ui, cx| {
                                if revision.is_none_or(|rev| ui.matches_save_source() && ui.saves.library.display_revision() == rev) {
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

    pub(crate) fn open_first_save_editor(&mut self, cx: &mut Context<Self>) {
        self.open_save_overview(cx);
        if self.profile_error.is_none() && self.profiles.active_slot().is_none() {
            self.saves.library.edit = Edit::Add;
        }
        cx.notify();
    }

    pub(crate) fn open_save_overview(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::SaveLibrary {
            self.saves.library.edit = Edit::None;
            self.saves.library.notice = None;
            if !self.saves.library.reader.active() && self.saves.library.overview.is_none() {
                self.saves.library.source = None;
            }
            self.navigate(Page::SaveLibrary, cx);
        }
    }

    pub(crate) fn save_return_label(&self) -> Option<&'static str> {
        let lib = &self.saves.library;
        if lib.edit != Edit::None { return Some("我的存档"); }
        (lib.tab == Tab::Operators && lib.operator_detail.is_some()).then_some(if lib.detail_from_status { "概览" } else { "干员列表" })
    }

    pub(crate) fn back_to_save(&mut self, cx: &mut Context<Self>) {
        let lib = &mut self.saves.library;
        if lib.edit == Edit::None {
            lib.operator_detail = None;
            if lib.detail_from_status { lib.tab = Tab::Status; }
            lib.detail_from_status = false;
        }
        lib.edit = Edit::None;
        cx.notify();
    }

    pub(crate) fn open_save_section(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.search_select.close();
        let lib = &mut self.saves.library;
        lib.tab = tab;
        lib.edit = Edit::None;
        lib.operator_detail = None;
        lib.detail_from_status = false;
        self.open_save_overview(cx);
        cx.notify();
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
        if self.block_squad_exit("切换或整理存档", cx) { return; }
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

    /// Only the roster of the selected, committed local save can become a planning input.
    /// No credentials, player identifiers, inventory or unrelated character payloads leave the view.
    pub(crate) fn local_planning_roster(&self) -> Option<(String, Value)> {
        use serde_json::{Map, json};
        if !self.current_save_source() || self.profile_error.is_some() || self.release().is_err()
            || self.connections.target != crate::pages::remote_launch::LaunchTarget::Local
        {
            return None;
        }
        let view = self.saves.library.overview.as_ref()?;
        if !view.found || view.uid.as_deref() != Some("1")
            || !matches!(view.source.as_str(), "live" | "snapshot")
            || view.snapshot_issue(&["troop"]).is_some()
            || view.operators.is_empty() || view.operator_count != Some(view.operators.len())
        {
            return None;
        }
        let mut chars = Map::new();
        for op in &view.operators {
            let key = op.instance_id.filter(|id| *id > 0)?.to_string();
            let mut equip = Map::new();
            if let Some(id) = op.current_equip.as_deref().filter(|s| !s.is_empty()) {
                equip.insert(id.to_owned(), json!({"level":op.equip_level, "locked":op.equip_locked}));
            }
            let skills: Vec<_> = op.skills.iter().map(|skill| json!({
                "skillId": skill.id, "unlock": skill.unlock,
                "specializeLevel": skill.specialize_level,
            })).collect();
            let row = json!({
                "charId":op.active_id(), "level":op.level?, "evolvePhase":op.phase?,
                "mainSkillLvl":op.skill_level, "defaultSkillIndex":op.default_skill_index,
                "skills":skills, "potentialRank":op.potential, "favorPoint":op.favor_point,
                "currentEquip":op.current_equip, "equip":equip,
            });
            if chars.insert(key, row).is_some() { return None; }
        }
        let slot = self.profiles.active();
        Some((format!("{} · {}", slot.name, slot.id), json!({"troop":{"chars":chars}})))
    }

    pub(crate) fn can_resume_last_game(&self) -> bool {
        self.connections.target == crate::pages::remote_launch::LaunchTarget::Local
            && self.local_status.state == crate::service_status::State::Ready
            && self.service.is_some() && self.current_save_source()
            && self.saves.library.overview.as_ref().is_some_and(|view|
                view.found && view.source == "live" && view.uid.as_deref() == Some("1")
                && view.read_at.is_some_and(|at| (0..=30).contains(
                    &chrono::Local::now().signed_duration_since(at).num_seconds()))
                && view.stronghold.as_ref().is_some_and(stronghold::resumable))
    }

    pub(crate) fn ensure_save_overview(&mut self, cx: &mut Context<Self>) {
        self.read_save_overview(false, cx);
    }

    fn current_save_source(&self) -> bool {
        !self.saves.library.reader.stale() && self.matches_save_source()
    }

    // The overview is useful to browse offline, but it cannot authorize a mutation.
    // Check again at submission time and before accepting an async write receipt.
    fn live_write_guard(&self) -> std::result::Result<&str, &'static str> {
        if self.connections.target != crate::pages::remote_launch::LaunchTarget::Local
            || self.profile_error.is_some()
        {
            return Err("仅可修改当前本机档。请先核对所选环境和存档。");
        }
        let service = self.service.as_ref().filter(|s| s.writable && !s.stopping)
            .ok_or("只读。请用「允许存档写入」启动本机服务后刷新。")?;
        if !self.current_save_source() || !self.release().is_ok_and(|r| r.id == service.release_id) {
            return Err("存档或版本已变化，或读取未成功。请切回对应资源并刷新。");
        }
        let view = self.saves.library.overview.as_ref()
            .filter(|v| v.found && v.source == "live" && v.uid.as_deref() == Some("1"))
            .ok_or("快照只供浏览。请刷新本机存档。")?;
        if !view.read_at.is_some_and(|at| (0..=300).contains(
            &chrono::Local::now().signed_duration_since(at).num_seconds()))
        {
            return Err("本次读取已过期。如有旧草稿，先核对或取消，再刷新存档。");
        }
        let hash = self.recovery_package().ok_or("无法识别所选内容包。请在资源库重新选择。")?;
        if view.journey.as_ref().and_then(|v| v["contentHash"].as_str()) != Some(hash) {
            return Err("本机服务的内容包不匹配或未能核验。请核对版本后刷新。");
        }
        Ok(hash)
    }

    fn matches_save_source(&self) -> bool {
        self.profiles.active_slot().is_some()
            && self.saves.library.source.as_ref() == Some(&self.save_overview_source())
            && self.service.as_ref().is_none_or(|s| {
                !s.stopping && s.work == self.profiles.active().work_dir(&self.repo)
            })
    }

    fn read_save_overview(&mut self, refresh: bool, cx: &mut Context<Self>) {
        if self.profiles.active_slot().is_none() { return; }
        let planning = self.page == Page::Solve
            && self.connections.target == crate::pages::remote_launch::LaunchTarget::Local;
        let home = self.page == Page::Launch
            && self.connections.target == crate::pages::remote_launch::LaunchTarget::Local
            && self.service.is_some() && self.local_status.state == crate::service_status::State::Ready
            && self.inspected_running_client(cx).is_none();
        if (self.page != Page::SaveLibrary && !planning && !home) || self.profile_error.is_some() {
            return;
        }
        let source = self.save_overview_source();
        let lib = &mut self.saves.library;
        if lib.source.as_ref().is_some_and(|previous| previous != &source) {
            lib.invalidate();
        }
        let refresh_art = refresh && !self.tasks.busy();
        if !home { self.read_display_catalog(refresh_art, cx); }
        let busy = self.saves.library.reader.active() || (self.tasks.busy() && !self.tasks.can_cancel())
            || self.service.as_ref().is_some_and(|s| s.stopping)
            || (!refresh && self.saves.library.source.is_some());
        let dirty = refresh && self.saves.library.squad_draft.as_ref().is_some_and(|draft| draft.dirty());
        if busy || dirty {
            if !home { self.ensure_save_artwork(refresh_art, cx); }
            if !busy && dirty {
                self.saves.library.notice = Some("编队草稿仍在。请到「编队」保存、核对或取消，再刷新存档。".into());
                cx.notify();
            }
            return;
        }
        // Keep the last projection for browsing only. Replace it atomically after a validated read.
        let live = source.service.is_some();
        let lib = &mut self.saves.library;
        lib.source = Some(source);
        lib.reader.error = None;
        let trace_id = lib.reader.begin_trace(live);
        self.ensure_save_artwork_traced(refresh_art, trace_id.clone(), cx);
        let prepared = (|| {
            if let Some(service) = &self.service {
                anyhow::ensure!(self.matches_save_source(), "本机服务与所选档位不符");
                let mut cmd = backend::desktop_job(&self.repo, "save-overview")?;
                cmd.arg("-ServiceId")
                    .arg(service.id().to_string())
                    .arg("-ManagePort")
                    .arg(service.manage_port.to_string())
                    .arg("-ServiceWork")
                    .arg(path_text(&service.work));
                if let Some(id) = trace_id.as_deref() { cmd.arg("-TraceId").arg(id); }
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
                self.saves.library.overview_revision = self.saves.library.overview_revision.wrapping_add(1);
                self.saves.library.overview = Some(Overview::default());
                self.saves.library.list_cache.get_mut().clear();
                cx.notify();
            }
            Ok(Some(command)) => self.start_overview_read(command, cx),
            Err(error) => {
                self.saves.library.reader.fail_trace();
                self.saves.library.reader.error = Some(dtnext_log::sanitize(&format!("{error:#}")));
                cx.notify();
            }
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
        if let Some(old) = &lib.overview
            && old.found && old.source == "live" && source == "live"
        {
            anyhow::ensure!(overview.found && (old.items.is_none() || overview.items.is_some())
                && (old.operator_count.is_none() || overview.operator_count.is_some()),
                "未读到完整仓库或干员列表，保留上次结果");
        }
        // Clear all edit confirmations tied to the previous revision before enabling writes.
        let source_key = lib.source.take();
        lib.invalidate();
        lib.source = source_key;
        if overview.found && matches!(source, "snapshot" | "live") {
            let stage = overview.stage.as_deref().map(|id| lib.catalog.stage_names.get(id)
                .map(String::as_str).unwrap_or(id));
            if let Err(error) = self.profiles.record_progress(&self.repo, stage, false) {
                lib.notice = Some(format!("未写入章节提示：{error}"));
            }
        }
        lib.overview = Some(overview);
        lib.overview_revision = lib.overview_revision.wrapping_add(1);
        lib.list_cache.get_mut().clear();
        lib.item_scroll.set_offset(point(px(0.), px(0.)));
        self.remember_resource_usage(result, source);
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
        let panel = |title: &'static str| card(cx, title, "").w_full().max_w(px(760.));
        let content =
            match lib.edit {
                Edit::None => return div(),
                Edit::Add => panel("选择开局模板").child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            button("save-new-normal", "新手模板", true, can_edit).on_click(
                                cx.listener(|ui, _, window, cx| {
                                    ui.edit_profiles(window, cx, |p, repo| p.create(repo, Template::Normal))
                                }),
                            ),
                        )
                        .child(
                            button("save-new-maxed", "满配模板", false, can_edit).on_click(
                                cx.listener(|ui, _, window, cx| {
                                    ui.edit_profiles(window, cx, |p, repo| p.create(repo, Template::Maxed))
                                }),
                            ),
                        ),
                ),
                Edit::Rename => panel("重命名存档").child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(div().flex_1().min_w(px(145.)).max_w(px(420.)).child(Input::new(&lib.name)))
                        .child(
                            button("save-catalog-rename-apply", "保存名称", true, can_edit)
                                .on_click(cx.listener(|ui, _, window, cx| {
                                    let name = ui.saves.library.name.read(cx).value().to_string();
                                    ui.edit_profiles(window, cx, |p, _| p.rename_active(&name));
                                })),
                        ),
                ),
                Edit::Switch => {
                    let panel = panel("切换存档");
                    let Some((prior, target)) = lib.next_slot.as_ref() else { return div(); };
                    let Some(next) = self.profiles.slots.iter().find(|s| !s.removed && s.id == *target)
                        else { return panel.child("目标存档已变更，请重新选择。"); };
                    let running = self.inspected_running_client(cx).is_some();
                    let service = self.service.as_ref().map(|s|
                        format!("本机服务 #{} 正在使用 {}，请先正常停服。", s.id(), s.slot))
                        .or_else(|| self.external_server.as_ref().map(|_|
                            "已发现独立服务。仅切换桌面所选存档，不会接管或关闭已有服务。".to_owned()))
                        .unwrap_or_else(|| "此窗口没有托管服务。".to_owned());
                    let confirm = can_edit && !running && selected.id == *prior;
                    let expected = (prior.clone(), target.clone());
                    panel.child(div().grid().grid_cols(self.workspace.columns(300., 2)).gap_1()
                        .children([
                            ("当前存档", selected, p.surface, p.muted),
                            ("切换到", next, p.selected, p.accent),
                        ].map(|(label, slot, bg, fg)| {
                            div().flex().flex_col().gap_1().p_4().rounded(px(16.)).bg(bg)
                                .child(div().text_sm().text_color(fg).child(label))
                                .child(div().text_lg().font_weight(gpui::FontWeight::SEMIBOLD).child(slot.name.clone()))
                                .child(div().text_sm().text_color(p.text).child(slot.summary()))
                        })))
                        .child(service)
                        .child(if running { "先正常退出游戏，再切换。原档保留。" }
                            else { "只记住所选存档，不覆盖数据，也不启动游戏。" })
                        .child(div().flex().flex_wrap().gap_2().child(
                            button("save-switch-apply", "确认切换", true, confirm)
                                .on_click(cx.listener(move |ui, _, window, cx| {
                                    if !confirm || ui.inspected_running_client(cx).is_some()
                                        || ui.saves.library.next_slot.as_ref() != Some(&expected)
                                        || ui.saves.library.edit != Edit::Switch { return; }
                                    ui.edit_profiles(window, cx, |profiles, repo| {
                                        anyhow::ensure!(profiles.active().id == expected.0, "当前存档已变化，请重新选择");
                                        profiles.active().ensure_not_hosted(repo)?;
                                        profiles.select(&expected.1)
                                    });
                                })))
                            .when(self.service.is_some() || self.external_server.is_some(), |d|
                                d.child(button("save-switch-service", "查看服务", false, true)
                                    .on_click(cx.listener(|ui, _, _, cx| ui.open_server_overview(cx))))))
                },
                Edit::Trash => panel("移入回收区")
                    .child(format!(
                        "将 {} 移入回收区？存档文件会保留。",
                        selected.named_summary()
                    ))
                    .child(
                        button(
                            "save-catalog-trash-apply",
                            "确认移入回收区",
                            false,
                            can_edit,
                        )
                        .text_color(p.danger).on_click(cx.listener(|ui, _, window, cx| {
                            ui.edit_profiles(window, cx, |p, repo| p.trash_active(repo))
                        })),
                    ),
                Edit::Recycle => panel("回收区")
                    .when(!self.profiles.slots.iter().any(|s| s.removed), |d| {
                        d.child("回收区为空。")
                    })
                    .child(
                        div()
                            .id("save-recycle-rows")
                            .max_h(px(240.))
                            .overflow_y_scroll()
                            .children(self.profiles.slots.iter().filter(|s| s.removed).map(
                                |slot| {
                                    let id = slot.id.clone();
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .rounded(px(14.)).bg(p.surface).px_3().py_2().mb_1()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(div().flex_1().min_w(px(184.)).text_sm().child(slot.named_summary()))
                                        .child(
                                            Button::new(gpui::SharedString::from(format!(
                                                "restore-{id}"
                                            )))
                                            .label("恢复")
                                            .rounded_full()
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
            button("save-catalog-edit-cancel", "返回存档", false, true).ghost().on_click(cx.listener(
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
        if lib.edit != Edit::None { return 10 + lib.edit as usize; }
        if lib.tab == Tab::Operators && lib.operator_detail.is_some() { return 16; }
        lib.tab as usize
    }

    pub(crate) fn inventory_workspace(&self) -> bool {
        let lib = &self.saves.library;
        lib.edit == Edit::None && lib.overview.as_ref().is_some_and(|v| v.found && match lib.tab {
            Tab::Items => v.items.is_some(),
            Tab::Operators => lib.operator_detail.is_none() && !v.operators.is_empty(),
            _ => false,
        })
    }

    pub(crate) fn home_profile_notice(&self) -> Option<String> {
        self.saves.library.notice.clone()
    }

    pub(crate) fn preview_slot_switch(&mut self, key:String, cx:&mut Context<Self>) {
        if self.block_squad_exit("预览切档", cx) { return; }
        self.open_save_overview(cx);
        self.saves.library.next_slot = Some((self.profiles.active().id.clone(), key));
        self.saves.library.edit = Edit::Switch;
        cx.notify();
    }

    pub(crate) fn profile_picker(&self, trigger: Button, cx: &Context<Self>) -> impl gpui::IntoElement {
        let active = self.profiles.active();
        let preview = !self.tasks.busy() && self.profile_error.is_none();
        let mut choices: Vec<_> = self.profiles.slots.iter().filter(|s| !s.removed)
            .map(|slot| (Some(slot.id.clone()), format!("{} · {} #{}", slot.name, slot.template.label(), slot.short_id()), preview && slot.id != active.id))
            .collect();
        if self.service.is_some() {
            choices.push((None, "使用中 · 前往服务端".into(), true));
        }
        crate::window::menu_with_trigger(trigger, choices, Some(Some(active.id.clone())), cx,
            |ui, key, _, cx| match key {
                Some(key) => ui.preview_slot_switch(key,cx),
                None => ui.open_server_overview(cx),
            })
    }

    pub(crate) fn render_save_library(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        if let Some(error) = &self.profile_error {
            return card(cx, "无法打开存档库", error.clone());
        }
        let busy = self.tasks.busy();
        let stopping = self.service.as_ref().is_some_and(|s| s.stopping);
        let can_edit = !busy && self.service.is_none();
        if self.profiles.active_slot().is_none() {
            if self.saves.library.edit != Edit::None {
                return self.render_library_editor(can_edit, cx);
            }
            return card(cx, "存档库为空", "创建存档时选择模板；首次启动才生成玩家数据。")
                .child(div().flex().child(button("create-first-save", "新建首个存档", true, can_edit)
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_first_save_editor(cx)))));
        }
        let active = self.profiles.active();
        let lib = &self.saves.library;
        let trace = lib.reader.trace.as_ref().filter(|_| self.matches_save_source() && lib.edit == Edit::None);
        let render_started = trace.and_then(timing::ReadTrace::start_render);
        let mut short_name: String = active.name.chars().take(14).collect();
        if active.name.chars().count() > 14 { short_name.push('…'); }
        let chooser = self.profile_picker(
            button("save-slot-menu", short_name, false, true).outline().tooltip(active.named_summary()), cx,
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
        let groups: [(&str, &str, &[(Tab, &str)]); 2] = [
            ("save-record-menu", "记录", &[(Tab::DrawHistory, "寻访记录"), (Tab::Replays, "录像"), (Tab::Shop, "商店")]),
            ("save-progress-menu", "玩法", &[(Tab::Journey, "出战与收支"), (Tab::Base, "基建"), (Tab::Rogue, "集成战略"), (Tab::Stronghold, "卫戍协议")]),
        ];
        let selected = (lib.edit == Edit::None).then_some(lib.tab);
        let nav = crate::window::page_tabs(
            [
                (Tab::Status, "save-status", "概览"), (Tab::Operators, "save-operators", "干员"),
                (Tab::Items, "save-items", "仓库"), (Tab::Squads, "save-squad", "编队"),
            ], lib.tab, true, cx, |ui, tab, cx| ui.open_save_section(tab, cx),
        ).items_center()
            .children(groups.map(|(id, title, entries)| {
                let label = entries.iter().find(|(t, _)| Some(*t) == selected).map_or(title, |(_, label)| *label);
                secondary_menu(id, label, entries.iter().map(|(key, label)|
                        (*key, (*label).to_owned(), true)).collect(), selected, cx,
                    |ui, tab, _, cx| ui.open_save_section(tab, cx))
            }));
        let browsing = lib.edit == Edit::None;
        let status = if stopping {
            Some("正在保存并停服…")
        } else if self.service.is_some() {
            Some("停服后可切换或整理")
        } else {
            let kind = active.display_kind();
            (!active.name.contains(kind)).then_some(kind)
        };
        let toolbar = div().flex().flex_wrap().items_center().justify_between().gap_2().flex_none()
            .child(div().flex().flex_wrap().items_center().gap_2().min_w_0()
                .child(chooser).child(management)
                .when_some(status, |row, label| row.child(div().text_sm().text_color(p.muted).child(label.to_owned()))))
            .when(browsing, |row| row.child(
                div().flex().flex_wrap().items_center().gap_1().min_w_0()
                    .when_some(lib.refresh_label(), |group, label| {
                        group.child(div().text_sm().text_color(p.muted).child(label))
                    })
                    .child(button("save-catalog-refresh", if lib.reader.active() { "停止读取" } else { "刷新" },
                        false, lib.reader.active() || (!stopping && (!busy || self.tasks.can_cancel()))).ghost()
                        .when_some(lib.overview.as_ref().filter(|v| v.source != "template")
                            .and_then(|v| v.read_at.as_ref()), |button, stamp| {
                                button.tooltip(format!("上次读取 {}", stamp.format("%Y-%m-%d %H:%M:%S")))
                            })
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if ui.saves.library.reader.active() { ui.saves.library.reader.cancel(); }
                            else { ui.read_save_overview(true, cx); }
                        })))
                    .when(!lib.reader.trace_open, |group| group.children(self.render_overview_timing(cx))),
            ));
        let detail = if lib.edit == Edit::None { self.render_save_detail(cx) }
            else { self.render_library_editor(can_edit, cx) };
        if let Some(trace) = trace { trace.finish_render(render_started); }
        div().flex().flex_col().w_full().min_w_0().gap_3()
            .when(self.inventory_workspace(), |view| view.flex_1().min_h_0())
            .child(toolbar)
            .when(browsing && lib.reader.trace_open, |d| d.children(self.render_overview_timing(cx)))
            .when(browsing, |d| d.child(nav.w_full().rounded(px(22.)).p_1().bg(p.panel)))
            .when_some(active.trial.as_ref(), |d, trial| {
                let available=lib.edit==Edit::None && lib.tab==Tab::Status && self.current_save_source()
                    && lib.overview.as_ref().is_some_and(|view|view.found && view.source=="snapshot" && view.uid.as_deref()==Some("1"))
                    && self.release().is_ok_and(|r|r.package.file_name().and_then(|n|n.to_str())==Some(&trial.package));
                let expected=active.id.clone();
                let source=trial.source.clone();
                d.child(div().flex().flex_wrap().items_center().gap_2().px_4().py_2()
                    .rounded(px(16.)).bg(p.tertiary_container)
                    .child(div().text_sm().text_color(p.on_tertiary_container).child(format!(
                        "独立恢复副本 · 原档 {} · {}", trial.source,
                        if trial.viewed { "已核对，可保留此副本或返回原档" } else { "请停服后核对概览和原包，再确认" })))
                    .when(!trial.viewed,|d|d.child(
                        button("save-trial-confirm","我已核对副本",false,available && !busy)
                            .on_click(cx.listener(move |ui,_,_,cx|{
                                if !available || ui.tasks.busy() || ui.service.is_some() || !ui.current_save_source()
                                   || ui.profiles.active().id!=expected || ui.page!=Page::SaveLibrary { return; }
                                if let Err(e)=ui.profiles.mark_trial_read(&ui.repo) {
                                    ui.saves.library.notice=Some(format!("未能登记副本核对：{e}"));
                                }
                                cx.notify();
                            }))))
                    .when(trial.viewed,|d|d.child(button("save-trial-back","切回原档…",false,can_edit)
                        .on_click(cx.listener(move |ui,_,_,cx|ui.preview_slot_switch(source.clone(),cx))))))
            })
            .when_some(lib.reader.error.as_ref().filter(|_| browsing), |d, error| {
                d.child(div().text_sm().text_color(p.danger).child(format!("{} · 点刷新重试", error)))
            })
            .when_some(active.official_origin("1").filter(|_| browsing && lib.tab == Tab::Status), |page, uid| {
                page.child(div().flex().flex_wrap().gap_2().items_center().px_4().py_2()
                    .rounded(px(16.)).bg(p.secondary_container)
                    .child(div().text_sm().text_color(p.on_secondary_container).child(format!(
                        "官服导入 · 独立副本 · 来源 UID {}", crate::pages::official::masked_uid(uid))))
                    .when(!self.management_only, |row| row.child(
                        button("save-official-source", "前往官服账号", false, true)
                            .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Official, cx))))))
            })
            .when_some(lib.notice.as_ref(), |d, msg| {
                d.child(div().text_sm().text_color(p.danger).child(msg.clone()))
            })
            .child(detail)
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
            .child(div().flex_1().min_w(px(102.)).text_sm().text_color(self.appearance.palette().muted).child(count))
            .when(pages > 1 && pages < 1000, |row| row.child(secondary_menu("save-page-jump",
                format!("第 {} / {pages} 页", page + 1),
                (0..pages).map(|n| (n, format!("第 {} 页", n + 1), true)).collect(), Some(page), cx,
                move |ui, n, _, cx| {
                    ui.saves.library.set_detail_page(tab, n);
                    cx.notify();
                })))
            .when(pages >= 1000, |row| row.child(div().text_sm().child(format!("第 {} / {pages} 页", page + 1))))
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
        let lib = &self.saves.library;
        if lib.tab == Tab::DrawHistory { return self.render_draw_history(cx); }
        let Some(v) = &lib.overview else {
            if lib.reader.error.is_some() { return div(); }
            return card(cx, "存档内容", if lib.reader.active() {
                "正在读取当前存档，仍可使用其他页面。"
            } else if self.tasks.busy() && !self.tasks.can_cancel() {
                "等待本次写操作回执后读取。"
            } else {
                "点「刷新」读取当前存档。"
            });
        };
        if lib.reader.stale() && !matches!(lib.tab, Tab::Items | Tab::Operators | Tab::Status) {
            return card(cx, "需刷新后操作", "目前只能浏览上次成功读取的概览、干员和仓库。");
        }
        if !v.found {
            return card(cx, "尚未开始", "这个存档还没有玩家进度。首次进入游戏后即可查看。")
                .when(!self.management_only, |panel| panel.child(div().flex().child(
                    button("save-launch", "前往启动页", true, !self.tasks.busy())
                        .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Launch, cx))),
                )));
        }
        let section: Option<(&str, &[&str])> = match lib.tab {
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
            Tab::Status => self.save_dashboard(v, source, cx),
            Tab::Items => self.inventory_collection(v, source, cx),
            Tab::Operators => self.operator_collection(v, source, cx),
            Tab::DrawHistory => self.render_draw_history(cx),
            Tab::Squads => self.render_squad_overview(v, source, cx),
            Tab::Replays => self.render_saved_replays(v, source, cx),
            Tab::Shop => self.render_shop_status(v, source, cx),
            Tab::Rogue => self.render_rogue(v, source, cx),
            Tab::Base => self.render_base(v, source, cx),
            Tab::Stronghold => self.render_stronghold(v, source, cx),
            Tab::Journey => self.render_player_journey(v, source, cx),
        }
    }
}
