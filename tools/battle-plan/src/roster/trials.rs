use super::operators::{OperatorLoader, maximum_grade, validate_slot};
use super::*;

/// 逐槽实例化无模组样本。每条记录仅对应所列养成，不推断其他等级或实战精度。
pub(crate) fn skill_trials(pkg: &Package) -> Result<Vec<SkillTrial>> {
    let mut loader = OperatorLoader::new(pkg)?;
    let mut rows = BTreeMap::new();
    for (table, field) in [
        ("character_table", "Characters"),
        ("char_patch_table", "PatchChars"),
    ] {
        if table == "char_patch_table" && pkg.table(table).is_none() {
            continue;
        }
        let entries = pkg
            .record_entries(table, field)
            .with_context(|| format!("缺少干员索引 {table}/{field}"))?;
        for (id, row) in entries {
            if id.starts_with("char_") {
                // 与 character_or_patch 的选择顺序一致。
                rows.entry(id).or_insert(row);
            }
        }
    }
    let mut samples = Vec::new();
    for (id, row) in rows {
        if row.is_some_and(|r| !r.is_obtainable_operator(id)) {
            continue;
        }
        let slots = row.and_then(|r| r.list("Skills"));
        let Some(slots) = slots.filter(|s| !s.is_empty()) else {
            samples.push(loader.sample(id, row, None, None, None));
            continue;
        };
        for index in 0..slots.len() {
            let slot = slots.table(index);
            let key = slot.and_then(|slot| slot.nonempty_str("SkillId"));
            let number = Some(index + 1);
            samples.push(loader.sample(id, row, number, key, Some(7)));
            if slot
                .and_then(|s| s.list("SpecializeLevelUpData"))
                .is_some_and(|levels| levels.len() >= 3)
            {
                samples.push(loader.sample(id, row, number, key, Some(10)));
            }
        }
    }
    Ok(samples)
}

impl OperatorLoader<'_> {
    fn sample(
        &mut self,
        id: &str,
        row: Option<Record<'_>>,
        slot: Option<usize>,
        key: Option<&str>,
        skill_level: Option<u8>,
    ) -> SkillTrial {
        let mut trial = SkillTrial {
            id: id.into(),
            slot,
            skill_id: key.map(str::to_owned),
            skill_level,
            member: None,
            skill: None,
            income: None,
            gaps: Vec::new(),
            reason: None,
        };
        if let Err(error) = trial.instantiate(self, row) {
            trial.reason = Some(format!("{error:#}"));
        }
        trial
    }
}

impl SkillTrial {
    fn instantiate(
        &mut self,
        loader: &mut OperatorLoader<'_>,
        row: Option<Record<'_>>,
    ) -> Result<()> {
        let row = row.context("unreadable_unit")?;
        let (phase, level) = maximum_grade(row)?;
        let member = Member {
            id: self.id.clone(),
            phase,
            level,
            skill_level: self.skill_level,
            skill: self.slot.map(u8::try_from).transpose()?,
            potential_rank: Some(0),
            module: None,
            favor_points: Some(0),
        };
        self.member = Some(member.clone());
        validate_slot(loader.pkg, &row, &member, false)?;
        let mut op = loader.build(row, member)?;
        self.gaps = std::mem::take(&mut op.gaps);
        // 与不带关卡修正的结算一致，包含天赋修正的初始技力和充能速度。
        op.talents.apply(&mut op)?;
        self.skill = op.skill;
        self.income = op.income;
        if self.slot.is_some() && self.skill.is_none() && self.income.is_none() {
            self.reason = self
                .gaps
                .iter()
                .find(|gap| gap.starts_with("skill:"))
                .cloned()
                .or_else(|| Some("selected_skill_not_simulated".into()));
        }
        Ok(())
    }
}
