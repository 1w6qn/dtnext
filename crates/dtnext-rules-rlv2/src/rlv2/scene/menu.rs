use super::Action::*;
use super::*;
use dtnext_data::record::key_values;

#[derive(Clone, Copy)]
struct OptionRule {
    number: u8,
    cost: Option<(&'static str, i64)>,
    action: Action,
}
impl OptionRule {
    fn pay(mut self, id: &'static str, n: i64) -> Self {
        self.cost = Some((id, n));
        self
    }
}
fn option(number: u8, action: Action) -> OptionRule {
    OptionRule {
        number,
        cost: None,
        action,
    }
}
fn rest(t: Theme) -> Vec<OptionRule> {
    let mut v = match t {
        Theme::Sui => vec![
            option(1, Display(3)),
            option(3, Display(1)),
            option(5, Display(3)),
            option(6, Display(1)),
            option(7, Display(5)),
        ],
        Theme::Black => vec![
            option(1, Display(3)),
            option(2, Display(1)),
            option(3, Display(3)),
            option(4, Display(1)),
            option(5, Display(2)),
            option(6, Display(1)),
        ],
        _ => vec![
            option(1, Display(if t == Theme::Phantom { 5 } else { 3 })),
            option(2, Display(1)),
            option(3, Display(3)),
            option(4, Display(1)),
        ],
    };
    match t {
        Theme::Mizuki => v.extend([option(5, Display(2)), option(6, Display(15))]),
        Theme::Sami => v.extend([option(5, Display(1)), option(6, Pool("pool_all_totem"))]),
        Theme::Sarkaz => v.push(option(7, Display(2))),
        _ => {}
    }
    v
}
fn rules(t: Theme, kind: i64) -> RuleResult<(&'static str, Vec<OptionRule>)> {
    Ok(match (t, kind) {
        (Theme::Phantom | Theme::Mizuki | Theme::Black, 16) => ("rest", rest(t)),
        (_, 16) => ("rest1", rest(t)),
        (Theme::Phantom, 64) => ("treasure1", vec![option(1, Pool("relic"))]),
        (Theme::Mizuki, 512) => ("wish", vec![option(1, Pool("relic"))]),
        (Theme::Black, 512) => ("wish", vec![option(1, Pool("relic"))]),
        (_, 512) => (
            "chest",
            vec![
                option(1, Pool("relic")),
                option(2, Pool("relic")),
                option(3, Pool("relic")),
            ],
        ),
        (Theme::Mizuki, 2048) => (
            "expedition",
            vec![option(1, Dispatch), option(2, Display(3))],
        ),
        (_, 2048) => ("scout", vec![option(1, Dispatch), option(2, Display(2))]),
        (Theme::Mizuki, 16384) => (
            "task",
            vec![
                option(1, Mission(2)),
                option(2, Mission(1)),
                option(3, Mission(0)),
                option(4, Advance),
            ],
        ),
        (Theme::Mizuki, 8192) => (
            "teleport",
            vec![
                option(1, Portal("zone_6")).pay("key", 1),
                option(2, Pool("relic")),
            ],
        ),
        (Theme::Sami, 8192) => (
            "portal0202a",
            vec![option(7, Portal("zone_s_2_2a_1")).pay("vision", 1)],
        ),
        (Theme::Sarkaz, 8192) => (
            "nportal1",
            vec![option(1, Portal("zone_portal_normal_1")).pay("fragment_I_1", 2)],
        ),
        (Theme::Sui, 8192) => ("portal1", vec![option(1, Portal("zone_sky_1"))]),
        (Theme::Black, 8192 | 4194304) => (
            "portal1a",
            vec![option(4, Portal("zone_portal_normal_1_1"))],
        ),
        (Theme::Black, 1024) => (
            "sacrifice1",
            vec![
                option(1, Sacrifice("RELIC")),
                option(11, Sacrifice("SCRAP")),
            ],
        ),
        (Theme::Mizuki, 1024) => (
            "trade1",
            vec![
                option(1, Display(8)).pay("hp", 3),
                option(2, Display(4)).pay("hp", 6),
                option(3, Advance),
            ],
        ),
        (_, 1024) => (
            "sacrifice1",
            vec![option(1, Sacrifice("RELIC")), option(5, Advance)],
        ),
        (Theme::Phantom, 128) => ("ent3", vec![option(1, Display(6)).pay("hp", 2)]),
        (Theme::Phantom, _) => (
            "trade1",
            vec![option(1, Display(8)).pay("hp", 2), option(2, Advance)],
        ),
        (Theme::Mizuki, _) => (
            "trade1",
            vec![
                option(1, Display(8)).pay("hp", 3),
                option(2, Display(4)).pay("hp", 6),
                option(3, Advance),
            ],
        ),
        (Theme::Sami, _) => (
            "normal3",
            vec![
                option(1, Display(3)).pay("chaos_purify", 1),
                option(2, Pool("pool_all_totem")).pay("chaos_purify", 2),
                option(3, Display(2)),
            ],
        ),
        (Theme::Sarkaz, _) => (
            "rec1",
            vec![
                option(2, Display(1)).pay("fragment_I_1", 2),
                option(4, Advance),
            ],
        ),
        (Theme::Sui, _) => (
            "normal1",
            vec![
                option(1, Display(2)),
                option(2, Display(2)),
                option(3, Advance),
            ],
        ),
        (Theme::Black, _) => (
            "normal1",
            vec![
                option(1, Display(1)).pay("hp", 2),
                option(2, Display(1)).pay("gold", 8),
            ],
        ),
    })
}
fn available(s: &mut PlayerState, suffix: &str, n: i64) -> bool {
    let prop = |name| ["rlv2", "current", "player", "property", name];
    match suffix {
        "hp" => s.get_i64_or_zero(&["rlv2", "current", "player", "property", "hp", "current"]) > n,
        "gold" => s.get_i64_or_zero(&prop("gold")) >= n,
        "vision" => s.get_i64_or_zero(&["rlv2", "current", "module", "vision", "value"]) >= n,
        "fragment_I_1" => s
            .get(&["rlv2", "current", "module", "fragment", "fragments"])
            .is_some_and(|v| {
                v.object_values()
                    .filter(|f| f["id"] == "rogue_4_fragment_I_1" && f["used"] == false)
                    .count()
                    >= n as usize
            }),
        "key" => {
            s.get_i64_or_zero(&["rlv2", "current", "inventory", "consumable", "rogue_2_key"]) >= n
        }
        _ => true,
    }
}
pub(super) fn build(
    ctx: &mut ActionContext<'_, '_>,
    kind: i64,
) -> RuleResult<(Value, Map<String, Value>)> {
    let t = Theme::parse(&ctx.theme)?;
    let (name, mut rules) = rules(t, kind)?;
    let prefix = if t == Theme::Phantom {
        String::new()
    } else {
        format!("ro{}_", &ctx.theme[6..])
    };
    let stem = format!("{prefix}{name}");
    let scene = format!("scene_{stem}_enter");
    ctx.detail
        .dict_record("ChoiceScenes", &scene)
        .or_internal(&format!("场景 {scene} 缺失"))?;
    let mut choices = Map::new();
    let mut additional = Map::new();
    let mut plans = Map::new();
    if kind == 16 {
        let limit = if t == Theme::Mizuki { 4 } else { 3 };
        while rules.len() > limit {
            rules.remove(random::below(ctx.s, "scene", "rest", rules.len())?);
        }
    }
    for op in rules {
        let key = format!("choice_{stem}_{}", op.number);
        let Some(row) = ctx.detail.dict_record("Choices", &key) else {
            continue;
        };
        if row.native_bool("IsHiddenChoice") == Some(true) {
            continue;
        }
        let mut rewards = vec![];
        let mut plan = json!({"next":row.nonempty_str("NextSceneId")});
        let mut enabled = true;
        if let Some((suffix, n)) = op.cost {
            let item = format!("{}_{suffix}", ctx.theme);
            enabled = available(ctx.s, suffix, n);
            plan["price"] = json!({"id":item,"count":n});
        }
        match op.action {
            Display(count) => {
                let item = row
                    .table("DisplayData")
                    .and_then(|r| r.nonempty_str("ItemId"))
                    .or_internal(&format!("{key} 缺少奖励物品"))?;
                plan["item"] = json!({"id":item,"count":count});
            }
            Pool(pool) => {
                let item = resource::draw(ctx.s, ctx.p, pool)?;
                rewards.push(json!({"type":"ITEM","id":item,"count":1}));
                plan["item"] = json!({"id":item,"count":1});
            }
            Mission(rarity) => {
                let id = mission::offer(ctx.s, ctx.p, rarity)?;
                plan["mission"] = json!(id);
                rewards.push(json!({"type":"MISSION","id":id,"count":1}));
            }
            Dispatch => {
                plan["dispatch"] = json!(true);
                enabled = ctx
                    .s
                    .object_len(&["rlv2", "current", "troop", "chars"])
                    .unwrap_or(0)
                    > 0;
            }
            Sacrifice(category) => plan["sacrifice"] = json!(category),
            Portal(zone) => {
                let target = if ctx.detail.dict_record("Zones", zone).is_some() {
                    zone
                } else {
                    key_values(ctx.detail.list("Zones"))
                        .find(|(id, _)| id.starts_with("zone_s_"))
                        .map(|(id, _)| id)
                        .or_internal("传送目标区域缺失")?
                };
                plan["portal"] = json!(target);
            }
            Advance => {}
        }
        choices.insert(key.clone(), json!(i64::from(enabled)));
        additional.insert(key.clone(), json!({"rewards":rewards}));
        plans.insert(key, plan);
    }
    RuleError::internal_if(choices.is_empty(), "该场景没有已绑定的选项")?;
    if !choices.values().any(|v| *v == 1) || matches!(kind, 1024 | 8192 | 128 | 4194304) {
        choices.insert("choice_leave".into(), json!(1));
        additional.insert("choice_leave".into(), json!({"rewards":[]}));
    }
    Ok((
        json!({"scene":{"id":scene,"choices":choices,"choiceAdditional":additional}}),
        plans,
    ))
}
