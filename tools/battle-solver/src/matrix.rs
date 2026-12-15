use std::collections::{BTreeMap, VecDeque};

use anyhow::{ensure, Context, Result};
use dtnext_data::{Package, Record};
use serde_json::{json, Value};

pub const TABLE: &str = "crisis_v2_table";

struct Rune {
    id: String,
    score: u16,
    order: i64,
    required: bool,
    packed: Value,
}

struct Group {
    required: bool,
    runes: Vec<usize>,
}

pub struct Stage {
    pub id: String,
    pub code: String,
    pub name: String,
    pub level_id: String,
    pub season: String,
    runes: Vec<Rune>,
    groups: Vec<Group>,
}

pub struct Selection {
    pub season: String,
    pub score: u16,
    pub index: usize,
    pub ids: Vec<String>,
    pub packed: Vec<Value>,
}

fn values<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = Record<'a>> {
    record.list(field).into_iter().flat_map(|entries| {
        (0..entries.len()).filter_map(move |i| entries.table(i)?.table("Value"))
    })
}

fn name(record: Record<'_>, field: &str) -> Result<String> {
    Ok(record
        .str(field)
        .with_context(|| format!("全息作战矩阵缺少 {field}"))?
        .to_owned())
}

pub fn stages(pkg: &Package) -> Result<Vec<Stage>> {
    let matrix = pkg
        .root_record(TABLE, "clz_Torappu_CrisisV2SharedData")
        .and_then(|root| root.table("RecalRuneData"))
        .context("内容包缺少全息作战矩阵数据")?;
    let mut stages = Vec::new();
    for season in values(matrix, "Seasons") {
        let season_id = name(season, "SeasonId")?;
        for row in values(season, "Stages") {
            stages.push(Stage::load(row, &season_id)?);
        }
    }
    stages.sort_by(|a, b| a.id.cmp(&b.id));
    ensure!(!stages.is_empty(), "内容包没有全息作战矩阵关卡");
    Ok(stages)
}

impl Stage {
    fn load(row: Record<'_>, season: &str) -> Result<Self> {
        let mut runes = Vec::new();
        let mut grouped = BTreeMap::<String, Group>::new();
        for record in values(row, "Runes") {
            let id = name(record, "RuneId")?;
            let score = u16::try_from(record.i64("Score").unwrap_or_default())
                .context("全息作战矩阵指标分值无效")?;
            let required = record.bool("Essential").unwrap_or_default();
            let packed = record
                .table("PackedRune")
                .and_then(|rune| rune.json())
                .with_context(|| format!("指标 {id} 缺少原生符文"))?;
            ensure!(packed["id"] == id, "指标 {id} 与原生符文 ID 不一致");
            let group_id = record.str("ExclusiveGroupId").filter(|key| !key.is_empty());
            let group = grouped
                .entry(group_id.map_or_else(|| format!("rune/{id}"), |key| format!("group/{key}")))
                .or_insert_with(|| Group {
                    required,
                    runes: Vec::new(),
                });
            ensure!(
                group.required == required,
                "指标 {id} 的组混合了基础与附加指标"
            );
            group.runes.push(runes.len());
            runes.push(Rune {
                id,
                score,
                order: record.i64("SortId").unwrap_or_default(),
                required,
                packed,
            });
        }
        ensure!(!runes.is_empty(), "全息作战矩阵关卡缺少指标");
        Ok(Self {
            id: name(row, "StageId")?,
            code: format!("全息{}", name(row, "LevelCode")?),
            name: name(row, "LevelName")?,
            level_id: name(row, "LevelId")?,
            season: season.to_owned(),
            runes,
            groups: grouped.into_values().collect(),
        })
    }

    pub fn matches(&self, label: &str) -> bool {
        self.id.eq_ignore_ascii_case(label)
            || self.code.eq_ignore_ascii_case(label)
            || self.code["全息".len()..].eq_ignore_ascii_case(label)
    }

    fn combinations(&self, target: u16) -> Vec<Vec<usize>> {
        let mut max_scores = vec![0_u16; self.groups.len() + 1];
        for (i, group) in self.groups.iter().enumerate().rev() {
            let max = group
                .runes
                .iter()
                .map(|&r| self.runes[r].score)
                .max()
                .unwrap_or(0);
            max_scores[i] = max.saturating_add(max_scores[i + 1]);
        }
        let mut all = Vec::new();
        self.collect(&self.groups, &max_scores, target, &mut Vec::new(), &mut all);
        all
    }

