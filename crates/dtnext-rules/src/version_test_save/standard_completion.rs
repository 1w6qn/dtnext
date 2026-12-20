use dtnext_data::Package;
use dtnext_state::PlayerState;

use dtnext_rules_core::{
    mission::{
        MISSION_STATE_ACTIVE, RewardPeriod, load_group, mission_index, period_rewards_for_group,
        progress_full,
    },
    reset::{game_day_key, game_day_start_from_key},
};
use serde_json::Value;

use crate::{RuleError, activities::missions, mission, open_server::v3};

/// Initialize ordinary eligibility and reconcile only progress proven by the
/// freshly generated template. Run after roster, stages, and base are seeded.
/// Reward receipts are created only by the ordinary grant paths, with their items.
pub(super) fn seed(
    state: &mut PlayerState,
    package: &Package,
    shop: Option<&crate::ShopTables>,
    now: i64,
) -> Result<(), RuleError> {
    let mut draft = state.fork();

    settle_welcome_check_in(&mut draft, package, now)?;
    let settled_credit = super::base_entitlements::seed(&mut draft, package, now)?;
    // Use the same server day, registration cohort, and availability windows
    // as first login. In particular, daily refresh can open today's check-in,
    // and the monthly path only claims elapsed, registered days.
    settle_ordinary_check_in(&mut draft, package, now)?;
    crate::checkin::refresh_daily(&mut draft, package, now)?;
    crate::open_server::refresh_daily(&mut draft, package, now)?;
    crate::open_server::v3::refresh_daily(&mut draft, package, now)?;

    // Native campaign ladders award eligibility (not rewardStatus) from
    // existing best annihilation counts. Ordinary daily/weekly task rows
    // and their actual refresh anchor must be initialized by their owner.
    crate::campaign::refresh(&mut draft, package, now)?;
    crate::mission::refresh_missions(&mut draft, package, now)?;
    crate::equipment_mission::seed_owned_missions(&mut draft, package)?;

    // Side-story permanent mission data and the mainline support track
    // are not covered by the generic mission reconciler.
    crate::mainss::refresh(&mut draft, package, now)?;
    // Permanent side-story archives open via mainss, not the ordinary retro
    // unlock path. Run restoration only after both sources of access are materialized.
    crate::retro::claim_earned_retro_trails(&mut draft, package, now)?;
    crate::mainline_bp::refresh(&mut draft, package, now)?;
    crate::mainline_clue::settle_authored_template(&mut draft, package, now)?;

    // These normal rules read real event windows, entry eligibility, and
    // saved stage facts. They do not convert battle counters into receipts.
    missions::refresh_act9d0_missions(&mut draft, package, now)?;
    missions::refresh_default_activity_missions(&mut draft, package, now)?;
    missions::refresh_firework_missions(&mut draft, package, now)?;
    missions::refresh_act46side_missions(&mut draft, package, now)?;

    settle_standard_missions(&mut draft, package, now, false, 0)?;
    run_needed_public_recruitments(&mut draft, package, now)?;
    settle_standard_missions(&mut draft, package, now, true, settled_credit)?;
    if let Some(shop) = shop {
        super::shop_operator_completion::seed(&mut draft, package, shop, now)?;
        settle_level_gifts(&mut draft, package, shop, now)?;
        settle_welcome_voucher_exchange(&mut draft, package, shop, now)?;
        settle_standard_missions(&mut draft, package, now, true, settled_credit)?;
    }
    settle_welcome_milestones(&mut draft, package, now)?;
    settle_open_activity_missions(&mut draft, package, now)?;

    *state = draft;
    Ok(())
}

