use std::collections::HashSet;
use dtnext_rules_core::prelude::*;
use dtnext_data::List;
use dtnext_rules_core::activity::retro;
use super::{battle, content, entry_unlocked, passed, PlateSlot, Unlocks, ENTRY_STAGE};
use crate::PlayerEdit;

pub(super) fn available(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    content::edition_at(package, now, false).is_some()
        || (battle::STAGES.is_retro(package, ENTRY_STAGE, now)
            && battle::STAGES.player_open(state, package, ENTRY_STAGE, now))
}

fn table(package: &Package) -> RuleResult<Record<'_>> {
    content::firework(package).or_internal("装配工坊配置缺失")
}

fn definitions<'a>(config: Record<'a>, key: &str) -> RuleResult<List<'a>> {
    config.list(key).or_internal("装配工坊配置不完整")
}

fn unlocked(state: &mut PlayerState, row: Record<'_>) -> bool {
    row.str("UnlockLevel")
        .is_none_or(|stage| stage.is_empty() || passed(state, stage))
}

impl Unlocks {
    pub fn messages(&self) -> Vec<Value> {
        let mut messages = Vec::new();
        if self.workshop {
            messages.push(json!({"path": "fireworkUnlock", "payload": {}}));
        }
        for plate in &self.plates {
            messages.push(json!({"path": "fireworkPlateUnlock", "payload": {"plateId": plate}}));
        }
        for animal in &self.animals {
            messages.push(json!({"path": "fireworkAnimalUnlock", "payload": {"animalId": animal}}));
        }
        messages
    }
}

pub(super) fn refresh_pending(state: &mut PlayerState, package: &Package) -> RuleResult {
    let initialized = state.contains(&["firework", "unlock"]);
    let unlocks = refresh(state, package)?;
    if initialized {
        crate::system_push::enqueue_messages(state, unlocks.messages())?;
    }
    Ok(())
}

pub(super) fn refresh(state: &mut PlayerState, package: &Package) -> RuleResult<Unlocks> {
    let config = table(package)?;
    let plates = definitions(config, "PlateData")?;
    let animals = definitions(config, "AnimalData")?;
    let unlock_path = ["firework", "unlock"];
    let mut unlocks = Unlocks {
        workshop: !retro::flag(state, &unlock_path),
        ..Unlocks::default()
    };
    if state.get(&["firework"]).is_none() {
        state.set_value(&["firework"], json!({}))?;
    }
    for path in [
        &["firework", "plate"][..],
        &["firework", "animal"],
        &["firework", "plate", "unlock"],
        &["firework", "animal", "unlock"],
    ] {
        if state.get(path).is_some_and(|value| value.is_null()) {
            state.set_value(path, json!({}))?;
        }
    }
    if state.get(&unlock_path) != Some(Value::Bool(true)) {
        state.set_value(&unlock_path, Value::Bool(true))?;
    }
    if state
        .get(&["firework", "plate", "slots"])
        .is_none_or(|slots| slots.is_null())
    {
        state.set_value(&["firework", "plate", "slots"], json!([]))?;
    }
    for plate in plates.records().filter_map(|entry| entry.table("Value")) {
        if !plate.require_bool("IsCraft")? || !unlocked(state, plate) {
            continue;
        }
        if let Some(id) = plate.str("PlateId") {
            let path = ["firework", "plate", "unlock", id];
            if !state.contains(&path) {
                state.set_i64(&path, 1)?;
                if !unlocks.workshop {
                    unlocks.plates.push(id.to_owned());
                }
            }
        }
    }
    let mut default_animal = None;
    for animal in animals.records().filter_map(|entry| entry.table("Value")) {
        if !unlocked(state, animal) {
            continue;
        }
        if let Some(id) = animal.str("AnimalId") {
            let path = ["firework", "animal", "unlock", id];
            if !state.contains(&path) {
                state.set_i64(&path, 1)?;
                if !unlocks.workshop {
                    unlocks.animals.push(id.to_owned());
                }
            }
            let candidate = (animal.require_i64("SortId")?, id);
            if default_animal.is_none_or(|current| candidate < current) {
                default_animal = Some(candidate);
            }
        }
    }
    let selection = ["firework", "animal", "select"];
    if state.get_str(&selection).is_none_or(|id| id.is_empty()) {
        let (_, id) = default_animal.or_internal("默认兽主装药缺失")?;
        state.set_value(&selection, json!(id))?;
    }
    Ok(unlocks)
}

fn open<'a>(state: &mut PlayerState, package: &'a Package, now: i64) -> RuleResult<Record<'a>> {
    if !entry_unlocked(state) || !passed(state, ENTRY_STAGE) || !available(state, package, now) {
        return Err(RuleError::bad_request("通关 PV-TR-1 后解锁装配工坊"));
    }
    table(package)
}

pub struct FireworkSavePlateSlots {
    pub slots: Vec<PlateSlot>,
}

pub struct FireworkChangeAnimal {
    pub animal: String,
}

pub fn firework_save_plate_slots(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: FireworkSavePlateSlots,
) -> RuleResult {
    let slots = command.slots;
    let state = player.state;
    let config = open(state, package, now)?;
    let max_slots = config
        .table("ConstData")
        .and_then(|row| row.i64("MaxFireworkNum"))
        .and_then(|count| usize::try_from(count).ok())
        .filter(|&count| count > 0)
        .or_internal("装配工坊槽位配置无效")?;
    RuleError::reject_if(slots.len() > max_slots, "烟花设计超出槽位上限")?;
    let plates = definitions(config, "PlateData")?;
    let mut seen = HashSet::new();
    for slot in &slots {
        let plate = plates.records()
            .find(|row| row.str("Key") == Some(slot.id.as_str()))
            .and_then(|entry| entry.table("Value"))
            .or_bad_request("烟花样片不存在")?;
        let valid = plate.require_bool("IsCraft")?
            && (unlocked(state, plate) || state.contains(&["firework", "plate", "unlock", &slot.id]))
            && plate.list("PlateContents").is_some_and(|contents| {
                usize::try_from(slot.idx).is_ok_and(|idx| idx < contents.len())
            });
        RuleError::reject_if(!valid, "样片尚未解锁或旋转角度无效")?;
        RuleError::reject_if(!seen.insert((&slot.id, slot.idx)), "烟花设计含重复样片")?;
    }
    refresh_pending(state, package)?;
    state.set_value(&["firework", "plate", "slots"], json!(slots))?;
    Ok(())
}

pub fn firework_change_animal(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: FireworkChangeAnimal,
) -> RuleResult<FireworkChangeAnimal> {
    let id = &command.animal;
    let state = player.state;
    let config = open(state, package, now)?;
    let animals = definitions(config, "AnimalData")?;
    let available = animals.records()
        .find(|row| row.str("Key") == Some(id.as_str()))
        .and_then(|entry| entry.table("Value"))
        .is_some_and(|row| {
            unlocked(state, row) || state.contains(&["firework", "animal", "unlock", &id])
        });
    RuleError::reject_if(!available, "兽主装药尚未解锁")?;
    refresh_pending(state, package)?;
    state.set_value(&["firework", "animal", "select"], json!(id))?;
    Ok(command)
}
