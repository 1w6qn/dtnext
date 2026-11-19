//! 按 WAL 操作重建玩家状态。
//!
//! 该模块只解释已持久化记录；实时请求的提交策略仍由分片工作线程负责。

use super::*;
use crate::building_report::{
    advance_delivery_missions, assist_report_add_manufacture, assist_report_add_trading,
    assist_report_favor_snapshot, assist_report_gold, assist_report_record_favor,
};
use crate::persist::Record;
use crate::tower::tower_slots;
use dtnext_store::Store as PlayerDb;

/// 重放一条模组操作（op 77/78/79）：payload {charInstId, templateId?, equipId, targetLevel?}。
fn replay_equipment(
    record: &Record,
    state: &mut PlayerState,
    package: Option<&Arc<Package>>,
    unlock: bool,
    upgrade: bool,
) {
    let Some(payload) = record_payload(record) else {
        return;
    };
    let char_inst_id = payload
        .get("charInstId")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(-1);
    let template_id = payload
        .get("templateId")
        .and_then(serde_json::Value::as_str);
    let Some(equip_id) = payload.get("equipId").and_then(serde_json::Value::as_str) else {
        return;
    };
    let Some(package) = package else {
        return;
    };
    let result = if unlock {
        dtnext_rules::unlock_equipment(state, Some(&**package), char_inst_id, template_id, equip_id)
    } else if upgrade {
        let target_level = payload
            .get("targetLevel")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        dtnext_rules::upgrade_equipment(
            state,
            Some(&**package),
            char_inst_id,
            template_id,
            equip_id,
            target_level,
        )
    } else {
        dtnext_rules::set_equipment(state, Some(&**package), char_inst_id, template_id, equip_id)
    };
    if let Err(err) = result {
        tracing::warn!(
            seq = record.seq,
            uid = %record.uid,
            error = %err,
            "replay equipment op failed; skipping"
        );
    }
}
/// 随机干员与刷新标签从 WAL 读取；新旧业务语义分别重放，失败不提交半个操作。
fn replay_gacha_record(
    package: Option<&Arc<Package>>,
    gacha: Option<&dtnext_rules::GachaTables>,
    state: &mut PlayerState,
    record: &Record,
) {
    let Some(payload) = record_payload(record) else {
        return;
    };
    let Some(package) = package else {
        return;
    };
    let version = payload
        .get("gachaVersion")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(1);
    if !matches!(version, 1..=3) {
        tracing::warn!(
            seq = record.seq,
            version,
            "unsupported gacha WAL version; state unchanged"
        );
        return;
    }
    let v2 = version >= 2;
    let slot = payload
        .get("slotId")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or_default();
    let pool = payload
        .get("poolId")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let integers = |key: &str| -> Vec<i64> {
        payload
            .get(key)
            .and_then(serde_json::Value::as_array)
            .map(|items| items.iter().filter_map(serde_json::Value::as_i64).collect())
            .unwrap_or_default()
    };
    let strings = |key: &str| -> Vec<String> {
        payload
            .get(key)
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let tags = integers("tags");
    let mut prepared = state.fork();
    let result = match record.op {
        OP_RECRUIT_SYNC => dtnext_rules::sync_normal_gacha(&mut prepared, record.ts).map(|_| ()),
        OP_RECRUIT_CANCEL => if v2 {
            dtnext_rules::cancel_normal_gacha(&mut prepared, package, record.ts, slot, Some(&tags))
        } else {
            dtnext_rules::recruit::cancel_normal_gacha_legacy(
                &mut prepared,
                package,
                slot,
                Some(&tags),
            )
        }
        .map(|_| ()),
        OP_RECRUIT_BUY_SLOT => {
            let apply = if v2 {
                dtnext_rules::buy_recruit_slot
            } else {
                dtnext_rules::recruit::buy_recruit_slot_legacy
            };
            apply(&mut prepared, package, slot, Some(&tags)).map(|_| ())
        }
        OP_RECRUIT_NORMAL => {
            let apply = if v2 {
                dtnext_rules::normal_gacha
            } else {
                dtnext_rules::recruit::normal_gacha_legacy
            };
            apply(
                &mut prepared,
                package,
                record.ts,
                slot,
                &integers("tagList"),
                payload
                    .get("duration")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or_default(),
                Some(&tags),
            )
            .map(|_| ())
        }
        OP_RECRUIT_BOOST => {
            let apply = if v2 {
                dtnext_rules::boost_normal_gacha
            } else {
                dtnext_rules::recruit::boost_normal_gacha_legacy
            };
            apply(&mut prepared, package, record.ts, slot).map(|_| ())
        }
        OP_RECRUIT_FINISH => {
            let apply = if v2 {
                dtnext_rules::finish_normal_gacha
            } else {
                dtnext_rules::recruit::finish_normal_gacha_legacy
            };
            let outcome = dtnext_rules::FinishRecord {
                char_id: payload
                    .get("charId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                filter_tags: integers("filterTags"),
                tags,
            };
            apply(&mut prepared, package, record.ts, slot, Some(&outcome)).map(|_| ())
        }
        OP_RECRUIT_REFRESH_TAGS => {
            let apply = if v2 {
                dtnext_rules::refresh_normal_tags
            } else {
                dtnext_rules::recruit::refresh_normal_tags_legacy
            };
            apply(
                &mut prepared,
                package,
                slot,
                Some(&tags),
                Some(payload.get("stock").and_then(serde_json::Value::as_i64)),
            )
            .map(|_| ())
        }
        OP_GACHA_ADVANCED => {
            if version == 3 {
                let pity = payload.get("pity").cloned().and_then(|value| {
                    serde_json::from_value::<dtnext_rules::gacha::GachaPityRecord>(value).ok()
                });
                match pity {
                    Some(pity) => dtnext_rules::gacha::advanced_gacha_v3(
                        &mut prepared,
                        package,
                        gacha,
                        record.ts,
                        pool,
                        payload
                            .get("useTkt")
                            .and_then(serde_json::Value::as_i64)
                            .unwrap_or_default(),
                        payload.get("itemId").and_then(serde_json::Value::as_str),
                        Some(&strings("charIds")),
                        Some(&pity),
                        0,
                    )
                    .map(|_| ()),
                    None => Err(dtnext_rules::RuleError::bad_request(
                        "v3 寻访日志缺少保底来源记录",
                    )),
                }
            } else {
                let apply = if v2 {
                    dtnext_rules::advanced_gacha
                } else {
                    dtnext_rules::gacha::advanced_gacha_legacy
                };
                apply(
                    &mut prepared,
                    package,
                    gacha,
                    record.ts,
                    pool,
                    payload
                        .get("useTkt")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or_default(),
                    payload.get("itemId").and_then(serde_json::Value::as_str),
                    Some(&strings("charIds")),
                )
                .map(|_| ())
            }
        }
        OP_GACHA_TEN_ADVANCED => {
            if version == 3 {
                let pity = payload.get("pity").cloned().and_then(|value| {
                    serde_json::from_value::<dtnext_rules::gacha::GachaPityRecord>(value).ok()
                });
                match pity {
                    Some(pity) => dtnext_rules::gacha::ten_advanced_gacha_v3(
                        &mut prepared,
                        package,
                        gacha,
                        record.ts,
                        pool,
                        payload
                            .get("useTkt")
                            .and_then(serde_json::Value::as_i64)
                            .unwrap_or_default(),
                        &gacha_item_pairs(
                            payload.get("itemList").unwrap_or(&serde_json::Value::Null),
                        ),
                        Some(&strings("charIds")),
                        Some(&pity),
                        0,
                    )
                    .map(|_| ()),
                    None => Err(dtnext_rules::RuleError::bad_request(
                        "v3 寻访日志缺少保底来源记录",
                    )),
                }
            } else {
                let apply = if v2 {
                    dtnext_rules::ten_advanced_gacha
                } else {
                    dtnext_rules::gacha::ten_advanced_gacha_legacy
                };
                apply(
                    &mut prepared,
                    package,
                    gacha,
                    record.ts,
                    pool,
                    payload
                        .get("useTkt")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or_default(),
                    &gacha_item_pairs(payload.get("itemList").unwrap_or(&serde_json::Value::Null)),
                    Some(&strings("charIds")),
                )
                .map(|_| ())
            }
        }
        OP_GACHA_CHOOSE_POOL_UP => {
            let apply = if v2 {
                dtnext_rules::choose_pool_up
            } else {
                dtnext_rules::gacha::choose_pool_up_legacy
            };
            apply(
                gacha,
                package,
                &mut prepared,
                pool,
                payload
                    .get("chooseChar")
                    .unwrap_or(&serde_json::Value::Null),
            )
            .map(|_| ())
        }
        OP_GACHA_FREE_CHAR => {
            let apply = if version == 3 {
                dtnext_rules::gacha::claim_free_char_v3
            } else if v2 {
                dtnext_rules::claim_free_char
            } else {
                dtnext_rules::gacha::claim_free_char_legacy
            };
            apply(&mut prepared, package, gacha, record.ts, pool).map(|_| ())
        }
        _ => unreachable!(),
    };
    match result {
        Ok(()) => *state = prepared,
        Err(error) => {
            tracing::warn!(seq = record.seq, uid = %record.uid, op = record.op, v2, %error, "replay gacha failed; state unchanged")
        }
    }
}

/// 重放一条 WAL 记录到玩家状态。
///
/// 注意：WAL 是 write-ahead（先记录后执行），极端情况下会记录一条执行失败的操作；
/// 重放时规则错误按"原请求未生效"处理（规则均为先校验后扣减，失败不落状态）。
/// 同一玩家的日志按序调用 `apply`，该上下文中的规则资源始终只读。
#[derive(Clone, Copy)]
pub(super) struct Context<'a> {
    pub(super) package: Option<&'a Arc<Package>>,
    pub(super) voucher: Option<&'a dtnext_rules::VoucherTable>,
    pub(super) formulas: &'a HashMap<String, ManufactFormula>,
    pub(super) workshop_formulas: &'a HashMap<String, WorkshopFormula>,
    pub(super) workshop_bonus: &'a HashMap<String, Vec<String>>,
    pub(super) item_catalog: &'a dtnext_rules::ItemCatalog,
    pub(super) char_names: &'a dtnext_rules::CharNameIndex,
    pub(super) constants: &'a BuildingConstants,
    pub(super) trading: &'a TradingConstants,
    pub(super) clue: &'a ClueConstants,
    pub(super) furniture: &'a FurnitureIndex,
    pub(super) shop: Option<&'a dtnext_rules::ShopTables>,
    pub(super) crisis: Option<&'a dtnext_rules::CrisisTables>,
    pub(super) gacha: Option<&'a dtnext_rules::GachaTables>,
}

impl Context<'_> {
    /// 解释单条 WAL 记录；错误策略由对应操作分支保持原有语义。
    pub(super) fn apply(&self, db: &PlayerDb, state: &mut PlayerState, record: &Record) {
        let Self {
            package,
            voucher,
            formulas,
            workshop_formulas,
            workshop_bonus,
            item_catalog,
            char_names,
            constants,
            trading,
            clue,
            furniture,
            shop,
            crisis,
            gacha,
        } = *self;
        if record.op == persist::OP_APRIL_FOOL_COMMIT {
            if let Some(payload) = record_payload(record) {
                if let Err(error) = april_fool::replay(state, &payload) {
                    tracing::error!(seq = record.seq, %error, "replay april receipt failed");
                }
            }
            return;
        }
        if (OP_CRISIS_GET_INFO..=OP_CRISIS_V2_CONFIRM_MISSIONS).contains(&record.op) {
            if let Some(payload) =
                record_payload(record).filter(|p| p.get("crisisVersion").is_some())
            {
                let result = if payload
                    .get("crisisVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(1)
                {
                    payload
                        .get("receipt")
                        .ok_or_else(|| anyhow::anyhow!("missing crisis receipt"))
                        .and_then(|receipt| shop_wal::replay(state, receipt))
                } else {
                    Err(anyhow::anyhow!("unsupported crisis receipt version"))
                };
                if let Err(error) = result {
                    tracing::error!(seq=record.seq, %error, "replay crisis receipt failed; state unchanged");
                }
                return;
            }
        }
        if record.op == persist::OP_GALLERY_COMMIT {
            if let Some(payload) = record_payload(record) {
                if let Err(error) = gallery::replay(state, &payload) {
                    tracing::error!(seq = record.seq, %error, "replay gallery receipt failed");
                }
            }
            return;
        }
        if matches!(
            record.op,
            OP_SQUAD_FORMATION
                | OP_CHANGE_SQUAD_NAME
                | OP_UNLOCK_HIDE_STAGE
                | OP_FINISH_STORY_STAGE
                | OP_GET_MAINLINE_CACHE
                | OP_GET_COW_LEVEL_REWARD
                | OP_GET_MAINLINE_RECORD_REWARDS
                | OP_QUEST_SAVE_REPLAY
        ) {
            if let Some(payload) = record_payload(record)
                .filter(|p| p.get("questVersion").and_then(serde_json::Value::as_i64) == Some(2))
            {
                let Some(parts) = payload
                    .get("partitions")
                    .and_then(serde_json::Value::as_object)
                else {
                    return;
                };
                let mut prepared = state.fork();
                for (key, value) in parts {
                    if let Err(error) = prepared.set_value(&[key], value.clone()) {
                        tracing::error!(seq = record.seq, op = record.op, %error, "replay quest result failed");
                        return;
                    }
                }
                *state = prepared;
                return;
            }
        }
        if record.op == persist::OP_RUNE_ARCHIVE_COMMIT {
            if let Some(payload) = record_payload(record) {
                if let Err(error) = rune::replay(state, &payload) {
                    tracing::error!(seq=record.seq, %error, "rune archive replay failed; state unchanged");
                }
            }
            return;
        }
        if (OP_SHOP_BUY_LOW_GOOD..=OP_SHOP_USE_VOUCHER_SKIN).contains(&record.op)
            || matches!(
                record.op,
                OP_SHOP_REFRESH_MONTHLY | OP_SHOP_REFRESH_GP | OP_TEMPLATE_SHOP_BUY
            )
        {
            if let Some(payload) =
                record_payload(record).filter(|payload| payload.get("shopVersion").is_some())
            {
                if let Err(error) = shop_wal::replay(state, &payload) {
                    tracing::error!(seq=record.seq, %error, "shop receipt replay failed; state unchanged");
                }
                return;
            }
        }
        if matches!(
            record.op,
            OP_CONFIRM_MISSION
                | OP_CONFIRM_MISSION_LIST
                | OP_AUTO_CONFIRM_MISSIONS
                | OP_CONFIRM_MISSION_GROUP
                | OP_CONFIRM_MULTI_GROUP_MISSION_LIST
                | OP_EXCHANGE_MISSION_REWARDS
                | OP_MEDAL_REWARD
                | OP_MEDAL_SET_CUSTOM
        ) {
            if let Some(payload) = record_payload(record).filter(|payload| {
                payload
                    .get("missionMedalVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2)
            }) {
                let mut staged = PlayerWorker::new(state.fork(), package.cloned());
                let package = package.map(Arc::as_ref);
                let text = |key: &str| {
                    payload
                        .get(key)
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                };
                let ids = |key: &str| {
                    payload
                        .get(key)
                        .and_then(serde_json::Value::as_array)
                        .map(|values| {
                            values
                                .iter()
                                .filter_map(serde_json::Value::as_str)
                                .map(str::to_string)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                };
                let result = match record.op {
                    OP_CONFIRM_MISSION => {
                        staged.confirm_mission_response(record.ts, text("missionId"), package)
                    }
                    OP_CONFIRM_MISSION_LIST => {
                        staged.confirm_mission_list_response(record.ts, &ids("missionIds"), package)
                    }
                    OP_AUTO_CONFIRM_MISSIONS => {
                        staged.auto_confirm_missions_response(record.ts, text("type"), package)
                    }
                    OP_CONFIRM_MISSION_GROUP => staged.confirm_mission_group_response(
                        record.ts,
                        text("missionGroupId"),
                        package,
                    ),
                    OP_CONFIRM_MULTI_GROUP_MISSION_LIST => staged
                        .confirm_multi_group_mission_list_response(
                            record.ts,
                            &ids("missionIds"),
                            &ids("missionGroupIds"),
                            package,
                        ),
                    OP_EXCHANGE_MISSION_REWARDS => staged.exchange_mission_rewards_response(
                        record.ts,
                        text("targetRewardsId"),
                        package,
                    ),
                    OP_MEDAL_REWARD => staged.medal_reward_response(
                        record.ts,
                        text("medalId"),
                        text("group"),
                        package,
                    ),
                    OP_MEDAL_SET_CUSTOM => staged.medal_set_custom_data_response(
                        payload.get("index").and_then(serde_json::Value::as_str),
                        payload.get("data").unwrap_or(&serde_json::Value::Null),
                    ),
                    _ => unreachable!(),
                };
                match result {
                    Ok(_) => *state = staged.player,
                    Err(error) => tracing::warn!(seq = record.seq, uid = %record.uid, ?error,
                    "replay mission/medal v2 failed; state unchanged"),
                }
                return;
            }
        }
        if record.op == persist::OP_GACHA_FRESH_ORIGIN {
            let mut prepared = state.fork();
            let valid = record_payload(record).is_some_and(|payload| {
                payload.get("version").and_then(serde_json::Value::as_i64) == Some(3)
                    && payload.get("source").and_then(serde_json::Value::as_str) == Some("minimal")
            });
            if valid {
                match dtnext_rules::gacha::initialize_fresh_gacha_pity(&mut prepared) {
                    Ok(()) => *state = prepared,
                    Err(error) => {
                        tracing::warn!(seq = record.seq, %error, "replay fresh gacha origin failed; state unchanged")
                    }
                }
            } else {
                tracing::warn!(
                    seq = record.seq,
                    "invalid fresh gacha origin record; state unchanged"
                );
            }
            return;
        }
        if matches!(
            record.op,
            OP_RECRUIT_SYNC
                | OP_RECRUIT_CANCEL
                | OP_RECRUIT_BUY_SLOT
                | OP_RECRUIT_NORMAL
                | OP_RECRUIT_BOOST
                | OP_RECRUIT_FINISH
                | OP_RECRUIT_REFRESH_TAGS
                | OP_GACHA_ADVANCED
                | OP_GACHA_TEN_ADVANCED
                | OP_GACHA_CHOOSE_POOL_UP
                | OP_GACHA_FREE_CHAR
        ) {
            replay_gacha_record(package, gacha, state, record);
            return;
        }
        if matches!(
            record.op,
            OP_STORY_REVIEW_MARK_ACCE_KNOWN
                | OP_STORY_REVIEW_READ
                | OP_STORY_REVIEW_UNLOCK_BY_COIN
                | OP_STORY_REVIEW_REWARD_GROUP
                | OP_STORY_REVIEW_TRAIL_REWARD
                | OP_FINISH_STORY
        ) {
            if let Some(payload) = record_payload(record).filter(|payload| {
                payload
                    .get("storyReviewVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2)
            }) {
                let mut prepared = state.fork();
                let package = package.map(|package| package.as_ref());
                let story_id = payload
                    .get("storyId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let group_id = payload
                    .get("groupId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let result = match record.op {
                    OP_STORY_REVIEW_MARK_ACCE_KNOWN => {
                        dtnext_rules::mark_story_acce_known(&mut prepared).map(|_| ())
                    }
                    OP_STORY_REVIEW_READ => {
                        dtnext_rules::read_story(&mut prepared, package, record.ts, story_id)
                            .map(|_| ())
                    }
                    OP_STORY_REVIEW_UNLOCK_BY_COIN => dtnext_rules::unlock_story_by_coin(
                        &mut prepared,
                        package,
                        record.ts,
                        story_id,
                    )
                    .map(|_| ()),
                    OP_STORY_REVIEW_REWARD_GROUP => {
                        dtnext_rules::reward_group(&mut prepared, package, record.ts, group_id)
                            .map(|_| ())
                    }
                    OP_STORY_REVIEW_TRAIL_REWARD => {
                        let ids = payload
                            .get("rewardIdList")
                            .and_then(serde_json::Value::as_array)
                            .map(|ids| {
                                ids.iter()
                                    .filter_map(serde_json::Value::as_str)
                                    .map(str::to_string)
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        dtnext_rules::trail_reward(
                            &mut prepared,
                            package,
                            record.ts,
                            group_id,
                            &ids,
                        )
                        .map(|_| ())
                    }
                    OP_FINISH_STORY => {
                        dtnext_rules::finish_story(&mut prepared, package, record.ts, story_id)
                            .map(|_| ())
                    }
                    _ => unreachable!(),
                };
                match result {
                    Ok(()) => *state = prepared,
                    Err(error) => {
                        tracing::warn!(seq = record.seq, uid = %record.uid, %error, "replay story v2 failed; state unchanged")
                    }
                }
                return;
            }
        }
        match record.op {
            persist::OP_MISSION_PERIOD_REFRESH => {
                if let Some(package) = package {
                    if let Err(err) =
                        dtnext_rules::mission::refresh_mission_period(state, package, record.ts)
                    {
                        tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay mission period refresh failed");
                    }
                }
            }
            persist::OP_USER_COMMIT_V2 | persist::OP_RETRO_REFRESH | persist::OP_SOCIAL_COMMIT => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                if record.op == persist::OP_SOCIAL_COMMIT
                    && payload.get("version").and_then(serde_json::Value::as_i64) != Some(1)
                {
                    tracing::error!(seq = record.seq, "unsupported social commit version");
                    return;
                }
                if record.op == persist::OP_RETRO_REFRESH
                    && payload
                        .get("retroVersion")
                        .and_then(serde_json::Value::as_i64)
                        != Some(1)
                {
                    tracing::error!(seq = record.seq, "unsupported retro refresh WAL version");
                    return;
                }
                let Some(parts) = payload
                    .get("partitions")
                    .and_then(serde_json::Value::as_object)
                else {
                    return;
                };
                let mut prepared = state.fork();
                for (key, value) in parts {
                    if let Err(error) = prepared.set_value(&[key], value.clone()) {
                        tracing::error!(seq = record.seq, op = record.op, %error, "replay partition commit failed");
                        return;
                    }
                }
                *state = prepared;
            }
            OP_SYNC_DATA => {
                // pushFlags.status 与 lastOnlineTs 由下面的 refresh_missions 按同一「新会话」
                // 判定重算（与 live 路径同一函数），这里不再单独置位。
                // 凭证区月度轮转已从 syncData 移出（官方 syncData 不推进 LS 编号），
                // 列表/购买端点各自在 live 路径处理，因此重放 syncData 时不再轮转。
                if let Err(err) = dtnext_rules::credit_shop_refresh_daily(state, record.ts) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay refresh credit shop failed"
                    );
                }
                if let Some(package) = package {
                    // 与 live 路径同一门控：同一条 syncData 记录在「状态没变」时重放只是空转。
                    // 门控记录本身也是幂等的（版本号/时刻/游戏日都取自本次重放），因此崩溃重试
                    // 不会漏掉首次点亮：任何真实写入都会让版本号失配、下一次重放必然完整回算。
                    match dtnext_rules::refresh_sync(state, package, record.ts) {
                        Ok(refresh) if !refresh.medals.finished_ids.is_empty() => {
                            // 重放发生在物化/首个请求之前，没有稳定的响应边界；只回填状态并记日志，
                            // 不在这里下发 medalFinish（否则崩溃重试会重复弹窗，且可能无人接收）。
                            tracing::info!(
                                seq = record.seq,
                                uid = %record.uid,
                                count = refresh.medals.finished_ids.len(),
                                "replay syncData backfilled medals (no push)"
                            );
                        }
                        Ok(_) => {}
                        Err(err) => tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay refresh missions and medals failed"
                        ),
                    }
                    if let Err(err) =
                        dtnext_rules::tower_refresh_period(state, Some(package), record.ts)
                    {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay refresh tower reward period failed"
                        );
                    }
                }
            }
            OP_SHOP_REFRESH_MONTHLY => {
                // 列表端点触发的凭证区月度轮转：重放按同一 dnExt.shop.lsResetMonth 基线与
                // 记录时戳重算，幂等（同月重复重放不改状态）。
                if let Err(err) = dtnext_rules::refresh_monthly_shop(state, record.ts) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay refresh monthly shop failed"
                    );
                }
                // 切片 164：同一记录可携带 LS 期次轮转（payload.ls=true）。
                let ls_rotated = record_payload(record)
                    .and_then(|payload| payload.get("ls").and_then(serde_json::Value::as_bool))
                    .unwrap_or(false);
                if ls_rotated {
                    if let Some(shop) = shop {
                        if let Err(err) = dtnext_rules::refresh_ls_shop(state, shop, record.ts) {
                            tracing::warn!(
                                seq = record.seq,
                                uid = %record.uid,
                                error = %err,
                                "replay refresh ls shop failed"
                            );
                        }
                    }
                }
            }
            OP_SHOP_REFRESH_GP => {
                // 列表端点触发的 GP 周/月组轮转：重放按同一官方载荷（内容包外置
                // GPGoodList.json）与记录时戳重算，幂等（组 id 未变时不写状态）。
                if let Some(shop) = shop {
                    if let Err(err) = dtnext_rules::refresh_gp_shop(state, shop, record.ts) {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay refresh gp shop failed"
                        );
                    }
                }
            }
            OP_RLV2_CREATE_GAME => {
                // 建局重放：用记录时间戳作 now（pending 里的确定性随机由此与实时一致），
                // 规则层整段重写 current，幂等。
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let args = dtnext_rules::rlv2::CreateGameArgs {
                    theme: payload
                        .get("theme")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    mode: payload
                        .get("mode")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    mode_grade: payload
                        .get("modeGrade")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or_default(),
                    predefined_id: payload
                        .get("predefinedId")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    activity_id: payload
                        .get("activityId")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                };
                if let Err(err) = dtnext_rules::rlv2::create_game(state, package, record.ts, &args)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 createGame failed"
                    );
                }
            }
            OP_RLV2_CHOOSE_INITIAL_RELIC => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let select = payload
                    .get("select")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) =
                    dtnext_rules::rlv2::choose_initial_relic(state, package, record.ts, select)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 chooseInitialRelic failed"
                    );
                }
            }
            OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let select = payload
                    .get("select")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::rlv2::choose_initial_recruit_set(
                    state, package, record.ts, select,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 chooseInitialRecruitSet failed"
                    );
                }
            }
            OP_RLV2_GIVE_UP_GAME => {
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::rlv2::give_up_game(state, package, record.ts) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 giveUpGame failed"
                    );
                }
            }
            OP_RLV2_FINISH_EVENT => {
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::rlv2::finish_event(state, package, record.ts) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 finishEvent failed"
                    );
                }
            }
            OP_RLV2_CONFIRM_PREDICT => {
                if let Err(err) = dtnext_rules::rlv2::confirm_predict(state) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 confirmPredict failed"
                    );
                }
            }
            OP_RLV2_MOVE_AND_BATTLE_START => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let to = payload
                    .get("to")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({}));
                if let Err(err) =
                    dtnext_rules::rlv2::move_and_battle_start(state, package, record.ts, &to)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 moveAndBattleStart failed"
                    );
                }
            }
            OP_RLV2_BATTLE_FINISH => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let outcome = dtnext_rules::rlv2::BattleOutcome {
                    complete_state: payload
                        .get("completeState")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0),
                    kill_cnt: payload
                        .get("killCnt")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0),
                    interrupt: payload
                        .get("interrupt")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    give_up: payload
                        .get("giveUp")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                };
                if let Err(err) =
                    dtnext_rules::rlv2::battle_finish(state, package, record.ts, &outcome)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 battleFinish failed"
                    );
                }
            }
            OP_RLV2_CHOOSE_BATTLE_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::rlv2::choose_battle_reward(
                    state,
                    package,
                    record.ts,
                    payload
                        .get("index")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0),
                    payload
                        .get("sub")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0),
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 chooseBattleReward failed"
                    );
                }
            }
            OP_RLV2_FINISH_BATTLE_REWARD => {
                let Some(package) = package else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::rlv2::finish_battle_reward(state, package, record.ts)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 finishBattleReward failed"
                    );
                }
            }
            OP_RLV2_MOVE_TO => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let to = payload
                    .get("to")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({}));
                if let Err(err) = dtnext_rules::rlv2::move_to(state, package, record.ts, &to) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 moveTo failed"
                    );
                }
            }
            OP_RLV2_SELECT_CHOICE => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let choice = payload
                    .get("choice")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                if let Err(err) =
                    dtnext_rules::rlv2::select_choice(state, package, record.ts, choice)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 selectChoice failed"
                    );
                }
            }
            OP_RLV2_ACTIVE_RECRUIT_TICKET => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let id = payload
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) =
                    dtnext_rules::rlv2::active_recruit_ticket(state, package, record.ts, id)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 activeRecruitTicket failed"
                    );
                }
            }
            OP_RLV2_RECRUIT_CHAR => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let ticket_index = payload
                    .get("ticketIndex")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let option_id = payload
                    .get("optionId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::rlv2::recruit_char(state, ticket_index, option_id) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 recruitChar failed"
                    );
                }
            }
            OP_RLV2_CLOSE_RECRUIT_TICKET => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let id = payload
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::rlv2::close_recruit_ticket(state, id) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 closeRecruitTicket failed"
                    );
                }
            }

            OP_RLV2_DICE_CHOICE => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let choice = payload
                    .get("choice")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::rlv2::dice_choice(state, package, record.ts, choice)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 diceChoice failed"
                    );
                }
            }
            OP_RLV2_GAME_SETTLE => {
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::rlv2_settle::game_settle(state, package, record.ts)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 gameSettle failed"
                    );
                }
            }
            OP_RLV2_SHOP_ACTION => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let strings = |key: &str| {
                    payload
                        .get(key)
                        .and_then(serde_json::Value::as_array)
                        .map(|values| {
                            values
                                .iter()
                                .filter_map(serde_json::Value::as_str)
                                .map(str::to_string)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                };
                let buy = strings("buy");
                let recycle = strings("recycle");
                let leave = payload
                    .get("leave")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                if let Err(err) = dtnext_rules::rlv2::shop_action(
                    state, package, record.ts, &buy, &recycle, leave,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 shopAction failed"
                    );
                }
            }
            OP_RLV2_REFRESH_SHOP => {
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::rlv2::refresh_shop(state, package, record.ts) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 refreshShop failed"
                    );
                }
            }
            OP_RLV2_BANK_PUT => {
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::rlv2::bank_put(state, package, record.ts) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 bankPut failed"
                    );
                }
            }
            OP_RLV2_BANK_WITHDRAW => {
                let Some(package) = package else {
                    return;
                };
                let count = record_payload(record)
                    .and_then(|payload| payload.get("count").and_then(serde_json::Value::as_i64));
                if let Err(err) = dtnext_rules::rlv2::bank_withdraw(state, package, count) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 bankWithdraw failed"
                    );
                }
            }
            OP_RLV2_CONFIRM_TRADER_RETURN => {
                let Some(package) = package else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::rlv2::confirm_trader_return(state, package, record.ts)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 confirmTraderReturn failed"
                    );
                }
            }
            OP_RLV2_SHOP_BATTLE_START => {
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::rlv2::shop_battle_start(state, package, record.ts) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 shopBattleStart failed"
                    );
                }
            }
            OP_RLV2_READ_ENDING_CHANGE => {
                if let Err(err) = dtnext_rules::rlv2::read_ending_change(state) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 readEndingChange failed"
                    );
                }
            }
            OP_RLV2_SET_PINNED => {
                let Some(package) = package else {
                    return;
                };
                let id = record_payload(record).and_then(|payload| {
                    payload
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                });
                if let Err(err) = dtnext_rules::rlv2::set_pinned(state, package, id.as_deref()) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 setPinned failed"
                    );
                }
            }
            OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL => {
                let select = record_payload(record)
                    .and_then(|payload| {
                        payload
                            .get("select")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or_default();
                if let Err(err) =
                    dtnext_rules::rlv2::choose_initial_explore_tool(state, record.ts, &select)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 chooseInitialExploreTool failed"
                    );
                }
            }
            OP_RLV2_CONFIRM_ZONE_REWARD => {
                let item_type = record_payload(record)
                    .and_then(|payload| {
                        payload
                            .get("itemType")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::rlv2::confirm_zone_reward(state, &item_type) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 confirmZoneReward failed"
                    );
                }
            }
            OP_RLV2_REROLL_NODE => {
                let Some(package) = package else {
                    return;
                };
                let node_index = record_payload(record)
                    .and_then(|payload| {
                        payload
                            .get("nodeIndex")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or_default();
                if let Err(err) =
                    dtnext_rules::rlv2::reroll_node(state, package, record.ts, &node_index)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rlv2 rerollNode failed"
                    );
                }
            }
            OP_SHOP_BUY_LOW_GOOD
            | OP_SHOP_BUY_HIGH_GOOD
            | OP_SHOP_BUY_CLASSIC_GOOD
            | OP_SHOP_BUY_EXTRA_GOOD
            | OP_SHOP_BUY_LMTGS_GOOD
            | OP_SHOP_BUY_EPGS_GOOD
            | OP_SHOP_BUY_REP_GOOD
            | OP_SHOP_BUY_SOCIAL_GOOD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(shop) = shop else {
                    return;
                };
                let kind = payload
                    .get("kind")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let Some(kind) = dtnext_rules::ShopListKind::from_wire(kind) else {
                    return;
                };
                let good_id = payload
                    .get("goodId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let count = payload
                    .get("count")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                if let Err(err) = dtnext_rules::shop_buy::legacy::buy_store_good(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    shop,
                    gacha,
                    kind,
                    good_id,
                    count,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay shop buy good failed; skipping"
                    );
                }
            }
            OP_SHOP_BUY_CASH_GOOD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(shop) = shop else {
                    return;
                };
                let good_id = payload
                    .get("goodId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                // 已落 WAL 的现金购买说明当时放行过，重放按放行走（否则重启后与客户端不一致）。
                if let Err(err) = dtnext_rules::shop_buy::legacy::buy_cash_good(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    shop,
                    good_id,
                    true,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay shop buyCashGood failed; skipping"
                    );
                }
            }
            OP_SHOP_BUY_FURNI_GOOD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(shop) = shop else {
                    return;
                };
                let good_id = payload
                    .get("goodId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let buy_count = payload
                    .get("buyCount")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let cost_type = payload.get("costType").and_then(serde_json::Value::as_str);
                if let Err(err) = dtnext_rules::shop_buy::legacy::buy_furni_good(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    shop,
                    good_id,
                    buy_count,
                    cost_type,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay shop buyFurniGood failed; skipping"
                    );
                }
            }
            OP_SHOP_BUY_FURNI_GROUP => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(shop) = shop else {
                    return;
                };
                let goods = payload
                    .get("goods")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                if let Err(err) = dtnext_rules::shop_buy::legacy::buy_furni_group(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    shop,
                    &goods,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay shop buyFurniGroup failed; skipping"
                    );
                }
            }
            OP_SHOP_BUY_SKIN_GOOD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(shop) = shop else {
                    return;
                };
                let good_id = payload
                    .get("goodId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::shop_buy::legacy::buy_skin_good(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    shop,
                    good_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay shop buySkinGood failed; skipping"
                    );
                }
            }
            OP_SHOP_BUY_GP_GOOD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(shop) = shop else {
                    return;
                };
                let good_id = payload
                    .get("goodId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                // 同 buyCashGood：记录存在即代表当时放行。
                if let Err(err) = dtnext_rules::shop_buy::legacy::buy_gp_good(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    shop,
                    good_id,
                    true,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay shop buyGPGood failed; skipping"
                    );
                }
            }
            OP_SHOP_BUY_GP_GOOD_WITH_TICKET => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(shop) = shop else {
                    return;
                };
                let good_id = payload
                    .get("goodId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let ticket_id = payload
                    .get("ticketId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::shop_buy::legacy::buy_gp_good_with_ticket(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    shop,
                    good_id,
                    ticket_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay shop buyGPGoodWithTicket failed; skipping"
                    );
                }
            }
            OP_SHOP_BUY_GACHA_SKIN_GOOD => {
                // 无盲盒数据，恒拒绝，不写 WAL；防御性忽略历史记录。
            }
            OP_SHOP_DECOMPOSE_POTENTIAL | OP_SHOP_DECOMPOSE_CLASSIC_POTENTIAL => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let classic = record.op == OP_SHOP_DECOMPOSE_CLASSIC_POTENTIAL;
                let ids: Vec<String> = payload
                    .get("charInstIds")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::shop_buy::legacy::decompose_potential_item(
                    state,
                    package.as_ref(),
                    record.ts,
                    classic,
                    &ids,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay shop decomposePotentialItem failed; skipping"
                    );
                }
            }
            OP_SHOP_USE_VOUCHER_SKIN => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(shop) = shop else {
                    return;
                };
                let good_id = payload
                    .get("goodId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let skin_id = payload.get("skinId").and_then(serde_json::Value::as_str);
                let item_id = payload.get("itemId").and_then(serde_json::Value::as_str);
                if let Err(err) = dtnext_rules::shop_buy::legacy::use_voucher_skin(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    shop,
                    good_id,
                    skin_id,
                    item_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay shop useVoucherSkin failed; skipping"
                    );
                }
            }

            OP_CRISIS_GET_INFO => {
                if let Some(tables) = crisis {
                    let _ = dtnext_rules::v1_get_info(state, tables, record.ts);
                }
            }
            OP_CRISIS_BATTLE_START => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(tables) = crisis else {
                    return;
                };
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let rune: Vec<String> = payload
                    .get("rune")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let used_assist = payload
                    .get("usedAssist")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let _ = dtnext_rules::v1_battle_start(
                    state,
                    tables,
                    record.ts,
                    stage_id,
                    &rune,
                    used_assist,
                );
            }
            OP_CRISIS_BATTLE_FINISH => {
                if let Some(tables) = crisis {
                    let season_id = tables.v1_season_id();
                    let before = crisis_assist_count(state, "CrisisUseAssist", &season_id);
                    let _ = dtnext_rules::v1_battle_finish(state, tables, record.ts);
                    if let Err(err) = settle_crisis_assist_event(
                        state,
                        package.map(|p| p.as_ref()),
                        record.ts,
                        "CrisisUseAssist",
                        &season_id,
                        before,
                    ) {
                        tracing::warn!(error = %err, "replay crisis assist medals failed");
                    }
                }
            }
            OP_CRISIS_CHALLENGE_REWARD_TASK
            | OP_CRISIS_CHALLENGE_REWARD_POINT
            | OP_CRISIS_CHALLENGE_REWARD_ALL => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(tables) = crisis else {
                    return;
                };
                let season_id = payload
                    .get("seasonId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let task_id = payload
                    .get("taskId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let point_id = payload
                    .get("pointId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let result = match record.op {
                    OP_CRISIS_CHALLENGE_REWARD_ALL => {
                        dtnext_rules::v1_challenge_reward_all(state, tables, record.ts, season_id)
                    }
                    OP_CRISIS_CHALLENGE_REWARD_POINT => dtnext_rules::v1_challenge_reward_point(
                        state, tables, record.ts, season_id, point_id,
                    ),
                    _ => dtnext_rules::v1_challenge_reward_task(
                        state, tables, record.ts, season_id, task_id,
                    ),
                };
                if let Err(err) = result {
                    tracing::warn!(error = %err, "replay crisis challenge reward failed");
                }
            }
            OP_CRISIS_BUY_GOODS | OP_CRISIS_V2_BUY_GOOD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let good_id = payload
                    .get("goodId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let count = payload
                    .get("count")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let result = if record.op == OP_CRISIS_BUY_GOODS {
                    dtnext_rules::v1_buy_goods(state, good_id, count)
                } else {
                    dtnext_rules::v2_buy_good(state, good_id, count)
                };
                if let Err(err) = result {
                    tracing::warn!(error = %err, "replay crisis buy failed");
                }
            }
            OP_CRISIS_UNLOCK_MAP_RANK => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let map_id = payload
                    .get("mapId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::v1_unlock_map_rank(state, map_id) {
                    tracing::warn!(error = %err, "replay crisis unlockMapRank failed");
                }
            }
            OP_CRISIS_UNLOCK_RUNE => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(tables) = crisis else {
                    return;
                };
                let season_id = payload
                    .get("seasonId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let rune_id = payload
                    .get("runeId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::v1_unlock_rune(state, tables, season_id, rune_id) {
                    tracing::warn!(error = %err, "replay crisis unlockRune failed");
                }
            }
            OP_CRISIS_V2_GET_INFO => {
                if let Some(tables) = crisis {
                    let _ = dtnext_rules::v2_get_info(state, tables, record.ts);
                }
            }
            OP_CRISIS_V2_BATTLE_START => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(tables) = crisis else {
                    return;
                };
                let map_id = payload
                    .get("mapId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let rune_slots: Vec<String> = payload
                    .get("runeSlots")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let used_assist = payload
                    .get("usedAssist")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                if let Err(err) = dtnext_rules::v2_battle_start(
                    state,
                    tables,
                    record.ts,
                    map_id,
                    &rune_slots,
                    used_assist,
                ) {
                    tracing::warn!(error = %err, "replay crisisV2 battleStart failed");
                }
            }
            OP_CRISIS_V2_BATTLE_FINISH => {
                if let Some(tables) = crisis {
                    let season_id = tables.v2_season_id();
                    let before = crisis_assist_count(state, "CrisisV2UseAssist", &season_id);
                    // 新 WAL payload 带 cleared（live 的战报判定）；旧记录缺该字段 → None →
                    // 规则层按旧行为计分（兼容，见 crisis.rs v2_battle_finish_replay）。
                    let cleared = record_payload(record).and_then(|payload| {
                        payload.get("cleared").and_then(serde_json::Value::as_bool)
                    });
                    if let Err(err) =
                        dtnext_rules::v2_battle_finish_replay(state, tables, record.ts, cleared)
                    {
                        tracing::warn!(error = %err, "replay crisisV2 battleFinish failed");
                    }
                    if let Err(err) = settle_crisis_assist_event(
                        state,
                        package.map(|p| p.as_ref()),
                        record.ts,
                        "CrisisV2UseAssist",
                        &season_id,
                        before,
                    ) {
                        tracing::warn!(error = %err, "replay crisisV2 assist medals failed");
                    }
                }
            }
            OP_CRISIS_V2_CONFIRM_MISSIONS => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(tables) = crisis else {
                    return;
                };
                let map_id = payload.get("mapId").and_then(serde_json::Value::as_str);
                let missions = payload
                    .get("missions")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                if let Err(err) = dtnext_rules::crisis::v2_confirm_missions_legacy(
                    state,
                    package.map(|value| &**value),
                    tables,
                    record.ts,
                    map_id,
                    &missions,
                ) {
                    tracing::warn!(error = %err, "replay crisisV2 confirmMissions failed");
                }
            }
            OP_CRISIS_GET_GOOD_LIST
            | OP_CRISIS_GET_ALL_ITEMS
            | OP_CRISIS_V2_GET_SNAPSHOT
            | OP_CRISIS_V2_GET_GOOD_LIST => {}
            OP_RECAL_RUNE_BATTLE_START => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let season_id = payload
                    .get("seasonId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let runes: Vec<String> = payload
                    .get("runes")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::recal_rune_battle_start_replay(
                    state, record.ts, season_id, stage_id, &runes,
                ) {
                    tracing::warn!(error = %err, "replay recalRune battleStart failed");
                }
            }
            OP_RECAL_RUNE_BATTLE_FINISH => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let season_id = payload
                    .get("seasonId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let state_value = payload
                    .get("state")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let score = payload
                    .get("score")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let hp = payload
                    .get("hp")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let runes: Vec<String> = payload
                    .get("runes")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::recal_rune_battle_finish_replay(
                    state,
                    record.ts,
                    season_id,
                    stage_id,
                    state_value == 1,
                    score,
                    &runes,
                    hp,
                ) {
                    tracing::warn!(error = %err, "replay recalRune battleFinish failed");
                }
            }
            OP_RECAL_RUNE_SEASON_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let season_id = payload
                    .get("seasonId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let senior = payload
                    .get("senior")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let items: Vec<dtnext_rules::RewardBundle> = payload
                    .get("items")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|entry| {
                                let id = entry.get("id").and_then(serde_json::Value::as_str)?;
                                let count = entry
                                    .get("count")
                                    .and_then(serde_json::Value::as_i64)
                                    .unwrap_or(0);
                                let ty = entry
                                    .get("type")
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or("ITEM");
                                Some(dtnext_rules::RewardBundle::new(id, count, ty))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::recal_rune_gain_season_reward_replay(
                    state, record.ts, season_id, senior, &items,
                ) {
                    tracing::warn!(error = %err, "replay recalRune gainSeasonReward failed");
                }
            }
            OP_TEMPLATE_SHOP_GET => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let shop_id = payload
                    .get("shopId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let coin = payload
                    .get("coin")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                if let Err(err) =
                    dtnext_rules::TemplateShopTables::get_good_list_replay(state, shop_id, coin)
                {
                    tracing::warn!(error = %err, "replay templateShop top-up failed");
                }
            }
            OP_TEMPLATE_SHOP_BUY => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let shop_id = payload
                    .get("shopId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let good_id = payload
                    .get("goodId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let count = payload
                    .get("count")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let price = payload
                    .get("price")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let progress: Option<(String, i64, i64)> = payload
                    .get("progress")
                    .and_then(serde_json::Value::as_array)
                    .and_then(|list| {
                        let id = list.first()?.as_str()?.to_string();
                        let order = list.get(1)?.as_i64()?;
                        let extra = list.get(2)?.as_i64()?;
                        Some((id, order, extra))
                    });
                let items: Vec<dtnext_rules::RewardBundle> = payload
                    .get("items")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|entry| {
                                let id = entry.get("id").and_then(serde_json::Value::as_str)?;
                                let count = entry
                                    .get("count")
                                    .and_then(serde_json::Value::as_i64)
                                    .unwrap_or(0);
                                let ty = entry
                                    .get("type")
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or("MATERIAL");
                                Some(dtnext_rules::RewardBundle::new(id, count, ty))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let progress_ref = progress
                    .as_ref()
                    .map(|(id, order, extra)| (id.as_str(), *order, *extra));
                if let Err(err) = dtnext_rules::TemplateShopTables::buy_good_replay(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    shop_id,
                    good_id,
                    count,
                    price,
                    progress_ref,
                    &items,
                ) {
                    tracing::warn!(error = %err, "replay templateShop buyGood failed");
                }
            }
            OP_PAY_CONFIRM => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let order_id = payload
                    .get("orderId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let good_id = payload
                    .get("goodId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let store_id = payload
                    .get("storeId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let amount = payload
                    .get("amount")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let product_name = payload
                    .get("productName")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let Some(shop) = shop else {
                    return;
                };
                let mut orders = match db.aux_get(PAY_ORDERS_KEY) {
                    Ok(Some(bytes)) => {
                        match serde_json::from_slice::<Vec<dtnext_rules::PayOrder>>(&bytes) {
                            Ok(orders) => orders,
                            Err(err) => {
                                tracing::warn!(error = %err, "replay pay orders decode failed");
                                return;
                            }
                        }
                    }
                    Ok(None) => Vec::new(),
                    Err(err) => {
                        tracing::warn!(error = %err, "replay pay orders load failed");
                        return;
                    }
                };
                match dtnext_rules::pay_replay_confirm(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    shop,
                    &mut orders,
                    order_id,
                    good_id,
                    store_id,
                    amount,
                    product_name,
                ) {
                    Ok(outcome) => {
                        if outcome.result == 0 {
                            match serde_json::to_vec(&orders) {
                                Ok(bytes) => {
                                    if let Err(err) = db.aux_set_durable(PAY_ORDERS_KEY, &bytes) {
                                        tracing::warn!(error = %err, "replay pay orders save failed");
                                    }
                                }
                                Err(err) => {
                                    tracing::warn!(error = %err, "replay pay orders encode failed");
                                }
                            }
                        } else {
                            tracing::warn!(
                                seq = record.seq,
                                order_id,
                                good_id,
                                "replay pay confirm delivery rejected"
                            );
                        }
                    }
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        order_id,
                        error = %err,
                        "replay pay confirm failed"
                    ),
                }
            }
            OP_TRAINING_GROUND_BATTLE_START => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let battle_id = payload
                    .get("battleId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::training_ground_battle_start_replay(
                    state,
                    record.ts,
                    stage_id,
                    battle_id,
                    payload.get("loginTime").and_then(serde_json::Value::as_i64),
                ) {
                    tracing::warn!(error = %err, "replay trainingGround battleStart failed");
                }
            }
            OP_TRAINING_GROUND_BATTLE_FINISH => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let first = payload
                    .get("first")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let items: Vec<dtnext_rules::RewardBundle> = payload
                    .get("items")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|item| {
                                Some(dtnext_rules::RewardBundle::new(
                                    item.get("id")?.as_str()?,
                                    item.get("count")?.as_i64()?,
                                    item.get("type")?.as_str()?,
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::training_ground_battle_finish_replay(
                    state, record.ts, stage_id, first, &items,
                ) {
                    tracing::warn!(error = %err, "replay trainingGround battleFinish failed");
                }
            }
            OP_CAMPAIGN_V2_BATTLE_START
            | OP_QUEST_BATTLE_START
            | OP_FOOTBALL_BATTLE_START
            | OP_RUNE_BATTLE_START
            | OP_CHAR_BUILD_ADDON_START => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let battle_id = payload
                    .get("battleId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let is_practice = payload
                    .get("isPractice")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let ap_charged = payload
                    .get("apCharged")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let ap_fail_return = payload
                    .get("apFailReturn")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let practice_cost = payload
                    .get("practiceCost")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let login_time = payload
                    .get("loginTime")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let squad = payload
                    .get("squad")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let assist_friend = payload
                    .get("assistFriend")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string);
                let is_replay = payload
                    .get("isReplay")
                    .map(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
                    .unwrap_or(false);
                let package = package.map(|value| &**value);
                if payload
                    .get("campaignKind")
                    .and_then(serde_json::Value::as_i64)
                    .is_some()
                {
                    if let Some(package) = package {
                        if let Err(err) = dtnext_rules::campaign::refresh(state, package, record.ts)
                        {
                            tracing::warn!(error = %err, "replay campaign refresh failed");
                        }
                    }
                }
                if let Err(err) = dtnext_rules::standard_battle_start_replay(
                    state,
                    package,
                    record.ts,
                    stage_id,
                    battle_id,
                    is_practice,
                    ap_charged,
                    ap_fail_return,
                    practice_cost,
                    login_time,
                    &squad,
                    assist_friend.as_deref(),
                    is_replay,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay campaignV2 battleStart failed; skipping"
                    );
                } else if let Some(provider) = payload
                    .get("providerUid")
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.is_empty())
                {
                    if let Err(err) = dtnext_rules::ext::ext_set(
                        state,
                        &["battle", "pendingBattle", "providerUid"],
                        serde_json::json!(provider),
                    ) {
                        tracing::warn!(error = %err, "replay assist provider failed");
                    }
                    if let Some(is_friend) = payload
                        .get("providerIsFriend")
                        .and_then(serde_json::Value::as_bool)
                    {
                        if let Err(err) = dtnext_rules::ext::ext_set(
                            state,
                            &["battle", "pendingBattle", "providerIsFriend"],
                            serde_json::json!(is_friend),
                        ) {
                            tracing::warn!(error = %err, "replay assist provider relation failed");
                        }
                    }
                }
                if let Some(tags) = payload.get("sixStarTags").filter(|value| value.is_array()) {
                    if let Err(err) = dtnext_rules::ext::ext_set(
                        state,
                        &["battle", "pendingBattle", "sixStarTags"],
                        tags.clone(),
                    ) {
                        tracing::warn!(error = %err, "replay six star tags failed");
                    }
                }
                if record.op == OP_QUEST_BATTLE_START {
                    if let Err(err) = dtnext_rules::ext::ext_set(
                        state,
                        &["battle", "pendingBattle", "entry"],
                        serde_json::json!("quest"),
                    ) {
                        tracing::warn!(error = %err, "replay quest entry failed");
                    }
                }
                if let Some(kind) = payload
                    .get("campaignKind")
                    .and_then(serde_json::Value::as_i64)
                {
                    if let Err(err) = dtnext_rules::ext::ext_set(
                        state,
                        &["battle", "pendingBattle", "campaignKind"],
                        serde_json::json!(kind),
                    ) {
                        tracing::warn!(error = %err, "replay campaign kind failed");
                    }
                }
            }
            OP_CAMPAIGN_V2_BATTLE_FINISH
            | OP_QUEST_BATTLE_FINISH
            | OP_RUNE_BATTLE_FINISH
            | OP_CHAR_BUILD_ADDON_FINISH => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let complete_state = payload
                    .get("completeState")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let is_practice = payload
                    .get("isPractice")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let campaign = payload
                    .get("campaign")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let ap_fail_return = payload
                    .get("apFailReturn")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let exp_gain = payload
                    .get("expGain")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let gold_gain = payload
                    .get("goldGain")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let first_clear = payload
                    .get("firstClear")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let state_after = payload
                    .get("stateAfter")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let complete_times_delta = payload
                    .get("completeTimesDelta")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let no_cost_cnt = payload.get("noCostCnt").and_then(serde_json::Value::as_i64);
                let favor_gain = payload
                    .get("favorGain")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let kills = payload
                    .get("kills")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let squad = payload
                    .get("squad")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let enemies: Vec<String> = payload
                    .get("enemies")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let write_dex = payload
                    .get("writeDex")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let first_rewards = payload_reward_list(payload.get("firstRewards"));
                let drop_rewards = payload_reward_list(payload.get("dropRewards"));
                let unusual_rewards = payload_reward_list(payload.get("unusualRewards"));
                let additional_rewards = payload_reward_list(payload.get("additionalRewards"));
                let furniture_rewards = payload_reward_list(payload.get("furnitureRewards"));
                let addon = payload.get("addon").and_then(|value| {
                    let char_id = value.get("charId").and_then(serde_json::Value::as_str)?;
                    let stage_id = value.get("stageId").and_then(serde_json::Value::as_str)?;
                    let entry = value
                        .get("value")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    Some(dtnext_rules::ParadoxAddon {
                        char_id: char_id.to_string(),
                        stage_id: stage_id.to_string(),
                        value: entry,
                    })
                });
                let package = package.map(|value| &**value);
                if let Err(err) = dtnext_rules::standard_battle_finish_replay(
                    state,
                    package,
                    record.ts,
                    &dtnext_rules::StandardBattleFinishReplay {
                        stage_id,
                        complete_state,
                        is_practice,
                        campaign,
                        campaign_kind: payload
                            .get("campaignKind")
                            .and_then(serde_json::Value::as_i64),
                        ap_fail_return,
                        exp_gain,
                        gold_gain,
                        first_clear,
                        state_after,
                        complete_times_delta,
                        no_cost_cnt,
                        first_rewards: &first_rewards,
                        drop_rewards: &drop_rewards,
                        unusual_rewards: &unusual_rewards,
                        additional_rewards: &additional_rewards,
                        furniture_rewards: &furniture_rewards,
                        favor_gain,
                        squad: &squad,
                        kills,
                        enemies: &enemies,
                        write_dex,
                        assist_friend: payload
                            .get("assistFriend")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false),
                        is_replay: payload
                            .get("isReplay")
                            .map(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
                            .unwrap_or(false),
                        auto_replay_cancelled: payload
                            .get("autoReplayCancelled")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false),
                        addon: addon.as_ref(),
                    },
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay campaignV2 battleFinish failed; skipping"
                    );
                } else if let Some(patch) = payload
                    .get("socialPatch")
                    .and_then(serde_json::Value::as_object)
                {
                    // 新 finish 的社交事实与战斗同一条 WAL；旧记录缺字段时完全沿用旧语义。
                    let paths: [(&str, &[&str]); 3] = [
                        ("credit", &["dnExt", "socialCredit"]),
                        ("outbox", &["dnExt", "socialOutbox"]),
                        ("yesterdayReward", &["social", "yesterdayReward"]),
                    ];
                    let mut prepared = state.fork();
                    for (key, path) in paths {
                        if let Some(value) = patch.get(key) {
                            if let Err(error) = prepared.set_value(path, value.clone()) {
                                tracing::error!(seq = record.seq, %error, "replay battle social patch failed");
                                return;
                            }
                        }
                    }
                    *state = prepared;
                }
            }
            OP_MEDAL_BATTLE_ACHIEVE => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let medal_ids: Vec<String> = payload
                    .get("medalIds")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let counters: Vec<(String, i64)> = payload
                    .get("counters")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|row| {
                                let row = row.as_array()?;
                                let key = row.first()?.as_str()?.to_string();
                                let delta = row.get(1)?.as_i64()?;
                                Some((key, delta))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let vals: Vec<(String, i64, i64)> = payload
                    .get("vals")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|row| {
                                let row = row.as_array()?;
                                Some((
                                    row.first()?.as_str()?.to_string(),
                                    row.get(1)?.as_i64()?,
                                    row.get(2)?.as_i64()?,
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(pkg) = package.map(|value| &**value) {
                    dtnext_rules::medal_progress::prepare_battle_medal_replay(state, pkg);
                }
                dtnext_rules::apply_battle_counters(state, &counters);
                // 先补 fts 再补 val：累计型的 val 一旦先落地（progress>=target），entry_done
                // 就会把勋章判成已达成的达成态，导致 fts 不再被补写。
                match dtnext_rules::apply_battle_medals(state, &medal_ids, record.ts) {
                    Ok(applied) if !applied.is_empty() => {
                        // 同 syncData 重放：补状态但不推，推送时机只在 live 结算/同步响应里。
                        tracing::info!(
                            seq = record.seq,
                            uid = %record.uid,
                            count = applied.len(),
                            "replay battle medals backfilled (no push)"
                        );
                    }
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay battle medals failed; skipping"
                    ),
                }
                if let Err(err) = dtnext_rules::apply_battle_medal_vals(state, &vals) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay battle medal vals failed; skipping"
                    );
                }
            }
            OP_EQUIP_MISSION_PROGRESS => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let advances: Vec<dtnext_rules::EquipMissionAdvance> = payload
                    .get("missions")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|row| {
                                let row = row.as_array()?;
                                Some(dtnext_rules::EquipMissionAdvance {
                                    mission_id: row.first()?.as_str()?.to_string(),
                                    value: row.get(1)?.as_i64()?,
                                    target: row.get(2)?.as_i64()?,
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::apply_equip_mission_progress(state, &advances) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay equip mission progress failed; skipping"
                    );
                }
            }
            OP_QUEST_SAVE_REPLAY => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let replay = payload
                    .get("battleReplay")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) =
                    dtnext_rules::quest_save_battle_replay_replay(state, stage_id, replay)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay quest saveBattleReplay failed; skipping"
                    );
                }
            }
            OP_VEC_BREAK_CHANGE_BUFF => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let activity_id = payload
                    .get("activityId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let buff_list: Vec<String> = payload
                    .get("buffList")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if let Err(err) =
                    dtnext_rules::vec_break_change_buff_replay(state, &activity_id, &buff_list)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak changeBuffList failed");
                }
            }
            OP_VEC_BREAK_SET_DEFEND => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let activity_id = payload
                    .get("activityId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let squad_slots = payload
                    .get("squadSlots")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                if let Err(err) = dtnext_rules::vec_break_set_defend_replay(
                    state,
                    activity_id,
                    stage_id,
                    &squad_slots,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak setDefend failed");
                }
            }
            OP_VEC_BREAK_DEFEND_START | OP_VEC_BREAK_OFFENSE_START => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let battle_id = payload
                    .get("battleId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let is_practice = payload
                    .get("isPractice")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let ap_charged = payload
                    .get("apCharged")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let ap_fail_return = payload
                    .get("apFailReturn")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let practice_cost = payload
                    .get("practiceCost")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let login_time = payload
                    .get("loginTime")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let squad = payload
                    .get("squad")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let activity_id = payload
                    .get("activityId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let assist_friend = payload
                    .get("assistFriend")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string);
                let is_replay = payload
                    .get("isReplay")
                    .map(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
                    .unwrap_or(false);
                // 进攻开战把勋章快照写进 payload；旧 WAL（字段缺失）重放时跳过勋章记录。
                let buff_snapshot: Option<Vec<String>> = if record.op == OP_VEC_BREAK_OFFENSE_START
                {
                    payload
                        .get("buffSnapshot")
                        .and_then(serde_json::Value::as_array)
                        .map(|list| {
                            list.iter()
                                .filter_map(serde_json::Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                } else {
                    None
                };
                let package = package.map(|value| &**value);
                if let Err(err) = dtnext_rules::standard_battle_start_replay(
                    state,
                    package,
                    record.ts,
                    stage_id,
                    battle_id,
                    is_practice,
                    ap_charged,
                    ap_fail_return,
                    practice_cost,
                    login_time,
                    &squad,
                    assist_friend.as_deref(),
                    is_replay,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak battleStart failed; skipping");
                    return;
                }
                let kind = if record.op == OP_VEC_BREAK_DEFEND_START {
                    "defend"
                } else {
                    "offense"
                };
                let marker_squad = if kind == "defend" { Some(&squad) } else { None };
                if let Err(err) = dtnext_rules::vec_break_start_marker_replay(
                    state,
                    activity_id,
                    kind,
                    stage_id,
                    marker_squad,
                    buff_snapshot.as_deref(),
                    record.ts,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak marker failed");
                }
            }
            OP_VEC_BREAK_DEFEND_FINISH => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let activity_id = payload
                    .get("activityId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let first_clear = payload
                    .get("firstClear")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let defend_squad = payload
                    .get("defendSquad")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let gain = payload
                    .get("gain")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let time_limited = payload
                    .get("timeLimited")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let ms_after = payload
                    .get("msAfter")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                if let Err(err) = dtnext_rules::vec_break_defend_finish_replay(
                    state,
                    activity_id,
                    stage_id,
                    first_clear,
                    &defend_squad,
                    gain,
                    time_limited,
                    ms_after,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak defendBattleFinish failed");
                }
            }
            OP_VEC_BREAK_OFFENSE_FINISH => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let applied = payload
                    .get("applied")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                if applied {
                    let stage_id = payload
                        .get("stageId")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    let complete_state = payload
                        .get("completeState")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0);
                    let is_practice = payload
                        .get("isPractice")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    let campaign = payload
                        .get("campaign")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    let ap_fail_return = payload
                        .get("apFailReturn")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0);
                    let exp_gain = payload
                        .get("expGain")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0);
                    let gold_gain = payload
                        .get("goldGain")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0);
                    let first_clear = payload
                        .get("firstClear")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    let state_after = payload
                        .get("stateAfter")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0);
                    let complete_times_delta = payload
                        .get("completeTimesDelta")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0);
                    let no_cost_cnt = payload.get("noCostCnt").and_then(serde_json::Value::as_i64);
                    let first_rewards = payload_reward_list(payload.get("firstRewards"));
                    let drop_rewards = payload_reward_list(payload.get("dropRewards"));
                    let unusual_rewards = payload_reward_list(payload.get("unusualRewards"));
                    let additional_rewards = payload_reward_list(payload.get("additionalRewards"));
                    let furniture_rewards = payload_reward_list(payload.get("furnitureRewards"));
                    let favor_gain = payload
                        .get("favorGain")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0);
                    let squad = payload
                        .get("squad")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    let kills = payload
                        .get("kills")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0);
                    let enemies: Vec<String> = payload
                        .get("enemies")
                        .and_then(serde_json::Value::as_array)
                        .map(|list| {
                            list.iter()
                                .filter_map(serde_json::Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    let write_dex = payload
                        .get("writeDex")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    let replay = dtnext_rules::StandardBattleFinishReplay {
                        stage_id,
                        complete_state,
                        is_practice,
                        campaign,
                        campaign_kind: payload
                            .get("campaignKind")
                            .and_then(serde_json::Value::as_i64),
                        ap_fail_return,
                        exp_gain,
                        gold_gain,
                        first_clear,
                        state_after,
                        complete_times_delta,
                        no_cost_cnt,
                        first_rewards: &first_rewards,
                        drop_rewards: &drop_rewards,
                        unusual_rewards: &unusual_rewards,
                        additional_rewards: &additional_rewards,
                        furniture_rewards: &furniture_rewards,
                        favor_gain,
                        squad: &squad,
                        kills,
                        enemies: &enemies,
                        write_dex,
                        assist_friend: payload
                            .get("assistFriend")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false),
                        is_replay: payload
                            .get("isReplay")
                            .map(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
                            .unwrap_or(false),
                        auto_replay_cancelled: payload
                            .get("autoReplayCancelled")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false),
                        addon: None,
                    };
                    if let Err(err) = dtnext_rules::standard_battle_finish_replay(
                        state,
                        package.map(|value| &**value),
                        record.ts,
                        &replay,
                    ) {
                        tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak battleFinish failed; skipping");
                        return;
                    }
                }
                let activity_id = payload
                    .get("activityId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let first_clear = payload
                    .get("firstClear")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                // 首通勋章快照（旧 WAL 无该字段 = 不回填，宁可少判定也不写错快照）。
                let buff_snapshot: Option<Vec<String>> = payload
                    .get("buffSnapshot")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    });
                let gain = payload
                    .get("vecBreakGain")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let ms_after = payload
                    .get("vecBreakMsAfter")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let best_show_ts = payload
                    .get("bestShowTs")
                    .and_then(serde_json::Value::as_i64);
                if let Err(err) = dtnext_rules::vec_break_offense_milestone_replay(
                    state,
                    activity_id,
                    stage_id,
                    first_clear,
                    buff_snapshot.as_deref(),
                    gain,
                    ms_after,
                    best_show_ts,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak milestone failed");
                }
            }
            OP_USE_ITEM => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay useItem payload is not json; skipping"
                        );
                        return;
                    }
                };
                let item_id = payload
                    .get("itemId")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string();
                let inst_id = payload
                    .get("instId")
                    .and_then(|value| value.as_str())
                    .map(str::to_string);
                let count = payload
                    .get("count")
                    .and_then(|value| value.as_i64())
                    .unwrap_or(0);
                let Some(package) = package else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay useItem skipped: content package not loaded"
                    );
                    return;
                };
                let request = dtnext_rules::item::legacy::UseItemRequest {
                    item_id,
                    inst_id,
                    count,
                };
                match dtnext_rules::item::legacy::use_item(package, state, record.ts, &request) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay useItem failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_BUILDING_SYNC => {
                // tick 只依赖 (状态, ts)，重放幂等；副手报告的信赖日变化与实时路径同序取快照。
                let favor_before = assist_report_favor_snapshot(state);
                if let Err(err) = building::tick(
                    state,
                    formulas,
                    constants,
                    trading,
                    clue,
                    package.map(|value| &**value),
                    record.ts,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay building/sync tick failed; skipping"
                    );
                }
                let favor_after = assist_report_favor_snapshot(state);
                assist_report_record_favor(state, record.ts, &favor_before, &favor_after);
            }
            OP_SETTLE_MANUFACTURE => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay settleManufacture payload is not json; skipping"
                        );
                        return;
                    }
                };
                let room_slot_ids: Vec<String> = payload
                    .get("roomSlotIdList")
                    .and_then(|value| value.as_array())
                    .map(|list| {
                        list.iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let supplement = payload
                    .get("supplement")
                    .and_then(|value| value.as_i64())
                    .unwrap_or(0);
                let input_capacity = package
                    .as_deref()
                    .map(|pkg| dtnext_rules::manufact_input_capacity(pkg.as_ref()))
                    .unwrap_or(dtnext_rules::MANUFACT_INPUT_CAPACITY);
                match dtnext_rules::settle_manufacture(
                    state,
                    formulas,
                    &room_slot_ids,
                    supplement,
                    input_capacity,
                    record.ts,
                ) {
                    Ok(outcome) => {
                        if let Some(pkg) = package.map(|value| &**value) {
                            if let Err(err) = dtnext_rules::mission_on_manufacture_settle(
                                state,
                                pkg,
                                &outcome.gained,
                                outcome.produced_total,
                            ) {
                                tracing::warn!(
                                    seq = record.seq,
                                    uid = %record.uid,
                                    error = %err,
                                    "replay mission manufacture progress failed"
                                );
                            }
                            if outcome.produced_total > 0 {
                                if let Err(err) =
                                    dtnext_rules::medal_progress::settle_event_counter_medals(
                                        state,
                                        pkg,
                                        record.ts,
                                        "BuildingManufactureProductTimes",
                                    )
                                {
                                    tracing::warn!(error = %err, "replay manufacture medals failed");
                                }
                            }
                        }
                        // 副手报告日聚合：重放与实时路径同函数同 ts，桶取值幂等不双计。
                        for (item_id, count, seconds) in &outcome.assist {
                            assist_report_add_manufacture(
                                state, record.ts, item_id, *count, *seconds,
                            );
                        }
                    }
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay settleManufacture failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_WORKSHOP_SYNTHESIS => {
                let Some(package) = package else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay workshopSynthesis without a content package; skipping"
                    );
                    return;
                };
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay workshopSynthesis payload is not json; skipping"
                        );
                        return;
                    }
                };
                let formula_id = payload
                    .get("formulaId")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                let times = payload
                    .get("times")
                    .and_then(|value| value.as_i64())
                    .unwrap_or(0);
                // 随机结果必须与实时执行逐字一致：种子只由 (uid, seq, ts, formulaId, times) 决定。
                let seed = dtnext_rules::synthesis_seed(
                    &record.uid,
                    record.seq,
                    record.ts,
                    formula_id,
                    times,
                );
                let mut rng = dtnext_rules::SeededRng::new(seed);
                if let Err(err) = replay_workshop_synthesis(
                    state,
                    workshop_formulas,
                    workshop_bonus,
                    item_catalog,
                    char_names,
                    package.as_ref(),
                    record.ts,
                    formula_id,
                    times,
                    &mut rng,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay workshopSynthesis failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_ASSIGN_CHAR => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay assignChar payload is not json; skipping"
                        );
                        return;
                    }
                };
                let room_slot_id = payload
                    .get("roomSlotId")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string();
                if room_slot_id.is_empty() {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay assignChar skipped: missing roomSlotId"
                    );
                    return;
                }
                let char_inst_ids: Vec<i64> = payload
                    .get("charInstIdList")
                    .and_then(|value| value.as_array())
                    .map(|list| list.iter().filter_map(|item| item.as_i64()).collect())
                    .unwrap_or_default();
                match dtnext_rules::assign_char(
                    state,
                    package.map(|pkg| pkg.as_ref()),
                    record.ts,
                    &room_slot_id,
                    &char_inst_ids,
                ) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay assignChar failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_BATCH_CHANGE_WORK_CHAR => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay batchChangeWorkChar payload is not json; skipping"
                        );
                        return;
                    }
                };
                let room_slot_id = payload
                    .get("roomSlotId")
                    .and_then(|value| value.as_str())
                    .map(str::to_string);
                let char_inst_ids = payload
                    .get("charInstIdList")
                    .and_then(|value| value.as_array())
                    .map(|list| {
                        list.iter()
                            .filter_map(|item| item.as_i64())
                            .collect::<Vec<i64>>()
                    });
                match dtnext_rules::batch_change_work_char(
                    state,
                    package.map(|pkg| pkg.as_ref()),
                    record.ts,
                    room_slot_id.as_deref(),
                    char_inst_ids.as_deref(),
                ) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay batchChangeWorkChar failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_BATCH_REST_CHAR => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay batchRestChar payload is not json; skipping"
                        );
                        return;
                    }
                };
                let char_inst_ids = payload
                    .get("charInstIdList")
                    .and_then(|value| value.as_array())
                    .map(|list| {
                        list.iter()
                            .filter_map(|item| item.as_i64())
                            .collect::<Vec<i64>>()
                    });
                match dtnext_rules::batch_rest_char(
                    state,
                    package.map(|pkg| pkg.as_ref()),
                    record.ts,
                    char_inst_ids.as_deref(),
                ) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay batchRestChar failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_USE_ONE_PRESET_QUEUE => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay useOnePresetQueue payload is not json; skipping"
                        );
                        return;
                    }
                };
                let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay useOnePresetQueue has no slotId; skipping"
                    );
                    return;
                };
                // 旧 WAL 缺 index 时保留历史自动推荐行为。
                match dtnext_rules::room::use_one_preset_queue_at(
                    state,
                    package.map(|pkg| pkg.as_ref()),
                    record.ts,
                    slot_id,
                    payload.get("index").and_then(serde_json::Value::as_i64),
                ) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay useOnePresetQueue failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_ADD_PRESET_QUEUE => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay addPresetQueue payload is not json; skipping"
                        );
                        return;
                    }
                };
                let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay addPresetQueue has no slotId; skipping"
                    );
                    return;
                };
                let list: Option<Vec<i64>> = payload
                    .get("charInstIdList")
                    .and_then(|value| value.as_array())
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(serde_json::Value::as_i64)
                            .collect()
                    });
                match dtnext_rules::add_preset_queue(state, slot_id, list.as_deref()) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay addPresetQueue failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_DELETE_PRESET_QUEUE => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay deletePresetQueue payload is not json; skipping"
                        );
                        return;
                    }
                };
                let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay deletePresetQueue has no slotId; skipping"
                    );
                    return;
                };
                let index = payload.get("index").and_then(serde_json::Value::as_i64);
                match dtnext_rules::delete_preset_queue(state, slot_id, index) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay deletePresetQueue failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_CHANGE_BGM => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay changeBGM payload is not json; skipping"
                        );
                        return;
                    }
                };
                let Some(music_id) = payload.get("musicId").and_then(|value| value.as_str()) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay changeBGM has no musicId; skipping"
                    );
                    return;
                };
                match dtnext_rules::change_bgm(state, package.map(|pkg| pkg.as_ref()), music_id) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay changeBGM failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_SET_BUILDING_ASSIST => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay setBuildingAssist payload is not json; skipping"
                        );
                        return;
                    }
                };
                let Some(slot_type) = payload.get("type").and_then(serde_json::Value::as_i64)
                else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay setBuildingAssist has no type; skipping"
                    );
                    return;
                };
                let Some(char_inst_id) = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay setBuildingAssist has no charInstId; skipping"
                    );
                    return;
                };
                match dtnext_rules::set_building_assist(
                    state,
                    package.map(|value| &**value),
                    slot_type,
                    char_inst_id,
                ) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay setBuildingAssist failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_BUY_LABOR => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay buyLabor payload is not json; skipping"
                        );
                        return;
                    }
                };
                let buy_count = payload.get("buyCount").and_then(serde_json::Value::as_i64);
                let cost_ap = payload.get("costAp").and_then(serde_json::Value::as_i64);
                match dtnext_rules::buy_labor(
                    state,
                    package.map(|value| &**value),
                    buy_count,
                    cost_ap,
                ) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay buyLabor failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_SET_PRIVATE_DORM_OWNER => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay setPrivateDormOwner payload is not json; skipping"
                        );
                        return;
                    }
                };
                let slot_id = payload
                    .get("slotId")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64);
                if slot_id.is_empty() {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay setPrivateDormOwner skipped: missing slotId"
                    );
                    return;
                }
                let result =
                    if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) {
                        dtnext_rules::set_private_dorm_owner(state, slot_id, char_inst_id)
                    } else {
                        dtnext_rules::housing::set_private_dorm_owner_legacy(
                            state,
                            slot_id,
                            char_inst_id,
                        )
                    };
                match result {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay setPrivateDormOwner failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_CLEAN_ROOM_SLOT => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay cleanRoomSlot payload is not json; skipping"
                        );
                        return;
                    }
                };
                let room_slot_id = payload
                    .get("roomSlotId")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                if room_slot_id.is_empty() {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay cleanRoomSlot skipped: missing roomSlotId"
                    );
                    return;
                }
                match dtnext_rules::clean_room_slot(
                    state,
                    package.map(|pkg| pkg.as_ref()),
                    record.ts,
                    room_slot_id,
                ) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay cleanRoomSlot failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_SETTLE_SALE => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay settleSale payload is not json; skipping"
                        );
                        return;
                    }
                };
                let legacy = payload.get("version").and_then(serde_json::Value::as_i64) != Some(2);
                let settle = if legacy {
                    dtnext_rules::trading::settle_sale_legacy
                } else {
                    dtnext_rules::trading::settle_sale
                };
                let mission_snapshot = if legacy {
                    dtnext_rules::trading::delivery_mission_items_legacy
                } else {
                    delivery_mission_items
                };
                let room_slot_ids: Vec<String> = payload
                    .get("roomSlotIdList")
                    .and_then(|value| value.as_array())
                    .map(|list| {
                        list.iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                // 与实时路径同序：先在记录时刻推进订单时间模型，再结算。
                if let Err(err) = dtnext_rules::accrue_trading_with_package(
                    state,
                    trading,
                    package.map(|value| &**value),
                    record.ts,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay settleSale accrue failed"
                    );
                }
                let mission_items = mission_snapshot(state, &room_slot_ids, DeliverySelection::All);
                match settle(state, trading, &room_slot_ids, record.ts) {
                    Ok(outcome) => {
                        if !legacy && outcome.settled_orders > 0 {
                            if let Err(err) = dtnext_rules::recompute_char_scales_at(
                                state,
                                package.map(|value| &**value),
                                record.ts,
                            ) {
                                tracing::warn!(seq=record.seq, uid=%record.uid, error=%err, "replay trade speed refresh failed");
                            }
                        }
                        if let Err(err) = advance_delivery_missions(
                            state,
                            package.map(|value| &**value),
                            &mission_items,
                        ) {
                            tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay mission settle sale progress failed");
                        }
                        // 副手报告日聚合：与实时路径一致（完成订单数 + 龙门币）。
                        assist_report_add_trading(
                            state,
                            record.ts,
                            assist_report_gold(&outcome.gains),
                            outcome.settled_orders as i64,
                        );
                    }
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay settleSale failed; skipping (original request did not apply)"
                    ),
                }
                if let Err(err) = dtnext_rules::refresh_trading_timeline(
                    state,
                    trading,
                    &room_slot_ids,
                    record.ts,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay settleSale timeline refresh failed");
                }
            }
            OP_DELIVERY_ORDER => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay deliveryOrder payload is not json; skipping"
                        );
                        return;
                    }
                };
                let legacy = payload.get("version").and_then(serde_json::Value::as_i64) != Some(2);
                let settle = if legacy {
                    dtnext_rules::trading::delivery_order_legacy
                } else {
                    dtnext_rules::trading::delivery_order
                };
                let mission_snapshot = if legacy {
                    dtnext_rules::trading::delivery_mission_items_legacy
                } else {
                    delivery_mission_items
                };
                let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay deliveryOrder has no slotId; skipping"
                    );
                    return;
                };
                let order_id = payload.get("orderId").and_then(serde_json::Value::as_i64);
                if let Err(err) = dtnext_rules::accrue_trading_with_package(
                    state,
                    trading,
                    package.map(|value| &**value),
                    record.ts,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay deliveryOrder accrue failed"
                    );
                }
                let selection = order_id
                    .map(DeliverySelection::Order)
                    .unwrap_or(DeliverySelection::First);
                let mission_items = mission_snapshot(state, &[slot_id.to_string()], selection);
                match settle(state, slot_id, order_id) {
                    Ok(outcome) => {
                        if outcome.delivered {
                            if !legacy {
                                if let Err(err) = dtnext_rules::recompute_char_scales_at(
                                    state,
                                    package.map(|value| &**value),
                                    record.ts,
                                ) {
                                    tracing::warn!(seq=record.seq, uid=%record.uid, error=%err, "replay trade speed refresh failed");
                                }
                            }
                            // 副手报告日聚合：完成 1 单 + 龙门币收益。
                            assist_report_add_trading(
                                state,
                                record.ts,
                                assist_report_gold(&outcome.gains),
                                1,
                            );
                            if let Err(err) = advance_delivery_missions(
                                state,
                                package.map(|value| &**value),
                                &mission_items,
                            ) {
                                tracing::warn!(
                                    seq = record.seq,
                                    uid = %record.uid,
                                    error = %err,
                                    "replay mission delivery progress failed"
                                );
                            }
                        }
                    }
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay deliveryOrder failed; skipping (original request did not apply)"
                    ),
                }
                if let Err(err) = dtnext_rules::refresh_trading_timeline(
                    state,
                    trading,
                    &[slot_id.to_string()],
                    record.ts,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay deliveryOrder timeline refresh failed");
                }
            }
            OP_DELIVERY_BATCH_ORDER => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay deliveryBatchOrder payload is not json; skipping"
                        );
                        return;
                    }
                };
                let legacy = payload.get("version").and_then(serde_json::Value::as_i64) != Some(2);
                let settle = if legacy {
                    dtnext_rules::trading::delivery_batch_legacy
                } else {
                    dtnext_rules::trading::delivery_batch
                };
                let mission_snapshot = if legacy {
                    dtnext_rules::trading::delivery_mission_items_legacy
                } else {
                    delivery_mission_items
                };
                let slot_list: Vec<String> = payload
                    .get("slotList")
                    .and_then(|value| value.as_array())
                    .map(|list| {
                        list.iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::accrue_trading_with_package(
                    state,
                    trading,
                    package.map(|value| &**value),
                    record.ts,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay deliveryBatchOrder accrue failed"
                    );
                }
                // 规则会清空库存，完成订单数必须在调用前统计（与实时路径同序）。
                let mission_items = mission_snapshot(state, &slot_list, DeliverySelection::All);
                let orders = mission_items.len() as i64;
                match settle(state, &slot_list) {
                    Ok(delivered) => {
                        if !legacy && orders > 0 {
                            if let Err(err) = dtnext_rules::recompute_char_scales_at(
                                state,
                                package.map(|value| &**value),
                                record.ts,
                            ) {
                                tracing::warn!(seq=record.seq, uid=%record.uid, error=%err, "replay trade speed refresh failed");
                            }
                        }
                        if let Err(err) = advance_delivery_missions(
                            state,
                            package.map(|value| &**value),
                            &mission_items,
                        ) {
                            tracing::warn!(
                                seq = record.seq,
                                uid = %record.uid,
                                error = %err,
                                "replay mission delivery batch progress failed"
                            );
                        }
                        // 副手报告日聚合：批量交付完成订单数 + 龙门币收益。
                        if orders > 0 {
                            let gold: i64 = delivered
                                .values()
                                .flatten()
                                .map(|bundle| {
                                    if bundle.id == "4001" || bundle.ty == "GOLD" {
                                        bundle.count.max(0)
                                    } else {
                                        0
                                    }
                                })
                                .sum();
                            assist_report_add_trading(state, record.ts, gold, orders);
                        }
                    }
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay deliveryBatchOrder failed; skipping (original request did not apply)"
                    ),
                }
                if let Err(err) =
                    dtnext_rules::refresh_trading_timeline(state, trading, &slot_list, record.ts)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay deliveryBatchOrder timeline refresh failed");
                }
            }
            OP_ACCELERATE_ORDER => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay accelerateOrder payload is not json; skipping"
                        );
                        return;
                    }
                };
                let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay accelerateOrder has no slotId; skipping"
                    );
                    return;
                };
                let Some(order_id) = payload.get("orderId").and_then(serde_json::Value::as_i64)
                else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay accelerateOrder has no orderId; skipping"
                    );
                    return;
                };
                let cost = payload.get("cost").and_then(serde_json::Value::as_i64);
                if let Err(err) = dtnext_rules::accrue_trading_with_package(
                    state,
                    trading,
                    package.map(|value| &**value),
                    record.ts,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay accelerateOrder accrue failed"
                    );
                }
                match dtnext_rules::accelerate_order(
                    state,
                    trading,
                    slot_id,
                    order_id,
                    cost,
                    record.ts,
                    package.map(|value| &**value),
                ) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay accelerateOrder failed; skipping (original request did not apply)"
                    ),
                }
                if let Err(err) = dtnext_rules::refresh_trading_timeline(
                    state,
                    trading,
                    &[slot_id.to_string()],
                    record.ts,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay accelerateOrder timeline refresh failed");
                }
            }
            OP_CLUE => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay clue payload is not json; skipping"
                        );
                        return;
                    }
                };
                let Some(op) = ClueOp::from_payload(&payload) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay clue has unknown op; skipping"
                    );
                    return;
                };
                if let Err(err) =
                    replay_clue(state, clue, &op, record.ts, package.map(|value| &**value))
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay clue failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_GAIN_INTIMACY => {
                let versioned = serde_json::from_slice::<serde_json::Value>(&record.payload)
                    .unwrap_or(serde_json::Value::Null);
                let current =
                    versioned.get("version").and_then(serde_json::Value::as_i64) == Some(2);
                let maximum = versioned
                    .get("maxFavor")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(dtnext_rules::DEFAULT_MAX_FAVOR);
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(char_inst_id) = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay gainIntimacy has no charInstId; skipping"
                    );
                    return;
                };
                let result = if current {
                    dtnext_rules::intimacy::consume_intimacy(state, char_inst_id, maximum)
                } else {
                    dtnext_rules::gain_intimacy(state, constants.basic_favor_per_day, char_inst_id)
                };
                match result {
                    Ok(outcome) => {
                        if outcome.applied {
                            if let Some(package) = package {
                                let _ = dtnext_rules::mission_on_gain_intimacy(state, package, 1);
                            }
                        }
                    }
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay gainIntimacy failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_GAIN_ALL_INTIMACY => {
                let versioned = serde_json::from_slice::<serde_json::Value>(&record.payload)
                    .unwrap_or(serde_json::Value::Null);
                let current =
                    versioned.get("version").and_then(serde_json::Value::as_i64) == Some(2);
                let maximum = versioned
                    .get("maxFavor")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(dtnext_rules::DEFAULT_MAX_FAVOR);
                let result = if current {
                    dtnext_rules::intimacy::consume_all_intimacy(state, maximum)
                } else {
                    dtnext_rules::gain_all_intimacy(state, constants.basic_favor_per_day)
                };
                match result {
                    Ok(outcome) => {
                        if let Some(package) = package {
                            let _ = dtnext_rules::mission_on_gain_intimacy(
                                state,
                                package,
                                outcome
                                    .normal
                                    .saturating_add(outcome.assist)
                                    .saturating_add(outcome.private_related),
                            );
                        }
                    }
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay gainAllIntimacy failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_GAIN_ASSIST_INTIMACY => {
                let versioned = serde_json::from_slice::<serde_json::Value>(&record.payload)
                    .unwrap_or(serde_json::Value::Null);
                let maximum = versioned
                    .get("maxFavor")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(dtnext_rules::DEFAULT_MAX_FAVOR);
                let result = match versioned.get("version").and_then(serde_json::Value::as_i64) {
                    Some(3) => {
                        let Some(char_inst_id) = versioned
                            .get("charInstId")
                            .and_then(serde_json::Value::as_i64)
                        else {
                            tracing::warn!(seq=record.seq, uid=%record.uid, "replay gainAssistIntimacy has no charInstId; skipping");
                            return;
                        };
                        dtnext_rules::intimacy::consume_assist_intimacy_for(
                            state,
                            char_inst_id,
                            maximum,
                        )
                    }
                    Some(2) => dtnext_rules::intimacy::consume_assist_intimacy(state, maximum),
                    None => {
                        dtnext_rules::gain_assist_intimacy(state, constants.basic_favor_per_day)
                    }
                    Some(version) => {
                        tracing::warn!(seq=record.seq, uid=%record.uid, version, "unsupported gainAssistIntimacy WAL version; skipping");
                        return;
                    }
                };
                match result {
                    Ok(outcome) => {
                        if let Some(package) = package {
                            let _ = dtnext_rules::mission_on_gain_intimacy(
                                state,
                                package,
                                outcome.assist,
                            );
                        }
                    }
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay gainAssistIntimacy failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_CONFIRM_PRIVATE_DORM_INTIMACY => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64);
                let max_favor = payload.get("maxFavor").and_then(serde_json::Value::as_i64);
                let (Some(char_inst_id), Some(max_favor)) = (char_inst_id, max_favor) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay confirmPrivateDormIntimacy payload incomplete; skipping"
                    );
                    return;
                };
                let result =
                    if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) {
                        dtnext_rules::intimacy::consume_private_dorm_intimacy(
                            state,
                            char_inst_id,
                            max_favor,
                        )
                        .map(|_| ())
                    } else {
                        dtnext_rules::confirm_private_dorm_intimacy(state, char_inst_id, max_favor)
                            .map(|_| ())
                    };
                if let Err(err) = result {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay confirmPrivateDormIntimacy failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_UPGRADE_DIY_LEVEL => {
                if let Err(err) = dtnext_rules::upgrade_diy_level(state, record.ts) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay upgradeDiyLevel failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_CHANGE_STRATEGY => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let slot_id = payload.get("slotId").and_then(serde_json::Value::as_str);
                let strategy = payload.get("strategy").and_then(serde_json::Value::as_str);
                let (Some(slot_id), Some(strategy)) = (slot_id, strategy) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay changeStrategy payload incomplete; skipping"
                    );
                    return;
                };
                if let Err(err) = dtnext_rules::change_strategy(state, slot_id, strategy) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay changeStrategy failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_CHANGE_SALE_SOLUTION => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(slot_id) = payload.get("slotId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay changeSaleSolution has no slotId; skipping"
                    );
                    return;
                };
                let strategy = payload
                    .get("targetFormulaId")
                    .and_then(serde_json::Value::as_str);
                let stock_limit = payload
                    .get("solutionCount")
                    .and_then(serde_json::Value::as_i64);
                if let Err(err) = dtnext_rules::change_sale_solution(
                    state,
                    trading,
                    slot_id,
                    strategy,
                    stock_limit,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay changeSaleSolution failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_DELETE_ORDER => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let slot_id = payload.get("slotId").and_then(serde_json::Value::as_str);
                let order_id = payload.get("orderId").and_then(serde_json::Value::as_i64);
                let (Some(slot_id), Some(order_id)) = (slot_id, order_id) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay deleteOrder payload incomplete; skipping"
                    );
                    return;
                };
                if let Err(err) = dtnext_rules::accrue_trading_with_package(
                    state,
                    trading,
                    package.map(|value| &**value),
                    record.ts,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay deleteOrder accrue failed");
                }
                if let Err(err) = dtnext_rules::delete_order(state, slot_id, order_id) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay deleteOrder failed; skipping (original request did not apply)"
                    );
                }
                if let Err(err) = dtnext_rules::refresh_trading_timeline(
                    state,
                    trading,
                    &[slot_id.to_string()],
                    record.ts,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay deleteOrder timeline refresh failed");
                }
            }
            OP_WORKSHOP_DECOMPOSITION => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let furni_id = payload.get("furniId").and_then(serde_json::Value::as_str);
                let times = payload.get("times").and_then(serde_json::Value::as_i64);
                let (Some(furni_id), Some(times)) = (furni_id, times) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay workshopDecomposition payload incomplete; skipping"
                    );
                    return;
                };
                let decompose =
                    if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) {
                        dtnext_rules::furniture::decompose_furniture
                    } else {
                        dtnext_rules::furniture::decompose_furniture_legacy
                    };
                if let Err(err) = decompose(state, furniture, furni_id, times) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay workshopDecomposition failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_CHANGE_PRESET_NAME => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let slot_id = payload.get("slotId").and_then(serde_json::Value::as_str);
                let name = payload.get("name").and_then(serde_json::Value::as_str);
                if let Err(err) = dtnext_rules::change_preset_name(state, slot_id, name) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay changePresetName failed; skipping"
                    );
                }
            }
            OP_SAVE_DIY_PRESET_SOLUTION => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let name = payload.get("name").and_then(serde_json::Value::as_str);
                let solution_id = payload
                    .get("solutionId")
                    .and_then(serde_json::Value::as_i64);
                let solution = payload
                    .get("solution")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                if let Err(err) = dtnext_rules::save_diy_preset_solution(
                    state,
                    furniture,
                    name,
                    solution_id,
                    &solution,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay saveDiyPresetSolution failed; skipping"
                    );
                }
            }
            OP_CHANGE_DIY_SOLUTION => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let room_slot_id = payload
                    .get("roomSlotId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let solution = payload
                    .get("solution")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let change =
                    if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) {
                        dtnext_rules::diy::change_diy_solution
                    } else {
                        dtnext_rules::diy::change_diy_solution_legacy
                    };
                if let Err(err) = change(
                    state,
                    furniture,
                    room_slot_id,
                    &solution,
                    package.map(|value| &**value),
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay changeDiySolution failed; skipping"
                    );
                }
            }
            OP_EDIT_LOCK_QUEUE => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let lock_pos = payload.get("lockPos");
                let slot_id = payload.get("slotId").and_then(serde_json::Value::as_str);
                let locked = payload.get("locked").and_then(serde_json::Value::as_bool);
                if let Err(err) = dtnext_rules::edit_lock_queue(state, lock_pos, slot_id, locked) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay editLockQueue failed; skipping"
                    );
                }
            }
            OP_ACCELERATE_SOLUTION => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let slot_id = payload
                    .get("slotId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let cost = payload.get("cost").and_then(serde_json::Value::as_i64);
                let reduce_time_unit = package
                    .map(|pkg| dtnext_rules::manufact_reduce_time_unit(pkg))
                    .unwrap_or(dtnext_rules::DEFAULT_MANUFACT_REDUCE_TIME_UNIT);
                if let Err(err) = dtnext_rules::accelerate_solution(
                    state,
                    formulas,
                    slot_id,
                    cost,
                    reduce_time_unit,
                    record.ts,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay accelerateSolution failed; skipping"
                    );
                }
            }
            OP_UPGRADE_SPECIALIZATION => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64);
                let skill_index = payload
                    .get("skillIndex")
                    .and_then(serde_json::Value::as_i64);
                let instant = payload
                    .get("instant")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let request = dtnext_rules::UpgradeRequest {
                    char_inst_id,
                    skill_index,
                    target_level: None,
                };
                if let Err(err) = dtnext_rules::upgrade_specialization(
                    state, package, record.ts, &request, instant,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay upgradeSpecialization failed; skipping"
                    );
                }
            }
            OP_COMPLETE_UPGRADE_SPECIALIZATION => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64);
                let target_skill = payload
                    .get("targetSkill")
                    .and_then(serde_json::Value::as_i64);
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::complete_upgrade_specialization(
                    state,
                    &**package,
                    record.ts,
                    char_inst_id,
                    target_skill,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay completeUpgradeSpecialization failed; skipping"
                    );
                }
            }
            OP_CONFIRM_MISSION => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(mission_id) = payload.get("missionId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay confirmMission has no missionId; skipping");
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::confirm_mission(state, &**package, record.ts, mission_id)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay confirmMission failed; skipping");
                }
            }
            OP_CONFIRM_MISSION_LIST => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(raw_ids) = payload
                    .get("missionIds")
                    .and_then(serde_json::Value::as_array)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay confirmMissionList has no missionIds; skipping");
                    return;
                };
                let ids: Vec<String> = raw_ids
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_string))
                    .collect();
                let Some(package) = package else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::confirm_mission_list(state, &**package, record.ts, &ids)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay confirmMissionList failed; skipping");
                }
            }
            OP_AUTO_CONFIRM_MISSIONS => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(mission_type) = payload.get("type").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay autoConfirmMissions has no type; skipping");
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::auto_confirm_missions(state, &**package, record.ts, mission_type)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay autoConfirmMissions failed; skipping");
                }
            }
            OP_CONFIRM_MISSION_GROUP => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(group_id) = payload
                    .get("missionGroupId")
                    .and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay confirmMissionGroup has no missionGroupId; skipping");
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::confirm_mission_group(state, &**package, record.ts, group_id)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay confirmMissionGroup failed; skipping");
                }
            }
            OP_CONFIRM_MULTI_GROUP_MISSION_LIST => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                // 新 payload 同时含 missionIds / missionGroupIds；旧 WAL 只有 missionGroupIds。
                let string_list = |key: &str| -> Vec<String> {
                    payload
                        .get(key)
                        .and_then(serde_json::Value::as_array)
                        .map(|raw| {
                            raw.iter()
                                .filter_map(|value| value.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                let mission_ids = string_list("missionIds");
                let group_ids = string_list("missionGroupIds");
                if mission_ids.is_empty() && group_ids.is_empty() {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay confirmMultiGroupMissionList has no ids; skipping");
                    return;
                }
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::confirm_multi_group_missions(
                    state,
                    &**package,
                    record.ts,
                    &mission_ids,
                    &group_ids,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay confirmMultiGroupMissionList failed; skipping");
                }
            }
            OP_EXCHANGE_MISSION_REWARDS => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(reward_id) = payload
                    .get("targetRewardsId")
                    .and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay exchangeMissionRewards has no targetRewardsId; skipping");
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::exchange_mission_rewards(state, &**package, record.ts, reward_id)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay exchangeMissionRewards failed; skipping");
                }
            }
            OP_SET_DEFAULT_SKILL => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let index = payload
                    .get("defaultSkillIndex")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                if let Err(err) = dtnext_rules::set_default_skill(state, char_inst_id, index) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay setDefaultSkill failed; skipping");
                }
            }
            OP_UPGRADE_SKILL => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let target_level = payload
                    .get("targetLevel")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let Some(package) = package else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::upgrade_skill(state, Some(&**package), char_inst_id, target_level)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay upgradeSkill failed; skipping");
                }
            }
            OP_CHANGE_CHAR_SKIN => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let Some(skin_id) = payload.get("skinId").and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::change_char_skin(state, Some(&**package), char_inst_id, skin_id)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay changeCharSkin failed; skipping");
                }
            }
            OP_CHANGE_CHAR_TEMPLATE => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let Some(template_id) = payload
                    .get("templateId")
                    .and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::change_char_template(
                    state,
                    Some(&**package),
                    char_inst_id,
                    template_id,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay changeCharTemplate failed; skipping");
                }
            }
            OP_CHANGE_SKIN_SP_STATE => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(skin_id) = payload.get("skinId").and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                let is_special = payload
                    .get("isSpecial")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let Some(package) = package else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::change_skin_sp_state(state, Some(&**package), skin_id, is_special)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay changeSkinSpState failed; skipping");
                }
            }
            OP_BOOST_POTENTIAL => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let Some(item_id) = payload.get("itemId").and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                let target_rank = payload
                    .get("targetRank")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::boost_potential(
                    state,
                    Some(&**package),
                    char_inst_id,
                    item_id,
                    target_rank,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay boostPotential failed; skipping");
                }
            }
            OP_SET_CHAR_VOICE_LAN => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_list: Vec<i64> = payload
                    .get("charList")
                    .and_then(serde_json::Value::as_array)
                    .map(|items| items.iter().filter_map(serde_json::Value::as_i64).collect())
                    .unwrap_or_default();
                let Some(voice_lan) = payload.get("voiceLan").and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                if let Err(err) = dtnext_rules::set_char_voice_lan(
                    state,
                    package.map(AsRef::as_ref),
                    &char_list,
                    voice_lan,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay setCharVoiceLan failed; skipping");
                }
            }
            OP_BATCH_SET_CHAR_VOICE_LAN => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(voice_lan) = payload.get("voiceLan").and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                if let Err(err) = dtnext_rules::batch_set_char_voice_lan(
                    state,
                    package.map(AsRef::as_ref),
                    voice_lan,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay batchSetCharVoiceLan failed; skipping");
                }
            }
            OP_CHANGE_MARK_STAR => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let marks = payload
                    .get("set")
                    .and_then(serde_json::Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::change_mark_star(state, &marks) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay changeMarkStar failed; skipping");
                }
            }
            OP_UPGRADE_CHAR => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let exp_mats: Vec<(String, i64)> = payload
                    .get("expMats")
                    .and_then(serde_json::Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| {
                                let id = item.get("id").and_then(serde_json::Value::as_str)?;
                                let count = item
                                    .get("count")
                                    .and_then(serde_json::Value::as_i64)
                                    .unwrap_or(0);
                                if count <= 0 {
                                    return None;
                                }
                                Some((id.to_string(), count))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let Some(package) = package else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::upgrade_char(state, Some(&**package), char_inst_id, &exp_mats)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay upgradeChar failed; skipping");
                }
            }
            OP_EVOLVE_CHAR => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let dest_evolve_phase = payload
                    .get("destEvolvePhase")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::evolve_char(
                    state,
                    Some(&**package),
                    char_inst_id,
                    dest_evolve_phase,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay evolveChar failed; skipping");
                }
            }
            OP_EVOLVE_CHAR_USE_ITEM => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let Some(item_id) = payload.get("itemId").and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                let inst_id = match payload.get("instId") {
                    None => None, // 旧 WAL 只从 inventory 扣券。
                    Some(serde_json::Value::String(id)) => Some(id.as_str()),
                    Some(_) => return,
                };
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::evolve_char_use_item(
                    state,
                    Some(&**package),
                    char_inst_id,
                    item_id,
                    inst_id,
                    record.ts,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay evolveCharUseItem failed; skipping");
                }
            }
            OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let Some(item_id) = payload.get("itemId").and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                let inst_id = match payload.get("instId") {
                    None => None,
                    Some(serde_json::Value::String(id)) => Some(id.as_str()),
                    Some(_) => return,
                };
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::upgrade_char_level_max_use_item(
                    state,
                    Some(&**package),
                    char_inst_id,
                    item_id,
                    inst_id,
                    record.ts,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay upgradeCharLevelMaxUseItem failed; skipping");
                }
            }
            OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let skill_index = payload
                    .get("skillIndex")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let Some(item_id) = payload.get("itemId").and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                let inst_id = match payload.get("instId") {
                    None => None,
                    Some(serde_json::Value::String(id)) => Some(id.as_str()),
                    Some(_) => return,
                };
                let Some(package) = package else {
                    return;
                };
                if let Err(err) = dtnext_rules::upgrade_specialized_skill_use_item(
                    state,
                    Some(&**package),
                    char_inst_id,
                    skill_index,
                    item_id,
                    inst_id,
                    record.ts,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay upgradeSpecializedSkillUseItem failed; skipping");
                }
            }
            OP_SET_EQUIPMENT => {
                replay_equipment(record, state, package, false, false);
            }
            OP_UNLOCK_EQUIPMENT => {
                replay_equipment(record, state, package, true, false);
            }
            OP_UPGRADE_EQUIPMENT => {
                replay_equipment(record, state, package, false, true);
            }
            OP_SET_HOME_THEME => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(theme_id) = payload.get("themeId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay homeThemeChange has no themeId; skipping");
                    return;
                };
                if let Err(err) =
                    dtnext_rules::set_home_theme(state, package.map(|value| &**value), theme_id)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay homeThemeChange failed; skipping");
                }
            }
            OP_SET_BACKGROUND => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(bg_id) = payload.get("bgId").and_then(serde_json::Value::as_str) else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay setBackground has no bgId; skipping");
                    return;
                };
                if let Err(err) =
                    dtnext_rules::set_background(state, package.map(|value| &**value), bg_id)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay setBackground failed; skipping");
                }
            }
            OP_SET_LOW_POWER => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let new_value = payload
                    .get("newValue")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                if let Err(err) = dtnext_rules::set_low_power(state, new_value) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay setLowPower failed; skipping");
                }
            }
            OP_NPC_AUDIO_CHANGE_LAN => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(char_id) = payload.get("charId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay npcAudioChangeLan has no charId; skipping");
                    return;
                };
                let voice_lan = payload
                    .get("voiceLan")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                if let Err(err) = dtnext_rules::npc_audio_change_lan(
                    state,
                    package.map(|value| &**value),
                    char_id,
                    voice_lan,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay npcAudioChangeLan failed; skipping");
                }
            }
            OP_CHAR_ROTATION_SET_CURRENT => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(inst_id) = payload.get("instId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay charRotationSetCurrent has no instId; skipping");
                    return;
                };
                if let Err(err) =
                    dtnext_rules::set_current(state, package.map(|value| &**value), inst_id)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay charRotationSetCurrent failed; skipping");
                }
            }
            OP_CHAR_ROTATION_CREATE_PRESET => {
                if let Err(err) = dtnext_rules::create_preset(state, package.map(|value| &**value))
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay charRotationCreatePreset failed; skipping");
                }
            }
            OP_CHAR_ROTATION_DELETE_PRESET => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(inst_id) = payload.get("instId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay charRotationDeletePreset has no instId; skipping");
                    return;
                };
                if let Err(err) = dtnext_rules::delete_preset(state, inst_id) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay charRotationDeletePreset failed; skipping");
                }
            }
            OP_CHAR_ROTATION_UPDATE_PRESET => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(inst_id) = payload.get("instId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay charRotationUpdatePreset has no instId; skipping");
                    return;
                };
                let data = payload
                    .get("data")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                // Historical records predate flag persistence. Reconstruct only the fields
                // the old rule actually consumed; profileSp alone was previously ignored.
                let flag = payload
                    .get("flag")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or_else(|| {
                        let mut inferred = 0;
                        for (name, bit) in [("name", 1), ("background", 2), ("homeTheme", 4)] {
                            if data.get(name).is_some_and(serde_json::Value::is_string) {
                                inferred |= bit;
                            }
                        }
                        if ["profile", "secretarySkinId"]
                            .iter()
                            .any(|key| data.get(*key).is_some_and(serde_json::Value::is_string))
                            || ["profileInst", "secretaryCharInstId"].iter().any(|key| {
                                data.get(*key).is_some_and(|value| {
                                    value.is_i64()
                                        || value
                                            .as_str()
                                            .is_some_and(|text| text.parse::<i64>().is_ok())
                                })
                            })
                        {
                            inferred |= 8;
                        }
                        if data.get("slots").is_some_and(serde_json::Value::is_array) {
                            inferred |= 16;
                        }
                        inferred
                    });
                if let Err(err) = dtnext_rules::update_preset(
                    state,
                    package.map(|value| &**value),
                    inst_id,
                    flag,
                    &data,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay charRotationUpdatePreset failed; skipping");
                }
            }
            OP_GRANT_MAIL_ITEMS => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(items) = payload.get("items").and_then(serde_json::Value::as_array) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay mailGrantItems has no items; skipping"
                    );
                    return;
                };
                let rewards: Vec<dtnext_rules::RewardBundle> = items
                    .iter()
                    .filter_map(|item| {
                        let id = item.get("id").and_then(serde_json::Value::as_str)?;
                        let ty = item.get("type").and_then(serde_json::Value::as_str)?;
                        let count = item.get("count").and_then(serde_json::Value::as_i64)?;
                        Some(dtnext_rules::RewardBundle::new(id, count, ty))
                    })
                    .collect();
                let mut prepared = state.fork();
                if let Err(err) = dtnext_rules::grant_rewards(
                    &mut prepared,
                    package.map(|value| &**value),
                    record.ts,
                    &rewards,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay mailGrantItems failed; skipping"
                    );
                } else {
                    *state = prepared;
                }
            }
            OP_SQUAD_FORMATION => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(squad_id) = payload.get("squadId").and_then(serde_json::Value::as_i64)
                else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay squadFormation has no squadId; skipping"
                    );
                    return;
                };
                let slots = payload
                    .get("slots")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                if let Err(err) = dtnext_rules::quest::legacy::squad_formation(
                    state,
                    package.map(|value| &**value),
                    squad_id,
                    &slots,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay squadFormation failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_CHANGE_SQUAD_NAME => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(squad_id) = payload.get("squadId").and_then(serde_json::Value::as_i64)
                else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay changeSquadName has no squadId; skipping"
                    );
                    return;
                };
                let name = payload
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::quest::legacy::change_squad_name(
                    state,
                    package.map(|value| &**value),
                    squad_id,
                    name,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay changeSquadName failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_UNLOCK_HIDE_STAGE => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(stage_id) = payload.get("stageId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay unlockHideStage has no stageId; skipping"
                    );
                    return;
                };
                if let Err(err) = dtnext_rules::quest::legacy::unlock_hide_stage(
                    state,
                    package.map(|value| &**value),
                    stage_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay unlockHideStage failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_FINISH_STORY_STAGE => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(stage_id) = payload.get("stageId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay finishStoryStage has no stageId; skipping"
                    );
                    return;
                };
                if let Err(err) = dtnext_rules::finish_story_stage(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    stage_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay finishStoryStage failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_GET_MAINLINE_CACHE => {
                if let Err(err) = dtnext_rules::quest::legacy::mainline_cache(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay getMainlineCache failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_GET_COW_LEVEL_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(stage_id) = payload.get("stageId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay getCowLevelReward has no stageId; skipping"
                    );
                    return;
                };
                if let Err(err) = dtnext_rules::cow_level_reward(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    stage_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay getCowLevelReward failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_GET_MAINLINE_RECORD_REWARDS => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let stage_ids: Vec<String> = payload
                    .get("stageIds")
                    .and_then(serde_json::Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::mainline_record_rewards(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    &stage_ids,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay getMainlineRecordRewards failed; skipping (original request did not apply)"
                    );
                }
            }

            OP_RESLOCK => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(kind) = payload
                    .get("op")
                    .and_then(serde_json::Value::as_str)
                    .and_then(dtnext_rules::ReslockKind::from_wire)
                else {
                    return;
                };
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
                let count = payload
                    .get("count")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let result = if payload
                    .get("reslockVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2)
                {
                    let mut prepared = state.fork();
                    dtnext_rules::apply_reslock(
                        &mut prepared,
                        package.map(|value| &**value),
                        kind,
                        item_id,
                        inst_id,
                        count,
                        record.ts,
                    )
                    .map(|moved| {
                        *state = prepared;
                        moved
                    })
                } else {
                    dtnext_rules::reslock::legacy::apply_reslock(
                        state,
                        package.map(|value| &**value),
                        kind,
                        item_id,
                        inst_id,
                        count,
                    )
                };
                if let Err(err) = result {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay reslock failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_MEDAL_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let medal_id = payload
                    .get("medalId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let group = payload
                    .get("group")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let Some(package) = package.map(|value| &**value) else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::reward_medal(state, package, record.ts, medal_id, group)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rewardMedal failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_MEDAL_SET_CUSTOM => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let index = payload.get("index").and_then(serde_json::Value::as_str);
                let data = payload
                    .get("data")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                if let Err(err) = dtnext_rules::set_custom_data(state, index, &data) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay setMedalCustomData failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_EDIT_NAME_CARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let flag = payload
                    .get("flag")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let content = payload
                    .get("content")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                if let Err(err) = dtnext_rules::edit_name_card(
                    state,
                    package.map(|value| &**value),
                    flag,
                    &content,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay editNameCard failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_CHECK_IN => {
                let Some(package) = package.map(|value| &**value) else {
                    return;
                };
                match dtnext_rules::checkin::legacy::check_in(state, package, record.ts) {
                    Ok(outcome) => {
                        // 与 HTTP 路径同口径：只有真正发出发签到奖励才计入勋章累计。
                        if !outcome.sign_in.is_empty() {
                            dtnext_rules::record_checkin(state);
                            if let Err(err) =
                                dtnext_rules::medal_progress::settle_event_counter_medals(
                                    state,
                                    package,
                                    record.ts,
                                    "TotalCheckinCount",
                                )
                            {
                                tracing::warn!(error = %err, "replay check-in medals failed");
                            }
                        }
                    }
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay checkIn failed; skipping (original request did not apply)"
                        );
                    }
                }
            }
            OP_TEAM_COLLECTION_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let reward_id = payload
                    .get("rewardId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let Some(package) = package.map(|value| &**value) else {
                    return;
                };
                if let Err(err) = dtnext_rules::checkin::legacy::team_collection_reward(
                    state, package, record.ts, reward_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay receiveTeamCollectionReward failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_STORY_REVIEW_MARK_ACCE_KNOWN => {
                if let Err(err) = dtnext_rules::mark_story_acce_known(state) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay markStoryAcceKnown failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_STORY_REVIEW_READ => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let story_id = payload
                    .get("storyId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::story_review::legacy::read_story(
                    state,
                    package.map(|pkg| pkg.as_ref()),
                    record.ts,
                    story_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay readStory failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_STORY_REVIEW_UNLOCK_BY_COIN => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let story_id = payload
                    .get("storyId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::story_review::legacy::unlock_story_by_coin(
                    state,
                    package.map(|pkg| pkg.as_ref()),
                    record.ts,
                    story_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay unlockStoryByCoin failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_STORY_REVIEW_REWARD_GROUP => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let group_id = payload
                    .get("groupId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::story_review::legacy::reward_group(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    group_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay rewardGroup failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_STORY_REVIEW_TRAIL_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let group_id = payload
                    .get("groupId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let reward_ids: Vec<String> = payload
                    .get("rewardIdList")
                    .and_then(serde_json::Value::as_array)
                    .map(|array| {
                        array
                            .iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::story_review::legacy::trail_reward(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    group_id,
                    &reward_ids,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay trailReward failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_FINISH_STORY => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let story_id = payload
                    .get("storyId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::story_review::legacy::finish_story(
                    state,
                    package.map(|value| &**value),
                    story_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay finishStory failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_RETRO_UNLOCK_BLOCK => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let retro_id = payload
                    .get("retroId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let result = if payload
                    .get("retroVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2)
                {
                    let mut prepared = state.fork();
                    dtnext_rules::unlock_retro_block(&mut prepared, package, record.ts, retro_id)
                        .map(|_| {
                            *state = prepared;
                        })
                } else {
                    dtnext_rules::retro::legacy::unlock_retro_block(state, package, retro_id)
                        .map(|_| ())
                };
                if let Err(err) = result {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay unlockRetroBlock failed; skipping"
                    );
                }
            }
            OP_RETRO_TRAIL_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let retro_id = payload
                    .get("retroId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let reward_id = payload
                    .get("rewardId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let result = if payload
                    .get("retroVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2)
                {
                    let mut prepared = state.fork();
                    dtnext_rules::retro_trail_reward(
                        &mut prepared,
                        package,
                        record.ts,
                        retro_id,
                        reward_id,
                    )
                    .map(|items| {
                        *state = prepared;
                        items
                    })
                } else {
                    dtnext_rules::retro::legacy::retro_trail_reward(
                        state, package, record.ts, retro_id, reward_id,
                    )
                };
                if let Err(err) = result {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay getRetroTrailReward failed; skipping"
                    );
                }
            }
            OP_CAMPAIGN_BREAK_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let index_list: Vec<i64> = payload
                    .get("indexList")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| list.iter().filter_map(serde_json::Value::as_i64).collect())
                    .unwrap_or_default();
                let result = if payload
                    .get("campaignVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2)
                {
                    dtnext_rules::break_reward(state, &**package, record.ts, stage_id, &index_list)
                        .map(|_| ())
                } else {
                    dtnext_rules::campaign::legacy::break_reward(
                        state,
                        &**package,
                        record.ts,
                        stage_id,
                        &index_list,
                    )
                    .map(|_| ())
                };
                if let Err(err) = result {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay getBreakReward failed; skipping"
                    );
                }
            }
            OP_CAMPAIGN_EX_MISSION_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let mission_id = payload
                    .get("missionId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let result = if payload
                    .get("campaignVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2)
                {
                    dtnext_rules::ex_mission_reward(state, &**package, record.ts, mission_id)
                } else {
                    dtnext_rules::campaign::legacy::ex_mission_reward(
                        state, &**package, record.ts, mission_id,
                    )
                };
                if let Err(err) = result {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay getExMissionReward failed; skipping"
                    );
                }
            }
            OP_CAMPAIGN_BATTLE_SWEEP => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let inst_id = payload.get("instId").and_then(serde_json::Value::as_i64);
                let result = if payload
                    .get("campaignVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2)
                {
                    dtnext_rules::battle_sweep(
                        state, &**package, record.ts, stage_id, item_id, inst_id,
                    )
                    .map(|_| ())
                } else {
                    dtnext_rules::campaign::legacy::battle_sweep(
                        state, &**package, record.ts, stage_id, item_id, inst_id,
                    )
                    .map(|_| ())
                };
                if let Err(err) = result {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay battleSweep failed; skipping"
                    );
                }
            }
            OP_CHAIN_LOGIN_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let index = payload
                    .get("index")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                if let Err(err) =
                    dtnext_rules::chain_login_reward(state, &**package, record.ts, index)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay getChainLogInReward failed; skipping"
                    );
                }
            }
            OP_CHAIN_LOGIN_FINAL_REWARDS => {
                let Some(package) = package else {
                    return;
                };
                if let Err(err) =
                    dtnext_rules::chain_login_final_rewards(state, &**package, record.ts)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay getChainLogInFinalRewards failed; skipping"
                    );
                }
            }
            OP_OPEN_SERVER_CHECKIN_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let index = payload
                    .get("index")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                if let Err(err) =
                    dtnext_rules::open_server_checkin_reward(state, &**package, record.ts, index)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay getOpenServerCheckInReward failed; skipping"
                    );
                }
            }
            OP_INVITE_SWITCH_ACCEPT => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let invite_type = payload
                    .get("inviteType")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let invite_id = payload
                    .get("inviteId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let operate = payload
                    .get("operate")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                if let Err(err) =
                    dtnext_rules::switch_invite_accept(state, invite_type, invite_id, operate)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay switchInviteAccept failed; skipping"
                    );
                }
            }
            OP_INVITE_PROCESS => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let invite_type = payload
                    .get("inviteType")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let invite_id = payload
                    .get("inviteId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let from_uid = payload
                    .get("fromUid")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let from_idx = payload
                    .get("fromIdx")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                if let Err(err) =
                    dtnext_rules::process_invite(state, invite_type, invite_id, from_uid, from_idx)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay processInvite failed; skipping"
                    );
                }
            }
            OP_TOWER_CREATE_GAME => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let tower = payload
                    .get("tower")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let is_hard = payload
                    .get("isHard")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                if let Err(err) = dtnext_rules::create_game(
                    state,
                    package.map(|value| &**value),
                    tower,
                    is_hard,
                    record.ts,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay tower createGame failed; skipping"
                    );
                }
            }
            OP_TOWER_INIT_GOD_CARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let god_card_id = payload
                    .get("godCardId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) =
                    dtnext_rules::init_god_card(state, package.map(|value| &**value), god_card_id)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay tower initGodCard failed; skipping"
                    );
                }
            }
            OP_TOWER_INIT_GAME => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let strategy = payload
                    .get("strategy")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let tactical = payload
                    .get("tactical")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({}));
                if let Err(err) = dtnext_rules::init_game(
                    state,
                    package.map(|value| &**value),
                    strategy,
                    &tactical,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay tower initGame failed; skipping"
                    );
                }
            }
            OP_TOWER_INIT_CARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let slots = tower_slots(&payload["slots"]);
                if let Err(err) =
                    dtnext_rules::init_card(state, package.map(|value| &**value), &slots)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay tower initCard failed; skipping"
                    );
                }
            }
            OP_TOWER_BATTLE_START => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::battle_start(state, stage_id) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay tower battleStart failed; skipping"
                    );
                }
            }
            OP_TOWER_BATTLE_FINISH => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let complete_state = payload
                    .get("completeState")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let trap: Vec<(String, String)> = payload
                    .get("trap")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|entry| {
                                let pair = entry.as_array()?;
                                Some((
                                    pair.first()?.as_str()?.to_string(),
                                    pair.get(1)?.as_str()?.to_string(),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let seed = payload
                    .get("seed")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                if let Err(err) = dtnext_rules::battle_finish_replay(
                    state,
                    package.map(|value| &**value),
                    complete_state,
                    &trap,
                    seed,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay tower battleFinish failed; skipping"
                    );
                }
            }
            OP_TOWER_RECRUIT => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let char_id = payload
                    .get("charId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let give_up = payload
                    .get("giveUp")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let seed = payload
                    .get("seed")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                if let Err(err) = dtnext_rules::recruit(
                    state,
                    package.map(|value| &**value),
                    char_id,
                    give_up,
                    record.ts,
                    seed,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay tower recruit failed; skipping"
                    );
                }
            }
            OP_TOWER_CHOOSE_SUB_GOD_CARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let sub_god_card_id = payload
                    .get("subGodCardId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::choose_sub_god_card(
                    state,
                    package.map(|value| &**value),
                    sub_god_card_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay tower chooseSubGodCard failed; skipping"
                    );
                }
            }
            OP_TOWER_SETTLE_GAME => {
                if let Err(err) =
                    dtnext_rules::settle_game(state, package.map(|value| &**value), record.ts)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay tower settleGame failed; skipping"
                    );
                }
            }
            OP_TOWER_LAYER_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let tower = payload.get("tower").and_then(serde_json::Value::as_str);
                let layers = payload
                    .get("layers")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!([]));
                if let Err(err) = dtnext_rules::layer_reward(
                    state,
                    package.map(|value| &**value),
                    tower,
                    Some(&layers),
                    record.ts,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay tower layerReward failed; skipping"
                    );
                }
            }
            OP_TOWER_SEASON_MISSION_AWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let mission_ids: Vec<String> = payload
                    .get("missionIds")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::season_mission_award(
                    state,
                    package.map(|value| &**value),
                    Some(&mission_ids),
                    record.ts,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay tower seasonMissionAward failed; skipping"
                    );
                }
            }
            OP_TOWER_SWEEP_GAME => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let tower = payload.get("tower").and_then(serde_json::Value::as_str);
                let is_hard = payload.get("isHard").and_then(serde_json::Value::as_bool);
                let item_id = payload.get("itemId").and_then(serde_json::Value::as_str);
                if let Err(err) = dtnext_rules::sweep_game(
                    state,
                    package.map(|value| &**value),
                    tower,
                    is_hard,
                    item_id,
                    record.ts,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay tower sweepGame failed; skipping"
                    );
                }
            }
            OP_TEMPLATE_TRAP_SET_SQUAD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let domain_id = payload
                    .get("trapDomainId")
                    .and_then(serde_json::Value::as_str);
                let squad: Option<Vec<String>> = payload
                    .get("trapSquad")
                    .and_then(|value| serde_json::from_value(value.clone()).ok());
                if let Err(err) = dtnext_rules::set_trap_squad(state, domain_id, squad.as_deref()) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay setTrapSquad failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_PERFORMANCE_STORY_START => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let story_id = payload
                    .get("storyId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) =
                    dtnext_rules::performance_story::replay_start_story(state, story_id)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay startPerformanceStory failed"
                    );
                }
            }
            OP_DEPOT_VOUCHER_GACHA => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
                let char_id = payload
                    .get("charId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let apply = if payload
                    .get("depotVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2)
                {
                    dtnext_rules::voucher_gacha
                } else {
                    dtnext_rules::depot::legacy::voucher_gacha
                };
                if let Err(err) = apply(
                    state,
                    package.map(|value| &**value),
                    voucher,
                    record.ts,
                    item_id,
                    inst_id,
                    char_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay depot voucherGacha failed; skipping"
                    );
                }
            }
            OP_DEPOT_USE_CHAR_VOUCHER => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
                let Some(char_id) = payload.get("charId").and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                let picked = dtnext_rules::VoucherItem {
                    id: char_id.to_string(),
                    count: 1,
                    ty: "CHAR".to_string(),
                };
                let applied = if payload
                    .get("depotVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2)
                {
                    dtnext_rules::depot::replay_char_voucher(
                        state, package, record.ts, item_id, inst_id, &picked,
                    )
                } else {
                    dtnext_rules::depot::legacy::apply_char_voucher(
                        state, package, record.ts, item_id, inst_id, &picked,
                    )
                };
                if let Err(err) = applied {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay depot useCharGachaVoucher failed; skipping"
                    );
                }
            }
            OP_DEPOT_USE_MATERIAL_VOUCHER => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
                let current = payload
                    .get("depotVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2);
                let picks: Option<Vec<dtnext_rules::VoucherItem>> = payload
                    .get("picks")
                    .and_then(serde_json::Value::as_array)
                    .and_then(|list| {
                        list.iter()
                            .map(|raw| {
                                if current {
                                    Some(dtnext_rules::VoucherItem {
                                        id: raw.get("id")?.as_str()?.to_string(),
                                        count: raw.get("count")?.as_i64()?,
                                        ty: raw.get("type")?.as_str()?.to_string(),
                                    })
                                } else {
                                    Some(dtnext_rules::VoucherItem {
                                        id: raw.as_str()?.to_string(),
                                        count: 1,
                                        ty: String::new(),
                                    })
                                }
                            })
                            .collect()
                    });
                let Some(picks) = picks else {
                    return;
                };
                let applied = if current {
                    dtnext_rules::depot::replay_material_voucher(
                        state, package, record.ts, item_id, inst_id, &picks,
                    )
                    .map(|_| ())
                } else {
                    dtnext_rules::depot::legacy::apply_material_voucher(
                        state, package, record.ts, item_id, inst_id, &picks,
                    )
                    .map(|_| ())
                };
                if let Err(err) = applied {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay depot useMaterialVoucher failed; skipping"
                    );
                }
            }
            OP_DEPOT_USE_FULL_POTENTIAL => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64);
                let apply = if payload
                    .get("depotVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2)
                {
                    dtnext_rules::use_full_potential
                } else {
                    dtnext_rules::depot::legacy::use_full_potential
                };
                if let Err(err) = apply(state, package.map(|value| &**value), item_id, char_inst_id)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay depot useFullPotentialItem failed; skipping"
                    );
                }
            }
            OP_DEPOT_USE_OPTION_VOUCHER => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
                let voucher_count = payload
                    .get("voucherCount")
                    .and_then(serde_json::Value::as_i64);
                let choices = payload
                    .get("choices")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let apply = if payload
                    .get("depotVersion")
                    .and_then(serde_json::Value::as_i64)
                    == Some(2)
                {
                    dtnext_rules::use_option_voucher
                } else {
                    dtnext_rules::depot::legacy::use_option_voucher
                };
                if let Err(err) = apply(
                    state,
                    package.map(|value| &**value),
                    voucher,
                    record.ts,
                    item_id,
                    inst_id,
                    voucher_count,
                    &choices,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay depot useOptionVoucher failed; skipping"
                    );
                }
            }
            OP_SP_CHAR_MISSION_REWARD => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let char_id = payload
                    .get("charId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let mission_id = payload
                    .get("missionId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::get_sp_char_mission_reward(
                    state, package, record.ts, char_id, mission_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay getSpCharMissionReward failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_ADDON_STORY_UNLOCK => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(package) = package else {
                    return;
                };
                let char_id = payload
                    .get("charId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let story_id = payload
                    .get("storyId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) =
                    dtnext_rules::addon_story_unlock(state, package, record.ts, char_id, story_id)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay addonStoryUnlock failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_SET_PUSH_FLAG => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(key) = payload.get("key").and_then(serde_json::Value::as_str) else {
                    return;
                };
                let value = payload
                    .get("value")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                if let Err(err) = state.set_i64(&["pushFlags", key], value) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay setPushFlag failed; skipping"
                    );
                }
            }
            OP_VISIT_BUILDING => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let Some(friend_id) = payload.get("friendId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay visitBuilding has no friendId; skipping"
                    );
                    return;
                };
                if let Err(err) = dtnext_rules::visit_building(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    friend_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay visitBuilding failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_SET_ASSIST_CHAR_LIST | persist::OP_SET_ASSIST_CHAR_LIST_V2 => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let entries: Vec<serde_json::Value> = payload
                    .get("assistCharList")
                    .and_then(serde_json::Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let apply = if record.op == OP_SET_ASSIST_CHAR_LIST {
                    dtnext_rules::social_ops::legacy::set_assist_char_list
                } else {
                    dtnext_rules::set_assist_char_list
                };
                if let Err(err) = apply(state, package.map(|value| &**value), &entries) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay setAssistCharList failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_SET_CARD_SHOW_MEDAL | persist::OP_SET_CARD_SHOW_MEDAL_V2 => {
                let Some(payload) = record_payload(record) else {
                    return;
                };
                let board_type = payload
                    .get("type")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let custom_index = payload
                    .get("customIndex")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let template_group = payload
                    .get("templateGroup")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let apply = if record.op == OP_SET_CARD_SHOW_MEDAL {
                    dtnext_rules::social_ops::legacy::set_card_show_medal
                } else {
                    dtnext_rules::set_card_show_medal
                };
                if let Err(err) = apply(
                    state,
                    package.map(|value| &**value),
                    board_type,
                    custom_index,
                    template_group,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay setCardShowMedal failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_RECEIVE_SOCIAL_POINT | persist::OP_RECEIVE_SOCIAL_POINT_V2 => {
                let apply = if record.op == OP_RECEIVE_SOCIAL_POINT {
                    dtnext_rules::social_ops::legacy::receive_social_point
                } else {
                    dtnext_rules::receive_social_point
                };
                if let Err(err) = apply(state, package.map(|value| &**value)) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay receiveSocialPoint failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_CHANGE_SECRETARY => {
                let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                    .unwrap_or(serde_json::Value::Null);
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or_default();
                let skin_id = payload
                    .get("skinId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::user_profile::legacy::change_secretary(
                    state,
                    char_inst_id,
                    skin_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay changeSecretary failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_CHANGE_AVATAR => {
                let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                    .unwrap_or(serde_json::Value::Null);
                let avatar_type = payload
                    .get("type")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let avatar_id = payload
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::user_profile::legacy::change_avatar(
                    state,
                    package.map(|value| &**value),
                    avatar_type,
                    avatar_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay changeAvatar failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_CHANGE_RESUME => {
                let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                    .unwrap_or(serde_json::Value::Null);
                let resume = payload
                    .get("resume")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::user_profile::legacy::change_resume(state, resume) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay changeResume failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_BIND_NICK_NAME => {
                let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                    .unwrap_or(serde_json::Value::Null);
                let nick_name = payload
                    .get("nickName")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Err(err) =
                    dtnext_rules::user_profile::legacy::bind_nick_name(state, nick_name)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay bindNickName failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_USE_RENAME_CARD => {
                let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                    .unwrap_or(serde_json::Value::Null);
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let inst_id = payload
                    .get("instId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let nick_name = payload
                    .get("nickName")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                match package {
                    Some(package) => {
                        if let Err(err) = dtnext_rules::user_profile::legacy::use_rename_card(
                            package,
                            state,
                            record.ts,
                            item_id,
                            Some(inst_id),
                            nick_name,
                        ) {
                            tracing::warn!(
                                seq = record.seq,
                                uid = %record.uid,
                                error = %err,
                                "replay useRenameCard failed; skipping (original request did not apply)"
                            );
                        }
                    }
                    None => tracing::warn!(
                        seq = record.seq,
                        "replay useRenameCard needs the content package; skipping"
                    ),
                }
            }
            OP_BUY_AP => {
                if let Err(err) = dtnext_rules::user_profile::legacy::buy_ap(
                    package.map(|value| &**value),
                    state,
                    record.ts,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay buyAp failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_EXCHANGE_DIAMOND_SHARD => {
                let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                    .unwrap_or(serde_json::Value::Null);
                let count = payload
                    .get("count")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or_default();
                if let Err(err) = dtnext_rules::user_profile::legacy::exchange_diamond_shard(
                    package.map(|value| &**value),
                    state,
                    count,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay exchangeDiamondShard failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_USE_ITEMS => {
                let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                    .unwrap_or(serde_json::Value::Null);
                let items = payload
                    .get("items")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                match (
                    dtnext_rules::user_profile::legacy::parse_use_item_commands(&items),
                    package,
                ) {
                    (Some(commands), Some(package)) => {
                        if let Err(err) = dtnext_rules::user_profile::legacy::use_items(
                            package, state, record.ts, &commands,
                        ) {
                            tracing::warn!(
                                seq = record.seq,
                                uid = %record.uid,
                                error = %err,
                                "replay useItems failed; skipping (original request did not apply)"
                            );
                        }
                    }
                    _ => tracing::warn!(
                        seq = record.seq,
                        "replay useItems payload is unusable; skipping"
                    ),
                }
            }
            OP_EDIT_PRESET_QUEUE => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay editPresetQueue payload is not json; skipping"
                        );
                        return;
                    }
                };
                let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay editPresetQueue has no slotId; skipping"
                    );
                    return;
                };
                let index = payload.get("index").and_then(serde_json::Value::as_i64);
                let queue: Option<Vec<i64>> = payload
                    .get("queue")
                    .and_then(|value| value.as_array())
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(serde_json::Value::as_i64)
                            .collect()
                    });
                match dtnext_rules::edit_preset_queue(state, slot_id, index, queue.as_deref()) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay editPresetQueue failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_CHANGE_MANUFACTURE_SOLUTION => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay changeManufactureSolution payload is not json; skipping"
                        );
                        return;
                    }
                };
                let room_slot_id = payload
                    .get("roomSlotId")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                let target_formula_id = payload
                    .get("targetFormulaId")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                let solution_count = payload
                    .get("solutionCount")
                    .and_then(|value| value.as_i64())
                    .unwrap_or(0);
                if room_slot_id.is_empty() || target_formula_id.is_empty() {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay changeManufactureSolution skipped: missing roomSlotId/targetFormulaId"
                    );
                    return;
                }
                let input_capacity = package
                    .as_deref()
                    .map(|pkg| dtnext_rules::manufact_input_capacity(pkg.as_ref()))
                    .unwrap_or(dtnext_rules::MANUFACT_INPUT_CAPACITY);
                match dtnext_rules::change_manufacture_solution(
                    state,
                    formulas,
                    room_slot_id,
                    target_formula_id,
                    solution_count,
                    input_capacity,
                    record.ts,
                ) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay changeManufactureSolution failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_BUILD_ROOM => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay buildRoom payload is not json; skipping"
                        );
                        return;
                    }
                };
                let room_slot_id = payload
                    .get("roomSlotId")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                let room_id = payload
                    .get("roomId")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                if room_slot_id.is_empty() || room_id.is_empty() {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay buildRoom skipped: missing roomSlotId/roomId"
                    );
                    return;
                }
                match dtnext_rules::build_room(
                    state,
                    package.map(|pkg| pkg.as_ref()),
                    room_slot_id,
                    room_id,
                    record.ts,
                ) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay buildRoom failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_UPGRADE_ROOM => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay upgradeRoom payload is not json; skipping"
                        );
                        return;
                    }
                };
                let room_slot_id = payload
                    .get("roomSlotId")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                let target_level = payload
                    .get("targetLevel")
                    .and_then(|value| value.as_i64())
                    .unwrap_or(0);
                if room_slot_id.is_empty() || target_level <= 0 {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay upgradeRoom skipped: missing roomSlotId/targetLevel"
                    );
                    return;
                }
                let upgrade =
                    if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) {
                        dtnext_rules::construction::upgrade_room
                    } else {
                        dtnext_rules::construction::upgrade_room_legacy
                    };
                match upgrade(
                    state,
                    package.map(|pkg| pkg.as_ref()),
                    room_slot_id,
                    target_level,
                ) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay upgradeRoom failed; skipping (original request did not apply)"
                    ),
                }
            }
            OP_COMPLETE_UPGRADE_ROOM => {
                // 历史记录 payload 为空；新记录只完成明确指定且已到期的房间。
                let result = if record.payload.is_empty() {
                    dtnext_rules::complete_upgrade_room(
                        state,
                        package.map(|pkg| pkg.as_ref()),
                        record.ts,
                    )
                } else {
                    let Some(payload) = record_payload(record) else {
                        return;
                    };
                    let (Some(2), Some(slot), Some(level)) = (
                        payload.get("version").and_then(serde_json::Value::as_i64),
                        payload
                            .get("roomSlotId")
                            .and_then(serde_json::Value::as_str),
                        payload
                            .get("targetLevel")
                            .and_then(serde_json::Value::as_i64),
                    ) else {
                        tracing::warn!(seq=record.seq, uid=%record.uid, "invalid completeUpgradeRoom payload; skipping");
                        return;
                    };
                    dtnext_rules::construction::complete_upgrade_room_targeted(
                        state,
                        package.map(|pkg| pkg.as_ref()),
                        slot,
                        level,
                        record.ts,
                    )
                };
                match result {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay completeUpgradeRoom failed; skipping"
                    ),
                }
            }
            OP_DEGRADE_ROOM => {
                let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay degradeRoom payload is not json; skipping"
                        );
                        return;
                    }
                };
                let room_slot_id = payload
                    .get("roomSlotId")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                if room_slot_id.is_empty() {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay degradeRoom skipped: missing roomSlotId"
                    );
                    return;
                }
                match dtnext_rules::degrade_room(
                    state,
                    package.map(|pkg| pkg.as_ref()),
                    room_slot_id,
                ) {
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay degradeRoom failed; skipping (original request did not apply)"
                    ),
                }
            }
            op => tracing::warn!(
                seq = record.seq,
                op,
                uid = %record.uid,
                "unknown wal op ignored during replay"
            ),
        }
    }
}

