use crate::*;
use dtnext_rules as rules;
use serde_json::Value;

player_operation! { |uid, now|
    BuyAp {} [Ordinary] =>
        commit_user_request_checked(persist::OP_BUY_AP, |player, package| {
            let outcome = rules::buy_ap(package, &mut player.player, now)?;
            let result = if outcome.allowed { 0 } else { 1 };
            operation_info!("player::account", allowed = outcome.allowed, ap = outcome.ap, "buyAp");
            Ok(player.delta_reply(|delta| response::buy_ap_body(result, delta)))
        });
    ExchangeDiamondShard { count: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_EXCHANGE_DIAMOND_SHARD, |player, package| {
            let outcome = rules::exchange_diamond_shard(package, &mut player.player, count)?;
            match outcome {
                rules::DiamondShardOutcome::Insufficient => {
                    operation_info!("player::account", count = count, "exchangeDiamondShard insufficient");
                    let body = serde_json::json!({
                        "result": 1,
                        "errMsg": rules::DIAMOND_SHARD_INSUFFICIENT_MSG,
                    });
                    ShardReply::json(&body)
                }
                rules::DiamondShardOutcome::Ok { shard } => {
                    operation_info!("player::account", count = count, shard = shard, "exchangeDiamondShard");
                    Ok(player.delta_reply(response::exchange_diamond_shard_body))
                }
            }
        });
    UseItem { item_id: String, inst_id: Option<String>, count: i64 } [Ordinary] =>
        commit_event_request(persist::OP_USE_ITEM, |player, _| {
            let package = player.package.as_deref().ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
            let req = rules::UseItemRequest::new(item_id, inst_id, count);
            let outcome = rules::use_item(package, &mut player.player, now, &req)?;
            player.json_delta_reply(&outcome.items, response::use_item_body)
        });
    UseItems { items: serde_json::Value } [Ordinary] =>
        commit_event_request(persist::OP_USE_ITEMS, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法使用物品"))?;
            let requests = parse_use_item_requests(&items).ok_or_else(|| rules::RuleError::bad_request("非法参数"))?;
            let outcome = rules::use_items(package, &mut player.player, now, &requests)?;
            operation_info!("player::account", count = outcome.items.len(), "useItems");
            player.json_delta_reply(&outcome.items, response::use_items_body)
        });
    Reslock {
        kind: rules::ReslockKind,
        item_id: String,
        inst_id: Option<String>,
        count: i64,
    } [Ordinary] =>
        commit_user_request_checked(persist::OP_RESLOCK, |player, package| {
            let moved = rules::apply_reslock(
                &mut player.player,
                package,
                kind,
                &item_id,
                inst_id.as_deref(),
                count,
                now,
            )?;
            operation_info!("player::progression", op = kind.wire(), item_id, count = moved, "reslock");
            Ok(player.delta_reply(match kind {
                rules::ReslockKind::LockInventory => response::reslock_lock_inventory_body,
                rules::ReslockKind::UnlockInventory => response::reslock_unlock_inventory_body,
                rules::ReslockKind::LockConsumable => response::reslock_lock_consumable_body,
                rules::ReslockKind::UnlockConsumable => response::reslock_unlock_consumable_body,
            }))
        });
    DepotVoucherDetail { item_id: String } [Skip] => depot_voucher_detail(&item_id);
}

player_operation! {
    DepotCharGachaInfo { item_id: String }
    [Skip] |worker, uid, _now|
        worker.depot_voucher_info(uid, &item_id, rules::char_info_json)
}

player_operation! {
    DepotMaterialInfo { item_id: String }
    [Skip] |worker, uid, _now|
        worker.depot_voucher_info(uid, &item_id, rules::depot::material_info_json_with_table)
}

