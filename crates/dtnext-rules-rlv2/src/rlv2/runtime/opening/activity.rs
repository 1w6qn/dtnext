use crate::rlv2::{
    common,
    content::RogueTables,
    runtime::{profile::{Mode, Topic},
    },
};
use dtnext_rules_core::prelude::*;

struct SeedWindow<'a> {
    definition: Record<'a>,
    mode: i64,
    start: i64,
    end: i64,
    badges: bool,
}

impl<'a> SeedWindow<'a> {
    fn from(pkg: &Package, detail: &Record<'a>, id: &str) -> Option<Self> {
        let activity = detail.table("Activity")?;
        let basic = activity.dict_record("BasicDatas", id)?;
        if basic.str("Id") != Some(id)
            || basic.bool("IsPresentSeedMode") != Some(true)
            || pkg.enum_name("enum__Torappu_RoguelikeActivityType", basic.i64("Type")?)
                != Some("SEED_MODE")
        {
            return None;
        }
        let definition = activity
            .table("ActivityTable")?
            .dict_record("SeedModeDict", id)?;
        let start = basic.i64("StartTime")?;
        let end = basic.i64("EndTime")?;
        (start > 0 && start <= end).then_some(Self {
            definition,
            start,
            end,
            mode: basic.i64("ValidMode")?,
            badges: basic.bool("IsUnlockBadge") == Some(true),
        })
    }

    fn open(&self, now: i64) -> bool {
        (self.start..=self.end).contains(&now)
    }

    fn accepts(&self, detail: &Record<'_>, theme: &str, seed: &str) -> bool {
        if self
            .definition
            .records("OfficialSeedDataList")
            .any(|s| s.nonempty_str("Seed") == Some(seed))
        {
            return true;
        }
        let mut parts = seed.split(',');
        let (Some(body), Some(bound_topic), Some(grade), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return false;
        };
        if body.starts_with("DTNX1") && crate::rlv2::random::RunRandom::local_share_root(body).is_none() {
            return false;
        }
        !body.is_empty()
            && !body.chars().any(char::is_control)
            && bound_topic == theme
            && grade.parse::<i64>().is_ok_and(|suggested| {
                detail.records("Difficulties").any(|row| {
                    row.i64("ModeDifficulty") == Some(self.mode)
                        && row.i64_or_zero("Grade") == suggested
                })
            })
    }
}

// PlayerRogueActivity serializes this member with [JsonProperty("SEED_MODE")].
const SEEDS: &str = "SEED_MODE";

fn explored(outer: &Value) -> bool {
    outer["record"]["modeCnt"]["NORMAL"].i64_or_zero() > 0
        || outer["record"]["history"]
            .array_items()
            .any(|r| r["mode"] == "NORMAL")
        || outer["record"]["endingCnt"]["NORMAL"]
            .object_values()
            .any(|n| n.i64_or_zero() > 0)
        || common::band_grades(outer).next().is_some()
}

fn entry_state(row: &Value) -> i64 {
    let value = &row["unlockState"]["state"];
    value.as_i64().unwrap_or_else(|| match value.as_str() {
        Some("UNLOCKED_PLAYED") => 2,
        Some("UNLOCKED_UNPLAYED") => 1,
        _ => 0,
    })
}

fn unlocked(outer: &Value, id: &str) -> bool {
    entry_state(&outer["activity"][SEEDS][id]) > 0 || explored(outer)
}

fn publish(
    state: &mut PlayerState,
    theme: &str,
    id: &str,
    stage: i64,
    seed: Option<&str>,
) -> RuleResult {
    let path = ["rlv2", "outer", theme, "activity", SEEDS, id];
    let old = state.get(&path).unwrap_or(Value::Null);
    let mut row = old.clone();
    if old.is_null() || entry_state(&old) < stage {
        row["unlockState"] = json!({"state":stage, "progress":[i64::from(stage>0),1]});
    }
    if let Some(seed) = seed {
        row["seed"] = json!(seed);
    }
    if row != old {
        state.set_value(&path, row)?;
    }
    Ok(())
}

pub fn set_activity_seed(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    id: &str,
    seed: &str,
) -> RuleResult<i64> {
    let Some(detail) = pkg.rogue_detail(theme) else {
        return Ok(4);
    };
    let Some(window) = SeedWindow::from(pkg, &detail, id) else {
        return Ok(4);
    };
    if !window.open(now)
        || crate::rlv2::current_theme(state).is_some()
        || !common::topic_open(state, pkg, theme, now)
    {
        return Ok(4);
    }
    let outer = state.get(&["rlv2", "outer", theme]).unwrap_or_default();
    if !unlocked(&outer, id) {
        return Ok(4);
    }
    // The native panel accepts up to 80 UTF-16 code units. Foreign generators
    // are opaque: accepting their token does not imply reproducing their map.
    if seed.is_empty() || seed.encode_utf16().count() > 80 {
        return Ok(1);
    }
    if !window.accepts(&detail, theme, seed) {
        return Ok(6);
    }
    publish(state, theme, id, 1, Some(seed))?;
    Ok(0)
}

pub(super) struct ActiveSeed {
    id: String,
    pub(super) seed: String,
    end: i64,
    badges: bool,
}

