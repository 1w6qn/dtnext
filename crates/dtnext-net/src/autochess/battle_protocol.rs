//! Native battle scene downlinks for 2.7.92 and the 2.7.71 season client.
//!
//! Field widths and order follow the installed GameAssembly.dll readers.
//! AllStateSyncData.Read is RVA 0x2932c70, SceneStatus.Read is 0x29381f0,
//! PreparationStatus.Read is 0x2935060 and the purchase response is 0x2949f50.
//! Season field order follows the 2.7.71 AutoChessBattleAllStateSyncData,
//! AutoChessBattleSceneStatus and their nested DataStream readers.

use std::io;

use super::codec::{
    BattleStepAction, CharacterBattleStatus, ChessPosition, RoundEnemyInfo, Writer,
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

#[derive(Debug, Clone)]
pub struct BattleSnapshot<'a> {
    pub mode_id: &'a str,
    pub stage_id: &'a str,
    pub boss_id: &'a str,
    pub hidden_boss_id: &'a str,
    pub stage_seed: i32,
    pub player_index: u8,
    pub banned_bonds: &'a [&'a str],
    pub players: &'a [StaticPlayer<'a>],
    pub scene: &'a SceneStatus<'a>,
    pub enemy_types: &'a [&'a str],
}

impl BattleSnapshot<'_> {
    pub fn encode(&self, legacy_season: bool) -> io::Result<Vec<u8>> {
        let mut writer = Writer::new();
        writer.write_string2(self.mode_id)?;
        writer.write_string2(self.stage_id)?;
        writer.write_string2(self.boss_id)?;
        writer.write_string2(self.hidden_boss_id)?;
        writer
            .write_i32(self.stage_seed)
            .write_u8(wire_player_index(self.player_index, legacy_season));
        write_strings(&mut writer, self.banned_bonds)?;
        writer.write_list2(self.players, |writer, player| {
            player.write(writer, legacy_season)
        })?;
        self.scene.write(&mut writer, legacy_season)?;
        if !legacy_season {
            write_strings(&mut writer, self.enemy_types)?;
        }
        Ok(writer.into_inner())
    }
}

#[derive(Debug, Clone, Default)]
pub struct StaticPlayer<'a> {
    pub uid: &'a str,
    pub index: i8,
    pub squad: &'a [SquadSlot<'a>],
    pub band_id: &'a str,
    pub card: PlayerCard<'a>,
    pub skin_id: &'a str,
    pub banned_units: Vec<BannedUnit<'a>>,
}

impl StaticPlayer<'_> {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer.write_string2(self.uid)?.write_i8(wire_signed_player_index(self.index, legacy_season));
        writer.write_list2(self.squad, |writer, slot| slot.write(writer, legacy_season))?;
        writer.write_string2(self.band_id)?;
        self.card.write(writer)?;
        if legacy_season {
            return Ok(());
        }
        writer.write_string2(self.skin_id)?;
        writer.write_list2(&self.banned_units, |writer, unit| unit.write(writer))?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct PlayerCard<'a> {
    pub nick_name: &'a str,
    pub nick_number: &'a str,
    pub avatar_type: &'a str,
    pub avatar_id: &'a str,
    pub secretary: &'a str,
    pub secretary_skin_id: &'a str,
    pub secretary_skin_special: bool,
    pub level: i32,
    pub name_card_skin: &'a str,
    pub name_card_template: u8,
}

impl PlayerCard<'_> {
    fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer.write_string2(self.nick_name)?;
        writer.write_string2(self.nick_number)?;
        writer.write_string2(self.avatar_type)?;
        writer.write_string2(self.avatar_id)?;
        writer.write_string2(self.secretary)?;
        writer.write_string2(self.secretary_skin_id)?;
        writer
            .write_bool(self.secretary_skin_special)
            .write_i32(self.level);
        writer
            .write_string2(self.name_card_skin)?
            .write_u8(self.name_card_template);
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct SquadSlot<'a> {
    pub chess_id: &'a str,
    pub char_id: &'a str,
    pub template_id: &'a str,
    pub cultivate_effect_id: &'a str,
    pub current_equip: &'a str,
    pub skin_id: &'a str,
    pub chess_type: u8,
    pub potential_rank: i8,
    pub skill_index: i8,
    pub bonds: &'a [&'a str],
    pub banned: bool,
}

