use super::*;
use dtnext_data::record::key_values;

pub(super) fn pool(detail: Record<'_>, zone: &str, theme: &str) -> Vec<i64> {
    if let Some(data) = detail.dict_record("RollNodeData", zone) {
        let groups = key_values(data.list("Groups"))
            .filter_map(|(_, g)| g.i64("NodeType"))
            .collect::<Vec<_>>();
        if !groups.is_empty() {
            return groups;
        }
    }
    match theme {
        "rogue_1" => vec![1, 2, 32, 16, 64, 128],
        "rogue_2" => vec![1, 2, 32, 16, 512, 1024, 128, 16384, 2048, 8192],
        "rogue_3" => vec![1, 2, 32, 16, 512, 1024, 128, 2048, 8192, 4096],
        "rogue_6" => vec![
            1, 2, 32, 16, 512, 1024, 2048, 4096, 67108864, 268435456, 134217728,
        ],
        _ => vec![1, 2, 32, 512, 4096],
    }
}

pub(super) fn choose_stage(
    s: &mut PlayerState,
    detail: Record<'_>,
    theme: &str,
    floor: i64,
    kind: i64,
    address: &str,
    used: &[String],
) -> RuleResult<String> {
    let prefix = theme.replace("rogue_", "ro");
    let layer = floor.min(if matches!(theme, "rogue_4" | "rogue_5" | "rogue_6") {
        7
    } else {
        6
    });
    if kind == 134217728 {
        detail
            .dict_record("Stages", "ro6_s_1")
            .or_internal("没有居民据点关卡")?;
        return Ok("ro6_s_1".to_owned());
    }
    let stem = match kind {
        4 if floor == 3 => format!("{prefix}_b_"),
        4 => return Ok(route::evaluate(s, detail, theme, floor)?.boss),
        2 => format!("{prefix}_e_{layer}_"),
        _ => format!("{prefix}_n_{layer}_"),
    };
    let mut entries = key_values(detail.list("Stages"))
        .filter_map(|(id, _)| {
            let tail = id.strip_prefix(&stem)?.parse::<i64>().ok()?;
            (kind != 4 || tail <= if theme == "rogue_1" { 5 } else { 3 }).then_some(id)
        })
        .collect::<Vec<_>>();
    RuleError::internal_if(entries.is_empty(), "当前楼层没有可用关卡")?;
    if entries.iter().any(|id| !used.iter().any(|u| u == id)) {
        entries.retain(|id| !used.iter().any(|u| u == id));
    }
    Ok(entries[random::below(s, "stage", address, entries.len())?].to_owned())
}

fn widths(theme: &str, floor: i64, zone: &str, special: bool) -> &'static [usize] {
    if theme == "rogue_6" {
        return &[5, 5, 5, 5, 5];
    }
    if zone.starts_with("zone_sky_") {
        return &[1, 2, 3, 3, 3, 2, 1];
    }
    if special {
        return &[2, 3];
    }
    // 连续样本可确定列容量及出入口，但不能确定官方各模板的抽取权重。
    match (theme, floor) {
        ("rogue_1", 1) => &[1, 3, 1, 4, 3, 1],
        ("rogue_2", 1) => &[1, 2, 1, 2, 1],
        ("rogue_2", 2) => &[2, 2, 2, 1, 2],
        ("rogue_2", 3) => &[2, 1, 2, 3, 3, 1],
        ("rogue_2", 4) => &[2, 2, 3, 2, 3, 2],
        ("rogue_2", 5) => &[2, 1, 3, 3, 4, 3, 1],
        (_, 1) => &[2, 3, 2, 2],
        (_, 2) => &[2, 2, 3, 2],
        (_, 3) => &[3, 4, 4, 3, 1],
        (_, 4) => &[3, 4, 3, 3, 3],
        (_, 5) => &[3, 4, 4, 4, 4, 1],
        _ => &[2, 2, 1, 1],
    }
}

fn edges(cols: &[usize], x: usize, y: usize, keys: bool, grid: bool) -> Vec<Value> {
    let mut next = vec![];
    if grid {
        for (i, j) in [
            (x.wrapping_sub(1), y),
            (x + 1, y),
            (x, y.wrapping_sub(1)),
            (x, y + 1),
        ] {
            if cols.get(i).is_some_and(|n| j < *n) {
                next.push(json!({"x":i,"y":j}));
            }
        }
        return next;
    }
    let Some(&to) = cols.get(x + 1) else {
        return next;
    };
    let from = cols[x];
    for j in 0..to {
        if j * from < (y + 1) * to && (j + 1) * from > y * to {
            next.push(json!({"x":x+1,"y":j}));
        } else if keys && x > 0 && to > from && j * from == (y + 1) * to {
            next.push(json!({"x":x+1,"y":j,"key":true}));
        }
    }
    if x > 0 && keys {
        for j in [y.wrapping_sub(1), y + 1] {
            if j < from {
                next.push(json!({"x":x,"y":j,"key":true}));
            }
        }
    }
    next
}

