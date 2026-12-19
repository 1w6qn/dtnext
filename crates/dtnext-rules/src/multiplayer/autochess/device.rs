use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{Package, Record};
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use serde_json::Value;

use super::chess_pool::ordinal;

const TALENT: i64 = 3;
const TALENT_DATA_ONLY: i64 = 4;

#[derive(Debug, Default)]
pub(super) struct DeviceCatalog {
    characters: BTreeMap<String, CharacterTokens>,
    templates: BTreeMap<String, CharacterTokens>,
    equipment: BTreeMap<String, BTreeMap<i64, EquipTokens>>,
    limits: BTreeMap<String, Vec<usize>>,
    deployment_volumes: BTreeMap<String, u8>,
}

pub(super) struct DeviceAllowance {
    pub capacity: usize,
    pub deployment_volume: usize,
}

#[derive(Debug)]
struct CharacterTokens {
    skill_overrides: Vec<Option<String>>,
    talents: Vec<Vec<TalentToken>>,
}

#[derive(Debug)]
struct TalentToken {
    unlock: (i64, i64),
    potential: i64,
    prefab: Option<String>,
    key: Option<String>,
}

#[derive(Debug, Default)]
struct EquipTokens {
    talents: Vec<Vec<TalentToken>>,
    limit_bonus: BTreeMap<String, i64>,
}

impl DeviceCatalog {
    pub(super) fn load(package: &Package, shared: &Value) -> Self {
        let characters = character_tokens(package, "character_table", "Characters");
        let templates = character_tokens(package, "char_patch_table", "PatchChars");
        let equipment = equip_tokens(package);
        let keys: BTreeSet<_> = characters
            .values()
            .chain(templates.values())
            .flat_map(|character| {
                character
                    .skill_overrides
                    .iter()
                    .filter_map(Option::as_deref)
                    .chain(
                        character
                            .talents
                            .iter()
                            .flatten()
                            .filter_map(|talent| talent.key.as_deref()),
                    )
            })
            .chain(
                equipment
                    .values()
                    .flat_map(|levels| levels.values())
                    .flat_map(|level| {
                        level
                            .talents
                            .iter()
                            .flatten()
                            .filter_map(|talent| talent.key.as_deref())
                    }),
            )
            .collect();
        let limits = keys
            .into_iter()
            .filter(|key| {
                let display_type = &shared["shopStateTokenDict"][*key]["tokenDisplayType"];
                display_type != 1 && display_type != "HIDDEN"
            })
            .filter_map(|key| {
                let row = package
                    .record(CHARACTER_TABLE, CHARS_CONTAINER, key)
                    .or_else(|| package.record("token_table", "Characters", key))?;
                let phases = row.list("Phases")?;
                let values = (0..phases.len())
                    .map(|phase| {
                        phases
                            .table(phase)?
                            .list("AttributesKeyFrames")?
                            .table(0)?
                            .table("Data")?
                            .i64("MaxDeployCount")
                            .and_then(|count| usize::try_from(count).ok())
                    })
                    .map(|limit| limit.unwrap_or_default())
                    .collect();
                Some((key.to_owned(), values))
            })
            .collect();
        Self {
            characters,
            templates,
            equipment,
            limits,
            deployment_volumes: super::season::token_deployment_volumes(package),
        }
    }

    pub(super) fn allowance(&self, slot: &Value, status: &Value) -> Option<DeviceAllowance> {
        let character_id = slot["charId"].as_str()?;
        let template_id = slot["tmplId"].as_str().unwrap_or_default();
        let character = if template_id.is_empty() || template_id == character_id {
            self.characters.get(character_id)?
        } else {
            self.templates.get(template_id)?
        };
        let phase = ordinal(&status["evolvePhase"], "PHASE_").unwrap_or_default();
        let level = status["charLevel"].as_i64().unwrap_or(1);
        let potential = slot["potentialRank"].as_i64().unwrap_or_default();
        let equip = slot["currentEquip"]
            .as_str()
            .and_then(|id| self.equipment.get(id)?.get(&status["equipLevel"].as_i64()?));
        let skill = slot["skillIndex"]
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| character.skill_overrides.get(index))
            .and_then(Option::as_deref);
        let key = skill.or_else(|| {
            // Equipped talents replace matching prefabs and follow the remaining base talents.
            let progress = (phase, level);
            let equipped: Vec<_> = equip
                .into_iter()
                .flat_map(|equip| &equip.talents)
                .filter_map(|talents| active_talent(talents, progress, potential))
                .collect();
            equipped
                .iter()
                .rev()
                .find_map(|talent| talent.key.as_deref())
                .or_else(|| {
                    character
                        .talents
                        .iter()
                        .rev()
                        .filter_map(|talents| active_talent(talents, progress, potential))
                        .filter(|talent| {
                            !equipped.iter().any(|entry| entry.prefab == talent.prefab)
                        })
                        .find_map(|talent| talent.key.as_deref())
                })
        })?;
        let phases = self.limits.get(key)?;
        let phase = usize::try_from(phase)
            .ok()?
            .min(phases.len().checked_sub(1)?);
        let base = *phases.get(phase)?;
        let bonus = equip
            .and_then(|equip| equip.limit_bonus.get(key))
            .copied()
            .unwrap_or_default();
        let limit = base.checked_add_signed(isize::try_from(bonus).ok()?)?;
        (limit > 0).then_some(DeviceAllowance {
            capacity: limit,
            // The official token table describes visibility and summon capacity,
            // not the deployment volume of the native prefab. Only audited
            // values for this content package may grant a zero-slot placement.
            deployment_volume: usize::from(self.deployment_volumes.get(key).copied().unwrap_or(1)),
        })
    }
}