/// 从 WAL payload 的奖励数组还原奖励定义（battleFinish 重放用）。
fn payload_reward_list(value: Option<&serde_json::Value>) -> Vec<dtnext_rules::RewardBundle> {
    value
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| {
                    Some(dtnext_rules::RewardBundle::new(
                        item.get("id")?.as_str()?,
                        item.get("count")?.as_i64()?,
                        item.get("type")?.as_str()?,
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 反解 WAL payload 为 JSON（非法时记日志并返回 None，调用方跳过这条记录）。
fn record_payload(record: &Record) -> Option<serde_json::Value> {
    match serde_json::from_slice::<serde_json::Value>(&record.payload) {
        Ok(payload) => Some(payload),
        Err(err) => {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay payload is not json; skipping"
            );
            None
        }
    }
}
/// 重放一条会客室/线索记录：与实时执行走同一套规则函数。
///
/// 线索 id 的随机部分由 (uid, now, 库存) 确定性推出，重放同一 now 得到同一张线索。
fn replay_clue(
    state: &mut PlayerState,
    clue: &ClueConstants,
    op: &ClueOp,
    now: i64,
    package: Option<&Package>,
) -> Result<(), RuleError> {
    match op {
        ClueOp::Daily => {
            dtnext_rules::get_daily_clue(state, clue, now)?;
        }
        ClueOp::Send { clue_id, friend_id } => {
            dtnext_rules::send_clue(state, clue, package, clue_id, friend_id, now)?;
        }
        ClueOp::SendAuto => {
            dtnext_rules::send_clue_auto(state, clue, now)?;
        }
        ClueOp::Receive { clue_ids } => {
            dtnext_rules::receive_clue_to_stock(state, clue, clue_ids)?;
        }
        ClueOp::PutBoard { clue_id } => {
            dtnext_rules::put_clue_to_the_board(state, clue_id)?;
        }
        ClueOp::PutBoardAuto => {
            dtnext_rules::put_clue_to_the_board_auto(state)?;
        }
        ClueOp::TakeBoard { ty } => {
            dtnext_rules::take_clue_from_board(state, ty)?;
        }
        ClueOp::DeleteOwn { clue_id } => {
            dtnext_rules::delete_own_clue(state, clue, clue_id)?;
        }
        ClueOp::DeleteReceive { clue_id } => {
            dtnext_rules::delete_receive_clue(state, clue_id)?;
        }
        ClueOp::Box => {
            dtnext_rules::get_clue_box(state, clue, now)?;
        }
        ClueOp::MeetingReward => {
            dtnext_rules::get_meetingroom_reward(state)?;
        }
        ClueOp::BoardContent => {
            dtnext_rules::get_message_board_content(state, now)?;
        }
        ClueOp::ConfirmBoardReward => {
            dtnext_rules::confirm_message_board_reward(state, now)?;
        }
        ClueOp::StartInfoShare => {
            dtnext_rules::start_info_share(state, package, now)?;
        }
        ClueOp::InfoShareReward { friend_count } => {
            dtnext_rules::get_info_share_reward(state, package, now, *friend_count)?;
        }
    }
    Ok(())
}

/// 重放一次加工站合成：与实时执行走同一套 plan/apply，随机种子由 WAL 记录推出。
fn replay_workshop_synthesis(
    state: &mut PlayerState,
    formulas: &HashMap<String, WorkshopFormula>,
    bonus: &HashMap<String, Vec<String>>,
    items: &dtnext_rules::ItemCatalog,
    char_names: &dtnext_rules::CharNameIndex,
    package: &Package,
    now: i64,
    formula_id: &str,
    times: i64,
    rng: &mut impl dtnext_rules::WorkshopRng,
) -> std::result::Result<(), anyhow::Error> {
    match dtnext_rules::plan_workshop_synthesis(
        state, formulas, bonus, items, char_names, package, formula_id, times, rng,
    )? {
        Some(plan) => {
            dtnext_rules::apply_workshop_synthesis(state, &plan)?;
            // 任务事件：与实时路径同口径（重放必须复演，否则 WAL 对拍不一致）。
            let produced = plan.item_count.saturating_mul(plan.applied);
            if produced > 0 {
                let _ = dtnext_rules::mission_on_workshop_synthesis(
                    state,
                    package,
                    &plan.item_id,
                    produced,
                );
            }
            if !plan.bonus.is_empty() {
                let _ = dtnext_rules::mission_on_workshop_ex_bonus(state, package);
            }
            if plan.applied > 0 {
                dtnext_rules::medal_progress::settle_event_counter_medals(
                    state,
                    package,
                    now,
                    "BuildingWorkshopSynthesisGroupByID",
                )?;
            }
        }
        None => {}
    }
    Ok(())
}
