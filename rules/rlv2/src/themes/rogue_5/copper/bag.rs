use super::*;

pub(super) fn gilded_variants<'a>(
    detail: &Record<'a>, coins: &BTreeMap<&str, Record<'_>>, id: &str, fixed: Option<&str>, now: i64,
) -> RuleResult<Vec<&'a str>> {
    let archive = detail.table("ArchiveComp").and_then(|row| row.table("Copper"))
        .or_internal("缺少藏钱木盒图鉴")?;
    let group = archive_group(detail, &archive, id).or_internal("通宝不在藏钱木盒中")?;
    let mut variants = Vec::new();
    for next in dtnext_data::record::strings(group.list("CoppersInGroup")) {
        let coin = coins.get(next).or_internal("藏钱木盒中的通宝缺少配置")?;
        let Some(kind) = coin.nonempty_str("GildTypeId") else { continue };
        if fixed.is_some_and(|wanted| wanted != kind) { continue; }
        let gild = archive.dict_record("Coppers", kind).or_internal("通宝品相缺少图鉴配置")?;
        if common::enrollment_open(detail, gild.str("EnrollId"), now) {
            variants.push(next);
        }
    }
    Ok(variants)
}

pub(super) fn copper_rules(pkg: &Package) -> Option<&Value> {
    Some(catalog::loaded(pkg).ok()?.table("rogue_5.localDifficultyCopper"))
}

pub(super) fn initial_bag(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    coins: &BTreeMap<&str, Record<'_>>,
    now: i64,
) -> RuleResult {
    if current["module"]["copper"]["bag"].as_object()
        .is_some_and(|bag| !bag.is_empty())
    {
        return Ok(());
    }
    current["module"]["copper"] = projection();
    let difficulty = difficulty_effects::current(pkg,current);
    let challenge = current["game"]["predefined"].str_or_empty();
    let mut ids = challenge_coins(pkg, challenge, coins, now)?.unwrap_or_else(|| {
        let mut base = vec![BLANK.to_owned()];
        base.extend((6..=10).map(|i| format!("rogue_5_copper_B_{i:02}_a")));
        base
    });
    if difficulty.enabled("copper.extra") && challenge.is_empty() {
        let n = copper_rules(pkg).and_then(|v|v["additionalBlank"].as_u64())
            .or_bad_request("当前内容未提供初始钱盒新增通宝的数量")?;
        ids.extend(std::iter::repeat_n(BLANK.to_owned(),n as usize));
    }
    if difficulty.enabled("copper.replace") {
        let mut replacements = (2..=5).map(|i| format!("rogue_5_copper_B_{i:02}_a"));
        for id in ids.iter_mut().filter(|id| id.as_str() == BLANK) {
            if let Some(next) = replacements.next() {
                *id = next;
            }
        }
    }
    let mut bonus_draws = 0;
    for buff in held_buffs(pkg, current) {
        if buff.key != "immediate_reward" {
            continue;
        }
        let count = buff.num("count").unwrap_or(1.0) as i64;
        match buff.text("id").as_deref() {
            Some(id) if coins.contains_key(id) => ids.extend((0..count).map(|_| id.to_owned())),
            Some("rogue_5_draw_number" | "rogue_5_copper_draw_num") => bonus_draws += count,
            _ => {}
        }
    }
    consumable_add(current, "rogue_5_draw_number", bonus_draws);
    for (index, id) in ids.iter().enumerate() {
        let coin = coins.get(id.as_str())
            .ok_or_else(|| RuleError::internal(format!("初始通宝配置缺失：{id}")))?;
        current["module"]["copper"]["bag"][format!("c_{index}")] =
            coin_instance(pkg, coin, id, now);
        coin_gained(state, pkg, coin, current, now, CoinReceipt::Initial)?;
    }
    Ok(())
}

pub(super) fn starting_gild<'a>(pkg: &'a Package, challenge: &str) -> RuleResult<&'a str> {
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let row = detail.dict_record("Challenges", challenge).or_internal("缺少当前挑战的初始品相")?;
    let name = dtnext_data::record::strings(row.list("ChallengeConditionDes"))
        .find_map(|text| text.strip_prefix("初始携带的通宝附带品相")
            .and_then(|text| text.strip_suffix("（不包括来自分队的通宝）")))
        .or_internal("无法确定当前挑战初始通宝的品相")?;
    let copper = document(pkg, "Copper").or_internal("缺少通宝数据")?;
    let variants = records(&copper, "CopperGildTypeData");
    let mut matches = variants.into_iter().filter(|(_, row)| row.str("GildName") == Some(name));
    let (id, _) = matches.next().or_internal("缺少当前挑战的品相编号")?;
    RuleError::internal_if(matches.next().is_some(), "当前挑战的品相编号不唯一")?;
    Ok(id)
}

