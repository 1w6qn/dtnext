use super::super::*;

pub(crate) const TERMINAL_ZONE: &str = "zone_portal_end_3";
pub(crate) const TERMINAL_STAGE: &str = "ro4_b_9";
const FAIL_ENDING: &str = "ro4_fail_ending_1";
const DESTINATION: &[&str] = &["rlv2", "run", "sarkaz", "rescueDestination"];
const TERMINAL_DEFEAT: &[&str] = &["rlv2", "run", "sarkaz", "terminalDefeat"];

pub(in crate::rlv2) fn mark_terminal_defeat(state: &mut PlayerState) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, TERMINAL_DEFEAT, 1)?;
    Ok(())
}

pub(crate) fn fail_ending(state: &mut PlayerState) -> &'static str {
    if crate::ext::ext_get_i64(state, TERMINAL_DEFEAT) == Some(1) {
        FAIL_ENDING
    } else {
        ""
    }
}

pub(in crate::rlv2) struct Protection {
    slot: String,
    hp: i64,
    target: Option<String>,
}

pub(in crate::rlv2) fn protection(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    zone: i64,
    node: &Value,
    stage: &str,
) -> Option<Protection> {
    let node_type = node["type"].as_i64()?;
    if node_type & 4 != 0
        || node_type == 262_144
        || node["zone_end"].as_bool() == Some(true)
        || stage.starts_with("ro4_duel_")
        || scrap::row(detail, "Stages", stage)
            .is_some_and(|row| row.i64("IsBoss").is_some_and(|boss| boss != 0))
    {
        return None;
    }
    let zone_id = current["map"]["zones"][zone.to_string()]["id"].as_str()?;
    let in_hidden = zone_id.starts_with("zone_portal_");
    if zone_id == TERMINAL_ZONE {
        return None;
    }
    current["inventory"]["relic"]
        .as_object()?
        .iter()
        .filter(|(_, relic)| relic["used"].as_bool() != Some(true))
        .filter_map(|(slot, relic)| {
            let id = relic["id"].as_str()?;
            let buff = relic_buffs(pkg, sarkaz_mechanics::THEME, id)?
                .into_iter()
                .find(|buff| buff.key == "battle_fail_protect")?;
            let hp = buff.num("hp")? as i64;
            if hp <= 0 {
                return None;
            }
            let target = if in_hidden {
                None
            } else {
                let destinations = buff.text("portal")?;
                let (_, target) = destinations
                    .split(',')
                    .filter_map(|pair| pair.split_once(':'))
                    .find(|(source, _)| *source == zone_id)?;
                if !scrap::row(detail, "Zones", target)
                    .is_some_and(|zone| zone.bool("IsHiddenZone") == Some(true))
                {
                    return None;
                }
                Some(target.to_owned())
            };
            let slot_order = slot
                .strip_prefix("r_")
                .and_then(|value| value.parse::<u64>().ok());
            let time = relic["ts"].as_i64().unwrap_or(0);
            Some((
                (time, slot_order.unwrap_or(u64::MAX), slot.as_str()),
                Protection {
                    slot: slot.clone(),
                    hp,
                    target,
                },
            ))
        })
        .min_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, protection)| protection)
}

impl Protection {
    pub(in crate::rlv2) fn consume(
        self,
        state: &mut PlayerState,
        player: &mut Value,
        zone: i64,
        node: &str,
    ) -> Result<i64, RuleError> {
        let hp = &mut player["property"]["hp"];
        let before = hp["current"].as_i64().unwrap_or(0);
        let max = hp["max"].as_i64().unwrap_or(0);
        let recovered = self.hp.min(max.saturating_sub(before));
        if recovered <= 0 {
            return Ok(0);
        }
        hp["current"] = json!(before.saturating_add(recovered));
        state.set_value(
            &["rlv2", "current", "inventory", "relic", &self.slot, "used"],
            json!(true),
        )?;
        if let Some(target) = self.target {
            crate::ext::ext_set(
                state,
                DESTINATION,
                json!({"zone":zone,"node":node,"target":target}),
            )?;
        }
        Ok(recovered)
    }
}

pub(in crate::rlv2) fn enter_after_node(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
    node: &str,
    now: i64,
) -> Result<Option<Vec<Value>>, RuleError> {
    let Some(destination) = crate::ext::ext_get(state, DESTINATION) else {
        return Ok(None);
    };
    if destination["zone"] != zone || destination["node"] != node {
        return Ok(None);
    }
    let target = destination["target"]
        .as_str()
        .ok_or_else(|| RuleError::internal("败北保护缺少目标区域"))?;
    let mut pushes = sarkaz_era::on_node_leave(
        state,
        pkg,
        current,
        now,
        zone,
        node,
        target != TERMINAL_ZONE,
    )?;
    pushes.extend(portal::enter_hidden(
        state, pkg, detail, current, player, target, node, now,
    )?);
    crate::ext::ext_remove(state, DESTINATION)?;
    Ok(Some(pushes))
}