// Settle existing level-ladder offers through the ordinary local transaction.
// Keep the normal item grants and limits; no payment-provider receipt exists.
fn settle_level_gifts(
    state: &mut PlayerState,
    package: &Package,
    shop: &crate::ShopTables,
    now: i64,
) -> Result<(), RuleError> {
    use crate::{PlayerEdit, ShopInputs, ShopListKind, ShopPurchase, purchase_shop_good};

    let bound = shop.table(ShopListKind::Gp)["levelGP"].as_array().map_or(0, Vec::len);
    for _ in 0..bound {
        let list = shop.gp_list(Some(package), state, now);
        let Some(id) = list["levelGP"].as_array().into_iter().flatten()
            .filter_map(|row| row["goodId"].as_str())
            .find(|id| crate::shop_buy::gp_good_can_buy_without_payment(shop, id))
        else {
            break;
        };
        purchase_shop_good(
            PlayerEdit::new(state),
            ShopInputs {
                package: Some(package), shop, gacha: None, voucher: None,
                free_cash: false, gacha_skin_seed: None,
            },
            now,
            &ShopPurchase::Gp { good_id: id.to_owned() },
        )?;
    }
    Ok(())
}

// The authored registration date selects the normal welcome cohort.
// Do not change cohorts or borrow future dates to fill a short window.
fn settle_welcome_check_in(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let mut probe = state.fork();
    v3::refresh_daily(&mut probe, package, now)?;
    let Some(data) = v3::available_data(&mut probe, package, now) else {
        return Ok(());
    };
    let Some(group) = probe.get(&["openServerV3", "checkIn", "groupId"]) else {
        return Ok(());
    };
    let size = group
        .as_str()
        .and_then(|id| v3::lookup(data, "CheckInData", id))
        .and_then(|row| row.list("CheckInItemList"))
        .map_or(0, |items| items.len());
    if size == 0 {
        return Ok(());
    }
    if size > 64 {
        return Err(RuleError::internal(
            "Welcome template schedule exceeds the replay bound",
        ));
    }
    // The generator has already chosen the registration date and cohort.
    // Prior days are sign-in opportunities, never registration rewrites.
    let Some(registered) = state
        .get_i64(&["status", "registerTs"])
        .filter(|&time| time > 0 && time <= now)
    else {
        return Ok(());
    };
    let day = game_day_key(now);
    let first = day
        .saturating_sub(size as i64 - 1)
        .max(game_day_key(registered));
    let unlock_start = package
        .record("stage_table", "StageValidInfo", v3::UNLOCK_STAGE)
        .and_then(|row| row.i64("StartTs"))
        .unwrap_or(0);
    for key in first..=day {
        let time = if key == day {
            now
        } else {
            game_day_start_from_key(key)
                .max(unlock_start)
                .max(registered)
        };
        // If a required stage only opens in a later day, skip that whole day.
        if time > now
            || game_day_key(time) != key
            || v3::available_data(state, package, time).is_none()
        {
            continue;
        }
        v3::refresh_daily(state, package, time)?;
        let Some(history) = state.get(&["openServerV3", "checkIn", "history"]) else {
            continue;
        };
        if let Some((index, _)) = history.as_array().and_then(|rows| {
            rows.iter()
                .enumerate()
                .find(|(_, slot)| slot.as_i64() == Some(1))
        }) {
            v3::check_in_reward(state, package, time, index as i64)?;
        }
    }
    Ok(())
}

