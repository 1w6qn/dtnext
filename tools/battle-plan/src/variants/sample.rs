use super::{Choice, Deck, Draw, Group, Location};
use crate::{
    context::RogueBattle,
    rng::{BattleRng, Sample},
    stage::presets::Presets,
};
use anyhow::{Context, Result, ensure};
use dtnext_data::Record;
use std::collections::{BTreeMap, BTreeSet};

type Mask = BTreeSet<Location>;

fn activate(mask: &mut Mask, group: &Group, choice: &Choice) {
    for v in choice.cards() {
        mask.insert((group.wave, group.fragment, v.action));
    }
}

fn pick(weights: impl Iterator<Item = i64>, rng: &mut BattleRng) -> Result<(usize, u64, Sample)> {
    let weights = weights
        .map(|value| u64::try_from(value).context("negative_choice_weight"))
        .collect::<Result<Vec<_>>>()?;
    let total = weights
        .iter()
        .try_fold(0u64, |s, &w| s.checked_add(w))
        .context("choice_weight_overflow")?;
    let last = weights.len().checked_sub(1).context("missing_choice")?;
    // RandomExtensions.UniformWithWeight 按单精度累加并做 LE 比较。
    // 即使总权重为 0，Range(0, 0) 也会消耗一次样本，首项在边界上命中。
    let sample = rng.sample();
    let mut remaining = sample.value() * weights.iter().map(|&w| w as f32).sum::<f32>();
    for (i, w) in weights.into_iter().enumerate() {
        if remaining <= w as f32 + 1e-5 {
            return Ok((i, total, sample));
        }
        remaining -= w as f32;
    }
    Ok((last, total, sample))
}

fn draw(
    group: &Group,
    action: Option<usize>,
    stream: &'static str,
    bound: u64,
    sample: Sample,
) -> Draw {
    Draw {
        wave: group.wave,
        fragment: group.fragment,
        group: group.key.clone(),
        bound,
        sample: sample.0,
        stream,
        roll: sample.weighted(bound),
        action,
    }
}

impl Deck {
    pub(crate) fn sample(
        &self,
        rng: &mut BattleRng,
        stream: &'static str,
        draws: &mut Vec<Draw>,
    ) -> Result<Mask> {
        let mut active = Mask::new();
        self.sample_groups(&mut active, rng, stream, draws)?;
        Ok(active)
    }

    fn sample_groups(
        &self,
        active: &mut Mask,
        rng: &mut BattleRng,
        stream: &'static str,
        draws: &mut Vec<Draw>,
    ) -> Result<()> {
        for group in &self.groups {
            let (i, bound, sample) = pick(group.options.iter().map(|v| v.weight), rng)
                .with_context(|| format!("随机组 {}", group.key))?;
            let choice = &group.options[i];
            draws.push(draw(
                group,
                Some(choice.source.action),
                stream,
                bound,
                sample,
            ));
            activate(active, group, choice);
        }
        self.apply_packs(active);
        Ok(())
    }

    // Roguelike2SchedulerPreprocessor 先按 boxInfo 选择槽位，再排除所有箱组。
    // 剩下的随机组继续使用同一条模式随机流，不推进战斗随机流。
    pub(crate) fn sample_rogue(
        mut self,
        input: &RogueBattle,
        constants: Option<Record<'_>>,
        preset: &Presets<'_>,
        draws: &mut Vec<Draw>,
        warnings: &mut BTreeSet<String>,
    ) -> Result<Mask> {
        let mut rng = BattleRng::new(input.seed);
        if input.chest_cnt != 0 || input.gold_trap_cnt != 0 {
            warnings.insert("rogue_mimic_or_gold_count_not_simulated".into());
        }
        let keys = [
            "NormBoxTrapId",
            "RareBoxTrapId",
            "BadBoxTrapId",
            "ToolBoxTrapId",
        ]
        .into_iter()
        .filter_map(|k| constants.as_ref()?.nonempty_str(k))
        .collect::<BTreeSet<_>>();
        let mut by_alias = BTreeMap::new();
        for token in &preset.token_insts {
            if let Some(alias) = token.alias.as_deref() {
                by_alias.entry(alias).or_insert(token.id.as_str());
            }
        }
        // GetPredefinedTokenKey 只认启用预置装置的动作和实例原始别名。
        // 出怪、空动作及无法解析的别名可与宝箱共组，但不增加槽位权重。
        let box_id = |c: &Choice| {
            if c.source.kind != "device" {
                return None;
            }
            by_alias
                .get(c.source.key.as_str())
                .copied()
                .filter(|id| keys.contains(*id))
        };
        let (mut boxes, ordinary): (Vec<_>, Vec<_>) = self
            .groups
            .into_iter()
            .partition(|group| group.options.iter().any(|c| box_id(c).is_some()));
        self.groups = ordinary;
        let mut active = Mask::new();
        let mut slots = Vec::new();
        for group in &boxes {
            let mut weight = 0i64;
            for c in group.options.iter().filter(|c| box_id(c).is_some()) {
                ensure!(c.weight >= 0, "negative_choice_weight");
                weight = weight
                    .checked_add(c.weight)
                    .context("choice_weight_overflow")?;
            }
            slots.push(weight);
        }
        if input.box_info.len() > 1 {
            warnings.insert("rogue_box_type_iteration_unverified".into());
        }
        for (key, &amount) in &input.box_info {
            ensure!(amount as usize <= boxes.len(), "too_many_rogue_boxes:{key}");
            for _ in 0..amount {
                let (i, bound, sample) = pick(slots.iter().copied(), &mut rng)?;
                let group = boxes.remove(i);
                slots.remove(i);
                let mut action = None;
                for item in group
                    .options
                    .iter()
                    .filter(|c| box_id(c) == Some(key.as_str()))
                {
                    activate(&mut active, &group, item);
                    action.get_or_insert(item.source.action);
                }
                if action.is_none() {
                    warnings.insert(format!(
                        "missing_rogue_box:{key}:{}:{}:{}",
                        group.wave, group.fragment, group.key
                    ));
                }
                draws.push(draw(&group, action, "rogue_scheduler", bound, sample));
            }
        }
        self.sample_groups(&mut active, &mut rng, "rogue_scheduler", draws)?;
        Ok(active)
    }
}
