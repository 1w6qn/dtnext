use super::*;
use crate::multiplayer::autochess::save_inspection::bond_name;

fn stackable(context: &EffectContext<'_>, economy: &Economy, id: &str) -> bool {
    let row = &context.season["bondInfoDict"][id];
    row["identifier"].is_number()
        && row["noStack"] != true
        && economy.layer_grant_bond_available(context.data, context.season, context.mode(), id)
}

pub(super) fn view(run: &mut Run, package: &Package, data: &AutoChessData, season: &Value) -> Value {
    run.refresh_solo_diy_bonds(package, data, season);
    run.refresh_equipment_stock(EquipmentStock::default());
    let (context, _, economy) = run.effect_parts(data, season);
    let bonds: Vec<_> = season["bondInfoDict"]
        .object_entries()
        .filter_map(|(id, _)| {
            let editable = stackable(&context, economy, id);
            let status = economy.bonds.get(id);
            (editable || status.is_some()).then(|| {
                json!({
                    "id":id, "name":bond_name(Some(data), id), "editable":editable,
                    "members":status.map_or(0, |b| b.char_cnt),
                    "active":status.is_some_and(|b| b.is_active),
                    "layers":status.map_or(0, |b| b.stack_persist_cnt),
                    "temporary":status.map_or(0, |b| b.stack_tmp_cnt),
                })
            })
        })
        .collect();
    let shop = economy.editor_shop(&context, package).unwrap_or_else(|_| json!({"error":"当前商店配置不可用"}));
    json!({
        "units":economy.editor_units(season, package, context.squad),
        "equips":economy.editor_equips(season, package),
        "shop":shop, "bonds":bonds, "coin":economy.coin,
    })
}

fn change(run: &mut Run, data: &AutoChessData, season: &Value, action: &Value) -> RuleResult {
    let (context, effects, economy) = run.effect_parts(data, season);
    match action["kind"].as_str() {
        Some("unit") => economy.edit_unit(&context, action)?,
        Some("equip") => economy.edit_equip(&context, effects, action)?,
        Some("shop") => economy.edit_shop(&context, action)?,
        Some("bond") => {
            let id = action["id"].as_str().or_bad_request("请选择盟约")?;
            RuleError::reject_if(!stackable(&context, economy, id), "当前模式不能调整此盟约层数")?;
            let value = action["value"]
                .as_i64()
                .filter(|n| (0..=999).contains(n))
                .or_bad_request("盟约层数应为 0 到 999")? as i32;
            let old = economy.bonds.get(id).map_or(0, |b| b.stack_persist_cnt);
            economy.grant_bond_layers(&context, [id], value - old)?;
            economy.refresh_bonds(data, season, context.mode())?;
        }
        _ => return Err(RuleError::bad_request("未知的卫戍协议局内操作")),
    }
    effects.retain_character_targets(economy);
    effects.settle_shop_bonds(&context, economy)?;
    RuleError::reject_if(u8::try_from(economy.coin).is_err(), "操作后的回合金币超出范围")
}

fn summary(editor: &Value) -> BTreeMap<String, String> {
    let mut lines = BTreeMap::new();
    lines.insert("金币".into(), editor["coin"].to_string());
    for (key, title) in [("level", "商店等级"), ("freeRefreshCnt", "免费刷新"), ("upgradePrice", "升级费用")]
    {
        lines.insert(title.into(), editor["shop"][key].to_string());
    }
    for item in editor["shop"]["slots"].array_items() {
        let title = item["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("空位");
        let frozen = if item["isFrozen"] == true { " · 冻结" } else { "" };
        lines.insert(format!("商品 #{}", item["slotId"]), format!("{title} · {} 金币{frozen}", item["price"]));
    }
    for unit in editor["units"]["owned"].array_items() {
        let position = match unit["position"].as_i64() {
            Some(n) if n > 0 => format!("({}, {}) 朝向 {}", n >> 16, n & 65535, unit["direction"]),
            Some(n) => format!("备战 {}", 1 - n),
            None => "未放置".into(),
        };
        let elite = if unit["elite"] == true { "精锐 " } else { "" };
        lines.insert(
            format!("干员 #{}", unit["id"]),
            format!("{elite}{} · {position}", unit["label"].str_or_empty()),
        );
    }
    for item in editor["equips"]["owned"].array_items() {
        let carrier = item["charInstId"].as_i64().map(|n| format!("干员 #{n}")).unwrap_or("备战区".into());
        lines.insert(
            format!("装备 #{}", item["instId"]),
            format!("{} · {carrier}", item["name"].str_or_empty()),
        );
    }
    for bond in editor["bonds"].array_items() {
        let active = if bond["active"] == true { "生效" } else { "未生效" };
        lines.insert(
            format!("盟约 {}", bond["name"].str_or_empty()),
            format!("{} 人 · {} 层 · {active}", bond["members"], bond["layers"]),
        );
    }
    lines
}

fn changes(before: BTreeMap<String, String>, after: BTreeMap<String, String>) -> Vec<String> {
    before
        .keys()
        .chain(after.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|key| {
            let old = before.get(key).map_or("无", String::as_str);
            let new = after.get(key).map_or("无", String::as_str);
            (old != new).then(|| format!("{key}　{old} → {new}"))
        })
        .collect()
}

// 仅返回可见字段的差异。确认时从同一暂停版本重算，核对包含随机状态的完整结果。
pub fn round_action(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    uid: &str,
    activity: &str,
    version: &str,
    round: i64,
    revision: &str,
    action: &Value,
    candidate: Option<&str>,
    now: i64,
) -> Result<Value, CoinEditError> {
    use CoinEditError::*;
    let (mut run, current) = editable_round(state, package, data, uid, activity, now)?;
    if run.version_id != version || current.revision != revision || i64::from(run.round) != round {
        return Err(Stale);
    }
    let season = data.season(activity, version).ok_or(WrongContent)?;
    let original = view(&mut run, package, data, season);
    let before = json!([run.economy, run.effects]);
    change(&mut run, data, season, action).map_err(|e| match e {
        RuleError::BadRequest(reason) => Rejected(reason),
        RuleError::Internal(_) => WrongContent,
    })?;
    let result = json!([run.economy, run.effects]);
    if before == result {
        return Err(Rejected("本次操作没有产生变更".into()));
    }
    let proof = digest(&result)?;
    let Some(expected) = candidate else {
        let updated = view(&mut run, package, data, season);
        return Ok(json!({"uid":uid, "saved":false, "candidate":proof,
            "changes":changes(summary(&original), summary(&updated))}));
    };
    if proof != expected {
        return Err(Stale);
    }
    let [a, b, c, d] = Run::path(activity);
    for (index, key) in ["economy", "effects"].iter().enumerate() {
        if before[index] != result[index] {
            state.set_value(&[a, b, c, d, key], &result[index]).map_err(|_| Missing)?;
        }
    }
    state
        .set_value(
            &["dnExt", "autochess", "lastLocalRoundEdit"],
            json!({
                "activity": activity, "version": version, "round": round, "at": now,
                "field": action["kind"], "operation":action["op"].as_str(),
            }),
        )
        .map_err(|_| Missing)?;
    Ok(json!({"uid":uid, "saved":true}))
}
