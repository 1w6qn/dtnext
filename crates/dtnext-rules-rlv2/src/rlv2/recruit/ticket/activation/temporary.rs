use super::*;
use crate::rlv2::training_effects;
use dtnext_rules_core::character::character_rarity;

pub(super) struct TemporaryRecruit {
    pub(super) char_id: String,
    rarity: i64,
    kind: &'static str,
}

impl RecruitTicket<'_> {
    pub(super) fn guaranteed_rarity(&self, detail: &Record<'_>, ticket: &Value) -> Option<i64> {
        let free = self
            .info
            .list("ExtraFreeRarity")
            .and_then(|list| list.i64(0));
        if self.temporary {
            return self.rarities.i64(0);
        }
        if free.is_some() {
            return free;
        }
        if let Some((_, rarity)) = self
            .rules
            .forced_starting_ticket
            .filter(|(id, _)| self.initial && *id == self.ticket_id)
        {
            return Some(rarity);
        }
        if let Some(rarity) = initial::marked_starting_rarity(detail, self.current, ticket) {
            return Some(rarity);
        }
        self.rules
            .qualified_temporary
            .is_some_and(|test| test(self.current, self.initial, self.ticket_id))
            .then_some(3)
    }

    pub(super) fn draw_temporary(
        &self,
        run_seed: i64,
        guaranteed: Option<i64>,
    ) -> RuleResult<Vec<TemporaryRecruit>> {
        let mut recruits = Vec::new();
        if self.upgrade_only {
            return Ok(recruits);
        }
        let (pkg, current, theme, id) = (self.pkg, self.current, self.theme, self.id);
        let elite_count = self.info.require_i64("ExtraEliteNum")?;
        if let Some(rarity) = guaranteed {
            let roll = seed(run_seed, theme, &format!("recruit-temp|{id}"));
            if let Some(char_id) =
                temporary_recruit_char(pkg, current, rarity, &self.professions, roll)
            {
                recruits.push(TemporaryRecruit {
                    char_id,
                    rarity,
                    kind: "FREE",
                });
            } else if self.temporary {
                return Err(RuleError::bad_request("没有符合条件的临时干员"));
            }
        } else if elite_count == 0 {
            recruits.extend(self.extra_temporary(run_seed));
        }

        let elite_count = elite_count.max(0) as usize;
        if elite_count > 0 {
            let pool = temporary_pool(pkg, current, &self.professions, None);
            let roll = seed(run_seed, theme, &format!("elite|{id}"));
            for char_id in pick_n(roll, &pool, elite_count) {
                if let Some(rarity) = pkg
                    .record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id)
                    .and_then(|row| character_rarity(&row))
                {
                    recruits.push(TemporaryRecruit {
                        char_id,
                        rarity,
                        kind: "THIRD",
                    });
                }
            }
        }
        Ok(recruits)
    }

    fn extra_temporary(&self, run_seed: i64) -> Option<TemporaryRecruit> {
        let (pkg, current, theme, id) = (self.pkg, self.current, self.theme, self.id);
        let mut rarities = self
            .rules
            .artifice_rarities
            .filter(|_| !self.initial)
            .map_or_else(BTreeSet::new, |pick| pick(pkg, current));
        if rarities.is_empty() {
            let start = current["game"]["start"].as_i64().unwrap_or(run_seed);
            let mut rng = SeededRng::new(seed(start, theme, &format!("temporary|{id}")));
            if rng_chance(&mut rng, temporary_chance(pkg, current, theme)) {
                rarities.extend(3..=5);
            }
        }
        let pool: Vec<_> = rarities
            .into_iter()
            .filter(|&rarity| list_contains_i64(&self.rarities, rarity))
            .filter_map(|rarity| {
                let roll = seed(run_seed, theme, &format!("extra-temp|{id}|{rarity}"));
                temporary_recruit_char(pkg, current, rarity, &self.professions, roll).map(
                    |char_id| TemporaryRecruit {
                        char_id,
                        rarity,
                        kind: "FREE",
                    },
                )
            })
            .collect();
        let mut rng = SeededRng::new(seed(run_seed, theme, &format!("extra-rarity|{id}")));
        let index = rng_below(&mut rng, pool.len());
        pool.into_iter().nth(index)
    }

    pub(super) fn add_temporary(
        &self,
        state: &mut PlayerState,
        list: &mut Vec<Value>,
        recruits: Vec<TemporaryRecruit>,
        ticket_direct: bool,
    ) -> RuleResult {
        let direct = ticket_direct
            || (self.temporary
                && self
                    .ticket_id
                    .strip_suffix("_candle")
                    .unwrap_or(self.ticket_id)
                    .ends_with("_up"));
        for TemporaryRecruit {
            char_id,
            rarity,
            kind,
        } in recruits
        {
            let mut candidate = temporary_recruit_candidate(
                self.pkg,
                self.theme,
                &char_id,
                list.len(),
                rarity,
                direct,
                &self.max_levels,
            )
            .or_internal("临时招募干员养成数据缺失")?;
            candidate["type"] = json!(kind);
            training_effects::project_char(state, self.theme, &char_id, &mut candidate);
            list.push(candidate);
        }
        Ok(())
    }

    pub(super) fn add_extras(&self, state: &mut PlayerState, list: &mut Vec<Value>) -> RuleResult {
        let pkg = self.pkg;
        for char_id in dtnext_data::record::strings(self.info.list("ExtraCharIds")) {
            if list
                .iter()
                .any(|candidate| candidate["charId"].as_str() == Some(char_id))
            {
                continue;
            }
            let Some(rarity) = pkg
                .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
                .and_then(|row| character_rarity(&row))
            else {
                continue;
            };
            let Some(source) = crate::rlv2::mercenary::character(pkg, char_id, 0) else {
                continue;
            };
            let mut candidate =
                build_recruit_candidate(&source, list.len(), rarity, 0, &self.max_levels)
                    .or_internal("干员精一等级上限缺失")?;
            candidate["type"] = json!("THIRD_LOW");
            candidate["favorPoint"] = json!(dtnext_rules_core::character::load_max_favor(pkg)
                .or_internal("内容包缺少干员信赖上限")?);
            candidate["mainSkillLvl"] = json!(7);
            candidate["upgradeLimited"] = json!(false);
            training_effects::project_char(state, self.theme, char_id, &mut candidate);
            list.push(candidate);
        }
        Ok(())
    }
}
