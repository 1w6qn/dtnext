use dtnext_rules::{BuyOutcome, ShopInputs, ShopPurchase, TemplateShopBuyOutcome, TemplateShopPurchase};

use super::{project_reply, PlayerUpdate, Project};
use crate::{persist::OP_TEMPLATE_SHOP_BUY, ShardReply, ShardResult, ShardWorker};

impl PlayerUpdate<ShopPurchase, BuyOutcome> {
    pub fn shop(operation: u16, project: Project<BuyOutcome>) -> Self {
        Self::new(
            operation,
            "purchase_shop_good",
            |player, ctx, command| {
                let inputs = ShopInputs {
                    package: ctx.resources.package.as_deref(),
                    shop: &ctx.resources.shop,
                    gacha: ctx.resources.gacha.as_deref(),
                    voucher: ctx.resources.voucher.as_deref(),
                    free_cash: ctx.free_cash,
                    gacha_skin_seed: matches!(command, ShopPurchase::GachaSkin { .. }).then(|| ctx.seed()),
                };
                Ok(dtnext_rules::purchase_shop_good(player, inputs, ctx.now, &command)?)
            },
            project,
        )
        .prepare(ShardWorker::prepare_purchase)
    }
}

impl PlayerUpdate<TemplateShopPurchase, TemplateShopBuyOutcome> {
    pub fn template_shop(project: Project<TemplateShopBuyOutcome>) -> Self {
        Self::new(
            OP_TEMPLATE_SHOP_BUY,
            "purchase_template_shop_good",
            |player, ctx, command| {
                Ok(dtnext_rules::purchase_template_shop_good(
                    player,
                    ctx.resources.package.as_deref(),
                    &ctx.resources.template_shop,
                    ctx.now,
                    &command,
                )?)
            },
            project,
        )
        .prepare(ShardWorker::prepare_template_purchase)
    }
}

impl ShardWorker {
    fn require_shop_release(&self) -> ShardResult<()> {
        if self.resources.shop_release_match == Some(false) {
            return Err(dtnext_rules::RuleError::bad_request(
                "商店配置和服务内容包不属于同一发布，未扣款。请恢复同版资源与配置后重新读取货架。",
            )
            .into());
        }
        Ok(())
    }

    fn prepare_purchase(
        &mut self,
        uid: &str,
        now: i64,
        command: &ShopPurchase,
        project: Project<BuyOutcome>,
    ) -> ShardResult<Option<ShardReply>> {
        if !self.shop_free_cash {
            // 已付款订单沿用同库收据事务。停售只限制新购，不阻止领取既有订单。
            let paid = match command {
                ShopPurchase::Cash { good_id } => Some((good_id, true)),
                ShopPurchase::Gp { good_id }
                    if !dtnext_rules::shop_buy::gp_good_can_buy_without_payment(
                        &self.resources.shop,
                        good_id,
                    ) =>
                {
                    Some((good_id, false))
                }
                _ => None,
            };
            if let Some((good_id, cash)) = paid {
                return self
                    .shop_claim_paid_good(uid, now, good_id, cash, |outcome, delta| {
                        project_reply(project, outcome, delta)
                    })
                    .map(Some);
            }
        }
        command.check_goods(|id| self.require_purchase_allowed(uid, id, false))?;
        if matches!(
            command,
            ShopPurchase::Store { .. }
                | ShopPurchase::FurniGood { .. }
                | ShopPurchase::FurniGroup { .. }
                | ShopPurchase::Skin { .. }
        ) {
            self.require_shop_release()?;
        }
        Ok(None)
    }

    fn prepare_template_purchase(
        &mut self,
        uid: &str,
        _: i64,
        command: &TemplateShopPurchase,
        _: Project<TemplateShopBuyOutcome>,
    ) -> ShardResult<Option<ShardReply>> {
        self.require_purchase_allowed(uid, &command.good_id, false).inspect_err(|_| {
            tracing::warn!(phase = "purchase_policy", "template shop purchase rejected");
        })?;
        self.require_shop_release().inspect_err(|_| {
            tracing::warn!(phase = "release_identity", "template shop purchase rejected");
        })?;
        Ok(None)
    }
}
