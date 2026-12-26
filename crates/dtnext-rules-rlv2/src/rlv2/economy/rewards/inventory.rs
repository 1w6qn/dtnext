use dtnext_rules_core::prelude::*;

use super::{Grant, GrantOrigin, RunRewards};
use crate::rlv2::{
    add_active_tool, collection, consumable_add, count_exploration_item,
    economy::locked_chest_quote,
    gain_exploration_relic, gain_recruit_ticket, monthly,
    recruit::{self, TicketEffect},
    rogue_1_battle, rogue_2_combat, rogue_2_modes, rogue_2_progress, rogue_6_relic_archive,
    roguelike_item_type, run_counter_add,
};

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

    pub(super) fn active_tool(&mut self, id: &str, count: i64) -> RuleResult {
        let RunRewards {
            pkg, theme, now, ..
        } = self.run;
        match theme {
            "rogue_1" => {
                add_active_tool(self.current, id, now);
                rogue_1_battle::record_collection(self.state, "activeTool", "activeToolsList", id)?;
                run_counter_add(self.state, &["activeTools"], 1);
            }
            "rogue_3" | "rogue_4" | "rogue_5" => {
                add_active_tool(self.current, id, now);
                if theme == "rogue_3" {
                    monthly::note_inventory_gain(
                        self.state,
                        pkg,
                        &self.current["game"],
                        "ACTIVE_TOOL",
                        1,
                    )?;
                }
                if theme == "rogue_5" {
                    run_counter_add(self.state, &["activeTools"], 1);
                } else {
                    collection::gain_item(self.state, pkg, now, "ACTIVE_TOOL")?;
                }
                self.archive_tool(id);
            }
            "rogue_2" => {
                add_active_tool(self.current, id, now);
                monthly::note_inventory_gain(
                    self.state,
                    pkg,
                    &self.current["game"],
                    "ACTIVE_TOOL",
                    1,
                )?;
                rogue_2_progress::note_collectible(self.state, id)?;
            }
            "rogue_6" => {
                add_active_tool(self.current, id, now);
                rogue_6_relic_archive::mark_attained(self.state, pkg, self.current, id, now)?;
                run_counter_add(self.state, &["activeTools"], 1);
            }
            _ => consumable_add(self.current, id, count),
        }
        count_exploration_item(self.state, 1);
        Ok(())
    }

    fn archive_tool(&mut self, id: &str) {
        let RunRewards { theme, detail, .. } = self.run;
        // 这两个主题将战术道具收录在收藏品图鉴，旧道具被替换后仍须结算。
        if matches!(theme, "rogue_4" | "rogue_5")
            && self.current["game"]["mode"] == "NORMAL"
            && detail
                .table("ArchiveComp")
                .and_then(|arc| arc.table("Relic"))
                .is_some_and(|arc| arc.dict_record("Relic", id).is_some())
        {
            if theme == "rogue_4" {
                run_counter_add(self.state, &["sarkaz", "relics", id], 1);
            } else {
                run_counter_add(self.state, &["archive", "relic", id], 1);
            }
        }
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
            let number = rogue_1_battle::record_collection(self.state, "capsule", "capsules", id)?;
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
