use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::content::{Activity, Recipe};
use crate::RuleError;

const AUTOMATIC_FIRE: [&str; 3] = ["card_fire_1", "card_fire_2", "card_fire_3"];
const SAND: &str = "material_sand";

#[derive(Serialize)]
pub(super) struct Frame {
    card: String,
    product: BTreeMap<String, i64>,
    score: i64,
    #[serde(rename = "type")]
    kind: u8,
}

#[repr(u8)]
enum FrameType {
    ApplyCard = 0,
    ReturnMaterial = 1,
    OnSettleBuff = 2,
}

pub(super) struct Processing {
    pub frames: Vec<Frame>,
    pub score: i64,
    pub engraved: BTreeMap<String, i64>,
}

fn is_automatic(id: &str, level: i64) -> bool {
    match id {
        "card_fire_1" => level >= 2,
        "card_fire_2" | "card_fire_3" => level >= 3,
        _ => false,
    }
}

pub(super) fn process(
    activity: &Activity,
    slots: i64,
    owned: &BTreeMap<String, i64>,
    materials: &BTreeMap<String, i64>,
    cards: &[String],
    base_score: i64,
) -> Result<Processing, RuleError> {
    let occupied = i64::try_from(cards.len())
        .map_err(|_| RuleError::bad_request("宝石铭刻提交的工艺数量超过操作台容量"))?;
    if slots < 0 || slots > activity.max_slots {
        return Err(RuleError::internal("宝石铭刻操作台数量无效"));
    }
    if occupied > slots {
        return Err(RuleError::bad_request(
            "宝石铭刻提交的工艺数量超过操作台容量",
        ));
    }
    let mut seen = BTreeSet::new();
    for card in cards {
        if !seen.insert(card.as_str()) {
            return Err(RuleError::bad_request(format!("重复提交工艺 {card}")));
        }
        if owned.get(card).copied().unwrap_or_default() <= 0 {
            return Err(RuleError::bad_request(format!("未持有工艺 {card}")));
        }
    }

    let mut bench = Workbench::new(materials, activity)?;
    let mut frames = Vec::new();
    let automatic = AUTOMATIC_FIRE.into_iter().filter_map(|id| {
        let level = owned.get(id).copied()?;
        is_automatic(id, level).then_some((id, level))
    });
    let selected = cards
        .iter()
        .map(|id| (id.as_str(), owned[id]))
        .filter(|&(id, level)| !is_automatic(id, level));
    for (id, level) in automatic.chain(selected) {
        let recipe = activity
            .cards
            .get(id)
            .and_then(|card| card.levels.get(&level))
            .ok_or_else(|| RuleError::internal(format!("缺少工艺 {id} 的等级 {level} 配方")))?;
        if bench.apply(id, level, recipe)? {
            frames.push(frame(
                FrameType::ApplyCard,
                id,
                &bench.products,
                score(activity, base_score, &bench.products)?,
            ));
        }
    }

    let mut products = bench.products.clone();
    for (id, count) in bench.raw {
        add(&mut products, &id, i128::from(count))?;
    }
    let mut score = score(activity, base_score, &products)?;
    frames.push(frame(FrameType::ReturnMaterial, "", &products, score));

    let empty_slots = slots - occupied;
    let sky_count: i128 = products
        .iter()
        .filter(|(material, _)| material.starts_with("material_clst_"))
        .map(|(_, count)| i128::from(*count))
        .sum();
    for id in cards {
        let bonus = match (id.as_str(), owned[id]) {
            ("card_fire_4", 2) => i128::from(empty_slots) * 1500,
            ("card_fire_4", 3) => i128::from(empty_slots) * 5000,
            ("card_clst_1", 3) => sky_count * 5,
            ("card_clst_2", 2 | 3) => sky_count * 15,
            ("card_clst_3", 3) if products.len() == 1 => {
                i128::from(count(&products, &activity.bonus_material)) * 100
            }
            ("card_sand_3", 3) => i128::from(count(&products, SAND)),
            _ => 0,
        };
        if bonus > 0 {
            score = client_int(i128::from(score) + bonus)?;
            frames.push(frame(FrameType::OnSettleBuff, id, &products, score));
        }
    }

    Ok(Processing {
        frames,
        score,
        engraved: bench.products,
    })
}

struct Workbench {
    raw: BTreeMap<String, i64>,
    products: BTreeMap<String, i64>,
}

impl Workbench {
    fn new(materials: &BTreeMap<String, i64>, activity: &Activity) -> Result<Self, RuleError> {
        let mut raw = BTreeMap::new();
        for (id, &count) in materials {
            if !activity.ratings.contains_key(id) || count < 0 {
                return Err(RuleError::internal(format!("宝石铭刻原料 {id} 无效")));
            }
            add(&mut raw, id, count.into())?;
        }
        Ok(Self {
            raw,
            products: BTreeMap::new(),
        })
    }

