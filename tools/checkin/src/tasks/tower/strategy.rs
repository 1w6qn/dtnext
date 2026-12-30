use super::*;

pub(super) fn load_plan(ctx: &mut Context, source: &Value) -> Value {
    let file = text(&source["file"]);
    let parse = || -> Result<Value> {
        let raw = if !file.is_empty() {
            crate::config::load(std::path::Path::new(file))?
        } else if let Some(s) = source["json"].as_str() {
            serde_json::from_str(s.trim_start_matches('\u{feff}').trim())?
        } else {
            source["json"].clone()
        };
        ensure!(raw.is_object(), "保全作业须为 JSON 对象");
        Ok(raw)
    };
    if file.is_empty() && source["json"].is_null() {
        return Value::Null;
    }
    let mut plan = match parse() {
        Ok(plan) => plan,
        Err(error) => {
            ctx.detail(format!("作业读取失败，按存档和内置表选择，{error:#}"));
            return Value::Null;
        }
    };
    if !text(&plan["type"]).eq_ignore_ascii_case("SSS") {
        ctx.detail("作业未标注 SSS 类型，按保全派驻解析");
    }
    if text(&plan["stage_name"]).is_empty() {
        ctx.detail("作业缺少地图名，按配置或当前赛季选塔");
    }
    if !matches!(
        text(&plan["strategy"]).to_ascii_uppercase().as_str(),
        "" | "OPTIMIZE" | "优选策略"
    ) {
        ctx.detail("保全开局采用优选策略 OPTIMIZE");
    }
    for (key, limit) in [
        ("opers", 100),
        ("groups", 50),
        ("stages", 50),
        ("equipment", 8),
        ("drops", usize::MAX),
        ("blacklist", usize::MAX),
    ] {
        let Some(value) = plan.get_mut(key) else {
            continue;
        };
        let Some(rows) = value.as_array_mut() else {
            ctx.detail(format!("作业 {key} 格式错误，已忽略"));
            *value = json!([]);
            continue;
        };
        if rows.len() > limit {
            ctx.detail(format!("作业 {key} 超出上限，仅取前 {limit} 项"));
            rows.truncate(limit);
        }
        let before = rows.len();
        rows.retain(|row| match key {
            "stages" => !text(&row["stage_name"]).is_empty(),
            "opers" => !text(&row["name"]).is_empty(),
            "groups" => !text(&row["name"]).is_empty() && !list(&row["opers"]).is_empty(),
            _ => !text(row).is_empty(),
        });
        if rows.len() != before {
            ctx.detail(format!(
                "作业 {key} 忽略 {} 个无效条目",
                before - rows.len()
            ));
        }
    }
    ctx.detail(format!(
        "已读入保全作业，{} 层，{} 名指定干员，{} 组候选",
        list(&plan["stages"]).len(),
        list(&plan["opers"]).len(),
        list(&plan["groups"]).len()
    ));
    plan
}

fn matches_level(row: &Value, id: &str, wanted: &str) -> bool {
    !wanted.is_empty()
        && (id.eq_ignore_ascii_case(wanted)
            || ["id", "name", "code", "levelId"]
                .iter()
                .any(|key| text(&row[*key]).eq_ignore_ascii_case(wanted)))
}

impl Tower {
    pub(super) fn stage(&self, layer: &str) -> Option<(usize, &Value)> {
        let level = &self.data["levels"][layer];
        list(&self.plan["stages"])
            .iter()
            .enumerate()
            .find(|(_, stage)| matches_level(level, layer, text(&stage["stage_name"])))
    }

    fn plan_tower(&self) -> Option<&str> {
        let wanted = text(&self.plan["stage_name"]);
        if wanted.is_empty() {
            return None;
        }
        let towers = &self.data["towers"];
        if let Some((id, _)) = entries(towers).find(|(id, row)| {
            id.eq_ignore_ascii_case(wanted) || text(&row["name"]).eq_ignore_ascii_case(wanted)
        }) {
            return Some(id);
        }
        let lookup = |level: &str| {
            entries(towers)
                .find(|(_, row)| {
                    strings(&row["levels"])
                        .chain(strings(&row["hardLevels"]))
                        .any(|id| id.eq_ignore_ascii_case(level))
                })
                .map(|(id, _)| id)
        };
        entries(&self.data["levels"])
            .filter(|(id, level)| matches_level(level, id, wanted))
            .filter_map(|(key, level)| {
                let id = text(&level["towerId"]);
                let matched = if towers[id].is_object() {
                    id
                } else {
                    lookup(key)?
                };
                Some((number(&level["layerNum"]), key, matched))
            })
            .min()
            .map(|(_, _, id)| id)
            .or_else(|| lookup(wanted))
    }