impl SquadSlot<'_> {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer.write_string2(self.chess_id)?;
        writer.write_string2(self.char_id)?;
        if !legacy_season {
            writer.write_string2(self.template_id)?;
        }
        writer.write_string2(self.cultivate_effect_id)?;
        writer.write_string2(self.current_equip)?;
        writer.write_string2(self.skin_id)?;
        writer
            .write_u8(self.chess_type)
            .write_i8(self.potential_rank)
            .write_i8(self.skill_index);
        write_strings(writer, self.bonds)?;
        if !legacy_season {
            writer.write_bool(self.banned);
        }
        Ok(())
    }
}

// 组队选项与战斗静态玩家使用同一 BannedUnit 线格式。
pub use super::team_protocol::BannedUnit;

#[derive(Debug, Clone, Default)]
pub struct RuntimePlayer {
    pub player_index: u8,
    pub finished: bool,
    pub connection_state: u8,
    pub shop_level: u8,
    pub hp: i16,
    pub state: PlayerState,
    pub streak: u8,
    pub hp_not_changed_streak: u8,
    pub hp_changed_streak: u8,
    pub boss_damage: i32,
}

impl RuntimePlayer {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer
            .write_u8(wire_player_index(self.player_index, legacy_season))
            .write_bool(self.finished)
            .write_u8(self.connection_state)
            .write_u8(self.shop_level)
            .write_i16(self.hp)
            .write_u8(self.state as u8);
        if !legacy_season {
            writer
                .write_u8(self.streak)
                .write_u8(self.hp_not_changed_streak)
                .write_u8(self.hp_changed_streak)
                .write_i32(self.boss_damage);
        }
        Ok(())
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

impl SceneStatus<'_> {
    pub fn encode(&self, legacy_season: bool) -> io::Result<Vec<u8>> {
        let mut writer = Writer::new();
        self.write(&mut writer, legacy_season)?;
        Ok(writer.into_inner())
    }

    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer
            .write_i8(wire_signed_player_index(self.observer_index, legacy_season))
            .write_u8(self.phase as u8)
            .write_u8(self.round)
            .write_i64(self.deadline);
        writer.write_list2(self.players, |writer, player| {
            player.write(writer, legacy_season)
        })?;
        writer.write_list2(self.round_enemies, |writer, enemy| {
            writer.write_u8(enemy.enemy_type);
            writer
                .write_string2(enemy.enemy_key)?
                .write_u8(enemy.action_index)
                .write_u8(enemy.count)
                .write_u8(enemy.round);
            Ok(())
        })?;
        writer.write_nullable(self.special_preparation, |writer, detail| {
            detail.write(writer, legacy_season)
        })?;
        if legacy_season {
            let observed = self
                .preparation
                .iter()
                .find(|detail| detail.player_index == self.legacy_preparation_index);
            writer.write_nullable(observed, |writer, detail| detail.write(writer, true))?;
        } else {
            writer.write_list2(self.preparation, |writer, detail| {
                detail.write(writer, false)
            })?;
        }
        writer.write_nullable(self.boss_round, |writer, detail| detail.write(writer, legacy_season))?;
        writer.write_nullable(self.self_battle, |writer, detail| {
            detail.write(writer, legacy_season)
        })?;
        writer.write_nullable(self.help_battle, |writer, detail| {
            detail.write(writer, legacy_season)
        })?;
        writer.write_nullable(self.boss_battle, |writer, detail| {
            detail.write(writer, legacy_season)
        })?;
        if legacy_season {
            // The season view has no authoritative scene-wide effect instances to publish.
            writer.write_u16(0);
        }
        writer.write_list2(self.last_results, |writer, result| {
            writer
                .write_u8(wire_player_index(result.player_index, legacy_season))
                .write_i16(result.hp_cost);
            Ok(())
        })?;
        writer.write_nullable(self.settle, |writer, detail| detail.write(writer))?;
        if !legacy_season {
            writer.write_list2(self.global_effects, |writer, effect| effect.write(writer))?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct PreparationStatus<'a> {
    pub player_index: u8,
    pub hp: i16,
    pub round: u8,
    pub store: Store<'a>,
    pub characters: &'a [CharacterChess<'a>],
    pub equipment: &'a [ItemChess],
    pub traps: &'a [ItemChess],
    pub positions: &'a [ChessPosition],
    pub bonds: &'a [ChessBond],
    pub self_choice: Option<SelfChoice<'a>>,
    pub max_deployment: u8,
    pub effect_enemies: &'a [EffectEnemy<'a>],
    pub gained_chess: &'a [ChessCount],
    pub coin_cost: u8,
    pub effect_progress: &'a [EffectProgress<'a>],
    pub effects: &'a [SpecialEffect<'a>],
    pub player_skill: PlayerSkill<'a>,
}

