use dtnext_rules::{
    BuyOutcome, ShopInputs, ShopPurchase, TemplateShopBuyOutcome, TemplateShopPurchase,
};

use super::{project_reply, PlayerUpdate, Project, UpdateRule};
use crate::{persist::OP_TEMPLATE_SHOP_BUY, ShardError, ShardResult, ShardWorker};

impl PlayerUpdate<ShopPurchase, BuyOutcome> {
    pub const fn shop(operation: u16, project: Project<BuyOutcome>) -> Self {
        Self {
            operation,
            rule: UpdateRule::WithShardResources(ShardWorker::purchase_shop_good),
            project,
        }
    }
}

impl PlayerUpdate<TemplateShopPurchase, TemplateShopBuyOutcome> {
    pub const fn template_shop(project: Project<TemplateShopBuyOutcome>) -> Self {
        Self {
            operation: OP_TEMPLATE_SHOP_BUY,
            rule: UpdateRule::WithShardResources(ShardWorker::purchase_template_shop_good),
            project,
        }
    }
}

impl ShardWorker {
    fn require_shop_release(&self) -> Result<(), ShardError> {
        if self.resources.shop_release_match == Some(false) {
            return Err(dtnext_rules::RuleError::bad_request(
                "商店配置库和服务内容包不属于同一发布，未扣款。请恢复同版资源与配置后重新读取货架。",
            ).into());
        }
        Ok(())
    }

    fn purchase_shop_good(
        &mut self,
        uid: &str,
        now: i64,
        command: ShopPurchase,
        operation: u16,
        project: Project<BuyOutcome>,
    ) -> ShardResult {
        let free_cash = self.shop_free_cash;
        if !free_cash {
            // 已付款订单沿用同库收据事务。停售只限制新购，不阻止领取既有订单。
            let paid = match &command {
                ShopPurchase::Cash { good_id } => Some((good_id, true)),
                ShopPurchase::Gp { good_id } if !self.resources.shop.as_deref().is_some_and(
                    |tables| dtnext_rules::shop_buy::gp_good_is_free(tables, good_id),
                ) => Some((good_id, false)),
                _ => None,
            };
            if let Some((good_id, cash)) = paid {
                return self.shop_claim_paid_good(uid, now, good_id, cash, |outcome, delta| {
                    project_reply(project, outcome, delta)
                });
            }
        }
        command.check_goods(|id| self.require_purchase_allowed(uid, id, false))?;
        if matches!(&command, ShopPurchase::Store { .. } | ShopPurchase::FurniGood { .. }
            | ShopPurchase::FurniGroup { .. } | ShopPurchase::Skin { .. })
        {
            self.require_shop_release()?;
        }
        let shop = self.resources.shop.clone().unwrap_or_default();
        let gacha = self.resources.gacha.clone();
        let voucher = self.resources.voucher.clone();
        let gacha_skin_seed = matches!(command, ShopPurchase::GachaSkin { .. }).then(rand::random);
        if matches!(&command, ShopPurchase::Store { kind: dtnext_rules::ShopListKind::Low, .. }) {
            return self.commit_event_request(uid, now, operation, |candidate, package| {
                let inputs = ShopInputs {
                    package, shop: &shop, gacha: gacha.as_deref(), voucher: voucher.as_deref(),
                    free_cash, gacha_skin_seed,
                };
                let outcome = dtnext_rules::purchase_shop_good(
                    dtnext_rules::PlayerEdit::new(&mut candidate.player), inputs, now, &command,
                )?;
                let local = shop.local_green_view(&mut candidate.player, now);
                let delta = Self::project_local_green_part(candidate.take_delta_part(), local)?;
                project_reply(project, outcome, delta.as_bytes())
            });
        }
        self.commit_update(uid, now, operation, project, |player, package| {
            let inputs = ShopInputs {
                package,
                shop: &shop,
                gacha: gacha.as_deref(),
                voucher: voucher.as_deref(),
                free_cash,
                gacha_skin_seed,
            };
            Ok(dtnext_rules::purchase_shop_good(player, inputs, now, &command)?)
        })
    }

    fn purchase_template_shop_good(
        &mut self,
        uid: &str,
        now: i64,
        command: TemplateShopPurchase,
        operation: u16,
        project: Project<TemplateShopBuyOutcome>,
    ) -> ShardResult {
        self.require_purchase_allowed(uid, &command.good_id, false).inspect_err(|_| {
            tracing::warn!(phase = "purchase_policy", "template shop purchase rejected");
        })?;
        self.require_shop_release().inspect_err(|_| {
            tracing::warn!(phase = "release_identity", "template shop purchase rejected");
        })?;
        let tables = self.resources.template_shop.clone()
            .ok_or_else(|| ShardError::unavailable("模板商店目录未加载"))?;
        self.commit_update(uid, now, operation, project, |player, package| {
            Ok(dtnext_rules::purchase_template_shop_good(player, package, &tables, now, &command)?)
        })
    }
}