pub(super) fn create(
    s: &mut PlayerState,
    p: &Package,
    theme: &str,
    zone: &str,
    index: i64,
    floor: i64,
    special: bool,
) -> RuleResult<(Value, Value)> {
    let detail = details(p, theme)?;
    detail
        .dict_record("Zones", zone)
        .or_internal("内容包缺少目标区域")?;
    let grid = theme == "rogue_6";
    let custom = ext::ext_get(s, &["rlv2", "run", "customMap", zone]);
    let widths_override = custom
        .as_ref()
        .and_then(|v| v.get("widths"))
        .map(|v| serde_json::from_value::<Vec<usize>>(v.clone()))
        .transpose()?;
    if let Some(width) = &widths_override {
        RuleError::internal_if(
            grid || width.is_empty() || width.iter().any(|&n| n == 0 || n > 100),
            "自定义区域列高无效",
        )?;
    }
    let cols = widths_override
        .as_deref()
        .unwrap_or_else(|| widths(theme, floor, zone, special));
    let keys = detail
        .table("GameConst")
        .and_then(|c| c.nonempty_str("UnlockRouteItemId"))
        .is_some();
    let mut nodes = json!({});
    let mut truth = json!({});
    let mut used = vec![];
    let mut pool = pool(detail, zone, theme);
    if special {
        pool.retain(|&ty| !matches!(ty, 8192 | 1048576 | 4194304));
    }
    if floor == 1 {
        pool.retain(|&ty| !matches!(ty, 8192 | 16384 | 2048 | 134217728));
    }
    if grid
        && (matches!(floor, 3 | 6)
            || s.get_i64_or_zero(&["rlv2", "current", "game", "modeGrade"]) < 4)
    {
        pool.retain(|&ty| ty != 134217728);
    }
    let shop = if theme == "rogue_1" { 8 } else { 4096 };
    let boss = !special && (floor == 3 || floor >= 5);
    let mut kinds = pool.clone();
    for (x, &width) in cols.iter().enumerate() {
        let last = x + 1 == cols.len();
        for y in 0..width {
            let key = (x * 100 + y).to_string();
            let addr = format!("{index}/{key}");
            let end = last && (!grid || y == width / 2 || (!boss && !special && y == 0));
            let kind = if grid && x == 0 && y == width / 2 {
                268435456
            } else if end && boss {
                4
            } else if grid && end && y == 0 {
                16777216
            } else if grid && end {
                8388608
            } else if grid && x == 1 && y == width / 2 {
                1
            } else if grid && x == 2 && y == 0 {
                4096
            } else if grid && x == 2 && y == width - 1 && !special {
                4194304
            } else if !grid && special && theme == "rogue_3" {
                if y % 2 == 0 {
                    2
                } else {
                    1
                }
            } else if !grid && !special && floor == 1 && x == 0 {
                1
            } else if !grid && !special && end && (floor == 1 || theme == "rogue_1") && y == 0 {
                shop
            } else if !grid && !special && end && matches!(floor, 2 | 4) && theme != "rogue_1" {
                512
            } else if !grid && !special && x == 1 && y == 0 && floor >= 2 {
                shop
            } else if !grid
                && !special
                && x + 2 == cols.len()
                && floor == 5
                && matches!(theme, "rogue_3" | "rogue_4" | "rogue_5")
            {
                32768
            } else if !grid && !special && floor >= 2 && x == 2 && y == 0 && theme == "rogue_4" {
                131072
            } else if !grid && !special && x == 2 && y == 1 && theme == "rogue_5" {
                1048576
            } else {
                if kinds.is_empty() {
                    kinds.clone_from(&pool);
                }
                let choice = random::below(s, "node", &addr, kinds.len())?;
                kinds.remove(choice)
            };
            let mut node = json!({"index":key,"pos":{"x":x,"y":y},"type":kind,"next":edges(cols,x,y,keys,grid)});
            if end {
                node["zone_end"] = json!(true)
            }
            truth[&key] = json!({"type":kind});
            if matches!(kind, 1 | 2 | 4 | 134217728) {
                let stage = if zone.starts_with("zone_sky_") {
                    let pool = key_values(detail.list("Stages"))
                        .map(|(k, _)| k)
                        .filter(|id| {
                            id.strip_prefix("ro5_sv_")
                                .is_some_and(|v| v.parse::<u32>().is_ok())
                        })
                        .collect::<Vec<_>>();
                    pool[random::below(s, "skyStage", &addr, pool.len())?].to_owned()
                } else {
                    choose_stage(s, detail, theme, floor, kind, &addr, &used)?
                };
                truth[&key]["stage"] = json!(stage);
                used.push(stage);
            }
            if theme == "rogue_4" && !matches!(kind, 4 | 32768 | 65536) {
                node["refresh"] = json!({"count":0,"cost":1});
            }
            nodes[&key] = node;
        }
    }
    Ok((
        json!({"id":zone,"index":index,"type":if special{"SP"}else{"NORMAL"},"nodes":nodes,"variation":[]}),
        truth,
    ))
}