impl PreparationStatus<'_> {
    pub fn encode(&self, legacy_season: bool) -> io::Result<Vec<u8>> {
        let mut writer = Writer::new();
        self.write(&mut writer, legacy_season)?;
        Ok(writer.into_inner())
    }

    pub fn encode_purchase_response(
        request_id: i32,
        code: PurchaseResult,
        status: Option<&Self>,
        legacy_season: bool,
    ) -> io::Result<Vec<u8>> {
        let mut writer = Writer::new();
        writer.write_i32(request_id).write_u8(code as u8);
        writer.write_nullable(status, |writer, detail| detail.write(writer, legacy_season))?;
        Ok(writer.into_inner())
    }

    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer
            .write_u8(wire_player_index(self.player_index, legacy_season))
            .write_i16(self.hp)
            .write_u8(self.round);
        self.store.write(writer)?;
        write_board(
            writer,
            self.characters,
            self.equipment,
            self.traps,
            self.positions,
            self.bonds,
            legacy_season,
        )?;
        writer.write_nullable(self.self_choice.as_ref(), |writer, choice| {
            writer.write_list2(choice.options, |writer, slot| slot.write(writer))?;
            writer.write_string2(choice.id)?;
            Ok(())
        })?;
        writer.write_u8(self.max_deployment);
        writer.write_list2(self.effect_enemies, |writer, enemy| {
            enemy.write(writer, legacy_season)
        })?;
        writer.write_list2(self.gained_chess, |writer, gained| {
            writer
                .write_i16(gained.chess_identifier)
                .write_u8(gained.count);
            Ok(())
        })?;
        writer.write_u8(self.coin_cost);
        if legacy_season {
            return Ok(());
        }
        writer.write_list2(self.effect_progress, |writer, progress| {
            progress.write(writer)
        })?;
        writer.write_list2(self.effects, |writer, effect| effect.write(writer))?;
        self.player_skill.write(writer)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Store<'a> {
    pub level: u8,
    pub coin: u8,
    pub upgrade_price: u8,
    pub refresh_price: u8,
    pub goods_type: u8,
    pub free_refreshes: i8,
    pub special_refresh: bool,
    pub goods: &'a [StoreGood],
    pub refresh_sequence: u8,
}

