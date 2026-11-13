//! 集成战略（rlv2）战斗奖励生成与关卡基础经验（切片 189）。
//!
//! 证据来源：docs/research/rlv2-battle-reward-gen.md（23 条 raw 解密战报 + 418 份抓包快照）。
//! 本模块只做纯函数生成，不读写状态；调用方 rlv2.rs 负责把结果放进 BATTLE_REWARD pending。
//!
//! 结构（抓包实测）：
//! - rewards 是数组，每组 {index, items:[{sub,id,count}], done}，可带 exDrop: 1；
//! - index 0 恒为基础金币组，另有招募券组，主题附加组（r4 构想/藏品、r2 藏品/骰子/生命/秘匣/钥匙、
//!   r3 图腾/藏品/抗干扰/生命、r1 胶囊）；
//! - 组内 1..3 个候选（同 sub 从 0 递增），客户端按 index+sub 领取；
//! - show 在所有抓包里都不是必需展示数（C# 不消费），本实现固定 "2"（LEAD 指定）。
//!
//! WEAK：概率/组数按抓包分布拟合，不是内容包表；内容包没有战斗奖励表。

use std::collections::HashSet;

use dtnext_data::Record;
use serde_json::{json, Value};

use crate::workshop_synth::{SeededRng, WorkshopRng};

/// 胜利固定额外经验（抓包全部场次：关卡基础 exp + 3，与是否完美无关）。
pub const VICTORY_EXP_BONUS: i64 = 3;

/// 战斗节点类型（按 stage id 的第二段；缺失时退回 node_type 位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StageKind {
    Normal,
    Elite,
    Boss,
    Treasure,
    Duel,
    Event,
}

/// 内容包 Detail.Items 的候选池；一次扫描，避免每个组都线性查 366 行。
struct ItemCatalog {
    all: HashSet<String>,
    gold: Option<String>,
    tickets: Vec<String>,
    fragments: Vec<String>,
    relics: Vec<String>,
    totems: Vec<String>,
    vision: Option<String>,
    dice: Option<String>,
    hp: Option<String>,
    key: Option<String>,
    treasure: Option<String>,
    capsules: Vec<String>,
}

impl ItemCatalog {
    fn load(detail: &Record<'_>, theme: &str) -> Self {
        let mut catalog = ItemCatalog {
            all: HashSet::new(),
            gold: None,
            tickets: Vec::new(),
            fragments: Vec::new(),
            relics: Vec::new(),
            totems: Vec::new(),
            vision: None,
            dice: None,
            hp: None,
            key: None,
            treasure: None,
            capsules: Vec::new(),
        };
        let Some(list) = detail.list("Items") else {
            catalog.gold = Some(format!("{theme}_gold"));
            return catalog;
        };
        let prefix = format!("{theme}_");
        let fragment_prefix = format!("{theme}_fragment_");
        for i in 0..list.len() {
            let Some(entry) = list.table(i) else { continue };
            let Some(key) = entry.str("Key") else { continue };
            let key = key.to_string();
            catalog.all.insert(key.clone());
            let Some(value) = entry.table("Value") else { continue };
            let ty = value.i64("Type").unwrap_or(0);
            let rarity = value.i64("Rarity").unwrap_or(0);
            if key == format!("{theme}_gold") {
                catalog.gold = Some(key.clone());
            } else if ty == 7 && key.starts_with(&prefix) {
                catalog.tickets.push(key.clone());
            } else if key.starts_with(&fragment_prefix) {
                catalog.fragments.push(key.clone());
            } else if ty == 9 && rarity >= 2 && key.starts_with(&prefix) {
                catalog.relics.push(key.clone());
            } else if ty == 25 && key.starts_with(&prefix) {
                catalog.totems.push(key.clone());
            } else if key == format!("{theme}_vision") {
                catalog.vision = Some(key.clone());
            } else if key == format!("{theme}_dice") {
                catalog.dice = Some(key.clone());
            } else if key == format!("{theme}_hp") {
                catalog.hp = Some(key.clone());
            } else if key == format!("{theme}_key") {
                catalog.key = Some(key.clone());
            } else if key == format!("{theme}_treasure") {
                catalog.treasure = Some(key.clone());
            } else if key.starts_with(&format!("{theme}_capsule_")) {
                catalog.capsules.push(key.clone());
            }
        }
        if catalog.gold.is_none() {
            catalog.gold = Some(format!("{theme}_gold"));
        }
        catalog
    }