fn character_tokens(
    package: &Package,
    table: &str,
    field: &str,
) -> BTreeMap<String, CharacterTokens> {
    package
        .keys(table, field)
        .into_iter()
        .flatten()
        .filter_map(|key| {
            let row = package.record(table, field, &key)?;
            let skill_overrides = row
                .list("Skills")
                .map(|skills| {
                    (0..skills.len())
                        .map(|index| {
                            skills
                                .table(index)?
                                .str("OverrideTokenKey")
                                .filter(|key| !key.is_empty())
                                .map(str::to_owned)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let talents = row.records("Talents")
                .map(|bundle| {
                    bundle.records("Candidates")
                        .map(|candidate| talent_token(&candidate))
                        .collect()
                })
                .collect();
            Some((
                key,
                CharacterTokens {
                    skill_overrides,
                    talents,
                },
            ))
        })
        .collect()
}

fn equip_tokens(package: &Package) -> BTreeMap<String, BTreeMap<i64, EquipTokens>> {
    package
        .keys("battle_equip_table", "Equips")
        .into_iter()
        .flatten()
        .filter_map(|key| {
            let row = package.record("battle_equip_table", "Equips", &key)?;
            let phases: BTreeMap<_, _> = row.records("Phases")
                .filter_map(|phase| {
                    let level = phase.i64("EquipLevel")?;
                    let mut equip = EquipTokens::default();
                    for part in phase.records("Parts").filter(|part| {
                        matches!(part.i64("Target"), Some(TALENT | TALENT_DATA_ONLY))
                            && !part.bool("IsToken").unwrap_or_default()
                            && part.str("ValidInGameTag").is_none_or(str::is_empty)
                            && part.str("ValidInMapTag").is_none_or(str::is_empty)
                    }) {
                        let Some(bundle) = part.table("AddOrOverrideTalentDataBundle") else {
                            continue;
                        };
                        equip.talents.push(
                            bundle.records("Candidates")
                                .filter(|candidate| {
                                    candidate
                                        .list("ValidModeIndices")
                                        .is_none_or(|modes| modes.is_empty())
                                })
                                .map(|candidate| talent_token(&candidate))
                                .collect(),
                        );
                    }
                    for entry in phase.records("TokenAttributeBlackboard") {
                        let Some(key) = entry.str("Key") else {
                            continue;
                        };
                        if let Some(bonus) = entry.records("Value")
                            .find(|attribute| attribute.str("Key") == Some("max_deploy_count"))
                            .and_then(|attribute| attribute.f32("Value"))
                        {
                            equip.limit_bonus.insert(key.to_owned(), bonus as i64);
                        }
                    }
                    (!equip.talents.is_empty() || !equip.limit_bonus.is_empty())
                        .then_some((level, equip))
                })
                .collect();
            (!phases.is_empty()).then_some((key, phases))
        })
        .collect()
}

fn talent_token(row: &Record<'_>) -> TalentToken {
    let unlock = row.table("UnlockCondition");
    TalentToken {
        unlock: (
            unlock
                .as_ref()
                .and_then(|row| row.i64("Phase"))
                .unwrap_or_default(),
            unlock
                .as_ref()
                .and_then(|row| row.i64("Level"))
                .unwrap_or(1),
        ),
        potential: row.i64("RequiredPotentialRank").unwrap_or_default(),
        prefab: row.str("PrefabKey").map(str::to_owned),
        key: row
            .str("TokenKey")
            .filter(|key| !key.is_empty())
            .map(str::to_owned),
    }
}

fn active_talent(
    talents: &[TalentToken],
    progress: (i64, i64),
    potential: i64,
) -> Option<&TalentToken> {
    talents
        .iter()
        .filter(|talent| talent.unlock <= progress && talent.potential <= potential)
        .max_by_key(|talent| (talent.unlock, talent.potential))
}
