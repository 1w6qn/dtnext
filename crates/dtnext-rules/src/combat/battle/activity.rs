use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use super::{BattleStartOptions, PENDING_BATTLE};
use crate::ext::ext_set;
use crate::{act17side, act42side, GrantedItem, RuleError};

pub(super) struct Start {
    deep_sea: Option<Value>,
    gunsmith: Option<Value>,
}

impl Start {
    pub(super) fn freeze(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stage: &str,
        options: &BattleStartOptions<'_>,
    ) -> Result<Option<Self>, RuleError> {
        let deep_sea = if act17side::is_stage(stage) {
            let Some(setup) = act17side::battle::freeze(state, package, now, stage, options)?
            else {
                return Ok(None);
            };
            Some(setup)
        } else {
            None
        };
        let gunsmith = if !options.use_practice_ticket && act42side::stage_belongs(stage) {
            Some(act42side::freeze_orders(state, package, now, stage)?)
        } else {
            None
        };
        Ok(Some(Self { deep_sea, gunsmith }))
    }

    pub(super) fn save(self, state: &mut PlayerState) -> Result<(), RuleError> {
        if let Some(setup) = self.deep_sea {
            ext_set(
                state,
                &["battle", PENDING_BATTLE, act17side::battle::PENDING_FIELD],
                setup,
            )?;
        }
        if let Some(orders) = self.gunsmith {
            ext_set(state, &["battle", PENDING_BATTLE, act42side::EXT], orders)?;
        }
        Ok(())
    }
}

pub(super) struct Activities<'a> {
    pub(super) deep_sea: Option<act17side::battle::Setup<'a>>,
    pub(super) gunsmith: Option<act42side::Battle<'a>>,
}

pub(crate) struct GrantedBattle<'a> {
    pub stage: &'a str,
    pub rank: i64,
    pub now: i64,
    pub squad: &'a Value,
    pub stats: &'a Value,
    pub first_rewards: &'a [GrantedItem],
    pub drop_rewards: &'a [GrantedItem],
}

impl<'a> Activities<'a> {
    pub(super) fn from_pending(
        package: &Package,
        stage: &str,
        started_at: i64,
        pending: &'a Value,
    ) -> Self {
        Self {
            deep_sea: act17side::battle::Setup::from_pending(pending),
            gunsmith: act42side::Battle::from_pending(package, stage, started_at, pending),
        }
    }
}