    fn target(&self, ctx: &mut Context) -> (String, bool, &'static str) {
        let towers = &self.data["towers"];
        for (id, reason) in [
            (text(&self.config["towerId"]), "配置指定"),
            (self.plan_tower().unwrap_or_default(), "作业地图"),
        ] {
            if id.is_empty() {
                continue;
            }
            if !towers[id].is_object() {
                ctx.detail(format!("未收录目标塔 {id}，继续自动选择"));
                continue;
            }
            let hard = self.config["isHard"] == true;
            let unlocked = !list(&towers[id]["hardLevels"]).is_empty()
                && yes(&ctx.data["tower"]["outer"]["towers"][id]["unlockHard"]);
            if hard && !unlocked {
                ctx.detail("目标塔困难关卡未开放，改用普通模式")
            }
            return (id.into(), hard && unlocked, reason);
        }
        let season = self.season(ctx.now());
        for (hard, levels, best) in [(false, "levels", "best"), (true, "hardLevels", "hardBest")] {
            for id in strings(&season["towers"]) {
                let record = &ctx.data["tower"]["outer"]["towers"][id];
                if hard && !yes(&record["unlockHard"]) {
                    continue;
                }
                let total = list(&towers[id][levels]).len() as i64;
                if total > 0 && number(&record[best]) < total {
                    return (id.into(), hard, "当期赛季尚未通关");
                }
            }
        }
        if let Some(id) = sorted_ids(towers).into_iter().find(|id| {
            matches!(text(&towers[*id]["towerType"]), "TRAINING" | "0")
                || towers[*id]["towerType"] == 0
        }) {
            return (id.into(), false, "当期没有可选目标，使用训练塔");
        }
        (String::new(), false, "当前没有可用目标塔")
    }

    fn card(&self, section: &str, query: &str) -> Option<&str> {
        if query.is_empty() {
            return None;
        }
        entries(&self.data[section])
            .find(|(id, row)| *id == query || text(&row["name"]).eq_ignore_ascii_case(query))
            .map(|(id, _)| id)
    }

    fn cards(&self, ctx: &mut Context, tower: &str) -> (String, String) {
        let main = &self.data["mainCards"];
        let previous = list(&ctx.data["tower"]["outer"]["pickedGodCard"][tower])
            .last()
            .map(text)
            .unwrap_or_default()
            .to_owned();
        let mut selected = None;
        for wanted in [
            text(&self.config["godCardId"]),
            text(&self.plan["buff"]),
            &previous,
        ] {
            if wanted.is_empty() {
                continue;
            }
            selected = self.card("mainCards", wanted);
            if selected.is_some() {
                break;
            }
            ctx.detail(format!("主神卡 {wanted} 不在内置表中，继续选择"));
        }
        let id = selected.or_else(|| entries(main)
            .filter(|(_, row)| matches!(text(&row["linkedTowerId"]), link if link.is_empty() || link == tower))
            .min_by_key(|(id, row)| (text(&row["linkedTowerId"]).is_empty(), row["sortId"].as_i64().unwrap_or(i64::MAX), *id))
            .map(|(id, _)| id)).unwrap_or_default();
        let sub = self
            .card("subCards", text(&self.config["subGodCardId"]))
            .or_else(|| {
                strings(&main[id]["subCardIds"])
                    .find(|card| self.data["subCards"][*card].is_object())
            })
            .unwrap_or_default();
        (id.into(), sub.into())
    }

    fn tactical(&self, saved: &Value) -> Value {
        let table = &self.data["tacticalBuffs"];
        let ids = sorted_ids(table);
        let mut output = json!({});
        for role in squad::ROLES {
            let valid = |id: &str| squad::role(text(&table[id]["profession"])) == role;
            let wanted = [&self.config["tactical"], saved]
                .into_iter()
                .find_map(|choices| {
                    entries(choices)
                        .find(|(key, id)| squad::role(key) == role && valid(text(id)))
                        .map(|(_, id)| text(id))
                });
            if let Some(id) = wanted.or_else(|| {
                ids.iter()
                    .copied()
                    .find(|id| valid(id) && yes(&table[*id]["isDefaultActive"]))
            }) {
                output[role] = json!(id);
            }
        }
        output
    }
}

