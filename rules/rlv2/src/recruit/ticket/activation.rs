use dtnext_rules_core::some_or;
use crate::recruit::*;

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

pub(crate) fn native_ticket_direct_upgrade(detail: &Record<'_>, theme: &str, id: &str) -> bool {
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
    id: &str,
) -> RuleResult<bool> {
    change_ticket(state, |state, current| {
        activate_and_save(state, pkg, id, current)
    })
}

pub(crate) fn activate_and_save(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    current: &mut Value,
) -> RuleResult<bool> {
    if !activate_recruit_ticket_in_current(state, pkg, id, current)? {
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
    band: crate::rogue_6_bands::RecruitEffects,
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

pub(crate) fn activate_recruit_ticket_in_current(
    state: &mut PlayerState,
    pkg: &Package,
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
    .options(state, &detail)?;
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
    ) -> RuleResult<TicketOptions> {
        let (pkg, current, theme) = (self.pkg, self.current, self.theme);
        let tactical_upgrades =
            crate::recruit_effects::rogue_2_tactical_upgrades(state, pkg, current)?;
        let band = band_recruit_effect(state, pkg, current);
        // 遭遇发放的燃烛招募券也减免希望，单独燃烛的特殊券已在入口处理。
        let candle_discount =
            if crate::training::candle_buff_for_ticket(pkg, theme, self.ticket_id)
                .is_some()
            {
                candle_hope_discount(detail, current)
            } else {
                0
            };
        let run_seed = crate::random::run_seed(state, current) as i64;
        let guaranteed = self.guaranteed_rarity();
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

/// 补齐已有战后招募待办里尚未冻结的候选。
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
                Some(id.to_owned())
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
    for id in tickets {
        changed |= activate_recruit_ticket_in_current(&mut candidate, pkg, &id, current)?;
    }
    Ok(if changed { candidate.get(&["dnExt"]) } else { None })
}