    fn stock(&self, id: &str) -> i128 {
        i128::from(count(&self.raw, id)) + i128::from(count(&self.products, id))
    }

    fn consume(&mut self, id: &str, amount: i128) {
        let raw = i128::from(count(&self.raw, id));
        let used_raw = raw.min(amount);
        let product = i128::from(count(&self.products, id));
        set(&mut self.raw, id, (raw - used_raw) as i64);
        set(
            &mut self.products,
            id,
            (product - (amount - used_raw)) as i64,
        );
    }

    fn apply(&mut self, id: &str, level: i64, recipe: &Recipe) -> Result<bool, RuleError> {
        let (available, cost) = recipe
            .inputs
            .iter()
            .map(|(material, cost)| (self.stock(material), i128::from(*cost)))
            .min_by(|(stock_a, cost_a), (stock_b, cost_b)| {
                (stock_a * cost_b).cmp(&(stock_b * cost_a))
            })
            .ok_or_else(|| RuleError::internal(format!("工艺 {id} 没有配方原料")))?;
        if available == 0 {
            return Ok(false);
        }

        let equalize = matches!(
            (id, level),
            ("card_clst_1" | "card_clst_3", 2 | 3) | ("card_clst_2", 3)
        );
        let (batches, divisor) = if equalize {
            // 两种原料都存在时全部投入，按总量的一半向上取整。
            let total: i128 = recipe
                .inputs
                .keys()
                .map(|material| self.stock(material))
                .sum();
            (ceil_div(total, 2), 1)
        } else {
            (available, cost)
        };

        for (material, &per_batch) in &recipe.inputs {
            let used = if equalize {
                self.stock(material)
            } else {
                batches * i128::from(per_batch) / divisor
            };
            self.consume(material, used);
        }

        let (multiplier, scale) = match (id, level) {
            ("card_fire_1", 3) | ("card_fire_2", 2 | 3) => (2, 1),
            ("card_fire_3", 2 | 3) => (12, 5),
            _ => (1, 1),
        };
        let mut leaf_output = 0;
        let is_leaf = id.starts_with("card_leaf_");
        for (material, &per_batch) in &recipe.outputs {
            let amount = batches * i128::from(per_batch) * multiplier;
            if is_leaf && material == SAND {
                // 滤纯主产物向上取整，基础沙伊纳向下取整。
                add(&mut self.products, material, amount / (divisor * scale))?;
            } else {
                let produced = ceil_div(amount, divisor * scale);
                add(&mut self.products, material, produced)?;
                if is_leaf {
                    leaf_output += produced;
                }
            }
        }
        let extra_sand = match (id, level) {
            ("card_leaf_1", 3) => leaf_output,
            ("card_leaf_2" | "card_leaf_3", 3) => leaf_output * 2,
            _ => 0,
        };
        if extra_sand > 0 {
            add(&mut self.products, SAND, extra_sand)?;
        }
        Ok(true)
    }
}

fn score(
    activity: &Activity,
    base: i64,
    products: &BTreeMap<String, i64>,
) -> Result<i64, RuleError> {
    let mut sum = client_int(base.into())?;
    for (id, &count) in products {
        let rating = activity
            .ratings
            .get(id)
            .ok_or_else(|| RuleError::internal(format!("缺少宝石铭刻产物 {id} 的评分")))?;
        sum = client_int(i128::from(sum) + i128::from(count) * i128::from(*rating))?;
    }
    Ok(sum)
}

fn frame(kind: FrameType, card: &str, products: &BTreeMap<String, i64>, score: i64) -> Frame {
    Frame {
        card: card.to_owned(),
        product: products.clone(),
        score,
        kind: kind as u8,
    }
}

fn ceil_div(count: i128, divisor: i128) -> i128 {
    (count + divisor - 1) / divisor
}

fn count(materials: &BTreeMap<String, i64>, id: &str) -> i64 {
    materials.get(id).copied().unwrap_or_default()
}

fn set(materials: &mut BTreeMap<String, i64>, id: &str, count: i64) {
    if count == 0 {
        materials.remove(id);
    } else {
        materials.insert(id.to_owned(), count);
    }
}

fn add(materials: &mut BTreeMap<String, i64>, id: &str, amount: i128) -> Result<(), RuleError> {
    let total = client_int(i128::from(count(materials, id)) + amount)?;
    set(materials, id, total);
    Ok(())
}

fn client_int(value: i128) -> Result<i64, RuleError> {
    i32::try_from(value)
        .ok()
        .filter(|&value| value >= 0)
        .map(i64::from)
        .ok_or_else(|| RuleError::internal("宝石铭刻数值超出客户端范围"))
}
