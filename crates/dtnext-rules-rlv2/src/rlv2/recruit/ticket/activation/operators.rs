use super::{temporary::TemporaryRecruit, *};
use crate::rlv2::{mercenary, recruit_effects, training_effects};
use dtnext_rules_core::character::{character_rarity, record_profession};

struct TicketOperator<'a> {
    source: Value,
    rarity: i64,
    new_pricing: bool,
    best_profession_only: bool,
    alternative_professions: Vec<recruit_effects::HopeProfession<'a>>,
}

impl<'a> RecruitTicket<'a> {
    pub(super) fn add_operators(
        &self,
        state: &mut PlayerState,
        modifiers: &RecruitModifiers,
        temporary: &[TemporaryRecruit],
        options: &mut TicketOptions,
    ) -> RuleResult {
        let sources = self.operator_sources(state);
        let revision = recruit_effects::hope_pricing_revision(state);
        for source in sources {
            if let Some(operator) = self.match_operator(state, revision, temporary, source) {
                self.add_operator(state, modifiers, options, operator)?;
            }
        }
        Ok(())
    }

    fn operator_sources(&self, state: &mut PlayerState) -> impl Iterator<Item = Value> {
        let troop = &self.current["troop"]["chars"];
        let mut chars = state
            .get(&["troop", "chars"])
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        // 助战和临时招募使用本次探索的养成数据，即使本人持有同名干员。
        for (inst, member) in troop.object_entries() {
            let Some(char_id) = member["charId"].as_str() else {
                continue;
            };
            if !matches!(
                member["type"].as_str(),
                Some("ASSIST" | "FREE" | "THIRD" | "THIRD_LOW")
            ) {
                continue;
            }
            chars.retain(|_, character| character["charId"] != char_id);
            if member["upgradeLimited"] != true {
                continue;
            }
            if let Some(source) = upgrade_source(state, self.pkg, member) {
                chars.insert(format!("guest:{inst}"), source);
            }
        }
        if self.rules.monthly_troop && self.current["game"]["mode"].as_str() == Some("MONTH_TEAM") {
            if let Some(mapped) = troop.as_object().and_then(|troop| {
                troop
                    .values()
                    .find(|member| member["type"].as_str() == Some("MONTHLY"))
            }) {
                chars.retain(|_, character| character["charId"] != mapped["charId"]);
                chars.insert("mapped".into(), mapped.clone());
            }
        }
        let mut entries: Vec<_> = chars
            .into_iter()
            .map(|(key, value)| (key.parse::<i64>().unwrap_or(i64::MAX), key, value))
            .collect();
        entries.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
        entries.into_iter().map(|(_, _, source)| source)
    }

