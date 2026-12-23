//! Native growth effects. RL02 stores RawDesc as a string; RL03 and later use
//! string lists. Only recognized, complete clauses are interpreted.
use super::{nodes, theme_data};
use crate::rlv2::{
    RelicBuff,
    buffs::{BuffSet, EffectContract, HpCondition as When, Phase, Stack, Units, View},
};
use dtnext_data::record::strings;
use dtnext_rules_core::prelude::*;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::rlv2) enum Effect {
    MerchantRollPrice,
    PerfectShield,
    PerfectHeal,
    ThirdFloorVision,
    MerchantRefresh,
    SkyRefresh,
    Portal,
    Expedition,
    Sacrifice,
    Duel,
    CampChoices,
    WindingPaths,
    ExpandedMap,
    RestKits,
    EndingInvestment,
    CoinOptions,
    KeepCopper,
    SeedAtStart,
    TotemOptions,
    StashLimit,
    RestHeal,
    ScrapExchange,
    ExchangeExtra,
    ReturnScrap,
    FirstFloorAp,
    StashAtRest,
    SellScrap,
    DiscountEmploy,
    LegacyGold,
    Rogue4ReturnIdeas,
    DriftCache,
    SanReroll,
    WishReroll,
    CommissionExtra,
    Attack,
    Defense,
    MaxHp,
    DeployLimit,
    TemporaryHp,
    OpeningIdeas,
    OpeningLoad,
    OpeningDice,
    OpeningKits,
    CommandExp,
    OpeningGold,
    GrowthPoints,
    OpeningHp,
    OpeningKeys,
    OpeningShield,
    SquadCapacity,
    OpeningHope,
    ShopSlots,
    ScoutGold,
    PassageMaxHp,
    ExpandedViewpoint,
    CarryThreshold,
    ExpeditionEntryHope,
    DuelEntryIdeas,
    StashEntryHope,
    FirstSkyAp,
    PerfectFragment,
    ScrapOptions,
}

// The selectors are not gameplay effects. Once selected, every effect below is a
// collectible-style Key/Blackboard record evaluated by the shared BuffSet.
struct Grant {
    node: String,
    when: When,
    min_grade: Option<i64>,
    buff: RelicBuff,
}
#[derive(Default)]
struct Index(BTreeMap<String, BTreeMap<Effect, Vec<Grant>>>);

