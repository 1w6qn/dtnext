use super::*;

impl ShopTables {
    /// 客户端要求 PeriodicityGroup 非空，回归条件组仅展示可售配置。
    pub fn gp_list(&self, package: Option<&Package>, state: &mut PlayerState, now: i64) -> Value {
        let at = shelf_time(state, now);
        let mut out = self.gp_at(at).into_owned();
        if !out.is_object() {
            out = json!({});
        }
        for (group_key, sub) in GP_PERIODS {
            let group = &mut out[group_key];
            ensure_gp_group(group);
            let group_id = group["groupId"].str_or_empty().to_owned();
            let time = if sub == "monthly" { at } else { now };
            let open = gp_window_open(group, time);
            let packages = group["packages"]
                .as_object_mut()
                .expect("normalized GP packages");
            packages.retain(|good_id, pack| {
                open && matches_gp_group(pack, &group_id)
                    && self.gp_pack_sellable(package, state, time, good_id, pack, sub)
            });
        }
        for (key, sub) in GP_LISTS {
            if let Some(packages) = out.get_mut(key).and_then(Value::as_array_mut) {
                packages.retain(|pack| {
                    let id = pack.field_str("goodId").unwrap_or_default();
                    self.gp_pack_sellable(package, state, now, id, pack, sub)
                });
                if sub == "oneTime" {
                    if let Some(package) = package {
                        for pack in packages.iter_mut() {
                            describe_rename_expiry(package, pack);
                        }
                    }
                }
            } else {
                set_field(&mut out, key, Value::Array(Vec::new()));
            }
        }
        let choices = package
            .filter(|_| self.original)
            .map(|pkg| crate::depot::special_recruit::groups(pkg, state, now))
            .unwrap_or_default();
        set_field(&mut out, "chooseGroup", json!(choices.0));
        let conditional = out["condtionTriggerGroup"]
            .array_items()
            .filter_map(|row| {
                let id = row["goodId"].as_str()?;
                let end = conditional_gp_end(package?, state, now, id, row)?;
                let mut row = row.clone();
                row["endDateTime"] = json!(end - 1);
                Some(row)
            })
            .collect::<Vec<_>>();
        set_field(&mut out, "condtionTriggerGroup", json!(conditional));
        set_field(&mut out, "conditionChooseGroup", json!(choices.1));
        out
    }

    // 月卡不在 ShopGPDataDict 中，商品 ID 取自内容包根字段。
    pub fn gp_pack_sellable(
        &self,
        package: Option<&Package>,
        state: &mut PlayerState,
        now: i64,
        good_id: &str,
        pack: &Value,
        sub: &str,
    ) -> bool {
        if sub == "backflow" {
            return package.is_some_and(|pkg| conditional_gp_end(pkg, state, now, good_id, pack).is_some());
        }
        if !gp_good_known(package, good_id) || !gp_window_open(pack, now) {
            return false;
        }
        if sub == "weekly" || sub == "monthly" && !self.original {
            let key = if sub == "weekly" {
                "weeklyGroup"
            } else {
                "monthlyGroup"
            };
            if !gp_window_open(&self.gp[key], now) {
                return false;
            }
        }
        match sub {
            // 月卡按内容包商品 ID 展示；已付款订单才可从支付确认入口发货。
            "monthlySub" => monthly_sub_good_id(package).is_some_and(|known| known == good_id),
            "level" => {
                let player_level = state.get_i64_or_zero(&["status", "level"]);
                let Some(required) = pack.field_i64("playerLevel") else {
                    return false;
                };
                if required > player_level {
                    return false;
                }
                let series = some_or!(level_gp_series(pack), return true);
                if crate::shop_buy::gp_purchase_limit_reached(state, sub, good_id, pack) {
                    return false;
                }
                let mut offers = self.gp["levelGP"]
                    .array_items()
                    .filter(|row| level_gp_series(row) == Some(series) && gp_window_open(row, now))
                    .filter_map(|row| {
                        Some((
                            row["goodId"].as_str()?,
                            row.field_i64("playerLevel")?,
                            row,
                        ))
                    })
                    .filter(|(id, _, _)| gp_good_known(package, id));
                // A historically sparse catalog may already have issued a
                // later stage. Do not make that player return to earlier rows.
                let last = offers
                    .clone()
                    .filter(|(id, _, row)| {
                        crate::shop_buy::gp_purchase_limit_reached(state, sub, id, row)
                    })
                    .map(|(_, level, _)| level)
                    .max()
                    .unwrap_or(0);
                required > last && !offers.any(|(_, level, _)| level > last && level < required)
            }
            _ => true,
        }
    }
}

