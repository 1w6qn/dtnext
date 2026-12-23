use super::*;

fn base(theme: &str, encounter: &Value) -> (i64, i64) {
    let stage = encounter["stage"].str_or_empty();
    match stage {
        "ro2_t_1" | "ro1_t_1" => return (3, 1),
        "ro3_t_1" => return (10, 1),
        "ro3_t_2" => return (15, 2),
        "ro6_t_1" => return (10, 2),
        "ro6_t_2" => return (12, 2),
        "ro6_t_3" => return (13, 2),
        "ro6_t_4" => return (25, 3),
        _ => {}
    }
    if encounter["source"] == "chase" && encounter["boss"] != true {
        return (0, 0);
    }
    let n = encounter["floor"].i64_or_zero().clamp(1, 6);
    let variant = stage.ends_with("_b") || stage.ends_with("_c");
    if encounter["boss"] == true {
        return match (theme, n) {
            ("rogue_1", 3) => (32, 6),
            ("rogue_2" | "rogue_3", 3) if variant => (36, 6),
            (_, 3) if variant => (36, 5),
            (_, 3) => (32, 5),
            ("rogue_1" | "rogue_2" | "rogue_3", 5) => (50, 7),
            (_, 6) => (70, 8),
            _ => (50, 8),
        };
    }
    let table = match theme {
        "rogue_1" => [
            (10, 3, 12, 4),
            (12, 3, 18, 4),
            (16, 3, 24, 5),
            (20, 4, 30, 5),
            (25, 4, 38, 6),
            (25, 4, 45, 6),
        ],
        "rogue_2" | "rogue_3" => [
            (10, 2, 12, 3),
            (12, 2, 18, 3),
            (14, 2, 24, 4),
            (16, 3, 30, 4),
            (20, 3, 36, 5),
            (20, 3, 36, 5),
        ],
        "rogue_4" => [
            (10, 1, 12, 2),
            (12, 2, 18, 2),
            (13, 2, 25, 3),
            (15, 3, 30, 3),
            (20, 3, 36, 5),
            (20, 5, 36, 5),
        ],
        _ => [
            (10, 1, 12, 2),
            (12, 2, 18, 2),
            (13, 2, 25, 3),
            (15, 2, 30, 3),
            (20, 2, 36, 5),
            (20, 5, 36, 5),
        ],
    };
    let (exp, gold, emergency, extra) = table[n as usize - 1];
    if encounter["elite"] == true {
        (emergency, extra)
    } else {
        (exp, gold)
    }
}

fn experience(s: &mut PlayerState, p: &Package, theme: &str, base: i64) -> RuleResult<i64> {
    let buffs = s
        .get(&["rlv2", "outer", theme, "buff", "unlocked"])
        .unwrap_or_default();
    let tree = outer::developments(p, theme)?;
    let mut factor = 1f64;
    let mut added = 0;
    for (id, active) in buffs.object_entries() {
        if active == false || active == 0 || active.is_null() {
            continue;
        }
        let Some(def) = tree.dict_record("Developments", id) else {
            continue;
        };
        for b in def
            .records("BuffDisplayInfo")
            .filter(|v| v.str("DisplayType") == Some("display_exp"))
        {
            let bonus = b.i64_or_zero("DisplayNum");
            if theme == "rogue_2" {
                added += bonus
            } else {
                factor *= 1. + bonus as f64 / 100.;
            }
        }
    }
    Ok((base as f64 * factor * (1. + added as f64 / 100.) + 1e-6).floor() as i64)
}

fn add(groups: &mut Vec<Value>, options: &[(&str, i64)], extra: Option<&str>) {
    let items = options
        .iter()
        .enumerate()
        .map(|(sub, (id, count))| json!({"sub":sub,"id":id,"count":count}))
        .collect::<Vec<_>>();
    let mut group = json!({"index":groups.len(),"items":items,"done":0});
    if let Some(src) = extra {
        group["exDrop"] = json!(1);
        group["exDropSrc"] = json!(src);
    }
    groups.push(group);
}