    fn fixed(&self, id: &str) -> Option<String> {
        self.all.contains(id).then(|| id.to_string())
    }

    fn pick_fragment(&self, rng: &mut SeededRng) -> Option<String> {
        pick_one(rng, &self.fragments)
    }

    fn pick_relic(&self, rng: &mut SeededRng) -> Option<String> {
        pick_one(rng, &self.relics)
    }

    fn pick_totem(&self, rng: &mut SeededRng) -> Option<String> {
        pick_one(rng, &self.totems)
    }

    fn pick_capsule(&self, rng: &mut SeededRng) -> Option<String> {
        pick_one(rng, &self.capsules)
    }
}

/// 主题序号（"rogue_3" -> 3）。
fn theme_number(theme: &str) -> i64 {
    theme
        .strip_prefix("rogue_")
        .and_then(|rest| rest.parse::<i64>().ok())
        .unwrap_or(0)
}

fn stage_kind(stage_id: &str, node_type: i64) -> StageKind {
    let token = stage_id.split('_').nth(1).unwrap_or("");
    match token {
        "n" => StageKind::Normal,
        "e" => StageKind::Elite,
        "b" => StageKind::Boss,
        "t" => StageKind::Treasure,
        "duel" => StageKind::Duel,
        "ev" => StageKind::Event,
        _ => {
            if node_type & 4 != 0 {
                StageKind::Boss
            } else if node_type & 2 != 0 {
                StageKind::Elite
            } else {
                StageKind::Normal
            }
        }
    }
}

fn below(rng: &mut SeededRng, n: usize) -> usize {
    if n <= 1 {
        0
    } else {
        (rng.next_f64() * n as f64) as usize
    }
}

fn between(rng: &mut SeededRng, min: i64, max: i64) -> i64 {
    if max <= min {
        return min;
    }
    min + (below(rng, (max - min + 1) as usize) as i64)
}

fn chance(rng: &mut SeededRng, p: f64) -> bool {
    rng.next_f64() < p
}

fn pick_one(rng: &mut SeededRng, pool: &[String]) -> Option<String> {
    if pool.is_empty() {
        None
    } else {
        Some(pool[below(rng, pool.len())].clone())
    }
}

/// 从池里不重复取 n 个（确定性 Fisher-Yates 前 n 个）。
fn pick_distinct(rng: &mut SeededRng, pool: &[String], n: usize) -> Vec<String> {
    if pool.is_empty() || n == 0 {
        return Vec::new();
    }
    let mut pool = pool.to_vec();
    let take = n.min(pool.len());
    for i in 0..take {
        let j = i + below(rng, pool.len() - i);
        pool.swap(i, j);
    }
    pool.truncate(take);
    pool
}

fn item_json(sub: usize, id: String, count: i64) -> Value {
    json!({ "sub": sub as i64, "id": id, "count": count })
}

fn item_with_actual(sub: usize, id: String, actual: String, count: i64) -> Value {
    json!({
        "sub": sub as i64,
        "id": id,
        "count": count,
        "_actual_id": actual,
    })
}

/// 一组奖励的官方形状。
fn group_json(index: i64, items: Vec<Value>, ex_drop: bool) -> Value {
    let mut group = json!({ "index": index, "items": items, "done": 0 });
    if ex_drop {
        group["exDrop"] = json!(1);
    }
    group
}

