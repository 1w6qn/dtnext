use super::*;

const MAX_ENCOUNTER: usize = 10;

#[derive(Clone, Copy)]
pub(super) struct Effect {
    pub(super) summon: bool,
    rarity: Option<i64>,
    alter_only: bool,
    trait_mask: u32,
    pub(super) uses: i64,
}

pub(super) fn item_effect(content: &Content<'_>, id: i64) -> RuleResult<Option<Effect>> {
    let row = some_or!(
        int_value(content.module, "ItemEffectData", id),
        return Ok(None)
    );
    let summon = match row.str("Buff") {
        Some("arkdex_change_creature") => false,
        Some("arkdex_summon_creature" | "arkdex_summon_trait") => true,
        _ => {
            return Err(RuleError::internal(format!(
                "Unknown ArkDex effect for item {id}"
            )))
        }
    };
    let mut effect = Effect {
        summon,
        rarity: None,
        alter_only: false,
        trait_mask: 0,
        uses: 1,
    };
    for pair in row.records("Blackboard") {
        match pair.str("Key") {
            Some("count") => effect.uses = pair.require_f32("Value")? as i64,
            Some("trait_mask") => effect.trait_mask = pair.require_f32("Value")? as u32,
            Some("id") => match pair.str("ValueStr") {
                Some("pool_item_2") => effect.rarity = Some(1),
                Some("pool_item_3") => effect.rarity = Some(2),
                Some("pool_item_4") => effect.rarity = Some(3),
                Some("pool_item_alter") => effect.alter_only = true,
                _ => {
                    return Err(RuleError::internal(format!(
                        "Unknown ArkDex rarity pool for item {id}"
                    )))
                }
            },
            _ => {}
        }
    }
    if effect.uses <= 0 || (effect.rarity.is_none() && !effect.alter_only && effect.trait_mask == 0)
    {
        return Err(RuleError::internal(format!(
            "Incomplete ArkDex effect for item {id}"
        )));
    }
    Ok(Some(effect))
}

pub(super) fn capture_map(map: i64) -> RuleResult<(&'static str, &'static str)> {
    match map {
        -820616879 => Ok(("密林外沿", "act1arkhub_13")),
        -820813487 => Ok(("晦光林地", "act1arkhub_14")),
        PROTECTED_MAP => Ok(("奇生保护区", "act1arkhub_15")),
        _ => Err(RuleError::bad_request("Unknown ArkDex capture mapId")),
    }
}

#[derive(Clone, Copy)]
struct Candidate {
    template_id: i64,
    rarity: i64,
    active: bool,
    alter_of: Option<i64>,
}

impl Candidate {
    fn weight(self) -> usize {
        let base = if self.rarity == 3 { 3 } else { 10 };
        // 内容表仅提供活动频繁标记，沿用本服的双倍权重。
        if self.active {
            2 * base
        } else {
            base
        }
    }
}

fn candidates(
    content: &Content<'_>,
    map_id: i64,
    habitat: &str,
    now: i64,
    effect: Option<Effect>,
) -> RuleResult<Vec<Candidate>> {
    let rarity = effect.and_then(|effect| effect.rarity);
    let alter_only = effect.is_some_and(|effect| effect.alter_only);
    let definitions: BTreeMap<_, _> = values(content.module, "CreatureData")
        .filter_map(|row| Some((row.i64("CreatureNumId")?, row)))
        .collect();
    RuleError::internal_if(
        definitions.is_empty(),
        "Missing ArkDex creature definitions",
    )?;
    let alter_base: BTreeMap<_, _> = definitions
        .iter()
        .filter_map(|(&base, record)| {
            let alter = record.i64("AlterNumId")?;
            (alter > 0).then_some((alter, base))
        })
        .collect();
    let mut pool = Vec::new();
    for (&template_id, row) in &definitions {
        let level = row.require_i64("Rarity")?;
        if !(1..=3).contains(&level)
            || (level == 3 && map_id != PROTECTED_MAP && rarity != Some(3) && !alter_only)
            || rarity.is_some_and(|rarity| rarity != level)
            || (alter_only && !alter_base.contains_key(&template_id))
            || !row
                .str("ObtainApproach")
                .is_some_and(|text| text.contains(habitat))
        {
            continue;
        }
        pool.push(Candidate {
            template_id,
            rarity: level,
            active: now >= PHASE_TWO && row.require_bool("UpWeightTagIsShow")?,
            alter_of: alter_base.get(&template_id).copied(),
        });
    }
    Ok(pool)
}

fn available_traits(content: &Content<'_>) -> RuleResult<u32> {
    let mut mask = 0;
    for row in content.module.records("TraitData") {
        mask |= row
            .i64("Key")
            .and_then(|key| u32::try_from(key).ok())
            .and_then(|bit| 1_u32.checked_shl(bit))
            .or_internal("奇象特性位序无效")?;
    }
    RuleError::internal_if(mask == 0, "缺少奇象特性配置")?;
    Ok(mask)
}

