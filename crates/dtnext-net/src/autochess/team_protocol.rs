//! 队伍状态的字段顺序随客户端版本变化，2.7.71 赛季协议使用独立布局。

use std::io;

use super::codec::{wire_records, wire_requests, Frame, Reader, SceneInfo, WriteField, Writer};

pub mod message_id {
    pub const LEAVE_UP: u32 = 603;
    pub const LEAVE_DN: u32 = 604;
    pub const CHAT_UP: u32 = 615;
    pub const CHAT_DN: u32 = 616;
    pub const KICK_UP: u32 = 617;
    pub const KICK_DN: u32 = 618;
    pub const STATUS_DN: u32 = 802;
    pub const READY_IN_ROOM_UP: u32 = 805;
    pub const ENEMY_ASSIGN_READY_UP: u32 = 807;
    pub const CHOOSE_STRATEGY_UP: u32 = 809;
    pub const START_MATCH_UP: u32 = 813;
    pub const BACK_TEAM_UP: u32 = 815;
    pub const CHANGE_MODE_UP: u32 = 817;
    pub const CHANGE_MATCH_OPTION_UP: u32 = 819;
    pub const GET_NAME_CARD_UP: u32 = 823;
    pub const GET_NAME_CARD_DN: u32 = 824;
    pub const CANCEL_MATCH_UP: u32 = 825;
    pub const CHANGE_MATCH_FLAG_UP: u32 = 827;
    pub const CHANGE_BOND_GROUP_UP: u32 = 829;
    pub const DIY_CHOOSE_READY_UP: u32 = 831;
    pub const DIY_CHOOSE_REVOKE_UP: u32 = 833;
}

pub mod team_state {
    pub const BUILDING: i8 = 1;
    pub const MATCHING: i8 = 2;
    pub const INFO_SHOW: i8 = 5;
    pub const STRATEGY_CHOOSE: i8 = 6;
    pub const IN_BATTLE: i8 = 8;
    pub const END: i8 = 9;
    pub const DIY_CHOOSE: i8 = 10;
}

pub mod player_state {
    pub const BUILDING_NOT_READY: i8 = 0;
    pub const BUILDING_READY: i8 = 1;
    pub const MATCHING: i8 = 2;
    pub const INFO_NOT_CONFIRM: i8 = 5;
    pub const INFO_CONFIRM: i8 = 6;
    pub const STRATEGY_NOT_CHOOSE: i8 = 7;
    pub const STRATEGY_CHOSEN: i8 = 8;
    pub const IN_BATTLE: i8 = 9;
    pub const IN_SETTLE_RESULT: i8 = 10;
    pub const DIY_NOT_CHOOSE: i8 = 11;
    pub const DIY_CHOSEN: i8 = 12;
}

pub mod connection_state {
    pub const ONLINE: i8 = 0;
    pub const OFFLINE: i8 = 2;
}

pub struct TeamStatus<'a> {
    pub team_state_end_ts: i64,
    pub state: i8,
    pub match_flag: bool,
    pub mode_range: i8,
    pub mode_id: &'a str,
    pub owner_uid: &'a str,
    pub banned_bonds: Option<Vec<&'a str>>,
    pub monster_keys: Vec<&'a str>,
    pub boss_id: &'a str,
    pub players: Vec<PlayerStatus<'a>>,
    pub scene: SceneInfo<'a>,
    pub strategy_decision_brief: StrategyDecisionBrief<'a>,
    pub stage_id: &'a str,
}

impl TeamStatus<'_> {
    pub fn encode(&self) -> io::Result<Frame> {
        let mut writer = Writer::new();
        writer
            .write_i64(self.team_state_end_ts)
            .write_i8(self.state)
            .write_bool(self.match_flag)
            .write_i8(self.mode_range);
        writer.write_string2(self.mode_id)?;
        writer.write_string2(self.owner_uid)?;
        if let Some(banned_bonds) = &self.banned_bonds {
            writer.write_strings(banned_bonds)?;
        }
        writer.write_strings(&self.monster_keys)?;
        writer.write_string2(self.boss_id)?;
        self.players.put(&mut writer, self.banned_bonds.is_some())?;
        self.scene.write(&mut writer)?;
        self.strategy_decision_brief.put(&mut writer, false)?;
        if self.banned_bonds.is_none() {
            writer.write_string2(self.stage_id)?;
        }
        Ok(writer.into_frame(message_id::STATUS_DN))
    }
}