fn gold_group(catalog: &ItemCatalog, theme: &str, count: i64) -> Vec<Value> {
    let id = catalog
        .gold
        .clone()
        .unwrap_or_else(|| format!("{theme}_gold"));
    vec![item_json(0, id, count.max(1))]
}

fn ticket_group(catalog: &ItemCatalog, rng: &mut SeededRng) -> Option<Vec<Value>> {
    if catalog.tickets.is_empty() {
        return None;
    }
    let n = match below(rng, 100) {
        0..=61 => 1,
        62..=91 => 2,
        _ => 3,
    };
    let picked = pick_distinct(rng, &catalog.tickets, n);
    if picked.is_empty() {
        return None;
    }
    Some(
        picked
            .into_iter()
            .enumerate()
            .map(|(sub, id)| item_json(sub, id, 1))
            .collect(),
    )
}

fn relic_group(catalog: &ItemCatalog, rng: &mut SeededRng) -> Option<Vec<Value>> {
    catalog.pick_relic(rng).map(|id| vec![item_json(0, id, 1)])
}

fn fragment_group(catalog: &ItemCatalog, rng: &mut SeededRng) -> Option<Vec<Value>> {
    catalog.pick_fragment(rng).map(|id| vec![item_json(0, id, 1)])
}

fn totem_group(catalog: &ItemCatalog, rng: &mut SeededRng) -> Option<Vec<Value>> {
    let first = catalog.pick_totem(rng)?;
    let n = if chance(rng, 0.20) { 2 } else { 1 };
    let mut picked = vec![first];
    if n > 1 {
        if let Some(second) = catalog.pick_totem(rng) {
            if second != picked[0] {
                picked.push(second);
            }
        }
    }
    Some(
        picked
            .into_iter()
            .enumerate()
            .map(|(sub, id)| item_json(sub, id, 1))
            .collect(),
    )
}

fn simple_fixed_group(item: Option<String>, count: i64) -> Option<Vec<Value>> {
    item.map(|id| vec![item_json(0, id, count)])
}

fn treasure_group(catalog: &ItemCatalog, rng: &mut SeededRng) -> Option<Vec<Value>> {
    let treasure = catalog.treasure.clone()?;
    let actual = catalog.pick_relic(rng)?;
    Some(vec![item_with_actual(0, treasure, actual, 1)])
}

fn base_group_count(theme_num: i64, kind: StageKind, rng: &mut SeededRng) -> usize {
    let count = match (theme_num, kind) {
        (4, StageKind::Normal) => between(rng, 4, 7),
        (4, StageKind::Elite) => between(rng, 5, 6),
        (4, StageKind::Boss) => 4,
        (4, StageKind::Treasure) => 6,
        (4, StageKind::Duel) => 6,
        (4, StageKind::Event) => between(rng, 4, 5),
        (2, StageKind::Normal) => between(rng, 2, 4),
        (2, StageKind::Elite) => between(rng, 3, 5),
        (2, StageKind::Boss) => 3,
        (2, StageKind::Treasure) => 2,
        (2, StageKind::Duel) => 3,
        (2, StageKind::Event) => 3,
        (3, StageKind::Normal) => between(rng, 2, 5),
        (3, StageKind::Elite) => between(rng, 4, 5),
        (3, StageKind::Boss) => 4,
        (3, StageKind::Event) => 5,
        (3, StageKind::Treasure) => 3,
        (3, StageKind::Duel) => 3,
        (1, _) => 4,
        _ => 3,
    };
    count.max(1) as usize
}

