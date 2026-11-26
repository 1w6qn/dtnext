use std::io;

use serde_json::Value;

use super::{
    battle_protocol::*,
    codec::{self, ChessPosition, Frame, RoundEnemyInfo, SceneInfo},
    team_protocol::{self as team, connection_state, player_state, team_state},
};

pub(super) fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

pub(super) fn number(value: &Value, key: &str) -> i64 {
    value[key].as_i64().unwrap_or(0)
}

fn values(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_object().into_iter().flat_map(|rows| rows.values())
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn strings(value: &Value) -> Vec<&str> {
    list(value).filter_map(Value::as_str).collect()
}

fn player_card(view: &Value) -> PlayerCard<'_> {
    let profile = &view["profile"];
    let avatar = &profile["avatar"];
    let avatar_type = match string(avatar, "type") {
        name @ ("NONE" | "ASSISTANT" | "ICON" | "DEFAULT") => name,
        _ => "NONE",
    };
    let skin = &profile["skin"];
    let name_card_skin = string(skin, "selected");
    PlayerCard {
        nick_name: string(profile, "nickName"),
        nick_number: string(profile, "nickNumber"),
        avatar_type,
        avatar_id: string(avatar, "id"),
        secretary: string(profile, "secretary"),
        secretary_skin_id: string(profile, "secretarySkinId"),
        secretary_skin_special: profile["secretarySkinSp"] == true,
        level: number(profile, "level") as i32,
        name_card_skin,
        name_card_template: number(&skin["tmpl"], name_card_skin) as u8,
    }
}

pub(super) fn team_status(view: &Value) -> io::Result<Frame> {
    let (state, player) = match string(view, "phase") {
        "briefing" => (team_state::INFO_SHOW, player_state::INFO_NOT_CONFIRM),
        "strategy" => (
            team_state::STRATEGY_CHOOSE,
            player_state::STRATEGY_NOT_CHOOSE,
        ),
        "diy" => (team_state::DIY_CHOOSE, player_state::DIY_NOT_CHOOSE),
        "finished" => (team_state::END, player_state::IN_SETTLE_RESULT),
        _ => (team_state::IN_BATTLE, player_state::IN_BATTLE),
    };
    let uid = string(view, "uid");
    let scene = &view["scene"];
    let card = player_card(view);
    let deadline = number(view, "deadline");
    let band = string(view, "bandId");
    let status = team::TeamStatus {
        team_state_end_ts: deadline,
        state,
        match_flag: view["matchFlag"] == true,
        mode_range: number(view, "modeRange") as i8,
        mode_id: string(view, "modeId"),
        owner_uid: uid,
        monster_keys: strings(&view["enemyTypes"]),
        boss_id: string(view, "bossId"),
        players: vec![team::PlayerStatus {
            uid,
            nick_name: card.nick_name,
            nick_number: card.nick_number,
            avatar_type: card.avatar_type,
            avatar_id: card.avatar_id,
            secretary: card.secretary,
            secretary_skin_id: card.secretary_skin_id,
            secretary_skin_sp: card.secretary_skin_special,
            name_card_skin_id: card.name_card_skin,
            name_card_skin_template: card.name_card_template as i8,
            title: Vec::new(),
            strategy: band,
            level: card.level,
            state: player,
            connection_state: connection_state::ONLINE,
            joint_ts: number(view, "startTs") as i32,
            medal_count: 0,
            gs_channel: 0,
            current_option_id: 0,
            banned_options: Vec::new(),
            diy_chess_identifiers: list(&view["diy"])
                .filter_map(Value::as_i64)
                .map(|id| id as i16)
                .collect(),
        }],
        scene: SceneInfo {
            scene_id: string(scene, "sceneId"),
            address: string(scene, "address"),
            token: string(scene, "token"),
        },
        strategy_decision_brief: team::StrategyDecisionBrief {
            round_finish_ts: deadline,
            can_skip: false,
            current_uid: uid,
            choices: vec![team::StrategyChoice {
                uid,
                strategy: band,
                pass_count: 0,
            }],
        },
        stage_id: string(view, "stageId"),
    };
    Ok(Frame {
        message_id: team::message_id::STATUS_DN,
        body: status.encode()?,
    })
}

pub(super) enum BattleProjection {
    Initial,
    Phase,
    Preparation,
    Position,
    Purchase(i32),
}

