//! Public rules apply only to audited original-edition windows, never by banner image or family alone.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

const EDITION: &str = "c170d2febda6eda7b8fbac26772cd9a3ba0747b71266ce4ba956d823e891f0b3";
type Members = BTreeMap<i64, Vec<String>>;

pub(super) struct Edition {
    core: [Option<Members>; 4],
    standard: Option<Members>,
}

fn complete(mut members: Members, sizes: [usize; 4]) -> Option<Members> {
    for (i, n) in sizes.into_iter().enumerate() {
        let ids = members.get_mut(&(2 + i as i64))?;
        ids.sort_unstable();
        ids.dedup();
        if ids.len() != n {
            return None;
        }
    }
    Some(members)
}

impl Edition {
    pub(super) fn read(package: &Package, pools: &BTreeMap<String, PoolInfo>) -> Option<Self> {
        let release = package.release.as_ref()?;
        if release.release_id != EDITION
            || release.client_version.as_deref() != Some("2.8.01")
            || release.res_version.as_deref() != Some("26-12-16-17-03-02-23582173")
            || package.custom_content_summary().is_some()
        {
            return None;
        }
        let limited: BTreeSet<_> = pools
            .values()
            .filter(|p| p.rule_type == "LIMITED")
            .map(|p| p.limited_char_id.as_str())
            .collect();
        let mut core: [Members; 4] = std::array::from_fn(|_| Members::new());
        let mut standard = Members::new();
        for id in package.keys(CHARACTER_TABLE, CHARS_CONTAINER)? {
            let c = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &id)?;
            let rank = c.i64_or_zero("Rarity");
            if !id.starts_with("char_")
                || c.bool("IsNotObtainable") == Some(true)
                || !(2..=5).contains(&rank)
            {
                continue;
            }
            let token = c.nonempty_str("ClassicPotentialItemId");
            if let Some(token) = token {
                let item = package.record(ITEM_TABLE, ITEMS_CONTAINER, token)?;
                // The four selections were compared with every published member in the pinned
                // edition. Never use these token ranges on a different package or a different era.
                let upper = [
                    [1_500_017, 1_400_052, 1_300_048, 1_200_022],
                    [1_500_017, 1_400_053, 1_300_064, 1_200_034],
                    [1_500_017, 1_400_053, 1_300_071, 1_200_042],
                ];
                let order = item.i64("SortId")?;
                for (i, cutoffs) in upper.iter().enumerate() {
                    if order > 0 && order <= cutoffs[(rank - 2) as usize] {
                        core[i].entry(rank).or_default().push(id.clone());
                    }
                }
                core[3].entry(rank).or_default().push(id.clone());
            }
            // ItemObtainApproach covers recruitment and collaborations as well as standard draws.
            if c.str("ItemObtainApproach")
                .is_some_and(|s| s.starts_with("招募寻访"))
                && (rank <= 3 || token.is_none())
                && !limited.contains(id.as_str())
                && !exclusive(&id, &c)
            {
                standard.entry(rank).or_default().push(id);
            }
        }
        let [a, b, c, d] = core;
        Some(Self {
            core: [
                complete(a, [16, 44, 38, 21]),
                complete(b, [16, 45, 54, 33]),
                complete(c, [16, 45, 61, 41]),
                complete(d, [16, 46, 68, 48]),
            ],
            standard: complete(standard, [16, 48, 47, 47]),
        })
    }

    fn cohort(&self, pool: &PoolInfo) -> Option<&Members> {
        let i = match pool.open_time {
            1680753600..=1713383999 => 0,
            1713384000..=1744833599 => 1,
            1744833600..=1776283199 => 2,
            1776283200..=1796846400 => 3,
            _ => return None,
        };
        self.core[i].as_ref()
    }

    pub(super) fn partial(&self, pool: &PoolInfo) -> Option<Value> {
        match pool.rule_type.as_str() {
            "CLASSIC" | "CLASSIC_DOUBLE" => Some(json!({
                "perAvailList":tier_rows(self.cohort(pool)?),"pityScope":"classic","sixStarRamp":{"afterMisses":50,"increment":0.02},
                "transferThresholds":(pool.rule_type=="CLASSIC_DOUBLE"&&pool.guarantee_name=="中坚选调").then_some([150,300])
            })),
            "CLASSIC_ATTAIN"
                if pool.attain_rare_6_num == 1
                    && matches!(
                        pool.pool_id.as_str(),
                        "CLASSIC_ATTAIN_45_0_2" | "CLASSIC_ATTAIN_57_0_2" | "CLASSIC_ATTAIN_68_0_2"
                    ) =>
            {
                Some(json!({
                    "firstSix":"preferUnownedFromAttainRare6CharList", "pityScope":"pool",
                    "unlistedTierMembership":"notEstablished"
                }))
            }
            "FESCLASSIC" if matches!(pool.open_time, 1778702400 | 1787169600 | 1794427200) => {
                Some(json!({
                    "baseSix":0.02,"baseFive":0.08,"pityScope":"classic"
                }))
            }
            "BACKFLOW" if pool.pool_id == "RETURN_71_0_1" => Some(
                json!({"pityScope":"pool","sixStarRoster":"selectedOnly","minimumDaysAbsent":180}),
            ),
            _ => None,
        }
    }

    pub(super) fn detail(&self, package: &Package, pool: &PoolInfo) -> Option<(Value, Published)> {
        if !verified_window(pool)
            || pool.open_time <= 0
            || pool.end_time < pool.open_time
            || !pool.guarantee_five
            || pool.guarantee_five_count != Some(10)
        {
            return None;
        }
        let classic = matches!(pool.rule_type.as_str(), "CLASSIC" | "CLASSIC_DOUBLE");
        let native = package.record(GACHA_TABLE, "GachaPoolClient", &pool.pool_id)?;
        let (members, up6, up5) = if classic {
            if (pool.rule_type == "CLASSIC" && !pool.guarantee_name.is_empty())
                || (pool.rule_type == "CLASSIC_DOUBLE" && pool.guarantee_name != "中坚选调")
            {
                return None;
            }
            let meta = dynamic_value(&native, "DynMeta")?;
            let six = vec![
                meta.field_str("main6RarityCharId")?.to_owned(),
                meta.field_str("sub6RarityCharId")?.to_owned(),
            ];
            let five = string_list(meta.get("rare5CharList"));
            if five.len() != 3 {
                return None;
            }
            (self.cohort(pool)?, six, five)
        } else {
            let (six, five): (&[&str], &[&str]) = match pool.pool_id.as_str() {
                "SINGLE_80_0_1" => (
                    &["char_4152_morphs"],
                    &["char_4240_roland", "char_4105_almond"],
                ),
                "SINGLE_80_0_3" => (
                    &["char_4212_nasti"],
                    &["char_4214_cairn", "char_4237_jcinta"],
                ),
                "DOUBLE_80_0_2" => (
                    &["char_1043_leizi2", "char_4082_qiubai"],
                    &["char_4178_alanna", "char_4081_warmy", "char_4191_tippi"],
                ),
                "DOUBLE_80_0_4" => (
                    &["char_4132_ascln", "char_1019_siege2"],
                    &["char_497_ctable", "char_493_firwhl", "char_4014_lunacu"],
                ),
                _ => return None,
            };
            if !matches!(
                (
                    pool.rule_type.as_str(),
                    pool.guarantee_name.as_str(),
                    six.len()
                ),
                ("SINGLE", "定向选调", 1) | ("DOUBLE", "标准选调", 2)
            ) {
                return None;
            }
            (
                self.standard.as_ref()?,
                six.iter().map(|x| (*x).to_owned()).collect(),
                five.iter().map(|x| (*x).to_owned()).collect(),
            )
        };
        let facts = Published {
            classic,
            kind: match pool.rule_type.as_str() {
                "DOUBLE" | "CLASSIC_DOUBLE" => Kind::Double,
                "SINGLE" => Kind::Single,
                "CLASSIC" => Kind::Plain,
                _ => return None,
            },
        };
        let ups=[(SIX_STAR,up6),(FIVE_STAR,up5)].into_iter().map(|(rank,ids)| json!({"rarityRank":rank,"count":ids.len(),"percent":0.5/(ids.len() as f64),"charIdList":ids})).collect::<Vec<_>>();
        let avail = tier_rows(members);
        let family = if classic { "中坚" } else { "标准" };
        let mut objects = vec![
            native_text::text(0, &format!("{family}寻访")),
            native_text::render("UP_CHAR"),
            native_text::render("AVAIL_CHAR"),
            native_text::text(
                5,
                &format!(
                    "六星基础出率2%；连续50抽未出六星，从第51抽起每抽增加2个百分点，上限100%。{family}池共享六星计数，获得六星即重置。前10抽至少获得一名五星或以上干员。"
                ),
            ),
        ];
        match facts.kind {Kind::Double=>objects.push(native_text::text(5,"本期累计150抽以后，下一名六星为本期两名UP之一；累计300抽以后，下一名六星为另一名。各触发一次，不跨期。")),Kind::Single=>objects.push(native_text::text(5,"本期连续150抽未获当期六星UP，之后下一名六星必为该UP，仅一次，不跨期。")),Kind::Plain=>{}}
        Some((
            json!({"gachaObjGroups":null,"availCharInfo":{"perAvailList":avail},"upCharInfo":{"perCharList":ups},"limitedChar":[],"weightUpCharInfoList":[],"gachaObjList":objects}),
            facts,
        ))
    }
}