fn base_gold_count(theme_num: i64, kind: StageKind, rng: &mut SeededRng) -> i64 {
    match (theme_num, kind) {
        (4, StageKind::Normal) => between(rng, 1, 2),
        (4, StageKind::Elite) => between(rng, 2, 3),
        (4, StageKind::Boss) => between(rng, 5, 8),
        (4, StageKind::Treasure) => between(rng, 2, 4),
        (4, StageKind::Duel) => between(rng, 3, 5),
        (4, StageKind::Event) => between(rng, 2, 3),
        (2, StageKind::Normal) => between(rng, 2, 4),
        (2, StageKind::Elite) => between(rng, 3, 5),
        (2, StageKind::Boss) => between(rng, 5, 6),
        (2, StageKind::Treasure) => between(rng, 2, 3),
        (2, StageKind::Duel) => between(rng, 3, 5),
        (2, StageKind::Event) => between(rng, 2, 3),
        (3, StageKind::Normal) => between(rng, 2, 3),
        (3, StageKind::Elite) => between(rng, 3, 4),
        (3, StageKind::Boss) => 5,
        (3, StageKind::Treasure) => between(rng, 2, 3),
        (3, StageKind::Duel) => between(rng, 3, 5),
        (3, StageKind::Event) => between(rng, 2, 3),
        (1, _) => between(rng, 2, 3),
        _ => 2,
    }
}

/// 主题附加组：返回组物品。r4/r2/r3/r1 的类别来自抓包。
fn extra_group(
    theme_num: i64,
    catalog: &ItemCatalog,
    rng: &mut SeededRng,
    category: &str,
) -> Option<Vec<Value>> {
    match (theme_num, category) {
        (4, "fragment") => fragment_group(catalog, rng),
        (4, "relic") => relic_group(catalog, rng),
        (3, "totem") => totem_group(catalog, rng),
        (3, "relic") | (2, "relic") => relic_group(catalog, rng),
        (3, "vision") | (2, "vision") => simple_fixed_group(catalog.vision.clone(), 1),
        (3, "hp") | (2, "hp") => simple_fixed_group(catalog.hp.clone(), 1),
        (2, "dice") => simple_fixed_group(catalog.dice.clone(), 1),
        (2, "key") => simple_fixed_group(catalog.key.clone(), 1),
        (2, "treasure") => treasure_group(catalog, rng),
        (1, "capsule") => catalog.pick_capsule(rng).map(|id| vec![item_json(0, id, 1)]),
        _ => None,
    }
}

fn weighted_category(theme_num: i64, rng: &mut SeededRng) -> &'static str {
    let roll = below(rng, 100) as i64;
    match theme_num {
        2 => {
            if roll < 45 {
                "relic"
            } else if roll < 63 {
                "dice"
            } else if roll < 81 {
                "hp"
            } else if roll < 95 {
                "treasure"
            } else {
                "key"
            }
        }
        3 => {
            if roll < 61 {
                "totem"
            } else if roll < 82 {
                "relic"
            } else if roll < 96 {
                "vision"
            } else {
                "hp"
            }
        }
        _ => "fragment",
    }
}

/// 按抓包比例生成 exDrop 组数。
fn ex_drop_count(theme_num: i64, kind: StageKind, rng: &mut SeededRng) -> usize {
    match theme_num {
        4 => {
            let roll = below(rng, 100);
            match (kind, roll) {
                (StageKind::Boss, 0..=24) => 2,
                (StageKind::Boss, _) => 3,
                (_, 0..=14) => 0,
                (_, 15..=59) => 1,
                (_, 60..=89) => 2,
                _ => 3,
            }
        }
        2 | 3 => {
            let threshold = if kind == StageKind::Boss { 80 } else { 55 };
            if below(rng, 100) < threshold {
                1
            } else {
                0
            }
        }
        _ => usize::from(chance(rng, 0.4)),
    }
}