pub(super) fn battle_status(view: &Value, kind: BattleProjection) -> io::Result<Frame> {
    let (phase, state) = match string(view, "phase") {
        "loading" => (ScenePhase::Loading, PlayerState::LoadingNotReady),
        "preparation" => (ScenePhase::Preparation, PlayerState::PreparationNotReady),
        "battle" if !view["boss"].is_null() => {
            (ScenePhase::BossBattle, PlayerState::BattleNotComplete)
        }
        "battle" => (ScenePhase::Battle, PlayerState::BattleNotComplete),
        "paused" => (ScenePhase::Pause, PlayerState::PreparationNotReady),
        "finished" => (ScenePhase::Settle, PlayerState::BattleComplete),
        _ => return Err(io::Error::other("invalid AutoChess battle phase")),
    };
    let economy = &view["economy"];
    let round = number(view, "round") as u8;
    let hp = number(view, "hp") as i16;
    let shop_level = number(economy, "shopLevel") as u8;
    let special = economy["specialGoods"]
        .as_object()
        .is_some_and(|goods| !goods.is_empty());
    let goods = values(&economy[if special { "specialGoods" } else { "goods" }])
        .map(|value| StoreGood {
            slot_id: number(value, "slotId") as u8,
            price: number(value, "price") as u8,
            chess_identifier: number(value, "chessIdentifier") as i16,
            frozen: value["isFrozen"] == true,
        })
        .collect::<Vec<_>>();
    let equipment_ids: Vec<Vec<i32>> = values(&economy["characters"])
        .map(|character| {
            list(&character["equipInstIds"])
                .filter_map(Value::as_i64)
                .map(|id| id as i32)
                .collect()
        })
        .collect();
    let characters: Vec<_> = values(&economy["characters"])
        .zip(&equipment_ids)
        .map(|(value, equipment_ids)| CharacterChess {
            instance_id: number(value, "instId") as i32,
            equipment_ids,
            chess_identifier: number(value, "chessIdentifier") as i16,
            bond_max_add: 0,
            sell_price: number(value, "soldPrice") as u8,
        })
        .collect();
    let equipment: Vec<_> = values(&economy["equipment"])
        .map(|value| ItemChess {
            instance_id: number(value, "instId") as i32,
            chess_identifier: number(value, "chessIdentifier") as i16,
        })
        .collect();
    let positions: Vec<_> = values(&economy["positions"])
        .map(|value| ChessPosition {
            instance_id: number(value, "instId") as i32,
            position: number(value, "position") as i32,
            direction: number(value, "direction") as u8,
            chess_type: number(value, "chessType") as u8,
        })
        .collect();
    let board_bonds: Vec<_> = values(&economy["bonds"])
        .map(|bond| ChessBond {
            active: bond["isActive"] == true,
            persistent_stacks: number(bond, "stackPersistCnt") as i16,
            temporary_stacks: number(bond, "stackTmpCnt") as i16,
            bond_identifier: number(bond, "bondIdentifier") as u8,
            character_count: number(bond, "charCnt") as u8,
        })
        .collect();
    let preparation = PreparationStatus {
        hp,
        round,
        store: Store {
            level: shop_level,
            coin: number(economy, "coin") as u8,
            upgrade_price: number(economy, "upgradePrice") as u8,
            refresh_price: number(economy, "refreshPrice") as u8,
            goods_type: u8::from(special),
            special_refresh: special,
            goods: &goods,
            refresh_sequence: number(economy, "refreshSeq") as u8,
            ..Store::default()
        },
        characters: &characters,
        equipment: &equipment,
        positions: &positions,
        bonds: &board_bonds,
        max_deployment: number(view, "maxDeployment") as u8,
        ..PreparationStatus::default()
    };
    let message = |message_id, body| Ok(Frame { message_id, body });
    match kind {
        BattleProjection::Preparation => {
            return message(
                codec::message_id::BATTLE_PREPARATION_STATUS_DN,
                preparation.encode()?,
            )
        }
        BattleProjection::Position => {
            return message(
                codec::message_id::BATTLE_CHANGE_POSITION_DN,
                BoardStatus {
                    player_index: 0,
                    positions: &positions,
                    bonds: &board_bonds,
                }
                .encode()?,
            );
        }
        BattleProjection::Purchase(id) => {
            return message(
                codec::message_id::BATTLE_SHOP_BUY_DN,
                PreparationStatus::encode_purchase_response(
                    id,
                    PurchaseResult::Success,
                    Some(&preparation),
                )?,
            );
        }
        _ => {}
    }
    let runtime = [RuntimePlayer {
        hp,
        shop_level,
        state,
        finished: phase == ScenePhase::Settle,
        ..RuntimePlayer::default()
    }];
    let enemy_plan: Vec<_> = list(&view["enemyPlan"])
        .map(|value| RoundEnemyInfo {
            enemy_type: number(value, "enemyType") as u8,
            enemy_key: string(value, "enemyKey"),
            action_index: number(value, "actionIndex") as u8,
            count: number(value, "count") as u8,
            round: number(value, "round") as u8,
        })
        .collect();
    let mut next_id = 1_i32;
    let round_ids: Vec<Vec<i32>> = enemy_plan
        .iter()
        .filter(|enemy| enemy.round == round)
        .map(|enemy| {
            let start = next_id;
            next_id += i32::from(enemy.count);
            (start..next_id).collect()
        })
        .collect();
    let enemies: Vec<_> = enemy_plan
        .iter()
        .filter(|enemy| enemy.round == round)
        .zip(&round_ids)
        .map(|(enemy, ids)| BattleEnemy {
            enemy_id: enemy.enemy_key,
            action_index: enemy.action_index as i8,
            effect_instance_id: 0,
            instance_ids: ids,
        })
        .collect();
    let self_battle = SelfBattle {
        player_index: 0,
        enemies: &enemies,
    };
    let boss_id = string(&view["current"], "bossId");
    let boss_round = BossRound {
        hidden: !boss_id.is_empty() && boss_id == string(view, "hiddenBossId"),
        boss_id,
        hp,
        groups: &[BossGroup {
            group: 1,
            players: &[0],
        }],
    };
    let boss_enemies: Vec<_> = enemies
        .iter()
        .cloned()
        .map(|enemy| BossEnemy { group: 1, enemy })
        .collect();
    let boss_battle = BossBattle {
        group: 1,
        hp: number(view, "bossHp") as i32,
        enemy_count: (next_id - 1).min(i32::from(i16::MAX)) as i16,
        enemies: &boss_enemies,
        players: &[BattleDeployment {
            player_index: 0,
            characters: &characters,
            equipment: &equipment,
            positions: &positions,
            bonds: &board_bonds,
            ..BattleDeployment::default()
        }],
    };
    let records: Vec<_> = list(&view["bossRecord"])
        .map(|value| BossSettleRecord {
            boss_id: string(value, "bossId"),
            dead: true,
            hidden: value["isHiddenBoss"] == true,
        })
        .collect();
    let settle = SettleStatus {
        success: number(view, "gameCode") == 3,
        boss_records: &records,
    };
    let scene = SceneStatus {
        observer_index: -1,
        phase,
        round,
        deadline: number(view, "deadline"),
        players: &runtime,
        round_enemies: &enemy_plan,
        preparation: (phase != ScenePhase::Loading).then_some(&preparation),
        boss_round: (!boss_id.is_empty()).then_some(&boss_round),
        self_battle: (phase == ScenePhase::Battle).then_some(&self_battle),
        boss_battle: (phase == ScenePhase::BossBattle).then_some(&boss_battle),
        settle: (phase == ScenePhase::Settle).then_some(&settle),
        ..SceneStatus::default()
    };
    if matches!(kind, BattleProjection::Phase) {
        return message(codec::message_id::BATTLE_CHANGE_STATUS_DN, scene.encode()?);
    }
    let bonds: Vec<_> = values(&view["squad"])
        .map(|value| strings(&value["bonds"]))
        .collect();
    let squad: Vec<_> = values(&view["squad"])
        .zip(&bonds)
        .map(|(value, bonds)| SquadSlot {
            chess_id: string(value, "chessId"),
            char_id: string(value, "charId"),
            template_id: string(value, "tmplId"),
            cultivate_effect_id: string(value, "cultivateEffect"),
            current_equip: string(value, "currentEquip"),
            skin_id: string(value, "skin"),
            chess_type: number(value, "type") as u8,
            potential_rank: number(value, "potentialRank") as i8,
            skill_index: number(value, "skillIndex") as i8,
            bonds,
            banned: false,
        })
        .collect();
    let players = [StaticPlayer {
        uid: string(view, "uid"),
        index: 0,
        squad: &squad,
        band_id: string(view, "bandId"),
        card: player_card(view),
        skin_id: string(view, "skinId"),
        banned_units: &[],
    }];
    let snapshot = BattleSnapshot {
        mode_id: string(view, "modeId"),
        stage_id: string(view, "stageId"),
        boss_id: string(view, "bossId"),
        hidden_boss_id: string(view, "hiddenBossId"),
        stage_seed: number(view, "stageSeed") as i32,
        player_index: 0,
        banned_bonds: &[],
        players: &players,
        scene: &scene,
        enemy_types: &strings(&view["enemyTypes"]),
    };
    message(
        codec::message_id::BATTLE_ALL_STATE_SYNC_DN,
        snapshot.encode()?,
    )
}
