use super::*;

pub(super) async fn dispatch(ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        handler,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Reslock {
                uid: uid_for_shard,
                now,
                kind: dtnext_shard::ReslockKind::LockInventory,
                item_id: req.item_id,
                inst_id: None,
                count: req.count,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Reslock {
                uid: uid_for_shard,
                now,
                kind: dtnext_shard::ReslockKind::UnlockInventory,
                item_id: req.item_id,
                inst_id: None,
                count: req.count,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Reslock {
                uid: uid_for_shard,
                now,
                kind: dtnext_shard::ReslockKind::LockConsumable,
                item_id: req.item_id,
                inst_id: Some(req.inst_id),
                count: req.count,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Reslock {
                uid: uid_for_shard,
                now,
                kind: dtnext_shard::ReslockKind::UnlockConsumable,
                item_id: req.item_id,
                inst_id: Some(req.inst_id),
                count: req.count,
                reply,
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
        | Handler::ShopBuyLowGood
        | Handler::ShopBuyHighGood
        | Handler::ShopBuyClassicGood
        | Handler::ShopBuyExtraGood
        | Handler::ShopBuyLmtgsGood
        | Handler::ShopBuyEpgsGood
        | Handler::ShopBuyRepGood
        | Handler::ShopBuySocialGood
        | Handler::ShopBuyCashGood
        | Handler::ShopBuyFurniGood
        | Handler::ShopBuyFurniGroup
        | Handler::ShopBuySkinGood
        | Handler::ShopBuyGachaSkinGood
        | Handler::ShopBuyGpGood
        | Handler::ShopBuyGpGoodWithTicket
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GachaAdvanced {
                uid: uid_for_shard,
                now,
                pool_id: req.pool_id,
                use_tkt: req.use_tkt,
                item_id: req.item_id,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GachaTenAdvanced {
                uid: uid_for_shard,
                now,
                pool_id: req.pool_id,
                use_tkt: req.use_tkt,
                item_list: req.item_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetPoolDetail => {
            let Some(req) = dtnext_contract::request::GetDetailGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GachaPoolDetail {
                uid: uid_for_shard,
                pool_id: req.pool_id,
                group_type: req.gacha_obj_group_type,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChoosePoolUp => {
            let Some(req) = dtnext_contract::request::ChoosePoolUpRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GachaChoosePoolUp {
                uid: uid_for_shard,
                now,
                pool_id: req.pool_id,
                choose_char: req.choose_char,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetFreeChar => {
            let Some(req) = dtnext_contract::request::GetFreeCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GachaFreeChar {
                uid: uid_for_shard,
                now,
                pool_id: req.pool_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TemplateShopGetGoodList => {
            let Some(req) = dtnext_contract::request::TemplateGetGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::TemplateShopGetGoodList {
                    uid: uid_for_shard,
                    now,
                    shop_id: req.shop_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TemplateShopBuyGood => {
            let Some(req) = dtnext_contract::request::TemplateBuyGoodRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TemplateShopBuyGood {
                uid: uid_for_shard,
                now,
                shop_id: req.shop_id,
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetVoucherDetail => {
            let Some(req) = dtnext_contract::request::GetVoucherDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotVoucherDetail {
                uid: uid_for_shard,
                now: clock.server_time_seconds(),
                item_id: req.item_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetCharGachaVoucherDetail => {
            let Some(req) = dtnext_contract::request::VoucherCharDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotCharGachaInfo {
                uid: uid_for_shard,
                item_id: req.item_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetMaterialVoucherDetail => {
            let Some(req) = dtnext_contract::request::VoucherItemDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotMaterialInfo {
                uid: uid_for_shard,
                item_id: req.item_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VoucherGacha => {
            let Some(req) = dtnext_contract::request::VoucherGachaDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotVoucherGacha {
                uid: uid_for_shard,
                now,
                item_id: req.item_id,
                inst_id: req.inst_id,
                char_id: req.char_id,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotUseCharVoucher {
                uid: uid_for_shard,
                now,
                item_id: req.item_id,
                inst_id: req.inst_id,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::DepotUseMaterialVoucher {
                    uid: uid_for_shard,
                    now,
                    item_id: req.item_id,
                    inst_id: req.inst_id,
                    count: req.count,
                    reply,
                }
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotUseFullPotential {
                uid: uid_for_shard,
                now,
                item_id: req.item_id,
                char_inst_id: req.char_inst_id,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotUseOptionVoucher {
                uid: uid_for_shard,
                now,
                item_id: req.item_id,
                inst_id: req.inst_id,
                voucher_count: req.voucher_count,
                choices: req.choices,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SyncNormalGacha => {
            if dtnext_contract::request::SyncNormalGachaRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitSync {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::FinishNormalGacha => {
            let Some(req) = dtnext_contract::request::FinishNormalGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitFinish {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitNormal {
                uid: uid_for_shard,
                now,
                slot_id,
                tag_list,
                duration,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitBoost {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CancelNormalGacha => {
            let Some(req) = dtnext_contract::request::CancelNormalGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitCancel {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BuyRecruitSlot => {
            let Some(req) = dtnext_contract::request::BuyRecruitSlotRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitBuySlot {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RefreshTags => {
            let Some(req) = dtnext_contract::request::RefreshTagsGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitRefreshTags {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        _ => unreachable!("handler dispatched to the wrong domain"),
    }
}