fn ex_drop_group(
    theme_num: i64,
    theme: &str,
    catalog: &ItemCatalog,
    rng: &mut SeededRng,
) -> Vec<Value> {
    if theme_num == 4 {
        let roll = below(rng, 100);
        if roll < 65 {
            let preferred = catalog.fixed(&format!("{theme}_fragment_I_1"));
            let id = preferred
                .or_else(|| catalog.pick_fragment(rng))
                .unwrap_or_else(|| format!("{theme}_fragment_I_1"));
            return vec![item_json(0, id, 1)];
        }
        if roll < 85 {
            return vec![item_json(0, format!("{theme}_gold"), between(rng, 2, 15))];
        }
        if let Some(id) = catalog.pick_relic(rng) {
            return vec![item_json(0, id, 1)];
        }
        return vec![item_json(0, format!("{theme}_gold"), between(rng, 2, 8))];
    }
    let count = if theme_num == 3 {
        between(rng, 2, 6)
    } else {
        between(rng, 2, 4)
    };
    vec![item_json(0, format!("{theme}_gold"), count)]
}

/// 生成一次胜利战斗的 rewards 数组（不含运行时状态）。
///
/// rng_seed 必须来自 rlv2::seed(now, theme, "battle_reward")，保证 WAL 重放一致。
pub fn build_rewards(
    detail: &Record<'_>,
    theme: &str,
    _zone: i64,
    node_type: i64,
    stage_id: &str,
    rng_seed: u64,
) -> Vec<Value> {
    let catalog = ItemCatalog::load(detail, theme);
    let theme_num = theme_number(theme);
    let kind = stage_kind(stage_id, node_type);
    let mut rng = SeededRng::new(rng_seed);
    let base = base_group_count(theme_num, kind, &mut rng);
    let mut groups: Vec<(Vec<Value>, bool)> = Vec::new();
    let gold_count = base_gold_count(theme_num, kind, &mut rng);
    groups.push((gold_group(&catalog, theme, gold_count), false));
    if base > 1 {
        if let Some(items) = ticket_group(&catalog, &mut rng) {
            groups.push((items, false));
        }
    }
    let mut remaining = base.saturating_sub(groups.len());
    match theme_num {
        4 => {
            let fragment_n = between(&mut rng, 1, 4)
                .min(remaining as i64)
                .max(0) as usize;
            for _ in 0..fragment_n {
                if let Some(items) = fragment_group(&catalog, &mut rng) {
                    groups.push((items, false));
                }
            }
            remaining = remaining.saturating_sub(fragment_n);
            if remaining > 0 && chance(&mut rng, 0.5) {
                if let Some(items) = relic_group(&catalog, &mut rng) {
                    groups.push((items, false));
                    remaining -= 1;
                }
            }
            while remaining > 0 {
                let items = fragment_group(&catalog, &mut rng)
                    .or_else(|| ticket_group(&catalog, &mut rng));
                let Some(items) = items else { break };
                groups.push((items, false));
                remaining -= 1;
            }
        }
        2 | 3 => {
            let mut used: HashSet<&'static str> = HashSet::new();
            while remaining > 0 {
                let mut added = false;
                for _ in 0..8 {
                    let category = weighted_category(theme_num, &mut rng);
                    if used.contains(category) {
                        continue;
                    }
                    if let Some(items) = extra_group(theme_num, &catalog, &mut rng, category) {
                        used.insert(category);
                        groups.push((items, false));
                        added = true;
                        break;
                    }
                }
                if !added {
                    let fallback = ticket_group(&catalog, &mut rng)
                        .or_else(|| fragment_group(&catalog, &mut rng));
                    let Some(items) = fallback else { break };
                    groups.push((items, false));
                }
                remaining -= 1;
            }
        }
        1 => {
            while remaining > 0 {
                let items = catalog
                    .pick_capsule(&mut rng)
                    .map(|id| vec![item_json(0, id, 1)])
                    .or_else(|| ticket_group(&catalog, &mut rng));
                let Some(items) = items else { break };
                groups.push((items, false));
                remaining -= 1;
            }
        }
        _ => {}
    }
    let ex_count = ex_drop_count(theme_num, kind, &mut rng);
    for _ in 0..ex_count {
        groups.push((ex_drop_group(theme_num, theme, &catalog, &mut rng), true));
    }
    groups
        .into_iter()
        .enumerate()
        .map(|(index, (items, ex))| group_json(index as i64, items, ex))
        .collect()
}

