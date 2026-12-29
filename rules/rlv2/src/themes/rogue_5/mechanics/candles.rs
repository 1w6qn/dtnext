use super::*;

pub(crate) const BORROW_TICKET: &str = "rogue_5_recruit_ticket_only_candle";

pub(crate) fn set_candle(char: &mut Value) -> bool {
    if candled(char) {
        return false;
    }
    let mut buffs = char["charBuff"].as_array().cloned().unwrap_or_default();
    buffs.push(json!(CANDLE));
    char["charBuff"] = json!(buffs);
    true
}

pub(crate) fn candle_candidates(current: &Value) -> Vec<Value> {
    current["troop"]["chars"].object_entries()
        .filter(|(_, ch)| !candled(ch))
        .enumerate()
        .map(|(i, (inst, ch))| {
            let mut choice = ch.clone();
            choice["instId"] = json!(i.to_string());
            choice["troopInstId"] = json!(inst);
            choice["population"] = json!(0);
            choice["isUpgrade"] = json!(false);
            set_candle(&mut choice);
            choice
        })
        .collect()
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Rogue5BattleFacts {
    pub(crate) candle_survivors: Vec<String>,
    pub(crate) duel_candle_chars: Vec<String>,
    pub(crate) body_hp: Option<f64>,
    pub(crate) body_defeated: bool,
    pub(crate) gourd_kills: [i64; 3],
    pub(crate) gourd_escapes: i64,
    pub(crate) moving_gourd_kills: i64,
    pub(crate) sculpture_loot: i64,
    pub(crate) sculpture_deaths: i64,
    pub(crate) sculptures_alive: i64,
}

pub(crate) fn battle_report(pkg: &Package, report: &Value, matched_battle: bool) -> Rogue5BattleFacts {
    let traps = pkg.rogue_detail(THEME).as_ref().map(crate::battle::chest_traps).unwrap_or_default();
    let mut survivors = BTreeSet::new();
    let mut challengers = BTreeSet::new();
    let mut facts = Rogue5BattleFacts::default();
    if matched_battle {
        facts.sculpture_deaths = crate::battle::simple_counter(
            report, super::super::battle::SCULPTURE, "rgdysm_be_killed",
        ).unwrap_or_default();
    }
    for (key, count) in crate::battle::facts::extra_events(report).filter_map(|(key, value)| {
        value.as_i64().filter(|count| *count > 0).map(|count| (key, count.min(1_000)))
    }) {
        if let Some((SUI_BODY, Some(ratio))) = dtnext_rules_core::battle_stats::hp_ratio(key) {
            facts.body_hp = Some(facts.body_hp.map_or(ratio, |old| old.min(ratio)));
            continue;
        }
        let mut parts = key.split(',');
        match (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) {
            (
                Some("SIMPLE"),
                Some(SUI_BODY),
                Some("fifty_percent_hp" | "be_killed"),
                None,
                None,
            ) => {
                facts.body_defeated = true;
            }
            (Some("SIMPLE"), Some(id), Some(event), None, None)
                if crate::rogue_5_battle::record_battle_loot(&mut facts, traps, id, event, count) => {}
            (Some("SIMPLE"), Some(id), Some(event), None, None)
                if !id.is_empty() && id.len() <= 128 =>
            {
                match event {
                    "survive_candle_battle" => {
                        survivors.insert(id.to_owned());
                    }
                    "duel_candle_battle" => {
                        challengers.insert(id.to_owned());
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    facts.candle_survivors = survivors.into_iter().collect();
    facts.duel_candle_chars = challengers.into_iter().collect();
    facts
}

pub(crate) fn apply_battle_candles(
    state: &mut PlayerState,
    battle: &Value,
    survivors: &[String],
) -> RuleResult<i64> {
    if survivors.is_empty() {
        return Ok(0);
    }
    let mut troop = some_or!(state.run_part("troop"), return Ok(0));
    let normal = state
        .get(&["rlv2", "current", "game", "mode"])
        .and_then(|mode| mode.as_str().map(str::to_owned))
        .as_deref()
        == Some("NORMAL");
    let mut gained = 0;
    for inst in battle["candleSquad"].array_items()
        .filter_map(Value::as_str)
    {
        let ch = some_or!(troop["chars"].get_mut(inst), continue);
        if !survivors.iter().any(|id| ch["charId"].as_str() == Some(id)) {
            continue;
        }
        if set_candle(ch) {
            gained += 1;
            run_counter_add(state, &["candledChars"], 1);
            if normal {
                if let Some(char_id) = ch["charId"].as_str() {
                    crate::training::candle_acquired(state, char_id)?;
                }
            }
        }
    }
    if gained > 0 {
        state.save_part("troop", troop)?;
    }
    Ok(gained)
}
