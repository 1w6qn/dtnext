//! Recruit ticket activation and stashed tickets.

pub(in crate::rlv2) mod activation {
    use dtnext_rules_core::some_or;
    use crate::rlv2::recruit::*;

    fn candle_hope_discount(detail: &Record<'_>, current: &Value) -> i64 {
        let game = &current["game"];
        let mode = game["mode"].str_or_empty();
        let grade = game["modeGrade"].i64_or_zero();
        common::mode_grades(detail, mode)
            .filter(|(id, _)| *id <= grade)
            .filter_map(|(id, row)| {
                let (_, tail) = row.str("RuleDesc")?.split_once("燃烛时招募及进阶干员减少希望变为")?;
                let end = tail.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(tail.len());
                let discount = tail[..end].parse::<i64>().ok()?;
                Some((id, discount))
            })
            .max_by_key(|&(grade, _)| grade)
            .map_or(2, |(_, discount)| discount)
    }

    pub(in crate::rlv2) fn native_ticket_direct_upgrade(detail: &Record<'_>, theme: &str, id: &str) -> bool {
        let prefix = format!("{theme}_recruit_ticket_");
        let Some(code) = id.strip_prefix(&prefix) else { return false };
        let base = code.strip_suffix("_candle").unwrap_or(code);
        let Some(block) = base.strip_suffix("_vip") else { return false };
        let group = match (theme, block.strip_prefix("double_"), block.strip_prefix("5star_double_")) {
            ("rogue_4" | "rogue_5" | "rogue_6", Some(group), _) | ("rogue_6", _, Some(group)) => group,
            _ => return false,
        };
        if !matches!(group, "1" | "2" | "3" | "4") { return false; }
        if base != code && detail.dict_record("StashableTickets", &format!("{prefix}{base}"))
            .and_then(|ticket| ticket.str("StashedTicketId")) != Some(id)
        {
            return false;
        }
        let Some(item) = detail.dict_record("Items", id) else { return false };
        content::item_type_name(&item) == Some("RECRUIT_TICKET")
            && detail.dict_record("RecruitTickets", id).is_some_and(|row| {
                row.str("Id") == Some(id) && row.list("ProfessionList").is_some_and(|jobs| jobs.len() == 2)
            })
            && item.str("Usage")
                .is_some_and(|usage| usage.ends_with("，所有干员招募时直接就是直升的状态"))
    }

    pub fn active_recruit_ticket(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        id: &str,
    ) -> RuleResult<bool> {
        change_ticket(state, |state, current| {
            activate_and_save(state, pkg, now, id, current)
        })
    }

    pub(in crate::rlv2) fn activate_and_save(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        id: &str,
        current: &mut Value,
    ) -> RuleResult<bool> {
        if !activate_recruit_ticket_in_current(state, pkg, now, id, current)? {
            return Ok(false);
        }
        state.save_part("player", current["player"].take())?;
        state.save_part("inventory", current["inventory"].take())?;
        Ok(true)
    }

    fn open_ticket(current: &mut Value, id: &str, choices: Vec<Value>) {
        let ticket = &mut current["inventory"]["recruit"][id];
        ticket["state"] = json!(1);
        ticket["list"] = Value::Array(choices);
        ticket["result"] = Value::Null;
    }

    mod operators;
    mod temporary;

