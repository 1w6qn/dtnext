use super::{array, first_number, int, n, rows, s, scale, table, Attributes};
use anyhow::{bail, ensure, Context as _, Result};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Cell(pub i32, pub i32);

impl Cell {
    pub fn distance(self, other: Self) -> i32 {
        (self.0 - other.0).abs().max((self.1 - other.1).abs())
    }

    pub fn rotate(mut self, turns: i32) -> Self {
        for _ in 0..turns.rem_euclid(4) {
            self = Self(self.1, -self.0);
        }
        self
    }
}

pub(super) struct Route {
    pub points: Vec<Cell>,
    cumulative: Vec<f64>,
    pub length: f64,
}

impl Route {
    fn load(raw: &Value) -> Result<Self> {
        let mut points = Vec::new();
        let mut cumulative = Vec::new();
        let mut length = 0.0;
        for entry in array(raw) {
            let point = Cell(int(&entry[0]) as i32, int(&entry[1]) as i32);
            if let Some(&previous) = points.last() {
                if previous == point {
                    continue;
                }
                length += point.distance(previous) as f64;
            }
            points.push(point);
            cumulative.push(length);
        }
        ensure!(!points.is_empty(), "关卡刷怪路线没有坐标");
        Ok(Self {
            points,
            cumulative,
            length,
        })
    }

    pub fn position(&self, distance: f64) -> (f64, f64) {
        let index = self
            .cumulative
            .partition_point(|&d| d < distance)
            .min(self.points.len() - 1);
        let end = self.points[index];
        if index == 0 {
            return (end.0 as f64, end.1 as f64);
        }
        let start = self.points[index - 1];
        let t = ((distance - self.cumulative[index - 1])
            / (self.cumulative[index] - self.cumulative[index - 1]))
            .clamp(0.0, 1.0);
        (
            start.0 as f64 + (end.0 - start.0) as f64 * t,
            start.1 as f64 + (end.1 - start.1) as f64 * t,
        )
    }
}

pub(super) struct Enemy {
    pub id: &'static str,
    pub variant: usize,
    pub data: &'static Value,
    pub stats: Attributes,
    pub move_speed: f64,
    pub regen: f64,
    pub life_loss: i64,
    pub range: i32,
    pub flying: bool,
}

pub(super) struct Spawn {
    pub time: f64,
    pub kind: usize,
    pub route: usize,
}

pub(super) struct Stage {
    pub rows: i32,
    pub cols: i32,
    grid: Vec<Vec<u8>>,
    pub routes: Vec<Route>,
    pub enemies: Vec<Enemy>,
    pub spawns: Vec<Spawn>,
    pub limit: usize,
    pub life: i64,
    pub horizon: f64,
    pub initial_cost: f64,
    pub max_cost: f64,
    pub cost_interval: f64,
}