fn challenge_coins(
    pkg: &Package,
    challenge: &str,
    coins: &BTreeMap<&str, Record<'_>>,
    now: i64,
) -> RuleResult<Option<Vec<String>>> {
    let suffixes: &[&str] = match challenge {
        "rogue_5_challenge_01" => &[
            "S_3_a", "B_06_a", "B_06_a", "B_06_a", "B_06_a", "R_04_a", "R_11_a", "S_8_a", "R_08_a",
        ],
        "rogue_5_challenge_02" => &[
            "F_12_a", "F_15_a", "F_16_a", "F_17_a", "F_18_a", "F_19_a", "F_20_a", "F_22_a",
            "F_24_a", "F_27_a",
        ],
        "rogue_5_challenge_03" => &["R_14_f", "S_7_f", "R_06_f", "E_28_f", "R_05_f"],
        "rogue_5_challenge_04" => &[
            "B_09_a", "B_09_a", "B_09_a", "B_09_a", "B_09_a", "B_09_a", "B_09_a", "U_8_a", "U_9_a",
        ],
        "rogue_5_challenge_05" | "rogue_5_challenge_06" => &[
            "B_06_a", "B_07_a", "B_08_a", "B_09_a", "B_10_a", "B_01_a", "B_01_a", "B_01_a",
            "B_01_a",
        ],
        "rogue_5_challenge_07" => &["B_06_a", "B_07_a", "B_08_a", "B_09_a", "B_10_a", "S_1_l"],
        "rogue_5_challenge_08" => &["B_06_a", "B_07_a", "B_08_a", "B_09_a", "B_10_a", "S_4_l"],
        "rogue_5_challenge_09" => &["B_06_a", "B_07_a", "B_08_a", "B_09_a", "B_10_a", "U_6_a"],
        "rogue_5_challenge_10" => &[
            "F_14_a", "B_07_a", "B_07_a", "B_07_a", "B_07_a", "B_07_a", "B_07_a", "R_02_a",
            "R_10_a",
        ],
        _ => return Ok(None),
    };
    let mut ids: Vec<_> = suffixes.iter().map(|id| format!("rogue_5_copper_{id}")).collect();
    if matches!(challenge, "rogue_5_challenge_05" | "rogue_5_challenge_06") {
        let gild = starting_gild(pkg, challenge)?;
        let detail = common::theme_detail(pkg, THEME)?;
        for id in &mut ids {
            let variants = gilded_variants(&detail, coins, id, Some(gild), now)?;
            let [variant] = variants.as_slice() else {
                return Err(RuleError::internal("无法确定挑战初始通宝的指定品相"));
            };
            *id = (*variant).to_owned();
        }
    }
    Ok(Some(ids))
}

pub(crate) fn coin_instance(pkg: &Package, coin: &Record<'_>, id: &str, now: i64) -> Value {
    let buffs = coin_buffs(pkg, coin);
    let count = buffs.iter()
        .filter(|buff| {
            buff.key == "copper_gain_count_down"
                && buff.text("trig_type").as_deref() == Some("GAIN")
        })
        .filter_map(|buff| buff.num("count"))
        .sum::<f64>() as i64;
    let layer = buffs.iter()
        .find(|buff| buff.key == "copper_unlock_layer")
        .and_then(|buff| buff.num("init")).unwrap_or(0.) as i64;
    json!({"id": id, "isDrawn": false, "layer": layer, "countDown": count, "ts": now})
}

