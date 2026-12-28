mod external;

use super::*;
use crate::commit::PlayerWrite;

const PAY_STORAGE: &str = "支付订单存储需要分片持久化";

const PAY_ORDERS_KEY: &str = "pay:orders";

fn orders_row(orders: &[dtnext_rules::PayOrder]) -> ShardResult<(String, Vec<u8>)> {
    let bytes = serde_json::to_vec(orders)
        .map_err(|err| ShardError::internal(format!("encode pay orders row: {err}")))?;
    Ok((PAY_ORDERS_KEY.to_owned(), bytes))
}

pub enum ExternalPayCommand {
    Create {
        uid: String,
        store_id: i64,
        good_id: String,
        configured_cents: Option<i64>,
        order_id: String,
        checkout_now: i64,
        external: dtnext_rules::pay::ExternalPayOrder,
    },
    Lookup {
        uid: String,
        order_id: String,
    },
    Paid {
        order_id: String,
        channel: String,
        merchant: String,
        transaction_id: String,
        cents: i64,
    },
}

type PaymentRenderer<'a> = dyn Fn(dtnext_rules::PayConfirmOutcome, &str) -> ShardResult + 'a;

impl ShardWorker {
    fn pay_orders_load(&self) -> Result<Vec<dtnext_rules::PayOrder>, ShardError> {
        let Some(store) = self.store.as_ref() else {
            return Ok(Vec::new());
        };
        let Some(bytes) = store.aux_get(PAY_ORDERS_KEY).map_err(anyhow_to_shard)? else {
            return Ok(Vec::new());
        };
        dtnext_json::from_slice::<Vec<dtnext_rules::PayOrder>>(&bytes)
            .map_err(|err| ShardError::internal(format!("decode pay orders row: {err}")))
    }

