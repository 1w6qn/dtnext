use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use super::super::{ExplorationCounts, authored_reopen_cooldown_active, common, development};
use crate::ext::{ext_get_i64, ext_set};
use dtnext_rules_core::prelude::*;

const THEME: &str = "rogue_3";
const OUTER: &[&str] = &["rlv2", "outer", THEME];
const SNAPSHOT: &[&str] = &["rlv2", "run", "samiCulture"];
fn culture(state: &mut PlayerState) -> Option<Value> {
    development::run_nodes(state, THEME)
}

fn culture_value(pkg: &Package, unlocked: Option<&Value>, key: &str) -> i64 {
    development::theme_display_total(pkg, THEME, unlocked, key)
}

pub(crate) fn sample_efficiency(state: &mut PlayerState, pkg: &Package) -> i64 {
    100 + culture_value(pkg, culture(state).as_ref(), "display_grow_point")
}

pub(in crate::rlv2) fn prepare(
    state: &mut PlayerState,
    pkg: &Package,
    game: &Value,
    player: &mut Value,
) -> RuleResult {
    let mut unlocked = state
        .get(&["rlv2", "outer", THEME, "buff", "unlocked"])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    if let Some(nodes) = development::theme_developments(pkg, THEME) {
        development::unlock_difficulty_links(nodes, &mut unlocked);
    }
    for (display, property) in [
        ("display_gold", "gold"),
        ("display_squad_capacity", "capacity"),
    ] {
        super::super::add_property_i64(
            player,
            property,
            culture_value(pkg, Some(&unlocked), display),
        );
    }
    let hp = culture_value(pkg, Some(&unlocked), "display_hp");
    super::super::add_hp(player, "max", hp);
    super::super::add_hp(player, "current", hp);
    ext_set(state, SNAPSHOT, unlocked)?;
    let learned = culture(state);
    let gold = native_growth::linked(pkg,THEME,learned.as_ref(),game,Growth::OpeningGold,None);
    super::super::add_property_i64(player, "gold", gold);
    Ok(())
}

pub(in crate::rlv2) fn battle_runes(state: &mut PlayerState, pkg: &Package, current: &Value) -> Vec<Value> {
    use crate::rlv2::buffs::{Phase, View};
    if current["game"]["theme"].as_str() != Some(THEME) { return Vec::new(); }
    let unlocked = culture(state);
    let growth = View::for_run(pkg, current).with_unlocked(unlocked.as_ref()).growth(Phase::Battle);
    development::battle_growth_runes(&growth, false)
}

