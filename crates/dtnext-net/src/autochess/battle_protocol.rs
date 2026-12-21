//! Native battle scene downlinks for 2.7.92 and the 2.7.71 season client.

use std::io;

use super::codec::{
    wire_records, BattleStepAction, CharacterBattleStatus, ChessPosition, RoundEnemyInfo, WriteField, Writer,
};

// Persistent room seats are zero-based. The regulation client reserves
// player ID zero; retain the season protocol and its existing wire layout.
fn wire_player_index(seat: u8, legacy_season: bool) -> u8 {
    if legacy_season || seat == u8::MAX { seat } else { seat.saturating_add(1) }
}

fn wire_signed_player_index(seat: i8, legacy_season: bool) -> i8 {
    if seat < 0 { seat } else { wire_player_index(seat as u8, legacy_season) as i8 }
}

pub(super) fn room_seat(player_index: u8, legacy_season: bool) -> i64 {
    if legacy_season || player_index == u8::MAX { i64::from(player_index) }
    else { i64::from(player_index) - 1 }
}

pub(super) const SCENE_END_QUIT: u8 = 7;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum ScenePhase {
    None = 0,
    #[default]
    Loading = 1,
    SpecialPreparation = 2,
    Preparation = 3,
    Battle = 4,
    HelpBattle = 5,
    BossBattle = 6,
    Settle = 7,
    End = 8,
    Pause = 9,
    BattleWaiting = 100,
    BossPreparationWaiting = 101,
    PreparationRestart = 102,
    SpecialPreparationRestart = 103,
    BossBattleRestart = 104,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum PlayerState {
    #[default]
    LoadingNotReady = 0,
    LoadingReady = 1,
    PreparationNotReady = 2,
    PreparationReady = 3,
    BattleNotComplete = 4,
    BattleComplete = 5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PurchaseResult {
    Success = 0,
    Failed = 1,
}

pub use super::team_protocol::BannedUnit;

wire_records! {
    #[derive(Debug, Clone)]
    struct BattleSnapshot<'a> {
        mode_id: &'a str,
        stage_id: &'a str,
        boss_id: &'a str,
        hidden_boss_id: &'a str,
        stage_seed: i32,
        #[seat] player_index: u8,
        banned_bonds: &'a [&'a str],
        players: &'a [StaticPlayer<'a>],
        scene: &'a SceneStatus<'a>,
        #[current] enemy_types: &'a [&'a str],
    }

    #[derive(Debug, Clone, Default)]
    struct StaticPlayer<'a> {
        uid: &'a str,
        #[signed_seat] index: i8,
        squad: &'a [SquadSlot<'a>],
        band_id: &'a str,
        card: PlayerCard<'a>,
        #[current] skin_id: &'a str,
        #[current] banned_units: Vec<BannedUnit<'a>>,
    }

    #[derive(Debug, Clone, Default)]
    struct PlayerCard<'a> {
        nick_name: &'a str,
        nick_number: &'a str,
        avatar_type: &'a str,
        avatar_id: &'a str,
        secretary: &'a str,
        secretary_skin_id: &'a str,
        secretary_skin_special: bool,
        level: i32,
        name_card_skin: &'a str,
        name_card_template: u8,
    }

    #[derive(Debug, Clone, Default)]
    struct SquadSlot<'a> {
        chess_id: &'a str,
        char_id: &'a str,
        #[current] template_id: &'a str,
        cultivate_effect_id: &'a str,
        current_equip: &'a str,
        skin_id: &'a str,
        chess_type: u8,
        potential_rank: i8,
        skill_index: i8,
        bonds: &'a [&'a str],
        #[current] banned: bool,
    }

    #[derive(Debug, Clone, Default)]
    struct RuntimePlayer {
        #[seat] player_index: u8,
        finished: bool,
        connection_state: u8,
        shop_level: u8,
        hp: i16,
        #[byte] state: PlayerState,
        #[current] streak: u8,
        #[current] hp_not_changed_streak: u8,
        #[current] hp_changed_streak: u8,
        #[current] boss_damage: i32,
    }

    #[derive(Debug, Clone, Default)]
    struct PreparationStatus<'a> {
        #[seat] player_index: u8,
        hp: i16,
        round: u8,
        store: Store<'a>,
        characters: &'a [CharacterChess<'a>],
        equipment: &'a [ItemChess],
        traps: &'a [ItemChess],
        positions: &'a [ChessPosition],
        bonds: &'a [ChessBond],
        self_choice: Option<SelfChoice<'a>>,
        max_deployment: u8,
        effect_enemies: &'a [EffectEnemy<'a>],
        gained_chess: &'a [ChessCount],
        coin_cost: u8,
        #[current] effect_progress: &'a [EffectProgress<'a>],
        #[current] effects: &'a [SpecialEffect<'a>],
        #[current] player_skill: PlayerSkill<'a>,
    }

    #[derive(Debug, Clone, Default)]
    struct Store<'a> {
        level: u8,
        coin: u8,
        upgrade_price: u8,
        refresh_price: u8,
        goods_type: u8,
        free_refreshes: i8,
        special_refresh: bool,
        goods: &'a [StoreGood],
        refresh_sequence: u8,
    }

    #[derive(Debug, Clone, Default)]
    struct StoreGood {
        slot_id: u8,
        price: u8,
        chess_identifier: i16,
        frozen: bool,
    }

    #[derive(Debug, Clone, Default)]
    struct CharacterChess<'a> {
        instance_id: i32,
        equipment_ids: &'a [i32],
        chess_identifier: i16,
        #[current] bond_max_add: i16,
        #[current] sell_price: u8,
    }

    #[derive(Debug, Clone, Default)]
    struct ItemChess {
        instance_id: i32,
        chess_identifier: i16,
    }

    #[derive(Debug, Clone, Default)]
    struct BoardStatus<'a> {
        #[seat] player_index: u8,
        positions: &'a [ChessPosition],
        bonds: &'a [ChessBond],
    }

    #[derive(Debug, Clone, Default)]
    struct SelfChoice<'a> {
        options: &'a [PreparationSlot<'a>],
        id: &'a str,
    }

    #[derive(Debug, Clone, Default)]
    struct SpecialPreparation<'a> {
        options: &'a [PreparationSlot<'a>],
        players: &'a [PreparationPick],
        id: &'a str,
        deadline: i64,
        queue_index: i8,
        #[current] cooperative: bool,
    }

    #[derive(Debug, Clone, Default)]
    struct PreparationSlot<'a> {
        unit_id: &'a str,
        slot_id: u8,
        price: u8,
    }

    #[derive(Debug, Clone, Default)]
    struct PreparationPick {
        #[seat] player_index: u8,
        choice: i8,
    }

    #[derive(Debug, Clone, Default)]
    struct EffectEnemy<'a> {
        effect_instance_id: i32,
        enemy_id: &'a str,
        count: u8,
        #[current] fixed_position: i32,
        #[current] coin: u8,
    }

    #[derive(Debug, Clone, Default)]
    struct ChessCount {
        chess_identifier: i16,
        count: u8,
    }

    #[derive(Debug, Clone, Default)]
    struct EffectProgress<'a> {
        instance_id: i32,
        instance_type: u8,
        tag: &'a str,
        values: Vec<i32>,
    }

    #[derive(Debug, Clone, Default)]
    struct SpecialEffect<'a> {
        id: &'a str,
        parameter: i32,
    }

    #[derive(Debug, Clone, Default)]
    struct PlayerSkill<'a> {
        id: &'a str,
        active: bool,
        cost: u8,
        used_count: u8,
        limit: u8,
        available_round: u8,
        unlock_progress: i32,
        unlock_target: i32,
    }

    #[derive(Debug, Clone, Default)]
    struct SelfBattle<'a> {
        #[current] #[seat] player_index: u8,
        enemies: &'a [BattleEnemy<'a>],
    }

    #[derive(Debug, Clone, Default)]
    struct BattleEnemy<'a> {
        enemy_id: &'a str,
        action_index: i8,
        #[current] effect_instance_id: i32,
        instance_ids: &'a [i32],
    }

    #[derive(Debug, Clone, Default)]
    struct HelpBattle<'a> {
        escaped_enemies: &'a [EscapedEnemy<'a>],
        players: &'a [HelpBattlePlayer<'a>],
    }

    #[derive(Debug, Clone, Default)]
    struct EscapedEnemy<'a> {
        #[seat] owner_index: u8,
        enemy_id: &'a str,
        instance_id: i32,
        token: bool,
        #[current] special: bool,
    }

    #[derive(Debug, Clone, Default)]
    struct BattleDeployment<'a> {
        #[seat] player_index: u8,
        characters: &'a [CharacterChess<'a>],
        equipment: &'a [ItemChess],
        traps: &'a [ItemChess],
        positions: &'a [ChessPosition],
        bonds: &'a [ChessBond],
    }

    #[derive(Debug, Clone, Default)]
    struct HelpBattlePlayer<'a> {
        deployment: BattleDeployment<'a>,
        character_statuses: &'a [CharacterBattleStatus],
    }

    #[derive(Debug, Clone, Default)]
    struct BossRound<'a> {
        hidden: bool,
        boss_id: &'a str,
        hp: i16,
        groups: &'a [BossGroup<'a>],
    }

    #[derive(Debug, Clone, Default)]
    struct BossBattle<'a> {
        group: u8,
        hp: i32,
        enemy_count: i16,
        enemies: &'a [BossEnemy<'a>],
        players: &'a [BattleDeployment<'a>],
    }

    #[derive(Debug, Clone, Default)]
    struct BossEnemy<'a> {
        group: u8,
        enemy: BattleEnemy<'a>,
    }

    #[derive(Debug, Clone, Default)]
    struct LastBattleResult {
        #[seat] player_index: u8,
        hp_cost: i16,
    }

    #[derive(Debug, Clone, Default)]
    struct SettleStatus<'a> {
        success: bool,
        boss_records: &'a [BossSettleRecord<'a>],
    }

    #[derive(Debug, Clone, Default)]
    struct BossSettleRecord<'a> {
        boss_id: &'a str,
        dead: bool,
        hidden: bool,
    }

    #[derive(Debug, Clone, Default)]
    struct BattleStep<'a> {
        sequence: i32,
        duration: i32,
        actions: &'a [BattleStepAction],
    }
}