fn drop_groups(
    s: &mut PlayerState,
    p: &Package,
    encounter: &Value,
    report: &Value,
    battle: &Value,
    gold: i64,
) -> RuleResult<Vec<Value>> {
    let theme = runtime::theme(s)?;
    let detail = resource::detail(s, p)?;
    let constants = detail.table("GameConst").or_internal("缺少掉落常量")?;
    let mut groups = vec![];
    if gold > 0 {
        let id = constants
            .nonempty_str("GoldItemId")
            .or_internal("缺少源石锭配置")?;
        let amount = effect::reward_count(s, p, id, gold, "battle")?;
        if amount > 0 {
            add(&mut groups, &[(id, amount)], None);
        }
    }
    if encounter["source"] != "chase" || encounter["boss"] == true {
        let stats = &report["battleData"]["stats"];
        for (trap, count) in battle["boxInfo"].object_entries() {
            let opened = stats["trapStats"][trap]["useCnt"]
                .as_i64()
                .or_else(|| report["boxInfo"][trap].as_i64())
                .unwrap_or_default();
            for _ in 0..opened.min(count.i64_or_zero()) {
                let item = resource::draw(
                    s,
                    p,
                    if constants.str("RareBoxTrapId") == Some(trap) {
                        "pool_treasure"
                    } else {
                        "relic"
                    },
                )?;
                add(&mut groups, &[(&item, 1)], None);
            }
        }
        if encounter["elite"] == true || encounter["boss"] == true {
            let relic = resource::draw(s, p, "relic")?;
            add(&mut groups, &[(&relic, 1)], None);
        }
        if theme == "rogue_6" {
            let revision = ext::ext_get_str(s, &["rlv2", "run", "poolRevision"])
                .or_internal("缺少黑流掉落规则版本")?;
            RuleError::internal_if(revision != "rarityV1", "无法识别黑流掉落版本")?;
            let scrap = resource::draw(s, p, "pool_scrap_3")?;
            add(&mut groups, &[(&scrap, 1)], None);
        }
        for (src, value) in stats["extraBattleInfo"]["exDrop"].object_entries() {
            if let Some(item) = value
                .field_str("id")
                .filter(|id| detail.dict_record("Items", id).is_some())
            {
                add(
                    &mut groups,
                    &[(item, value["count"].i64_or_zero())],
                    Some(src),
                );
            }
        }
    }
    let ticket = resource::draw(s, p, "recruit_ticket")?;
    add(&mut groups, &[(&ticket, 1)], None);
    if theme == "rogue_3" && (encounter["elite"] == true || encounter["boss"] == true) {
        let first = resource::draw(s, p, "totem_R")?;
        let second = resource::draw(s, p, "totem_R")?;
        let mut options = vec![(first.as_str(), 1)];
        if first != second {
            options.push((&second, 1));
        }
        add(&mut groups, &options, None);
    }
    Ok(groups)
}

pub(super) fn publish(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    encounter: &Value,
    report: &Value,
    battle: &Value,
    damage: i64,
    lost_shield: i64,
    pushes: &mut Vec<Value>,
) -> RuleResult {
    let theme = runtime::theme(s)?;
    let (experience_base, gold) = base(&theme, encounter);
    let exp_id = resource::detail(s, p)?
        .table("GameConst")
        .and_then(|c| c.nonempty_str("ExpItemId"))
        .or_internal("缺少指挥经验定义")?;
    let exp = experience(s, p, &theme, experience_base)?;
    let exp = effect::reward_count(s, p, exp_id, exp, "battle")?;
    let before = s.get(PROPERTY).or_internal("缺少升级前属性")?;
    resource::grant(s, p, now, exp_id, exp, "battle_claim", pushes)?;
    let after = s.get(PROPERTY).or_internal("缺少升级后属性")?;
    let earn = json!({"damage":damage,"hp":-damage,"shield":-lost_shield,"exp":exp,
        "populationMax":after["population"]["max"].i64_or_zero()-before["population"]["max"].i64_or_zero(),
        "squadCapacity":after["capacity"].i64_or_zero()-before["capacity"].i64_or_zero(),
        "maxHpUp":after["hp"]["max"].i64_or_zero()-before["hp"]["max"].i64_or_zero()});
    let groups = drop_groups(s, p, encounter, report, battle, gold)?;
    let show = encounter["roster"]
        .array_items()
        .find_map(|v| v.field_str("instId"))
        .unwrap_or_default();
    let rewards = json!({"battleReward":{"earn":earn,"rewards":groups,"show":show,"state":0,"isPerfect":i64::from(damage==0)}});
    let before = event::first_id(s);
    event::insert(s, before.as_deref(), event::Kind::BattleReward, rewards)?;
    Ok(())
}

pub fn choose_battle_reward(
    s: &mut PlayerState,
    p: &Context<'_>,
    now: i64,
    index: i64,
    sub: i64,
) -> RuleResult<(bool, Vec<Value>)> {
    let (id, mut content) = event::front(s, event::Kind::BattleReward)?;
    let groups = content["battleReward"]["rewards"]
        .as_array_mut()
        .or_internal("战利品组缺失")?;
    let row = groups
        .iter_mut()
        .find(|g| g["index"] == index)
        .or_bad_request("没有对应奖励组")?;
    if row["done"] == 1 {
        return Ok((false, vec![]));
    }
    let chosen = row["items"]
        .array_items()
        .find(|item| item["sub"] == sub)
        .or_bad_request("没有对应奖励选项")?
        .clone();
    let item = chosen.field_str("id").or_internal("奖励缺少物品")?;
    let count = chosen.field_i64("count").or_internal("奖励缺少数量")?;
    row["done"] = json!(1);
    event::update(s, &id, content)?;
    ext::ext_set_i64(s, &["rlv2", "run", "claims", &id, &index.to_string()], sub)?;
    let mut pushes = vec![];
    resource::grant(s, p, now, item, count, "battle_claim", &mut pushes)?;
    Ok((true, pushes))
}

pub fn finish_battle_reward(
    s: &mut PlayerState,
    p: &Context<'_>,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let (id, _) = event::front(s, event::Kind::BattleReward)?;
    event::consume(s, &id)?;
    ext::ext_remove(s, &["rlv2", "run", "claims", &id])?;
    map::finish_visit(s, p, now)
}
