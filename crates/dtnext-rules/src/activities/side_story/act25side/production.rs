//! Lone Trail production data, per-edition wallet and harvest.

pub mod content {
    use crate::battle::activity::{DropRound, Drops};
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::stage::STAGE_TABLE;
    pub(crate) use dtnext_rules_core::activity::stage_cleared as stage_clear;
    use crate::activities::shared::sidestory::{self, Archive};
    use dtnext_rules_core::stage::StandardBattleStage;

    pub use dtnext_rules_core::activity::act25side::{ORIGINAL, RERUN, edition_at};

    pub const RETRO: &str = "permanent_sub_5_Lone_Trail";
    pub(crate) const ENTRY_STAGE: &str = "main_01-10";
    const STAGE_PREFIX: &str = "act25side_";
    pub(in super::super) const FAVOR_CHARACTERS: [&str; 4] = [
        "char_249_mlyss",
        "char_4027_heyak",
        "char_1031_slent2",
        "char_4006_melnte",
    ];

    crate::activities::shared::sidestory::story_stages! {
        STAGE_PREFIX, [ORIGINAL, RERUN], Archive::Activity(RETRO);
        active: |pkg, now| edition_at(pkg, now, false),
        entered: |state| stage_clear(state, ENTRY_STAGE),
        allowed: |state, stage, archived| {
            if archived {
                sidestory::archive_unlocked(state, RETRO)
            } else {
                !is_fog_stage(stage) || state.contains(&["dungeon", "stages", stage])
            }
        },
        entries: [
            "act25side_st01", "act25side_ex01", "act25side_s01_a", "act25side_s01_b",
            "act25side_sp01", "act25side_sp02",
        ],
    }

    fn fog_index(stage: &str) -> Option<&'static str> {
        match stage {
            "act25side_sp01" => Some("01"),
            "act25side_sp02" => Some("02"),
            _ => None,
        }
    }

    pub fn is_fog_stage(stage: &str) -> bool {
        fog_index(stage).is_some()
    }

    pub fn unlock_fog(state: &mut PlayerState, package: &Package, stage: &str, now: i64) -> RuleResult {
        let index = fog_index(stage).or_bad_request("未知的秘密区块关卡")?;
        let edition = edition_at(package, now, false)
            .filter(|_| {
                STAGES.open(package, stage, now) == Some(true) && stage_clear(state, ENTRY_STAGE)
            }).or_bad_request("孤星秘密区块未开放")?;
        let row = package
            .record(
                STAGE_TABLE,
                "StageFogInfo",
                &format!("{edition}_lock{index}"),
            )
            .filter(|row| row.str("StageId") == Some(stage)).or_internal("孤星秘密区块配置缺失")?;
        let path = ["dungeon", "stages", stage];
        if state.contains(&path) {
            return Ok(());
        }
        let required = row.str("PreposedStageId").or_internal("孤星秘密区块前置缺失")?;
        RuleError::reject_if(!stage_clear(state, required), "秘密区块的前置关卡尚未通关")?;
        let item = row.str("UnlockItemId").or_internal("孤星秘密区块许可缺失")?;
        let cost = row.i64("UnlockItemNum").filter(|count| *count > 0).or_internal("孤星秘密区块许可数量无效")?;
        let balance = state.inventory_count(item);
        RuleError::reject_if(balance < cost, "特殊作战许可不足")?;
        state.inventory_set(item, balance - cost)?;
        state.seed_dungeon_stage(stage)?;
        Ok(())
    }

    pub(crate) fn stage_variant(package: &Package, now: i64, stage: &mut StandardBattleStage) {
        if !stage_belongs(&stage.stage_id) {
            return;
        }
        if edition_at(package, now, false) == Some(ORIGINAL) {
            if let Some(suffix) = stage.zone_id.strip_prefix(RERUN) {
                stage.zone_id = format!("{ORIGINAL}{suffix}");
            }
            // 首开突袭关失败返还、通关信赖均按理智消耗的一半计算。
            if stage.stage_id.ends_with("#f#") {
                stage.ap_fail_return = stage.ap_cost / 2;
                stage.pass_favor = stage.ap_cost / 2;
            }
        }
        if is_fog_stage(&stage.stage_id) {
            for reward in &mut stage.first_rewards {
                reward.count = match reward.id.as_str() {
                    "4001" => 20_000,
                    "2003" => 10,
                    _ => reward.count,
                };
            }
        }
    }

    pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
        drops.authored_edition_currency(round, STAGE_PREFIX, super::super::economy::CURRENCIES, || {
            edition_at(round.package, round.started_at, false)
        });
    }

    pub(crate) fn favor_bonus(package: &Package, started_at: i64, char_id: &str) -> bool {
        edition_at(package, started_at, false).is_some() && FAVOR_CHARACTERS.contains(&char_id)
    }
}

pub mod economy {
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::reward::{positive_replication_exchange, split_furniture};
    use dtnext_rules_core::activity::act25side::{
        ORIGINAL, ORIGINAL_COIN, ORIGINAL_SHOP, RERUN, RERUN_COIN, RERUN_SHOP,
    };
    use super::super::KIND;
    use crate::activities::shared::currency::ShopCoin;

    crate::activities::shared::currency::edition_shops! {
        grant_currency, sync_currency;
        [(ORIGINAL, ORIGINAL_SHOP, ORIGINAL_COIN), (RERUN, RERUN_SHOP, RERUN_COIN)]
        => |state, edition, shop, _item, gain| {
            let wallet = ShopCoin::new(shop, ["activity", KIND, edition, "actCoin"]);
            let balance = wallet.balance(state).max(0).checked_add(gain).or_internal("孤星商店余额溢出")?;
            wallet.write(state, balance)
        }
    }

