use super::{strategy::Opening, *};

fn layer_sets(record: &Value) -> (Vec<i64>, Vec<i64>) {
    let normal = number(&record["best"]);
    let hard = if yes(&record["unlockHard"]) {
        number(&record["hardBest"])
    } else {
        0
    };
    let claimed = list(&record["reward"]);
    (1..=normal.max(hard).clamp(0, 100)).partition(|layer| !claimed.iter().any(|n| n == *layer))
}

fn mission_ids<'a>(tower: &'a Tower, season: &'a Value) -> Vec<&'a str> {
    let id = text(&season["id"]);
    if id.is_empty() {
        return Vec::new();
    }
    let missions = &season["missions"];
    let group = &tower.data["missionGroup"][id]["missionIds"];
    if list(group).is_empty() {
        entries(missions).map(|(id, _)| id).collect()
    } else {
        strings(group)
            .filter(|id| missions[*id].is_object())
            .collect()
    }
}

pub(super) fn describe(ctx: &mut Context, tower: &Tower) -> String {
    let now = ctx.now();
    let season = tower.season(now);
    let records = &ctx.data["tower"]["outer"]["towers"];
    let saved = &ctx.data["tower"]["season"];
    let mut details = Vec::new();
    let mut ids = sorted_ids(&tower.data["towers"]);
    ids.extend(
        entries(records)
            .map(|(id, _)| id)
            .filter(|id| tower.data["towers"][*id].is_null()),
    );
    for id in ids {
        let record = &records[id];
        let normal = number(&record["best"]);
        let hard = number(&record["hardBest"]);
        let current = strings(&season["towers"]).any(|t| t == id);
        if normal == 0 && hard == 0 && !current {
            continue;
        }
        let row = &tower.data["towers"][id];
        let total = list(&row["levels"]).len();
        let hard_total = list(&row["hardLevels"]).len();
        let (pending, claimed) = layer_sets(record);
        let tag = if current { "（当期）" } else { "" };
        let mut line = format!(
            "{}{tag} 普通 {normal}/{total} 层，困难 {hard}/{hard_total} 层，待领 {} 层",
            tower.name(id),
            pending.len()
        );
        if !claimed.is_empty() {
            line.push_str(&format!("，已领 {claimed:?}"));
        }
        details.push(line);
    }
    let missions = &saved["missions"];
    for id in mission_ids(tower, saved) {
        let row = &missions[id];
        let desc = tower.data["missionData"][id]["description"]
            .as_str()
            .unwrap_or(id);
        let done = if yes(&row["hasRecv"]) {
            "已领取"
        } else if row["target"]
            .as_i64()
            .is_some_and(|t| number(&row["value"]) >= t)
        {
            "可领取"
        } else {
            "进行中"
        };
        details.push(format!(
            "赛季任务 {desc}（{}/{}，{done}）",
            number(&row["value"]),
            number(&row["target"])
        ));
    }
    let mut summary = if !text(&season["id"]).is_empty() {
        let days = (number(&season["endTs"]) - now + 86399) / 86400;
        format!("{}剩 {days} 天", text(&season["name"]))
    } else {
        "内置表未覆盖当前赛季".to_owned()
    };
    if entries(records).next().is_none() && entries(missions).next().is_none() {
        summary.push_str("，尚未参与");
    }
    for (kind, limit) in [
        ("lowerItemId", "lowerItemLimit"),
        ("higherItemId", "higherItemLimit"),
    ] {
        let id = text(&tower.data["detailConst"][kind]);
        if let Some(count) = saved["period"]["items"][id].as_i64() {
            details.push(format!(
                "本期{}已获得 {count}/{}",
                tower.item(id),
                tower.data["detailConst"][limit]
            ));
        }
    }
    for line in details {
        ctx.detail(line)
    }
    summary
}

#[derive(Default)]
pub(super) struct Rewards {
    layers: usize,
    missions: usize,
    items: BTreeMap<String, i64>,
    attempted: BTreeSet<(String, i64)>,
    missions_attempted: BTreeSet<String>,
    failed: usize,
}

impl Rewards {
    fn record(&mut self, response: &Value) {
        for item in list(&response["items"]) {
            let id = text(&item["id"]);
            let count = number(&item["count"]);
            if !id.is_empty() && count > 0 {
                *self.items.entry(id.to_owned()).or_default() += count;
            }
        }
    }

