mod editions;
mod goal;
pub use goal::MedalGoal;

use super::*;
use crate::some_or;

pub struct StageList {
    pub ids: Vec<String>,
    pub need: i64,
    pub target: i64,
    pub halfidle: bool,
    pub activity_owned: bool,
}

impl StageList {
    fn parse(pkg: &Package, raw: &str, params: &[String]) -> Self {
        let ids: Vec<_> = raw
            .split(';')
            .filter(|id| !id.trim().is_empty())
            .map(str::to_owned)
            .collect();
        let halfidle = ids
            .iter()
            .all(|id| crate::activity::halfidle_stage_belongs(id));
        let activity_owned = !halfidle
            && ids
                .iter()
                .any(|id| stage_activity_id(id).is_some() || stage_activity(pkg, id).is_some());
        let target = match param_num(params, 2, 0) {
            n if n > 0 => n,
            _ => ids.len() as i64,
        };
        Self {
            ids,
            need: param_num(params, 0, 1),
            target,
            halfidle,
            activity_owned,
        }
    }
}

pub fn story_ids(pkg: &Package, group: &str) -> Option<HashSet<String>> {
    let review = pkg.story_review(group)?;
    let stories = review.list("InfoUnlockDatas")?;
    Some(
        stories
            .records()
            .filter_map(|story| story.str("StoryId"))
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

#[derive(Default)]
pub struct MedalGroups {
    pub categories: HashSet<String>,
    pub group_dates: HashMap<String, i64>,
    pub activities: HashMap<String, BTreeSet<String>>,
    rerun_starts: Vec<i64>,
}

impl MedalGroups {
    fn load(package: &Package) -> Self {
        let mut groups = Self::default();
        let types = package.root(MEDAL_TABLE).and_then(|root| root.list("MedalTypeData"));
        for entry in dtnext_data::record::rows(types) {
            if let Some(category) = entry.nonempty_str("Key") {
                groups.categories.insert(category.to_owned());
            }
            let Some(rows) = entry.table("Value").and_then(|ty| ty.list("GroupData")) else { continue };
            for row in rows.records() {
                let activities = str_list(&row, "LinkedActIds");
                let published = row.i64("GroupGetTime").filter(|&ts| ts > 0);
                groups.link(package, str_list(&row, "MedalId"), &activities, published);
            }
        }
        for (id, row) in package.records(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO) {
            let medals = str_list(&row, "UngroupedMedalIds");
            if !medals.is_empty() {
                groups.link(package, medals, &[id.to_owned()], None);
            }
        }
        groups.rerun_starts.sort_unstable();
        groups.rerun_starts.dedup();
        groups
    }

    fn link(&mut self, package: &Package, mut ids: Vec<String>, activities: &[String], published: Option<i64>) {
        for act in activities {
            if let Some(start) = package.activity_info(act)
                .filter(|info| info.bool("IsReplicate") == Some(true))
                .and_then(|info| info.i64("StartTime"))
            {
                self.rerun_starts.push(start);
            }
        }
        for i in 0..ids.len() {
            if let Some(advanced) = package.medal(&ids[i]).and_then(|v| v.nonempty_str("AdvancedMedal")) {
                ids.push(advanced.to_owned());
            }
        }
        for id in ids {
            if let Some(date) = published {
                self.group_dates.entry(id.clone())
                    .and_modify(|start| *start = (*start).min(date)).or_insert(date);
            }
            if !activities.is_empty() {
                self.activities.entry(id).or_default().extend(activities.iter().cloned());
            }
        }
    }
}

struct MedalSchedule {
    published: i64,
    expired: Vec<(i64, i64)>,
    windows: Vec<(i64, i64)>,
}

impl MedalSchedule {
    fn load(pkg: &Package, id: &str, row: Record<'_>, groups: &MedalGroups) -> Self {
        let linked = groups.activities.get(id);
        let mut windows: Vec<_> = linked.into_iter().flatten().filter_map(|act| {
            let row = pkg.activity_info(act)?;
            let start = row.i64("StartTime")?;
            let end = row.i64("RewardEndTime")?;
            (start > 0 && end >= start).then_some((start, end))
        }).collect();
        let mut published = row.i64("DisplayTime").unwrap_or_default()
            .max(groups.group_dates.get(id).copied().unwrap_or_default())
            .max(windows.iter().map(|&(start, _)| start).min().unwrap_or_default());
        let mut expired = Vec::new();
        // MedalExpireTime 描述不可获得区间。首开前是 INIT，两次开放之间是 TEMP。
        if let Some(ranges) = row.list("ExpireTimes") {
            for range in ranges.records() {
                let Some((start, end)) = range.i64("Start").zip(range.i64("End")) else { continue };
                match range.enum_name("Type", "enum__Torappu_MedalExpireType") {
                    Some("INIT") => published = published.max(end),
                    Some("TEMP" | "PERM") => {
                        // 部分旧章把复刻首秒也记作结束时间，活动首秒已经可达成。
                        let until = if end <= 0 {
                            i64::MAX
                        } else if windows.iter().any(|&(ts, _)| ts == end) {
                            end - 1
                        } else {
                            end
                        };
                        expired.push((start, until));
                    }
                    _ => {}
                }
            }
        }
        // 没有 TEMP/PERM 的主线和故事集勋章在所属活动结束后仍能获得。
        if expired.is_empty() {
            windows.clear();
        }
        Self { published, expired, windows }
    }

    fn require_stages(&mut self, package: &Package, list: &StageList) {
        let mut opens = list.ids.iter().map(|id| {
            let zone = package.stage(id).and_then(|row| crate::stage::mainline_open_time(package, row));
            let stage = package.stage_valid_info(id).and_then(|row| row.i64("StartTs"));
            zone.max(stage).unwrap_or_default()
        }).collect::<Vec<_>>();
        opens.sort_unstable();
        if let Some(&start) = opens.get(list.target.saturating_sub(1) as usize) {
            self.published = self.published.max(start);
        }
    }
}

pub struct MedalDef {
    schedule: MedalSchedule,
    pub roster: Option<(RosterRule, usize)>,
    pub counter: Option<MedalCounter>,
    pub stages: Option<Box<StageList>>,
    pub story_ids: Option<Box<HashSet<String>>>,
    pub id: String,
    pub template: String,
    pub params: Vec<String>,
    pub pre: Vec<String>,
}

impl MedalDef {
    pub fn published_by(&self, now: i64) -> bool {
        self.schedule.published <= now
    }

    pub fn available_at(&self, now: i64) -> bool {
        self.published_by(now)
            && (self.schedule.windows.is_empty()
                || self.schedule.windows.iter().any(|&(start, end)| (start..=end).contains(&now)))
            && !self.schedule.expired.iter().any(|&(start, end)| (start..=end).contains(&now))
    }

    fn from_record(
        package: &Package,
        id: &str,
        record: Record<'_>,
        now: i64,
        groups: &MedalGroups,
        roster_count: &mut usize,
    ) -> Self {
        let mut params = str_list(&record, "UnlockParam");
        let template = record.str("Template").unwrap_or("");
        let counter = groups.resolve_params(package, now, id, template, &mut params);

        let mut schedule = MedalSchedule::load(package, id, record, groups);
        if template == "CampaignsComplete" {
            if let Some(start) = crate::backflow::campaign::campaign_root(package)
                .and_then(|root| root.list("CampaignRotateStageOpenTimes"))
                .and_then(|times| times.find_by_str("StageId", params.first()?))
                .and_then(|row| row.i64("StartTs"))
            {
                schedule.published = schedule.published.max(start);
            }
        }
        let stages = match (template, params.get(1)) {
            ("PassStageSome", Some(raw)) => {
                let list = StageList::parse(package, raw, &params);
                if record.str("MedalType") == Some("stageMedal") {
                    schedule.require_stages(package, &list);
                }
                Some(Box::new(list))
            }
            _ => None,
        };
        let roster = RosterRule::parse(template).map(|rule| {
            let slot = *roster_count;
            *roster_count += 1;
            (rule, slot)
        });
        let story_ids = match (template, params.first()) {
            ("UnlockStoryGroup", Some(group)) => story_ids(package, group).map(Box::new),
            _ => None,
        };
        Self {
            schedule,
            roster,
            counter,
            stages,
            story_ids,
            id: id.to_owned(),
            template: template.to_owned(),
            params,
            pre: str_list(&record, "PreMedalIdList"),
        }
    }
}

/// 仅依赖 troop.chars 和内容包的规则可以跨同步复用结果。
#[derive(Clone, Copy)]
pub enum RosterRule {
    Count,
    Owned,
    GainedBefore,
    Evolved,
    Phase,
    Potential,
    SkillLevel,
    Specialization,
    Favor,
}

impl RosterRule {
    fn parse(template: &str) -> Option<Self> {
        Some(match template {
            "CharNum" => Self::Count,
            "GotChars" => Self::Owned,
            "GotCharsBeforeTime" => Self::GainedBefore,
            "CharEvolveCount" => Self::Evolved,
            "CharEvolvePhase" => Self::Phase,
            "CharPotential" => Self::Potential,
            "CharSkillCount" => Self::SkillLevel,
            "CharSkillSpecCount" => Self::Specialization,
            "CharFavorCount" => Self::Favor,
            _ => return None,
        })
    }
}

pub struct MedalDefs {
    pub groups: Arc<MedalGroups>,
    pub roster_count: usize,
    pub rows: Vec<MedalDef>,
    pub positions: HashMap<String, usize>,
    pub baseline_keys: Vec<String>,
    pub tower_levels: HashMap<String, (i64, i64)>,
    pub crisis_perm_maps: HashMap<String, String>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum SavedMedal {
    Missing,
    Pending,
    Finished,
}

impl MedalDefs {
    fn build(package: &Package, now: i64, groups: Arc<MedalGroups>) -> Self {
        let mut rows = Vec::new();
        let mut roster_count = 0;
        for (id, record) in package.records(MEDAL_TABLE, MEDAL_CONTAINER) {
            rows.push(MedalDef::from_record(
                package,
                id,
                record,
                now,
                &groups,
                &mut roster_count,
            ));
        }
        let baseline_keys =
            baseline_keys(&rows, &activity_consumption::Targets::for_package(package));
        Self {
            groups,
            roster_count,
            tower_levels: load_tower_levels(package),
            crisis_perm_maps: crisis_v2_permanent_maps(&rows),
            positions: rows
                .iter()
                .enumerate()
                .map(|(i, def)| (def.id.clone(), i))
                .collect(),
            rows,
            baseline_keys,
        }
    }

    pub fn by_id(&self, id: &str) -> Option<&MedalDef> {
        self.rows.get(*self.positions.get(id)?)
    }

    pub fn saved_entries(&self, state: &mut PlayerState) -> Vec<SavedMedal> {
        // 重复定义会在同一轮观察先前的写入，保留逐条读取。
        if self.positions.len() != self.rows.len() {
            return Vec::new();
        }
        let mut entries = vec![SavedMedal::Missing; self.rows.len()];
        if let Some(rows) = state.object_rows(&["medal", "medals"]) {
            for (id, row) in rows {
                if let Some(&index) = self.positions.get(id.as_ref()) {
                    // 进度达标但尚无完成时间的勋章仍需结算和通知。
                    entries[index] = if row.get_i64("fts").is_some_and(|fts| fts > 0) {
                        SavedMedal::Finished
                    } else {
                        SavedMedal::Pending
                    };
                }
            }
        }
        entries
    }
}

impl std::ops::Deref for MedalDefs {
    type Target = [MedalDef];

    fn deref(&self) -> &Self::Target {
        &self.rows
    }
}

type MedalCache = Mutex<Option<(usize, Arc<MedalDefs>)>>;

pub fn medal_defs(package: &Package, now: i64) -> Arc<MedalDefs> {
    let groups = package.cached_projection(|| MedalGroups::load(package));
    let editions = groups.rerun_starts.partition_point(|&start| start <= now);
    let cache = package.cached_projection(MedalCache::default);
    if let Ok(guard) = cache.lock() {
        if let Some((_, defs)) = guard.as_ref().filter(|(key, _)| key == &editions) {
            return Arc::clone(defs);
        }
    }

    let defs = Arc::new(MedalDefs::build(package, now, groups));
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((editions, Arc::clone(&defs)));
    }
    defs
}

/// pack_ 和 reward_ 节点只出现在主测试地，可用其前缀辨认地图。
fn crisis_v2_permanent_maps(defs: &[MedalDef]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for def in defs {
        if def.template != "CrisisV2NodeSome" {
            continue;
        }
        let season_id = def.params.first().map(String::as_str).unwrap_or("");
        let nodes = def.params.get(1).map(String::as_str).unwrap_or("");
        if season_id.is_empty() || nodes.is_empty() {
            continue;
        }
        for node in nodes.split(';') {
            let (map_id, key) = some_or!(node.split_once('^'), continue);
            if key.starts_with("pack_") || key.starts_with("reward_") {
                out.entry(season_id.to_string())
                    .or_insert_with(|| map_id.to_string());
            }
        }
    }
    out
}

fn load_tower_levels(pkg: &Package) -> HashMap<String, (i64, i64)> {
    let mut out = HashMap::new();
    let tower_ids = some_or!(pkg.keys(TOWER_TABLE, TOWER_CONTAINER), return out);
    for tower_id in tower_ids {
        let record = some_or!(
            pkg.record(TOWER_TABLE, TOWER_CONTAINER, &tower_id),
            continue
        );
        let normal = record
            .list("Levels")
            .map(|list| list.len() as i64)
            .unwrap_or(0);
        let hard = record
            .list("HardLevels")
            .map(|list| list.len() as i64)
            .unwrap_or(0);
        out.insert(tower_id, (normal, hard));
    }
    out
}