impl Effect {
    fn display(key: &str) -> Option<Self> {
        use Effect::*;
        Some(match key {
            "display_bat_attack" => Attack,
            "display_bat_def" => Defense,
            "display_bat_max_hp" => MaxHp,
            "display_bat_char_limit" => DeployLimit,
            "display_temp_hp" => TemporaryHp,
            "display_bat_conceive" => OpeningIdeas,
            "display_bur" => OpeningLoad,
            "display_dice_point" => OpeningDice,
            "display_divinationkit" => OpeningKits,
            "display_exp" => CommandExp,
            "display_gold" => OpeningGold,
            "display_grow_point" => GrowthPoints,
            "display_hp" => OpeningHp,
            "display_key_point" => OpeningKeys,
            "display_pro" => OpeningShield,
            "display_squad_capacity" => SquadCapacity,
            _ => return None,
        })
    }
    fn contract(self) -> EffectContract<'static> {
        use Effect::*;
        use Phase as At;
        let (phase, key, param) = match self {
            Attack => (At::Battle, "char_attribute_mul", "atk"),
            Defense => (At::Battle, "char_attribute_mul", "def"),
            MaxHp => (At::Battle, "char_attribute_mul", "max_hp"),
            DeployLimit => (At::Battle, "level_char_limit_add", "value"),
            TemporaryHp => (At::Battle, "level_life_point_add", "value"),
            CommandExp => (At::AfterBattle, "up_reward", "up"),
            GrowthPoints => (At::Settlement, "up_growth_point", "up"),
            OpeningIdeas | OpeningLoad | OpeningDice | OpeningKits | OpeningGold | OpeningHp
            | OpeningKeys | OpeningShield | SquadCapacity | StashLimit | OpeningHope
            | SeedAtStart => (At::Opening, "immediate_reward", "count"),
            ShopSlots => (At::Shop, "add_shop_slots", "count"),
            ScoutGold => (At::ExpeditionReturn, "range_reward", "min"),
            ExpandedViewpoint => (At::Map, "expand_viewpoint", "value"),
            CarryThreshold => (At::Map, "carry_threshold_rarity", "value"),
            PassageMaxHp => (At::EnterFloor, "zone_into_reward", "count"),
            MerchantRollPrice => (At::ShopDice, "shop_discount", "up"),
            PerfectShield | PerfectHeal | PerfectFragment => (At::AfterBattle, "gain_on_perfect", "count"),
            ExpeditionEntryHope | DuelEntryIdeas | StashEntryHope => (At::EnterNode, "node_into_reward", "count"),
            FirstSkyAp => (At::EnterSpecialArea, "secret_into_reward_once", "count"),
            ThirdFloorVision | FirstFloorAp => (At::EnterFloor, "zone_into_reward", "count"),
            MerchantRefresh => (At::Shop, "allow_merchant_refresh", "count"),
            SkyRefresh => (At::SkyShop, "allow_merchant_refresh", "count"),
            Portal => (At::Map, "unlock_portal", "value"),
            Expedition => (At::Map, "unlock_expedition", "value"),
            Sacrifice => (At::Map, "unlock_sacrifice", "value"),
            Duel => (At::Map, "unlock_duel", "value"),
            CampChoices => (At::Camp, "extra_node_choices", "count"),
            WindingPaths => (At::Map, "open_side_paths", "value"),
            ExpandedMap => (At::Map, "expand_special_floors", "value"),
            RestKits | RestHeal => (At::EnterSafeHouse, "node_into_reward", "count"),
            EndingInvestment => (At::Ending, "add_investment", "count"),
            CoinOptions | TotemOptions | ScrapOptions => (At::BattleReward, "extra_reward_choices", "count"),
            KeepCopper => (At::CopperDraw, "allow_keep_copper", "value"),
            ScrapExchange => (At::Sacrifice, "allow_scrap_exchange", "value"),
            ExchangeExtra => (At::Sacrifice, "add_exchange_count", "count"),
            ReturnScrap => (At::ExpeditionReturn, "allow_extra_scrap", "value"),
            StashAtRest => (At::EnterSafeHouse, "allow_stashed_recruit", "value"),
            SellScrap => (At::Shop, "allow_sell_scrap", "value"),
            DiscountEmploy => (At::Employ, "allow_discount_slot", "value"),
            LegacyGold => (At::Cultivate, "immediate_reward", "count"),
            Rogue4ReturnIdeas => (At::ExpeditionReturn, "immediate_reward", "count"),
            DriftCache => (At::BattleReward, "unlock_drift_cache", "value"),
            SanReroll => (At::EnterFloor, "allow_sanity_reroll", "count"),
            WishReroll => (At::Wish, "allow_wish_reroll", "count"),
            CommissionExtra => (At::Commission, "extra_reward_pick", "count"),
        };
        EffectContract::new(
            phase,
            key,
            param,
            match self {
                Attack | Defense | MaxHp | CommandExp | GrowthPoints => Units::Percent,
                MerchantRollPrice => Units::PricePercent,
                _ => Units::Count,
            },
            match self {
                MerchantRollPrice => Stack::Min,
                PerfectHeal | PerfectShield => Stack::Max,
                _ => Stack::Sum,
            },
        )
    }
    fn record(self, pkg: &Package, theme: &str, n: i64) -> Option<RelicBuff> {
        use Effect::*;
        let c = self.contract();
        let mut buff = RelicBuff::scalar(c.key, c.param, c.encode(n));
        let mut label = |key: &str, value: &str| {
            buff.entries
                .push((key.to_owned(), None, Some(value.to_owned())))
        };
        let const_id = match self {
            PerfectShield | OpeningShield => Some("ShieldItemId"),
            PerfectHeal | RestHeal | OpeningHp => Some("HpItemId"),
            OpeningIdeas | Rogue4ReturnIdeas | DuelEntryIdeas | OpeningKeys | ThirdFloorVision => Some("KeyItemId"),
            OpeningKits | RestKits => Some("DivinationKitItemId"),
            OpeningGold | LegacyGold | MerchantRollPrice => Some("GoldItemId"),
            PassageMaxHp => Some("MaxHpItemId"),
            OpeningHope | ExpeditionEntryHope | StashEntryHope => Some("PopulationItemId"),
            SquadCapacity => Some("SquadCapacityItemId"),
            CommandExp => Some("ExpItemId"),
            _ => None,
        };
        let detail = || {
            use crate::rlv2::content::RogueTables;
            pkg.rogue_detail(theme)
        };
        if let Some(field) = const_id {
            label("id", detail()?.table("GameConst")?.nonempty_str(field)?);
        }
        let item = match self {
            OpeningLoad => Some("max_weight"),
            OpeningDice => Some("dice"),
            StashLimit => Some("stash_recruit_limit"),
            FirstFloorAp => Some("ap"),
            _ => None,
        };
        if let Some(suffix) = item {
            label("id", &format!("{theme}_{suffix}"));
        }
        match self {
            SeedAtStart => label("id", crate::rlv2::scrap::seed_id(pkg)?),
            CommandExp => label("mask", "battle"),
            PassageMaxHp => label("from", "PASSAGE"),
            ThirdFloorVision => label("zone", "zone_3"),
            FirstFloorAp => label("zone", "zone_1"),
            CoinOptions => label("reward", "copper"),
            TotemOptions => label("reward", "totem"),
            ScrapOptions => label("reward", "scrap"),
            PerfectFragment => label("reward", "fragment"),
            ExpeditionEntryHope => label("node", "EXPEDITION"),
            DuelEntryIdeas => label("node", "DUEL"),
            StashEntryHope => label("node", "STASHED_RECRUIT"),
            FirstSkyAp => {
                use crate::rlv2::content::RogueTables;
                let item = pkg.rogue_module(theme)?.table("Sky")?
                    .table("ModuleConsts")?.nonempty_str("SkyApItemId")?;
                label("id", item);
            }
            _ => {}
        }
        Some(buff)
    }
}

