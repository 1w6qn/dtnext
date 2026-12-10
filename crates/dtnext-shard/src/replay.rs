//! 按 WAL 操作重建玩家状态。
//!
//! 该模块只解释已持久化记录；实时请求的提交策略仍由分片工作线程负责。

use super::*;
use anyhow::Context as _;
use dtnext_store::wal::Record;
use crate::persist::OP_PAY_CONFIRM;
use crate::resources::ShardResources;

mod building;
mod shop;
mod rlv2;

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
        dtnext_rules::unlock_equipment(
            state,
            Some(&**package),
            record.ts,
            char_inst_id,
            template_id,
            equip_id,
        )
    } else if upgrade {
        let target_level = payload
            .get("targetLevel")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        dtnext_rules::upgrade_equipment(
            state,
            Some(&**package),
            record.ts,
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
fn replay_gacha_record(
    package: Option<&Arc<Package>>,
    gacha: Option<&dtnext_rules::GachaTables>,
    state: &mut PlayerState,
    record: &Record,
) -> anyhow::Result<()> {
    let package = package.context("gacha WAL requires a content package")?;
    let mut prepared = state.fork();
    let result = if matches!(record.op, OP_GACHA_ADVANCED | OP_GACHA_TEN_ADVANCED) {
        advanced_gacha::replay(&mut prepared, package, gacha, record)
    } else {
        let payload = read_payload(record)?;
        replay_recruit_or_pool(&mut prepared, package, gacha, record, payload)
    };
    result?;
    *state = prepared;
    Ok(())
}

fn replay_recruit_or_pool(
    prepared: &mut PlayerState,
    package: &Package,
    gacha: Option<&dtnext_rules::GachaTables>,
    record: &Record,
    payload: serde_json::Value,
) -> Result<(), dtnext_rules::RuleError> {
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
    let tags = integers("tags");
    match record.op {
        OP_RECRUIT_SYNC => dtnext_rules::sync_normal_gacha(prepared, record.ts).map(|_| ()),
        OP_RECRUIT_CANCEL => dtnext_rules::cancel_normal_gacha(
            prepared,
            package,
            record.ts,
            slot,
            0,
            Some(&tags),
        )
        .map(|_| ()),
        OP_RECRUIT_BUY_SLOT => {
            dtnext_rules::buy_recruit_slot(prepared, package, slot, 0, Some(&tags)).map(|_| ())
        }
        OP_RECRUIT_NORMAL => {
            let start = serde_json::from_value::<dtnext_rules::recruit::RecruitStartRecord>(payload.clone())
                .map_err(|error| dtnext_rules::RuleError::bad_request(format!("invalid normalGacha WAL payload: {error}")))?;
            dtnext_rules::normal_gacha(
                prepared,
                package,
                record.ts,
                slot,
                &integers("tagList"),
                payload.get("duration").and_then(serde_json::Value::as_i64).unwrap_or_default(),
                0,
                Some(&start),
            ).map(|_| ())
        }
        OP_RECRUIT_BOOST => {
            dtnext_rules::boost_normal_gacha(prepared, record.ts, slot).map(|_| ())
        }
        OP_RECRUIT_FINISH => {
            let outcome = dtnext_rules::FinishRecord {
                char_id: payload
                    .get("charId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                filter_tags: integers("filterTags"),
                tags,
            };
            dtnext_rules::finish_normal_gacha(
                prepared,
                package,
                record.ts,
                slot,
                0,
                Some(&outcome),
            )
            .map(|_| ())
        }
        OP_RECRUIT_REFRESH_TAGS => {
            let outcome = serde_json::from_value(payload)
                .map_err(|error| dtnext_rules::RuleError::bad_request(format!("invalid refreshTags WAL payload: {error}")))?;
            dtnext_rules::recruit::refresh_normal_tags_at(
                prepared,
                package,
                slot,
                record.ts,
                0,
                Some(&outcome),
            )
            .map(|_| ())
        }
        OP_GACHA_CHOOSE_POOL_UP => {
            dtnext_rules::gacha::replay_pool_up(
                gacha,
                package,
                prepared,
                pool,
                payload
                    .get("chooseChar")
                    .unwrap_or(&serde_json::Value::Null),
                record.ts,
            )
            .map(|_| ())
        }
        OP_GACHA_FREE_CHAR => {
            dtnext_rules::gacha::claim_free_char_v4(
                prepared, package, gacha, record.ts, pool,
            )
            .map(|_| ())
        }
        _ => unreachable!(),
    }
}

/// 重放一条 WAL 记录到玩家状态。
///
/// 分区收据和已校验操作失败时保留待重放记录；先写入再校验的旧操作保留空操作语义。
/// 同一玩家的日志按序调用 `apply`，该上下文中的规则资源始终只读。
#[derive(Clone, Copy)]
pub(super) struct Context<'a> {
    resources: &'a ShardResources,
}

impl<'a> Context<'a> {
    pub(super) fn from_resources(resources: &'a ShardResources) -> Self {
        Self { resources }
    }

    pub(super) fn package(&self) -> Option<&'a Arc<Package>> {
        self.resources.package.as_ref()
    }

    pub(super) fn apply(&self, state: &mut PlayerState, record: &Record) -> anyhow::Result<()> {
        if building::apply(self, state, record)? {
            return Ok(());
        }
        if let Some(receipt) = shop::Receipt::for_op(record.op) {
            return receipt.apply(state, record);
        }
        let package = self.package();
        if record.op == persist::OP_APRIL_FOOL_COMMIT {
            return april_fool::replay(state, &read_payload(record)?);
        }
        if record.op == persist::OP_GALLERY_COMMIT {
            return gallery::replay(state, &read_payload(record)?);
        }
        if is_quest_commit(record.op) {
            let payload = read_payload(record)?;
            let parts = payload["partitions"].as_object().context("quest WAL missing partitions")?;
            return persist::apply_partitions(state, parts);
        }
        if record.op == persist::OP_UNLOCK_STAGE_FOG {
            return stage_fog::replay(state, &record.payload);
        }
        if record.op == persist::OP_RUNE_ARCHIVE_COMMIT {
            return rune::replay(state, &read_payload(record)?);
        }
        if let Some(kind) = persist::MedalRecord::for_op(record.op) {
            let payload = read_payload(record)?;
            let mut staged = PlayerWorker::new(state.fork(), package.cloned());
            let result = match kind {
                persist::MedalRecord::Reward => staged.medal_reward_response(
                    record.ts,
                    payload["medalId"].as_str().unwrap_or_default(),
                    payload["group"].as_str().unwrap_or_default(),
                    package.map(Arc::as_ref),
                ),
                persist::MedalRecord::Layout => staged.medal_set_custom_data_response(
                    payload["index"].as_str(), &payload["data"],
                ),
            };
            result.map_err(|error| anyhow::anyhow!("{error:?}"))?;
            *state = staged.player;
            return Ok(());
        }
        if record.op == persist::OP_GACHA_FRESH_ORIGIN {
            let proof = read_payload(record)?;
            anyhow::ensure!(
                proof["version"].as_i64() == Some(3) && proof["source"].as_str() == Some("minimal"),
                "invalid fresh gacha origin record",
            );
            let mut prepared = state.fork();
            dtnext_rules::gacha::initialize_fresh_gacha_pity(&mut prepared)?;
            if proof["onboarding"].as_bool() == Some(true) {
                dtnext_rules::onboarding::mark_new(&mut prepared)?;
            }
            *state = prepared;
            return Ok(());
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
            return replay_gacha_record(package, self.resources.gacha.as_deref(), state, record);
        }
        if is_story_review_commit(record.op) {
            let payload = read_payload(record)?;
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
            result?;
            *state = prepared;
            return Ok(());
        }
        if rlv2::is_op(record.op) {
            return rlv2::apply(self, state, record);
        }
        match record.op {
            persist::OP_USER_COMMIT_SPARSE => {
                crate::partition_wal::replay(state, crate::partition_wal::decode(&record.payload)?)?;
            }
            persist::OP_USER_COMMIT_V2 | persist::OP_RETRO_REFRESH | persist::OP_SOCIAL_COMMIT => {
                let payload = read_payload(record)?;
                if record.op == persist::OP_SOCIAL_COMMIT {
                    anyhow::ensure!(payload["version"].as_i64() == Some(1), "unsupported social commit version");
                }
                if record.op == persist::OP_RETRO_REFRESH {
                    anyhow::ensure!(payload["retroVersion"].as_i64() == Some(1), "unsupported retro refresh WAL version");
                }
                let parts = payload["partitions"].as_object().context("partition commit WAL missing partitions")?;
                persist::apply_partitions(state, parts)?;
            }
            OP_TRAINING_GROUND_BATTLE_START => {
                let payload = read_payload(record)?;
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let battle_id = payload
                    .get("battleId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                dtnext_rules::training_ground_battle_start_replay(
                    state,
                    record.ts,
                    stage_id,
                    battle_id,
                    payload.get("loginTime").and_then(serde_json::Value::as_i64),
                )?;
            }
            OP_TRAINING_GROUND_BATTLE_FINISH => {
                let payload = read_payload(record)?;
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
                dtnext_rules::training_ground_battle_finish_replay(
                    state, record.ts, stage_id, first, &items,
                )?;
            }
            OP_CAMPAIGN_V2_BATTLE_START => {
                let payload = read_payload(record)?;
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
                    let package = package.context("campaign WAL requires a content package")?;
                    dtnext_rules::campaign::refresh(state, package, record.ts)?;
                }
                dtnext_rules::standard_battle_start_replay(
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
                )?;
                if let Some(provider) = payload
                    .get("providerUid")
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.is_empty())
                {
                    dtnext_rules::ext::ext_set(
                        state,
                        &["battle", "pendingBattle", "providerUid"],
                        serde_json::json!(provider),
                    )?;
                    if let Some(is_friend) = payload
                        .get("providerIsFriend")
                        .and_then(serde_json::Value::as_bool)
                    {
                        dtnext_rules::ext::ext_set(
                            state,
                            &["battle", "pendingBattle", "providerIsFriend"],
                            serde_json::json!(is_friend),
                        )?;
                    }
                }
                if let Some(kind) = payload
                    .get("campaignKind")
                    .and_then(serde_json::Value::as_i64)
                {
                    dtnext_rules::ext::ext_set(
                        state,
                        &["battle", "pendingBattle", "campaignKind"],
                        serde_json::json!(kind),
                    )?;
                }
            }
            OP_SET_DEFAULT_SKILL => {
                let payload = read_payload(record)?;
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
            OP_CHANGE_CHAR_SKIN => {
                let payload = read_payload(record)?;
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let Some(skin_id) = payload.get("skinId").and_then(serde_json::Value::as_str)
                else {
                    return Ok(());
                };
                let Some(package) = package else {
                    return Ok(());
                };
                if let Err(err) =
                    dtnext_rules::change_char_skin(state, Some(&**package), char_inst_id, skin_id)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay changeCharSkin failed; skipping");
                }
            }
            OP_CHANGE_CHAR_TEMPLATE => {
                let payload = read_payload(record)?;
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let Some(template_id) = payload
                    .get("templateId")
                    .and_then(serde_json::Value::as_str)
                else {
                    return Ok(());
                };
                let Some(package) = package else {
                    return Ok(());
                };
                let Some(mut candidate) = self.prepare_building_skill_scope(state, record, &payload) else {
                    return Ok(());
                };
                match player::apply_char_template(&mut candidate, Some(package), char_inst_id, template_id) {
                    Ok(_) => *state = candidate,
                    Err(err) => tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay changeCharTemplate failed; skipping"),
                }
            }
            OP_CHANGE_SKIN_SP_STATE => {
                let payload = read_payload(record)?;
                let Some(skin_id) = payload.get("skinId").and_then(serde_json::Value::as_str)
                else {
                    return Ok(());
                };
                let is_special = payload
                    .get("isSpecial")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let Some(package) = package else {
                    return Ok(());
                };
                if let Err(err) =
                    dtnext_rules::change_skin_sp_state(state, Some(&**package), skin_id, is_special)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay changeSkinSpState failed; skipping");
                }
            }
            OP_BOOST_POTENTIAL => {
                let payload = read_payload(record)?;
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let Some(item_id) = payload.get("itemId").and_then(serde_json::Value::as_str)
                else {
                    return Ok(());
                };
                let target_rank = payload
                    .get("targetRank")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let Some(package) = package else {
                    return Ok(());
                };
                if let Err(err) = dtnext_rules::boost_potential(
                    state,
                    Some(&**package),
                    record.ts,
                    char_inst_id,
                    item_id,
                    target_rank,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay boostPotential failed; skipping");
                }
            }
            OP_SET_CHAR_VOICE_LAN => {
                let payload = read_payload(record)?;
                let char_list: Vec<i64> = payload
                    .get("charList")
                    .and_then(serde_json::Value::as_array)
                    .map(|items| items.iter().filter_map(serde_json::Value::as_i64).collect())
                    .unwrap_or_default();
                let Some(voice_lan) = payload.get("voiceLan").and_then(serde_json::Value::as_str)
                else {
                    return Ok(());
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
                let payload = read_payload(record)?;
                let Some(voice_lan) = payload.get("voiceLan").and_then(serde_json::Value::as_str)
                else {
                    return Ok(());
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
                let payload = read_payload(record)?;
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
                let payload = read_payload(record)?;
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
                    return Ok(());
                };
                if let Err(err) = dtnext_rules::upgrade_char(
                    state,
                    Some(&**package),
                    record.ts,
                    char_inst_id,
                    &exp_mats,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay upgradeChar failed; skipping");
                }
            }
            OP_EVOLVE_CHAR => {
                let payload = read_payload(record)?;
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let dest_evolve_phase = payload
                    .get("destEvolvePhase")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let Some(package) = package else {
                    return Ok(());
                };
                if let Err(err) = dtnext_rules::evolve_char(
                    state,
                    Some(&**package),
                    record.ts,
                    char_inst_id,
                    dest_evolve_phase,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay evolveChar failed; skipping");
                }
            }
            OP_EVOLVE_CHAR_USE_ITEM => {
                let payload = read_payload(record)?;
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let Some(item_id) = payload.get("itemId").and_then(serde_json::Value::as_str)
                else {
                    return Ok(());
                };
                let inst_id = match payload.get("instId") {
                    None => None, // 旧 WAL 只从 inventory 扣券。
                    Some(serde_json::Value::String(id)) => Some(id.as_str()),
                    Some(_) => anyhow::bail!("invalid evolution voucher instance in WAL"),
                };
                let Some(package) = package else {
                    return Ok(());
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
                let payload = read_payload(record)?;
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(-1);
                let Some(item_id) = payload.get("itemId").and_then(serde_json::Value::as_str)
                else {
                    return Ok(());
                };
                let inst_id = match payload.get("instId") {
                    None => None,
                    Some(serde_json::Value::String(id)) => Some(id.as_str()),
                    Some(_) => anyhow::bail!("invalid level voucher instance in WAL"),
                };
                let Some(package) = package else {
                    return Ok(());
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
                let payload = read_payload(record)?;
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
                    return Ok(());
                };
                let inst_id = match payload.get("instId") {
                    None => None,
                    Some(serde_json::Value::String(id)) => Some(id.as_str()),
                    Some(_) => anyhow::bail!("invalid specialization voucher instance in WAL"),
                };
                let Some(package) = package else {
                    return Ok(());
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
                let payload = read_payload(record)?;
                let Some(theme_id) = payload.get("themeId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay homeThemeChange has no themeId; skipping");
                    return Ok(());
                };
                if let Err(err) =
                    dtnext_rules::set_home_theme(state, package.map(|value| &**value), theme_id)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay homeThemeChange failed; skipping");
                }
            }
            OP_SET_BACKGROUND => {
                let payload = read_payload(record)?;
                let Some(bg_id) = payload.get("bgId").and_then(serde_json::Value::as_str) else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay setBackground has no bgId; skipping");
                    return Ok(());
                };
                if let Err(err) =
                    dtnext_rules::set_background(state, package.map(|value| &**value), bg_id)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay setBackground failed; skipping");
                }
            }
            OP_SET_LOW_POWER => {
                let payload = read_payload(record)?;
                let new_value = payload
                    .get("newValue")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                if let Err(err) = dtnext_rules::set_low_power(state, new_value) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay setLowPower failed; skipping");
                }
            }
            OP_NPC_AUDIO_CHANGE_LAN => {
                let payload = read_payload(record)?;
                let Some(char_id) = payload.get("charId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay npcAudioChangeLan has no charId; skipping");
                    return Ok(());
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
                let payload = read_payload(record)?;
                let Some(inst_id) = payload.get("instId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay charRotationSetCurrent has no instId; skipping");
                    return Ok(());
                };
                // 旧记录在校验前落盘；当时没有 profile 的预设不会生效。
                if !state.get(&["charRotation", "preset", inst_id, "profile"])
                    .is_some_and(|value| value.is_string()) {
                    return Ok(());
                }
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
                let payload = read_payload(record)?;
                let Some(inst_id) = payload.get("instId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay charRotationDeletePreset has no instId; skipping");
                    return Ok(());
                };
                if let Err(err) = dtnext_rules::delete_preset(state, inst_id) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay charRotationDeletePreset failed; skipping");
                }
            }
            OP_CHAR_ROTATION_UPDATE_PRESET => {
                let payload = read_payload(record)?;
                let Some(inst_id) = payload.get("instId").and_then(serde_json::Value::as_str)
                else {
                    tracing::warn!(seq = record.seq, uid = %record.uid, "replay charRotationUpdatePreset has no instId; skipping");
                    return Ok(());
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
                let payload = read_payload(record)?;
                let Some(items) = payload.get("items").and_then(serde_json::Value::as_array) else {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        "replay mailGrantItems has no items; skipping"
                    );
                    return Ok(());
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
            OP_RESLOCK => {
                let payload = read_payload(record)?;
                let Some(kind) = payload
                    .get("op")
                    .and_then(serde_json::Value::as_str)
                    .and_then(dtnext_rules::ReslockKind::from_wire)
                else {
                    return Ok(());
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
                let mut prepared = state.fork();
                let result = dtnext_rules::apply_reslock(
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
                });
                if let Err(err) = result {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay reslock failed; skipping (original request did not apply)"
                    );
                }
            }
            OP_EDIT_NAME_CARD => {
                let payload = read_payload(record)?;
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
            OP_RETRO_UNLOCK_BLOCK => {
                let payload = read_payload(record)?;
                let package = package.context("WAL operation requires a content package")?;
                let retro_id = payload
                    .get("retroId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let mut prepared = state.fork();
                let result = dtnext_rules::unlock_retro_block(&mut prepared, package, record.ts, retro_id)
                    .map(|_| {
                        *state = prepared;
                    });
                result?;
            }
            OP_RETRO_TRAIL_REWARD => {
                let payload = read_payload(record)?;
                let package = package.context("WAL operation requires a content package")?;
                let retro_id = payload
                    .get("retroId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let reward_id = payload
                    .get("rewardId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let mut prepared = state.fork();
                let result = dtnext_rules::retro_trail_reward(
                    &mut prepared,
                    package,
                    record.ts,
                    retro_id,
                    reward_id,
                )
                .map(|items| {
                    *state = prepared;
                    items
                });
                result?;
            }
            OP_CAMPAIGN_BREAK_REWARD => {
                let payload = read_payload(record)?;
                let package = package.context("WAL operation requires a content package")?;
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let index_list: Vec<i64> = payload
                    .get("indexList")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| list.iter().filter_map(serde_json::Value::as_i64).collect())
                    .unwrap_or_default();
                let mut staged = state.fork();
                let result = dtnext_rules::break_reward(&mut staged, package, record.ts, stage_id, &index_list)
                    .map(|_| *state = staged);
                result?;
            }
            OP_CAMPAIGN_EX_MISSION_REWARD => {
                let payload = read_payload(record)?;
                let package = package.context("WAL operation requires a content package")?;
                let mission_id = payload
                    .get("missionId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let mut staged = state.fork();
                let result = dtnext_rules::ex_mission_reward(&mut staged, package, record.ts, mission_id)
                    .map(|_| *state = staged);
                result?;
            }
            OP_CAMPAIGN_BATTLE_SWEEP => {
                let payload = read_payload(record)?;
                let package = package.context("WAL operation requires a content package")?;
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let inst_id = payload.get("instId").and_then(serde_json::Value::as_i64);
                let mut staged = state.fork();
                let result = dtnext_rules::battle_sweep(
                    &mut staged, package, record.ts, stage_id, item_id, inst_id,
                )
                .map(|_| *state = staged);
                result?;
            }
            OP_INVITE_SWITCH_ACCEPT => {
                let payload = read_payload(record)?;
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
                dtnext_rules::switch_invite_accept(state, invite_type, invite_id, operate)?;
            }
            OP_TEMPLATE_TRAP_SET_SQUAD => {
                let payload = read_payload(record)?;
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
                let payload = read_payload(record)?;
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
                let payload = read_payload(record)?;
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
                let char_id = payload
                    .get("charId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                dtnext_rules::voucher_gacha(
                    state,
                    package.map(|value| &**value),
                    self.resources.voucher.as_deref(),
                    record.ts,
                    item_id,
                    inst_id,
                    char_id,
                )?;
            }
            OP_DEPOT_USE_CHAR_VOUCHER => {
                let payload = read_payload(record)?;
                let package = package.context("WAL operation requires a content package")?;
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
                let Some(char_id) = payload.get("charId").and_then(serde_json::Value::as_str)
                else {
                    return Ok(());
                };
                let picked = dtnext_rules::VoucherItem {
                    id: char_id.to_string(),
                    count: 1,
                    ty: "CHAR".to_string(),
                };
                let applied = dtnext_rules::depot::replay_char_voucher(
                    state, package, record.ts, item_id, inst_id, &picked,
                );
                applied?;
            }
            OP_DEPOT_USE_MATERIAL_VOUCHER => {
                let payload = read_payload(record)?;
                let package = package.context("WAL operation requires a content package")?;
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
                let picks: Option<Vec<dtnext_rules::VoucherItem>> = payload
                    .get("picks")
                    .and_then(serde_json::Value::as_array)
                    .and_then(|list| {
                        list.iter()
                            .map(|raw| {
                                Some(dtnext_rules::VoucherItem {
                                    id: raw.get("id")?.as_str()?.to_string(),
                                    count: raw.get("count")?.as_i64()?,
                                    ty: raw.get("type")?.as_str()?.to_string(),
                                })
                            })
                            .collect()
                    });
                let Some(picks) = picks else {
                    return Ok(());
                };
                let applied = dtnext_rules::depot::replay_material_voucher(
                    state, package, record.ts, item_id, inst_id, &picks,
                );
                applied?;
            }
            OP_DEPOT_USE_FULL_POTENTIAL => {
                let payload = read_payload(record)?;
                let item_id = payload
                    .get("itemId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let char_inst_id = payload
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64);
                if let Err(err) = dtnext_rules::use_full_potential(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    item_id,
                    char_inst_id,
                ) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay depot useFullPotentialItem failed; skipping"
                    );
                }
            }
            OP_DEPOT_USE_OPTION_VOUCHER => {
                let payload = read_payload(record)?;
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
                dtnext_rules::use_option_voucher(
                    state,
                    package.map(|value| &**value),
                    self.resources.voucher.as_deref(),
                    record.ts,
                    item_id,
                    inst_id,
                    voucher_count,
                    &choices,
                )?;
            }
            OP_SP_CHAR_MISSION_REWARD => {
                let payload = read_payload(record)?;
                let Some(package) = package else {
                    return Ok(());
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
                let payload = read_payload(record)?;
                let Some(package) = package else {
                    return Ok(());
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
                let payload = read_payload(record)?;
                let Some(key) = payload.get("key").and_then(serde_json::Value::as_str) else {
                    return Ok(());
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
            persist::OP_SET_CARD_SHOW_MEDAL_V2 => {
                let payload = read_payload(record)?;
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
                if let Err(err) = dtnext_rules::set_card_show_medal(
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
            op => anyhow::bail!("unknown WAL operation {op}"),
        }
        Ok(())
    }
}

fn is_quest_commit(op: u16) -> bool {
    matches!(op, OP_SQUAD_FORMATION
                | OP_CHANGE_SQUAD_NAME
                | OP_UNLOCK_HIDE_STAGE
                | OP_FINISH_STORY_STAGE
                | OP_GET_MAINLINE_CACHE
                | OP_GET_COW_LEVEL_REWARD
                | OP_GET_MAINLINE_RECORD_REWARDS
                | OP_QUEST_SAVE_REPLAY)
}

fn is_story_review_commit(op: u16) -> bool {
    matches!(op, OP_STORY_REVIEW_MARK_ACCE_KNOWN
                | OP_STORY_REVIEW_READ
                | OP_STORY_REVIEW_UNLOCK_BY_COIN
                | OP_STORY_REVIEW_REWARD_GROUP
                | OP_STORY_REVIEW_TRAIL_REWARD
                | OP_FINISH_STORY)
}

#[derive(Clone, Copy, Debug)]
enum PendingFormat {
    Retired,
    JsonVersion(&'static str, u64),
}

fn pending_format(op: u16) -> Option<PendingFormat> {
    use PendingFormat::{JsonVersion, Retired};

    Some(match op {
        3 | 170 | 280 | OP_PAY_CONFIRM | OP_RUNE_BATTLE_START | OP_RUNE_BATTLE_FINISH
        | OP_TEMPLATE_SHOP_GET | OP_USE_ITEM | OP_USE_ITEMS | OP_TEAM_COLLECTION_REWARD
        | OP_CHANGE_SECRETARY | OP_CHANGE_AVATAR | OP_CHANGE_RESUME | OP_BIND_NICK_NAME
        | OP_USE_RENAME_CARD | OP_BUY_AP | OP_EXCHANGE_DIAMOND_SHARD | OP_UPGRADE_SKILL
        | OP_RECAL_RUNE_BATTLE_START | OP_RECAL_RUNE_BATTLE_FINISH | OP_RECAL_RUNE_SEASON_REWARD
        | OP_CAMPAIGN_V2_BATTLE_FINISH | OP_CHAR_BUILD_ADDON_START | OP_CHAR_BUILD_ADDON_FINISH
        | OP_MEDAL_BATTLE_ACHIEVE | OP_EQUIP_MISSION_PROGRESS
        | persist::OP_SET_ASSIST_CHAR_LIST_V2 | persist::OP_RECEIVE_SOCIAL_POINT_V2
        | OP_SET_ASSIST_CHAR_LIST | OP_SET_CARD_SHOW_MEDAL | OP_RECEIVE_SOCIAL_POINT
        | OP_QUEST_BATTLE_START | OP_QUEST_BATTLE_FINISH | OP_SYNC_DATA | persist::OP_MISSION_PERIOD_REFRESH
        | OP_CONFIRM_MISSION | OP_CONFIRM_MISSION_LIST | OP_AUTO_CONFIRM_MISSIONS
        | OP_CONFIRM_MISSION_GROUP | OP_CONFIRM_MULTI_GROUP_MISSION_LIST | OP_EXCHANGE_MISSION_REWARDS => Retired,
        OP_GACHA_CHOOSE_POOL_UP => JsonVersion("gachaVersion", 2),
        OP_GACHA_FREE_CHAR => JsonVersion("gachaVersion", 4),
        OP_GACHA_ADVANCED | OP_GACHA_TEN_ADVANCED => JsonVersion("gachaVersion", advanced_gacha::VERSION),
        OP_RECRUIT_SYNC | OP_RECRUIT_CANCEL
        | OP_RECRUIT_BUY_SLOT | OP_RECRUIT_NORMAL | OP_RECRUIT_BOOST | OP_RECRUIT_FINISH
        | OP_RECRUIT_REFRESH_TAGS => JsonVersion("gachaVersion", 3),
        OP_RESLOCK => JsonVersion("reslockVersion", 2),
        OP_RETRO_UNLOCK_BLOCK | OP_RETRO_TRAIL_REWARD => JsonVersion("retroVersion", 2),
        OP_CAMPAIGN_BREAK_REWARD | OP_CAMPAIGN_EX_MISSION_REWARD | OP_CAMPAIGN_BATTLE_SWEEP => {
            JsonVersion("campaignVersion", 2)
        }
        OP_DEPOT_VOUCHER_GACHA | OP_DEPOT_USE_CHAR_VOUCHER | OP_DEPOT_USE_MATERIAL_VOUCHER
        | OP_DEPOT_USE_OPTION_VOUCHER => JsonVersion("depotVersion", 2),
        _ if is_quest_commit(op) => JsonVersion("questVersion", 2),
        _ if is_story_review_commit(op) => JsonVersion("storyReviewVersion", 2),
        OP_MEDAL_REWARD | OP_MEDAL_SET_CUSTOM => JsonVersion("missionMedalVersion", persist::MedalRecord::for_op(op)?.version()),
        _ => return building::pending_format(op).or_else(|| {
            shop::Receipt::for_op(op).map(shop::Receipt::pending_format)
        }),
    })
}

/// 只检查分片检查点和玩家基线之后仍需重放的记录。
pub(super) fn validate_pending_formats(
    records: impl IntoIterator<Item = anyhow::Result<Record>>,
) -> anyhow::Result<()> {
    let mut previous: Option<Record> = None;
    for record in records {
        let record = record?;
        if let Some(quest) = previous.as_ref().filter(|quest| overlaps_quest_counters(quest, &record)) {
            anyhow::bail!(
                "overlapping quest medal WAL for uid {} at seq {} and {}; restore a verified player checkpoint",
                record.uid, quest.seq, record.seq
            );
        }
        validate_pending_format(&record)?;
        previous = Some(record);
    }
    Ok(())
}
fn overlaps_quest_counters(quest: &Record, medal: &Record) -> bool {
    if medal.op != OP_MEDAL_BATTLE_ACHIEVE
        || quest.op != persist::OP_USER_COMMIT_V2
        || quest.seq.checked_add(1) != Some(medal.seq)
        || quest.ts != medal.ts
        || quest.uid != medal.uid
    {
        return false;
    }
    use serde_json::Value;
    let (Ok(commit), Ok(event)) = (
        dtnext_json::from_slice::<Value>(&quest.payload),
        dtnext_json::from_slice::<Value>(&medal.payload),
    ) else {
        return false;
    };
    if commit["operation"].as_u64() != Some(u64::from(OP_QUEST_BATTLE_FINISH)) {
        return false;
    }
    let Some(totals) = commit.pointer("/partitions/dnExt/medal/counters").and_then(Value::as_object)
    else {
        return false;
    };
    event["counters"].as_array().is_some_and(|counters| {
        counters.iter().any(|row| {
            let (Some(key), Some(increment)) = (row[0].as_str(), row[1].as_i64()) else {
                return false;
            };
            increment > 0 && totals.get(key).and_then(Value::as_i64).is_some_and(|total| total >= increment)
        })
    })
}

fn validate_pending_format(record: &Record) -> anyhow::Result<()> {
    let op = record.op;
    if op == persist::OP_USER_COMMIT_SPARSE {
        crate::partition_wal::decode(&record.payload)?;
        return Ok(());
    }
    let Some(format) = pending_format(op) else {
        return Ok(());
    };
    if let PendingFormat::JsonVersion(field, version) = format {
        if dtnext_json::from_slice::<serde_json::Value>(&record.payload)
            .ok()
            .and_then(|payload| payload.get(field).and_then(serde_json::Value::as_u64))
            == Some(version)
        {
            return Ok(());
        }
    }
    tracing::error!(
        uid = %record.uid, op, seq = record.seq, ?format,
        "retired WAL blocked recovery; replay and checkpoint with the previous server"
    );
    anyhow::bail!(
        "unsupported WAL format for op {op} at seq {}; replay and checkpoint with the previous server",
        record.seq
    );
}

fn read_payload(record: &Record) -> anyhow::Result<serde_json::Value> {
    dtnext_json::from_slice(&record.payload).context("invalid WAL JSON payload")
}

fn record_payload(record: &Record) -> Option<serde_json::Value> {
    match read_payload(record) {
        Ok(payload) => Some(payload),
        Err(err) => {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                op = record.op,
                "replay payload is not json; skipping"
            );
            None
        }
    }
}