impl Store<'_> {
    fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer
            .write_u8(self.level)
            .write_u8(self.coin)
            .write_u8(self.upgrade_price)
            .write_u8(self.refresh_price)
            .write_u8(self.goods_type)
            .write_i8(self.free_refreshes)
            .write_bool(self.special_refresh);
        writer.write_list2(self.goods, |writer, good| {
            writer
                .write_u8(good.slot_id)
                .write_u8(good.price)
                .write_i16(good.chess_identifier)
                .write_bool(good.frozen);
            Ok(())
        })?;
        writer.write_u8(self.refresh_sequence);
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct StoreGood {
    pub slot_id: u8,
    pub price: u8,
    pub chess_identifier: i16,
    pub frozen: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CharacterChess<'a> {
    pub instance_id: i32,
    pub equipment_ids: &'a [i32],
    pub chess_identifier: i16,
    pub bond_max_add: i16,
    pub sell_price: u8,
}

#[derive(Debug, Clone, Default)]
pub struct ItemChess {
    pub instance_id: i32,
    pub chess_identifier: i16,
}

#[derive(Debug, Clone, Default)]
pub struct ChessBond {
    pub active: bool,
    pub persistent_stacks: i16,
    pub temporary_stacks: i16,
    pub bond_identifier: u8,
    pub character_count: u8,
}

#[derive(Debug, Clone, Default)]
pub struct BoardStatus<'a> {
    pub player_index: u8,
    pub positions: &'a [ChessPosition],
    pub bonds: &'a [ChessBond],
}

impl BoardStatus<'_> {
    pub fn encode(&self, legacy_season: bool) -> io::Result<Vec<u8>> {
        let mut writer = Writer::new();
        writer.write_u8(wire_player_index(self.player_index, legacy_season));
        write_positions(&mut writer, self.positions, self.bonds, legacy_season)?;
        Ok(writer.into_inner())
    }
}

#[derive(Debug, Clone, Default)]
pub struct SelfChoice<'a> {
    pub options: &'a [PreparationSlot<'a>],
    pub id: &'a str,
}

#[derive(Debug, Clone, Default)]
pub struct SpecialPreparation<'a> {
    pub options: &'a [PreparationSlot<'a>],
    pub players: &'a [PreparationPick],
    pub id: &'a str,
    pub deadline: i64,
    pub queue_index: i8,
    pub cooperative: bool,
}

impl SpecialPreparation<'_> {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer.write_list2(self.options, |writer, option| option.write(writer))?;
        writer.write_list2(self.players, |writer, player| {
            player.write(writer, legacy_season);
            Ok(())
        })?;
        writer
            .write_string2(self.id)?
            .write_i64(self.deadline)
            .write_i8(self.queue_index);
        if !legacy_season {
            writer.write_bool(self.cooperative);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct PreparationSlot<'a> {
    pub unit_id: &'a str,
    pub slot_id: u8,
    pub price: u8,
}

impl PreparationSlot<'_> {
    fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer
            .write_string2(self.unit_id)?
            .write_u8(self.slot_id)
            .write_u8(self.price);
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct PreparationPick {
    pub player_index: u8,
    pub choice: i8,
}

impl PreparationPick {
    fn write(&self, writer: &mut Writer, legacy_season: bool) {
        writer.write_u8(wire_player_index(self.player_index, legacy_season)).write_i8(self.choice);
    }
}

#[derive(Debug, Clone, Default)]
pub struct EffectEnemy<'a> {
    pub effect_instance_id: i32,
    pub enemy_id: &'a str,
    pub count: u8,
    pub fixed_position: i32,
    pub coin: u8,
}

impl EffectEnemy<'_> {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer.write_i32(self.effect_instance_id);
        writer.write_string2(self.enemy_id)?.write_u8(self.count);
        if !legacy_season {
            writer.write_i32(self.fixed_position).write_u8(self.coin);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct ChessCount {
    pub chess_identifier: i16,
    pub count: u8,
}

#[derive(Debug, Clone, Default)]
pub struct EffectProgress<'a> {
    pub instance_id: i32,
    pub instance_type: u8,
    pub tag: &'a str,
    pub values: Vec<i32>,
}

impl EffectProgress<'_> {
    fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer
            .write_i32(self.instance_id)
            .write_u8(self.instance_type);
        writer.write_string2(self.tag)?;
        write_ints(writer, &self.values)
    }
}

