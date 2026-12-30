use crate::{
    map::Facing,
    roster::{Member, Module, equivalent_points},
};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Package, Record, record::JsonFormat};
use dtnext_rules_core::{character, equipment};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize)]
pub(crate) struct Presets<'a> {
    #[serde(skip)]
    pub device_rows: Vec<Record<'a>>,
    #[serde(skip)]
    pub device_card_rows: Vec<Record<'a>>,
    pub source: &'static str,
    pub predefined: bool,
    pub training: bool,
    pub fixed: bool,
    pub input_cards_deleted: bool,
    pub selectable: bool,
    pub character_cards: Vec<Preset>,
    pub character_insts: Vec<Preset>,
    pub token_cards: Vec<Preset>,
    pub token_insts: Vec<Preset>,
    pub gaps: BTreeSet<String>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Position {
    pub row: i16,
    pub col: i16,
    pub direction: i64,
    pub facing: Option<Facing>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Preset {
    pub id: String,
    pub hidden: bool,
    pub scheduled: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub on_signal: bool,
    pub alias: Option<String>,
    #[serde(skip)]
    key: String,
    pub position: Option<Position>,
    pub skill_index: i64,
    pub main_skill_lvl: i64,
    pub skill_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unresolved_skill_ids: Vec<String>,
    pub sp: Option<Value>,
    pub member: Option<Member>,
    // 保留关卡原值，包括信赖档位、装置初始数量、模组及覆盖项。派生字段不代替原配置。
    pub raw: Value,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub source_notes: BTreeSet<String>,
    pub gaps: BTreeSet<String>,
}

impl Presets<'_> {
    pub(crate) fn is_empty(&self) -> bool {
        !self.fixed
            && !self.selectable
            && self.character_cards.is_empty()
            && self.character_insts.is_empty()
            && self.token_cards.is_empty()
            && self.token_insts.is_empty()
    }

    pub(crate) fn members(&self) -> Result<Vec<(&str, &Member)>> {
        ensure!(
            !self.fixed || !self.selectable || self.character_cards.is_empty(),
            "predefined_card_selection_required"
        );
        let mut seen = BTreeMap::<&str, &Preset>::new();
        let mut result = Vec::new();
        for unit in self
            .character_cards
            .iter()
            .filter(|p| self.fixed || p.scheduled)
            .chain(&self.character_insts)
            .filter(|unit| unit.available())
        {
            let member = unit.member.as_ref().with_context(|| {
                format!("predefined_member_unresolved:{}:{:?}", unit.id, unit.gaps)
            })?;
            let base = character::base_char_id(&member.id);
            if let Some(&first) = seen.get(base) {
                // 同名预置可在不同位置同时存在，别名分别绑定各自的养成、技能和撤离指令。
                ensure!(
                    first.id == unit.id
                        && self.distinct_placement(first)
                        && self.distinct_placement(unit),
                    "duplicate_predefined_member:{}",
                    member.id
                );
            }
            seen.insert(base, unit);
            result.push((unit.key(), member));
        }
        Ok(result)
    }

    fn distinct_placement(&self, unit: &Preset) -> bool {
        let (Some(alias), Some(pos)) = (unit.alias.as_deref(), unit.position) else {
            return false;
        };
        (!unit.hidden || unit.scheduled)
            && pos.facing.is_some()
            && self
                .character_insts
                .iter()
                .chain(&self.character_cards)
                .chain(&self.token_insts)
                .chain(&self.token_cards)
                .filter(|p| p.key() == alias)
                .count()
                == 1
    }
}

