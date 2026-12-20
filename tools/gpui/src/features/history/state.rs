use crate::{Desktop, input, flows::history_launch::HistoryLaunchFlow};
use anyhow::{Context as _, Result};
use chrono::{DateTime, Datelike, FixedOffset};
use gpui::{Context, Entity, Window};
use gpui_component::input::{InputEvent, InputState};
use serde::Deserialize;
use super::slots::SavedSlots;
use std::collections::HashMap;

/// Only an index of the most recent offline receipts. The launch flow always
/// checks the exact slot, version and date again; this index never authorizes it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Readiness {
    Cached,
    Unknown,
    RewardsOnly,
    Missing,
}
impl Readiness {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Cached => "活动期缓存已就绪",
            Self::Unknown => "尚未验过",
            Self::RewardsOnly => "本槽仅剩领奖期",
            Self::Missing => "缺资源或校验异常",
        }
    }
}

#[derive(Default)]
pub(super) struct CacheIndex {
    pub(super) filter: Option<Readiness>,
    pub(super) checking: bool,
    pub(super) entries: HashMap<String, Readiness>,
    pub(super) epoch: u64,
    pub(super) failed: usize,
}
impl CacheIndex {
    pub(super) fn state(&self, id: &str) -> Readiness {
        self.entries.get(id).copied().unwrap_or(Readiness::Unknown)
    }

    pub(super) fn change_slot(&mut self) {
        *self = Self { epoch: self.epoch.wrapping_add(1), ..Self::default() };
    }
}

pub(crate) struct HistoryPage {
    pub(super) catalog: Catalog,
    pub(super) cache: CacheIndex,
    pub(super) catalog_generation: u64,
    pub(super) slot_generation: u64,
    pub(super) page: usize,
    pub(super) show_filters: bool,
    pub(super) category: Option<Category>,
    pub(super) edition: Option<bool>,
    pub(super) year: Option<i32>,
    pub(super) selected: Option<usize>,
    pub(super) saved: Option<SavedSlots>,
    pub(crate) search: Entity<InputState>,
    pub(crate) slot: Entity<InputState>,
    pub(crate) day: Entity<InputState>,
    pub(super) phase: Phase,
    pub(super) advanced: bool,
    pub(crate) standalone: bool,
    pub(crate) starting_roster: bool,
    pub(super) flow: HistoryLaunchFlow,
}

pub(super) enum Catalog {
    Idle,
    Loading,
    Ready { rows: Vec<Activity>, package: std::path::PathBuf, hash: String },
    Failed(String),
}