#[derive(Debug, Clone, Default)]
pub struct SpecialEffect<'a> {
    pub id: &'a str,
    pub parameter: i32,
}

impl SpecialEffect<'_> {
    fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer.write_string2(self.id)?.write_i32(self.parameter);
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct PlayerSkill<'a> {
    pub id: &'a str,
    pub active: bool,
    pub cost: u8,
    pub used_count: u8,
    pub limit: u8,
    pub available_round: u8,
    pub unlock_progress: i32,
    pub unlock_target: i32,
}

impl PlayerSkill<'_> {
    fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer
            .write_string2(self.id)?
            .write_bool(self.active)
            .write_u8(self.cost)
            .write_u8(self.used_count)
            .write_u8(self.limit)
            .write_u8(self.available_round)
            .write_i32(self.unlock_progress)
            .write_i32(self.unlock_target);
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct SelfBattle<'a> {
    pub player_index: u8,
    pub enemies: &'a [BattleEnemy<'a>],
}

impl SelfBattle<'_> {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        if !legacy_season {
            writer.write_u8(wire_player_index(self.player_index, legacy_season));
        }
        writer.write_list2(self.enemies, |writer, enemy| {
            enemy.write(writer, legacy_season)
        })?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct BattleEnemy<'a> {
    pub enemy_id: &'a str,
    pub action_index: i8,
    pub effect_instance_id: i32,
    pub instance_ids: &'a [i32],
}

impl BattleEnemy<'_> {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer
            .write_string2(self.enemy_id)?
            .write_i8(self.action_index);
        if !legacy_season {
            writer.write_i32(self.effect_instance_id);
        }
        write_ints(writer, self.instance_ids)
    }
}

#[derive(Debug, Clone, Default)]
pub struct HelpBattle<'a> {
    pub escaped_enemies: &'a [EscapedEnemy<'a>],
    pub players: &'a [HelpBattlePlayer<'a>],
}

impl HelpBattle<'_> {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer.write_list2(self.escaped_enemies, |writer, enemy| {
            writer.write_u8(wire_player_index(enemy.owner_index, legacy_season));
            writer
                .write_string2(enemy.enemy_id)?
                .write_i32(enemy.instance_id)
                .write_bool(enemy.token);
            if !legacy_season {
                writer.write_bool(enemy.special);
            }
            Ok(())
        })?;
        writer.write_list2(self.players, |writer, player| {
            player.write(writer, legacy_season)
        })?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct EscapedEnemy<'a> {
    pub owner_index: u8,
    pub enemy_id: &'a str,
    pub instance_id: i32,
    pub token: bool,
    pub special: bool,
}

#[derive(Debug, Clone, Default)]
pub struct BattleDeployment<'a> {
    pub player_index: u8,
    pub characters: &'a [CharacterChess<'a>],
    pub equipment: &'a [ItemChess],
    pub traps: &'a [ItemChess],
    pub positions: &'a [ChessPosition],
    pub bonds: &'a [ChessBond],
}

impl BattleDeployment<'_> {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer.write_u8(wire_player_index(self.player_index, legacy_season));
        write_board(
            writer,
            self.characters,
            self.equipment,
            self.traps,
            self.positions,
            self.bonds,
            legacy_season,
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct HelpBattlePlayer<'a> {
    pub deployment: BattleDeployment<'a>,
    pub character_statuses: &'a [CharacterBattleStatus],
}

impl HelpBattlePlayer<'_> {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        self.deployment.write(writer, legacy_season)?;
        writer.write_list2(self.character_statuses, |writer, status| {
            writer
                .write_i32(status.instance_id)
                .write_u8(status.hp_ratio)
                .write_u8(status.sp_ratio);
            if !legacy_season {
                writer.write_u8(status.respawn_ratio);
            }
            Ok(())
        })?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct BossRound<'a> {
    pub hidden: bool,
    pub boss_id: &'a str,
    pub hp: i16,
    pub groups: &'a [BossGroup<'a>],
}

