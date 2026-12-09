//! 集成战略 V2 WAL 重放。

use super::{read_payload, Context};
use anyhow::Context as _;
use crate::persist::OP_RLV2_COPPER;
use dtnext_store::wal::Record;
use crate::persist::{
    OP_RLV2_ACTIVE_RECRUIT_TICKET, OP_RLV2_BANK_PUT, OP_RLV2_BANK_WITHDRAW,
    OP_RLV2_BATTLE_FINISH, OP_RLV2_CHOOSE_BATTLE_REWARD, OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL,
    OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET, OP_RLV2_CHOOSE_INITIAL_RELIC, OP_RLV2_CLOSE_RECRUIT_TICKET,
    OP_RLV2_CONFIRM_PREDICT, OP_RLV2_CONFIRM_TRADER_RETURN, OP_RLV2_CONFIRM_ZONE_REWARD,
    OP_RLV2_CREATE_GAME, OP_RLV2_DICE_CHOICE, OP_RLV2_FINISH_BATTLE_REWARD, OP_RLV2_FINISH_EVENT,
    OP_RLV2_GAME_SETTLE, OP_RLV2_GIVE_UP_GAME,
    OP_RLV2_MOVE_AND_BATTLE_START, OP_RLV2_MOVE_TO,
    OP_RLV2_READ_ENDING_CHANGE, OP_RLV2_RECRUIT_CHAR, OP_RLV2_REFRESH_SHOP, OP_RLV2_REROLL_NODE,
    OP_RLV2_RECRUIT_ASSIST_CHAR, OP_RLV2_SELECT_CHOICE, OP_RLV2_SET_PINNED,
    OP_RLV2_SHOP_ACTION, OP_RLV2_SHOP_BATTLE_START, OP_RLV2_STASH_RECRUIT_TICKET,
    OP_RLV2_GRID_ZONE_EMPTY_STEP, OP_RLV2_GRID_ZONE_MOVE_AND_BATTLE_START,
    OP_RLV2_GRID_ZONE_MOVE_TO, OP_RLV2_GRID_ZONE_READ_STEP_ZERO,
    OP_RLV2_SCRAP_CHANGE_VEHICLE, OP_RLV2_SCRAP_DISCARD, OP_RLV2_SCRAP_IDENTIFY,
    OP_RLV2_SCRAP_SACRIFICE_CHOICE, OP_RLV2_EXPEDITION_CHOICE, OP_RLV2_CONFIRM_EXPEDITION_RETURN,
    OP_RLV2_SPECIAL_ZONE_LEAVE, OP_RLV2_UNLOCK_BUFF, OP_RLV2_USE_STASHED_TICKET,
    OP_RLV2_CLAIM_SAMPLES, OP_RLV2_PURCHASE_LEVELS, OP_RLV2_REFRESH_MONTH_MISSION,
    OP_RLV2_USE_TOTEM,
};
use dtnext_state::PlayerState;

pub(super) fn is_op(op: u16) -> bool {
    matches!(
        op,
        OP_RLV2_COPPER |
        OP_RLV2_CREATE_GAME..=OP_RLV2_GAME_SETTLE
            | OP_RLV2_SHOP_ACTION..=OP_RLV2_REROLL_NODE
            | OP_RLV2_RECRUIT_ASSIST_CHAR..=OP_RLV2_GRID_ZONE_READ_STEP_ZERO
            | OP_RLV2_SCRAP_CHANGE_VEHICLE
            | OP_RLV2_SCRAP_DISCARD
            | OP_RLV2_SCRAP_IDENTIFY
            | OP_RLV2_SCRAP_SACRIFICE_CHOICE
            | OP_RLV2_UNLOCK_BUFF | OP_RLV2_EXPEDITION_CHOICE | OP_RLV2_CONFIRM_EXPEDITION_RETURN
            | OP_RLV2_CLAIM_SAMPLES | OP_RLV2_PURCHASE_LEVELS | OP_RLV2_REFRESH_MONTH_MISSION
            | crate::persist::OP_RLV2_NODE_MISSION
            | OP_RLV2_USE_TOTEM
    )
}

