//! 勋章定义、前置索引与活动版本参数。

use super::*;

pub(super) struct StageList {
    pub(super) ids: Vec<String>,
    pub(super) halfidle: bool,
    pub(super) activity_owned: bool,
}

impl StageList {
    pub(super) fn parse(pkg: &Package, raw: &str) -> Self {
        let ids: Vec<_> = raw.split(';')
            .filter(|id| !id.trim().is_empty())
            .map(str::to_owned)
            .collect();
        let halfidle = ids.iter().all(|id| crate::halfidle::stage_belongs(id));
        let activity_owned = !halfidle && ids.iter().any(|id| {
            stage_activity_id(id).is_some() || stage_activity(pkg, id).is_some()
        });
        Self { ids, halfidle, activity_owned }
    }
}

pub(super) fn story_ids(pkg: &Package, group: &str) -> Option<HashSet<String>> {
    let review = pkg.record("story_review_table", "StoryReviews", group)?;
    let stories = review.list("InfoUnlockDatas")?;
    Some(
        (0..stories.len())
            .filter_map(|index| stories.table(index))
            .filter_map(|story| story.str("StoryId"))
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MedalActivity {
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

pub(super) struct MedalDef {
    pub(super) activity: MedalActivity,
    pub(super) roster_slot: Option<usize>,
    pub(super) counter_key: Option<String>,
    pub(super) stages: Option<Box<StageList>>,
    pub(super) story_ids: Option<Box<HashSet<String>>>,
    pub(super) id: String,
    pub(super) template: String,
    pub(super) params: Vec<String>,
    pub(super) pre: Vec<String>,
    pub(super) has_reward_group: bool,
}

pub(super) struct MedalDefs {
    pub(super) roster_count: usize,
    pub(super) rows: Vec<MedalDef>,
    pub(super) positions: HashMap<String, usize>,
    pub(super) baseline_keys: Vec<String>,
    pub(super) tower_levels: HashMap<String, (i64, i64)>,
    pub(super) crisis_perm_maps: HashMap<String, String>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum SavedMedal {
    Missing,
    Pending,
    Finished,
}

impl MedalDefs {
    pub(super) fn saved_entries(&self, state: &mut PlayerState) -> Vec<SavedMedal> {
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

type MedalDefsKey = (bool, bool, Option<&'static str>, bool, bool, bool, bool);

type MedalCache = Mutex<Option<(MedalDefsKey, Arc<MedalDefs>)>>;

/// 同步时需遍历全部勋章，按内容包缓存解析结果。
pub(super) fn medal_defs(package: &Package, now: i64) -> Arc<MedalDefs> {
    let original_casimir =
        crate::act13d5::edition_at(package, now, true) == Some(crate::act13d5::ORIGINAL);
    let original_lone_trail =
        crate::act25side::content::edition_at(package, now, true) == Some(crate::act25side::content::ORIGINAL);
    let firework_edition = crate::act38side::edition_at(package, now, true);
    let original_gunsmith = crate::act42side::content::edition_at(package, now, true)
        == Some(crate::act42side::content::ORIGINAL);
    let original_ruin =
        crate::act44side::edition_at(package, now, true) == Some(crate::act44side::ORIGINAL);
    let original_snow =
        crate::act46side::edition_at(package, now, true) == Some(crate::act46side::ORIGINAL);
    let original_taichi = crate::act9d0::rewarding(package, "act16d5", now);
    let key = (
        original_casimir,
        original_lone_trail,
        firework_edition,
        original_gunsmith,
        original_ruin,
        original_snow,
        original_taichi,
    );
    let cache = package.cached_projection(MedalCache::default);
    if let Ok(guard) = cache.lock() {
        if let Some((cached, defs)) = guard.as_ref() {
            if *cached == key {
                return Arc::clone(defs);
            }
        }
    }
    let mut defs = Vec::new();
    let mut roster_count = 0;
    if let Some(keys) = package.keys(MEDAL_TABLE, MEDAL_CONTAINER) {
        for id in keys {
            let Some(rec) = package.record(MEDAL_TABLE, MEDAL_CONTAINER, &id) else {
                continue;
            };
            let mut params = str_list(&rec, "UnlockParam");
            if original_casimir {
                crate::act13d5::original_medal_params(&id, &mut params);
            }
            if original_lone_trail {
                lone_trail_original_params(package, &id, &mut params);
            }
            if let Some(edition) = firework_edition {
                act38side::edition_params(package, edition, &id, &mut params);
            }
            if original_gunsmith {
                gunsmith_original_params(package, &id, &mut params);
            }
            if original_ruin {
                act44side::original_params(package, &id, &mut params);
            }
            if original_snow {
                act46side::original_params(package, &id, &mut params);
            }
            if original_taichi && id == "medal_activity_16d5_02" {
                params = vec!["act16d5".into(), "300".into()];
            }
            let template = rec.str("Template").unwrap_or("");
            let stages = match (template, params.get(1)) {
                ("PassStageSome", Some(raw)) => Some(Box::new(StageList::parse(package, raw))),
                _ => None,
            };
            // 仅限输入为 troop.chars 和内容包的模板，业务时间和其他分区不得参与。
            let roster_slot = match template {
                "CharNum" | "GotChars" | "GotCharsBeforeTime" | "CharEvolveCount"
                | "CharEvolvePhase" | "CharPotential" | "CharSkillCount"
                | "CharSkillSpecCount" | "CharFavorCount" => {
                    let slot = roster_count;
                    roster_count += 1;
                    Some(slot)
                }
                _ => None,
            };
            defs.push(MedalDef {
                activity: MedalActivity::of(&id),
                roster_slot,
                id,
                stages,
                story_ids: if template == "UnlockStoryGroup" {
                    params.first().and_then(|group| story_ids(package, group)).map(Box::new)
                } else {
                    None
                },
                counter_key: counter_key(template, &params),
                template: template.to_string(),
                params,
                pre: str_list(&rec, "PreMedalIdList"),
                has_reward_group: rec
                    .list("MedalRewardGroup")
                    .map(|groups| groups.len() > 0)
                    .unwrap_or(false),
            });
        }
    }
    let baseline_keys = baseline_keys(&defs, &activity_consumption::Targets::for_package(package));
    let defs = Arc::new(MedalDefs {
        roster_count,
        tower_levels: load_tower_levels(package),
        crisis_perm_maps: crisis_v2_permanent_maps(&defs),
        positions: defs.iter().enumerate().map(|(i, def)| (def.id.clone(), i)).collect(),
        rows: defs,
        baseline_keys,
    });
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((key, Arc::clone(&defs)));
    }
    defs
}

fn lone_trail_original_params(pkg: &Package, id: &str, params: &mut Vec<String>) {
    use crate::act25side::content::ORIGINAL;

    match id {
        "medal_activity_25side_02" => {
            if let Some(end) = edition_params::reward_deadline(pkg, ORIGINAL) {
                if let Some(deadline) = params.get_mut(1) {
                    *deadline = end;
                }
            }
        }
        "medal_activity_25side_03" => {
            *params = edition_params::coin_cost(ORIGINAL, "act25side_token_fdrchips", 4_000).into();
        }
        "medal_activity_25side_05" => {
            if let Some(ids) = params.first_mut() {
                *ids = ids.replace("25sreActivity_", "25sideActivity_");
            }
        }
        "medal_activity_25side_07" => {
            if let Some(edition) = params.first_mut() {
                *edition = ORIGINAL.into();
            }
        }
        _ => {}
    }
}

fn gunsmith_original_params(pkg: &Package, id: &str, params: &mut [String]) {
    use crate::act42side::content::{ORIGINAL, RERUN, schedule};
    match (id, params) {
        ("medal_activity_42side_02", [_, deadline, ..]) => {
            if let Some(window) = schedule(pkg, ORIGINAL) {
                *deadline = window.reward_end.to_string();
            }
        }
        ("medal_activity_42side_03", [edition, coin, amount, ..]) if edition == RERUN => {
            [*edition, *coin, *amount] =
                edition_params::coin_cost(ORIGINAL, "act42side_token_pacifier", 4_000);
        }
        ("medal_activity_42side_05", [missions, ..]) => {
            *missions = missions.replace("42sreActivity_", "42sideActivity_");
        }
        ("medal_activity_42side_06" | "medal_activity_42side_10" | "medal_activity_42side_105", [edition, ..]) => {
            *edition = ORIGINAL.to_owned();
        }
        _ => {}
    }
}

pub(super) fn wolumonde_original_params(def: &MedalDef) -> Option<Vec<String>> {
    match def.id.as_str() {
        "medal_activity_11d0_09" => {
            Some(edition_params::coin_cost("act11d0", "act11d0_token_currency", 4_000).into())
        }
        "medal_activity_11d0_10" | "medal_activity_11d0_11" => {
            let mut params = def.params.clone();
            let missions = params.first_mut()?;
            *missions = missions.replace("5sreActivity_", "11D0Activity_");
            Some(params)
        }
        _ => None,
    }
}

pub(super) fn act19side_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act19side::ORIGINAL;

    match def.id.as_str() {
        "medal_activity_19side_03" => {
            let end = edition_params::reward_deadline(pkg, ORIGINAL)?;
            Some(vec![def.params.first()?.clone(), end])
        }
        "medal_activity_19side_04" => {
            Some(edition_params::coin_cost(ORIGINAL, "act19side_token_reagents", 4_000).into())
        }
        "medal_activity_19side_05" => edition_params::mission_group(pkg, ORIGINAL, None),
        _ => None,
    }
}

pub(super) fn ideal_city_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    let id = crate::act20side::ORIGINAL;
    match def.id.as_str() {
        "medal_activity_20side_02" => {
            let end = edition_params::reward_deadline(pkg, id)?;
            Some(vec![def.params.first()?.clone(), end])
        }
        "medal_activity_20side_03" => {
            Some(edition_params::coin_cost(id, crate::act20side::coin(id)?, 4_000).into())
        }
        "medal_activity_20side_04" => edition_params::mission_group(pkg, id, Some(50)),
        _ => None,
    }
}

pub(super) fn siracusano_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act21side::{economy::ORIGINAL_COIN, ORIGINAL};

    match def.id.as_str() {
        "medal_activity_21side_03" => {
            let mut params = def.params.clone();
            *params.get_mut(1)? = edition_params::reward_deadline(pkg, ORIGINAL)?;
            Some(params)
        }
        "medal_activity_21side_04" => {
            Some(edition_params::coin_cost(ORIGINAL, ORIGINAL_COIN, 4_000).into())
        }
        "medal_activity_21side_05" => {
            let mut params = def.params.clone();
            let missions = params.first_mut()?;
            *missions = missions.replace("21sreActivity_", "21sideActivity_");
            Some(params)
        }
        _ => None,
    }
}

pub(super) fn volcano_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    let id = crate::act27side::ORIGINAL;
    match def.id.as_str() {
        "medal_activity_27side_02" => {
            let end = edition_params::reward_deadline(pkg, id)?;
            Some(vec![def.params.first()?.clone(), end])
        }
        "medal_activity_27side_04" => edition_params::mission_group(pkg, id, None),
        _ => None,
    }
}

pub(super) fn tuning_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act29side::ORIGINAL;

    match def.id.as_str() {
        "medal_activity_29side_02" => {
            let deadline = edition_params::reward_deadline(pkg, ORIGINAL)?;
            Some(vec![def.params.first()?.clone(), deadline])
        }
        "medal_activity_29side_03" => {
            Some(edition_params::coin_cost(ORIGINAL, "act29side_token_erin", 4_000).into())
        }
        "medal_activity_29side_05" => edition_params::mission_group(pkg, ORIGINAL, None),
        "medal_activity_29side_06" => Some(vec![ORIGINAL.into(), "20".into()]),
        "medal_activity_29side_10" | "medal_activity_29side_105" => {
            Some(vec![ORIGINAL.into(), def.params.get(1)?.clone()])
        }
        _ => None,
    }
}