#[derive(Debug, Clone, Default)]
pub struct SceneStatus<'a> {
    pub observer_index: i8,
    pub phase: ScenePhase,
    pub round: u8,
    pub deadline: i64,
    pub players: &'a [RuntimePlayer],
    pub round_enemies: &'a [RoundEnemyInfo<'a>],
    pub special_preparation: Option<&'a SpecialPreparation<'a>>,
    pub preparation: &'a [PreparationStatus<'a>],
    pub legacy_preparation_index: u8,
    pub boss_round: Option<&'a BossRound<'a>>,
    pub self_battle: Option<&'a SelfBattle<'a>>,
    pub help_battle: Option<&'a HelpBattle<'a>>,
    pub boss_battle: Option<&'a BossBattle<'a>>,
    pub last_results: &'a [LastBattleResult],
    pub settle: Option<&'a SettleStatus<'a>>,
    pub global_effects: &'a [SpecialEffect<'a>],
}

impl WriteField for SceneStatus<'_> {
    fn put(&self, out: &mut Writer, legacy: bool) -> io::Result<()> {
        out.write_i8(wire_signed_player_index(self.observer_index, legacy))
            .write_u8(self.phase as u8)
            .write_u8(self.round)
            .write_i64(self.deadline);
        self.players.put(out, legacy)?;
        self.round_enemies.put(out, legacy)?;
        self.special_preparation.put(out, legacy)?;
        if legacy {
            self.preparation.iter()
                .find(|detail| detail.player_index == self.legacy_preparation_index)
                .put(out, legacy)?;
        } else {
            self.preparation.put(out, legacy)?;
        }
        self.boss_round.put(out, legacy)?;
        self.self_battle.put(out, legacy)?;
        self.help_battle.put(out, legacy)?;
        self.boss_battle.put(out, legacy)?;
        if legacy {
            // 赛季协议没有可下发的全局效果实例。
            out.write_u16(0);
        }
        self.last_results.put(out, legacy)?;
        self.settle.put(out, legacy)?;
        if !legacy {
            self.global_effects.put(out, legacy)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct ChessBond {
    pub active: bool,
    pub persistent_stacks: i16,
    pub temporary_stacks: i16,
    pub bond_identifier: u8,
    pub character_count: u8,
}

impl WriteField for ChessBond {
    fn put(&self, out: &mut Writer, legacy: bool) -> io::Result<()> {
        out.write_bool(self.active);
        if legacy {
            out.write_i16(self.persistent_stacks.saturating_add(self.temporary_stacks));
        } else {
            out.write_i16(self.persistent_stacks).write_i16(self.temporary_stacks);
        }
        out.write_u8(self.bond_identifier).write_u8(self.character_count);
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct BossGroup<'a> {
    pub group: u8,
    pub players: &'a [u8],
}

impl WriteField for BossGroup<'_> {
    fn put(&self, out: &mut Writer, legacy: bool) -> io::Result<()> {
        out.write_u8(self.group).write_list2(self.players, |out, &player| {
            out.write_u8(wire_player_index(player, legacy));
            Ok(())
        })?;
        Ok(())
    }
}

macro_rules! battle_payloads {
    ($($name:ident),+) => {$(
        impl $name<'_> {
            pub fn encode(&self, legacy_season: bool) -> io::Result<Vec<u8>> {
                self.encode_fields(legacy_season)
            }
        }
    )+};
}

battle_payloads!(BattleSnapshot, SceneStatus, PreparationStatus, BoardStatus);

impl PreparationStatus<'_> {
    pub fn encode_purchase_response(
        request_id: i32,
        code: PurchaseResult,
        status: Option<&Self>,
        legacy_season: bool,
    ) -> io::Result<Vec<u8>> {
        let mut writer = Writer::new();
        writer.write_i32(request_id).write_u8(code as u8);
        status.put(&mut writer, legacy_season)?;
        Ok(writer.into_inner())
    }
}