    struct RecruitTicket<'a> {
        pkg: &'a Package,
        current: &'a Value,
        now: i64,
        theme: &'a str,
        id: &'a str,
        ticket_id: &'a str,
        rules: RecruitRules,
        initial: bool,
        upgrade_only: bool,
        temporary: bool,
        info: Record<'a>,
        rarities: List<'a>,
        professions: Vec<&'a str>,
        max_levels: Vec<Vec<i64>>,
    }

    struct RecruitModifiers {
        tactical_upgrades: BTreeSet<String>,
        band: crate::rlv2::rogue_6_bands::RecruitEffects,
        candle_discount: i64,
        ticket_direct: bool,
    }

    #[derive(Default)]
    struct TicketOptions {
        list: Vec<Value>,
        once_slots_by_option: BTreeMap<String, Vec<String>>,
        limited_direct_options: Vec<String>,
        owned: BTreeMap<String, Value>,
    }

    pub(in crate::rlv2) fn activate_recruit_ticket_in_current(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        id: &str,
        current: &mut Value,
    ) -> RuleResult<bool> {
        let theme = ticket_theme(current)?;
        let detail = common::theme_detail(pkg, theme)?;
        let ticket = some_or!(current["inventory"]["recruit"].get(id), return Ok(false));
        let ticket_state = ticket["state"]
            .as_i64()
            .or_internal("招募券状态缺失或无效")?;
        let initial = ticket["from"].as_str() == Some("initial");
        let rules = policy::require(theme)?.recruit;
        if rules.wait_for_initial_group && initial && !rogue_6_initial_ticket_ready(current, id) {
            return Ok(false);
        }
        if ticket_state == 0 && ticket["from"] == "buff" && next_buff_ticket(current) != Some(id) {
            return Ok(false);
        }
        if ticket_state == 1 {
            return ensure_recruit_pending(state, &mut current["player"], id);
        }
        if ticket_state != 0 {
            return Ok(false);
        }
        let ticket_id = ticket["id"].as_str().or_internal("招募券编号缺失")?;
        if let Some(special) = rules.special_ticket(&detail, Some(ticket_id)) {
            let choices = (special.candidates)(current);
            open_ticket(current, id, choices);
            if special.add_pending {
                ensure_recruit_pending(state, &mut current["player"], id)?;
            }
            return Ok(true);
        }
        let (info, upgrade_only) =
            some_or!(ticket_definition(&detail, ticket_id), return Ok(false));
        let rarities = some_or!(info.list("RarityList"), return Ok(false));
        let professions = ticket_professions(pkg, &info);
        if professions.is_empty() {
            return Ok(false);
        }
        let max_levels = pkg
            .root(GAME_DATA_TABLE)
            .and_then(|record| record.int_lists("MaxLevel"))
            .or_internal("干员等级上限配置缺失")?;
        let options = RecruitTicket {
            pkg,
            current,
            now,
            theme,
            id,
            ticket_id,
            rules,
            initial,
            upgrade_only,
            temporary: ticket_id.contains("_recruit_ticket_temp_"),
            info,
            rarities,
            professions,
            max_levels,
        }
        .options(state, &detail, ticket)?;
        open_ticket(current, id, options.list);
        ensure_recruit_pending(state, &mut current["player"], id)?;
        save_ticket_recruit_effects(
            state,
            id,
            &options.once_slots_by_option,
            &options.limited_direct_options,
            None,
        )?;
        Ok(true)
    }

    impl RecruitTicket<'_> {
        fn options(
            &self,
            state: &mut PlayerState,
            detail: &Record<'_>,
            ticket: &Value,
        ) -> RuleResult<TicketOptions> {
            let (pkg, current, theme) = (self.pkg, self.current, self.theme);
            let tactical_upgrades =
                crate::rlv2::recruit_effects::rogue_2_tactical_upgrades(state, pkg, current)?;
            let band = band_recruit_effect(state, pkg, current);
            // 遭遇发放的燃烛招募券也减免希望，单独燃烛的特殊券已在入口处理。
            let candle_discount =
                if crate::rlv2::training::candle_buff_for_ticket(pkg, theme, self.ticket_id)
                    .is_some()
                {
                    candle_hope_discount(detail, current)
                } else {
                    0
                };
            let run_seed = crate::rlv2::random::run_seed(state, current) as i64;
            let guaranteed = self.guaranteed_rarity(detail, ticket);
            let ticket_direct =
                !self.upgrade_only && native_ticket_direct_upgrade(detail, theme, self.ticket_id);
            let modifiers = RecruitModifiers {
                tactical_upgrades,
                band,
                candle_discount,
                ticket_direct,
            };

            // 先抽临时干员供持有干员去重，展示时仍把临时干员排在后面。
            let temporary = self.draw_temporary(run_seed, guaranteed)?;
            let mut options = TicketOptions::default();
            if !self.temporary {
                self.add_operators(state, &modifiers, &temporary, &mut options)?;
            }
            self.add_temporary(state, &mut options.list, temporary, ticket_direct)?;
            self.add_extras(state, &mut options.list)?;
            for value in &mut options.list {
                if value["type"].as_str() != Some("UPGRADE_BONUS") {
                    if let Some(source) = value["charId"]
                        .as_str()
                        .and_then(|id| options.owned.get(id))
                    {
                        modifiers.band.project_direct_recruit(pkg, source, value);
                    }
                }
                mark_candle_ticket(value, pkg, theme, self.ticket_id);
                project_capped_skills(pkg, value);
            }
            Ok(options)
        }
    }

    /// 补齐已有战后招募待办里尚未冻结的候选，沿用原发券时间。
    pub fn repair_pending_reward_tickets(
        state: &PlayerState,
        pkg: &Package,
        current: &mut Value,
    ) -> RuleResult<Option<Value>> {
        let tickets = common::pending_slice(&current["player"])
            .iter()
            .filter_map(pending_ticket_index)
            .filter_map(|id| {
                let ticket = &current["inventory"]["recruit"][id];
                if ticket["state"] == 0 && ticket["from"] == "battle" {
                    Some((id.to_owned(), ticket["ts"].as_i64()?))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        if tickets.is_empty() {
            return Ok(None);
        }
        let mut candidate = state.fork();
        let mut changed = false;
        for (id, now) in tickets {
            changed |= activate_recruit_ticket_in_current(&mut candidate, pkg, now, &id, current)?;
        }
        Ok(if changed { candidate.get(&["dnExt"]) } else { None })
    }
}

pub(in crate::rlv2) mod stash {
    use dtnext_rules_core::some_or;
    use crate::rlv2::recruit::*;
    use crate::rlv2::runtime::pending::PendingQueue;

    fn stash_recruit_pool(detail: &Record<'_>, theme: &str, pool_id: &str) -> Vec<String> {
        let prefix = format!("{theme}_recruit_ticket_");
        let special_only = matches!(pool_id, "pool_recruit_band_23_2" | "pool_recruit_spband");
        let mut pool = detail.records("StashableTickets")
            .filter_map(|entry| entry.str("Key"))
            .filter(|id| id.starts_with(&prefix))
            .filter(|id| !special_only || id.ends_with("_sp"))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        pool.sort();
        pool
    }

    pub(in crate::rlv2) fn reward_stashed_recruit_on_floor(
        state: &mut PlayerState,
        pkg: &Package,
        detail: &Record<'_>,
        current: &mut Value,
        zone: i64,
        now: i64,
    ) -> RuleResult<bool> {
        let theme = some_or!(current["game"]["theme"].as_str(), return Ok(false));
        if theme != "rogue_5" {
            return Ok(false);
        }
        let inventory = &current["inventory"];
        if inventory.field_object("relic").is_none() {
            return Ok(false);
        }
        let limit = crate::rlv2::training_effects::stash_limit(detail, inventory, 0)?.max(0) as usize;
        let mut stash = inventory.field_array("stashRecruit")
            .cloned()
            .unwrap_or_default();
        if stash.len() >= limit {
            return Ok(false);
        }
        let pool_config = active_pool_config(state, theme)?;
        let mut changed = false;
        for (slot, buffs) in active_relic_buffs(pkg, current, theme) {
            for (buff_index, buff) in buffs.iter().enumerate() {
                if buff.key != "zone_into_reward_stash_recruit" {
                    continue;
                }
                let pool_id = some_or!(buff.text("id"), continue);
                let pool = stash_recruit_pool(detail, theme, &pool_id);
                let count = buff
                    .num("count")
                    .map(|count| {
                        if count.is_finite() {
                            (count.max(0.0) as usize).min(15)
                        } else {
                            0
                        }
                    })
                    .unwrap_or(1);
                for draw in 0..count {
                    if stash.len() >= limit {
                        break;
                    }
                    let Some(ticket_id) = pick_pool_n(
                        seed(
                            now,
                            theme,
                            &format!("floor-stash|{zone}|{slot}|{buff_index}|{draw}"),
                        ),
                        &pool,
                        1,
                        pool_config.as_ref(),
                        PoolKind::RecruitTicket,
                    )
                    .into_iter()
                    .next() else {
                        break;
                    };
                    let stashed_id = some_or!(stashed_ticket_id(detail, &ticket_id)?, continue);
                    stash.push(json!(stashed_id));
                    changed = true;
                }
            }
        }
        if changed {
            current["inventory"]["stashRecruit"] = Value::Array(stash);
        }
        Ok(changed)
    }

    fn stashed_ticket_id<'a>(detail: &Record<'a>, ticket_id: &str) -> RuleResult<Option<&'a str>> {
        let Some(entry) = detail.list("StashableTickets")
            .and_then(|rows| rows.find_by_str("Key", ticket_id))
        else {
            return Ok(None);
        };
        let id = entry.table("Value").and_then(|value| value.str("StashedTicketId"))
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::internal(format!("缺少招募券 {ticket_id} 的暂存映射")))?;
        Ok(Some(id))
    }

    pub(in crate::rlv2) fn stashed_ticket_count(current: &Value) -> usize {
        current["inventory"]["stashRecruit"].as_array()
            .map_or(0, Vec::len)
    }

    pub fn stash_recruit_ticket(
        state: &mut PlayerState,
        pkg: &Package,
        ticket_index: &str,
    ) -> RuleResult<bool> {
        change_ticket(state, |state, current| {
            let theme = ticket_theme(current)?;
            let detail = common::theme_detail(pkg, theme)?;
            let inventory = &current["inventory"];
            let ticket = some_or!(inventory["recruit"].get(ticket_index), return Ok(false));
            let status = ticket["state"].as_i64().or_internal("招募券状态缺失或无效")?;
            if status >= 2 || matches!(ticket["from"].as_str(), Some("initial" | "stash")) {
                return Ok(false);
            }
            let id = ticket["id"].as_str().or_internal("招募券编号缺失")?;
            let stashed_id = some_or!(stashed_ticket_id(&detail, id)?, return Ok(false));
            let limit = if matches!(theme, "rogue_5" | "rogue_6") {
                crate::rlv2::training_effects::stash_limit(&detail, inventory, 0)?
            } else {
                detail.table("GameConst").or_internal("缺少探索常量")?
                    .require_i64("RecruitStashMaxNum")?
            };
            if stashed_ticket_count(current) >= limit.max(0) as usize {
                return Ok(false);
            }
            let stash = &mut current["inventory"]["stashRecruit"];
            match stash {
                Value::Null => *stash = json!([stashed_id]),
                Value::Array(items) => items.push(json!(stashed_id)),
                _ => return Err(RuleError::internal("暂存招募券列表无效")),
            }
            retire_ticket(state, pkg, current, ticket_index)?;
            Ok(true)
        })
    }

    pub fn use_stashed_ticket(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        id: &str,
    ) -> RuleResult<bool> {
        change_ticket(state, |state, current| {
            let theme = ticket_theme(current)?;
            let detail = common::theme_detail(pkg, theme)?;
            let needs_event = matches!(theme, "rogue_5" | "rogue_6");
            let mut player = current["player"].take();
            let pending = if needs_event {
                let mut events = PendingQueue::take(&mut player);
                let Some(head) = events.front().filter(|event| event["type"] == "USE_STASHED_TICKET") else {
                    return Ok(false);
                };
                if id.is_empty() {
                    events.remove_at(0);
                    events.resume(&mut player);
                    state.save_part("player", player)?;
                    return Ok(true);
                }
                let count = head["content"]["useStashedTicket"]["count"].as_i64()
                    .or_internal("暂存招募券使用次数缺失")?;
                if count <= 0 {
                    return Ok(false);
                }
                Some((events, count))
            } else {
                None
            };

            let original = current["inventory"]["recruit"][id]["id"].as_str().map(str::to_owned);
            let Some(stash) = current.pointer_mut("/inventory/stashRecruit").and_then(Value::as_array_mut) else {
                return Ok(false);
            };
            let position = |key: &str| stash.iter().position(|ticket| ticket.as_str() == Some(key));
            let (stored_id, index) = if let Some(index) = position(id) {
                (id, index)
            } else {
                let Some(original) = original else { return Ok(false) };
                let Some(mapped) = stashed_ticket_id(&detail, &original)? else { return Ok(false) };
                let Some(index) = position(mapped) else { return Ok(false) };
                (mapped, index)
            };
            stash.remove(index);
            if let Some((mut events, count)) = pending {
                if count == 1 || stash.is_empty() {
                    events.remove_at(0);
                } else {
                    events.as_mut_slice()[0]["content"]["useStashedTicket"]["count"] = json!(count - 1);
                }
                events.install(&mut player);
                // 旧存档可能从待办队列推导下一事件编号，先反映本次用券。
                state.save_part("player", &player)?;
            }
            current["player"] = player;
            let index = add_recruit_ticket_entry(state, current, stored_id, now, TicketSource::Stash)?;
            activation::activate_and_save(state, pkg, now, &index, current)
        })
    }
}
