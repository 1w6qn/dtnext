use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde_json::{json, Value};

use super::{entries, item_name, list, number, rarity, strings, table, text, Context};

struct Operator {
    stars: i64,
    tags: BTreeSet<i64>,
}

struct Recruitment {
    names: BTreeMap<i64, &'static str>,
    special: BTreeMap<i64, i64>,
    manual: BTreeSet<i64>,
    pool: Vec<Operator>,
    minutes: i64,
    max_minutes: i64,
    min_stars: i64,
    max_stars: i64,
}

struct Plan {
    manual: bool,
    tags: Vec<i64>,
    special: i64,
    duration: i64,
    floor: i64,
    candidates: usize,
}

fn profession_tag(profession: &str) -> &'static str {
    match profession {
        "WARRIOR" => "近卫干员",
        "SNIPER" => "狙击干员",
        "TANK" => "重装干员",
        "MEDIC" => "医疗干员",
        "SUPPORT" => "辅助干员",
        "CASTER" => "术师干员",
        "SPECIAL" => "特种干员",
        "PIONEER" => "先锋干员",
        _ => "",
    }
}

fn recruit_pool(gacha: &Value, characters: &Value, names: &BTreeMap<i64, &str>) -> Vec<Operator> {
    let by_name: BTreeMap<_, _> = names.iter().map(|(&id, &name)| (name, id)).collect();
    let mut candidates = BTreeMap::<_, Vec<_>>::new();
    for (id, meta) in entries(characters).filter(|(_, meta)| meta["tagList"].is_array()) {
        candidates
            .entry(text(&meta["name"]))
            .or_default()
            .push((id, rarity(meta).unwrap_or(0)));
    }
    // 说明里的每行以星级和字面量 \n 开头，结束标记 </> 中的斜线不分隔干员。
    let mut selected = BTreeSet::new();
    let mut has_roster = false;
    for line in text(&gacha["recruitDetail"]).lines() {
        let Some((prefix, body)) = line.split_once("\\n") else {
            continue;
        };
        let stars = prefix.trim();
        if stars.is_empty() || !stars.chars().all(|c| c == '★') {
            continue;
        }
        let tier = stars.chars().count() as i64;
        let roster = body.replace("</>", "").replace("<@rc.eml>", "");
        for name in roster
            .split('/')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            has_roster = true;
            let Some(matches) = candidates.get(name) else {
                continue;
            };
            let exact = matches.iter().any(|&(_, star)| star == tier);
            selected.extend(
                matches
                    .iter()
                    .copied()
                    .filter(|&(_, star)| !exact || star == tier),
            );
        }
    }
    if !has_roster {
        selected.extend(candidates.into_values().flatten());
    }
    selected
        .into_iter()
        .map(|(id, stars)| {
            let meta = &characters[id];
            let profession = profession_tag(text(&meta["profession"]));
            let position = match text(&meta["position"]) {
                "MELEE" => "近战位",
                "RANGED" => "远程位",
                _ => "",
            };
            let tags = strings(&meta["tagList"])
                .chain([profession, position])
                .filter_map(|name| by_name.get(name).copied())
                .collect();
            Operator { stars, tags }
        })
        .collect()
}

impl Recruitment {
    fn load(config: &Value) -> Result<Self> {
        let gacha = table("gacha_table")?;
        let names = list(&gacha["gachaTags"])
            .iter()
            .map(|tag| (number(&tag["tagId"]), text(&tag["tagName"])))
            .collect();
        let pool = recruit_pool(gacha, table("character_table")?, &names);
        let raw = &gacha["specialTagRarityTable"];
        let mut special = BTreeMap::new();
        for (id, rarity) in entries(raw) {
            if let Ok(id) = id.parse::<i64>() {
                special.insert(id, number(&rarity[0]) + 1);
            }
        }
        for row in list(raw) {
            special.insert(number(&row["key"]), number(&row["value"][0]) + 1);
        }
        let manual = match config["manualTags"].as_array() {
            Some(tags) => tags.iter().filter_map(Value::as_i64).collect(),
            None => special
                .iter()
                .filter_map(|(&id, &stars)| (stars >= 6).then_some(id))
                .collect(),
        };
        let max_minutes = gacha["recruitPool"]["recruitConstants"]["maxRecruitTime"]
            .as_i64()
            .unwrap_or(540);
        let requested = (config["durationHours"].as_f64().unwrap_or(9.0) * 60.0).round() as i64;
        let minutes = requested.max(1).min(max_minutes);
        let ranges: BTreeMap<_, _> = entries(&gacha["recruitRarityTable"])
            .filter_map(|(key, row)| Some((key.parse::<i64>().ok()?, row)))
            .collect();
        let range = ranges
            .range(..=minutes)
            .next_back()
            .or_else(|| ranges.first_key_value());
        let (min_stars, max_stars) = match range {
            Some((_, row)) => (
                number(&row["rarityStart"]) + 1,
                row["rarityEnd"].as_i64().unwrap_or(5) + 1,
            ),
            None => (1, 6),
        };
        Ok(Self {
            names,
            special,
            manual,
            pool,
            minutes,
            max_minutes,
            min_stars,
            max_stars,
        })
    }