impl Enemy {
    fn load(stage: &'static Value, id: &'static str, danger: f64, buffs: &Value) -> Result<Self> {
        let local = &stage["localEnemies"][id];
        let variant = if local.is_object() {
            0
        } else {
            int(&stage["variants"][id]).max(0) as usize
        };
        let data = if local.is_object() {
            local
        } else {
            &table("enemies")?[id][variant]
        };
        ensure!(
            n(&data["maxHp"]) > 0.0,
            "缺少敌人 {id} 的第 {variant} 档属性"
        );
        let mut stats = Attributes {
            hp: n(&data["maxHp"]),
            atk: n(&data["atk"]),
            def: n(&data["def"]),
            res: n(&data["res"]),
            speed: data["attackSpeed"].as_f64().unwrap_or(100.0),
            interval: n(&data["baseAttackTime"]),
        };
        let mut move_speed = data["moveSpeed"].as_f64().unwrap_or(1.0);
        let mut regen = n(&data["hpRecoveryPerSec"]);
        for buff in [
            &buffs["enemy"],
            &buffs["enemyLevels"][s(&data["levelType"])],
            &buffs["enemies"][id],
        ] {
            if buff.is_object() {
                stats.modify(buff);
                move_speed =
                    (move_speed + n(&buff["moveSpeedAdd"])) * scale(&buff["moveSpeedScale"]);
            }
        }
        let modifiers = &stage["danger"];
        if danger > 0.0 {
            stats.hp = (stats.hp * (1.0 + n(&modifiers["maxHp"]) * danger)).max(1.0);
            stats.atk = (stats.atk * (1.0 + n(&modifiers["atk"]) * danger)).max(0.0);
            stats.def = (stats.def * (1.0 + n(&modifiers["def"]) * danger)).max(0.0);
            stats.speed = (stats.speed * (1.0 + n(&modifiers["attackSpeed"]) * danger)).max(1.0);
            stats.res = (stats.res + n(&modifiers["res"]) * danger).clamp(0.0, 100.0);
            move_speed = (move_speed * (1.0 + n(&modifiers["moveSpeed"]) * danger)).max(0.0);
            regen += danger
                * (n(&modifiers["hpRecoveryPerSec"])
                    + n(&modifiers["hpRecoveryPerSecByMaxHpRatio"]) * stats.hp);
        }
        let range = if matches!(s(&data["applyWay"]), "RANGED" | "ALL") {
            n(&data["rangeRadius"]).max(0.0) as i32
        } else {
            0
        };
        Ok(Self {
            id,
            variant,
            data,
            stats,
            move_speed,
            regen,
            range,
            flying: data["motion"] == "FLY",
            life_loss: data["lifePointReduce"].as_i64().unwrap_or(1).max(0),
        })
    }
}

impl Stage {
    pub fn allows(&self, cell: Cell, position: &str) -> bool {
        if cell.0 < 0 || cell.1 < 0 || cell.0 >= self.rows || cell.1 >= self.cols {
            return false;
        }
        let mask = match position {
            "MELEE" => 2,
            "RANGED" => 4,
            "ALL" => 6,
            _ => return false,
        };
        self.grid[cell.0 as usize][cell.1 as usize] & mask != 0
    }