impl BattleStep<'_> {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        self.encode_fields(false)
    }
}

pub fn encode_battle_history(steps: &[BattleStep<'_>]) -> io::Result<Vec<u8>> {
    steps.encode_fields(false)
}

pub fn encode_player_status(players: &[RuntimePlayer], legacy_season: bool) -> io::Result<Vec<u8>> {
    players.encode_fields(legacy_season)
}

/// AutoChessChatData.Read, RVA 0x214a9a0.
pub fn encode_shop_frozen(player_index: i8, frozen: bool, legacy_season: bool) -> Vec<u8> {
    let mut writer = Writer::new();
    writer.write_i8(wire_signed_player_index(player_index, legacy_season)).write_bool(frozen);
    writer.into_inner()
}

pub fn encode_special_preparation_pick(
    pick: &PreparationPick,
    deadline: i64,
    queue_index: i8,
    legacy_season: bool,
) -> Vec<u8> {
    let mut writer = Writer::new();
    writer.write_u8(wire_player_index(pick.player_index, legacy_season)).write_i8(pick.choice);
    writer.write_i64(deadline).write_i8(queue_index);
    writer.into_inner()
}

// PC 2.8.01 AutoChessBroadcast.Read (0x214c110): the two managed int
// fields are byte and signed short on the wire, then the two standard lists.
fn broadcast(seat: u8, code: i16, strings: &[&str], ints: &[i32]) -> io::Result<Vec<u8>> {
    let mut writer = Writer::new();
    writer.write_u8(wire_player_index(seat, false)).write_i16(code);
    writer.write_strings(strings)?;
    ints.put(&mut writer, false)?;
    Ok(writer.into_inner())
}

pub(super) fn encode_beacon_gift(
    recipient: u8, code: i16, chess_id: &str, sender: u8,
) -> io::Result<Vec<u8>> {
    broadcast(recipient, code, &[chess_id], &[i32::from(wire_player_index(sender, false))])
}

pub(super) fn encode_table_scene_notice(seat: u8, code: i16, ints: &[i32]) -> io::Result<Vec<u8>> {
    broadcast(seat, code, &[], ints)
}

pub(super) fn encode_golden_char(
    seat: u8, code: i16, chess_identifier: i32, positions: &[i32],
) -> io::Result<Vec<u8>> {
    // GoldenChar uses the upgraded piece identifier, its kept tile, then the
    // consumed tiles (PC 2.8.01 _EmmitChessUpgradeEffect). These are not instance IDs.
    let ints: Vec<_> = std::iter::once(chess_identifier).chain(positions.iter().copied()).collect();
    broadcast(seat, code, &[], &ints)
}
