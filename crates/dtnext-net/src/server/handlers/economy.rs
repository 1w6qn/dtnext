use dtnext_rules::ReslockKind;
use super::*;
use dtnext_contract::handler::Economy as Handler;
use dtnext_shard::player_ops;

pub(super) async fn dispatch(handler: Handler, ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        clock,
        state,
        uid,
        body,
        endpoint,
        ..
    } = ctx;
    match handler {
        Handler::ReslockLockInventory => {
            let Some(req) =
                dtnext_contract::request::ReslockLockInventoryRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::inventory::Reslock {
                kind: ReslockKind::LockInventory,
                item_id: req.item_id,
                inst_id: None,
                count: req.count,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReslockUnlockInventory => {
            let Some(req) =
                dtnext_contract::request::ReslockUnlockInventoryRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::inventory::Reslock {
                kind: ReslockKind::UnlockInventory,
                item_id: req.item_id,
                inst_id: None,
                count: req.count,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReslockLockConsumable => {
            let Some(req) =
                dtnext_contract::request::ReslockLockConsumableRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::inventory::Reslock {
                kind: ReslockKind::LockConsumable,
                item_id: req.item_id,
                inst_id: Some(req.inst_id),
                count: req.count,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReslockUnlockConsumable => {
            let Some(req) =
                dtnext_contract::request::ReslockUnlockConsumableRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::inventory::Reslock {
                kind: ReslockKind::UnlockConsumable,
                item_id: req.item_id,
                inst_id: Some(req.inst_id),
                count: req.count,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopLowGoodList
        | Handler::ShopHighGoodList
        | Handler::ShopClassicGoodList
        | Handler::ShopExtraGoodList
        | Handler::ShopLmtgsGoodList
        | Handler::ShopEpgsGoodList
        | Handler::ShopRepGoodList
        | Handler::ShopSkinGoodList
        | Handler::ShopCashGoodList
        | Handler::ShopGpGoodList
        | Handler::ShopFurniGoodList
        | Handler::ShopSocialGoodList
        | Handler::ShopVoucherSkinGoodList
        | Handler::ShopGoodPurchaseState
        | Handler::ShopCashPurchaseResult
        | Handler::ShopCheckForbidden
        | Handler::ShopDecomposePotentialItem
        | Handler::ShopDecomposeClassicPotentialItem
        | Handler::ShopUseVoucherSkin => {
            shop::dispatch(
                handler,
                shop::Context {
                    state: &state,
                    uid: &uid,
                    body: &body,
                    clock,
                    status: endpoint.status,
                },
            )
            .await
        }

        Handler::AdvancedGacha => {
            let Some(req) = dtnext_contract::request::AdvancedGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::gacha::GachaAdvanced {
                pool_id: req.pool_id,
                use_tkt: req.use_tkt,
                item_id: req.item_id,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TenAdvancedGacha => {
            let Some(req) = dtnext_contract::request::TenAdvancedGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::gacha::GachaTenAdvanced {
                pool_id: req.pool_id,
                use_tkt: req.use_tkt,
                item_list: req.item_list,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetPoolDetail => {
            let Some(req) = dtnext_contract::request::GetDetailGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, clock.server_time_seconds(), player_ops::gacha::GachaPoolDetail {
                pool_id: req.pool_id,
                group_type: req.gacha_obj_group_type,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChoosePoolUp => {
            let Some(req) = dtnext_contract::request::ChoosePoolUpRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::gacha::GachaChoosePoolUp {
                pool_id: req.pool_id,
                choose_char: req.choose_char,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetFreeChar => {
            let Some(req) = dtnext_contract::request::GetFreeCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::gacha::GachaFreeChar { pool_id: req.pool_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TemplateShopGetGoodList => {
            let Some(req) = dtnext_contract::request::TemplateGetGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::shop::TemplateShopGetGoodList { shop_id: req.shop_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetVoucherDetail => {
            let Some(req) = dtnext_contract::request::GetVoucherDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let out = send_to_shard(
                &state,
                &uid,
                clock.server_time_seconds(),
                player_ops::inventory::DepotVoucherDetail { item_id: req.item_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetCharGachaVoucherDetail => {
            let Some(req) = dtnext_contract::request::VoucherCharDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let out = send_to_shard(
                &state,
                &uid,
                clock.server_time_seconds(),
                player_ops::inventory::DepotCharGachaInfo { item_id: req.item_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetMaterialVoucherDetail => {
            let Some(req) = dtnext_contract::request::VoucherItemDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let out = send_to_shard(
                &state,
                &uid,
                clock.server_time_seconds(),
                player_ops::inventory::DepotMaterialInfo { item_id: req.item_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VoucherGacha => {
            let Some(req) = dtnext_contract::request::VoucherGachaDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::inventory::DepotVoucherGacha {
                item_id: req.item_id,
                inst_id: req.inst_id,
                char_id: req.char_id,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseCharGachaVoucher => {
            let Some(req) = dtnext_contract::request::UseCharGachaVoucherRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::inventory::DepotUseCharVoucher {
                item_id: req.item_id,
                inst_id: req.inst_id,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseMaterialVoucher => {
            let Some(req) = dtnext_contract::request::UseMaterialVoucherRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::inventory::DepotUseMaterialVoucher {
                item_id: req.item_id,
                inst_id: req.inst_id,
                count: req.count,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseFullPotentialItem => {
            let Some(req) =
                dtnext_contract::request::UseFullPotentialItemRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::inventory::DepotUseFullPotential {
                item_id: req.item_id,
                char_inst_id: req.char_inst_id,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseOptionVoucher => {
            let Some(req) = dtnext_contract::request::UseOptionalVoucherRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::inventory::DepotUseOptionVoucher {
                item_id: req.item_id,
                inst_id: req.inst_id,
                voucher_count: req.voucher_count,
                choices: req.choices,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SyncNormalGacha => {
            if dtnext_contract::request::SyncNormalGachaRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::recruit::RecruitSync {}).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::FinishNormalGacha => {
            let Some(req) = dtnext_contract::request::FinishNormalGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::recruit::RecruitFinish { slot_id: req.slot_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::NormalGacha => {
            let Some(req) = dtnext_contract::request::NormalGachaRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            // 特殊招募池不属于普通标签；尚无活动规则时明确拒绝而非忽略。
            if !matches!(req.special_tag_id.unwrap_or(0), -1 | 0) {
                return Ok(bad_request());
            }
            let (slot_id, tag_list, duration) = (req.slot_id, req.tag_list, req.duration);
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::recruit::RecruitNormal {
                slot_id,
                tag_list,
                duration,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BoostNormalGacha => {
            let Some(req) = dtnext_contract::request::BoostNormalGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            if req.buy.unwrap_or(0) != 0 {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::recruit::RecruitBoost { slot_id: req.slot_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CancelNormalGacha => {
            let Some(req) = dtnext_contract::request::CancelNormalGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::recruit::RecruitCancel { slot_id: req.slot_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BuyRecruitSlot => {
            let Some(req) = dtnext_contract::request::BuyRecruitSlotRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::recruit::RecruitBuySlot { slot_id: req.slot_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RefreshTags => {
            let Some(req) = dtnext_contract::request::RefreshTagsGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::recruit::RecruitRefreshTags { slot_id: req.slot_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
    }
}