fn number(text: &str) -> Option<i64> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}
fn between(text: &str, prefix: &str, suffix: &str) -> Option<i64> {
    number(text.strip_prefix(prefix)?.strip_suffix(suffix)?)
}

fn parse(text: &str) -> Option<(Effect, When, i64)> {
    use Effect::*;
    let text = text.strip_suffix("（同类效果不叠加）").unwrap_or(text);
    if let Some((hp, amount)) = text
        .strip_prefix("目标生命高于")
        .and_then(|s| s.split_once("时，完美作战后可获得"))
    {
        return Some((
            PerfectShield,
            When::HpAbove(number(hp)?),
            number(amount.strip_suffix("护盾值")?)?,
        ));
    }
    if let Some((hp, amount)) = text
        .strip_prefix("目标生命不高于")
        .and_then(|s| s.split_once("时，完美作战后可回复"))
    {
        return Some((
            PerfectHeal,
            When::HpAtMost(number(hp)?),
            number(amount.strip_suffix("目标生命")?)?,
        ));
    }
    let amount = [
        (
            EndingInvestment,
            "每次通过结局后，前瞻性投资系统源石锭余额+",
            "",
        ),
        (
            MerchantRollPrice,
            "“诡意行商”节点掷骰后，有概率以",
            "%价格购买商品",
        ),
        (MerchantRefresh, "“诡意行商”节点可以刷新", "次商品"),
        (ThirdFloorVision, "进入第三层时，抗干扰指数+", ""),
        (CoinOptions, "通宝掉落时可选项+", ""),
        (ScrapOptions, "战斗获得零件时额外增加", "个可选项"),
        (ExpeditionEntryHope, "进入先行一步节点获得", "希望"),
        (DuelEntryIdeas, "进入狭路相逢节点获得", "缕构想"),
        (StashEntryHope, "进入“指点迷津”，希望+", ""),
        (FirstSkyAp, "首次进入岁兽残识时，剩余烛火+", ""),
        (RestKits, "每次进入“安全的角落”节点时，票券+", ""),
        (RestHeal, "进入“安全的角落”时回复", "点目标生命值"),
        (ExchangeExtra, "“失与得”节点可交换次数+", ""),
        (FirstFloorAp, "进入第一层时，行动力+", ""),
        (
            Rogue4ReturnIdeas,
            "先行一步节点派遣的队员可以带回",
            "个构想",
        ),
        (SeedAtStart, "初始额外获得", "个“种子”零件"),
        (TotemOptions, "战斗获得的密文板增加", "个选项"),
        (StashLimit, "招募券留存上限+", ""),
        (LegacyGold, "培育种子获得襁褓生灵时，源石锭+", ""),
    ]
    .into_iter()
    .find_map(|(key, left, right)| between(text, left, right).map(|n| (key, n)));
    if let Some((key, n)) = amount {
        return Some((key, When::Always, n));
    }
    let flag = match text {
        "探索中会出现“失与得”节点" | "探险中会出现“失与得”节点" | "解锁“风雨际会”节点" => {
            Sacrifice
        }
        "探索中会出现“树篱之途”节点"
        | "探险中会出现“思维边界”节点"
        | "探险中会出现“误入奇境”节点" | "解锁“误入奇境”节点" => Portal,
        "探索中会出现“先行一步”节点" | "探险中会出现“先行一步”节点" | "解锁“紧急运输”节点" => {
            Expedition
        }
        "探险中会出现“狭路相逢”节点" => Duel,
        "“指点迷津”节点会出现额外选项" => CampChoices,
        "使每一层中，除初始节点和末尾节点外，所有非刷新节点生成的“指点迷津”和“误入奇境”节点的上下通路变为可通行" => {
            WindingPaths
        }
        "洪陆楼、山水阁出现额外随机节点，始末陵必定出现“诡意行商”和“指点迷津”" => {
            ExpandedMap
        }
        "“失与得”出现额外选项（可以交换零件）" => ScrapExchange,
        "“先行一步”归来时额外获得随机加工品" => ReturnScrap,
        "“安全的角落”节点可使用留存的券招募干员" => StashAtRest,
        "“诡意行商”节点可以出售零件" => SellScrap,
        "“应急助力”节点出现打折栏位" => DiscountEmploy,
        "“诡意行商”节点可刷新商品" | "“诡意行商”与“秘境行商”节点可刷新商品" => {
            MerchantRefresh
        }
        "“易与”节点可刷新商品" => SkyRefresh,
        "解锁留钱功能。重新投钱时，可留下已投出的通宝，留钱将保持已投出状态" => {
            KeepCopper
        }
        "解锁“漂流秘匣”物品" => DriftCache,
        "进入新区域掷骰产生较差效果时，可消耗次数重掷，取重掷结果（每场探索限一次）" => {
            SanReroll
        }
        "在“得偿所愿”节点掷骰为1时，可消耗次数重掷，取重掷结果（每个节点限一次）" => {
            WishReroll
        }
        "心胜于物分队完成地区委托后可额外选择一次奖励" => CommissionExtra,
        "完美作战时，额外掉落一缕思绪" => PerfectFragment,
        _ => return None,
    };
    Some((flag, When::Always, 1))
}