pub(crate) fn read<'a>(
    pkg: &Package,
    row: Record<'a>,
    difficulty: i64,
    predefined: bool,
) -> Result<Presets<'a>> {
    let options = row.table("Options").context("missing_options")?;
    let hard = difficulty == 2;
    let flag = if hard {
        "IsHardTrainingLevel"
    } else {
        "IsTrainingLevel"
    };
    let training = options.bool(flag).context("missing_training_flag")?;
    // LoadComposeHardPredefine 只从困难训练表替换干员卡。装置卡及两种场上实例仍取普通表。
    let compose = hard && training && row.has("HardPredefines");
    let mut switches = BTreeMap::new();
    let mut input_cards_deleted = false;
    let mut hidden_deck = false;
    for rune in row
        .records("Runes")
        .filter(|r| r.i64("DifficultyMask").unwrap_or_default() & difficulty != 0)
    {
        match rune.str("Key") {
            Some("level_input_card_delete") => {
                ensure!(
                    !input_cards_deleted
                        && rune.i64("ProfessionMask") == Some(1023)
                        && rune.i64("BuildableMask") == Some(3)
                        && rune
                            .table_list_or_empty("Blackboard")
                            .is_some_and(|b| b.is_empty()),
                    "unsupported_input_card_delete"
                );
                input_cards_deleted = true;
                continue;
            }
            Some("level_deck_cards_enable") => {
                // LDeckCardsEnable 只按别名设置非预置卡的 isHidden，空表隐藏全部自带卡。
                ensure!(
                    !hidden_deck
                        && rune.i64("ProfessionMask") == Some(1023)
                        && rune.i64("BuildableMask") == Some(3)
                        && rune
                            .table_list_or_empty("Blackboard")
                            .is_some_and(|b| b.is_empty()),
                    "unsupported_deck_card_selection"
                );
                hidden_deck = true;
                continue;
            }
            Some("level_predefines_enable") => {}
            _ => continue,
        }
        let mut entries = 0;
        for value in rune.records("Blackboard") {
            entries += 1;
            let key = value
                .nonempty_str("Key")
                .context("missing_predefined_alias")?;
            let enabled = match value.f32("Value") {
                Some(0.) => false,
                Some(1.) => true,
                _ => bail!("invalid_predefined_switch:{key}"),
            };
            ensure!(
                value.nonempty_str("ValueStr").is_none() && switches.insert(key, enabled).is_none(),
                "ambiguous_predefined_switch:{key}"
            );
        }
        ensure!(entries != 0, "empty_predefined_switch");
    }
    let mut matched = BTreeSet::new();
    let activations: BTreeSet<_> = row
        .records("Waves")
        .flat_map(|w| w.records("Fragments"))
        .flat_map(|f| f.records("Actions"))
        .filter(|a| a.i64("ActionType") == Some(6))
        .filter(|a| !input_cards_deleted || a.bool("ManagedByScheduler") == Some(true))
        .filter_map(|a| a.nonempty_str("Key"))
        .collect();
    let selectable = options
        .bool("IsPredefinedCardsSelectable")
        .context("missing_predefined_selection_flag")?;
    let mut result = Presets {
        device_rows: Vec::new(),
        device_card_rows: Vec::new(),
        source: if compose {
            "HardPredefines+Predefines"
        } else {
            "Predefines"
        },
        predefined,
        training,
        fixed: predefined || training || input_cards_deleted || hidden_deck,
        input_cards_deleted,
        selectable,
        character_cards: Vec::new(),
        character_insts: Vec::new(),
        token_cards: Vec::new(),
        token_insts: Vec::new(),
        gaps: BTreeSet::new(),
    };
    if row.has("Predefines") || compose {
        for (group, operator, placed, output) in [
            ("CharacterCards", true, false, &mut result.character_cards),
            ("CharacterInsts", true, true, &mut result.character_insts),
            ("TokenCards", false, false, &mut result.token_cards),
            ("TokenInsts", false, true, &mut result.token_insts),
        ] {
            let selected = if compose && group == "CharacterCards" {
                "HardPredefines"
            } else {
                "Predefines"
            };
            let data = row.table(selected).context("invalid_predefines")?;
            let list = data
                .table_list_or_empty(group)
                .with_context(|| format!("invalid_predefined_group:{group}"))?;
            for index in 0..list.len() {
                let item = list.table(index).context("missing_predefined_unit")?;
                let mut unit = Preset::read(pkg, item, operator, placed)
                    .with_context(|| format!("{selected}.{group}[{index}]"))?;
                if placed
                    && let Some(alias) = item.nonempty_str("Alias")
                    && let Some(&enabled) = switches.get(alias)
                {
                    ensure!(matched.insert(alias), "ambiguous_predefined_alias:{alias}");
                    unit.hidden = !enabled;
                }
                if !operator {
                    if placed {
                        result.device_rows.push(item);
                    } else {
                        result.device_card_rows.push(item);
                    }
                }
                unit.scheduled = operator && unit.hidden && activations.contains(unit.key());
                if unit.available() {
                    for gap in &unit.gaps {
                        result.gaps.insert(format!("predefined:{}:{gap}", unit.id));
                    }
                }
                output.push(unit);
            }
        }
    }
    ensure!(
        matched.len() == switches.len(),
        "unresolved_predefined_alias"
    );
    if input_cards_deleted {
        // 原生词条先清空输入阵容，关卡指定的隐藏干员卡再由波次逐张解锁。
        ensure!(
            !result.selectable
                && result.character_insts.is_empty()
                && result.token_insts.is_empty()
                && result.token_cards.is_empty()
                && !result.character_cards.is_empty()
                && result
                    .character_cards
                    .iter()
                    .all(|p| p.hidden && p.scheduled),
            "unsupported_input_card_schedule"
        );
    }
    if !matched.is_empty() {
        result
            .gaps
            .insert("predefined_visibility_by_alias_unverified".into());
    }
    if result.character_insts.iter().any(Preset::available) {
        result.gaps.insert("predeployed_cost_unverified".into());
    }
    if !result.fixed && result.character_cards.iter().any(|p| !p.hidden) {
        result
            .gaps
            .insert("additional_predefined_cards_unresolved".into());
    }
    if result.fixed
        && !result
            .character_cards
            .iter()
            .chain(&result.character_insts)
            .any(Preset::available)
    {
        result
            .gaps
            .insert("fixed_roster_without_visible_operators".into());
    }
    Ok(result)
}