fn random_persona(rng: &mut SeededRng, allowed: u32) -> u32 {
    let choices: Vec<_> = (0..32)
        .map(|bit| 1_u32 << bit)
        .filter(|bit| allowed & bit != 0)
        .collect();
    choices[random_index(rng, choices.len())]
}

pub(super) fn create(
    dex: &mut Dex,
    content: &Content<'_>,
    args: &Value,
    now: i64,
    uid: &str,
    effect: Option<Effect>,
) -> RuleResult<Option<Encounter>> {
    let map_id = integer(args, "mapId")?;
    let (habitat, stage) = capture_map(map_id)?;
    let bag_limit = content.limit("ArkdexCreatureBagMaxNum")?;
    let summon = effect.is_some_and(|effect| effect.summon);
    let pool = candidates(content, map_id, habitat, now, effect)?;
    if pool.is_empty() {
        return Ok(None);
    }
    let trait_bits = available_traits(content)?;
    let mask = effect.map_or(0, |effect| effect.trait_mask) & trait_bits;
    let mut rng = request_rng(args, now, dex.sequence, uid)?;
    let count = if summon {
        1
    } else {
        1 + random_index(&mut rng, MAX_ENCOUNTER)
    };
    let mut encounters = Vec::with_capacity(count);
    let mut species = Vec::with_capacity(count);
    for index in 0..count {
        let candidate = weighted(
            &mut rng,
            pool.iter().copied().map(|entry| (entry.weight(), entry)),
        )
        .or_internal("Empty ArkDex encounter pool")?;
        let allowed = if index == 0 && mask != 0 {
            mask
        } else {
            trait_bits
        };
        let persona = random_persona(&mut rng, allowed);
        let Candidate {
            template_id,
            rarity,
            active,
            alter_of,
        } = candidate;
        encounters.push(Creature {
            unique_id: dex.next_creature_id()?,
            template_id,
            persona,
            rarity,
            liked: false,
            gain_time: 0,
            source: String::new(),
        });
        species.push(Species {
            template_id,
            rarity,
            alter_of,
            active,
            personas: BTreeSet::from([persona]),
            caught_count: 0,
        });
    }
    Ok(Some(Encounter {
        map_id,
        area_id: args["areaId"].as_i64(),
        guide: false,
        stage_id: stage.to_owned(),
        capture_type: if summon {
            CAPTURE_PHEROMONE
        } else {
            CAPTURE_STANDARD
        },
        battle_id: None,
        creatures: encounters,
        species,
        uses_lure: effect.is_some_and(|effect| !effect.summon),
        bag_limit,
        pheromone: None,
    }))
}

pub(super) fn lure_effect(dex: &Dex, content: &Content<'_>) -> RuleResult<Option<Effect>> {
    dex.active_lure
        .as_ref()
        .map(|lure| {
            item_effect(content, lure.item_id)?
                .filter(|effect| !effect.summon)
                .or_internal("生效的奇象诱引剂缺少内容包定义")
        })
        .transpose()
}

impl Content<'_> {
    pub(super) fn species(&self, template_id: i64, persona: u32, now: i64) -> RuleResult<Species> {
        let row = int_value(self.module, "CreatureData", template_id)
            .or_internal("奇象生物缺少内容包定义")?;
        Ok(Species {
            template_id,
            rarity: row.require_i64("Rarity")?,
            alter_of: values(self.module, "CreatureData")
                .find(|base| base.i64("AlterNumId") == Some(template_id))
                .and_then(|base| base.i64("CreatureNumId")),
            active: now >= PHASE_TWO && row.require_bool("UpWeightTagIsShow")?,
            personas: BTreeSet::from([persona]),
            caught_count: 0,
        })
    }
}

pub(super) fn from_pheromone(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    pheromone: Pheromone,
) -> RuleResult<Encounter> {
    let (_, stage) = capture_map(pheromone.map_id)?;
    let species = content.species(pheromone.template_id, pheromone.persona, now)?;
    Ok(Encounter {
        map_id: pheromone.map_id,
        area_id: None,
        guide: false,
        stage_id: stage.to_owned(),
        capture_type: CAPTURE_PHEROMONE,
        battle_id: None,
        creatures: vec![Creature {
            unique_id: dex.next_creature_id()?,
            template_id: species.template_id,
            persona: pheromone.persona,
            rarity: species.rarity,
            liked: false,
            gain_time: 0,
            source: String::new(),
        }],
        species: vec![species],
        uses_lure: false,
        bag_limit: content.limit("ArkdexCreatureBagMaxNum")?,
        pheromone: Some(pheromone),
    })
}