pub(super) struct Opening {
    pub id: String,
    pub hard: bool,
    pub main: String,
    pub sub: String,
    pub tactical: Value,
    pub slots: Vec<Value>,
    pub levels: Vec<String>,
    pub equipment: Vec<String>,
    reason: &'static str,
}

impl Opening {
    pub fn resolve(ctx: &mut Context, tower: &Tower) -> Self {
        let (id, hard, reason) = tower.target(ctx);
        let (main, sub) = tower.cards(ctx, &id);
        let tactical = tower.tactical(&ctx.data["tower"]["outer"]["tactical"]);
        let levels: Vec<_> =
            strings(&tower.data["towers"][&id][if hard { "hardLevels" } else { "levels" }])
                .map(str::to_owned)
                .collect();
        let slots = if tower.config["autoBattle"] == true || ctx.dry {
            squad::slots(ctx, tower)
        } else {
            Vec::new()
        };
        let choices = tower
            .config
            .get("equipmentChoices")
            .filter(|v| v.is_array())
            .unwrap_or(&tower.plan["equipment"]);
        let mut equipment: Vec<_> = list(choices)
            .iter()
            .take(8)
            .map(|v| text(v).to_ascii_uppercase())
            .collect();
        let best = number(
            &ctx.data["tower"]["outer"]["towers"][&id][if hard { "hardBest" } else { "best" }],
        );
        if best < levels.len() as i64 && equipment.iter().any(|choice| choice == "B") {
            ctx.detail("目标塔尚未全通，B 型战术装备按 A 型计算");
            for choice in &mut equipment {
                if choice == "B" {
                    *choice = "A".into()
                }
            }
        }
        Self {
            id,
            hard,
            main,
            sub,
            tactical,
            slots,
            levels,
            equipment,
            reason,
        }
    }

    pub fn missing_battle(&self, ctx: &mut Context) -> Result<bool> {
        let battles = table("tower-battles")?;
        for id in &self.levels {
            if !battles[id].is_object() {
                ctx.detail(format!("未收录 {id} 的战斗数据，跳过自动作战"));
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn describe(&self, ctx: &mut Context, tower: &Tower) {
        if self.id.is_empty() {
            ctx.detail(self.reason);
            return;
        }
        let mode = if self.hard { "困难" } else { "普通" };
        ctx.detail(format!(
            "目标为{} {}模式，{} 层，{}",
            tower.name(&self.id),
            mode,
            self.levels.len(),
            self.reason
        ));
        let names = self
            .levels
            .iter()
            .map(|id| tower.data["levels"][id]["name"].as_str().unwrap_or(id))
            .collect::<Vec<_>>();
        ctx.detail(format!("塔层顺序 {}", names.join("、")));
        let unmatched: Vec<_> = list(&tower.plan["stages"])
            .iter()
            .map(|row| text(&row["stage_name"]))
            .filter(|name| {
                !self
                    .levels
                    .iter()
                    .any(|id| matches_level(&tower.data["levels"][id], id, name))
            })
            .collect();
        if !unmatched.is_empty() {
            ctx.detail(format!("未匹配的作业层名 {}", unmatched.join("、")));
        }
        let main = tower.data["mainCards"][&self.main]["name"]
            .as_str()
            .unwrap_or("无");
        let sub = tower.data["subCards"][&self.sub]["name"]
            .as_str()
            .unwrap_or("无");
        ctx.detail(format!(
            "主神卡 {main}，副神卡 {sub}，战术 {}",
            self.tactical
        ));
        if !self.equipment.is_empty() {
            ctx.detail(format!("各职业战术装备 {}", self.equipment.join("/")));
        }
        let squad = squad::members(&ctx.data, tower, &self.slots, false);
        let labels: Vec<_> = list(&squad)
            .iter()
            .map(|op| {
                format!(
                    "{}（技能{}）",
                    text(&op["name"]),
                    number(&op["skillIndex"]) + 1
                )
            })
            .collect();
        ctx.detail(format!(
            "初始编队 {} 人，{}",
            self.slots.len(),
            labels.join("、")
        ));
    }
}
