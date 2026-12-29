use super::super::{bands, difficulty, relics, reward_pools};
use crate::{
    PoolKind, active_pool_config, battle::{policy::finish::FinishInput, rewards::{RewardPhase, extend_collectible_choices}},
    development::effects::{self as native_growth, Effect as Growth},
    pool_pick_indices, recruit, rng_below,
};
use dtnext_rules_core::prelude::*;

// PRTS 94004 的基础值。秘境与熄日余径采用关卡所属区域，不能用玩家当前的区域编号。
pub(in crate::themes::rogue_6) fn base_award(state: &mut PlayerState, current: &Value, b: &FinishInput<'_>) -> RuleResult<(i64, i64)> {
    if b.hunt && !b.hunt_boss {
        return Ok((0, 0));
    }
    let stage = b.stage.strip_suffix("_dlc1").unwrap_or(b.stage);
    let award = match stage {
        "ro6_b_1" | "ro6_b_1_b" | "ro6_b_2" | "ro6_b_2_b" | "ro6_b_3" | "ro6_b_3_b" => (32, 5),
        "ro6_b_4" | "ro6_b_4_b" | "ro6_b_5" | "ro6_b_5_b" => (50, 8),
        "ro6_b_6" | "ro6_b_7" | "ro6_b_7_b" => (70, 8),
        "ro6_t_1" => {
            let mut rng = reward_pools::rng(state, current, &format!("traveler-gold|{}", b.snapshot["battleId"]));
            (10, 2 + rng_below(&mut rng, 2) as i64)
        }
        "ro6_t_2" => (12, 2),
        "ro6_t_3" => (13, 2),
        "ro6_e_t_3" => (24, 3),
        "ro6_t_4" => (25, 3),
        "ro6_e_t_4" => (36, 3),
        "ro6_t_5" => (25, 4),
        "ro6_e_t_5" => (36, 8),
        "ro6_t_6" => (10, 4),
        "ro6_t_7" => (15, 5),
        "ro6_t_8" | "ro6_t_8_b" | "ro6_t_8_c" => (15, 3),
        "ro6_t_9" | "ro6_t_9_b" | "ro6_t_9_c" => (18, 5),
        "ro6_t_10" => (25, 5),
        "ro6_t_11" => (30, 5),
        "ro6_t_12" => (36, 0), // 无效验尸的源石锭仍标为未知。
        "ro6_t_13" | "ro6_t_14" | "ro6_t_15" | "ro6_t_16" => (30, 3),
        "ro6_duel_1" => (13, 3),
        "ro6_duel_2" => (18, 3),
        "ro6_s_1" => (0, 0), // 灰坑的祭日之契由剧情结算。
        _ => {
            let mut fields = stage.split('_');
            let (Some("ro6"), Some(kind @ ("n" | "e")), Some(floor)) =
                (fields.next(), fields.next(), fields.next())
            else {
                return Err(RuleError::internal(format!("黑流树海缺少关卡奖励规则：{stage}")));
            };
            let (normal, elite) = match floor {
                "1" => ((10, 1), (12, 2)),
                "2" => ((12, 2), (18, 2)),
                "3" => ((13, 2), (25, 3)),
                "4" => ((15, 2), (30, 3)),
                "5" => ((20, 2), (36, 5)),
                "6" | "7" => ((20, 5), (36, 5)),
                _ => return Err(RuleError::internal(format!("黑流树海缺少区域奖励规则：{stage}"))),
            };
            if kind == "e" || b.kind == 2 { elite } else { normal }
        }
    };
    Ok(award)
}

