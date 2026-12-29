use super::*;

pub(super) fn positive_valuation(text: &str) -> Option<i64> {
    if !text.bytes().all(|c| c.is_ascii_digit()) { return None; }
    text.parse::<i64>().ok().filter(|&value| value > 0)
}

pub(crate) fn apply_band(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    band: &str,
    effects: &crate::buffs::ActiveEffects,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let mut pushes = Vec::new();
    for (effect, buff) in effects.rows("immediate_reward").enumerate() {
        let reward = some_or!(buff.text("id"), continue);
        let count = (buff.num("count").unwrap_or(1.) as i64).clamp(0, 32);
        if reward == "rogue_6_max_weight" {
            pushes.extend(adjust_limit(current, count)?);
        } else if reward.starts_with("pool_scrap_") {
            pushes.extend(super::super::reward_pools::grant_scrap(
                state, pkg, current, now, &reward, count, &format!("band|{band}|{effect}"),
            )?);
        } else if kind(pkg, &reward).is_some() {
            for _ in 0..count {
                pushes.extend(gain(state, pkg, current, &reward, now)?);
            }
        }
    }
    Ok(pushes)
}

pub(crate) fn apply_legacy_choices(
    pkg: &Package,
    ids: &[String],
    choices: &mut Value,
    detail: &Record<'_>,
) -> i64 {
    let choices = some_or!(choices.as_object_mut(), return 0);
    let mut extra = 0_i64;
    for id in ids {
        for buff in relic_buffs(pkg, THEME, id).unwrap_or_default() {
            match buff.key.as_str() {
                "force_add_choice" => {
                    if let Some(id) = buff
                        .text("choice_id")
                        .filter(|id| entry(detail, "Choices", id).is_some())
                    {
                        choices.insert(id, json!(1));
                    }
                }
                "init_support_multi_chance" => {
                    extra = extra.saturating_add(buff.num("add").unwrap_or(0.) as i64)
                }
                _ => {}
            }
        }
    }
    extra.clamp(0, (choices.len() as i64 - 1).max(0))
}

pub(crate) fn legacy_mode_gifts(
    pkg: &Package,
    ids: &[String],
    mode: &str,
    grade: i64,
) -> Vec<Value> {
    ids.iter()
        .flat_map(|id| relic_buffs(pkg, THEME, id).unwrap_or_default())
        .filter_map(|buff| {
            if buff.key != "init_mode_relic"
                || buff.text("cond_mode").as_deref() != Some(mode)
                || !buff
                    .text("cond_mode_grade")?
                    .split(',')
                    .any(|n| n.parse::<i64>().ok() == Some(grade))
            {
                return None;
            }
            Some(json!({"id":buff.text("id")?,"count":1}))
        })
        .collect()
}

pub fn scrap_sacrifice_choice(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult<Vec<Value>> {
    match current_theme(state).as_deref() {
        Some(crate::rogue_4_mechanics::THEME) => return crate::rogue_4_mechanics::resolve_exchange(state, pkg, now, choice, leave),
        Some("rogue_5") => return crate::rogue_5_copper::relic_exchange::resolve(state, pkg, now, choice, leave),
        Some("rogue_2") => return crate::rogue_2_events::resolve_exchange(state, pkg, choice, leave),
        Some(crate::rogue_3_story::THEME) => return crate::rogue_3_exchange::resolve(state, pkg, now, choice, leave),
        _ => {}
    }
    let mut current = live(state)?;
    let mut player = current["player"].clone();
    let pending = player.field_array("pending").or_bad_request("当前不在失与得")?;
    let index = pending
        .iter()
        .position(|e| {
            e.field_str("type") == Some("SACRIFICE")
                && (crate::rogue_6_relic_exchange::is_relic(e)
                    || e.pointer("/content/sacrifice/type")
                        .is_some_and(|t| t.as_i64() == Some(3) || t.as_str() == Some("SCRAP")))
        }).or_bad_request("当前没有可结算的失与得交换")?;
    if crate::rogue_6_relic_exchange::is_relic(&pending[index]) {
        return crate::rogue_6_relic_exchange::resolve(
            state, pkg, &current, index, choice, leave,
        );
    }
    let mut pending = PendingQueue::take(&mut player);
    let event_id = pending.as_slice()[index].field_str("index").or_internal("零件交换事件缺少编号")?
        .to_string();
    let exchanges = ["rlv2", "run", "scrapExchangeRemaining", event_id.as_str()];
    if leave {
        let mut pushes = Vec::new();
        crate::ext::ext_remove(state, &exchanges)?;
        pending.remove_at(index);
        pending.resume(&mut player);
        if crate::rogue_6_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)? {
            state.save_part("module", current["module"].take())?;
            state.save_part("map", current["map"].take())?;
        }
        state.save_part("player", player)?;
        return Ok(pushes);
    }
    let inst = choice.filter(|id| !id.is_empty()).or_bad_request("未选择要交换的零件")?;
    let remaining = crate::ext::ext_get_i64(state, &exchanges).unwrap_or(0);
    RuleError::reject_if(remaining <= 0, "本次交换次数已耗尽")?;
    let owned = inventory(&current)
        .and_then(|rows| rows.get(inst))
        .and_then(|v| v.get("id")).and_then(Value::as_str).or_bad_request("待交换零件不存在")?;
    let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
    let rarity = detail.dict_record("Items", owned)
        .and_then(|v| v.i64("Rarity")).or_bad_request("待交换零件没有稀有度")?;
    // 引擎配件目录的禁止产出与高稀有度专属产出；稀有度本身从 Items 读取。
    let pool = candidates(pkg, |_| true)
        .into_iter()
        .filter(|id| match id.as_str() {
            "rogue_6_scrap_G_01" | "rogue_6_scrap_G_08" | "rogue_6_scrap_G_12" => false,
            "rogue_6_scrap_M_08" | "rogue_6_scrap_P_04" | "rogue_6_scrap_P_05"
            | "rogue_6_scrap_P_06" => rarity == 4,
            _ if owned == "rogue_6_scrap_G_13" => {
                kind(pkg, id) == Some(Kind::Goods)
                    && detail.dict_record("Items", id)
                        .and_then(|v| v.i64("Rarity"))
                        .is_some_and(|r| r > rarity)
            }
            _ => detail.dict_record("Items", id).and_then(|v| v.i64("Rarity")) == Some(rarity),
        })
        .collect::<Vec<_>>();
    let mut rng = SeededRng::new(crate::random::keyed(state, &current, "rogue_6.sacrifice", inst));
    let reward = pool.get(rng_below(&mut rng, pool.len())).or_bad_request("本稀有度没有可交换的零件")?;
    let (_, active) = remove(&mut current, inst)?;
    let mut pushes = gain(state, pkg, &mut current, reward, now)?;
    if active {
        pushes.push(vehicle_change());
    }
    if remaining == 1 {
        crate::ext::ext_remove(state, &exchanges)?;
    } else {
        crate::ext::ext_set_i64(state, &exchanges, remaining - 1)?;
    }
    save(state, &current)?;
    if remaining == 1 {
        pending.remove_at(index);
        pending.resume(&mut player);
        if crate::rogue_6_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)? {
            state.save_part("module", current["module"].take())?;
            state.save_part("map", current["map"].take())?;
        }
        state.save_part("player", player)?;
    }
    run_counter_add(state, &["scrapExchanges"], 1);
    Ok(pushes)
}
