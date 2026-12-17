//! Request-bound state for the local squad editor.
use std::{collections::HashSet, path::PathBuf};
use serde_json::Value;

pub(super) const SIZE: usize = 12;
pub(super) type Members = [Option<u64>; SIZE];

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Scope {
    pub(super) slot: String,
    pub(super) package: Option<PathBuf>,
    pub(super) pid: u32,
    pub(super) port: u16,
    pub(super) work: PathBuf,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Review {
    Conflict,
    Unconfirmed,
    Original,
    Different,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Edit,
    Sending,
    Review(Review),
    Checking(Review),
}

pub(super) struct Draft {
    pub(super) scope: Scope,
    pub(super) id: String,
    pub(super) original: Members,
    pub(super) slots: Members,
    pub(super) active: Option<usize>,
    pub(super) serial: u64,
    pub(super) phase: Phase,
}

pub(super) enum Answer {
    Stale,
    Review { observed: Option<Members> },
    Saved(Members),
    Matches(Members),
}

pub(super) fn valid_squad_id(id: &str) -> bool {
    id.parse::<i32>().is_ok_and(|i| i >= 0 && i.to_string() == id)
}

pub(super) fn valid_instance(id: u64) -> bool {
    id > 0 && i32::try_from(id).is_ok()
}

fn parse_slots(slots: &Value, full: bool) -> Option<Members> {
    let slots = slots.as_array()?;
    if slots.len() > SIZE || (full && slots.len() != SIZE) { return None; }
    let mut result = [None; SIZE];
    for (index, slot) in slots.iter().enumerate() {
        if !slot.is_null() {
            result[index] = Some(slot.as_object()?.get("charInstId")?.as_u64().filter(|id| valid_instance(*id))?);
        }
    }
    Some(result)
}

impl Draft {
    pub(super) fn new(scope: Scope, id: String, original: &[Option<u64>], serial: u64) -> Option<Self> {
        if !valid_squad_id(&id)
            || original.len() > SIZE
            || !original.iter().flatten().all(|id| valid_instance(*id))
        {
            return None;
        }
        let mut padded = [None; SIZE];
        padded[..original.len()].copy_from_slice(original);
        Some(Self { scope, id, original: padded, slots: padded, active: None, serial, phase: Phase::Edit })
    }

    pub(super) fn dirty(&self) -> bool {
        self.original != self.slots
    }

    pub(super) fn blocks_exit(&self) -> bool {
        self.dirty() || self.phase != Phase::Edit
    }

    pub(super) fn can_save(&self) -> bool {
        matches!(self.phase, Phase::Edit | Phase::Review(Review::Original))
            && self.active.is_none()
            && self.dirty()
            && self.slots.iter().flatten().all(|id| valid_instance(*id))
            && self.slots.iter().flatten().collect::<HashSet<_>>().len() == self.slots.iter().flatten().count()
    }

    pub(super) fn choose(&mut self, serial: u64, instance: Option<u64>) -> bool {
        if self.phase != Phase::Edit || instance.is_some_and(|id| !valid_instance(id)) {
            return false;
        }
        let Some(index) = self.active.take() else { return false };
        if let Some(prior) = instance.and_then(|id| self.slots.iter().position(|slot| *slot == Some(id))) {
            self.slots.swap(prior, index);
        } else {
            self.slots[index] = instance;
        }
        self.serial = serial;
        true
    }

    pub(super) fn answer(&mut self, scope: &Scope, value: &Value) -> Answer {
        if &self.scope != scope
            || value["requestId"].as_str() != Some(self.serial.to_string().as_str())
            || value["squadId"].as_str() != Some(self.id.as_str())
        { return Answer::Stale; }
        match self.phase {
            Phase::Sending => {
                if value["outcome"] == "conflict" {
                    self.phase = Phase::Review(Review::Conflict);
                } else if value["outcome"] == "saved"
                    && value["data"]["squadId"].as_u64().is_some_and(|id| id.to_string() == self.id)
                    // A dirty proposal with the expected-members CAS cannot be a server no-op.
                    && value["data"]["changed"].as_bool() == Some(true)
                    && parse_slots(&value["data"]["slots"], true) == Some(self.slots)
                {
                    self.phase = Phase::Edit;
                    return Answer::Saved(self.slots);
                } else {
                    self.phase = Phase::Review(Review::Unconfirmed);
                }
                Answer::Review { observed: None }
            }
            Phase::Checking(prior) => {
                let Some(actual) = (value["outcome"] == "read")
                    .then(|| parse_slots(&value["data"], false)).flatten()
                else {
                    self.phase = Phase::Review(if prior == Review::Original { Review::Unconfirmed } else { prior });
                    return Answer::Review { observed: None };
                };
                if actual == self.slots {
                    self.phase = Phase::Edit;
                    return Answer::Matches(actual);
                }
                self.phase = Phase::Review(if actual == self.original { Review::Original } else { Review::Different });
                Answer::Review { observed: Some(actual) }
            }
            _ => Answer::Stale,
        }
    }

    pub(super) fn unanswered(&mut self) -> bool {
        let next = match self.phase {
            Phase::Sending | Phase::Checking(Review::Original) => Review::Unconfirmed,
            Phase::Checking(prior) => prior,
            _ => return false,
        };
        self.phase = Phase::Review(next);
        true
    }
}