    fn match_operator(
        &self,
        state: &mut PlayerState,
        revision: i64,
        temporary: &[TemporaryRecruit],
        source: Value,
    ) -> Option<TicketOperator<'a>> {
        let char_id = source.field_str("charId")?;
        if temporary.iter().any(|temp| temp.char_id == char_id) {
            return None;
        }
        let data = self.pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
        let rarity = character_rarity(&data)?;
        if !list_contains_i64(&self.rarities, rarity) {
            return None;
        }
        let new_pricing = revision >= 2;
        let best_profession_only = revision >= 3 && char_id == AMIYA;
        let alternative_professions = if new_pricing {
            recruit_effects::alternative_hope_professions(self.pkg, char_id, &source, Some(state))
        } else {
            Vec::new()
        };
        let base_matches =
            record_profession(self.pkg, &data).is_some_and(|role| self.professions.contains(&role));
        let source = if best_profession_only {
            let form = amiya_ticket_form(
                &source,
                base_matches,
                &alternative_professions,
                &self.professions,
            )?;
            if source["currentTmpl"].as_str().unwrap_or(AMIYA) == form {
                source
            } else {
                project_amiya_ticket_form(self.pkg, &source, form)?
            }
        } else if base_matches {
            source
        } else {
            return None;
        };
        Some(TicketOperator {
            source,
            rarity,
            new_pricing,
            best_profession_only,
            alternative_professions,
        })
    }

    fn add_operator(
        &self,
        state: &mut PlayerState,
        modifiers: &RecruitModifiers,
        options: &mut TicketOptions,
        operator: TicketOperator<'_>,
    ) -> RuleResult {
        let source = &operator.source;
        let Some(char_id) = source["charId"].as_str() else {
            return Ok(());
        };
        let existing = self.current["troop"]["chars"]
            .as_object()
            .and_then(|chars| {
                chars.iter().find(|(_, ch)| {
                    ch["charId"].as_str() == Some(char_id)
                        && ch["type"].as_str() != Some(mercenary::STATE)
                })
            });
        if let Some((_, member)) = existing {
            if member["upgradeLimited"].as_bool() != Some(true)
                || source["evolvePhase"].as_i64() != Some(2)
            {
                return Ok(());
            }
        } else if self.upgrade_only {
            return Ok(());
        }

        let index = options.list.len();
        let upgrading = existing.is_some();
        let key = if upgrading {
            format!("upgrade:{char_id}")
        } else {
            format!("operator:{char_id}")
        };
        let effects = candidate_effects(
            state,
            self.pkg,
            self.current,
            char_id,
            &operator.alternative_professions,
            operator.best_profession_only,
            upgrading,
            self.now,
            self.id,
            &key,
        );
        if !upgrading && !effects.recruit_cost_once_slots.is_empty() {
            options
                .once_slots_by_option
                .insert(index.to_string(), effects.recruit_cost_once_slots);
        }
        let cost = self.hope_cost(
            state,
            modifiers,
            &operator,
            char_id,
            upgrading,
            effects.cost_delta,
        );
        let mut result =
            build_recruit_candidate(source, index, operator.rarity, cost, &self.max_levels)
                .or_internal("干员精一等级上限缺失")?;
        if let Some((inst, member)) = existing {
            self.apply_upgrade(source, inst, member, &mut result);
        }
        training_effects::project_char(state, self.theme, char_id, &mut result);
        if !upgrading {
            let elite = source["evolvePhase"].as_i64() == Some(2);
            let tactical = elite
                && result["upgradeLimited"].as_bool() == Some(true)
                && modifiers.tactical_upgrades.contains(char_id);
            let direct_from_ticket = modifiers.ticket_direct && elite;
            if effects.direct_upgrade || tactical || direct_from_ticket {
                project_direct_upgrade(source, &mut result);
            }
            if direct_from_ticket {
                result["type"] = json!("UPGRADE_BONUS");
            }
            if effects.limited_direct_upgrade && !(tactical || direct_from_ticket) {
                options.limited_direct_options.push(index.to_string());
            }
            if self.rules.prepare_direct.is_some() {
                options.owned.insert(char_id.to_owned(), operator.source);
            }
        }
        options.list.push(result);
        Ok(())
    }

    fn hope_cost(
        &self,
        state: &mut PlayerState,
        modifiers: &RecruitModifiers,
        operator: &TicketOperator<'_>,
        char_id: &str,
        upgrading: bool,
        cost_delta: i64,
    ) -> i64 {
        let mut base = if self.upgrade_only {
            0
        } else {
            base_hope(self.theme, operator.rarity, upgrading)
        };
        if !upgrading && operator.new_pricing {
            base += self
                .rules
                .operator_discount
                .map_or(0, |delta| delta(self.theme, &operator.source));
        }
        let base =
            base + modifiers.band.hope_delta(
                self.pkg,
                char_id,
                &operator.alternative_professions,
                operator.best_profession_only,
                upgrading,
            ) + cost_delta
                + if upgrading {
                    self.rules
                        .challenge_upgrade_cost
                        .map_or(0, |cost| cost(self.current, true))
                } else {
                    difficulty_hope_delta(self.pkg, self.current, operator.rarity, self.initial)
                };
        training_effects::hope_cost(state, self.pkg, self.theme, char_id, base, upgrading)
            .saturating_sub(modifiers.candle_discount)
            .max(0)
    }

    fn apply_upgrade(&self, source: &Value, inst: &str, member: &Value, result: &mut Value) {
        for field in ["evolvePhase", "level", "exp"] {
            result[field] = source[field].clone();
        }
        result["charBuff"] = member["charBuff"]
            .as_array()
            .cloned()
            .map(Value::Array)
            .unwrap_or_else(|| json!([]));
        result["upgradeLimited"] = json!(false);
        result["upgradePhase"] = json!(1);
        result["isUpgrade"] = json!(true);
        result["troopInstId"] = json!(inst);
        result["type"] = if self.rules.monthly_troop && member["type"].as_str() == Some("MONTHLY") {
            json!("MONTHLY")
        } else {
            json!("UPGRADE")
        };
    }
}