    pub fn claim(&mut self, ctx: &mut Context, tower: &Tower) -> Result<()> {
        let verb = if ctx.dry { "计划补领" } else { "补领" };
        if tower.config["claimLayers"] != false {
            for id in sorted_ids(&tower.data["towers"]) {
                let (mut layers, _) = layer_sets(&ctx.data["tower"]["outer"]["towers"][id]);
                // 普通与困难共用层号，接口也没有难度参数。结算后只补发新出现的层号。
                layers.retain(|&level| self.attempted.insert((id.to_owned(), level)));
                if layers.is_empty() {
                    continue;
                }
                let label = format!("{verb}{}第 {layers:?} 层首通奖励", tower.name(id));
                if !ctx.dry {
                    match tower.post(
                        ctx,
                        "/tower/layerReward",
                        json!({"tower": id, "layers": layers}),
                    ) {
                        Ok(response) => self.record(&response),
                        Err(error) => {
                            ctx.checkpoint()?;
                            self.failed += 1;
                            ctx.detail(format!("{label}失败，{error:#}"));
                            continue;
                        }
                    }
                }
                self.layers += layers.len();
                ctx.detail(label);
            }
        }
        if tower.config["claimMissions"] != false {
            let season = &ctx.data["tower"]["season"];
            let ids: Vec<String> = mission_ids(tower, season)
                .into_iter()
                .filter(|id| {
                    let row = &season["missions"][*id];
                    !yes(&row["hasRecv"])
                        && row["value"]
                            .as_i64()
                            .zip(row["target"].as_i64())
                            .is_some_and(|(v, t)| v >= t)
                        && self.missions_attempted.insert((*id).to_owned())
                })
                .map(str::to_owned)
                .collect();
            if !ids.is_empty() {
                let label = format!("{verb}赛季任务 {}", ids.join("、"));
                if !ctx.dry {
                    match tower.post(ctx, "/tower/seasonMissonsAward", json!({"missionIds": ids})) {
                        Ok(response) => self.record(&response),
                        Err(error) => {
                            ctx.checkpoint()?;
                            self.failed += 1;
                            ctx.detail(format!("{label}失败，{error:#}"));
                            return Ok(());
                        }
                    }
                }
                self.missions += ids.len();
                ctx.detail(label);
            }
        }
        Ok(())
    }

    pub fn summary(&self, tower: &Tower, dry: bool) -> String {
        let mut result = if self.layers + self.missions > 0 {
            let verb = if dry { "计划补领" } else { "补领" };
            format!("{verb} {} 层、{} 个赛季任务", self.layers, self.missions)
        } else if self.failed > 0 {
            "补领未完成".into()
        } else {
            "无待补领奖励".into()
        };
        if self.failed > 0 {
            result.push_str(&format!("，{} 笔补领失败", self.failed))
        }
        if !self.items.is_empty() {
            let items = self
                .items
                .iter()
                .map(|(id, count)| format!("{}×{count}", tower.item(id)))
                .collect::<Vec<_>>();
            result.push_str(&format!("，获得{}", items.join("、")));
        }
        result
    }
}

fn tickets(bucket: &Value, now: i64, required: usize) -> Vec<i64> {
    let mut rows: Vec<_> = entries(bucket)
        .filter_map(|(key, row)| {
            let ts = row["ts"].as_i64()?;
            let id = key.parse::<i64>().ok()?;
            let count = row["count"].as_u64()? as usize;
            (id > 0 && (ts < 0 || ts > now)).then_some((ts < 0, ts, id, count))
        })
        .collect();
    rows.sort_unstable();
    rows.into_iter()
        .flat_map(|(_, _, id, count)| std::iter::repeat(id).take(count))
        .take(required)
        .collect()
}

pub(super) fn sweep(ctx: &mut Context, tower: &Tower, opening: &Opening) -> Result<Option<String>> {
    let config = &tower.config["sweep"];
    if config["enabled"] != true {
        return Ok(None);
    }
    let item = text(&config["itemId"]);
    if item.is_empty() {
        return Ok(Some("未指定扫荡费用道具，已跳过".into()));
    }
    let id = &opening.id;
    if id.is_empty() {
        return Ok(Some("没有可扫荡的目标塔".into()));
    }
    let unlocked = if opening.hard {
        "canSweepHard"
    } else {
        "canSweep"
    };
    if !yes(&ctx.data["tower"]["outer"]["towers"][id][unlocked]) {
        return Ok(Some(format!("{}尚未解锁扫荡", tower.name(id))));
    }
    let mut body = json!({"tower": id, "isHard": i64::from(opening.hard), "itemId": item});
    let cost = tower.data["detailConst"]["sweepCostCount"]
        .as_u64()
        .context("缺少扫荡费用")? as usize;
    let bucket = &ctx.data["consumable"][item];
    if bucket.is_object() {
        let selected = tickets(bucket, ctx.now(), cost);
        if selected.len() < cost {
            return Ok(Some(format!(
                "扫荡跳过，{}需 {cost} 个，有效库存仅 {} 个",
                tower.item(item),
                selected.len()
            )));
        }
        body["instIds"] = json!(selected);
    } else if ctx.data["inventory"][item]
        .as_u64()
        .is_some_and(|have| have < cost as u64)
    {
        return Ok(Some(format!(
            "扫荡跳过，{}不足 {cost} 个",
            tower.item(item)
        )));
    }
    let label = format!("扫荡{}（消耗{}×{cost}）", tower.name(id), tower.item(item));
    if ctx.dry {
        return Ok(Some(format!("计划{label}")));
    }
    match tower.post(ctx, "/tower/sweepGame", body) {
        Ok(response) => {
            let mut gained = Vec::new();
            for (kind, key) in [("low", "lowerItemId"), ("high", "higherItemId")] {
                let reward = &response["reward"][kind];
                let delta = number(&reward["to"]) - number(&reward["from"]);
                if delta > 0 {
                    gained.push(format!(
                        "{}×{delta}",
                        tower.item(text(&tower.data["detailConst"][key]))
                    ));
                }
            }
            if !gained.is_empty() {
                ctx.detail(format!("{label}获得{}", gained.join("、")))
            }
            Ok(Some(format!("{label}完成")))
        }
        Err(error) => {
            ctx.checkpoint()?;
            ctx.detail(format!("{label}失败，{error:#}"));
            Ok(Some("扫荡未完成".into()))
        }
    }
}