impl Preset {
    pub(crate) fn key(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.key)
    }
    pub(crate) fn available(&self) -> bool {
        !self.hidden || self.scheduled || self.on_signal
    }
    fn read(pkg: &Package, row: Record<'_>, operator: bool, placed: bool) -> Result<Self> {
        let inst = row.table("Inst").context("missing_predefined_instance")?;
        let key = inst
            .nonempty_str("CharacterKey")
            .context("missing_predefined_id")?;
        let id = row.nonempty_str("TmplId").unwrap_or(key);
        let mut unit = Self {
            id: id.into(),
            scheduled: false,
            on_signal: false,
            key: key.to_owned(),
            hidden: row
                .bool("Hidden")
                .context("missing_predefined_visibility")?,
            alias: row.nonempty_str("Alias").map(str::to_owned),
            position: None,
            skill_index: row.i64("SkillIndex").context("missing_skill_index")?,
            main_skill_lvl: row
                .i64("MainSkillLvl")
                .context("missing_main_skill_level")?,
            skill_id: None,
            unresolved_skill_ids: Vec::new(),
            sp: None,
            member: None,
            raw: JsonFormat::Strict
                .record(row)
                .context("invalid_predefined_unit")?,
            source_notes: BTreeSet::new(),
            gaps: BTreeSet::new(),
        };
        if placed {
            let pos = row
                .table("Position")
                .context("missing_predefined_position")?;
            let direction = row
                .i64("Direction")
                .context("missing_predefined_direction")?;
            let facing = match pkg.enum_name("enum__Torappu_SharedConsts_Direction", direction) {
                Some("UP") => Some(Facing::Up),
                Some("RIGHT") => Some(Facing::Right),
                Some("DOWN") => Some(Facing::Down),
                Some("LEFT") => Some(Facing::Left),
                _ => {
                    unit.gaps.insert(format!("unknown_direction:{direction}"));
                    None
                }
            };
            unit.position = Some(Position {
                row: pos
                    .i64("Row")
                    .context("missing_predefined_row")?
                    .try_into()?,
                col: pos
                    .i64("Col")
                    .context("missing_predefined_col")?
                    .try_into()?,
                direction,
                facing,
            });
        }
        let Some(definition) = pkg.character_or_patch(id) else {
            unit.gaps.insert("missing_character_definition".into());
            return Ok(unit);
        };
        let selected_rank = match unit.skill(pkg, definition, operator) {
            Ok(rank) => rank,
            Err(err) => {
                unit.gaps.insert(format!("{err:#}"));
                None
            }
        };
        if operator {
            let overrides = row
                .table_list_or_empty("OverrideSkillBlackboard")
                .context("invalid_predefined_override")?;
            for field in ["MasterInfos", "OverrideTalents"] {
                if !row
                    .table_list_or_empty(field)
                    .context("invalid_predefined_override")?
                    .is_empty()
                {
                    unit.gaps.insert(format!("unsupported_override:{field}"));
                }
            }
            if character::base_char_id(id) != character::base_char_id(key) {
                unit.gaps.insert(format!("template_mismatch:{key}"));
            }
            if inst.i64("PlayerInstId") != Some(0) {
                unit.gaps.insert("player_instance_required".into());
            }
            if unit.gaps.is_empty() {
                match unit.bind(pkg, definition, row, inst, selected_rank) {
                    Ok(mut member) => {
                        // 不把原版技能当作关卡覆盖后的技能。原键值和所选技能信息保留在预置摘要。
                        if !overrides.is_empty() {
                            member.skill = None;
                            member.skill_level = None;
                        }
                        unit.member = Some(member);
                    }
                    Err(err) => {
                        unit.gaps.insert(format!("{err:#}"));
                    }
                }
            }
            if !overrides.is_empty() {
                unit.gaps
                    .insert("unsupported_override:OverrideSkillBlackboard".into());
                for item in overrides.records() {
                    let key = item.nonempty_str("Key").unwrap_or("unknown");
                    unit.gaps
                        .insert(format!("predefined_skill_omitted:override:{key}"));
                }
            }
        }
        Ok(unit)
    }

    fn skill(
        &mut self,
        pkg: &Package,
        definition: Record<'_>,
        operator: bool,
    ) -> Result<Option<u8>> {
        // BattleDataConverter 对负索引保留 SkillData.CreateInvalid，MainSkillLvl 不决定槽位。
        if operator && self.skill_index < 0 {
            if definition.records("Skills").next().is_some() {
                self.source_notes
                    .insert(format!("no_selected_skill:index:{}", self.skill_index));
            }
            return Ok(None);
        }
        let slots = definition
            .table_list_or_empty("Skills")
            .context("missing_skill_slots")?;
        if self.skill_index == -1 {
            if slots.is_empty() {
                return Ok(None);
            }
            // 破坏型障碍的占路和受击来自装置本体。-1 保持未选技能，不补填槽位。
            if crate::rules::obstacle::supported(&self.id)
                && crate::rules::obstacle::passive(pkg, &self.id, definition, self.main_skill_lvl)
                    .is_ok()
            {
                return Ok(None);
            }
            // 装置拥有唯一技能也不代表关卡选用了它。
            self.unresolved_skill_ids = (0..slots.len())
                .filter_map(|i| slots.table(i)?.nonempty_str("SkillId").map(str::to_owned))
                .collect();
            bail!("unresolved_skill_index:-1");
        }
        let index = usize::try_from(self.skill_index)
            .with_context(|| format!("invalid_skill_index:{}", self.skill_index))?;
        let slot = slots
            .table(index)
            .with_context(|| format!("unbound_skill_index:{}", self.skill_index))?;
        let id = slot
            .nonempty_str("SkillId")
            .with_context(|| format!("unbound_skill_index:{}", self.skill_index))?;
        self.skill_id = Some(id.into());
        let rank = usize::try_from(self.main_skill_lvl)
            .ok()
            .and_then(|v| v.checked_sub(1))
            .context("invalid_main_skill_level")?;
        let levels = pkg
            .skill(id)
            .and_then(|skill| skill.list("Levels"))
            .filter(|levels| !levels.is_empty())
            .with_context(|| format!("missing_skill_level:{id}:{}", self.main_skill_lvl))?;
        // 2.8.01 的 SkillDataBundle 保留传入等级，取数时夹到 Levels 范围内。
        // 无专精表的 MainSkill 仅核验初始解锁条件。装置和含专精表的越界配置另行判断。
        let selected = if operator
            && rank >= levels.len()
            && pkg
                .release
                .as_ref()
                .and_then(|r| r.client_version.as_deref())
                == Some("2.8.01")
            && slot
                .table_list_or_empty("SpecializeLevelUpData")
                .is_some_and(|v| v.is_empty())
        {
            self.source_notes.insert(format!(
                "skill_rank_from_stage:{}:data_level:{}",
                self.main_skill_lvl,
                levels.len()
            ));
            levels.len() - 1
        } else {
            rank
        };
        let level = levels
            .table(selected)
            .with_context(|| format!("missing_skill_level:{id}:{}", self.main_skill_lvl))?;
        let sp = level.table("SpData").context("missing_skill_sp_data")?;
        self.sp = Some(
            JsonFormat::Strict
                .record(sp)
                .context("invalid_skill_sp_data")?,
        );
        if operator {
            Ok(Some((selected + 1).try_into()?))
        } else {
            Ok(None)
        }
    }

    fn bind(
        &mut self,
        pkg: &Package,
        definition: Record<'_>,
        row: Record<'_>,
        inst: Record<'_>,
        selected_rank: Option<u8>,
    ) -> Result<Member> {
        // 关卡可以指派不可招募的临时干员，装置和召唤物仍不能进入干员阵容。
        ensure!(
            self.id.starts_with("char_")
                && character::record_profession(pkg, &definition)
                    .and_then(character::OperatorProfession::by_code)
                    .is_some(),
            "unavailable_predefined_operator"
        );
        let (skill, skill_level) = if let Some(rank) = selected_rank {
            ensure!(
                (0..=2).contains(&self.skill_index) && (1..=10).contains(&self.main_skill_lvl),
                "invalid_predefined_skill"
            );
            (Some(self.skill_index as u8 + 1), Some(rank))
        } else {
            (None, None)
        };
        let modules = row
            .table_list_or_empty("UniEquipIds")
            .context("invalid_predefined_modules")?;
        let (module, required) = match modules.len() {
            0 => (None, None),
            1 => {
                let m = modules.table(0).context("invalid_predefined_module")?;
                let key = m.nonempty_str("Key").context("missing_module_id")?;
                let level = m.i64("Level").context("missing_module_level")?.try_into()?;
                let module = Module {
                    id: key.into(),
                    level,
                };
                let (info, entry) =
                    equipment::lookup(pkg, key).context("unknown_predefined_module")?;
                ensure!(info.template_id == self.id, "predefined_module_mismatch");
                let required = if module.advanced(pkg)? {
                    let rank = level.to_string();
                    Some(
                        entry
                            .records("UnlockFavors")
                            .find(|r| r.str("Key") == Some(rank.as_str()))
                            .and_then(|r| u32::try_from(r.i64("Value")?).ok())
                            .context("missing_module_favor_requirement")?,
                    )
                } else {
                    None
                };
                (Some(module), required)
            }
            _ => bail!("multiple_predefined_modules"),
        };
        let phase = inst
            .i64("FavorBattlePhase")
            .context("missing_favor_phase")?;
        // 预置模组的 CheckEquipValid 只按等级和精英阶段验证，不能为了玩家解锁条件提高关卡信赖。
        let favor_points = equivalent_points(pkg, phase, None)?;
        if let Some(required) = required.filter(|&n| n > favor_points) {
            self.source_notes.insert(format!(
                "module_favor_from_stage:{favor_points}:player_requirement:{required}"
            ));
        }
        let member = Member {
            id: self.id.clone(),
            phase: inst.i64("Phase").context("missing_phase")?.try_into()?,
            level: inst.i64("Level").context("missing_level")?.try_into()?,
            potential_rank: Some(
                inst.i64("PotentialRank")
                    .context("missing_potential")?
                    .try_into()?,
            ),
            favor_points: Some(favor_points),
            module,
            skill,
            skill_level,
        };
        self.training_notes(definition, &member);
        Ok(member)
    }

    // 关卡直接给出战斗参数，玩家养成上限只用于解释差异，不改写预置实例或真实技能等级。
    fn training_notes(&mut self, definition: Record<'_>, member: &Member) {
        let grade = (i64::from(member.phase), i64::from(member.level));
        if let Some(phase) = definition
            .list("Phases")
            .and_then(|v| v.table(usize::from(member.phase)))
        {
            let mut levels = phase
                .records("AttributesKeyFrames")
                .filter_map(|frame| frame.i64("Level"));
            if let Some(first) = levels.next() {
                let last = levels.last().unwrap_or(first);
                if grade.1 < first || grade.1 > last {
                    let bound = if grade.1 < first { first } else { last };
                    self.source_notes.insert(format!(
                        "attribute_level:{}:endpoint_keyframe:{bound}",
                        grade.1
                    ));
                }
            }
        }
        if let Some(rank) = member.potential_rank {
            let entries = definition.records("PotentialRanks").count();
            if usize::from(rank) > entries {
                self.source_notes.insert(format!(
                    "potential_rank:{rank}:available_upgrades:{entries}"
                ));
            }
        }
        if let (Some(slot), Some(rank)) = (member.skill, member.skill_level)
            && let Some(main) = character::main_skill_cap(definition, grade)
        {
            let cap = if rank > 7 && main >= 7 {
                let Some(upgrades) = definition
                    .list("Skills")
                    .and_then(|v| v.table(usize::from(slot - 1)))
                    .and_then(|s| {
                        character::unlocked_upgrades(s.records("SpecializeLevelUpData"), grade)
                    })
                else {
                    return;
                };
                main + upgrades
            } else {
                main
            };
            if i64::from(rank) > cap {
                self.source_notes
                    .insert(format!("skill_rank_from_stage:{rank}:player_cap:{cap}"));
            }
        }
    }
}