    fn collect(
        &self,
        groups: &[Group],
        max_scores: &[u16],
        left: u16,
        taken: &mut Vec<usize>,
        all: &mut Vec<Vec<usize>>,
    ) {
        if left > max_scores[0] {
            return;
        }
        let Some((group, remaining)) = groups.split_first() else {
            if left == 0 {
                all.push(taken.clone());
            }
            return;
        };
        if !group.required {
            self.collect(remaining, &max_scores[1..], left, taken, all);
        }
        for &rune in &group.runes {
            if let Some(left) = left.checked_sub(self.runes[rune].score) {
                taken.push(rune);
                self.collect(remaining, &max_scores[1..], left, taken, all);
                taken.pop();
            }
        }
    }

    pub fn inventory(&self, score: u16) -> Value {
        json!({
            "stageId": self.id, "seasonId": self.season, "levelId": self.level_id,
            "code": self.code, "stageName": self.name, "combinations": self.combinations(score).len(),
        })
    }

    pub fn select(&self, score: u16, index: usize) -> Result<Selection> {
        let all = self.combinations(score);
        let penalties: Vec<_> = self
            .runes
            .iter()
            .map(|rune| penalty(&rune.packed))
            .collect();
        let count = all.len();
        ensure!(
            index < count,
            format!(
                "{} 的 {score} 分组合共有 {count} 组，无法选择第 {index} 组",
                self.code
            )
        );
        let major: Vec<_> = self
            .runes
            .iter()
            .map(|rune| {
                rune.required
                    || rune.packed["runes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|r| {
                            matches!(
                                r["key"].as_str(),
                                Some("char_exclude" | "char_cost_mul" | "global_forbid_location")
                            )
                        })
            })
            .collect();
        let mut groups = BTreeMap::<Vec<usize>, Vec<_>>::new();
        for selection in all {
            let family = selection.iter().copied().filter(|&r| major[r]).collect();
            let cost = selection.iter().map(|&r| penalties[r]).sum::<f64>();
            groups.entry(family).or_default().push((cost, selection));
        }
        let compare = |a: &(f64, Vec<usize>), b: &(f64, Vec<usize>)| {
            a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1))
        };
        let mut groups: Vec<VecDeque<_>> = groups
            .into_values()
            .map(|mut group| {
                group.sort_by(compare);
                group.into()
            })
            .collect();
        let mut offset = index;
        let mut selected = loop {
            // Spend the first attempts on different mandatory rules and formations.
            groups.retain(|group| !group.is_empty());
            groups.sort_by(|a, b| compare(&a[0], &b[0]));
            if offset < groups.len() {
                break groups[offset].pop_front().unwrap().1;
            }
            offset -= groups.len();
            for group in &mut groups {
                group.pop_front();
            }
        };
        selected.sort_by_key(|&r| {
            (
                !self.runes[r].required,
                self.runes[r].order,
                &self.runes[r].id,
            )
        });
        Ok(Selection {
            season: self.season.clone(),
            score,
            index,
            ids: selected.iter().map(|&r| self.runes[r].id.clone()).collect(),
            packed: selected
                .iter()
                .map(|&r| self.runes[r].packed.clone())
                .collect(),
        })
    }
}

// Start with combinations that leave room for a full, affordable formation.
// Native verification still decides whether the selected enemy mechanics can be handled.
fn penalty(packed: &Value) -> f64 {
    packed["runes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|rune| {
            let board = |key: &str| {
                rune["blackboard"]
                    .as_array()?
                    .iter()
                    .find(|entry| entry["key"] == key)?["value"]
                    .as_f64()
            };
            match rune["key"].as_str().unwrap_or_default() {
                "char_exclude" => 4.0,
                "char_cost_mul" => (board("scale").unwrap_or(1.0) - 1.0).max(0.0) * 2.0,
                "char_cost_add" => board("value").unwrap_or_default().max(0.0) * 0.15,
                "global_squad_num_limit" => (12.0 - board("value").unwrap_or(12.0)).max(0.0),
                "global_placable_char_num_add" => {
                    (-board("value").unwrap_or_default()).max(0.0) * 2.0
                }
                "global_cost_recovery_mul" => (board("scale").unwrap_or(1.0) - 1.0).max(0.0),
                "global_lifepoint" => (3.0 - board("value").unwrap_or(3.0)).max(0.0),
                "global_forbid_location" | "level_hidden_group_enable" => 0.75,
                "enemy_attribute_additive_mul" | "enemy_attribute_mul" => {
                    let delta = if rune["key"] == "enemy_attribute_mul" {
                        1.0
                    } else {
                        0.0
                    };
                    ["max_hp", "atk", "move_speed"]
                        .iter()
                        .map(|key| (board(key).unwrap_or(delta) - delta).max(0.0))
                        .sum::<f64>()
                        + 2.0 * (board("move_speed").unwrap_or(delta) - delta)
                }
                _ => 0.0,
            }
        })
        .sum()
}