    fn pay_orders_save(&mut self, uid: &str, orders: &[dtnext_rules::PayOrder]) -> ShardResult<()> {
        self.store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable(PAY_STORAGE))?
            .commit_aux_only(uid, PlayerWrite::joint(0, persist::OP_PAY_ORDER)
                .with_rows([orders_row(orders)?], PAY_STORAGE))
            .map_err(anyhow_to_shard)
    }

    fn unconfirmed_ids(&self, uid: &str, now: i64) -> Result<Vec<String>, ShardError> {
        let Some(uid) = canonical_pay_uid(uid) else {
            return Ok(Vec::new());
        };
        Ok(dtnext_rules::pay_unconfirmed_order_ids(
            &self.pay_orders_load()?,
            uid,
            now,
            self.shop_free_cash,
        ))
    }

    pub(super) fn pay_poll_unconfirmed_orders(&self, uid: &str, now: i64) -> ShardResult {
        // 本服待确认订单对应 UNREDEEMED，未接入平台 SDK 的 PLATFORM 订单。
        let orders: Vec<_> = self.unconfirmed_ids(uid, now)?.into_iter()
            .map(|id| serde_json::json!({ "id": id, "type": 0 }))
            .collect();
        let list = serde_json::to_vec(&orders)?;
        Ok(ShardReply::plain(response::pay_poll_unconfirmed_orders_body(&list)))
    }

    pub(super) fn pay_get_unconfirmed_order_id_list(&mut self, uid: &str, now: i64) -> ShardResult {
        let ids = self.unconfirmed_ids(uid, now)?;
        let list = serde_json::to_vec(&ids)?;
        let part = self.take_player_delta_part(uid)?;
        tracing::info!(uid, count = ids.len(), "pay getUnconfirmedOrderIdList");
        Ok(ShardReply::plain(response::pay_get_unconfirmed_order_id_list_body(
            &list,
            part.as_bytes(),
        )))
    }

    pub(super) fn pay_create_order(
        &mut self,
        uid: &str,
        now: i64,
        version: dtnext_contract::encode::PayCreateVersion,
        store_id: i64,
        good_id: &str,
    ) -> ShardResult {
        let reject = |msg| Self::pay_create_response(version, 1, "", "", msg);
        if !self.shop_free_cash {
            return reject("请使用配置的支付网关下单");
        }
        if self.store.is_none() {
            return reject("支付订单存储需要分片持久化");
        }
        self.require_purchase_allowed(uid, good_id, false)?;
        let Some(uid_num) = canonical_pay_uid(uid) else {
            return reject("支付仅支持规范数字 UID");
        };
        let Some(pay) = self.resources.pay.clone() else {
            return reject("支付目录未加载");
        };
        let mut orders = self.pay_orders_load()?;
        let Some((order, is_new)) =
            dtnext_rules::pay_create_order(&pay, uid_num, store_id, good_id, now, &orders)
        else {
            return reject("商品不可售");
        };
        let package = self.resources.package.clone();
        let mut candidate = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let outcome = dtnext_rules::pay_confirm_order(
            &mut candidate,
            package.as_deref(),
            now,
            Some(&pay),
            &self.resources.shop,
            &mut order.clone(),
            true,
        )?;
        if outcome.result != 0 {
            return reject("商品当前不可购买");
        }
        let extension = serde_json::json!({"mode":"developer","expiresAt":order.created_at.saturating_add(900)}).to_string();
        if is_new {
            orders.push(order.clone());
            self.pay_orders_save(uid, &orders)?;
        }
        Self::pay_create_response(version, 0, &order.order_id, &extension, "")
    }

    fn pay_create_response(
        version: dtnext_contract::encode::PayCreateVersion,
        result: i64,
        order_id: &str,
        extension: &str,
        err_msg: &str,
    ) -> ShardResult {
        Ok(ShardReply::plain(version.body(
            result,
            &serde_json::to_vec(order_id)?,
            &serde_json::to_vec(extension)?,
            &serde_json::to_vec(err_msg)?,
        )))
    }

    /// 确认订单：订单状态与本次玩家发货在同一个存储事务中落盘。
    pub(super) fn pay_confirm_order(&mut self, uid: &str, now: i64, order_id: &str) -> ShardResult {
        validate_order_id(order_id)?;
        let mut orders = self.pay_orders_load()?;
        let uid_num = canonical_pay_uid(uid)
            .ok_or_else(|| RuleError::bad_request("支付仅支持规范数字 UID"))?;
        let Some(index) = orders.iter().position(|order| order.uid == uid_num && order.order_id == order_id) else {
            return self.commit_user_request_checked(
                uid, now, persist::OP_PAY_RECEIPT,
                |staged, _| Self::pay_confirm_response(
                    dtnext_rules::PayConfirmOutcome::reject(""), &staged.take_delta_part(),
                ),
            );
        };
        self.present_payment(uid, now, &mut orders, index, &Self::pay_confirm_response)
    }

    fn present_payment(
        &mut self,
        uid: &str,
        now: i64,
        orders: &mut [dtnext_rules::PayOrder],
        index: usize,
        render: &PaymentRenderer<'_>,
    ) -> ShardResult {
        let order = &mut orders[index];
        if !order.delivered() {
            // 新禁售不撤销已经确认的真实付款。
            if order.developer {
                self.require_purchase_allowed(uid, &order.good_id, false)?;
            }
            return self.deliver_payment(uid, now, orders, index, Some(render))?
                .ok_or_else(|| ShardError::internal("前台发货缺少订单响应"));
        }
        // 已发货订单只展示收据，不能再次提取后台发货或其他操作的通知。
        let receipt = order.receipt.as_mut().ok_or_else(|| ShardError::internal("已发货订单缺少收据"))?;
        let mut outcome = dtnext_rules::PayConfirmOutcome {
            good_id: order.good_id.clone(),
            ..Default::default()
        };
        if !receipt.presented {
            outcome.items.clone_from(&receipt.items);
            outcome.check_in_items.clone_from(&receipt.check_in_items);
        }
        let presenting = !receipt.presented;
        let mut write = PlayerWrite::joint(now, persist::OP_PAY_RECEIPT);
        self.commit_staged_request(
            uid,
            |staged, _| render(outcome, &staged.take_delta_part()),
            |_, _, reply| {
                if presenting {
                    orders[index].receipt.as_mut().expect("delivered order receipt").presented = true;
                    write = write.with_rows([orders_row(orders)?], PAY_STORAGE);
                }
                Ok((reply, write))
            },
        )
    }

    fn deliver_payment(
        &mut self,
        uid: &str,
        now: i64,
        orders: &mut [dtnext_rules::PayOrder],
        index: usize,
        render: Option<&PaymentRenderer<'_>>,
    ) -> ShardResult<Option<ShardReply>> {
        let package = self.resources.package.clone();
        let mut prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let notices = dtnext_rules::system_push::RequestNotices::capture(&mut prepared);
        let outcome = dtnext_rules::pay_confirm_order(
            &mut prepared,
            package.as_deref(),
            now,
            self.resources.pay.as_deref(),
            &self.resources.shop,
            &mut orders[index],
            self.shop_free_cash,
        )?;
        if outcome.result != 0 {
            let Some(render) = render else { return Ok(None) };
            return self.commit_user_request_checked(
                uid, now, persist::OP_PAY_RECEIPT,
                |staged, _| render(outcome, &staged.take_delta_part()),
            ).map(Some);
        }
        let mut staged = PlayerWorker::new(prepared, package);
        let reply = if let Some(render) = render {
            let mut messages = notices.take(&mut staged.player)?;
            messages.extend(self.reward_notices(uid, &mut staged.player, now)?);
            let mut reply = render(outcome, &staged.take_delta_part())?;
            reply.attach_pushes(messages, true)?;
            orders[index].receipt.as_mut().expect("receipt of committed order").presented = true;
            Some(reply)
        } else {
            outcome.defer_subscription_notice(&mut staged.player)?;
            None
        };
        let write = PlayerWrite::joint(now, persist::OP_PAY_DELIVERY)
            .with_rows([orders_row(orders)?], PAY_STORAGE);
        self.commit_state(uid, write, staged.player)?;
        Ok(reply)
    }

    fn pay_confirm_response(outcome: dtnext_rules::PayConfirmOutcome, part: &str) -> ShardResult {
        let receive_items = serde_json::to_vec(&serde_json::json!({
            "items": outcome.items, "checkInItems": outcome.check_in_items,
        }))?;
        let good_id = serde_json::to_vec(&outcome.good_id)?;
        let push = crate::activities::push::encode(outcome.subscription_notice())?;
        Ok(ShardReply::plain(response::pay_confirm_order_body(
            outcome.result,
            &good_id,
            &receive_items,
            push.as_deref(),
            part.as_bytes(),
        )))
    }

    pub(super) fn shop_cash_purchase_result(&mut self, uid: &str) -> ShardResult {
        let mut orders = self.pay_orders_load()?;
        let uid_num = canonical_pay_uid(uid);
        let mut goods = Vec::new();
        for order in orders
            .iter_mut()
            .filter(|order| uid_num == Some(order.uid) && order.delivered())
        {
            if let Some(receipt) = order.receipt.as_mut().filter(|r| !r.presented) {
                goods.push(serde_json::json!({
                    "productId":order.good_id,"productName":order.product_name,
                    "items":receipt.items,"checkInItems":receipt.check_in_items,
                }));
                receipt.presented = true;
                if goods.len() == 50 {
                    break;
                }
            }
        }
        let has_receipts = !goods.is_empty();
        self.commit_staged_request(
            uid,
            |candidate, _| {
                let mut body = serde_json::json!({});
                body["receiveCashGoodResult"] = serde_json::Value::Array(goods);
                ShardReply::json_with_delta(&body, &mut candidate.player, &[], "depot 响应体不是对象")
            },
            |_, _, reply| {
                let mut write = PlayerWrite::joint(0, persist::OP_PAY_RECEIPT);
                if has_receipts {
                    write = write.with_rows([orders_row(&orders)?], PAY_STORAGE);
                }
                Ok((reply, write))
            },
        )
    }

    /// 直购请求没有订单号，只能领取当前账号同 SKU 尚未展示的已付款收据。
    /// 不选择月卡，避免在只支持 items 的直购响应中丢失补签奖励。
    pub(super) fn shop_claim_paid_good(
        &mut self,
        uid: &str,
        now: i64,
        good_id: &str,
        cash: bool,
        render: impl Fn(dtnext_rules::BuyOutcome, &[u8]) -> ShardResult,
    ) -> ShardResult {
        let prefix = if cash { "CS_" } else { "GP_" };
        if !good_id.starts_with(prefix) {
            return Err(RuleError::bad_request("商品与直购入口不匹配").into());
        }
        let monthly = dtnext_rules::shop::monthly_sub_good_id(self.resources.package.as_deref());
        let mut orders = self.pay_orders_load()?;
        let uid_num = canonical_pay_uid(uid);
        let index = orders
            .iter()
            .position(|order| {
                uid_num == Some(order.uid)
                    && !order.developer
                    && monthly.as_deref() != Some(order.good_id.as_str())
                    && (if cash {
                        dtnext_rules::shop_buy::strip_revision_suffix(&order.good_id)
                            == dtnext_rules::shop_buy::strip_revision_suffix(good_id)
                    } else {
                        order.good_id == good_id
                    })
                    && (order.status == dtnext_rules::pay::STATUS_PAID
                        || (order.delivered()
                            && order.receipt.as_ref().is_some_and(|r| !r.presented)))
            })
            .ok_or_else(|| {
                ShardError::from(RuleError::bad_request("此商品没有待领取的已付款订单"))
            })?;
        self.present_payment(uid, now, &mut orders, index, &|outcome, part| {
            if outcome.result != 0 {
                return Err(RuleError::bad_request("已付款订单暂未发货，请稍后确认").into());
            }
            render(dtnext_rules::BuyOutcome {
                accepted: true,
                items: outcome.items,
                reward_items: Vec::new(),
                selected_char: None,
                skin_id: None,
            }, part.as_bytes())
        })
    }
}

fn validate_order_id(order_id: &str) -> Result<(), ShardError> {
    if order_id.is_empty()
        || order_id.len() > 64
        || !order_id.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return Err(RuleError::bad_request("订单号不合法").into());
    }
    Ok(())
}

fn canonical_pay_uid(uid: &str) -> Option<i64> {
    uid.parse::<i64>()
        .ok()
        .filter(|number| *number > 0 && number.to_string() == uid)
}

impl ShardWorker {
    fn external_pay_try_deliver(
        &mut self,
        now: i64,
        orders: &mut [dtnext_rules::PayOrder],
        index: usize,
    ) {
        if orders[index].status != dtnext_rules::pay::STATUS_PAID {
            return;
        }
        let paid = orders[index].clone();
        let result = self.deliver_payment(&paid.uid.to_string(), now, orders, index, None);
        if let Err(err) = result {
            // 发货事务失败时，对账回包仍返回已持久化的付款事实。
            tracing::warn!(order_id = %paid.order_id, status = err.status, "external order remains paid; fulfilment will retry");
            orders[index] = paid;
        }
    }
}
