use super::*;

/// Compare the exact old order sources before and after opening actions,
/// without using the pre-assignment rate or retaining a pre-frame catalog.
pub(super) struct TradeOpening {
    before: BTreeMap<String, Value>,
    holder: i64,
    need: i64,
    start: i64,
    seconds: i64,
}

fn sources(state: &mut PlayerState, start: i64) -> Option<BTreeMap<String, Value>> {
    if rules::accrue::building_clock(state) != Some(start) {
        return None;
    }
    let slots = state.object_keys(&["building", "rooms", "TRADING"])?;
    let mut rows = BTreeMap::new();
    for slot in slots {
        let room = state.get(&["building", "rooms", "TRADING", &slot])?;
        let last = room["lastUpdateTime"].as_i64()?;
        if room["strategy"].as_str() != Some("O_GOLD") || last < start {
            return None;
        }
        let next = &room["next"];
        let id = next["order"].as_i64()?;
        let max = next["maxPoint"].as_i64()?;
        let remaining = next["processPoint"].as_f64()?;
        if remaining <= 0.0 || !remaining.is_finite() || remaining >= max as f64 {
            return None;
        }
        let stock = room["stock"].as_array()?;
        let pending = dtnext_rules_core::ext::ext_get(state, &["building", "pendingTrade", &slot]);
        if pending.as_ref().is_some_and(|o| {
            o["instId"].as_i64() != Some(id) || o["type"].as_str() != Some("O_GOLD")
        }) {
            return None;
        }
        rows.insert(slot, json!([last, id, max, remaining, stock, pending]));
    }
    (!rows.is_empty()).then_some(rows)
}

impl TradeOpening {
    pub(super) fn capture(
        state: &mut PlayerState,
        holder: i64,
        need: i64,
        shift: Shift,
    ) -> Option<Self> {
        if holder <= 0 || need <= 0 || !shift.can_plan() || !shift.visit_at_end {
            return None;
        }
        let seconds = shift.end.checked_sub(shift.start)?;
        if seconds <= 0 {
            return None;
        }
        Some(Self {
            before: sources(state, shift.start)?,
            holder,
            need,
            start: shift.start,
            seconds,
        })
    }

    pub(super) fn excludes(
        &self,
        bound: &rules::trading::LongOrderBound,
        state: &mut PlayerState,
    ) -> bool {
        if bound.holder != self.holder || sources(state, self.start).as_ref() != Some(&self.before)
        {
            return false;
        }
        let mut stations = self.before.keys().filter_map(|id| {
            let final_crew = room_ids(state, id);
            final_crew
                .contains(&self.holder)
                .then_some((id, final_crew))
        });
        let Some((slot, crew)) = stations.next() else {
            return false;
        };
        if stations.next().is_some() {
            return false;
        }
        drop(stations);
        let Some(saved) = state.get_f64(&["building", "rooms", "TRADING", slot, "buff", "speed"])
        else {
            return false;
        };
        let Some(clock) =
            bound.crew_order_clock_for_fixed_current_staff(state, self.start, self.seconds)
        else {
            return false;
        };
        // Every projection from here on either keeps this actual stored
        // rate or uses this final crew; the replaced crew earns no time.
        bound
            .crew_orders_at_most(&clock, state, slot, &crew, &crew, saved)
            .is_some_and(|n| n < self.need)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_time_rate_changes_do_not_replace_the_order_sources() {
        let mut state = PlayerState::from_save_str(
            r#"{"building":{"rooms":{"TRADING":{
            "a":{"strategy":"O_GOLD","lastUpdateTime":12,"stock":[],"buff":{"speed":2.0},
            "next":{"order":40,"maxPoint":8640,"processPoint":300}}
        }}}}"#,
        )
        .unwrap();
        dtnext_rules_core::ext::ext_set_i64(&mut state, &["building", "elapsedThrough"], 12).unwrap();
        let before = sources(&mut state, 12).unwrap();
        state
            .set_f64(
                &["building", "rooms", "TRADING", "a", "buff", "speed"],
                0.25,
            )
            .unwrap();
        assert_eq!(sources(&mut state, 12), Some(before.clone()));
        state
            .set_i64(&["building", "rooms", "TRADING", "a", "next", "order"], 41)
            .unwrap();
        assert_ne!(sources(&mut state, 12), Some(before));
        for remaining in [0.0, 8640.0] {
            state
                .set_f64(
                    &["building", "rooms", "TRADING", "a", "next", "processPoint"],
                    remaining,
                )
                .unwrap();
            assert!(sources(&mut state, 12).is_none());
        }
    }
}
