use super::*;

pub(super) const DEVELOPMENTS: &[&str] = &["rlv2", "run", "sarkaz", "developments"];

pub(crate) fn narrator(
    pkg: &Package,
    detail: &Record<'_>,
    predefined: Option<&str>,
    mode: &str,
    now: i64,
) -> RuleResult<Option<Value>> {
    if mode != "MONTH_TEAM" {
        return Ok(None);
    }
    let id = predefined.unwrap_or_default();
    let member = crate::monthly::monthly_member(pkg, detail, THEME, id, now)
        .or_bad_request("讲述者尚未开放")?;
    crate::monthly::build_character(pkg, THEME, member).map(Some)
}

pub(crate) fn finish_narrator(
    state: &mut PlayerState,
    pkg: &Package,
    mut current: Value,
) -> RuleResult {
    let path = ["rlv2", "run", "mappedCharacter"];
    let character = crate::ext::ext_get(state, &path).or_bad_request("没有待加入的讲述者")?;
    current["troop"]["chars"]["1"] = character;
    update_troop_weights(state, pkg, &mut current)?;
    write_current(state, current)?;
    crate::ext::ext_remove(state, &path)?;
    Ok(())
}

pub(crate) fn initialise(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    unlocked: Option<&Value>,
    now: i64,
) -> RuleResult {
    crate::rogue_4_upgrade::initialise(state, pkg, current)?;
    let mode = current["game"]["mode"].str_or_empty();
    if mode != "NORMAL" {
        return Ok(());
    }
    let active = unlocked.cloned().unwrap_or_else(|| json!({}));
    // The snapshot records ownership. Minimum grade is evaluated by the
    // package-linked growth selector at each appropriate phase.
    let gold = crate::development::effects::linked(pkg,THEME,Some(&active),
        &current["game"],crate::development::effects::Effect::OpeningGold,None);
    add_property_i64(&mut current["player"], "gold", gold);
    let value =
        |key| crate::development::theme_display_total(pkg, THEME, Some(&active), key);
    for (stat, key) in [
        ("gold", "display_gold"),
        ("shield", "display_pro"),
        ("capacity", "display_squad_capacity"),
    ] {
        add_property_i64(&mut current["player"], stat, value(key));
    }
    limit_bonus(current, value("display_bur"));
    for _ in 0..value("display_bat_conceive").max(0) {
        add_fragment(state, pkg, current, IDEA, now)?;
    }
    crate::ext::ext_set(state, DEVELOPMENTS, active)?;
    Ok(())
}

pub(crate) fn development_runes(state: &mut PlayerState, pkg: &Package) -> Vec<Value> {
    let unlocked = crate::ext::ext_get(state, DEVELOPMENTS);
    crate::development::rogue_4_battle_runes(pkg, unlocked.as_ref())
}

pub(crate) fn on_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    floor: i64,
    now: i64,
) -> RuleResult {
    let detail = pkg.rogue_detail(THEME).or_internal("缺少萨卡兹主题数据")?;
    crate::rogue_4_relics::floor_rewards(state, pkg, &detail, current, player, floor, now)
}

pub(crate) fn on_node(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    node_type: i64,
    now: i64,
    event: i64,
) -> RuleResult {
    let mut player = current["player"].take();
    crate::rogue_4_relics::node_rewards(
        state, pkg, detail, current, &mut player, node_type, now, event,
    )?;
    crate::rogue_4_challenge::after_node(state, pkg, current, &mut player, node_type, now)?;
    current["player"] = player;
    Ok(())
}

pub(crate) fn finish_battle(pkg: &Package, current: &mut Value, old_level: i64, new_level: i64) -> RuleResult {
    if old_level >= new_level { return Ok(()); }
    let levels = table(pkg).and_then(|module| module.list("FragmentLevelData")).or_internal("缺少思绪等级表")?;
    for row in levels.records() {
        let level = row.require_i64("Key")?;
        if level > old_level && level <= new_level {
            let value = row.table("Value").or_internal("缺少思绪等级配置")?;
            limit_bonus(current, value.require_i64("WeightUp")?);
        }
    }
    Ok(())
}

pub(crate) fn battle_exp_bonus(state: &mut PlayerState, pkg: &Package, current: &Value, node_type: i64) -> i64 {
    let unlocked = crate::ext::ext_get(state, DEVELOPMENTS);
    use crate::buffs::{EffectQuery, Phase, Stack, View};
    let growth = View::for_run(pkg, current).with_unlocked(unlocked.as_ref()).paid_growth(Phase::AfterBattle);
    let history: i64 = growth.percentages(
        EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", "rogue_4_exp"),
    ).sum();
    let inspiration = crate::rogue_4_relics::inspiration_reward_percent(pkg, current, node_type, "rogue_4_exp")
        .unwrap_or(0);
    history + inspiration
}