fn carry_threshold(pkg: &Package, theme: &str, text: &str) -> Option<(Effect, When, RelicBuff)> {
    let (stars, value) = text.split_once("负荷干员提升的临界值+")?;
    let tiers = stars.split('、')
        .map(|s| number(s.strip_suffix('星')?).filter(|n| (1..=6).contains(n)))
        .collect::<Option<Vec<_>>>()?;
    let mut buff = Effect::CarryThreshold.record(pkg, theme, number(value)?)?;
    buff.entries.push(("rarity".into(), None, Some(tiers.into_iter().map(|n| (n - 1).to_string()).collect::<Vec<_>>().join(","))));
    Some((Effect::CarryThreshold, When::Always, buff))
}

// A linked (free) development node is not active just because the numeric
// difficulty was reached: its permanent predecessor must also have been learned.
fn linked_record(pkg: &Package, theme: &str, text: &str) -> Option<(Effect, When, RelicBuff)> {
    use Effect::*;
    if let Some(raise) = carry_threshold(pkg, theme, text) {
        return Some(raise);
    }
    if let Some(range) = text
        .strip_prefix("“先行一步”节点派遣的队员可带来")
        .and_then(|s| s.strip_suffix("源石锭"))
    {
        let (low, high) = range.split_once('-')?;
        let (low, high) = (number(low)?, number(high)?);
        if high < low || low <= 0 {
            return None;
        }
        let mut b = RelicBuff::scalar("range_reward", "min", low as f64);
        b.entries.push(("max".into(), Some(high as f64), None));
        use crate::rlv2::{content::RogueTables, economy::NativeResource};
        let gold = NativeResource::Gold.id(&pkg.rogue_detail(theme)?)?;
        b.entries.push(("id".into(), None, Some(gold.to_owned())));
        return Some((ScoutGold, When::Always, b));
    }
    if text == "“羽瞰点”揭露的视野范围变大" {
        return Some((
            ExpandedViewpoint,
            When::Always,
            ExpandedViewpoint.record(pkg, theme, 1)?,
        ));
    }
    let quantity = [
        (Attack, "我方单位攻击力+", "%"),
        (Defense, "我方单位防御力+", "%"),
        (MaxHp, "我方单位生命值+", "%"),
        (CommandExp, "战斗获取指挥经验+", "%"),
        (OpeningGold, "初始源石锭+", ""),
        (OpeningShield, "初始护盾值+", ""),
        (OpeningHope, "初始希望值+", ""),
        (GrowthPoints, "迷路幼伥获取效率+", "%"),
        (GrowthPoints, "源流样本获取效率+", "%"),
        (GrowthPoints, "魂灵书签获取效率+", "%"),
        (RestHeal, "进入“安全的角落”节点回复", "目标生命"),
        (
            PassageMaxHp,
            "通过“险路尽头”或“险路小径”进入下一区域后目标生命上限+",
            "",
        ),
    ]
    .into_iter()
    .find_map(|(kind, left, right)| between(text, left, right).map(|n| (kind, When::Always, n)));
    let extra_slots = || {
        let text = text
            .strip_prefix("诡意行商中会额外出售")
            .or_else(|| text.strip_prefix("“诡意行商”中会额外出售"))?
            .strip_suffix("个商品")?;
        let n = match text {
            "一" => 1,
            "两" | "二" => 2,
            "三" => 3,
            _ => number(text)?,
        };
        Some((ShopSlots, When::Always, n))
    };
    let (kind, when, n) = quantity.or_else(extra_slots).or_else(|| parse(text))?;
    Some((kind, when, kind.record(pkg, theme, n)?))
}