    fn labels(&self, tags: &[i64]) -> String {
        if tags.is_empty() {
            return "不选标签".into();
        }
        tags.iter()
            .map(|id| {
                self.names
                    .get(id)
                    .map_or_else(|| format!("#{id}"), |s| s.to_string())
            })
            .collect::<Vec<_>>()
            .join("/")
    }

    fn plan(&self, offered: &[i64]) -> Plan {
        let reserved: Vec<_> = offered
            .iter()
            .copied()
            .filter(|id| self.manual.contains(id))
            .collect();
        if !reserved.is_empty() {
            let floor = reserved
                .iter()
                .filter_map(|id| self.special.get(id))
                .copied()
                .max()
                .unwrap_or(0);
            return Plan {
                manual: true,
                tags: reserved,
                special: -1,
                duration: 0,
                floor,
                candidates: 0,
            };
        }
        if let Some((Reverse(stars), id)) = offered
            .iter()
            .filter_map(|&id| Some((Reverse(*self.special.get(&id)?), id)))
            .min()
        {
            return Plan {
                manual: false,
                tags: vec![id],
                special: id,
                duration: self.max_minutes * 60,
                floor: stars,
                candidates: 0,
            };
        }
        let mut subsets = vec![Vec::new()];
        for &tag in offered {
            if !self.pool.iter().any(|op| op.tags.contains(&tag)) {
                continue;
            }
            for i in 0..subsets.len() {
                if subsets[i].len() < 3 {
                    let mut next = subsets[i].clone();
                    next.push(tag);
                    subsets.push(next);
                }
            }
        }
        let best = subsets
            .into_iter()
            .filter_map(|tags| {
                let mut size = 0;
                let mut floor = i64::MAX;
                for op in &self.pool {
                    if (self.min_stars..=self.max_stars).contains(&op.stars)
                        && tags.iter().all(|id| op.tags.contains(id))
                    {
                        size += 1;
                        floor = floor.min(op.stars);
                    }
                }
                (size > 0).then_some((Reverse(floor), tags.len(), size, tags))
            })
            .min();
        let (Reverse(floor), _, candidates, mut tags) =
            best.unwrap_or((Reverse(self.min_stars), 0, 0, Vec::new()));
        if floor < 4 {
            tags.clear();
        }
        Plan {
            manual: false,
            tags,
            special: -1,
            duration: self.minutes * 60,
            floor,
            candidates,
        }
    }
}

fn slot<'a>(ctx: &'a Context, key: &str) -> &'a Value {
    &ctx.data["recruit"]["normal"]["slots"][key]
}

fn offered(slot: &Value) -> Vec<i64> {
    let mut tags: Vec<_> = list(&slot["tags"])
        .iter()
        .filter_map(Value::as_i64)
        .filter(|id| *id > 0)
        .collect();
    tags.sort_unstable();
    tags.dedup();
    tags
}

fn claimable(slot: &Value, now: i64) -> bool {
    let finished = number(&slot["realFinishTs"]);
    slot["state"] == 3 || (finished > 0 && finished <= now)
}

#[derive(Default)]
struct Counts {
    finished: usize,
    started: usize,
    refreshes: usize,
    expedited: i64,
}

