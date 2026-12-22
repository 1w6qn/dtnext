use crate::rlv2::{self as engine, content::RogueTables, scene::ChoiceRow};
use dtnext_rules_core::prelude::*;

pub(in crate::rlv2) struct AfterSelection<'a, 'p, 'd> {
    pub state: &'a mut PlayerState,
    pub pkg: &'a crate::Context<'p>,
    pub detail: &'a Record<'d>,
    pub current: &'a mut Value,
    pub player: &'a mut Value,
    pub choice: &'a ChoiceRow,
    pub now: i64,
    pub finale_scene: bool,
    pub pushes: &'a mut Vec<Value>,
}

type StoryEffect = fn(AfterSelection<'_, '_, '_>) -> RuleResult<bool>;

/// Optional scene state effect between applying grants and scheduling the next
/// event. Topic-specific state and stage semantics never enter the queue reducer.
#[derive(Clone, Copy)]
pub(in crate::rlv2) struct StorySelection(Option<StoryEffect>);

impl StorySelection {
    pub(in crate::rlv2) const NONE: Self = Self(None);
    pub(in crate::rlv2) const FINALE: Self = Self(Some(rogue_1_finale));
    pub(in crate::rlv2) const OMEN: Self = Self(Some(omen_story));
    pub(in crate::rlv2) const BADGE: Self = Self(Some(badge_story));
    pub(in crate::rlv2) const COIN: Self = Self(Some(coin_story));

    pub(in crate::rlv2) fn apply(self, request: AfterSelection<'_, '_, '_>) -> RuleResult<bool> {
        match self.0 {
            Some(apply) => apply(request),
            None => Ok(false),
        }
    }
}

fn rogue_1_finale(a: AfterSelection<'_, '_, '_>) -> RuleResult<bool> {
    if a.finale_scene {
        engine::rogue_1_endings::update_route(a.current, a.player);
    }
    Ok(false)
}

fn omen_story(a: AfterSelection<'_, '_, '_>) -> RuleResult<bool> {
    let (changed, pushes) = engine::rogue_3_story::select(a.state, a.current, a.player, &a.choice.id)?;
    a.pushes.extend(pushes);
    Ok(changed)
}

fn badge_story(a: AfterSelection<'_, '_, '_>) -> RuleResult<bool> {
    let changed = engine::rogue_4_story::apply_choice(
        a.state, a.pkg, a.detail, a.current, a.player, &a.choice.id, a.now, a.pushes,
    )?;
    if matches!(a.choice.id.as_str(), "choice_ro4_normal6_1" | "choice_ro4_normal6_2") {
        a.pushes.extend(engine::rogue_4_era::start_prosperity(a.state, a.pkg, a.current, a.now)?);
    }
    Ok(changed)
}

fn coin_story(a: AfterSelection<'_, '_, '_>) -> RuleResult<bool> {
    use engine::{rogue_5_copper as copper, rogue_5_mechanics as garden};
    if a.pkg.enum_name("enum__Torappu_RoguelikeGameChoiceType", a.choice.ty) == Some("PACIFY_WRATH") {
        copper::pacify(a.state, a.pkg, a.current)?;
    }
    let Some((zone, stage)) = garden::ending_boss_choice(a.pkg, &a.choice.id, &a.choice.item_id)? else {
        return Ok(false);
    };
    if !engine::choice::stage_exists(a.detail, &stage) || !garden::replace_boss(&mut a.current["map"], zone, &stage) {
        return Err(RuleError::internal("界园结局关卡或地图缺失"));
    }
    if zone == 5 && !garden::continues(a.current, zone) {
        garden::change_ending(a.player, "ro5_ending_2");
    }
    Ok(true)
}

/// LOWER is the native requirement whose lock copy says 严格大于. It
/// never spends vision. An unproven comparator does not open the option.
pub(in crate::rlv2) fn vision_choice_allows(
    pkg: &Package, theme: &str, current: &Value, id: &str,
) -> Option<bool> {
    if theme != engine::rogue_3_story::THEME {
        return None;
    }
    let rule = pkg.rogue_module(theme)?.table("Vision")?.dict_record("VisionChoices", id)?;
    let threshold = rule.i64_or_zero("Value");
    Some(
        pkg.enum_name("enum__Torappu_RoguelikeVisionModuleData_VisionChoiceCheckType", rule.i64_or_zero("Type"))
            == Some("LOWER")
            && current["module"]["vision"]["value"].i64_or_zero() > threshold,
    )
}

fn music_round(row: &ChoiceRow) -> Option<(u8, usize)> {
    let number = row.id.strip_prefix("choice_3_")?.parse::<u8>().ok()?;
    if !(1..=5).contains(&number) || row.ty != 3 { return None; }
    let chance = row.description.strip_prefix("消耗<@ro.lose>3</>源石锭，<@ro1.get>")?
        .strip_suffix("%</>概率获得“那个东西”")?.parse().ok()?;
    (1..=100).contains(&chance).then_some(())?;
    (number != 5 || chance == 100).then_some((number, chance))
}

pub(in crate::rlv2) fn castle_music_menu(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    let suffix = scene.strip_prefix("scene_3_")?;
    let row = detail.dict_record("ChoiceScenes", scene)?;
    if row.str("Title") != Some("音乐挑战") { return None; }
    if suffix == "5" {
        let reward = engine::scene::find_choice(detail, "choice_3_6")?;
        return (reward.item_id == "rogue_1_relic_m03" && reward.ty == 4)
            .then(|| vec![reward.id]);
    }
    let step = if suffix == "enter" { 0 } else { suffix.parse::<u8>().ok()? };
    if step >= 5 { return None; }
    let row = engine::scene::find_choice(detail, &format!("choice_3_{}", step + 1))?;
    music_round(&row)?;
    let leave = if step == 0 { "choice_3_7" } else { "choice_3_8" };
    detail.dict_record("Choices", leave)?;
    Some(vec![row.id, leave.into()])
}

pub(in crate::rlv2) fn authored_chance_destination(
    detail: &Record<'_>, theme: &str, scene: &Value, row: &ChoiceRow, now: i64, index: &str,
) -> RuleResult<Option<String>> {
    if theme == "rogue_2" {
        return engine::rogue_2_events::feeding_branch(detail, scene, row, now, index);
    }
    if theme != "rogue_1" || !matches!(row.id.as_str(),
        "choice_3_1" | "choice_3_2" | "choice_3_3" | "choice_3_4" | "choice_3_5") {
        return Ok(None);
    }
    let (round, chance) = music_round(row).or_bad_request("原包缺少音乐挑战本轮的明确概率")?;
    let origin = if round == 1 { "scene_3_enter".to_owned() } else { format!("scene_3_{}", round - 1) };
    RuleError::reject_if(scene["id"].as_str() != Some(origin.as_str()), "音乐挑战选项不属于当前轮")?;
    let mut rng = engine::SeededRng::new(engine::seed(now, theme, &format!("music|{index}|{round}")));
    let next = if engine::rng_below(&mut rng, 100) < chance { 5 } else { round };
    let next = format!("scene_3_{next}");
    RuleError::reject_if(castle_music_menu(detail, &next).is_none(), "原包缺少音乐挑战对应的续幕")?;
    Ok(Some(next))
}

pub(in crate::rlv2) fn project_destination(theme: &str, now: i64, index: &str, row: &mut ChoiceRow) {
    if row.id == "choice_ro3_ex3_1" {
        let mut rng = engine::SeededRng::new(engine::seed(now, theme, index));
        row.next_scene = format!("scene_ro3_ex3_{}", 1 + engine::rng_below(&mut rng, 5));
    } else if let Some(scene) = engine::rogue_4_story::auction_result(&row.id, now, index) {
        row.next_scene = scene;
    }
}

pub(in crate::rlv2) fn choice_dequantization(
    pkg: &Package, theme: &str, current: &Value, kind: &str, event: &str, choice: &str,
) -> Option<engine::rogue_3_chaos::ChoiceDequantization> {
    use engine::event_kind::{BATTLE_BOSS, BATTLE_ELITE, BATTLE_NORMAL, BATTLE_SHOP, DUEL};
    if theme != engine::rogue_3_story::THEME || kind != "SCENE" {
        return None;
    }
    let node_type = engine::choice::cursor_node(current)?.node.field_i64("type")?;
    let battle = BATTLE_NORMAL | BATTLE_ELITE | BATTLE_BOSS | BATTLE_SHOP | DUEL;
    if node_type <= 0 || node_type & battle != 0 {
        return None;
    }
    engine::rogue_3_chaos::prepare_choice_dequantization(pkg, current, event, choice)
}

pub(in crate::rlv2) fn raise_collapse(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &mut Value, amount: i64,
) {
    let before = current["module"]["chaos"]["value"].i64_or_zero();
    engine::rogue_3_chaos::change(current, pkg, amount);
    engine::rogue_3_chaos::growth_reward(state, pkg, current, player, before);
}

pub(in crate::rlv2) fn spend_vision(
    pkg: &Package, theme: &str, current: &mut Value, player: &mut Value, amount: i64,
) {
    if theme == engine::rogue_3_story::THEME {
        engine::rogue_3_chaos::change_vision(current, pkg, -amount);
        if let Some(module_player) = current.get("player") {
            player["property"]["hp"] = module_player["property"]["hp"].clone();
        }
    } else {
        let value = current["module"]["vision"]["value"].i64_or_zero();
        if let Some(module) = current.get_mut("module") {
            engine::exploration::set_vision_value(module, value - amount, engine::exploration::vision_max(pkg, theme));
        }
    }
}

pub(in crate::rlv2) fn project_commission_followups(
    state: &mut PlayerState, pkg: &Package, current: &Value, player: &mut Value,
    before: Option<i64>, events: &mut [Value], now: i64,
) {
    engine::rogue_2_commission::resources(player, current, before);
    for event in events {
        engine::rogue_2_commission::continue_reward(state, pkg, current, event, now);
        let seq = event["index"].str_or_empty().to_owned();
        if let Some(scene) = event.pointer_mut("/content/scene") {
            engine::rogue_2_events::project_terminal(state, current, scene, &seq, now);
        }
    }
}

pub(in crate::rlv2) fn project_badge_followups(state: &mut PlayerState, current: &Value, events: &mut [Value]) {
    for event in events {
        if let Some(scene) = event.pointer_mut("/content/scene") {
            engine::rogue_4_story::filter_options(state, current, scene);
        }
    }
}

pub(in crate::rlv2) use engine::rogue_1_battle::{
    drama_id as theater_act, carnival_active, carnival_record_payment, carnival_redeem,
};
pub(in crate::rlv2) use engine::rogue_5_combat::record_hp_cost as record_copper_hp_cost;
pub(in crate::rlv2) use engine::rogue_1_endings::event_battle as route_battle;
pub(in crate::rlv2) use engine::rogue_2_archive::{lose_hp as record_archive_hp_loss, printer_roll as printer_followup};
pub(in crate::rlv2) use engine::rogue_2_commission::{
    accept as accept_commission, resource as commission_resource, gold_spent as commission_gold_spent,
};
pub(in crate::rlv2) use engine::rogue_2_progress::run_development as archive_development;
pub(in crate::rlv2) use engine::rogue_2_story::{choice_cost as archive_choice_cost, story_scene as is_archive_story};
pub(in crate::rlv2) use engine::rogue_3_chaos::sync_vision_cap;
pub(in crate::rlv2) use engine::rogue_3_exchange::battle_stage as exchange_battle;
pub(in crate::rlv2) use engine::rogue_3_story::{
    choice_stage as omen_battle, consume_relic as consume_story_relic, enter_portal as enter_omen_portal,
    portal_destination as omen_portal, relic_cost as story_relic_cost,
};
pub(in crate::rlv2) use engine::rogue_4_era::on_node_leave as era_node_leave;
pub(in crate::rlv2) use engine::rogue_4_story::{
    duel_stage as badge_duel, uses_idea as uses_idea_instead,
};
pub(in crate::rlv2) use engine::rogue_4_wish::is_all as unconditional_wish;
pub(in crate::rlv2) use engine::rogue_4_rescue::{
    TERMINAL_STAGE as TERMINAL_RESCUE_STAGE,
    TERMINAL_ZONE as TERMINAL_RESCUE_ZONE,
};