pub(super) fn resolve(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    theme: &str,
    id: Option<&str>,
    mode: Mode,
    now: i64,
) -> RuleResult<Option<ActiveSeed>> {
    let Some(id) = id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let window = SeedWindow::from(pkg, detail, id).or_bad_request("当前主题没有该预设参数活动")?;
    RuleError::reject_if(!window.open(now), "集成战略活动不在原包开放时段")?;
    RuleError::reject_if(
        window.mode != crate::rlv2::mode_id(mode.id()),
        "集成战略活动不支持该模式",
    )?;
    let outer = state.get(&["rlv2", "outer", theme]).unwrap_or_default();
    RuleError::reject_if(!unlocked(&outer, id), "请先完成一次常规探索")?;
    let seed = outer["activity"][SEEDS][id]
        .get("seed")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_bad_request("尚未设置预设参数")?;
    RuleError::reject_if(
        !window.accepts(detail, theme, seed),
        "预设参数不属于当前主题",
    )?;
    Ok(Some(ActiveSeed {
        id: id.to_owned(),
        seed: seed.to_owned(),
        end: window.end,
        badges: window.badges,
    }))
}

impl ActiveSeed {
    pub(super) fn bind(
        &self,
        state: &mut PlayerState,
        game: &mut Value,
        theme: &str,
    ) -> RuleResult {
        game["activity"] = json!(self.id);
        crate::ext::ext_set(state, &["rlv2", "run", "seed"], json!(self.seed))?;
        crate::ext::ext_set(
            state,
            &["rlv2", "run", "seedActivity"],
            json!({"end":self.end,"badges":self.badges}),
        )?;
        let scope = ["rlv2", "progress", theme, "unrestrictedGrade"];
        if crate::ext::ext_get_i64(state, &scope).is_none() {
            let outer = state.get(&["rlv2", "outer", theme]).unwrap_or_default();
            let grade = common::best_grade_with_history(
                &outer,
                &format!(
                    "ro{}_ending_",
                    theme.strip_prefix("rogue_").unwrap_or(theme)
                ),
            )
            .unwrap_or(-1);
            crate::ext::ext_set_i64(state, &scope, grade)?;
        }
        publish(state, theme, &self.id, 2, None)
    }
}

pub(in crate::rlv2) fn eligible_grade(
    state: &mut PlayerState,
    outer: &Value,
    theme: &str,
    prefix: &str,
) -> Option<i64> {
    match crate::ext::ext_get_i64(state, &["rlv2", "progress", theme, "unrestrictedGrade"]) {
        Some(grade) => common::band_grades(outer)
            .filter(|(id, _)| id.starts_with(prefix))
            .map(|(_, n)| n)
            .chain(Some(grade))
            .filter(|&g| g >= 0)
            .max(),
        None => common::best_grade_with_history(outer, prefix),
    }
}

pub(in crate::rlv2) fn note_unrestricted_win(
    state: &mut PlayerState,
    theme: &str,
    grade: i64,
) -> RuleResult {
    let path = ["rlv2", "progress", theme, "unrestrictedGrade"];
    if crate::ext::ext_get_i64(state, &path).is_some_and(|best| grade > best) {
        crate::ext::ext_set_i64(state, &path, grade)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn ending_open(outer: &Value, ending: &str) -> bool {
    outer["record"]["endingCnt"]
        .object_values()
        .any(|mode| mode[ending].i64_or_zero() > 0)
        || common::band_grades(outer).any(|(id, _)| id == ending)
}

pub(in crate::rlv2) fn is_seeded(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, &["rlv2", "run", "seedActivity", "end"]).is_some()
}

pub(in crate::rlv2) fn allow_badges(state: &mut PlayerState) -> bool {
    crate::ext::ext_get(state, &["rlv2", "run", "seedActivity", "badges"])
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

pub fn seed_expiry_due(state: &mut PlayerState, now: i64) -> bool {
    crate::ext::ext_get_i64(state, &["rlv2", "run", "seedActivity", "end"])
        .is_some_and(|end| now > end)
        && state
            .get(&["rlv2", "current", "player", "pending"])
            .is_some_and(|p| !p.array_items().any(|e| e["type"] == "GAME_SETTLE"))
}

pub fn expire_seed_activity(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<bool> {
    if !seed_expiry_due(state, now) {
        return Ok(false);
    }
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).apply(|candidate, pkg, now| {
        super::actions::queue_termination(candidate, pkg, now, crate::rlv2::route::RunTermination::ActivityExpired)?;
        Ok(true)
    })
}

pub(in crate::rlv2) fn supports_seeds(pkg: &Package, theme: &str) -> bool {
    let Some(detail) = pkg.rogue_detail(theme) else { return false; };
    let Some(activity) = detail.table("Activity") else { return false; };
    dtnext_data::record::key_values(activity.list("BasicDatas")).any(|(id,_)| SeedWindow::from(pkg, &detail, id).is_some())
}

pub fn sync_seed_activities(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    for topic in Topic::ALL {
        let theme = topic.id();
        let Some(detail) = pkg.rogue_detail(theme) else {
            continue;
        };
        let Some(activity) = detail.table("Activity") else {
            continue;
        };
        let Some(outer) = state
            .get(&["rlv2", "outer", theme])
            .filter(Value::is_object)
        else {
            continue;
        };
        for (id, _) in dtnext_data::record::key_values(activity.list("BasicDatas")) {
            if SeedWindow::from(pkg, &detail, id).is_some_and(|w| w.open(now))
                && common::topic_open(state, pkg, theme, now)
            {
                publish(state, theme, id, i64::from(unlocked(&outer, id)), None)?;
            }
        }
    }
    Ok(())
}