    pub(crate) fn coin_mirror(shop: &str) -> Option<[&'static str; 4]> {
        let (edition, _, _) = CURRENCIES.into_iter().find(|&(_, id, _)| id == shop)?;
        Some(["activity", KIND, edition, "actCoin"])
    }

    /// 复刻商店与指令目录使用相同的家具持有上限和情报凭证档位。
    pub(crate) fn replicate_furniture(
        state: &mut PlayerState,
        package: &Package,
        reward: &RewardBundle,
    ) -> RuleResult<Vec<RewardBundle>> {
        let Some((limit, value)) = positive_replication_exchange(package, RERUN, &reward.id) else {
            return Ok(vec![reward.clone()]);
        };
        split_furniture(state, reward, limit, |duplicates| {
            value.checked_mul(duplicates).or_internal("孤星复刻家具兑换数量溢出")
        })
    }
}

pub mod harvest {
    use serde::{Deserialize, Serialize};

    use crate::reset::latest_game_day_start;

    use super::super::Investigation;

    #[derive(Deserialize, Serialize)]
    #[serde(default, rename_all = "camelCase")]
    pub(in super::super) struct Harvest {
        #[serde(deserialize_with = "crate::activities::side_story::act25side::default_on_null")]
        harveness_timeline: Vec<i64>,
        pub additional_harvest: i64,
        current_rate: i64,
        pub prepared_rate: i64,
        last_harveness_ts: i64,
    }

    impl Default for Harvest {
        fn default() -> Self {
            Self {
                harveness_timeline: Vec::new(),
                additional_harvest: 0,
                current_rate: -1,
                prepared_rate: -1,
                last_harveness_ts: 0,
            }
        }
    }

    #[derive(Default, Clone, Deserialize, Serialize)]
    #[serde(default, rename_all = "camelCase")]
    pub(in super::super) struct Farm {
        through: i64,
        next_at: Option<i64>,
        rate_at: Option<i64>,
    }

    fn accrue(timeline: &mut Vec<i64>, clock: &mut Farm, interval: i64, end: i64, limit: usize) {
        if interval > 0 && timeline.len() < limit {
            let mut due = clock
                .next_at
                .unwrap_or_else(|| clock.through.saturating_add(interval));
            while due <= end && timeline.len() < limit {
                timeline.push(due);
                due = due.saturating_add(interval);
            }
            clock.next_at = (timeline.len() < limit).then_some(due);
        }
        clock.through = end;
    }

    fn run(
        timeline: &mut Vec<i64>,
        clock: &mut Farm,
        current: &mut i64,
        prepared: i64,
        data: &Investigation,
        end: i64,
    ) {
        let mut interval = data.farm.get(current).copied().unwrap_or(0);
        if let Some(at) = clock.rate_at.filter(|&at| at <= end) {
            if at > clock.through {
                accrue(timeline, clock, interval, at, data.reward_limit);
            }
            let next_interval = data.farm.get(&prepared).copied().unwrap_or(0);
            // 保留跨 04:00 时已完成的部分转化。
            if let Some(due) = clock.next_at.filter(|_| interval > 0) {
                let remaining = due.saturating_sub(at).clamp(0, interval);
                clock.next_at = Some(at + (remaining * next_interval + interval - 1) / interval);
            }
            *current = prepared;
            clock.rate_at = None;
            interval = next_interval;
        }
        accrue(timeline, clock, interval, end, data.reward_limit);
    }

    pub(in super::super) fn advance(harvest: &mut Harvest, clock: &mut Farm, data: &Investigation, now: i64) {
        let end = now.min(data.end);
        if clock.through == 0 {
            // 导入档已有的时间线同时包含已完成和待完成的转化。
            clock.next_at = harvest
                .harveness_timeline
                .iter()
                .copied()
                .find(|&at| at > end);
            harvest.harveness_timeline.retain(|&at| at <= end);
            clock.through = end;
        } else {
            harvest.harveness_timeline.retain(|&at| at <= clock.through);
        }
        if end < clock.through {
            return;
        }
        run(
            &mut harvest.harveness_timeline,
            clock,
            &mut harvest.current_rate,
            harvest.prepared_rate,
            data,
            end,
        );
    }

    pub(in super::super) fn prepare(harvest: &mut Harvest, clock: &mut Farm, rate: i64, now: i64) {
        harvest.prepared_rate = rate.min(300);
        clock.rate_at = Some(latest_game_day_start(now) + 86_400);
    }

    pub(in super::super) fn project(harvest: &mut Harvest, clock: &Farm, data: &Investigation) {
        if clock.through == 0 || clock.through >= data.end {
            return;
        }
        let mut forecast = clock.clone();
        let mut rate = harvest.current_rate;
        run(
            &mut harvest.harveness_timeline,
            &mut forecast,
            &mut rate,
            harvest.prepared_rate,
            data,
            data.end,
        );
    }

    pub(in super::super) fn collect(harvest: &mut Harvest, now: i64) -> (i64, i64) {
        let count = harvest.harveness_timeline.len() as i64;
        let additional = std::mem::take(&mut harvest.additional_harvest);
        harvest.harveness_timeline.clear();
        if count > 0 || additional > 0 {
            harvest.last_harveness_ts = now;
        }
        (count, additional)
    }
}
