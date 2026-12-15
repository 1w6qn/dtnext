use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};

use crate::level::Stage;
use crate::roster::Operator;

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Constraints {
    required: Vec<String>,
    banned: Vec<String>,
    profession_limits: BTreeMap<String, usize>,
    locked_skills: BTreeMap<String, u8>,
    locked_forms: BTreeMap<String, String>,
    locked_modules: BTreeMap<String, Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    locked_squad: Option<Vec<String>>,
    allow_support: bool,
}

pub struct PreparedSquad<'a> {
    pub roster: Vec<Operator>,
    pub skill_variants: Vec<Range<usize>>,
    pub required: Vec<usize>,
    pub max_squad: usize,
    profession_limits: &'a BTreeMap<String, usize>,
}

impl Constraints {
    fn validate(&self, choices: &[Vec<Operator>], stage: &Stage, max_squad: usize) -> Result<()> {
        ensure!(!self.allow_support, "当前仅支持自有干员，请关闭助战");
        ensure!(max_squad > 0, "关卡没有可用编队位");
        for role in self.profession_limits.keys() {
            ensure!(
                matches!(
                    role.as_str(),
                    "CASTER"
                        | "MEDIC"
                        | "PIONEER"
                        | "SNIPER"
                        | "SPECIAL"
                        | "SUPPORT"
                        | "TANK"
                        | "WARRIOR"
                ),
                "未知职业 {role}"
            );
        }
        let owned: BTreeMap<_, _> = choices
            .iter()
            .map(|group| (&group[0].char_id, &group[0]))
            .collect();
        for ids in [&self.required, &self.banned]
            .into_iter()
            .chain(&self.locked_squad)
        {
            let mut seen = BTreeSet::new();
            for id in ids {
                ensure!(seen.insert(id), "约束名单重复指定干员 {id}");
                ensure!(owned.contains_key(id), "存档中没有干员 {id}");
            }
        }
        if let Some(locked) = &self.locked_squad {
            ensure!(!locked.is_empty(), "锁定名单不能为空");
            for id in &self.required {
                ensure!(locked.contains(id), "必带干员 {id} 不在锁定名单中");
            }
        }
        let fixed = self.locked_squad.as_ref().unwrap_or(&self.required);
        ensure!(
            fixed.len() <= max_squad,
            "必带或锁定名单超过编队上限 {max_squad}"
        );
        for id in fixed
            .iter()
            .chain(self.locked_skills.keys())
            .chain(self.locked_modules.keys())
            .chain(self.locked_forms.keys())
        {
            let op = owned
                .get(id)
                .with_context(|| format!("存档中没有干员 {id}"))?;
            ensure!(
                self.allowed(op, stage),
                "指定干员 {id} 被禁用、被关卡排除、职业限额为零或不在锁定名单中"
            );
        }
        Ok(())
    }

    fn allowed(&self, op: &Operator, stage: &Stage) -> bool {
        !self.banned.contains(&op.char_id)
            && !stage.excluded.contains(&op.char_id)
            && self.profession_limits.get(&op.profession) != Some(&0)
            && self
                .locked_squad
                .as_ref()
                .is_none_or(|ids| ids.contains(&op.char_id))
    }

    fn apply_locks(&self, group: &mut Vec<Operator>) -> Result<()> {
        let op = &group[0];
        let id = &op.char_id;
        if let Some(form) = self.locked_forms.get(id) {
            ensure!(
                op.tmpl_id.as_ref().unwrap_or(id) == form,
                "{id} 的当前形态与 {form} 不匹配，请在游戏中切换后重新同步存档"
            );
        }
        if let Some(module) = self.locked_modules.get(id) {
            ensure!(
                &op.module_id == module,
                "{id} 的当前模组与锁定配置不匹配，请在游戏中切换后重新同步存档"
            );
        }
        if let Some(&skill) = self.locked_skills.get(id) {
            let index = group
                .iter()
                .position(|op| op.skill_index == i32::from(skill) && op.skill_id.is_some())
                .with_context(|| format!("{id} 当前形态没有已解锁的技能槽 {skill}（从 0 开始）"))?;
            group.swap(0, index);
            group.truncate(1);
        }
        Ok(())
    }

    pub fn prepare(
        &self,
        mut choices: Vec<Vec<Operator>>,
        stage: &Stage,
        max_squad: usize,
    ) -> Result<PreparedSquad<'_>> {
        self.validate(&choices, stage, max_squad)?;
        choices.retain(|group| self.allowed(&group[0], stage));
        ensure!(!choices.is_empty(), "关卡排除项和编队约束下无可用干员");

        // 先按实例存放首选配置，再追加同实例的其他可模拟技能，避免挤占部署排名。
        let mut roster = Vec::with_capacity(choices.len());
        let mut counts = BTreeMap::<String, usize>::new();
        for group in &mut choices {
            self.apply_locks(group)?;
            let selected = group.remove(0);
            let role = &selected.profession;
            let limit = self
                .profession_limits
                .get(role)
                .copied()
                .unwrap_or(max_squad);
            let count = counts.entry(role.clone()).or_default();
            *count = (*count + 1).min(limit);
            roster.push(selected);
        }
        let mut skill_variants = Vec::with_capacity(choices.len());
        for options in choices {
            let start = roster.len();
            roster.extend(options.into_iter().filter(|op| op.skill.is_some()));
            skill_variants.push(start..roster.len());
        }
        let mut prepared = PreparedSquad {
            roster,
            skill_variants,
            required: Vec::new(),
            max_squad: max_squad.min(counts.values().sum()),
            profession_limits: &self.profession_limits,
        };
        for id in self.locked_squad.as_ref().unwrap_or(&self.required) {
            let index = prepared
                .roster
                .iter()
                .position(|op| &op.char_id == id)
                .with_context(|| format!("必带干员 {id} 不可用"))?;
            ensure!(
                prepared.has_role_slot(&prepared.required, index),
                "必带或锁定名单超过职业 {} 限额",
                prepared.roster[index].profession
            );
            prepared.required.push(index);
        }
        Ok(prepared)
    }
}

impl PreparedSquad<'_> {
    fn has_role_slot(&self, squad: &[usize], id: usize) -> bool {
        let role = &self.roster[id].profession;
        self.profession_limits.get(role).is_none_or(|&limit| {
            squad
                .iter()
                .filter(|&&i| self.roster[i].profession == *role)
                .count()
                < limit
        })
    }

    pub fn can_deploy(&self, squad: &[usize], id: usize) -> bool {
        squad.contains(&id) || (squad.len() < self.max_squad && self.has_role_slot(squad, id))
    }
}