fn tier_rows(members: &Members) -> Vec<Value> {
    members
        .iter()
        .rev()
        .map(|(rank, ids)| {
            json!({"rarityRank":rank,"charIdList":ids,
        "totalPercent":match rank {5=>0.02,4=>0.08,3=>0.5,_=>0.4}})
        })
        .collect()
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Plain,
    Single,
    Double,
}
#[derive(Clone, Copy)]
pub(super) struct Published {
    pub classic: bool,
    pub kind: Kind,
}

// The recruitment label also covers recruit-only operators and collaboration banners.
fn exclusive(id: &str, c: &Record<'_>) -> bool {
    matches!(
        id,
        "char_211_adnach" | "char_127_estell" | "char_155_tiger" | "char_163_hpsts"
    ) || matches!(
        c.str("TeamId"),
        Some("rainbow" | "laios" | "mujica" | "sees")
    ) || c
        .str("DisplayNumber")
        .is_some_and(|code| code.starts_with("MH"))
}

// In this immutable edition every fixed kernel double from April 3, 2025 through
// December 10, 2026 was verified individually. Non-fixed events have different rules.
fn verified_window(pool: &PoolInfo) -> bool {
    (pool.rule_type == "CLASSIC_DOUBLE" && (1743624000..=1796846400).contains(&pool.open_time))
        || matches!(
            pool.pool_id.as_str(),
            "CLASSIC_37_0_1"
                | "CLASSIC_37_0_2"
                | "CLASSIC_38_0_3"
                | "CLASSIC_41_0_1"
                | "CLASSIC_42_0_1"
                | "CLASSIC_42_0_2"
                | "CLASSIC_42_0_3"
                | "CLASSIC_45_0_1"
                | "CLASSIC_47_0_3"
                | "CLASSIC_48_0_1"
                | "CLASSIC_48_0_2"
                | "CLASSIC_49_0_1"
                | "CLASSIC_51_0_1"
                | "CLASSIC_53_0_1"
                | "CLASSIC_55_0_2"
                | "CLASSIC_56_0_2"
                | "CLASSIC_57_0_3"
                | "CLASSIC_58_0_4"
                | "SINGLE_80_0_1"
                | "SINGLE_80_0_3"
                | "DOUBLE_80_0_2"
                | "DOUBLE_80_0_4"
        )
}