player_operation! { |worker, uid, now|
    DepotVoucherGacha { item_id: String, inst_id: Option<String>, char_id: String } [Ordinary] => {
        worker.commit_depot_request(uid, now, persist::OP_DEPOT_VOUCHER_GACHA, |state, package, vouchers| {
            let outcome = rules::depot::voucher_gacha_with_items(
                state, package, vouchers, now, &item_id, inst_id.as_deref(), &char_id,
            )?
            .unwrap_or_default();
            Ok(item_list("items", outcome.reward_items))
        })
    }
    DepotUseCharVoucher { item_id: String, inst_id: Option<String> } [Ordinary] => {
        let seed = worker.voucher_seed(uid, now, &item_id, 1);
        worker.commit_depot_request(uid, now, persist::OP_DEPOT_USE_CHAR_VOUCHER, |state, package, vouchers| {
            let outcome = rules::depot::use_char_voucher(
                state, package, vouchers, now, &item_id, inst_id.as_deref(), seed,
            )?;
            let char_get = outcome.unwrap_or_default().into_iter().map(serde_json::to_value).collect::<Result<Vec<_>,_>>()?;
            Ok(item_list("charGet", char_get))
        })
    }
    DepotUseMaterialVoucher { item_id: String, inst_id: Option<String>, count: Option<i64> } [Ordinary] => {
        let use_count = count.unwrap_or(1);
        let seed = worker.voucher_seed(uid, now, &item_id, use_count);
        worker.commit_depot_request(uid, now, persist::OP_DEPOT_USE_MATERIAL_VOUCHER, |state, package, vouchers| {
            let outcome = rules::depot::use_material_voucher(
                state, package, vouchers, now, &item_id, inst_id.as_deref(), use_count, seed,
            )?.unwrap_or_default();
            Ok(item_list("itemGet", outcome.reward_items))
        })
    }
    DepotUseFullPotential { item_id: String, char_inst_id: Option<i64> } [Ordinary] => {
        worker.commit_depot_request(uid, now, persist::OP_DEPOT_USE_FULL_POTENTIAL, |state, package, _| {
            rules::use_full_potential(state, package, now, &item_id, char_inst_id)?;
            Ok(Value::Object(serde_json::Map::new()))
        })
    }
}

player_operation! { |uid, now|
    DepotUseOptionVoucher {
        item_id: String,
        inst_id: Option<String>,
        voucher_count: Option<i64>,
        choices: serde_json::Value,
    } [Ordinary] =>
        depot_use_option_voucher(&item_id, inst_id.as_deref(), voucher_count, &choices);
}

fn item_list(field: &str, items: Vec<Value>) -> Value {
    Value::Object(serde_json::Map::from_iter([(
        field.to_owned(),
        Value::Array(items),
    )]))
}

impl ShardWorker {
    /// 凭证详情使用原生 plain 响应，不消费玩家 delta。
    fn depot_voucher_detail(&mut self, uid: &str, now: i64, item_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let package = self.resources.package.as_deref();
        let detail = if item_id == rules::shop_buy::REVIEW_SKIN_VOUCHER {
            rules::shop_buy::review_skin_voucher_detail(package, &self.resources.shop, now)
        } else {
            rules::voucher_info(package, self.resources.voucher.as_deref(), item_id)
                .map(|info| rules::detail_json(&info))
        };
        ShardReply::json(&detail.unwrap_or_else(|| serde_json::json!({})))
    }

    fn depot_voucher_info(
        &mut self,
        uid: &str,
        item_id: &str,
        lookup: fn(Option<&Package>, Option<&rules::VoucherTable>, &str) -> Option<Value>,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let info = lookup(
            self.resources.package.as_deref(),
            self.resources.voucher.as_deref(),
            item_id,
        );
        ShardReply::json(&serde_json::Map::from_iter([(
            "info".into(),
            info.unwrap_or(Value::Null),
        )]))
    }