// PRTS「无终奇语」r457243。隐藏区域按关卡所属层，挑战关按内容扩展Ⅰ独立结算。
pub(crate) fn battle_exp(stage: &str) -> i64 {
    match stage {
        "ro4_n_2_6" => 16,
        "ro4_e_2_6" => 20,
        "ro4_n_3_7" => 18,
        "ro4_e_3_7" => 28,
        "ro4_n_4_8" | "ro4_n_4_9" => 20,
        "ro4_e_4_8" | "ro4_e_4_9" => 33,
        "ro4_n_5_8" => 25,
        "ro4_e_5_8" => 39,
        "ro4_b_1" | "ro4_b_2" | "ro4_b_3" => 32,
        "ro4_b_1_b" | "ro4_b_1_c" | "ro4_b_2_b" | "ro4_b_2_c" | "ro4_b_3_b" | "ro4_b_3_c" => 36,
        "ro4_b_4" | "ro4_b_4_b" | "ro4_b_4_c" | "ro4_b_4_d"
        | "ro4_b_5" | "ro4_b_5_b" | "ro4_b_5_c" | "ro4_b_5_d" => 50,
        "ro4_b_6" | "ro4_b_7" => 70,
        "ro4_b_8" | "ro4_b_9" => 0,
        "ro4_t_1" => 5,
        "ro4_t_2" | "ro4_ev_1" => 10,
        "ro4_t_3" | "ro4_ev_2" => 15,
        "ro4_t_4" | "ro4_t_5" | "ro4_e_t_2" | "ro4_e_t_3" | "ro4_e_t_5" | "ro4_e_t_6" => 25,
        "ro4_e_t_4" => 36,
        "ro4_t_6" => 18,
        "ro4_t_7" => 33,
        "ro4_t_8" | "ro4_e_t_8" => 20,
        "ro4_duel_1" => 13,
        "ro4_duel_2" => 16,
        "ro4_duel_3" => 22,
        // 表中 5 已计入「片瓣」，其减半效果由 up_reward 统一计算。
        "ro4_duel_b" => 10,
        _ => match stage.rsplit_once('_').map(|(group, _)| group) {
            Some("ro4_n_1") => 10,
            Some("ro4_n_2" | "ro4_e_1") => 12,
            Some("ro4_n_3") => 13,
            Some("ro4_n_4") => 15,
            Some("ro4_n_5" | "ro4_n_6" | "ro4_n_7") => 20,
            Some("ro4_e_2") => 18,
            Some("ro4_e_3") => 25,
            Some("ro4_e_4") => 30,
            Some("ro4_e_5" | "ro4_e_6" | "ro4_e_7") => 36,
            _ => 0,
        },
    }
}

pub(crate) fn battle_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    battle_id: &str,
    node_type: i64,
    outcome: &crate::battle::BattleOutcome,
    draw: bool,
    perfect: bool,
    extra_fragments: i64,
) -> RuleResult<Vec<Value>> {
    let mut rewards = Vec::new();
    let mut grant = |id: &str, count| {
        rewards.push(json!({
            "index": rewards.len(), "done": 0, "items":[{"id":id,"count":count,"sub":0}]
        }))
    };
    let mut rng = SeededRng::new(random::keyed(state, current, "battle", &format!("sarkaz-reward|{battle_id}")));
    let elite = node_type & 6 != 0;
    let duel = node_type == 262_144;
    if duel && !draw {
        grant("rogue_4_gold", 3);
    } else if !duel {
        grant("rogue_4_gold", if elite { 3 } else { 1 });
    }
    let drops = crate::rogue_4_weights::battle_drops(pkg, node_type, draw, &mut rng)?;
    for _ in 0..drops.fragment_count {
        let fragment = crate::rogue_4_weights::battle_fragment(pkg, current, &mut rng)
            .or_bad_request("萨卡兹奖励组在当前主题找不到可发的思绪，未结算")?;
        grant(&fragment, 1);
    }
    if drops.idea {
        grant(IDEA, 1);
    }
    let mut tiers = drops.relic_tiers;
    if !draw && tiers.is_empty()
        && buffs(pkg, current).any(|buff| buff.key == "drop_extra_pool"
            && buff.text("id").as_deref() == Some("idealism"))
        && rng_below(&mut rng, 4) == 0
    {
        tiers.push(2);
    }
    let unavailable = unavailable(state, detail, current, THEME);
    let mut items = Vec::new();
    for tier in tiers {
        let mut eligible = relic_candidates(pkg, &unavailable, tier..=tier)?;
        eligible.retain(|id| !items.iter().any(|item: &Value| item["id"] == *id));
        if !eligible.is_empty() {
            let index = crate::rogue_4_weights::battle_relic_index(pkg, current, &eligible, &mut rng)?;
            items.push(json!({"id":eligible[index],"count":1,"sub":items.len()}));
        }
    }
    if !items.is_empty() {
        rewards.push(json!({"index":rewards.len(),"done":0,"items":items}));
    }
    if !draw {
        rewards = crate::rogue_4_relics::battle_drops(
            state, pkg, current, &unavailable, battle_id, node_type, outcome, perfect, rewards,
        )?;
        for _ in 0..extra_fragments {
            let Some(id) = crate::rogue_4_weights::battle_fragment(pkg, current, &mut rng) else { break; };
            rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":id,"count":1,"sub":0}]}));
        }
    }
    Ok(rewards)
}