wire_records! {
    struct PlayerStatus<'a> {
        uid: &'a str,
        nick_name: &'a str,
        nick_number: &'a str,
        // ReadStr2Enum accepts the names NONE, ASSISTANT, ICON, and DEFAULT.
        avatar_type: &'a str,
        avatar_id: &'a str,
        secretary: &'a str,
        secretary_skin_id: &'a str,
        secretary_skin_sp: bool,
        name_card_skin_id: &'a str,
        name_card_skin_template: i8,
        title: Vec<&'a str>,
        strategy: &'a str,
        level: i32,
        state: i8,
        connection_state: i8,
        joint_ts: i32,
        medal_count: i32,
        gs_channel: u8,
        #[current] current_option_id: i8,
        #[current] banned_options: Vec<BannedOption<'a>>,
        #[current] diy_chess_identifiers: Vec<i16>,
    }

    struct BannedOption<'a> {
        option_id: i8,
        banned_units: Vec<BannedUnit<'a>>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct BannedUnit<'a> {
        bond_id: &'a str,
        chess_identifiers: Vec<i16>,
    }

    struct StrategyDecisionBrief<'a> {
        round_finish_ts: i64,
        can_skip: bool,
        current_uid: &'a str,
        choices: Vec<StrategyChoice<'a>>,
    }

    struct StrategyChoice<'a> {
        uid: &'a str,
        strategy: &'a str,
        pass_count: i32,
    }
}

impl BannedUnit<'_> {
    pub fn write(&self, writer: &mut Writer) -> io::Result<()> {
        self.put(writer, false)
    }
}

wire_requests! {
    pub enum TeamRequest<'a> {
        message_id::LEAVE_UP => Leave,
        message_id::CHAT_UP => Chat { emoji_group: &'a str, emoji_id: &'a str },
        message_id::KICK_UP => Kick { uid: &'a str },
        message_id::READY_IN_ROOM_UP => ReadyInRoom { ready: bool },
        message_id::ENEMY_ASSIGN_READY_UP => EnemyAssignReady { ready: bool },
        message_id::CHOOSE_STRATEGY_UP => ChooseStrategy { skip: bool, strategy: &'a str },
        message_id::START_MATCH_UP => StartMatch,
        message_id::BACK_TEAM_UP => BackTeam,
        message_id::CHANGE_MODE_UP => ChangeMode { mode_id: &'a str },
        message_id::CHANGE_MATCH_OPTION_UP => ChangeMatchOption { option: u8 },
        message_id::GET_NAME_CARD_UP => GetNameCard { request_id: i32, uid: &'a str },
        message_id::CANCEL_MATCH_UP => CancelMatch,
        message_id::CHANGE_MATCH_FLAG_UP => ChangeMatchFlag { match_flag: bool },
        message_id::CHANGE_BOND_GROUP_UP => ChangeBondGroup { option_id: i8 },
        message_id::DIY_CHOOSE_READY_UP => DiyChooseReady { selected_identifiers: Vec<i16> },
        message_id::DIY_CHOOSE_REVOKE_UP => DiyChooseRevoke,
    }
}

impl<'a> TeamRequest<'a> {
    /// IRRP adds a prefix only to GetNameCard. Unknown IDs return None.
    pub fn decode(message_id: u32, body: &'a [u8]) -> io::Result<Option<Self>> {
        Self::parse(message_id, body, false)
    }
}

pub fn name_card(request_id: i32, json: &str) -> io::Result<Frame> {
    let mut writer = Writer::new();
    writer.write_i32(request_id).write_string2(json)?;
    Ok(writer.into_frame(message_id::GET_NAME_CARD_DN))
}

pub fn departure(kick_reason: Option<i8>) -> Frame {
    match kick_reason {
        Some(reason) => Frame {
            message_id: message_id::KICK_DN,
            body: vec![reason as u8],
        },
        None => Frame::empty(message_id::LEAVE_DN),
    }
}