impl BossRound<'_> {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer.write_bool(self.hidden);
        writer.write_string2(self.boss_id)?.write_i16(self.hp);
        writer.write_list2(self.groups, |writer, group| {
            writer.write_u8(group.group);
            writer.write_list2(group.players, |writer, player| {
                writer.write_u8(wire_player_index(*player, legacy_season));
                Ok(())
            })?;
            Ok(())
        })?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct BossGroup<'a> {
    pub group: u8,
    pub players: &'a [u8],
}

#[derive(Debug, Clone, Default)]
pub struct BossBattle<'a> {
    pub group: u8,
    pub hp: i32,
    pub enemy_count: i16,
    pub enemies: &'a [BossEnemy<'a>],
    pub players: &'a [BattleDeployment<'a>],
}

impl BossBattle<'_> {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer
            .write_u8(self.group)
            .write_i32(self.hp)
            .write_i16(self.enemy_count);
        writer.write_list2(self.enemies, |writer, entry| {
            writer.write_u8(entry.group);
            entry.enemy.write(writer, legacy_season)
        })?;
        writer.write_list2(self.players, |writer, player| {
            player.write(writer, legacy_season)
        })?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct BossEnemy<'a> {
    pub group: u8,
    pub enemy: BattleEnemy<'a>,
}

#[derive(Debug, Clone, Default)]
pub struct LastBattleResult {
    pub player_index: u8,
    pub hp_cost: i16,
}

#[derive(Debug, Clone, Default)]
pub struct SettleStatus<'a> {
    pub success: bool,
    pub boss_records: &'a [BossSettleRecord<'a>],
}

impl SettleStatus<'_> {
    fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer.write_bool(self.success);
        writer.write_list2(self.boss_records, |writer, result| {
            writer
                .write_string2(result.boss_id)?
                .write_bool(result.dead)
                .write_bool(result.hidden);
            Ok(())
        })?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct BossSettleRecord<'a> {
    pub boss_id: &'a str,
    pub dead: bool,
    pub hidden: bool,
}

#[derive(Debug, Clone, Default)]
pub struct BattleStep<'a> {
    pub sequence: i32,
    pub duration: i32,
    pub actions: &'a [BattleStepAction],
}

impl BattleStep<'_> {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let mut writer = Writer::new();
        self.write(&mut writer)?;
        Ok(writer.into_inner())
    }

    /// AutoChessBattleStepData.Read, RVA 0x214a400.
    fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer.write_i32(self.sequence).write_i32(self.duration);
        writer.write_list2(self.actions, |writer, action| {
            writer.write_u8(action.operation as u8);
            write_ints(writer, &action.params)
        })?;
        Ok(())
    }
}

pub fn encode_battle_history(steps: &[BattleStep<'_>]) -> io::Result<Vec<u8>> {
    let mut writer = Writer::new();
    writer.write_list2(steps, |writer, step| step.write(writer))?;
    Ok(writer.into_inner())
}

pub fn encode_player_status(players: &[RuntimePlayer], legacy_season: bool) -> io::Result<Vec<u8>> {
    let mut writer = Writer::new();
    writer.write_list2(players, |writer, player| {
        player.write(writer, legacy_season)
    })?;
    Ok(writer.into_inner())
}

/// AutoChessChatData.Read, RVA 0x214a9a0.
pub fn encode_battle_chat(uid: &str, emoji_group: &str, emoji_id: &str) -> io::Result<Vec<u8>> {
    let mut writer = Writer::new();
    writer.write_string2(uid)?;
    writer.write_string2(emoji_group)?;
    writer.write_string2(emoji_id)?;
    Ok(writer.into_inner())
}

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
    pick.write(&mut writer, legacy_season);
    writer.write_i64(deadline).write_i8(queue_index);
    writer.into_inner()
}