    pub fn load(
        mode: &str,
        id: &str,
        buffs: &Value,
        journal: &Value,
        notes: &mut Vec<String>,
    ) -> Result<Self> {
        let (source, default_limit, default_horizon) = match mode {
            "tower" => ("tower-battles", 12, 600.0),
            "roguelike" => ("roguelike-battles", 8, 300.0),
            "quest" | "campaign" => (
                "stage-battles",
                12,
                if mode == "campaign" { 3600.0 } else { 300.0 },
            ),
            _ => bail!("不支持的战斗类型 {mode}"),
        };
        let raw = table(source)?
            .get(id)
            .with_context(|| format!("没有关卡 {id} 的战斗数据"))?;
        let rows_count = int(&raw["rows"]) as i32;
        let cols = int(&raw["cols"]) as i32;
        ensure!(
            rows_count > 0 && cols > 0 && array(&raw["tiles"]).len() == rows_count as usize,
            "{id} 缺少有效地形"
        );
        let mut grid = Vec::new();
        for row in array(&raw["tiles"]) {
            let bytes = s(row).as_bytes();
            ensure!(
                bytes.len() == cols as usize && bytes.iter().all(|b| (b'0'..=b'7').contains(b)),
                "{id} 的地形格无效"
            );
            grid.push(bytes.iter().map(|b| b - b'0').collect());
        }
        let mut duration = n(&journal["metadata"]["standardPlayTime"]);
        if duration > 3600.0 {
            duration /= 1000.0;
        }
        let requested = first_number(
            &[&buffs["horizonSeconds"], &raw["maxPlayTime"]],
            default_horizon,
        );
        let horizon = if duration > 0.0 {
            duration.clamp(1.0, 3600.0)
        } else {
            requested.clamp(30.0, default_horizon)
        };
        let mut routes = Vec::new();
        let mut route_ids = HashMap::new();
        for (key, points) in rows(&raw["routes"]) {
            if !array(points).is_empty() {
                route_ids.insert(key, routes.len());
                routes.push(Route::load(points)?);
            }
        }
        let mut spawns = Vec::new();
        let mut kinds = Vec::new();
        let mut by_id = HashMap::new();
        let mut estimated_last = 0.0_f64;
        let mut expand = |entries: &'static Value, trigger: f64| -> Result<()> {
            for group in array(entries) {
                let key = group[0].as_str().context("刷怪脚本缺少敌人 ID")?;
                let count = int(&group[1]);
                if count <= 0 {
                    continue;
                }
                let route_id = int(&group[4]).to_string();
                let route = *route_ids
                    .get(route_id.as_str())
                    .with_context(|| format!("{id} 缺少 {key} 的路线 {route_id}"))?;
                let kind = *by_id.entry(key).or_insert_with(|| {
                    kinds.push(key);
                    kinds.len() - 1
                });
                for index in 0..count {
                    let time = n(&group[2]) + index as f64 * n(&group[3]).max(0.0);
                    estimated_last = estimated_last.max(trigger + time);
                    spawns.push(Spawn {
                        time: time.max(0.0),
                        kind,
                        route,
                    });
                }
            }
            Ok(())
        };
        expand(&raw["spawns"], 0.0)?;
        for branch in array(&raw["branches"]) {
            // 分支实际刷怪按 time，保全危险等级估算另计装置的触发等待。
            expand(&branch["spawns"], n(&branch["trigger"]))?;
        }
        if !array(&raw["branches"]).is_empty() {
            notes.push("按关卡分支给出的预计触发时间推演装置刷怪".into());
        }
        ensure!(!spawns.is_empty(), "{id} 没有可核对的刷怪脚本");
        spawns.sort_by(|a, b| a.time.total_cmp(&b.time));
        let mut danger = 0.0;
        if mode == "tower" && raw["danger"].is_object() {
            let d = &raw["danger"];
            let last = estimated_last;
            let estimate = ((if last > 0.0 { last } else { 180.0 }) + 45.0)
                .min(horizon)
                .max(60.0);
            let interval = n(&d["interval"]);
            let gained = if interval > 0.0 {
                ((estimate - n(&d["delay"]).max(0.0)) / interval)
                    .floor()
                    .max(0.0)
            } else {
                0.0
            };
            danger = (int(&d["initStacks"]).max(0) as f64 + gained)
                .min(int(&d["maxStacks"]).max(0) as f64);
            notes.push(format!(
                "保全派驻按预计战斗时长 {estimate:.0} 秒计入 {danger:.0} 层危险等级"
            ));
            let blocked: Vec<_> = array(&d["buffBlacklist"])
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if !blocked.is_empty() {
                notes.push(format!("本关禁用装置或战术装备 {}", blocked.join("、")));
            }
        }
        let enemies = kinds
            .into_iter()
            .map(|key| Enemy::load(raw, key, danger, buffs))
            .collect::<Result<_>>()?;
        let cap = raw["characterLimit"]
            .as_i64()
            .filter(|&n| n > 0)
            .unwrap_or(default_limit);
        let limit = (buffs["maxDeploy"].as_i64().unwrap_or(cap).min(cap)
            + int(&buffs["maxDeployBonus"]))
        .max(1) as usize;
        let life = ((first_number(&[&buffs["lifePoint"], &raw["life"]], 3.0)
            + n(&buffs["lifePointAdd"]))
            * scale(&buffs["lifePointScale"]))
        .round() as i64;
        ensure!(life > 0, "{id} 初始生命点不足");
        let cost = &raw["cost"];
        let initial_cost = (first_number(&[&buffs["initialCost"], &cost[0]], 0.0)
            + n(&buffs["initialCostAdd"]))
        .max(0.0);
        let max_cost = (first_number(&[&buffs["maxCost"], &cost[1]], 99.0)
            + n(&buffs["maxCostAdd"]))
        .max(initial_cost);
        let cost_interval = first_number(&[&buffs["costIncreaseTime"], &cost[2]], 1.0)
            * scale(&buffs["costIncreaseTimeScale"]);
        Ok(Self {
            rows: rows_count,
            cols,
            grid,
            routes,
            enemies,
            spawns,
            limit,
            life,
            horizon,
            initial_cost,
            max_cost,
            cost_interval: if cost_interval > 0.0 {
                cost_interval.max(0.05)
            } else {
                f64::INFINITY
            },
        })
    }
}
