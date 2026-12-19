use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::{reset::{game_day_key, game_day_start_from_key, game_week_start_day}, social_credit, social_ops, RuleError};

const MINIMUM_BASE_DAYS: i64 = 3;

fn elapsed_template_days(now: i64) -> i64 {
    // Where the current native week already has time for more qualifying
    // collections, let the same daily business path realize that progress.
    game_day_key(now).saturating_sub(game_week_start_day(now))
        .clamp(0, 6).max(MINIMUM_BASE_DAYS)
}

/// Opening time of the authored, disposable full-progress scenario, not a
/// login time and never applied to an existing account.
pub(super) fn scenario_start(now: i64) -> i64 {
    game_day_start_from_key(game_day_key(now).saturating_sub(elapsed_template_days(now)))
}

/// Let the ordinary credit clock advance consecutive elapsed base
/// days. The day marker, pending reward and credit are produced only by
/// ordinary rules; no friends, assist usage, furniture or order is injected.
pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> Result<i64, RuleError> {
    let fail = |reason: &str| RuleError::internal(format!("Template base credit: {reason}"));
    let start = scenario_start(now);
    let Some(registered) = state.get_i64(&["status", "registerTs"]) else {
        return Err(fail("missing initial registration time"));
    };
    if start <= 0 || registered <= 0 || registered > start || start >= now {
        return Err(fail("invalid scenario start"));
    }
    let mut draft = state.fork();
    let Some(rooms) = draft.get(&["building","roomSlots"]) else {
        return Err(fail("missing rooms"));
    };
    let dorms: Vec<_> = rooms.as_object().into_iter().flatten()
        .filter(|(_,room)| room["roomId"]=="DORMITORY").collect();
    if dorms.len()!=4 || dorms.iter().any(|(_,room)| room["state"]!=2
        || room["completeConstructTime"].as_i64().is_none_or(|ts|ts>start)) {
        return Err(fail("four dorms must already be fully built at scenario start"));
    }
    crate::mission::refresh_missions(&mut draft,package,start)?;
    let opening = social_credit::refresh_daily(&mut draft,package,start)?;
    if !opening.initialized || opening.generated {
        return Err(fail("must begin with the ordinary first baseline"));
    }
    let mut settled_credit = 0_i64;
    for offset in 1..=elapsed_template_days(now) {
        let day = game_day_key(start).saturating_add(offset);
        let boundary = game_day_start_from_key(day);
        if boundary > now { return Err(fail("future day")); }
        crate::mission::refresh_missions(&mut draft,package,boundary)?;
        let refresh = social_credit::refresh_daily(&mut draft,package,boundary)?;
        if !refresh.generated || refresh.reward_day!=Some(day-1)
            || refresh.assist_amount!=0 || refresh.comfort_amount<=0 {
            return Err(fail("ordinary daily dorm entitlement not independently verified"));
        }
        let collected = social_ops::receive_social_point(&mut draft,Some(package))?;
        let repeated = social_ops::receive_social_point(&mut draft,Some(package))?;
        if collected.point!=refresh.comfort_amount || repeated.point!=0 {
            return Err(fail("credit receipt did not match its native entitlement"));
        }
        settled_credit = settled_credit.checked_add(collected.point).ok_or_else(|| fail("credit total overflow"))?;
    }
    *state = draft;
    Ok(settled_credit)
}