fn index(pkg: &Package) -> Arc<Index> {
    pkg.cached_projection(|| {
        let mut result = Index::default();
        for theme in [
            "rogue_1", "rogue_2", "rogue_3", "rogue_4", "rogue_5", "rogue_6",
        ] {
            let Some(growth) = theme_data(pkg, theme) else {
                continue;
            };
            let Some(list) = growth.list("Developments") else {
                continue;
            };
            let rows = result.0.entry(theme.to_owned()).or_default();
            for (id, node) in nodes(list) {
                if super::growth_cost(id, &node).is_none() {
                    if node.i64("NodeType") != Some(3) || node.str("BuffId") != Some(id) {
                        continue;
                    }
                    let Some(min) = growth
                        .dict_record("DevelopmentsDifficultyNodeInfos", id)
                        .filter(|row| row.str("BuffId") == Some(id))
                        .and_then(|row| row.i64("EnableGrade"))
                        .filter(|n| *n > 0)
                    else {
                        continue;
                    };
                    for text in node
                        .str("RawDesc")
                        .into_iter()
                        .chain(strings(node.list("RawDesc")))
                    {
                        for clause in text.split(['；', ';']) {
                            if let Some((kind, when, buff)) = linked_record(pkg, theme, clause) {
                                rows.entry(kind).or_default().push(Grant {
                                    node: id.to_owned(),
                                    when,
                                    min_grade: Some(min),
                                    buff,
                                });
                            }
                        }
                    }
                    continue;
                }
                for row in node.records("BuffDisplayInfo") {
                    let Some((effect, n)) = row
                        .str("DisplayType")
                        .and_then(Effect::display)
                        .zip(row.i64("DisplayNum"))
                    else {
                        continue;
                    };
                    if let Some(buff) = effect.record(pkg, theme, n) {
                        rows.entry(effect).or_default().push(Grant {
                            node: id.to_owned(),
                            when: When::Always,
                            min_grade: None,
                            buff,
                        });
                    }
                }
                for text in node
                    .str("RawDesc")
                    .into_iter()
                    .chain(strings(node.list("RawDesc")))
                {
                    for clause in text.split(['；', ';']) {
                        // RL05 combines an opening display bonus and a separately
                        // triggered room bonus in one clause. Neither is the ending bonus.
                        let clause = clause
                            .find("，每次进入")
                            .map_or(clause, |at| &clause[at + '，'.len_utf8()..]);
                        let parsed = carry_threshold(pkg, theme, clause).or_else(|| {
                            let (effect, when, n) = parse(clause)?;
                            Some((effect, when, effect.record(pkg, theme, n)?))
                        });
                        if let Some((effect, when, buff)) = parsed {
                            rows.entry(effect).or_default().push(Grant {
                                node: id.to_owned(),
                                when,
                                min_grade: None,
                                buff,
                            });
                        }
                    }
                }
            }
        }
        result
    })
}

