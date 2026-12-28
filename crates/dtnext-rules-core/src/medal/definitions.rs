mod editions;

use super::*;
use crate::some_or;
use editions::MedalEditions;

pub struct StageList {
    pub ids: Vec<String>,
    pub halfidle: bool,
    pub activity_owned: bool,
}

impl StageList {
    pub fn parse(pkg: &Package, raw: &str) -> Self {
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
        Self {
            ids,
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MedalActivity {
    Casimir,
    Dossoles,
    Wolumonde,
    IdealCity,
    Act19side,
    Siracusano,
    Tuning,
    Volcano,
    LoneTrail,
    Firework,
    Gunsmith,
    Ruin,
    Snow,
    Halfidle,
    AutochessObjectives,
    Other,
}

impl MedalActivity {
    fn of(medal_id: &str) -> Self {
        match medal_id {
            _ if medal_id.starts_with("medal_activity_13d5_") => Self::Casimir,
            _ if medal_id.starts_with("medal_activity_12side_") => Self::Dossoles,
            _ if medal_id.starts_with("medal_activity_11d0_") => Self::Wolumonde,
            _ if medal_id.starts_with("medal_activity_20side_") => Self::IdealCity,
            _ if medal_id.starts_with("medal_activity_19side_") => Self::Act19side,
            _ if medal_id.starts_with("medal_activity_21side_") => Self::Siracusano,
            _ if medal_id.starts_with("medal_activity_29side_") => Self::Tuning,
            _ if medal_id.starts_with("medal_activity_27side_") => Self::Volcano,
            _ if medal_id.starts_with("medal_activity_25side_") => Self::LoneTrail,
            _ if act38side::is_medal(medal_id) => Self::Firework,
            _ if medal_id.starts_with("medal_activity_42side_") => Self::Gunsmith,
            _ if act44side::is_medal(medal_id) => Self::Ruin,
            _ if act46side::is_medal(medal_id) => Self::Snow,
            _ if medal_id.starts_with("medal_activity_1vhalfidle_") => Self::Halfidle,
            _ if medal_id == "medal_activity_1vautochess_01" => Self::AutochessObjectives,
            _ => Self::Other,
        }
    }
}

pub struct MedalDef {
    pub activity: MedalActivity,
    pub roster: Option<(RosterRule, usize)>,
    pub counter: Option<MedalCounter>,
    pub stages: Option<Box<StageList>>,
    pub story_ids: Option<Box<HashSet<String>>>,
    pub id: String,
    pub template: String,
    pub params: Vec<String>,
    pub pre: Vec<String>,
    pub has_reward_group: bool,
}

impl MedalDef {
    fn from_record(
        package: &Package,
        id: &str,
        record: Record<'_>,
        editions: &MedalEditions,
        roster_count: &mut usize,
    ) -> Self {
        let mut params = str_list(&record, "UnlockParam");
        let template = record.str("Template").unwrap_or("");
        editions.apply_params(package, id, template, &mut params);

        let stages = match (template, params.get(1)) {
            ("PassStageSome", Some(raw)) => Some(Box::new(StageList::parse(package, raw))),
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
            activity: MedalActivity::of(id),
            roster,
            counter: counter_definition(template, &params),
            stages,
            story_ids,
            id: id.to_owned(),
            template: template.to_owned(),
            params,
            pre: str_list(&record, "PreMedalIdList"),
            has_reward_group: record
                .list("MedalRewardGroup")
                .is_some_and(|groups| groups.len() > 0),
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
    fn build(package: &Package, editions: &MedalEditions) -> Self {
        let mut rows = Vec::new();
        let mut roster_count = 0;
        for (id, record) in package.records(MEDAL_TABLE, MEDAL_CONTAINER) {
            rows.push(MedalDef::from_record(
                package,
                id,
                record,
                editions,
                &mut roster_count,
            ));
        }
        let baseline_keys =
            baseline_keys(&rows, &activity_consumption::Targets::for_package(package));
        Self {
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

type MedalCache = Mutex<Option<(MedalEditions, Arc<MedalDefs>)>>;

pub fn medal_defs(package: &Package, now: i64) -> Arc<MedalDefs> {
    let editions = MedalEditions::at(package, now);
    let cache = package.cached_projection(MedalCache::default);
    if let Ok(guard) = cache.lock() {
        if let Some((_, defs)) = guard.as_ref().filter(|(key, _)| key == &editions) {
            return Arc::clone(defs);
        }
    }

    let defs = Arc::new(MedalDefs::build(package, &editions));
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