fn settle_standard_missions(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    initialize_counters: bool,
    settled_credit: i64,
) -> Result<(), RuleError> {
    const BUCKETS: &[&str] = &[
        "GUIDE", "GUIDE_V3", "MAIN", "SUB", "DAILY", "WEEKLY", "RETRO",
    ];
    let index = mission_index(package);
    // An ordinary chained MAIN group may reveal only one more row per
    // pass. e79 already has 94 such rows, so derive a convergence bound
    // from the complete mission catalogue, with allowance for V3 rows.
    let passes = package
        .keys(dtnext_rules_core::mission::MISSION_TABLE, "Missions")
        .map_or(64, |keys| keys.len().saturating_add(64))
        .min(4096);
    for _ in 0..passes {
        let mut changed = false;
        let mut groups = std::collections::BTreeSet::new();
        for &bucket in BUCKETS {
            let Some(mut ids) = state.object_keys(&["mission", "missions", bucket]) else {
                continue;
            };
            ids.sort_unstable();
            for id in ids {
                let scope = ["mission", "missions", bucket, &id];
                let meta = index.definition(&id).filter(|meta| meta.ty == bucket);
                if let Some(meta) = &meta {
                    if !meta.mission_group.is_empty() {
                        groups.insert(meta.mission_group.clone());
                    }
                }
                if initialize_counters {
                    if let Some(meta) = meta
                        .as_ref()
                        .filter(|meta| counter_window_open(package, meta, now))
                    {
                        seed_private_counter(state, package, meta, now, settled_credit)?;
                    }
                }
                let ready = state.get_i64(&[scope[0], scope[1], scope[2], scope[3], "state"])
                    == Some(MISSION_STATE_ACTIVE)
                    && if bucket == "GUIDE_V3" {
                        state.get(&scope).and_then(|node| {
                            node.pointer("/progress/0/value").and_then(Value::as_i64)
                        }) == Some(1)
                    } else {
                        meta.as_ref().is_some_and(|meta| progress_full(state, meta))
                    };
                if ready {
                    let mut grant = state.fork();
                    if mission::confirm_mission(&mut grant, package, now, &id)?.changed {
                        *state = grant;
                        changed = true;
                    }
                }
            }
        }
        for group in groups {
            if !load_group(package, &group).is_some_and(|def| def.is_open(now)) {
                continue;
            }
            let mut grant = state.fork();
            if mission::confirm_mission_group(&mut grant, package, now, &group)?.changed {
                *state = grant;
                changed = true;
            }
        }
        if !changed {
            for weekly in [false, true] {
                let period = RewardPeriod::current(package, now, weekly);
                for (_, tier) in period_rewards_for_group(package, weekly, &period.group, now) {
                    let claimed = [
                        "mission",
                        "missionRewards",
                        "rewards",
                        period.bucket,
                        &tier.id,
                    ];
                    if state.get_i64(&claimed).unwrap_or(0) != 0 {
                        continue;
                    }
                    if state.get_i64(&period.balance()).unwrap_or(0) < tier.cost {
                        break;
                    }
                    mission::exchange_mission_rewards(state, package, now, &tier.id)?;
                }
            }
            return Ok(());
        }
        mission::refresh_missions(state, package, now)?;
    }
    Err(RuleError::internal(
        "Template mission claim chain exceeds the convergence bound",
    ))
}

fn settle_welcome_milestones(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(data) = v3::available_data(state, package, now) else {
        return Ok(());
    };
    let group = state.get(&["openServerV3", "mission", "milestone", "groupId"]);
    let Some(items) = group
        .as_ref()
        .and_then(Value::as_str)
        .and_then(|id| v3::lookup(data, "MilestoneGroupData", id))
        .and_then(|row| row.list("ItemList"))
    else {
        return Ok(());
    };
    let levels: Vec<_> = items.records().filter_map(|row| row.i64("Level")).collect();
    v3::milestone_reward(state, package, now, &levels)?;
    Ok(())
}