#[derive(Clone, Copy)]
enum Origins {
    Paid,
    Linked(i64),
    Both(Option<i64>),
}
impl Origins {
    fn includes(self, threshold: Option<i64>) -> bool {
        match (self, threshold) {
            (Self::Paid | Self::Both(_), None) => true,
            (Self::Linked(grade) | Self::Both(Some(grade)), Some(min)) => grade >= min,
            _ => false,
        }
    }
}

fn emit_grants(
    into: &mut BuffSet,
    theme: &str,
    effect: Effect,
    rows: &[Grant],
    view: &View<'_>,
    hp: Option<i64>,
    origins: Origins,
) {
    let phase = effect.contract().phase.name();
    for (ordinal, grant) in rows.iter().enumerate() {
        if origins.includes(grant.min_grade)
            && grant.when.accepts(hp)
            && view.has_development(&grant.node)
        {
            // A node may intentionally carry multiple effects or multiple operations with the same key.
            // The selector and ordinal are stable across full-phase and narrow projections.
            let owner = format!("growth/{theme}/{}/{effect:?}", grant.node);
            into.emit_once(phase, &owner, ordinal, grant.buff.clone());
        }
    }
}

/// Dispatches frozen permanent nodes and eligible package-linked nodes alongside
/// held collectibles. Pure projection: no inventory writes and no reward claims.
pub(in crate::rlv2) fn project_phase(
    pkg: &Package,
    theme: &str,
    unlocked: Option<&Value>,
    game: &Value,
    phase: &str,
    hp: Option<i64>,
    into: &mut BuffSet,
) {
    if game["theme"].as_str() != Some(theme) {
        return;
    }
    let grade = (game["mode"] == "NORMAL")
        .then(|| game["modeGrade"].as_i64())
        .flatten();
    project_grants(pkg, theme, unlocked, phase, hp, Origins::Both(grade), into);
}

pub(in crate::rlv2) fn project_paid_phase(
    pkg: &Package,
    theme: &str,
    unlocked: &Value,
    phase: &str,
    hp: Option<i64>,
    into: &mut BuffSet,
) {
    project_grants(pkg, theme, Some(unlocked), phase, hp, Origins::Paid, into);
}

fn project_grants(
    pkg: &Package,
    theme: &str,
    unlocked: Option<&Value>,
    phase: &str,
    hp: Option<i64>,
    origins: Origins,
    into: &mut BuffSet,
) {
    let frozen = View::new(theme).with_unlocked(unlocked);
    if let Some(ops) = index(pkg).0.get(theme) {
        for (&kind, rows) in ops {
            let spec = kind.contract();
            if spec.phase.name() != phase {
                continue;
            }
            if matches!(
                kind,
                Effect::Attack
                    | Effect::Defense
                    | Effect::MaxHp
                    | Effect::DeployLimit
                    | Effect::TemporaryHp
            ) {
                // Growth percentages are additive *within* this permanent source;
                // merging them into a real relic or sending one multiply per node changes combat.
                let mut learned = BuffSet::default();
                emit_grants(
                    &mut learned,
                    theme,
                    kind,
                    rows,
                    &frozen,
                    hp,
                    origins,
                );
                if let Some(total) = spec.number(&learned) {
                    let owner = format!("growth-group/{theme}/{kind:?}");
                    into.emit_once(
                        phase,
                        &owner,
                        0,
                        RelicBuff::scalar(spec.key, spec.param, total),
                    );
                }
            } else {
                // In particular afterBattle/up_reward remains one operation per learned EXP node.
                emit_grants(into, theme, kind, rows, &frozen, hp, origins);
            }
        }
    }
}