    fn commit_depot_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(
            &mut dtnext_state::PlayerState,
            &Package,
            Option<&rules::VoucherTable>,
        ) -> ShardResult<Value>,
    ) -> ShardResult {
        let vouchers = self.resources.voucher.clone();
        self.commit_staged_request(
            uid,
            |staged, package| {
                let package =
                    package.ok_or_else(|| ShardError::internal("内容包缺失，无法读取凭证配置"))?;
                let version = staged.player.version();
                let notices = rules::system_push::RequestNotices::capture(&mut staged.player);
                let body = action(&mut staged.player, package, vouchers.as_deref())?;
                let messages = if staged.player.version() != version {
                    Some(notices.take(&mut staged.player)?)
                } else {
                    None
                };
                Ok((body, messages))
            },
            |worker, staged, (mut body, messages)| {
                let changed = messages.is_some();
                if let Some(mut messages) = messages {
                    messages.extend(worker.reward_notices(uid, staged, now)?);
                    activities::push::merge(&mut body, messages)?;
                }
                let reply =
                    ShardReply::json_with_delta(&body, staged, &[], "depot 响应体不是对象")?;
                if changed {
                    worker.append_player_result(uid, now, op, staged)?;
                    if worker.store.is_none() {
                        worker.synthesis_seq = worker.synthesis_seq.wrapping_add(1);
                    }
                }
                Ok(reply)
            },
        )
    }

    fn voucher_seed(&self, uid: &str, now: i64, item_id: &str, count: i64) -> u64 {
        let seq = self
            .store
            .as_ref()
            .map(ShardStore::next_seq)
            .unwrap_or(self.synthesis_seq.wrapping_add(1));
        rules::voucher_seed(uid, seq, now, item_id, count)
    }

    fn depot_use_option_voucher(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        voucher_count: Option<i64>,
        choices: &serde_json::Value,
    ) -> ShardResult {
        if item_id == rules::shop_buy::REVIEW_SKIN_VOUCHER {
            let selected = choices
                .as_array()
                .filter(|items| items.len() == 1 && items[0]["count"].as_i64() == Some(1))
                .and_then(|items| items[0]["id"].as_str());
            let Some(skin) = selected.filter(|_| voucher_count.unwrap_or(1) == 1) else {
                return Err(ShardError::from(RuleError::bad_request(
                    "必须选择一件回顾时装",
                )));
            };
            let inst_id = inst_id
                .map(str::parse::<i64>)
                .transpose()
                .map_err(|_| RuleError::bad_request("回顾时装凭证实例 ID 无效"))?;
            let shop = self.resources.shop.clone();
            return self.commit_user_request_checked(
                uid,
                now,
                persist::OP_SHOP_USE_VOUCHER_SKIN,
                |player, package| {
                    let outcome = rules::shop_buy::redeem_review_skin(
                        &mut player.player,
                        package,
                        &shop,
                        now,
                        skin,
                        inst_id,
                    )?
                    .require_accepted()?;
                    let items: Vec<_> = outcome.items.iter().map(|item| item.to_json()).collect();
                    let body = item_list("itemGet", items);
                    ShardReply::json_with_delta(
                        &body,
                        &mut player.player,
                        &[],
                        "depot 响应体不是对象",
                    )
                },
            );
        }
        self.commit_depot_request(
            uid,
            now,
            persist::OP_DEPOT_USE_OPTION_VOUCHER,
            |state, package, vouchers| {
                let outcome = rules::depot::use_option_voucher_with_items(
                    state,
                    package,
                    vouchers,
                    now,
                    item_id,
                    inst_id,
                    voucher_count,
                    choices,
                )?
                .unwrap_or_default();
                Ok(item_list("itemGet", outcome.reward_items))
            },
        )
    }
}

fn parse_use_item_requests(items: &serde_json::Value) -> Option<Vec<dtnext_rules::UseItemRequest>> {
    let array = items.as_array()?;
    let mut out = Vec::with_capacity(array.len());
    for entry in array {
        let item_id = entry.get("itemId")?.as_str()?.to_string();
        let count = entry.get("cnt")?.as_i64()?;
        let inst_id = match entry.get("instId") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(text)) => Some(text.parse::<i32>().ok()?.to_string()),
            Some(serde_json::Value::Number(number)) => {
                Some(i32::try_from(number.as_i64()?).ok()?.to_string())
            }
            _ => return None,
        };
        out.push(dtnext_rules::UseItemRequest::new(item_id, inst_id, count));
    }
    Some(out)
}