fn settle_open_activity_missions(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    use dtnext_rules_core::mission::{ActivityClaim, activity_definitions};

    let mut editions: std::collections::BTreeSet<&str> =
        crate::act9d0::active_ids(package, now, true).collect();
    if let Some(id) = crate::act38side::edition_at(package, now, true) {
        editions.insert(id);
    }
    if let Some(id) = crate::act46side::edition_at(package, now, true) {
        editions.insert(id);
    }
    if crate::default_activity::rewarding(package, now) {
        editions.insert(crate::default_activity::ID);
    }
    if crate::mainline_bp::active(package, now) {
        editions.insert(crate::mainline_bp::ID);
    }

    for edition in editions {
        let definitions: Vec<_> = activity_definitions(package, edition, false).collect();
        for _ in 0..=definitions.len() {
            let mut changed = false;
            for meta in &definitions {
                seed_private_counter(state, package, meta, now, 0)?;
                if state.get_i64(&["mission", "missions", &meta.ty, &meta.id, "state"])
                    != Some(MISSION_STATE_ACTIVE)
                    || !progress_full(state, meta)
                {
                    continue;
                }
                let mut grant = state.fork();
                if mission::confirm_activity_missions(
                    &mut grant,
                    package,
                    now,
                    edition,
                    ActivityClaim::Single(&meta.id),
                )?
                .changed
                {
                    *state = grant;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }
    Ok(())
}

fn run_needed_public_recruitments(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    use dtnext_rules_core::{
        mission::{MissionTarget, conditions_met, first_progress, target_of},
        tables::{GACHA_CLASS, GACHA_TABLE},
    };

    fn remaining(state: &mut PlayerState, package: &Package, now: i64) -> i64 {
        let index = mission_index(package);
        ["GUIDE", "MAIN", "SUB", "DAILY", "WEEKLY"]
            .into_iter()
            .flat_map(|bucket| {
                state
                    .object_keys(&["mission", "missions", bucket])
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .iter()
            .filter_map(|id| index.definition(id))
            .filter(|meta| {
                matches!(meta.template.as_str(), "NormalGacha" | "BoostNormalGacha")
                    && meta.param.first().is_some_and(|kind| kind == "0")
            })
            .filter_map(|meta| {
                (state.get_i64(&["mission", "missions", &meta.ty, &meta.id, "state"])
                    == Some(MISSION_STATE_ACTIVE)
                    && (meta.count_end_ts <= 0 || now <= meta.count_end_ts)
                    && conditions_met(state, package, &meta))
                .then(|| {
                    let (target, value) =
                        first_progress(state, &meta).unwrap_or((target_of(&meta), 0));
                    MissionTarget::new(&meta, target)
                        .required()
                        .saturating_sub(value.max(0))
                })
            })
            .max()
            .unwrap_or(0)
    }

    const MAX_REQUESTS: i64 = 64;
    const TEMPLATE_SEED: u64 = 0x4454_4E45_5854_0001;
    crate::sync_normal_gacha(state, Some(package), now, TEMPLATE_SEED)?;
    if remaining(state, package, now) <= 0 {
        return Ok(());
    }
    let Some(pool) = package
        .root_record(GACHA_TABLE, GACHA_CLASS)
        .and_then(|root| root.table("RecruitPool"))
    else {
        return Ok(());
    };
    let max_minutes = pool
        .table("RecruitConstants")
        .and_then(|constants| constants.i64("MaxRecruitTime"))
        .unwrap_or(0);
    let Some(duration) = pool.list("RecruitTimeTable").and_then(|times| {
        times
            .records()
            .filter_map(|row| row.i64("TimeLength"))
            .filter(|&minutes| (60..=max_minutes).contains(&minutes))
            .min()
            .and_then(|minutes| minutes.checked_mul(60))
    }) else {
        return Ok(());
    };

    let mut count = 0_i64;

    let Some(slot) = state
        .object_keys(&["recruit", "normal", "slots"])
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| id.parse::<i64>().ok())
        .filter(|id| {
            state.get_i64(&["recruit", "normal", "slots", &id.to_string(), "state"]) == Some(1)
        })
        .min()
    else {
        return Ok(());
    };

    while count < MAX_REQUESTS {
        let deficit = remaining(state, package, now);
        if deficit <= 0 {
            break;
        }
        let batch = deficit.min(MAX_REQUESTS - count);
        for _ in 0..batch {
            let mut recruit = state.fork();
            let nonce = TEMPLATE_SEED.wrapping_add((count as u64 + 1) << 1);
            crate::normal_gacha(&mut recruit, package, now, slot, &[], duration, nonce, None)?;
            crate::boost_normal_gacha(&mut recruit, Some(package), now, slot)?;
            crate::finish_normal_gacha(
                &mut recruit,
                package,
                now,
                slot,
                nonce.rotate_left(11),
                None,
            )?;
            *state = recruit;
            count += 1;
        }
        settle_standard_missions(state, package, now, false, 0)?;
    }
    Ok(())
}

fn counter_window_open(
    package: &Package,
    meta: &dtnext_rules_core::mission::MissionDef,
    now: i64,
) -> bool {
    use dtnext_rules_core::mission::daily_mission_group;
    let group = &meta.mission_group;
    match meta.ty.as_str() {
        "DAILY" => {
            !group.is_empty()
                && group == &daily_mission_group(package, now)
                && load_group(package, group).is_some_and(|row| row.is_open(now))
        }
        "WEEKLY" | "GUIDE" | "MAIN" | "SUB" | "RETRO" => {
            group.is_empty() || load_group(package, group).is_some_and(|row| row.is_open(now))
        }
        // Activity windows are resolved by the edition-specific caller.
        _ => false,
    }
}

fn seed_private_counter(
    state: &mut PlayerState,
    package: &Package,
    meta: &dtnext_rules_core::mission::MissionDef,
    now: i64,
    settled_credit: i64,
) -> Result<(), RuleError> {
    use dtnext_rules_core::mission::{MissionTarget, conditions_met, set_node, target_of};

    // These local, single-number counters retain their saved value on the
    // native refresh path. Do not infer a companion purchase, reward, replay,
    // assist visit, troop load-out, or other record from the presence of a task.
    let branch = meta.param.first().map(String::as_str).unwrap_or("");
    let periodic = matches!(meta.ty.as_str(), "DAILY" | "WEEKLY");
    let campaign_kills =
        if meta.ty == "SUB" && meta.template == "BattleWithEnemyKill" && branch == "0" {
            meta.param.get(1).and_then(|ids| {
                ids.split('^')
                    .filter_map(|id| template_campaign_kills(state, package, now, id))
                    .max()
            })
        } else {
            None
        };
    let local_counter = match (meta.template.as_str(), branch) {
        // Native CompleteMainStage accepts an exact ordinary stage ID,
        // including tutorials; CompleteStage branch 0 accepts a listed ID.
        // A canonical passing rank proves one clear, not replay, practice
        // participation, or repeated completions.
        ("CompleteMainStage", "1") if meta.ty == "MAIN" && target_of(meta) == 1 => meta
            .param
            .get(1)
            .is_some_and(|id| template_has_stage_pass(state, package, id)),
        ("CompleteStage", "0")
            if matches!(meta.ty.as_str(), "GUIDE" | "MAIN" | "SUB") && target_of(meta) == 1 =>
        {
            meta.param.get(1).is_some_and(|ids| {
                ids.split('^')
                    .any(|id| template_has_stage_pass(state, package, id))
            })
        }
        // Their native periodic claim consults the ordinary mission vector,
        // not a battle record, a friend row, or a purchase receipt. This is
        // not also a seed for any of those separate domains.
        ("CompleteStageAnyType" | "EnemyKillInAnyStage" | "StageWithAssistChar", _) => periodic,
        ("StageWithEnemyKill", _) => periodic && meta.param.len() == 2,
        ("BattleWithEnemyKill", "0") => campaign_kills.is_some(),
        // This permanent task observes actual scenario income, not the
        // template's starting credit wallet or another cycle's counters.
        ("ReceiveSocialPoint", "0") if meta.ty == "SUB" => {
            settled_credit > 0 && settled_credit >= target_of(meta)
        }
        ("VisitBuilding", "0")
        | ("BuyShopItem", "0" | "1" | "3")
        | ("ReceiveSocialPoint", "0" | "1") => periodic,
        ("ManufactureItem", "0" | "2") | ("DeliveryOrder" | "WorkshopSynthesis", "0") => meta
            .param
            .get(2)
            .is_some_and(|item| !item.trim().is_empty()),
        ("ManufactureItem" | "DeliveryOrder", "1")
        | (
            "RecoverCharBaseAp"
            | "GainIntimacy"
            | "ChangeSquadName"
            | "EditBusinessCard"
            | "SetBuildingAssist"
            | "BoostPotential"
            | "UpgradeSkill"
            | "UpgradeSpecialization"
            | "UpgradeChar"
            | "EvolveChar",
            "0",
        )
        | ("AccelerateOrder" | "WorkshopExBonus" | "CostAp", _) => true,
        _ => false,
    };
    if !local_counter
        || (meta.count_end_ts > 0 && now > meta.count_end_ts)
        || !conditions_met(state, package, meta)
    {
        return Ok(());
    }
    if state.get_i64(&["mission", "missions", &meta.ty, &meta.id, "state"])
        != Some(MISSION_STATE_ACTIVE)
    {
        return Ok(());
    }
    let Some(progress) = state.get(&["mission", "missions", &meta.ty, &meta.id, "progress"]) else {
        return Ok(());
    };
    let Some([row]) = progress.as_array().map(Vec::as_slice) else {
        return Ok(());
    };
    let Some(target) = row.get("target").and_then(Value::as_i64) else {
        return Ok(());
    };
    if target <= 0 || target != target_of(meta) {
        return Ok(());
    }
    let required = MissionTarget::new(meta, target).required();
    let initialized = campaign_kills.unwrap_or(required).min(required);
    if row
        .get("value")
        .and_then(Value::as_i64)
        .is_some_and(|value| value >= 0 && value < initialized)
    {
        set_node(state, meta, MISSION_STATE_ACTIVE, target, initialized)?;
    }
    Ok(())
}

fn settle_welcome_voucher_exchange(
    state: &mut PlayerState,
    package: &Package,
    shop: &crate::ShopTables,
    now: i64,
) -> Result<(), RuleError> {
    use crate::{PlayerEdit, ShopInputs, ShopListKind, ShopPurchase, purchase_shop_good};
    use dtnext_rules_core::item::item_type_name;

    let Some(data) = v3::available_data(state, package, now) else {
        return Ok(());
    };
    let pending: Vec<_> = state
        .object_keys(&["mission", "missions", "GUIDE_V3"])
        .unwrap_or_default()
        .into_iter()
        .filter(|id| {
            v3::lookup(data, "MissionData", id).is_some_and(|row| {
                row.i64("JumpType") == Some(4) && row.str("JumpPlace") == Some("LQCSHOP")
            }) && state.get_i64(&["mission", "missions", "GUIDE_V3", id, "state"])
                == Some(MISSION_STATE_ACTIVE)
                && state
                    .get(&["mission", "missions", "GUIDE_V3", id])
                    .and_then(|node| node.pointer("/progress/0/value").and_then(Value::as_i64))
                    == Some(0)
        })
        .collect();
    if pending.is_empty() {
        return Ok(());
    }

    // No cash, packs, characters, skins, special contract goods, or unlock
    // purchases. Select a cheap genuine flat voucher good from the same release.
    for kind in [
        ShopListKind::Extra,
        ShopListKind::High,
        ShopListKind::Low,
        ShopListKind::Classic,
    ] {
        let listing = shop.list_body(kind, Some(package), state, now, None);
        let mut eligible: Vec<_> = listing["goodList"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                let price = row["price"].as_i64().filter(|price| *price > 0)?;
                let id = row["goodId"].as_str().filter(|id| !id.is_empty())?;
                let item = row["item"]["id"].as_str()?;
                let ty = row["item"]["type"].as_str()?;
                (matches!(ty, "MATERIAL" | "CARD_EXP")
                    && item_type_name(package, item).as_deref() == Some(ty)
                    && row["item"]["count"].as_i64().is_some_and(|qty| qty > 0)
                    && row["progressGoodId"].as_str().is_none_or(str::is_empty)
                    && row["availCount"].as_i64() != Some(0)
                    && crate::shop::good_window_open(row, now))
                .then_some((price, id))
            })
            .collect();
        eligible.sort_unstable();
        for (_, id) in eligible.into_iter().take(8) {
            let mut purchase = state.fork();
            let inputs = ShopInputs {
                package: Some(package),
                shop,
                gacha: None,
                voucher: None,
                free_cash: false,
                gacha_skin_seed: None,
            };
            let request = ShopPurchase::Store {
                kind,
                good_id: id.to_owned(),
                count: 1,
            };
            match purchase_shop_good(PlayerEdit::new(&mut purchase), inputs, now, &request) {
                Ok(_) => {
                    mission::refresh_missions(&mut purchase, package, now)?;
                    if pending.iter().any(|id| {
                        purchase
                            .get(&["mission", "missions", "GUIDE_V3", id])
                            .and_then(|node| {
                                node.pointer("/progress/0/value").and_then(Value::as_i64)
                            })
                            == Some(1)
                    }) {
                        *state = purchase;
                        return Ok(());
                    }
                }
                Err(RuleError::BadRequest(_)) => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

fn template_has_stage_pass(state: &mut PlayerState, package: &Package, id: &str) -> bool {
    use dtnext_rules_core::stage::{FAIL_STATE, STAGE_TABLE, STAGES_CONTAINER};
    package
        .record(STAGE_TABLE, STAGES_CONTAINER, id)
        .is_some_and(|stage| stage.str("StageId") == Some(id))
        && state
            .get_i64(&["dungeon", "stages", id, "state"])
            .unwrap_or(0)
            > FAIL_STATE
}

fn settle_ordinary_check_in(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    use crate::checkin::{
        OPEN_SERVER_ROOT_CLASS, OPEN_SERVER_TABLE, check_in, long_term_check_in_reward,
    };

    let Some(registered) = state
        .get_i64(&["status", "registerTs"])
        .filter(|&time| time > 0 && time <= now)
    else {
        return Ok(());
    };
    // Monthly-card rewards are paid entitlements, outside this template.
    if state
        .get_i64(&["status", "monthlySubscriptionStartTime"])
        .unwrap_or(0)
        > 0
        || state
            .get_i64(&["status", "monthlySubscriptionEndTime"])
            .unwrap_or(0)
            > 0
    {
        return Ok(());
    }
    // The current calendar is only one month. History available in this
    // package can contribute to the lifetime count via the same normal reward
    // transaction; an old registration date alone is not proof of past claims.
    for time in ordinary_calendar_dates(package, registered, now)? {
        check_in(state, package, time)?;
    }

    let groups = package
        .root_record(OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS)
        .and_then(|root| root.table("LongTermCheckInData"))
        .and_then(|data| data.list("GroupList"));
    if let Some(groups) = groups {
        for id in groups.records().filter_map(|row| row.str("GroupId")) {
            long_term_check_in_reward(state, package, now, id)?;
        }
    }
    Ok(())
}

/// The fictional full-template doctorate began on 2019-05-01 in UTC+8.
/// This is its real in-world registration date, not a UI override or the
/// construction scenario clock. It must not be applied to ordinary saves.
pub(super) fn registration_start(base_ready_at: i64) -> i64 {
    const FULL_TEMPLATE_REGISTRATION: i64 = 1_556_640_000;
    FULL_TEMPLATE_REGISTRATION.min(base_ready_at)
}

fn ordinary_calendar_dates(package: &Package, registered: i64, now: i64) -> Result<Vec<i64>, RuleError> {
    use crate::checkin::{CHECKIN_GROUPS, CHECKIN_TABLE};
    use std::collections::BTreeMap;

    let mut dates = BTreeMap::<i64, i64>::new();
    let today = game_day_key(now);
    for id in package.keys(CHECKIN_TABLE, CHECKIN_GROUPS).into_iter().flatten() {
        let Some(row) = package.record(CHECKIN_TABLE, CHECKIN_GROUPS, &id) else { continue };
        let (Some(start), Some(end), Some(items)) =
            (row.i64("SignStartTime"), row.i64("SignEndTime"), row.list("Items"))
        else { continue };
        let first = start.max(registered);
        let last = end.min(now);
        if start <= 0 || first > last || items.is_empty() {
            continue;
        }
        let first_day = game_day_key(first);
        let last_day = game_day_key(last);
        if last_day.saturating_sub(first_day) > 31 || items.len() > 31 {
            return Err(RuleError::internal("Invalid monthly check-in template window"));
        }
        for day in (first_day..=last_day).take(items.len()) {
            let time = if day == today && now <= end {
                now
            } else {
                game_day_start_from_key(day).max(first)
            };
            if time <= last {
                dates.entry(day).and_modify(|prior| *prior = (*prior).max(time)).or_insert(time);
            }
        }
    }
    Ok(dates.into_values().collect())
}

fn template_campaign_kills(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
) -> Option<i64> {
    // Reuse the already authored standard personal best, not a battle
    // completion count, weekly contribution or reward receipt.
    crate::campaign::validate_campaign_stage(state, package, now, stage).ok()?;
    let max = crate::campaign::campaign_max_kills(package, stage).ok()?;
    state
        .get_i64(&["campaignsV2", "instances", stage, "maxKills"])
        .filter(|&kills| kills > 0 && kills <= max)
}

#[cfg(test)]
mod full_attendance_tests {
    use super::*;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE with the real CN 2.8.01 e79 data"]
    fn old_template_native_attendance_keeps_calendar_and_total_separate() -> Result<(), RuleError> {
        let path = std::env::var_os("DTNEXT_REGRESSION_PACKAGE").expect("real e79 package");
        let package = Package::open(path)?;
        let now = 1_797_650_000;
        let registered = registration_start(super::super::base_entitlements::scenario_start(now));
        assert_eq!(registered, 1_556_640_000);
        let dates = ordinary_calendar_dates(&package, registered, now)?;
        assert!(dates.iter().all(|&date| (registered..=now).contains(&date)));
        assert!(dates.windows(2).all(|days| game_day_key(days[0]) < game_day_key(days[1])));
        let mut full = PlayerState::default_minimal();
        full.set_value(&["status", "registerTs"], Value::from(registered))?;
        full.set_value(&["status", "level"], Value::from(120))?;
        let mut stage = full.dungeon_stage_entry_with_defaults(v3::UNLOCK_STAGE);
        stage.set(dtnext_state::DungeonStageField::State, 3);
        full.put_dungeon_stage_entry(stage)?;
        settle_welcome_check_in(&mut full, &package, now)?;
        assert_eq!(full.get(&["openServerV3", "checkIn", "groupId"]), Some(Value::from("new_login_g_1")));
        let welcome = full.get(&["openServerV3", "checkIn", "history"]).expect("old welcome schedule");
        let welcome = welcome.as_array().expect("old welcome slots");
        assert!(!welcome.is_empty() && welcome.iter().all(|day| day.as_i64() == Some(0)), "{welcome:?}");
        settle_ordinary_check_in(&mut full, &package, now)?;
        let month = full.get(&["checkIn", "checkInHistory"]).expect("current calendar");
        let month_days = month.as_array().unwrap().len();
        let lifetime = full.get_i64(&["checkIn", "showCount"]).expect("actual cumulative sign-ins");
        assert_eq!(month_days, 19);
        assert_eq!(lifetime as usize, dates.len());
        assert!(lifetime >= month_days as i64);
        assert!(!crate::checkin::check_in(&mut full, &package, now)?.changed);
        let earned = full.get(&["checkIn", "longTermRecvRecord"]);
        let earned = earned.as_ref().and_then(Value::as_object).map_or(0, |obj| obj.len());
        let mut newborn = crate::save_template(crate::SaveTemplate::NewPlayer, Some(&package), now)?;
        crate::onboarding::initialize(&mut newborn, &package, now)?;
        assert_eq!(newborn.get_i64(&["status", "registerTs"]), Some(now));
        assert_eq!(newborn.get_i64(&["checkIn", "showCount"]).unwrap_or(0), 0);
        println!("month={month_days} lifetime={lifetime} lifetime reward groups={earned}, old welcome slots={}", welcome.len());
        Ok(())
    }
}
