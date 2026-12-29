use dtnext_rules_core::prelude::*;

use super::{Grant, GrantOrigin, RunRewards};
use crate::rlv2::{
    add_active_tool, collection, count_exploration_item,
    economy::locked_chest_quote,
    gain_exploration_relic, gain_recruit_ticket, monthly,
    recruit::{self, TicketEffect},
    rogue_2_combat, rogue_2_modes,
    roguelike_item_type,
};

fn record_collection(
    state: &mut PlayerState,
    branch: &str,
    list: &str,
    id: &str,
) -> RuleResult<usize> {
    crate::rlv2::settle::note_discovery(state, branch, id)?;
    let path = ["rlv2", "run", list];
    let mut ids = crate::ext::ext_get(state, &path)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    ids.push(json!(id));
    let len = ids.len();
    crate::ext::ext_set(state, &path, Value::Array(ids))?;
    Ok(len)
}

impl Grant<'_, '_> {
    pub(super) fn open_chest(&mut self, actual: Option<&str>) -> RuleResult {
        // 缺少 _actual_id 时秘匣留在背包。
        let Some(relic_id) = actual else {
            return Ok(());
        };
        let RunRewards {
            pkg,
            theme,
            detail,
            now,
            ..
        } = self.run;
        let quote = locked_chest_quote(detail, theme)?;
        quote.pay_parts(self.player, self.current)?;
        let count = quote
            .costs
            .values()
            .copied()
            .next()
            .expect("chest quote contains one key cost");
        if theme == "rogue_2" {
            monthly::note_item_use(self.state, pkg, &self.current["game"], "KEY_POINT", count)?;
        }
        rogue_2_modes::progress(
            pkg,
            self.current,
            self.player,
            "ITEM_COST",
            "KEY_POINT",
            count,
        );
        if theme == "rogue_2" && roguelike_item_type(detail, relic_id) == Some("RELIC") {
            self.secondary(relic_id, 1)?;
        } else {
            gain_exploration_relic(self.state, pkg, self.current, theme, relic_id, now)?;
        }
        Ok(())
    }

    pub(super) fn custom_ticket(
        &mut self,
        id: &str,
        count: i64,
        origin: GrantOrigin,
    ) -> RuleResult {
        match recruit::custom_ticket_effect(self.run.detail, id) {
            Some(TicketEffect::Cure) => {
                if count > 0 && !rogue_2_combat::purify_candidates(self.current).is_empty() {
                    self.recruit_tickets(id, 1, origin)?;
                }
                Ok(())
            }
            Some(TicketEffect::Candle) => self.recruit_tickets(id, count, origin),
            None => Err(RuleError::bad_request("当前原包缺少该特殊招募券的可用类型")),
        }
    }

    pub(super) fn recruit_tickets(
        &mut self,
        id: &str,
        count: i64,
        origin: GrantOrigin,
    ) -> RuleResult {
        let RunRewards { pkg, now, .. } = self.run;
        if matches!(origin, GrantOrigin::Effect) {
            return recruit::gain_buff_tickets(
                self.state,
                pkg,
                self.player,
                self.current,
                id,
                count,
                now,
            );
        }
        for _ in 0..count {
            gain_recruit_ticket(self.state, pkg, self.player, self.current, id, now)?;
        }
        Ok(())
    }

    pub(super) fn active_tool(&mut self, id: &str) -> RuleResult {
        let RunRewards { pkg, now, .. } = self.run;
        add_active_tool(self.current, id, now);
        record_collection(self.state, "activeTool", "activeToolsList", id)?;
        collection::gain_item(self.state, pkg, now, "ACTIVE_TOOL")?;
        count_exploration_item(self.state, 1);
        Ok(())
    }

    pub(super) fn capsule(&mut self, id: &str, count: i64, actual: Option<&str>) -> RuleResult {
        let RunRewards {
            pkg, theme, now, ..
        } = self.run;
        if id.is_empty() {
            return Ok(());
        }
        let Some(buff) = self.current.get_mut("buff").and_then(Value::as_object_mut) else {
            return Ok(());
        };
        let mut capsule = json!({ "id": id, "ts": now, "active": false });
        if theme == "rogue_1" && count > 0 {
            let id = actual.unwrap_or(id);
            let number = record_collection(self.state, "capsule", "capsules", id)?;
            count_exploration_item(self.state, 1);
            capsule["id"] = json!(id);
            capsule["ei"] = json!(number);
        }
        buff.insert("capsule".into(), capsule);
        if count > 0 {
            collection::gain_item(self.state, pkg, now, "CAPSULE")?;
        }
        Ok(())
    }
}