fn handle_slot(
    ctx: &mut Context,
    rules: &Recruitment,
    id: i64,
    counts: &mut Counts,
) -> Result<bool> {
    let key = id.to_string();
    let current = slot(ctx, &key);
    let now = ctx.now();
    let finished = claimable(current, now);
    if finished || current["state"] == 2 {
        if !finished {
            let remaining = (number(&current["maxFinishTs"]) - now).max(0);
            let stock = number(&ctx.data["status"]["instantFinishTicket"]);
            if ctx.config["recruit"]["useExpedite"] != true
                || stock <= counts.expedited
                || remaining == 0
            {
                ctx.detail(format!(
                    "槽位 {id} 招募中，剩余 {} 分钟",
                    (remaining + 30) / 60
                ));
                return Ok(true);
            }
            if ctx.dry {
                counts.expedited += 1;
                ctx.detail(format!("[演练] 槽位 {id} 使用加急许可后领取"));
                counts.finished += 1;
                return Ok(true);
            }
            ctx.post("/gacha/boostNormalGacha", json!({"slotId": id, "buy": 0}))?;
            ctx.detail(format!("槽位 {id} 使用加急许可"));
        }
        if ctx.dry {
            ctx.detail(format!(
                "[演练] 槽位 {id} 领取招募结果，领取后才能获得新标签"
            ));
            counts.finished += 1;
            return Ok(true);
        }
        let response = ctx.post("/gacha/finishNormalGacha", json!({"slotId": id}))?;
        counts.finished += 1;
        let char = &response["charGet"];
        let char_id = text(&char["charId"]);
        let name = table("character_table")?[char_id]["name"]
            .as_str()
            .unwrap_or(char_id);
        let items = table("item_table")?;
        let drops = list(&char["itemGet"])
            .iter()
            .map(|item| item_name(items, text(&item["id"])))
            .collect::<Vec<_>>()
            .join("、");
        ctx.detail(
            format!("槽位 {id} 已领取 {name} {drops}")
                .trim_end()
                .to_owned(),
        );
        let updated = slot(ctx, &key);
        if updated["state"] != 1 || claimable(updated, ctx.now()) {
            ctx.detail(format!("槽位 {id} 领取后状态未刷新，本次不再招募"));
            return Ok(true);
        }
    }
    if slot(ctx, &key)["state"] != 1 {
        return Ok(true);
    }
    let reserve = ctx.config["recruit"]["minLicenseReserve"]
        .as_i64()
        .unwrap_or(1)
        .max(0);
    let licenses = number(&ctx.data["status"]["recruitLicense"]);
    let available = if ctx.dry {
        licenses - counts.started as i64
    } else {
        licenses
    };
    if available <= reserve {
        ctx.detail(format!(
            "招聘许可剩余 {available}（保留 {reserve}），停止招募"
        ));
        return Ok(false);
    }
    let tags = offered(slot(ctx, &key));
    if tags.is_empty() {
        ctx.detail(format!("槽位 {id} 没有标签，跳过"));
        return Ok(true);
    }
    let mut plan = rules.plan(&tags);
    let refreshes = entries(&ctx.data["building"]["rooms"]["HIRE"])
        .next()
        .map_or(0, |(_, room)| number(&room["refreshCount"]));
    if plan.tags.is_empty() && refreshes > if ctx.dry { counts.refreshes as i64 } else { 0 } {
        if ctx.dry {
            counts.refreshes += 1;
            ctx.detail(format!("[演练] 槽位 {id} 刷新标签"));
            return Ok(true);
        }
        ctx.post("/gacha/refreshTags", json!({"slotId": id}))?;
        counts.refreshes += 1;
        let updated = slot(ctx, &key);
        let tags = offered(updated);
        if updated["state"] != 1 || tags.is_empty() {
            ctx.detail(format!("槽位 {id} 刷新后未确认标签，停止处理该槽位"));
            return Ok(true);
        }
        ctx.detail(format!("槽位 {id} 刷新标签 → {}", rules.labels(&tags)));
        plan = rules.plan(&tags);
    }
    let names = rules.labels(&plan.tags);
    if plan.manual {
        let note = format!("槽位 {id} 出现保留标签「{names}」，等待人工处理");
        ctx.detail(note.clone());
        ctx.highlight(note);
        return Ok(true);
    }
    let reason = if plan.tags.is_empty() {
        format!(
            "{}★–{}★ 区间没有 4★ 以上保底组合",
            rules.min_stars, rules.max_stars
        )
    } else if plan.special != -1 {
        format!("{}★ 保底", plan.floor)
    } else {
        format!("{}★ 保底，候选 {} 名", plan.floor, plan.candidates)
    };
    if !ctx.dry {
        ctx.post("/gacha/normalGacha", json!({
            "slotId": id, "tagList": plan.tags, "specialTagId": plan.special, "duration": plan.duration,
        }))?;
        if plan.floor >= 5 {
            ctx.highlight(format!("槽位 {id} {}★ 保底，{names}", plan.floor));
        }
    }
    counts.started += 1;
    let prefix = if ctx.dry { "[演练] " } else { "" };
    ctx.detail(format!(
        "{prefix}槽位 {id} {names}，{reason}，招募 {} 分钟",
        plan.duration / 60
    ));
    Ok(true)
}

pub(crate) fn recruit(ctx: &mut Context) -> Result<String> {
    let rules = Recruitment::load(&ctx.config["recruit"])?;
    let ids: BTreeSet<_> = entries(&ctx.data["recruit"]["normal"]["slots"])
        .filter_map(|(key, _)| key.parse::<i64>().ok())
        .collect();
    let mut counts = Counts::default();
    for id in ids {
        match handle_slot(ctx, &rules, id, &mut counts) {
            Ok(true) => {}
            Ok(false) => break,
            Err(error) => {
                ctx.checkpoint()?;
                ctx.detail(format!("槽位 {id} 处理失败，跳过（{error}）"));
            }
        }
    }
    let mut actions = Vec::new();
    for (label, count) in [
        ("完成", counts.finished),
        ("刷新", counts.refreshes),
        ("新开", counts.started),
    ] {
        if count > 0 {
            actions.push(format!("{label} {count} 个"));
        }
    }
    if actions.is_empty() {
        return Ok("没有可操作的招募槽位".into());
    }
    let prefix = if ctx.dry { "[演练] 计划" } else { "" };
    Ok(format!("{prefix}公开招募，{}", actions.join("，")))
}
