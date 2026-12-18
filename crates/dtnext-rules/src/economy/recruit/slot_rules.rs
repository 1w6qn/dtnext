use dtnext_data::Package;
use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::BUILDING_TABLE;
use serde::Deserialize;

const NAME: &str = "recruit-slot-rules";
const BUNDLED: &[u8] = include_bytes!("../../../../../data/rule-data/recruit-slot-rules.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    policies: Vec<Policy>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Policy {
    content_hashes: Vec<String>,
    slots: Vec<Gate>,
    #[serde(default, rename = "sources")]
    _sources: Vec<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Gate {
    StagePassed { id: String },
    OfficeCompletedLevel { level: i64 },
}

#[derive(Default)]
pub(super) struct RecruitSlotRules {
    pub(super) slots: Vec<Gate>,
}

fn load(package: &Package, bytes: &[u8]) -> Result<Option<RecruitSlotRules>, String> {
    let config = dtnext_json::from_slice::<Config>(bytes).map_err(|error| error.to_string())?;
    let mut matching = config.policies.into_iter().filter(|policy| {
        policy.content_hashes.iter().any(|hash| hash == &package.content_hash)
    });
    let Some(policy) = matching.next() else { return Ok(None) };
    if matching.next().is_some() {
        return Err("multiple recruitment slot policies match the content package".into());
    }
    let native_slots = package
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|constants| constants.list("NormalGachaUnlockPrice"))
        .map(|slots| slots.len());
    // The prices in this legacy field are not charged; its entries identify the native slots.
    if native_slots != Some(policy.slots.len()) {
        return Err("recruitment policies do not cover the native slot count".into());
    }
    let max_hire_level = package.record(BUILDING_TABLE, "Rooms", "HIRE")
        .and_then(|room| room.list("Phases"))
        .map_or(0, |phases| phases.len());
    for gate in &policy.slots {
        match gate {
            Gate::StagePassed { id } => {
                if package.record(STAGE_TABLE, STAGES_CONTAINER, id).is_none() {
                    return Err(format!("unknown recruitment prerequisite stage: {id}"));
                }
            }
            Gate::OfficeCompletedLevel { level } => {
                if !usize::try_from(*level).is_ok_and(|level| (1..=max_hire_level).contains(&level)) {
                    return Err(format!("invalid recruitment office level: {level}"));
                }
            }
        }
    }
    Ok(Some(RecruitSlotRules { slots: policy.slots }))
}

pub(super) fn rules(package: &Package) -> std::sync::Arc<RecruitSlotRules> {
    package.cached_projection(|| {
        if let Some(bytes) = package.rule_data(NAME) {
            match load(package, bytes) {
                Ok(Some(rules)) => return rules,
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "invalid recruitment slot policy override"),
            }
        }
        match load(package, BUNDLED) {
            Ok(Some(rules)) => rules,
            Ok(None) => RecruitSlotRules::default(),
            Err(error) => {
                tracing::warn!(%error, "invalid bundled recruitment slot policy");
                RecruitSlotRules::default()
            }
        }
    })
}
