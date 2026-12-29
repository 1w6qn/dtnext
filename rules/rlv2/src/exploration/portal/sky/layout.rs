use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    Feishi,
    Jinxi,
}

impl Layout {
    pub(super) fn origin(self) -> (i64, i64) {
        match self {
            Self::Feishi => (4, 3),
            Self::Jinxi => (1, 3),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct NodeKind {
    pub(super) name: &'static str,
    pub(super) value: i64,
}

pub(super) const ORIGIN: NodeKind = NodeKind {
    name: "ORIGIN",
    value: 1,
};

const BATTLE: NodeKind = NodeKind {
    name: "BATTLE",
    value: 2,
};

const BATTLE_HARD: NodeKind = NodeKind {
    name: "BATTLE_HARD",
    value: 512,
};

pub(super) const TRIAL_GATE: NodeKind = NodeKind {
    name: "TRIAL_GATE",
    value: 4,
};

pub(super) const INCIDENT: NodeKind = NodeKind {
    name: "INCIDENT",
    value: 8,
};

pub(super) const INCIDENT_BOSS: NodeKind = NodeKind {
    name: "INCIDENT_BOSS",
    value: 1024,
};

const TREASURE: NodeKind = NodeKind {
    name: "TREASURE",
    value: 16,
};

const SHOP: NodeKind = NodeKind {
    name: "SHOP",
    value: 32,
};

const SACRIFICE: NodeKind = NodeKind {
    name: "SACRIFICE",
    value: 64,
};

const ENTERTAINMENT: NodeKind = NodeKind {
    name: "ENTERTAINMENT",
    value: 128,
};

const MARKET: NodeKind = NodeKind {
    name: "MARKET",
    value: 256,
};

const INCIDENT_BOSS_ONLY: NodeKind = NodeKind {
    name: "INCIDENT_BOSS_ONLY",
    value: 2048,
};

pub(super) const KINDS: [NodeKind; 12] = [
    ORIGIN, BATTLE, BATTLE_HARD, TRIAL_GATE, INCIDENT, INCIDENT_BOSS, INCIDENT_BOSS_ONLY,
    TREASURE, SHOP, SACRIFICE, ENTERTAINMENT, MARKET,
];

// PRTS 快照未收录该布局权重；此分布复用本地参考实现，属于待实测确认的行为。
const FEISHI_WEIGHTS: [(NodeKind, usize); 8] = [
    (BATTLE, 30),
    (TRIAL_GATE, 22),
    (INCIDENT, 16),
    (TREASURE, 10),
    (SHOP, 6),
    (SACRIFICE, 4),
    (ENTERTAINMENT, 4),
    (MARKET, 3),
];

fn weighted_kind(rng: &mut SeededRng) -> NodeKind {
    let total: usize = FEISHI_WEIGHTS.iter().map(|(_, weight)| *weight).sum();
    dtnext_rules_core::random::weighted_pick(rng, total, FEISHI_WEIGHTS).unwrap_or(BATTLE)
}

pub(super) fn sky_subtypes(pkg: &Package, sky_data: &Record<'_>) -> BTreeMap<String, Vec<i64>> {
    let mut out = BTreeMap::<String, Vec<i64>>::new();
    for row in sky_data.records("SubTypeData") {
        let (Some(kind), Some(subtype)) = (row.i64("EvtType"), row.i64("SubTypeId")) else {
            continue;
        };
        if let Some(name) = pkg.enum_name("enum__Torappu_RoguelikeSkyZoneNodeType", kind) {
            out.entry(name.to_owned()).or_default().push(subtype);
        }
    }
    for options in out.values_mut() {
        if options.iter().any(|&subtype| subtype > 0) {
            options.retain(|&subtype| subtype > 0);
        }
    }
    out
}

fn build_sky_node(
    kind: NodeKind,
    state: i64,
    subtype: i64,
) -> Value {
    json!({
        "state": state,
        "type": kind.value,
        "sceneSubType": subtype,
        "battleProgress": [],
        "shopIsEmpty": false,
        "shopGoodIds": [],
        "shopRefreshShow": false,
        "shopRefreshCnt": 0,
        "shopRefreshCost": 0,
    })
}

fn layout_kinds(
    layout: Layout,
    columns: i64,
    challenge: &str,
    rng: &mut SeededRng,
) -> RuleResult<BTreeMap<i64, NodeKind>> {
    let (start_x, start_y) = layout.origin();
    let width = match layout {
        Layout::Feishi if challenge != "rogue_5_challenge_04" => columns,
        _ => 5,
    };
    RuleError::internal_if(width < start_x, "岁兽残识列数不符合内容包配置")?;

    let mut kinds = BTreeMap::new();
    let mut drop = BTreeSet::new();
    if layout == Layout::Feishi && !matches!(challenge, "rogue_5_challenge_04" | "rogue_5_challenge_09") {
        drop.extend([(1, 1), (width, 1), (1, 5)]);
    }

    let mut pending = Vec::new();
    if layout == Layout::Jinxi {
        pending.extend(std::iter::repeat(TRIAL_GATE).take(12));
        pending.extend(std::iter::repeat(BATTLE_HARD).take(7));
        pending.extend(std::iter::repeat(INCIDENT).take(2));
        pending.extend([MARKET, SACRIFICE, SHOP]);
    } else {
        pending.extend([INCIDENT_BOSS_ONLY, INCIDENT_BOSS, MARKET, SHOP, SACRIFICE, BATTLE]);
        let inner_slots = (2..width)
            .flat_map(|x| (1..=5).map(move |y| (x, y)))
            .filter(|&(x, y)| (x, y) != (start_x, start_y))
            .count();
        while pending.len() < inner_slots {
            pending.push(weighted_kind(rng));
        }
    }
    dtnext_rules_core::random::shuffle(rng, &mut pending);

    let mut pending = pending.into_iter();
    for x in 1..=width {
        for y in 1..=5 {
            if drop.contains(&(x, y)) {
                continue;
            }
            let key = x * 100 + y;
            if (x, y) == (start_x, start_y) {
                kinds.insert(key, ORIGIN);
                continue;
            }
            let kind = if layout == Layout::Feishi && (x == 1 || x == width) {
                TREASURE
            } else {
                pending.next().or_internal("岁兽残识布局节点不足")?
            };
            kinds.insert(key, kind);
        }
    }
    if layout == Layout::Feishi {
        // 是非境入口只给 3 点基础烛火；保留一处可达的早期易与供收集无封长盒。
        let shop = kinds.iter().find(|(_, kind)| kind.name == SHOP.name).map(|(&key, _)| key);
        let near = start_x * 100 + start_y + 1;
        if let (Some(shop), Some(other)) = (shop, kinds.get(&near).copied()) {
            kinds.insert(shop, other);
            kinds.insert(near, SHOP);
        }
        for special in [INCIDENT_BOSS_ONLY, INCIDENT_BOSS] {
            let near = kinds.iter().find_map(|(&key, kind)| {
                (kind.value == special.value
                    && (key / 100 - start_x).abs() + (key % 100 - start_y).abs() < 2)
                    .then_some(key)
            });
            let far = kinds.iter().find_map(|(&key, kind)| {
                ((2..width).contains(&(key / 100))
                    && (key / 100 - start_x).abs() + (key % 100 - start_y).abs() >= 2
                    && ![INCIDENT_BOSS_ONLY.value, INCIDENT_BOSS.value].contains(&kind.value))
                    .then_some((key, *kind))
            });
            if let (Some(near), Some((far, other))) = (near, far) {
                kinds.insert(near, other);
                kinds.insert(far, special);
            }
        }
        for kind in kinds.values_mut() {
            let replace = match challenge {
                "rogue_5_challenge_02" => kind.value == SACRIFICE.value,
                "rogue_5_challenge_04" => [BATTLE.value, BATTLE_HARD.value].contains(&kind.value),
                _ => false,
            };
            if replace {
                *kind = TREASURE;
            }
        }
    }
    Ok(kinds)
}

pub(super) fn next_zone_key(current: &Value, sky: &Value, zone_id: &str) -> RuleResult<i64> {
    let mut max_key = 8_i64;
    for zones in [sky.get("zones"), current.pointer("/map/zones")]
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
    {
        for (key, zone) in zones {
            let Ok(index) = key.parse::<i64>() else { continue };
            if zone["id"] == zone_id {
                return Ok(index);
            }
            max_key = max_key.max(index);
        }
    }
    max_key.checked_add(1).or_internal("岁兽残识区域索引溢出")
}

fn map_node(index: i64, kind: NodeKind, nodes: &BTreeMap<i64, NodeKind>) -> Value {
    let x = index / 100;
    let y = index % 100;
    let next = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
        .into_iter()
        .filter(|(nx, ny)| nodes.contains_key(&(nx * 100 + ny)))
        .map(|(nx, ny)| json!({ "x": nx, "y": ny }))
        .collect::<Vec<_>>();
    let kind = match kind.name {
        "BATTLE" => 1,
        "BATTLE_HARD" => 2,
        "INCIDENT" | "INCIDENT_BOSS" | "INCIDENT_BOSS_ONLY" | "TRIAL_GATE" | "MARKET" => 32,
        "TREASURE" => 64,
        "SHOP" => 8,
        "SACRIFICE" => 1024,
        "ENTERTAINMENT" => 128,
        _ => 0,
    };
    json!({
        "index": index.to_string(),
        "pos": { "x": x, "y": y },
        "next": next,
        "type": kind,
        "visibility": 0,
        "refresh": { "usedCount": 0, "count": 0, "cost": 0 },
    })
}

pub(super) fn make_zones(
    zone_id: &str,
    zone_key: i64,
    layout: Layout,
    columns: i64,
    challenge: &str,
    detail: &Record<'_>,
    subtypes: &BTreeMap<String, Vec<i64>>,
    rng: &mut SeededRng,
) -> RuleResult<(Value, Value, Value)> {
    let kinds = layout_kinds(layout, columns, challenge, rng)?;
    let (start_x, start_y) = layout.origin();
    let origin = start_x * 100 + start_y;
    let mut sky_nodes = Map::new();
    let mut map_nodes = Map::new();
    let mut scenes = Map::new();
    let mut stages = |ids: &[&str]| {
        let mut available: Vec<_> = ids
            .iter()
            .map(|id| format!("ro5_sv_{id}"))
            .filter(|id| detail.dict_record("Stages", id).is_some())
            .collect();
        dtnext_rules_core::random::shuffle(rng, &mut available);
        available
    };
    let mut special = stages(&["1", "10", "11", "12"]).into_iter().next();
    let stages = match layout {
        Layout::Feishi => stages(&["2", "3", "4", "5", "6", "7", "8", "9", "13", "14", "15"]),
        Layout::Jinxi => stages(&["1_b", "2_b", "3_b", "5_b", "6_b", "7_b", "8_b", "9_b", "10_b"]),
    };
    let mut regular = stages.iter().cycle();
    let mut ending_gate = None;
    for (&index, &kind) in &kinds {
        let state = if index == origin {
            SKY_CLOSE
        } else if (index / 100 - start_x).abs() + (index % 100 - start_y).abs() == 1 {
            SKY_UNLOCK
        } else {
            0
        };
        let subtype = subtypes.get(kind.name).map_or(0, |options| {
            options[(rng.next_f64() * options.len() as f64) as usize]
        });
        let node = build_sky_node(kind, state, subtype);
        let mut map_node = map_node(index, kind, &kinds);
        if matches!(kind.name, "BATTLE" | "BATTLE_HARD") {
            let stage = match layout {
                Layout::Feishi => special.take().or_else(|| regular.next().cloned()),
                Layout::Jinxi => regular.next().cloned(),
            }
            .or_internal("岁兽残识关卡内容包缺失")?;
            map_node["stage"] = json!(stage);
        } else {
            let scene = match kind.name {
                "TRIAL_GATE" if layout == Layout::Jinxi => Some("scene_ro5_lokksp_enter".to_owned()),
                "TRIAL_GATE" => {
                    let stems = ["12", "13", "14", "23", "24", "34", "16", "26", "36", "46", "56"];
                    let variant = rng_below(rng, stems.len());
                    let scene = format!("scene_ro5_lokk{}_enter", stems[variant]);
                    if zone_id == "zone_sky_1" && ending_gate.is_none() {
                        ending_gate = Some(index.to_string());
                    }
                    Some(scene)
                }
                "TREASURE" => Some(format!("scene_ro5_trash{}_enter", if subtype == 6 { 0 } else { subtype.max(1) })),
                "ENTERTAINMENT" => Some(format!("scene_ro5_ent{}_enter", match subtype { 1 => 2, 2 => 3, _ => 1 })),
                "MARKET" if layout == Layout::Jinxi => Some("scene_ro5_marketsp_enter".to_owned()),
                "MARKET" => Some("scene_ro5_market_enter".to_owned()),
                "SACRIFICE" if layout == Layout::Jinxi => Some("scene_ro5_swpp1_enter".to_owned()),
                "SACRIFICE" => Some("scene_ro5_swpp_enter".to_owned()),
                "INCIDENT_BOSS" => Some(if rng_below(rng, 2) == 0 { "scene_ro5_double4b_enter" } else { "scene_ro5_double6b_enter" }.to_owned()),
                "INCIDENT" | "INCIDENT_BOSS_ONLY" => {
                    let scenes = [1, 4, 5, 7, 8, 11];
                    Some(format!("scene_ro5_heaven{}_enter", scenes[rng_below(rng, scenes.len())]))
                }
                _ => None,
            };
            if let Some(scene) = scene.filter(|scene| detail.dict_record("ChoiceScenes", scene).is_some()) {
                scenes.insert(index.to_string(), json!(scene));
            }
        }
        sky_nodes.insert(index.to_string(), node);
        map_nodes.insert(index.to_string(), map_node);
    }

    let (left_pad, right_pad) = if layout == Layout::Feishi {
        (1, 1)
    } else {
        (0, 0)
    };
    let sky_zone = json!({
        "id": zone_id,
        "ap": 0,
        "nodes": sky_nodes,
        "mapExPad": { "left": left_pad, "right": right_pad },
    });
    let map_zone = json!({
        "id": zone_id,
        "index": zone_key,
        "nodes": map_nodes,
        "variation": [],
        "type": "SP",
    });
    Ok((sky_zone, map_zone, json!({"origin": origin, "scenes": scenes, "endingGate": ending_gate})))
}
