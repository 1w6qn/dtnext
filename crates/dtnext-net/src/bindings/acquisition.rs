pub(crate) mod gacha {
    use dtnext_contract::request;
    use dtnext_shard::player_ops;

    use super::PlayerResponse;
    use crate::server::PostContext;

    crate::bindings::player_commands! {
        advanced_gacha(request::AdvancedGachaRequest => player_ops::gacha::GachaAdvanced { pool_id, use_tkt, item_id });
        get_pool_detail(req: request::GetDetailGachaRequest) =>
            player_ops::gacha::GachaPoolDetail {
                pool_id: req.pool_id,
                group_type: req.gacha_obj_group_type,
            };
        choose_pool_up(request::ChoosePoolUpRequest => player_ops::gacha::GachaChoosePoolUp { pool_id, choose_char });
        get_free_char(request::GetFreeCharRequest => player_ops::gacha::GachaFreeChar { pool_id });
        ten_advanced_gacha(req: request::TenAdvancedGachaRequest) prepare {
            let Some(item_list) = ticket_items(req.item_list) else {
                return crate::server::bad_request();
            };
        } => player_ops::gacha::GachaTenAdvanced {
            pool_id: req.pool_id,
            use_tkt: req.use_tkt,
            item_list,
        };
    }

    fn ticket_items(value: serde_json::Value) -> Option<Vec<(String, i64)>> {
        use serde_json::Value;
        match value {
            Value::Null => Some(Vec::new()),
            Value::String(id) => Some(vec![(id, 1)]),
            Value::Object(map) => map
                .into_iter()
                .map(|(id, count)| Some((id, count.as_i64()?)))
                .collect(),
            Value::Array(rows) => rows
                .iter()
                .map(|row| Some((row["id"].as_str()?.to_owned(), row["count"].as_i64()?)))
                .collect(),
            _ => None,
        }
    }
}

pub(crate) mod recruit {
    use dtnext_contract::request;
    use dtnext_shard::player_ops;

    use super::PlayerResponse;
    use crate::server::bad_request;
    use crate::server::PostContext;

    crate::bindings::player_commands! {
        sync_normal_gacha(_: request::SyncNormalGachaRequest) =>
            player_ops::recruit::RecruitSync {};
        finish_normal_gacha(request::FinishNormalGachaRequest => player_ops::recruit::RecruitFinish { slot_id });
        cancel_normal_gacha(request::CancelNormalGachaRequest => player_ops::recruit::RecruitCancel { slot_id });
        buy_recruit_slot(request::BuyRecruitSlotRequest => player_ops::recruit::RecruitBuySlot { slot_id });
        refresh_tags(request::RefreshTagsGachaRequest => player_ops::recruit::RecruitRefreshTags { slot_id });
        normal_gacha(req: request::NormalGachaRequest) prepare {
            // 特殊招募池不属于普通标签。
            if !matches!(req.special_tag_id, None | Some(-1 | 0)) {
                return bad_request();
            }
        } => player_ops::recruit::RecruitNormal {
            slot_id: req.slot_id,
            tag_list: req.tag_list,
            duration: req.duration,
        };
        boost_normal_gacha(req: request::BoostNormalGachaRequest) prepare {
            if req.buy.is_some_and(|buy| buy != 0) {
                return bad_request();
            }
        } => player_ops::recruit::RecruitBoost {
            slot_id: req.slot_id,
        };
    }
}