pub(in crate::themes::rogue_6) fn tickets(p: &mut RewardPhase<'_, '_, '_>, groups: &mut Vec<Value>) -> RuleResult {
    let b = p.battle;
    let pool = recruit::profession_tickets(p.detail, b.theme);
    let config = active_pool_config(p.state, b.theme)?;
    let choices = 1 + relics::buffs(p.pkg, &p.current, "battle_extra_recruit_ticket")
        .iter().filter_map(|buff| buff.num("count")).map(|count| count as usize).sum::<usize>();
    let mut rng = reward_pools::rng(p.state, &p.current, &format!("battle-ticket|{}", b.snapshot["battleId"]));
    // 狭路相逢的三档胜利均有两张券，额外选项只增加每张券的备选职业。
    let count = if b.stage.starts_with("ro6_duel_") { 2 } else { 1 };
    for _ in 0..count {
        let items: Vec<_> = pool_pick_indices(&mut rng, &pool, choices, config.as_ref(), PoolKind::RecruitTicket)
            .into_iter().enumerate()
            .map(|(sub, index)| json!({"id":pool[index],"count":1,"sub":sub})).collect();
        if items.is_empty() { break; }
        groups.push(json!({"index":groups.len(),"done":0,"items":items}));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DuelTier { Easy, Normal, Hard }

// PRTS 搏杀、共斗各自的敌方情报。绯红歌伶和匪帮轰击者头目在两关的档位不同。
fn opponent_tier(stage: &str, id: &str) -> Option<DuelTier> {
    use DuelTier::*;
    Some(match (stage, id) {
        ("ro6_duel_1", "enemy_1191_krgrg_2" | "enemy_1206_msfpin_2" | "enemy_10114_ymgsld" |
            "enemy_10104_mjcbln_2" | "enemy_10126_rkbomb_2" | "enemy_10146_nscola_2" |
            "enemy_2134_shrshep" | "enemy_2030_symon2") => Easy,
        ("ro6_duel_1", "enemy_1063_rageth" | "enemy_1114_rgrdmn_2" | "enemy_1194_krgmtr" |
            "enemy_1273_stmgun" | "enemy_1350_mgcshp_2" | "enemy_1356_egun_2" | "enemy_1412_mmjump_2" |
            "enemy_10054_cjhot" | "enemy_10116_ymgtop_2" | "enemy_2034_sythef" | "enemy_2034_sythef_2" |
            "enemy_2010_csdcr" | "enemy_2023_sypult") => Normal,
        ("ro6_duel_1", "enemy_1001_bigbo_2" | "enemy_1005_yokai_3" | "enemy_1089_ltlntc_2" |
            "enemy_1152_dsurch_2" | "enemy_1235_dsbskr_2" | "enemy_1283_sgkill_2" | "enemy_1309_mhboar_2" |
            "enemy_1320_wdrrl_2" | "enemy_1359_ekulsr_2" | "enemy_1362_dfat_2" | "enemy_10019_sgmum_2" |
            "enemy_10086_hltigr_2" | "enemy_10118_ymgprc" | "enemy_10108_mjclun_2" |
            "enemy_10123_uareap_2" | "enemy_10144_xdelk_2") => Hard,
        ("ro6_duel_2", "enemy_1022_dmage" | "enemy_10079_mpmage" | "enemy_10065_ftzlc_2" |
            "enemy_10067_ftsjc" | "enemy_10077_mpbarr_2" | "enemy_1103_wdkght_2" | "enemy_10164_tjgxb_2" |
            "enemy_10165_tjggb_2" | "enemy_2010_csdcr" | "enemy_2009_csaudc" | "enemy_2012_csbln" |
            "enemy_2017_csphts" | "enemy_2101_dyspll" | "enemy_2104_dycast" | "enemy_2134_shrshep" |
            "enemy_10089_hlsprt_2") => Easy,
        ("ro6_duel_2", "enemy_1134_diamd_2" | "enemy_1507_mephi" | "enemy_1311_mhkryk_2" |
            "enemy_1306_mhtrtl_2" | "enemy_1359_ekulsr_2" | "enemy_1356_egun_2" | "enemy_10098_crhro_2" |
            "enemy_1385_winbom_2" | "enemy_1388_wingnt_2" | "enemy_1402_tgshd_2" | "enemy_1404_msnip_2" |
            "enemy_10035_cnvdnc_2" | "enemy_10034_cnvsax_2" | "enemy_10151_nspace" | "enemy_10150_nsheat" |
            "enemy_2023_sypult" | "enemy_2025_syufo" | "enemy_2135_shkrbt" | "enemy_1073_dscout_2") => Normal,
        ("ro6_duel_2", "enemy_1092_mdgint" | "enemy_1511_mdrock" | "enemy_1322_wdgyht" |
            "enemy_1419_mmcike" | "enemy_1415_mmkabi" | "enemy_2051_smsha2" | "enemy_2004_balloon" |
            "enemy_1427_lrnazg_2" | "enemy_1430_lrrook_2" | "enemy_10086_hltigr_2" | "enemy_10085_hllevi_2" |
            "enemy_10123_uareap_2" | "enemy_10125_uacomd_2" | "enemy_10162_mnctpt_2" | "enemy_10163_mnctur_2" |
            "enemy_2015_csicem" | "enemy_2014_csicer" | "enemy_2031_syboy" | "enemy_2032_syboy2" |
            "enemy_2137_shsdgo" | "enemy_2136_shcolo") => Hard,
        ("ro6_duel_1" | "ro6_duel_2", "enemy_2001_duckmi" | "enemy_2001_duckmi_2" |
            "enemy_2002_bearmi" | "enemy_2002_bearmi_2") => Hard,
        _ => return None,
    })
}

fn duel_tier(b: &FinishInput<'_>) -> RuleResult<Option<DuelTier>> {
    if !b.stage.starts_with("ro6_duel_") { return Ok(None); }
    let tier = b.outcome.enemy_kills.keys().find_map(|id| opponent_tier(b.stage, id))
        .or(match b.outcome.duel.group {
            1 => Some(DuelTier::Easy),
            2 => Some(DuelTier::Normal),
            3 => Some(DuelTier::Hard),
            _ => None,
        })
        .or_bad_request("狭路相逢战报缺少可识别的对手")?;
    Ok(Some(tier))
}

pub(in crate::themes::rogue_6) fn append(p: &mut RewardPhase<'_, '_, '_>, groups: &mut Vec<Value>) -> RuleResult {
    let b = p.battle;
    let stage = b.stage;
    let mut rng = reward_pools::rng(p.state, &p.current, &format!("battle-loot|{}|{stage}", b.snapshot["battleId"]));
    let normal = stage.starts_with("ro6_n_") && b.kind != 2;
    let elite = stage.starts_with("ro6_e_") || b.kind == 2;
    let boss = stage.starts_with("ro6_b_");
    let duel = duel_tier(b)?;

    // PRTS 只确认“大概率”与紧急作战奖励更多。本服让三类零件等权，普通战另含空签。
    let scrap_pools = ["pool_scrap_3", "battle_goods", "battle_passive"];
    let base_scrap = match duel {
        Some(DuelTier::Easy) => Some("duel_easy"),
        Some(DuelTier::Normal) => Some("duel_normal"),
        Some(DuelTier::Hard) => None,
        None if boss => Some("road_end"),
        None if normal || elite => scrap_pools.get(rng_below(&mut rng, scrap_pools.len() + usize::from(normal))).copied(),
        None => None,
    };
    let weather = (b.snapshot["fertileHope"] == true).then(|| scrap_pools[rng_below(&mut rng, scrap_pools.len())]);
    let extra = native_growth::run(p.state, p.pkg, b.theme, Growth::ScrapOptions) as usize;
    for (slot, pool) in base_scrap.into_iter().chain(weather).enumerate() {
        let mut candidates = reward_pools::scrap_pool(p.pkg, p.detail, pool)?;
        let id = candidates.swap_remove(rng_below(&mut rng, candidates.len()));
        let mut items = vec![json!({"id":id,"count":1,"sub":0})];
        if extra > 0 {
            let mut options = reward_pools::rng(p.state, &p.current, &format!("scrap-options|{}|{slot}", b.snapshot["battleId"]));
            for sub in 1..=extra.min(candidates.len()) {
                let id = candidates.swap_remove(rng_below(&mut options, candidates.len()));
                items.push(json!({"id":id,"count":1,"sub":sub}));
            }
        }
        groups.push(json!({"index":groups.len(),"done":0,"items":items}));
    }
    if matches!(stage, "ro6_b_2" | "ro6_b_2_dlc1")
        && b.outcome.enemy_exits.get("enemy_2142_shsggd").is_some_and(|&count| count > 0)
    {
        groups.push(json!({"index":groups.len(),"done":0,"items":[{"id":"rogue_6_scrap_G_11","count":1,"sub":0}]}));
    }

    let guaranteed = elite || boss || duel == Some(DuelTier::Hard) || matches!(stage,
        "ro6_t_5" | "ro6_t_8" | "ro6_t_8_b" | "ro6_t_8_c" | "ro6_t_9" | "ro6_t_9_b" |
        "ro6_t_9_c" | "ro6_t_10" | "ro6_t_11");
    let layers = bands::geology_stacks(p.state, p.pkg, &p.current);
    // 普通作战的收藏品和空签等权，地质笔记每层再加一个中奖候选。
    let base_drop = guaranteed || (normal && rng_below(&mut rng, 2 + layers) != 0);
    let extra = b.snapshot["scrapExtraRelics"].i64_or_zero().max(0) as usize;
    if !base_drop && extra == 0 { return Ok(()); }

    let mut pool = relics::random_pool(p.state, p.detail, &p.current);
    if pool.is_empty() {
        pool.push(relics::exhausted_pool_relic(p.detail, &p.current).or_internal("战后收藏品池为空")?);
    }
    let config = active_pool_config(p.state, b.theme)?;
    for group in 0..usize::from(base_drop) + extra {
        let count = if base_drop && group == 0 && boss { 3 } else { 1 };
        pool.retain(|id| !groups.iter().any(|group| group["items"].array_items().any(|item| {
            item["id"].as_str().is_some_and(|shown| relics::base_id(shown) == id.as_str())
        })));
        let mut items: Vec<_> = pool_pick_indices(&mut rng, &pool, count, config.as_ref(), PoolKind::ItemRelic)
            .into_iter().enumerate()
            .map(|(sub, index)| json!({"id":pool[index],"count":1,"sub":sub})).collect();
        if items.is_empty() { break; }
        extend_collectible_choices(p.pkg, &p.current, &mut items, pool.iter().map(String::as_str), config.as_ref(), &mut rng);
        for item in &mut items {
            if let Some(id) = item["id"].as_str().and_then(|id| difficulty::relic_variant(p.pkg, &p.current, id)) {
                item["id"] = json!(id);
            }
        }
        groups.push(json!({"index":groups.len(),"done":0,"items":items}));
    }
    Ok(())
}