fn write_board(
    writer: &mut Writer,
    characters: &[CharacterChess<'_>],
    equipment: &[ItemChess],
    traps: &[ItemChess],
    positions: &[ChessPosition],
    bonds: &[ChessBond],
    legacy_season: bool,
) -> io::Result<()> {
    writer.write_list2(characters, |writer, chess| {
        writer.write_i32(chess.instance_id);
        write_ints(writer, chess.equipment_ids)?;
        writer.write_i16(chess.chess_identifier);
        if !legacy_season {
            writer
                .write_i16(chess.bond_max_add)
                .write_u8(chess.sell_price);
        }
        Ok(())
    })?;
    for items in [equipment, traps] {
        writer.write_list2(items, |writer, chess| {
            writer
                .write_i32(chess.instance_id)
                .write_i16(chess.chess_identifier);
            Ok(())
        })?;
    }
    write_positions(writer, positions, bonds, legacy_season)
}

fn write_positions(
    writer: &mut Writer,
    positions: &[ChessPosition],
    bonds: &[ChessBond],
    legacy_season: bool,
) -> io::Result<()> {
    writer.write_list2(positions, |writer, position| {
        writer
            .write_i32(position.instance_id)
            .write_i32(position.position)
            .write_u8(position.direction)
            .write_u8(position.chess_type);
        Ok(())
    })?;
    writer.write_list2(bonds, |writer, bond| {
        writer.write_bool(bond.active);
        if legacy_season {
            writer.write_i16(bond.persistent_stacks.saturating_add(bond.temporary_stacks));
        } else {
            writer
                .write_i16(bond.persistent_stacks)
                .write_i16(bond.temporary_stacks);
        }
        writer
            .write_u8(bond.bond_identifier)
            .write_u8(bond.character_count);
        Ok(())
    })?;
    Ok(())
}

// PC 2.8.01 AutoChessBroadcast.Read (0x214c110): the two managed int
// fields are byte and signed short on the wire, then the two standard lists.
pub(super) fn encode_beacon_gift(
    recipient: u8, code: i16, chess_id: &str, sender: u8,
) -> io::Result<Vec<u8>> {
    let mut writer = Writer::new();
    writer.write_u8(wire_player_index(recipient, false)).write_i16(code);
    write_strings(&mut writer, &[chess_id])?;
    write_ints(&mut writer, &[i32::from(wire_player_index(sender, false))])?;
    Ok(writer.into_inner())
}

pub(super) fn encode_table_scene_notice(seat: u8, code: i16, ints: &[i32]) -> io::Result<Vec<u8>> {
    let mut writer = Writer::new();
    writer.write_u8(wire_player_index(seat, false)).write_i16(code);
    write_strings(&mut writer, &[])?;
    write_ints(&mut writer, ints)?;
    Ok(writer.into_inner())
}

pub(super) fn encode_golden_char(
    seat: u8, code: i16, chess_identifier: i32, positions: &[i32],
) -> io::Result<Vec<u8>> {
    let mut writer = Writer::new();
    writer.write_u8(wire_player_index(seat, false)).write_i16(code);
    write_strings(&mut writer, &[])?;
    // GoldenChar uses the upgraded piece identifier, its kept tile, then the
    // consumed tiles (PC 2.8.01 _EmmitChessUpgradeEffect). These are not instance IDs.
    let ints: Vec<_> = std::iter::once(chess_identifier).chain(positions.iter().copied()).collect();
    write_ints(&mut writer, &ints)?;
    Ok(writer.into_inner())
}

fn write_strings(writer: &mut Writer, strings: &[&str]) -> io::Result<()> {
    writer.write_list2(strings, |writer, value| {
        writer.write_string2(value)?;
        Ok(())
    })?;
    Ok(())
}

fn write_ints(writer: &mut Writer, ints: &[i32]) -> io::Result<()> {
    writer.write_list2(ints, |writer, value| {
        writer.write_i32(*value);
        Ok(())
    })?;
    Ok(())
}
