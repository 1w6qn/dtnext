//! 集成战略与奖励、勋章和任务的同步结算。
pub use dtnext_rules_rlv2::rlv2::*;

use dtnext_data::Package;
use dtnext_rules_rlv2::{Context, Services};
use crate::{medal_progress, mission_progress, special_operator};

pub fn context(package: &Package) -> Context<'_> {
    Context { package, services: &SERVICES }
}

static SERVICES: Services = Services {
    grant: crate::grant::grant_rewards_with_chars,
    spend_diamonds: |state, pkg, now, cost| {
        dtnext_rules_core::item::Resource::Wallet(dtnext_state::WalletCurrency::AndroidDiamond)
            .debit(state, Some((pkg, now)), "至纯源石", cost)
    },
    collection_editions: dtnext_rules_core::mission::collection::active_rlv2_editions,
    advance_collection: |state, pkg, now, activity, template, delta, accept| {
        dtnext_rules_core::mission::collection::advance_in_activity(state, pkg, now, activity, template, delta, accept)
    },
    weather_clear: medal_progress::record_rlv2_weather_clear,
    medals: |state, pkg, now, run| {
        medal_progress::settle_rlv2_action_medals(state, pkg, now, run.theme, run.mode, run.record)?;
        match run.theme {
            "rogue_2" => medal_progress::settle_rl02_medals(state, pkg, now),
            "rogue_4" if matches!(run.mode, "NORMAL" | "MONTH_TEAM") => {
                medal_progress::settle_rl04_medals(state, pkg, now, run.record)
            }
            "rogue_6" if run.success => medal_progress::settle_rl06_ending_medals(state, pkg, now),
            _ => Ok(()),
        }
    },
    progress: |state, pkg, now, run| {
        mission_progress::sync_special_training(state, pkg)?;
        let info = if owned_at_start(state, run.theme) {
            special_operator::settle_exp(state, pkg, now, run.theme, run.mode, run.score)?
        } else {
            Vec::new()
        };
        mission_progress::on_rlv2_settled(state, pkg, now, run.theme)?;
        Ok(info)
    },
};