fn selected(
    pkg: &Package,
    theme: &str,
    unlocked: Option<&Value>,
    effect: Effect,
    hp: Option<i64>,
    linked_grade: Option<i64>,
) -> BuffSet {
    let mut buffs = BuffSet::default();
    if let Some(rows) = index(pkg).0.get(theme).and_then(|t| t.get(&effect)) {
        let frozen = View::new(theme).with_unlocked(unlocked);
        let origins = linked_grade.map_or(Origins::Paid, Origins::Linked);
        emit_grants(&mut buffs, theme, effect, rows, &frozen, hp, origins);
    }
    buffs
}

pub(in crate::rlv2) fn amount(
    pkg: &Package,
    theme: &str,
    unlocked: Option<&Value>,
    effect: Effect,
    hp: Option<i64>,
) -> i64 {
    let spec = effect.contract();
    spec.number(&selected(pkg, theme, unlocked, effect, hp, None))
        .map(|n| spec.decode(n))
        .unwrap_or(0)
}

pub(super) fn has_growth_tier(pkg: &Package, theme: &str, node: &str, effect: Effect) -> bool {
    index(pkg)
        .0
        .get(theme)
        .and_then(|t| t.get(&effect))
        .is_some_and(|rows| {
            rows.iter()
                .filter(|g| g.node == node && g.min_grade.is_some())
                .count()
                == 1
        })
}

pub(in crate::rlv2) fn linked(
    pkg: &Package,
    theme: &str,
    unlocked: Option<&Value>,
    game: &Value,
    effect: Effect,
    hp: Option<i64>,
) -> i64 {
    if game["theme"].as_str() != Some(theme) || game["mode"] != "NORMAL" {
        return 0;
    }
    let Some(grade) = game["modeGrade"].as_i64() else {
        return 0;
    };
    let spec = effect.contract();
    spec.number(&selected(pkg, theme, unlocked, effect, hp, Some(grade)))
        .map(|n| spec.decode(n))
        .unwrap_or(0)
}

pub(in crate::rlv2) fn scout_gold(
    pkg: &Package,
    unlocked: Option<&Value>,
    game: &Value,
) -> Option<(i64, i64)> {
    if game["theme"] != "rogue_3" || game["mode"] != "NORMAL" {
        return None;
    }
    let buffs = selected(
        pkg,
        "rogue_3",
        unlocked,
        Effect::ScoutGold,
        None,
        Some(game["modeGrade"].as_i64()?),
    );
    let spec = Effect::ScoutGold.contract();
    let mut options = buffs.iter(spec.phase.name(), spec.key);
    let reward = options.next()?;
    if options.next().is_some() {
        return None;
    }
    Some((reward.num("min")? as i64, reward.num("max")? as i64))
}

pub(in crate::rlv2) fn display_total(
    pkg: &Package,
    theme: &str,
    unlocked: Option<&Value>,
    key: &str,
) -> i64 {
    Effect::display(key)
        .map(|e| amount(pkg, theme, unlocked, e, None))
        .unwrap_or(0)
}

/// In these themes each earned EXP bonus is rounded/applied independently. Keep
/// the separate up_reward records, rather than pre-summing them into one percent.
pub(in crate::rlv2) fn run(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    effect: Effect,
) -> i64 {
    amount(
        pkg,
        theme,
        super::run_nodes(state, theme).as_ref(),
        effect,
        None,
    )
}

pub(in crate::rlv2) fn carry_raises(pkg: &Package, unlocked: Option<&Value>, game: &Value) -> [i64; 6] {
    let mut raises = [0i64; 6];
    if game["theme"] != "rogue_4" || game["mode"] != "NORMAL" { return raises; }
    let effect = Effect::CarryThreshold;
    let spec = effect.contract();
    let mut buffs = BuffSet::default();
    project_phase(pkg, "rogue_4", unlocked, game, spec.phase.name(), None, &mut buffs);
    for buff in buffs.iter(spec.phase.name(), spec.key) {
        if let Some((tiers, value)) = buff.label_value("rarity").zip(buff.num(spec.param)) {
            for tier in tiers.split(',').filter_map(|n| n.parse::<usize>().ok()) {
                if let Some(raise) = raises.get_mut(tier) {
                    *raise = raise.saturating_add(spec.decode(value));
                }
            }
        }
    }
    raises
}