/// 关卡基础经验（不含胜利 +3）。抓包 61 个唯一关卡按 (主题, 关卡序号, 节点类型) 归并；
/// 关卡序号取 stage id 第三段（ro4_n_2_7 -> 2），不是运行层号（r4 的 zone 从 1000 起）。
/// 未观测的关卡类型用同主题普通节点近似，标注 WEAK。
pub fn battle_base_exp(theme: &str, _zone: i64, stage_id: &str) -> i64 {
    let kind = stage_kind(stage_id, 0);
    let level = stage_id
        .split('_')
        .nth(2)
        .and_then(|segment| segment.parse::<i64>().ok())
        .unwrap_or(1)
        .max(1);
    let exact = match (theme, level, kind) {
        ("rogue_4", 1, StageKind::Normal) => Some(10),
        ("rogue_4", 1, StageKind::Elite) => Some(12),
        ("rogue_4", 2, StageKind::Normal) => Some(12),
        ("rogue_4", 2, StageKind::Elite) => Some(20),
        ("rogue_4", 2, StageKind::Boss) => Some(48),
        ("rogue_4", 2, StageKind::Duel) => Some(22),
        ("rogue_4", 3, StageKind::Elite) => Some(30),
        ("rogue_4", 3, StageKind::Duel) => Some(39),
        ("rogue_4", 4, StageKind::Elite) => Some(44),
        ("rogue_4", 5, StageKind::Boss) => Some(92),
        ("rogue_4", 5, StageKind::Treasure) => Some(36),
        ("rogue_2", 1, StageKind::Normal) => Some(11),
        ("rogue_2", 1, StageKind::Elite) => Some(14),
        ("rogue_2", 1, StageKind::Treasure) => Some(1),
        ("rogue_2", 2, StageKind::Normal) => Some(14),
        ("rogue_2", 2, StageKind::Elite) => Some(23),
        ("rogue_2", 2, StageKind::Boss) => Some(43),
        ("rogue_2", 3, StageKind::Normal) => Some(17),
        ("rogue_2", 3, StageKind::Elite) => Some(32),
        ("rogue_2", 4, StageKind::Normal) => Some(20),
        ("rogue_2", 4, StageKind::Elite) => Some(40),
        ("rogue_2", 5, StageKind::Normal) => Some(26),
        ("rogue_2", 5, StageKind::Elite) => Some(49),
        ("rogue_2", 8, StageKind::Boss) => Some(70),
        ("rogue_3", 1, StageKind::Normal) => Some(10),
        ("rogue_3", 1, StageKind::Elite) => Some(13),
        ("rogue_3", 2, StageKind::Normal) => Some(13),
        ("rogue_3", 3, StageKind::Normal) => Some(16),
        ("rogue_3", 3, StageKind::Elite) => Some(30),
        ("rogue_3", 3, StageKind::Boss) => Some(41),
        ("rogue_3", 4, StageKind::Normal) => Some(19),
        ("rogue_3", 4, StageKind::Elite) => Some(38),
        ("rogue_3", 5, StageKind::Normal) => Some(24),
        ("rogue_3", 8, StageKind::Event) => Some(19),
        ("rogue_3", 9, StageKind::Elite) => Some(30),
        ("rogue_1", 1, StageKind::Normal) => Some(9),
        _ => None,
    };
    if let Some(value) = exact {
        return value;
    }
    match kind {
        StageKind::Normal => (9 + 3 * (level - 1)).clamp(9, 40),
        StageKind::Elite => (12 + 6 * (level - 1)).clamp(12, 55),
        StageKind::Boss => (40 + 8 * (level - 1)).clamp(40, 100),
        StageKind::Treasure => 36,
        StageKind::Duel => 22,
        StageKind::Event => 19,
    }
}