pub(super) fn apply(context: &Context<'_>, state: &mut PlayerState, record: &Record) -> anyhow::Result<()> {
    let package = context.package();
    match record.op {
        OP_RLV2_COPPER => {
            let package = package.context("RLV2 WAL requires a content package")?;
            let payload = read_payload(record)?;
            let command = serde_json::from_value(payload)?;
            dtnext_rules::rlv2::copper_command(state, package, record.ts, &command)?;
        }
        crate::persist::OP_RLV2_NODE_MISSION => {
            let package = package.context("RLV2 WAL requires a content package")?;
            let payload = read_payload(record)?;
            let action = serde_json::from_value(payload["action"].clone())?;
            let mut candidate = state.fork();
            dtnext_rules::rlv2::node_mission(&mut candidate, package, record.ts, action)?;
            *state = candidate;
        }
        OP_RLV2_CREATE_GAME => {
            // 建局重放：用记录时间戳作 now（pending 里的确定性随机由此与实时一致），
            // 规则层整段重写 current，幂等。
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let pool_revision = match payload.get("blackstreamPoolRevision").cloned().map(serde_json::from_value).transpose() {
                Ok(revision) => revision.unwrap_or(dtnext_rules::rlv2::BlackstreamPoolRevision::Legacy),
                Err(error) => return Err(error).context("invalid blackstream pool revision"),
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
                blackstream_pool_revision: pool_revision,
            };
            // 无快照的旧记录始终按内置规则重放，不读取当前启动配置。
            let mut candidate = state.fork();
            let replay = (|| {
                if payload["failureRecordingRevision"].as_i64() == Some(1) {
                    dtnext_rules::ext::ext_set_i64(
                        &mut candidate,
                        &["rlv2", "failureRecordingRevision"],
                        1,
                    )?;
                }
                let config = payload
                    .get("mapConfigV1")
                    .map(|snapshot| {
                        dtnext_rules::rlv2::map::RunMapConfig::from_snapshot(&args.theme, snapshot)
                    })
                    .transpose()?;
                let pool_config = payload
                    .get("poolConfigV1")
                    .map(|snapshot| {
                        dtnext_rules::rlv2::pools::RunPoolConfig::from_snapshot(
                            &args.theme,
                            snapshot,
                        )
                    })
                    .transpose()?;
                dtnext_rules::rlv2::create_game(
                    &mut candidate,
                    package,
                    record.ts,
                    &args,
                    config.as_ref(),
                    pool_config.as_ref(),
                )
            })();
            replay?;
            *state = candidate;
        }
        OP_RLV2_CHOOSE_INITIAL_RELIC => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let select = payload
                .get("select")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            dtnext_rules::rlv2::choose_initial_relic(state, package, record.ts, select)?;
        }
        OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let select = payload
                .get("select")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            dtnext_rules::rlv2::choose_initial_recruit_set(state, package, record.ts, select)?;
        }
        OP_RLV2_GIVE_UP_GAME => {
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::give_up_game(state, package, record.ts)?;
        }
        OP_RLV2_FINISH_EVENT => {
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::finish_event(state, package, record.ts)?;
        }
        OP_RLV2_CONFIRM_PREDICT => {
            dtnext_rules::rlv2::confirm_predict(state)?;
        }
        OP_RLV2_USE_TOTEM => {
            let package = package.context("RLV2 WAL requires a content package")?;
            let payload = read_payload(record)?;
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct UseTotem {
                totem_index: Vec<String>,
                node_index: Vec<String>,
            }
            let args = serde_json::from_value::<UseTotem>(payload)?;
            let mut candidate = state.fork();
            dtnext_rules::rlv2::use_totem(
                &mut candidate, package, record.ts, &args.totem_index, &args.node_index,
            )?;
            *state = candidate;
        }
        OP_RLV2_MOVE_AND_BATTLE_START => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let to = payload
                .get("to")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            let replay = if to.is_null() {
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                dtnext_rules::rlv2::start_queued_battle(
                    state, package, record.ts, stage_id, &payload["squad"],
                )
                .map(|_| ())
            } else {
                dtnext_rules::rlv2::move_and_battle_start(state, package, record.ts, &to, &payload["squad"])
                    .map(|_| ())
            };
            replay?;
        }
        OP_RLV2_BATTLE_FINISH => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let outcome = dtnext_rules::rlv2::BattleOutcome {
                complete_state: payload
                    .get("completeState")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                kill_cnt: payload
                    .get("killCnt")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                leaked_enemies: payload.get("leakedEnemies").and_then(serde_json::Value::as_i64).unwrap_or(0),
                interrupt: payload
                    .get("interrupt")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                give_up: payload
                    .get("giveUp")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                deployments: serde_json::from_value(payload["deployments"].clone()).unwrap_or_default(),
                skill_triggers: serde_json::from_value(payload["skillTriggers"].clone()).unwrap_or_default(),
                enemy_kills: serde_json::from_value(payload["enemyKills"].clone()).unwrap_or_default(),
                radian_kill_event: payload["radianKillEvent"].as_i64().unwrap_or(0),
                jiyuan: serde_json::from_value(payload["jiyuan"].clone()).unwrap_or_default(),
                sky_snapshot: serde_json::from_value(payload["skySnapshot"].clone()).unwrap_or_default(),
                sky_counts: serde_json::from_value(payload["skyCounts"].clone()).unwrap_or_default(),
                blackstream_dog_exits: payload["blackstreamDogExits"].as_i64().unwrap_or(0),
                blackstream_ending_facts: payload["blackstreamEndingFacts"].as_i64().unwrap_or(0),
                blackstream_artifact_kills: payload["blackstreamArtifactKills"].as_i64().unwrap_or(0),
                blackstream_hp_left: payload["blackstreamHpLeft"].as_i64(),
                phantom: serde_json::from_value(payload["phantom"].clone()).unwrap_or_default(),
                sarkaz: serde_json::from_value(payload["sarkaz"].clone()).unwrap_or_default(),
                caerula_knight_lost: payload["caerulaKnightLost"].as_bool().unwrap_or(false),
                caerula_healing: payload["caerulaHealing"].as_i64().unwrap_or(0),
                caerula_drifter_escapes: payload["caerulaDrifterEscapes"].as_i64().unwrap_or(0),
                caerula_endbook_facts: payload["caerulaEndbookFacts"].as_u64()
                    .and_then(|value| u8::try_from(value).ok()).unwrap_or(0),
                caerula_relic_kills: payload["caerulaRelicKills"].as_i64().unwrap_or(0),
                sami_box_gold: payload["samiBoxGold"].as_i64().unwrap_or(0),
            };
            dtnext_rules::rlv2::battle_finish(state, package, record.ts, &outcome)?;
        }
        OP_RLV2_CHOOSE_BATTLE_REWARD => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::choose_battle_reward(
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
            )?;
        }
        OP_RLV2_FINISH_BATTLE_REWARD => {
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::finish_battle_reward(state, package, record.ts)?;
        }
        OP_RLV2_MOVE_TO => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let to = payload
                .get("to")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            dtnext_rules::rlv2::move_to(state, package, record.ts, &to)?;
        }
        OP_RLV2_SELECT_CHOICE => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let choice = payload
                .get("choice")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            dtnext_rules::rlv2::select_choice(state, package, record.ts, choice)?;
        }
        OP_RLV2_ACTIVE_RECRUIT_TICKET => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let id = payload
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            dtnext_rules::rlv2::active_recruit_ticket(state, package, record.ts, id)?;
        }
        OP_RLV2_RECRUIT_CHAR => {
            let payload = read_payload(record)?;
            let ticket_index = payload
                .get("ticketIndex")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let option_id = payload
                .get("optionId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::recruit_char(state, package, record.ts, ticket_index, option_id)?;
        }
        OP_RLV2_CLOSE_RECRUIT_TICKET => {
            let payload = read_payload(record)?;
            let id = payload
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            dtnext_rules::rlv2::close_recruit_ticket(state, id)?;
        }
        OP_RLV2_RECRUIT_ASSIST_CHAR => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let ticket_index = payload
                .get("ticketIndex")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let profession = payload
                .get("profession")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let assist_uid = payload
                .get("assistUid")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let assist_char_id = payload
                .get("assistCharId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            dtnext_rules::rlv2::recruit_assist_char(
                state,
                package,
                record.ts,
                ticket_index,
                profession,
                assist_uid,
                assist_char_id,
            )?;
        }
        OP_RLV2_STASH_RECRUIT_TICKET => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let index = payload
                .get("index")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            dtnext_rules::rlv2::stash_recruit_ticket(state, package, index)?;
        }
        OP_RLV2_USE_STASHED_TICKET => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let id = payload
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            dtnext_rules::rlv2::use_stashed_ticket(state, package, record.ts, id)?;
        }

        OP_RLV2_DICE_CHOICE => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let choice = payload
                .get("choice")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            dtnext_rules::rlv2::dice_choice(state, package, record.ts, choice)?;
        }
        OP_RLV2_GAME_SETTLE => {
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::settle::game_settle(state, package, record.ts)?;
        }
        OP_RLV2_SHOP_ACTION => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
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
            dtnext_rules::rlv2::shop_action(state, package, record.ts, &buy, &recycle, leave)?;
        }
        OP_RLV2_REFRESH_SHOP => {
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::refresh_shop(state, package, record.ts)?;
        }
        OP_RLV2_BANK_PUT => {
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::bank_put(state, package, record.ts)?;
        }
        OP_RLV2_BANK_WITHDRAW => {
            let package = package.context("RLV2 WAL requires a content package")?;
            let payload = read_payload(record)?;
            let count = payload["count"].as_i64();
            dtnext_rules::rlv2::bank_withdraw(state, package, count)?;
        }
        OP_RLV2_CONFIRM_TRADER_RETURN => {
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::confirm_trader_return(state, package, record.ts)?;
        }
        OP_RLV2_SHOP_BATTLE_START => {
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::shop_battle_start(state, package, record.ts)?;
        }
        OP_RLV2_READ_ENDING_CHANGE => {
            dtnext_rules::rlv2::read_ending_change(state)?;
        }
        OP_RLV2_SET_PINNED => {
            let package = package.context("RLV2 WAL requires a content package")?;
            let payload = read_payload(record)?;
            dtnext_rules::rlv2::set_pinned(state, package, payload["id"].as_str())?;
        }
        OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL => {
            let payload = read_payload(record)?;
            let select = payload["select"].as_str().context("RLV2 explore WAL missing select")?;
            dtnext_rules::rlv2::choose_initial_explore_tool(state, record.ts, select)?;
        }
        OP_RLV2_CONFIRM_ZONE_REWARD => {
            let payload = read_payload(record)?;
            let item_type = payload["itemType"].as_str().context("RLV2 zone WAL missing reward type")?;
            dtnext_rules::rlv2::confirm_zone_reward(state, item_type)?;
        }
        OP_RLV2_REROLL_NODE => {
            let package = package.context("RLV2 WAL requires a content package")?;
            let payload = read_payload(record)?;
            let node_index = payload["nodeIndex"].as_str().context("RLV2 reroll WAL missing node")?;
            dtnext_rules::rlv2::reroll_node(state, package, record.ts, node_index)?;
        }
        OP_RLV2_EXPEDITION_CHOICE => {
            let package = package.context("RLV2 WAL requires a content package")?;
            let payload = read_payload(record)?;
            let choice = payload.get("choice").and_then(serde_json::Value::as_str);
            let leave = payload.get("leave").and_then(serde_json::Value::as_bool).unwrap_or(false);
            let mut candidate = state.fork();
            dtnext_rules::rlv2::expedition_choice(&mut candidate, package, record.ts, choice, leave)?;
            *state = candidate;
        }
        OP_RLV2_CONFIRM_EXPEDITION_RETURN => {
            let package = package.context("RLV2 WAL requires a content package")?;
            let mut candidate = state.fork();
            dtnext_rules::rlv2::confirm_expedition_return(&mut candidate, package, record.ts)?;
            *state = candidate;
        }
        OP_RLV2_REFRESH_MONTH_MISSION => {
            let package = package.context("RLV2 WAL requires a content package")?;
            let payload = read_payload(record)?;
            let theme = payload["theme"].as_str().unwrap_or_default();
            let index = payload["index"].as_i64().unwrap_or(-1);
            dtnext_rules::rlv2::refresh_month_mission(state, package, record.ts, theme, index)?;
        }
        OP_RLV2_CLAIM_SAMPLES | OP_RLV2_PURCHASE_LEVELS => {
            let package = package.context("RLV2 WAL requires a content package")?;
            let payload = read_payload(record)?;
            let Some(theme) = payload["theme"].as_str() else { anyhow::bail!("invalid RLV2 WAL fields") };
            let result = if record.op == OP_RLV2_CLAIM_SAMPLES {
                let Some(ids) = payload["rewards"].as_array() else { anyhow::bail!("invalid RLV2 WAL fields") };
                let ids: Vec<_> = ids.iter().filter_map(serde_json::Value::as_str).map(str::to_owned).collect();
                dtnext_rules::rlv2::claim_samples(state, package, record.ts, theme, &ids)
            } else {
                let (Some(target), Some(cost)) = (payload["reward"].as_str(), payload["cost"].as_i64()) else { anyhow::bail!("invalid RLV2 WAL fields") };
                dtnext_rules::rlv2::purchase_levels(state, package, record.ts, theme, target, cost)
            };
            result?;
        }
        OP_RLV2_UNLOCK_BUFF => {
            let package = package.context("RLV2 WAL requires a content package")?;
            let payload = read_payload(record)?;
            let (Some(theme), Some(buff)) = (
                payload.get("theme").and_then(serde_json::Value::as_str),
                payload.get("buff").and_then(serde_json::Value::as_str),
            ) else {
                anyhow::bail!("invalid RLV2 WAL fields");
            };
            dtnext_rules::rlv2::unlock_buff(state, package, theme, buff, record.ts)?;
        }
        OP_RLV2_SCRAP_CHANGE_VEHICLE
        | OP_RLV2_SCRAP_DISCARD
        | OP_RLV2_SCRAP_IDENTIFY
        | OP_RLV2_SCRAP_SACRIFICE_CHOICE => {
            use dtnext_rules::rlv2;
            use serde_json::Value;

            let package = package.context("RLV2 WAL requires a content package")?;
            let payload = read_payload(record)?;
            let result = match record.op {
                OP_RLV2_SCRAP_CHANGE_VEHICLE => {
                    let inst_id = match payload.get("instId") {
                        Some(Value::Null) => None,
                        Some(Value::String(id)) => Some(id.as_str()),
                        _ => anyhow::bail!("invalid RLV2 WAL fields"),
                    };
                    rlv2::scrap_change_vehicle(state, package, inst_id).map(drop)
                }
                OP_RLV2_SCRAP_DISCARD => {
                    let Some(inst_id) = payload.get("instId").and_then(Value::as_str) else {
                        anyhow::bail!("invalid RLV2 WAL fields");
                    };
                    rlv2::scrap_discard(state, package, record.ts, inst_id).map(drop)
                }
                OP_RLV2_SCRAP_IDENTIFY => {
                    let Some(count) = payload.get("count").and_then(Value::as_i64) else {
                        anyhow::bail!("invalid RLV2 WAL fields");
                    };
                    rlv2::scrap_identify(state, package, record.ts, count).map(drop)
                }
                OP_RLV2_SCRAP_SACRIFICE_CHOICE => {
                    let choice = match payload.get("choice") {
                        Some(Value::Null) => None,
                        Some(Value::String(id)) => Some(id.as_str()),
                        _ => anyhow::bail!("invalid RLV2 WAL fields"),
                    };
                    let Some(leave) = payload.get("leave").and_then(Value::as_bool) else {
                        anyhow::bail!("invalid RLV2 WAL fields");
                    };
                    rlv2::scrap_sacrifice_choice(state, package, record.ts, choice, leave).map(drop)
                }
                _ => unreachable!(),
            };
            result?;
        }
        OP_RLV2_SPECIAL_ZONE_LEAVE => {
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::leave_special_zone(state, package, record.ts)?;
        }
        OP_RLV2_GRID_ZONE_MOVE_TO => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let route = payload
                .get("route")
                .cloned()
                .unwrap_or_else(|| serde_json::json!([]));
            dtnext_rules::rlv2::grid_move_to(state, package, record.ts, &route)?;
        }
        OP_RLV2_GRID_ZONE_MOVE_AND_BATTLE_START => {
            let payload = read_payload(record)?;
            let package = package.context("RLV2 WAL requires a content package")?;
            let route = payload
                .get("route")
                .cloned()
                .unwrap_or_else(|| serde_json::json!([]));
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let squad = payload
                .get("squad")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let battle_id = payload
                .get("battleId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            dtnext_rules::rlv2::grid_move_and_battle_start(
                state, package, record.ts, &route, stage_id, &squad, battle_id,
            )?;
        }
        OP_RLV2_GRID_ZONE_EMPTY_STEP => {
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::grid_empty_step(state, package, record.ts)?;
        }
        OP_RLV2_GRID_ZONE_READ_STEP_ZERO => {
            let package = package.context("RLV2 WAL requires a content package")?;
            dtnext_rules::rlv2::grid_read_step_zero(state, package, record.ts)?;
        }
        _ => anyhow::bail!("unknown RLV2 WAL operation {}", record.op),
    }
    Ok(())
}
