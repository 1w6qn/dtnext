use super::schema::{fields, id, uint};
use crate::rng::Sample;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Draws {
    next: u64,
    battle: u64,
    map: u64,
    scheduler: u64,
    kinds: BTreeSet<String>,
}

impl Draws {
    pub fn frame(&mut self, row: &Value) -> Result<()> {
        for (index, draw) in row["random"]
            .as_array()
            .context("缺少 random")?
            .iter()
            .enumerate()
        {
            self.draw(draw, row["tick"] == 0)
                .with_context(|| format!("random[{index}]"))?;
        }
        Ok(())
    }

    fn draw(&mut self, draw: &Value, first: bool) -> Result<()> {
        let kind = draw["kind"].as_str().context("缺少随机事件 kind")?;
        ensure!(
            draw["index"] == self.next,
            "随机序号缺失或跳号，应为 {}，实为 {}",
            self.next,
            draw["index"]
        );
        let local = match draw["stream"].as_str() {
            Some("map") if kind == "spawn_offset" => &mut self.map,
            Some("battle") if kind != "spawn_offset" => &mut self.battle,
            Some("rogue_scheduler") if kind == "random_spawn_group" => &mut self.scheduler,
            _ => bail!("未知随机流或抽取类型与随机流不符"),
        };
        ensure!(
            draw["stream_index"] == *local,
            "流内随机序号缺失或跳号，应为 {}",
            *local
        );
        *local += 1;
        let bound = draw["bound"].as_u64().context("缺少随机范围 bound")?;
        let roll = draw["roll"].as_u64().context("缺少随机结果 roll")?;
        // 全零的带权组仍抽取一次，并由客户端顺序比较选中第一项。
        ensure!(
            roll < bound || (bound == 0 && roll == 0 && kind == "random_spawn_group"),
            "roll 不在有效抽签范围内"
        );
        let raw = draw["sample"].as_u64().context("缺少随机原值 sample")?;
        ensure!(raw < Sample::BOUND, "sample 超出随机数范围");
        let sample = Sample(raw as u32);
        let converted = match kind {
            "spawn_offset" | "enemy_evade" | "dead_spawn_delay" | "attack_proc"
            | "physical_dodge" | "arts_dodge" | "afterimage_roll" | "extra_arts_proc" => {
                ensure!(bound == Sample::BOUND, "随机原值范围不一致");
                raw
            }
            "random_spawn_group" => sample.weighted(bound),
            _ => sample.index(bound),
        };
        ensure!(roll == converted, "roll 与 sample 不符");
        match kind {
            "random_spawn_group" => {
                ensure!(
                    first && self.kinds.iter().all(|k| k == kind),
                    "随机出怪分组必须先于局内抽取并记录在第 0 帧"
                );
                fields(draw, &["wave", "fragment"], uint)?;
                fields(draw, &["action"], |v| {
                    uint(v) || (v.is_null() && draw["stream"] == "rogue_scheduler")
                })?;
                fields(draw, &["group"], super::text)?;
            }
            "spawn_offset" => {
                fields(draw, &["enemy"], |v| id(v, "e"))?;
                ensure!(
                    matches!(draw["axis"].as_str(), Some("x" | "y")) && draw["offset"].is_number(),
                    "缺少有效的 axis 或 offset"
                );
            }
            "dead_spawn_delay" => {
                fields(draw, &["enemy"], |v| id(v, "e"))?;
                let seconds = draw["seconds"].as_f64().context("缺少死亡生成延迟")?;
                ensure!(
                    seconds >= 0.
                        && draw["ticks"] == (seconds / crate::stage::STEP_SECONDS).ceil() as u32,
                    "死亡生成延迟与帧数不符"
                );
            }
            "random_seal" => {
                fields(draw, &["enemy"], |v| id(v, "e"))?;
                fields(draw, &["cell"], uint)?;
            }
            "vent_interval" => fields(draw, &["cell", "delay"], uint)?,
            "random_aura_target" => fields(draw, &["unit", "target"], |v| id(v, "a"))?,
            "shadow_sp" => {
                fields(draw, &["unit"], |v| id(v, "t"))?;
                fields(draw, &["sp"], uint)?;
            }
            "execute_transfer" | "extra_arts_target" => {
                fields(draw, &["unit"], |v| id(v, "a"))?;
                fields(draw, &["target"], |v| id(v, "e"))?;
            }
            "enemy_evade" | "attack_proc" | "physical_dodge" | "arts_dodge" | "afterimage_roll"
            | "extra_arts_proc" => {
                fields(draw, &["unit"], |v| {
                    id(v, if kind == "enemy_evade" { "atd" } else { "a" })
                })?;
                if kind == "attack_proc" {
                    fields(draw, &["enemy"], |v| id(v, "eb"))?;
                } else {
                    fields(draw, &["enemy"], |v| id(v, "e"))?;
                }
                let threshold = draw["threshold"].as_f64().context("缺少 threshold")? as f32;
                ensure!(
                    threshold > 0.
                        && threshold.is_finite()
                        && draw["success"] == (sample.value() <= threshold),
                    "threshold 或 success 与抽取结果不符"
                );
            }
            _ => bail!("未知随机事件 kind"),
        }
        self.next += 1;
        self.kinds.insert(kind.into());
        Ok(())
    }

    pub fn finish(&self, meta: &Value, end: &Value) -> Result<()> {
        if let Some(total) = end.get("random_draws") {
            ensure!(
                total.as_u64() == Some(self.next),
                "终局随机结果数与逐帧记录不符"
            );
        }
        // 仅这几类触发标记必然伴随抽取。部分技能在判定概率前会跳过抽取。
        for name in ["random_spawn_group", "spawn_offset", "random_aura_target"] {
            if meta["mechanisms"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == name))
            {
                ensure!(
                    self.kinds.contains(name),
                    "已声明触发 {name}，但缺少对应随机结果"
                );
            }
        }
        Ok(())
    }
}