pub(super) fn random_coin<'a>(
    pkg: &Package,
    records: &BTreeMap<&'a str, Record<'a>>,
    pool: &str,
    occupied: &mut BTreeSet<&'a str>,
    rng: &mut SeededRng,
) -> Option<&'a str> {
    let lucky = match pool {
        "pool_reroll_copper_high" => Some("HIGH"),
        "pool_reroll_copper_low" => Some("LOW"),
        "pool_reroll_copper" => None,
        _ => return None,
    };
    let candidates = records
        .iter()
        .filter(|(id, coin)| {
            ordinary_coin(id)
                && (!id.starts_with("rogue_5_copper_P_") || lucky == Some("LOW"))
                && exclusive_group(coin).is_none_or(|group| !occupied.contains(group))
                && lucky.is_none_or(|want| has_lucky_level(pkg, coin, want))
        })
        .map(|(&id, _)| id)
        .collect::<Vec<_>>();
    let next = *candidates.get(rng_below(rng, candidates.len()))?;
    if let Some(group) = exclusive_group(&records[next]) {
        occupied.insert(group);
    }
    Some(next)
}

pub(super) fn exclusive_group<'a>(coin: &Record<'a>) -> Option<&'a str> {
    let group = coin.nonempty_str("GroupId")?;
    (!group.starts_with("rogue_5_copper_B_") && group != "rogue_5_copper_S_4").then_some(group)
}

pub(super) fn occupied_groups<'a>(current: &Value, coins: &BTreeMap<&str, Record<'a>>) -> BTreeSet<&'a str> {
    current["module"]["copper"]["bag"].object_values()
        .filter_map(|item| exclusive_group(coins.get(item["id"].as_str()?)?))
        .collect()
}

fn ordinary_coin(id: &str) -> bool {
    let Some(code) = id.strip_prefix("rogue_5_copper_").and_then(|s| s.strip_suffix("_a")) else {
        return false;
    };
    // 《藏钱木盒》中的初始专属、奇遇专属和升级产物不通过普通掉落或购买获得。
    !matches!(code, "B_01" | "B_02" | "B_03" | "B_04" | "B_05" | "R_06" | "S_4" | "U_3"
        | "U_2" | "U_4" | "U_6" | "U_8" | "U_9")
}

pub(super) fn coin_candidates<'a>(pkg: &Package, detail: &Record<'a>, current: &Value) -> Vec<(&'a str, i64)> {
    let Some(module) = document(pkg, "Copper") else { return Vec::new() };
    let coins = records(&module, "CopperData");
    let occupied = occupied_groups(current, &coins);
    records(detail, "Items").into_iter().filter_map(|(id, row)| {
        if !ordinary_coin(id) || exclusive_group(coins.get(id)?).is_some_and(|group| occupied.contains(group)) {
            return None;
        }
        Some((id, row.i64("Rarity")?))
    }).collect()
}

pub(crate) fn stock_coin(
    pkg: &Package, current: &Value, roll: u64, pay_hp: bool,
) -> Option<(String, i64)> {
    // CanSacrifice 只限制筹谋。价格取《藏钱木盒》逐项标价，三枚通宝的售价高于稀有度通价。
    let detail = pkg.rogue_detail(THEME)?;
    let offers = coin_candidates(pkg, &detail, current).into_iter().filter_map(|(id, rarity)| {
        let (gold, hp) = match id {
            "rogue_5_copper_R_03_a" | "rogue_5_copper_R_08_a" | "rogue_5_copper_R_09_a" => return None,
            "rogue_5_copper_F_30_a" | "rogue_5_copper_R_15_a" | "rogue_5_copper_E_06_a" => (12, 4),
            _ => match rarity {
                2 => (4, 2),
                3 => (8, 3),
                4 => (12, 4),
                _ => return None,
            },
        };
        Some((id, if pay_hp { hp } else { gold }))
    }).collect::<Vec<_>>();
    if offers.is_empty() { return None; }
    let (id, cost) = offers[rng_below(&mut SeededRng::new(roll), offers.len())];
    Some((id.to_owned(), cost))
}

pub(in super::super) fn battle_coins(
    pkg: &Package, detail: &Record<'_>, current: &Value, roll: u64, normal_only: bool, count: usize,
) -> Vec<String> {
    let mut eligible = coin_candidates(pkg, detail, current).into_iter()
        .filter_map(|(id, rarity)| (!normal_only || rarity == 2).then_some(id))
        .collect::<Vec<_>>();
    let mut rng = SeededRng::new(roll);
    (0..count.min(eligible.len()))
        .map(|_| {
            let index = rng_below(&mut rng, eligible.len());
            eligible.swap_remove(index).to_owned()
        })
        .collect()
}
