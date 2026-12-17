//! Deterministic full-training trial. Select exactly one normal module per
//! operator, never stack branches or silently borrow another form's module.
use super::{Member, Module};
use anyhow::{Context, Result, ensure};
use dtnext_data::{Package, Record};
use std::collections::BTreeMap;

pub(super) struct Maxed {
    favor: u32,
    modules: BTreeMap<String, (i64, Module)>,
}
impl Maxed {
    pub(super) fn load(pkg: &Package) -> Result<Self> {
        let favor = pkg
            .root_record("favor_table", "clz_Torappu_FavorTable")
            .and_then(|r| r.i64("MaxFavor"))
            .context("缺少本版信赖上限")?
            .try_into()?;
        let mut modules = BTreeMap::<String, (i64, Module)>::new();
        for id in pkg
            .keys("uniequip_table", "EquipDict")
            .context("缺少本版模组表")?
        {
            let entry = pkg
                .record("uniequip_table", "EquipDict", &id)
                .context("缺少模组记录")?;
            if entry.bool("IsSpecialEquip") == Some(true)
                || pkg.enum_name(
                    "enum__Torappu_UniEquipType",
                    entry.i64("Type").unwrap_or_default(),
                ) != Some("ADVANCED")
            {
                continue;
            }
            let owner = entry
                .str("TmplId")
                .filter(|id| !id.is_empty())
                .or_else(|| entry.str("CharId"))
                .context("模组未绑定干员")?;
            let order = entry.i64("CharEquipOrder").unwrap_or(i64::MAX);
            if modules
                .get(owner)
                .is_some_and(|(prior, m)| (*prior, &m.id) <= (order, &id))
            {
                continue;
            }
            let level = pkg
                .record("battle_equip_table", "Equips", &id)
                .and_then(|record| {
                    record
                        .records("Phases")
                        .filter_map(|r| r.i64("EquipLevel"))
                        .max()
                })
                .with_context(|| format!("缺少模组 {id} 的战斗等级"))?
                .try_into()?;
            modules.insert(owner.into(), (order, Module { id, level }));
        }
        Ok(Self { favor, modules })
    }

    pub(super) fn apply(&self, row: Record<'_>, m: &mut Member) -> Result<()> {
        m.favor_points = Some(self.favor);
        let potential = row.i64("MaxPotentialLevel").unwrap_or(0);
        ensure!(
            usize::try_from(potential)? <= row.records("PotentialRanks").count(),
            "潜能配置不完整"
        );
        m.potential_rank = Some(potential.try_into()?);
        m.module = self.modules.get(&m.id).map(|(_, m)| m.clone());
        if let Some(slot) = row.records("Skills").next() {
            let max = 1
                + row.records("AllSkillLvlup").count()
                + slot.records("SpecializeLevelUpData").count();
            m.skill_level = Some(max.try_into()?);
            m.skill = Some(1);
        } else {
            m.skill_level = None;
            m.skill = None;
        }
        Ok(())
    }
}