impl Catalog {
    pub(super) fn rows(&self) -> Option<&[Activity]> {
        match self {
            Self::Ready { rows, .. } => Some(rows),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Activity {
    pub(super) id: String,
    pub(super) name: String,
    #[serde(default)]
    pub(super) kind: String,
    pub(super) is_replicate: Option<bool>,
    pub(super) start: i64,
    pub(super) end: i64,
    pub(super) reward_end: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Category {
    SideStory,
    MiniStory,
    MainStory,
    Rewards,
    CoOp,
    Challenge,
    GameMode,
    Other,
}

impl Category {
    pub(super) const ALL: [Self; 8] = [
        Self::SideStory,
        Self::MiniStory,
        Self::MainStory,
        Self::Rewards,
        Self::CoOp,
        Self::Challenge,
        Self::GameMode,
        Self::Other,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::SideStory => "Side Story",
            Self::MiniStory => "故事集",
            Self::MainStory => "主线",
            Self::Rewards => "签到与福利",
            Self::CoOp => "联机",
            Self::Challenge => "挑战",
            Self::GameMode => "主题玩法",
            Self::Other => "其他",
        }
    }

    pub(super) fn classify(kind: &str, id: &str) -> Self {
        match kind {
            "TYPE_ACT3D0" | "TYPE_ACT5D0" | "TYPE_ACT9D0" => Self::SideStory,
            kind if kind.starts_with("TYPE_ACT") && kind.ends_with("SIDE") => Self::SideStory,
            "MINISTORY" | "TYPE_ACT4D0" => Self::MiniStory,
            "TYPE_MAINSS" | "MAIN_BUFF" | "MAINLINE_BP" => Self::MainStory,
            "LOGIN_ONLY" | "PRAY_ONLY" | "BLESS_ONLY" | "FLIP_ONLY" | "RECRUIT_ONLY"
            | "GRID_GACHA" | "GRID_GACHA_V2" => Self::Rewards,
            kind if kind.starts_with("CHECKIN_") => Self::Rewards,
            "TEAM_QUEST" | "ENEMY_DUEL" => Self::CoOp,
            kind if kind == "MULTIPLAY" || kind.starts_with("MULTIPLAY_") => Self::CoOp,
            "TYPE_ACT5D1" | "TYPE_ACT42D0" | "BOSS_RUSH" | "VEC_BREAK" | "VEC_BREAK_V2"
            | "INTERLOCK" => Self::Challenge,
            "ROGUELIKE" | "AUTOCHESS_VERIFY1" | "HALFIDLE_VERIFY1" | "ARCADE" | "ARK_HUB"
            | "ACT_FOOTBALL" => Self::GameMode,
            // Older schemas lack an enum entry for these verified catalog rows.
            "" | "ENUM" => match id {
                "1stact" | "act54side" | "act55side" => Self::SideStory,
                "act1reward" => Self::Rewards,
                "act38d1" => Self::Challenge,
                "act1autochess" | "act2autochess" | "act1sandbox" => Self::GameMode,
                _ => Self::Other,
            },
            _ => Self::Other,
        }
    }
}

pub(super) fn beijing_time(seconds: i64) -> Option<DateTime<FixedOffset>> {
    let zone = FixedOffset::east_opt(8 * 3600).expect("UTC+8");
    DateTime::from_timestamp(seconds, 0).map(|time| time.with_timezone(&zone))
}

impl Activity {
    pub(super) fn name(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }

    pub(super) fn search_label(&self) -> String {
        format!("{} · {} · {} · {} · {}", self.name(), self.category().label(),
            self.edition_label(), self.start_year().map_or_else(|| "?".to_owned(), |y| y.to_string()), self.id)
    }

    pub(super) fn edition_label(&self) -> &'static str {
        match self.is_replicate { Some(true) => "复刻", Some(false) => "原版", None => "期次未知" }
    }

    pub(super) fn start_year(&self) -> Option<i32> {
        beijing_time(self.start).map(|time| time.year())
    }

    pub(super) fn matches_filters(&self, query: &crate::search_select::SearchQuery, category: Option<Category>, edition: Option<bool>, year: Option<i32>) -> bool {
        category.is_none_or(|value| self.category() == value)
            && year.is_none_or(|value| self.start_year() == Some(value))
            // Older activity tables may not specify an edition. Unknown is not original.
            && edition.is_none_or(|value| self.is_replicate == Some(value))
            && (query.is_empty() || query.matches(&self.id, &self.search_label()))
    }

    pub(super) fn category(&self) -> Category {
        Category::classify(&self.kind, &self.id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Resume,
    Day,
    Rewards,
}

impl HistoryPage {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let page = Self {
            catalog: Catalog::Idle,
            cache: CacheIndex::default(),
            catalog_generation: 0,
            slot_generation: 0,
            page: 0,
            show_filters: false,
            category: None,
            edition: None,
            year: None,
            selected: None,
            saved: None,
            search: input(window, cx, "搜索活动名称或 ID", String::new()),
            slot: input(window, cx, "存档槽名", "default".into()),
            day: input(window, cx, "1–366", "1".into()),
            phase: Phase::Resume,
            advanced: false,
            standalone: false,
            starting_roster: false,
            flow: HistoryLaunchFlow::default(),
        };
        cx.subscribe(&page.search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.history.page = 0;
                cx.notify();
            }
        })
        .detach();
        for (field,slot) in [(&page.slot,true), (&page.day,false)] {
            cx.subscribe(field, move |ui, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    ui.history.flow.clear();
                    if slot { ui.history.cache.change_slot(); }
                    cx.notify();
                }
            })
            .detach();
        }
        page
    }

    pub(crate) fn invalidate_catalog(&mut self) {
        self.catalog = Catalog::Idle;
        self.cache = CacheIndex::default();
        self.catalog_generation += 1;
        self.slot_generation += 1;
        self.selected = None;
        // 从资源库回来时保留用户所在的页签，原包、时钟和目录都必须重新核对。
        if let Some(saved) = &mut self.saved {
            *saved = SavedSlots { needs_refresh: true, ..Default::default() };
        }
        self.flow.clear();
    }

    pub(super) fn matching_activities<'a>(&'a self, query: &'a str) -> impl Iterator<Item = &'a Activity> + 'a {
        let query = crate::search_select::SearchQuery::new(query);
        let mut rows = self.catalog.rows().into_iter().flatten()
            .filter(|row| self.cache.filter.is_none_or(|key| self.cache.state(&row.id) == key))
            .filter(|row| row.matches_filters(&query, self.category, self.edition, self.year))
            .collect::<Vec<_>>();
        rows.sort_by_key(|row| self.cache.state(&row.id));
        rows.into_iter()
    }

    pub(crate) fn search_choices(&self, query: &str) -> Vec<crate::search_select::Candidate> {
        use crate::search_select::Candidate;
        self.matching_activities(query)
            .take(128)
            .map(|row| Candidate::new(self.catalog_token(&row.id), row.search_label()))
            .collect()
    }

    pub(super) fn catalog_token(&self, id: &str) -> String {
        format!("{}:{id}", self.catalog_generation)
    }

    pub(crate) fn select_candidate(&mut self, token: &str, query: Option<&str>) -> Result<()> {
        let (epoch,id) = token.split_once(':').context("活动选择无效")?;
        anyhow::ensure!(epoch.parse::<u64>().ok() == Some(self.catalog_generation), "活动目录已刷新，请重选期次");
        if let Some(query) = query {
            anyhow::ensure!(self.matching_activities(query).any(|row| row.id == id), "该期次已不符合当前筛选");
        }
        self.select(id)
    }

    pub(crate) fn select(&mut self, id: &str) -> Result<()> {
        if let Catalog::Failed(error) = &self.catalog {
            anyhow::bail!("{error}");
        }
        let index = self
            .catalog
            .rows()
            .and_then(|rows| rows.iter().position(|row| row.id == id))
            .with_context(|| format!("当前目录没有活动 {id}"))?;
        self.selected = Some(index);
        self.slot_generation += 1;
        self.saved = None;
        self.phase = Phase::Resume;
        self.advanced = false;
        self.flow.clear();
        Ok(())
    }

    pub(super) fn activity(&self) -> Option<&Activity> {
        if let Some(saved) = &self.saved {
            return saved.opened.as_ref().map(|(_, activity)| activity);
        }
        self.catalog.rows()?.get(self.selected?)
    }

    pub(crate) fn catalog_loading(&self) -> bool {
        matches!(self.catalog, Catalog::Loading)
    }
}
