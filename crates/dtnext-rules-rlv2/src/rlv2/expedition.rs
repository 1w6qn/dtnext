//! Common expedition route transactions and ordered transition hooks.
use super::{current_theme, runtime::{profile::Topic}};
use dtnext_rules_core::prelude::*;
use policy::ExpeditionRules;

pub(in crate::rlv2) mod policy {
    //! Expedition capabilities, registered once in the runtime topic profiles.
    //! Absence of a capability is explicit: not all themes dispatch or pay at the same event.
    use crate::rlv2::{content::RogueTables, rogue_2_events, rogue_3_story, rogue_5_mechanics};
    use dtnext_rules_core::prelude::*;

    mod rogue_6;
    mod rogue_4;

    const UNSUPPORTED_MESSAGE: &str = "当前主题尚不支持先行一步";

    type Select = fn(&mut PlayerState, &Package, Value, i64, Option<&str>, bool) -> RuleResult<Vec<Value>>;
    type Confirm = fn(&mut PlayerState, &crate::Context<'_>, i64) -> RuleResult;
    type Deferred = fn(&mut PlayerState, &Package, &mut Value) -> RuleResult;
    type Arrive =
        fn(&mut PlayerState, &crate::Context<'_>, &mut Value, &mut Value, i64) -> RuleResult<Vec<Value>>;

    #[derive(Clone, Copy)]
    pub(in crate::rlv2) struct ExpeditionRules {
        select: Option<Select>,
        confirm: Option<Confirm>,
        prepare_deferred: Option<Deferred>,
        arrive: Option<Arrive>,
    }

    impl ExpeditionRules {
        pub(super) fn select(
            self, state: &mut PlayerState, pkg: &Package, current: Value, now: i64,
            choice: Option<&str>, leave: bool,
        ) -> RuleResult<Vec<Value>> {
            let select = self.select.or_bad_request(UNSUPPORTED_MESSAGE)?;
            select(state, pkg, current, now, choice, leave)
        }

        pub(super) fn confirm(self, state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> RuleResult {
            let confirm = self.confirm.or_bad_request(UNSUPPORTED_MESSAGE)?;
            confirm(state, pkg, now)
        }

        pub(super) fn prepare_deferred(self, state: &mut PlayerState, pkg: &Package, current: &mut Value) -> RuleResult {
            if let Some(prepare) = self.prepare_deferred {
                prepare(state, pkg, current)?;
            }
            Ok(())
        }

        pub(super) fn arrive(
            self, state: &mut PlayerState, pkg: &crate::Context<'_>, current: &mut Value,
            player: &mut Value, now: i64,
        ) -> RuleResult<Vec<Value>> {
            match self.arrive {
                Some(arrive) => arrive(state, pkg, current, player, now),
                None => Ok(Vec::new()),
            }
        }
    }

    pub(super) const UNSUPPORTED: ExpeditionRules = ExpeditionRules {
        select: None,
        confirm: None,
        prepare_deferred: None,
        arrive: None,
    };

    pub(in crate::rlv2) const ROGUE_1: ExpeditionRules = UNSUPPORTED;

    pub(in crate::rlv2) const ROGUE_2: ExpeditionRules = ExpeditionRules {
        select: Some(rogue_2_select),
        confirm: Some(rogue_2_events::confirm_return),
        ..UNSUPPORTED
    };

    pub(in crate::rlv2) const ROGUE_3: ExpeditionRules = ExpeditionRules {
        select: Some(rogue_3_select),
        confirm: Some(rogue_3_confirm),
        ..UNSUPPORTED
    };

    pub(in crate::rlv2) const ROGUE_4: ExpeditionRules = ExpeditionRules {
        select: Some(rogue_4::select),
        confirm: Some(rogue_4::confirm),
        prepare_deferred: Some(rogue_4::prepare_deferred_return),
        ..UNSUPPORTED
    };

    pub(in crate::rlv2) const ROGUE_5: ExpeditionRules = ExpeditionRules {
        select: Some(rogue_5_select),
        confirm: Some(acknowledge_paid_return),
        ..UNSUPPORTED
    };

    pub(in crate::rlv2) const ROGUE_6: ExpeditionRules = ExpeditionRules {
        select: Some(rogue_6::select),
        confirm: Some(acknowledge_paid_return),
        arrive: Some(rogue_6::on_new_floor),
        ..UNSUPPORTED
    };

    fn rogue_2_select(
        state: &mut PlayerState, pkg: &Package, current: Value, _now: i64, choice: Option<&str>, leave: bool,
    ) -> RuleResult<Vec<Value>> {
        rogue_2_events::dispatch(state, pkg, current, choice, leave)?;
        Ok(Vec::new())
    }

    fn rogue_3_select(
        state: &mut PlayerState, pkg: &Package, current: Value, _now: i64, choice: Option<&str>, leave: bool,
    ) -> RuleResult<Vec<Value>> {
        let detail = pkg.rogue_detail(rogue_3_story::THEME).or_internal("萨米主题缺失")?;
        rogue_3_story::expedition_choice(state, pkg, &detail, current, choice, leave)?;
        Ok(Vec::new())
    }

    fn rogue_3_confirm(state: &mut PlayerState, pkg: &crate::Context<'_>, _now: i64) -> RuleResult {
        rogue_3_story::confirm_expedition_return(state, pkg)
    }

    fn rogue_5_select(
        state: &mut PlayerState, pkg: &Package, current: Value, _now: i64, choice: Option<&str>, leave: bool,
    ) -> RuleResult<Vec<Value>> {
        rogue_5_mechanics::expedition_choice(state, pkg, current, choice, leave)?;
        Ok(Vec::new())
    }

    /// Effects have already been paid; the confirm route only closes the receipt.
    fn acknowledge_paid_return(state: &mut PlayerState, _pkg: &crate::Context<'_>, _now: i64) -> RuleResult {
        if state
            .get(&["rlv2", "current", "troop", "hasExpeditionReturn"])
            .and_then(|v| v.as_bool())
            == Some(true)
        {
            state.set_value(
                &["rlv2", "current", "troop", "expeditionReturn"],
                Value::Null,
            )?;
            state.set_value(
                &["rlv2", "current", "troop", "hasExpeditionReturn"],
                json!(false),
            )?;
        }
        Ok(())
    }
}

fn rules(theme: Option<&str>) -> ExpeditionRules {
    theme.and_then(Topic::parse)
        .map_or(policy::UNSUPPORTED, |topic| topic.profile().expedition)
}

pub fn expedition_choice(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult<Vec<Value>> {
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).apply(|candidate, pkg, now| {
        let current = candidate.get(&["rlv2", "current"]).or_bad_request("当前没有进行中的探索")?;
        rules(current["game"]["theme"].as_str()).select(candidate, pkg, current, now, choice, leave)
    })
}

pub fn confirm_expedition_return(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult {
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).apply(|candidate, pkg, now| {
        let theme = current_theme(candidate);
        rules(theme.as_deref()).confirm(candidate, pkg, now)
    })
}

/// Called by the floor transition after its pre-arrival effects.
pub(in crate::rlv2) fn prepare_deferred_return(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> RuleResult {
    rules(current["game"]["theme"].as_str()).prepare_deferred(state, pkg, current)
}

/// Called within the existing arrival transaction; do not start a second draft.
pub(in crate::rlv2) fn on_new_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
) -> RuleResult<Vec<Value>> {
    rules(current["game"]["theme"].as_str()).arrive(state, pkg, current, player, now)
}