/// 补齐 GP 周期组对象（客户端 `PeriodicityGroup` 不能为 null；缺字段按无期限/空包处理）。
fn ensure_gp_group(group: &mut Value) {
    let Some(fields) = group.as_object_mut() else {
        *group = json!({"groupId": "", "startDateTime": -1, "endDateTime": -1, "packages": {}});
        return;
    };
    fields.entry("groupId").or_insert_with(|| json!(""));
    for key in ["startDateTime", "endDateTime"] {
        fields.entry(key).or_insert_with(|| json!(-1));
    }
    if !fields.get("packages").is_some_and(Value::is_object) {
        fields.insert("packages".to_owned(), json!({}));
    }
}

pub(super) fn gp_window_open(value: &Value, now: i64) -> bool {
    in_window(value, &["startDateTime"], &["endDateTime"], now)
}

fn matches_gp_group(pack: &Value, group_id: &str) -> bool {
    group_id.is_empty() || pack.field_str("groupId").is_none_or(|id| id == group_id)
}

pub(in super::super) fn find_gp_pack<'a>(gp: &'a Value, id: &str) -> Option<(&'a Value, &'static str)> {
    for (key, sub) in GP_PERIODS {
        let group = &gp[key];
        if let Some(pack) = group["packages"].get(id) {
            let group_id = group["groupId"].str_or_empty();
            return matches_gp_group(pack, group_id).then_some((pack, sub));
        }
    }
    GP_LISTS.into_iter()
        .chain([("chooseGroup", "choose"), ("condtionTriggerGroup", "backflow")])
        .find_map(|(key, sub)| {
            gp[key]
                .array_items()
                .find(|pack| pack.field_str("goodId") == Some(id))
                .map(|pack| (pack, sub))
        })
}

fn conditional_gp_end(
    package: &Package,
    state: &mut PlayerState,
    now: i64,
    id: &str,
    pack: &Value,
) -> Option<i64> {
    if !gp_good_known(Some(package), id) || !gp_window_open(pack, now) {
        return None;
    }
    if pack["type"] == 3 {
        return crate::checkin::newbie_offer(state, package, now, id).map(|(_, end)| end);
    }
    match pack_offer(state, package, now, id)? {
        PackOffer::Once { bought, end } => (pack.field_i64("availCount")? > bought).then_some(end),
        PackOffer::Progress { end } => Some(end),
    }
}

pub(super) fn retain_local_gp(body: &mut Value, prices: &[(String, i64)]) {
    let allowed = |pack: &Value, tickets: bool| {
        crate::shop_buy::is_free_gp(pack)
            || (tickets
                && pack["currencyUnit"].as_str() != Some("DIAMOND")
                && prices
                    .iter()
                    .any(|(id, price)| crate::shop_buy::accepts_ticket(pack, id, *price)))
    };
    for key in ["weeklyGroup", "monthlyGroup"] {
        if let Some(packs) = body
            .get_mut(key)
            .and_then(|g| g.get_mut("packages"))
            .and_then(Value::as_object_mut)
        {
            packs.retain(|_, pack| allowed(pack, true));
        }
    }
    for (key, tickets) in [
        ("levelGP", true),
        ("oneTimeGP", true),
        ("chooseGroup", true),
        ("condtionTriggerGroup", false),
    ] {
        if let Some(packs) = body.get_mut(key).and_then(Value::as_array_mut) {
            packs.retain(|pack| {
                allowed(pack, tickets)
                    || (key == "levelGP"
                        && crate::shop_buy::diamond_level_gp_price(pack, "level").is_some())
            });
        }
    }
    set_field(body, "conditionChooseGroup", json!([]));
    set_field(body, "monthlySub", json!([]));
}