pub(in crate::rlv2) fn battle_exp(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    base_exp: i64,
) -> i64 {
    use crate::rlv2::buffs::{EffectQuery, Phase, Stack, View};
    let learned = culture(state);
    let growth = View::for_run(pkg, current).with_unlocked(learned.as_ref()).growth(Phase::AfterBattle);
    let exp = growth.percentages(EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", "rogue_3_exp")).sum::<i64>();
    let percent = 100 + super::chaos::chaos_exp_bonus(pkg, current) + exp;
    base_exp.saturating_mul(percent) / 100
}

pub(in crate::rlv2) fn perfect_battle(
    state: &mut PlayerState,
    pkg: &Package,
    game: &Value,
    player: &mut Value,
) {
    let hp = player["property"]["hp"]["current"].i64_or_zero();
    let heal = native_growth::amount(pkg, THEME, culture(state).as_ref(), Growth::PerfectHeal, Some(hp));
    if heal > 0 {
        super::super::add_hp(player, "current", heal);
        super::super::clamp_hp_current(player);
    }
    let learned = culture(state);
    let shield = native_growth::linked(pkg,THEME,learned.as_ref(),game,Growth::PerfectShield,Some(hp));
    super::super::add_property_i64(player, "shield", shield);
}

pub(in crate::rlv2) fn enter_zone(state: &mut PlayerState, pkg: &Package, current: &mut Value, zone: i64) {
    if zone == 3 {
        let vision = native_growth::run(state, pkg, THEME, Growth::ThirdFloorVision);
        if vision > 0 { super::chaos::grant_vision(state, current, pkg, vision); }
    }
}

fn highest_clear(outer: &Value) -> Option<i64> {
    common::band_grades(outer)
        .filter(|(id, _)| id.starts_with("ro3_ending_") && *id != "ro3_ending_c")
        .map(|(_, grade)| grade)
        .max()
}

fn normal_played(state: &mut PlayerState, outer: &Value) -> bool {
    ext_get_i64(state, &["rlv2", "progress", THEME, "played"]) == Some(1)
        || ExplorationCounts::load(state, THEME).played_normal()
        || outer["record"]["stageCnt"]
            .as_object()
            .is_some_and(|stages| !stages.is_empty())
        || outer["buff"]["score"].i64_or_zero() > 0
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    args: &super::super::CreateGameArgs,
    mode: &str,
    now: i64,
) -> RuleResult {
    RuleError::reject_if(super::super::current_theme(state).is_some(), "请先结算当前集成战略对局")?;
    let grade = args.mode_grade;
    RuleError::reject_if(!common::difficulty_open(detail, mode, grade, now), "该行动难度尚未开放")?;
    let outer = state.get(OUTER).unwrap_or(Value::Null);
    RuleError::reject_if(mode == "NORMAL" && !common::normal_available(&outer, grade, highest_clear(&outer)), "请先完成上一级挑战自然")?;
    // 导入的存档可能缺少旧对局记录，已解锁的模式仍然有效。
    if mode != "NORMAL" && !normal_played(state, &outer)
        && outer["collect"]["modeGrade"][mode][grade.to_string()]["state"].i64_or_zero() == 0
    {
        return Err(RuleError::bad_request("请先完成一次常规行动"));
    }
    super::super::rogue_3_modes::check_entry(
        state,
        pkg,
        detail,
        mode,
        args.predefined_id.as_deref().unwrap_or_default(),
        now,
    )?;
    RuleError::reject_if(authored_reopen_cooldown_active(state, pkg, THEME, mode, now), "萨米探索尚在开局冷却中")?;
    Ok(())
}

fn project_grades(outer: &mut Value, detail: &Record<'_>, now: i64) {
    let highest = highest_clear(outer);
    for mode in ["NORMAL", "MONTH_TEAM", "CHALLENGE"] {
        for (grade, row) in common::mode_grades(detail, mode) {
            if !common::enrollment_open(detail, row.str("EnrollId"), now) {
                continue;
            }
            let status = if mode == "NORMAL" {
                common::normal_grade_state(grade, highest)
            } else {
                i64::from(outer["collect"]["mode"][mode]["state"].i64_or_zero() > 0)
            };
            common::sync_grade(outer, mode, grade, status);
        }
    }
}

fn unlock_band(outer: &mut Value, id: &str) {
    let slot = &mut outer["collect"]["band"][id];
    if slot["state"].i64_or_zero() == 0 {
        *slot = json!({"state":1,"progress":null});
    }
}

pub fn sync(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    let detail = some_or!(pkg.rogue_detail(THEME), return Ok(()));
    let start = some_or!(pkg.rogue_topic(THEME).and_then(|topic| topic.i64("StartTime")), return Ok(()));
    if now < start {
        return Ok(());
    }
    if state.object_len(OUTER).is_none() {
        let init = some_or!(super::super::find_init_row(&detail, "NORMAL", 0, None), return Ok(()));
        super::super::ensure_outer_theme(state, pkg, THEME, &detail, &init)?;
    }
    let mut outer = some_or!(state.get(OUTER), return Ok(()));
    let before = outer.clone();
    let rules = super::super::growth_bands::for_package(pkg);
    if let Some(init) = super::super::find_init_row(&detail, "NORMAL", 0, None) {
        for band in dtnext_data::record::strings(init.list("InitialBandRelic")).filter(|band| rules.initial(THEME, band)) {
            unlock_band(&mut outer, band);
        }
    }
    for band in rules.owned(THEME, before.pointer("/buff/unlocked")) {
        unlock_band(&mut outer, band);
    }
    let played = normal_played(state, &outer);
    super::super::rogue_3_modes::sync_outer(state, pkg, &detail, &mut outer, played, now);
    project_grades(&mut outer, &detail, now);
    for section in ["collect", "monthTeam", "challenge"] {
        if outer[section] != before[section] {
            state.set_value(&["rlv2", "outer", THEME, section], outer[section].take())?;
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn has_clear(state: &mut PlayerState, ending: &str) -> bool {
    if ExplorationCounts::load(state, THEME).ending_count("NORMAL", ending) > 0 {
        return true;
    }
    state
        .get(&["rlv2", "outer", THEME, "record", "bandCnt"])
        .and_then(|rows| {
            rows.as_object().map(|bands| {
                bands
                    .values()
                    .any(|band| band[ending].i64_or_zero() > 0)
            })
        })
        .unwrap_or(false)
}

pub(crate) fn settle(
    state: &mut PlayerState,
    pkg: &Package,
    outer: &mut Value,
    current: &Value,
    brief: &Value,
    success: bool,
    now: i64,
) -> RuleResult {
    let detail = some_or!(pkg.rogue_detail(THEME), return Ok(()));
    let mode = brief["mode"].str_or_empty();
    let ending = brief["ending"].str_or_empty();
    if success && !ending.is_empty() {
        let grade = (mode == "NORMAL" && ending != "ro3_ending_c").then(|| brief["modeGrade"].i64_or_zero());
        let counts = ExplorationCounts::record(state, THEME, mode, grade, Some(ending))?;
        let count = ["NORMAL", "MONTH_TEAM"].into_iter()
            .map(|mode| counts.ending_count(mode, ending))
            .fold(0_i64, i64::saturating_add);
        crate::rlv2::endbook::project_witnessed_clear(pkg, &detail, THEME, outer, ending, count, now);
        if matches!(mode, "NORMAL" | "MONTH_TEAM") {
            crate::rlv2::endbook::project_battle_conditions(state, pkg, &detail, outer, ending, now);
        }
    }
    if mode != "NORMAL" {
        return Ok(());
    }
    if !normal_played(state, outer) {
        // 失败的正式探索也会开放后续模式；modeCnt 只记录成功结局。
        ext_set(state, &["rlv2", "progress", THEME, "played"], json!(1))?;
    }
    common::settle_standard_bands(state, pkg, THEME, outer, current, brief, success && !ending.is_empty());
    if success && !ending.is_empty() {
        if let Some(band) = brief["band"].as_str().filter(|id| !id.is_empty()) {
            let grade = brief["modeGrade"].i64_or_zero();
            common::record_band(outer, band, ending, grade, 0);
        }
    }
    super::super::rogue_3_modes::sync_outer(state, pkg, &detail, outer, true, now);
    project_grades(outer, &detail, now);
    Ok(())
}
