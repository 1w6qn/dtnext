//! 队伍状态的字段顺序随客户端版本变化，2.7.71 赛季协议使用独立布局。

use std::io;

use super::codec::{Frame, Reader, SceneInfo, Writer};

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
        writer.write_list2(&self.players, |writer, player| {
            player.write(writer, self.banned_bonds.is_some())
        })?;
        self.scene.write(&mut writer)?;
        self.strategy_decision_brief.write(&mut writer)?;
        if self.banned_bonds.is_none() {
            writer.write_string2(self.stage_id)?;
        }
        Ok(Frame {
            message_id: message_id::STATUS_DN,
            body: writer.into_inner(),
        })
    }
}

pub struct PlayerStatus<'a> {
    pub uid: &'a str,
    pub nick_name: &'a str,
    pub nick_number: &'a str,
    /// ReadStr2Enum accepts the names NONE, ASSISTANT, ICON, and DEFAULT.
    pub avatar_type: &'a str,
    pub avatar_id: &'a str,
    pub secretary: &'a str,
    pub secretary_skin_id: &'a str,
    pub secretary_skin_sp: bool,
    pub name_card_skin_id: &'a str,
    pub name_card_skin_template: i8,
    pub title: Vec<&'a str>,
    pub strategy: &'a str,
    pub level: i32,
    pub state: i8,
    pub connection_state: i8,
    pub joint_ts: i32,
    pub medal_count: i32,
    pub gs_channel: u8,
    pub current_option_id: i8,
    pub banned_options: Vec<BannedOption<'a>>,
    pub diy_chess_identifiers: Vec<i16>,
}

impl PlayerStatus<'_> {
    fn write(&self, writer: &mut Writer, legacy_season: bool) -> io::Result<()> {
        writer.write_string2(self.uid)?;
        writer.write_string2(self.nick_name)?;
        writer.write_string2(self.nick_number)?;
        writer.write_string2(self.avatar_type)?;
        writer.write_string2(self.avatar_id)?;
        writer.write_string2(self.secretary)?;
        writer.write_string2(self.secretary_skin_id)?;
        writer.write_bool(self.secretary_skin_sp);
        writer.write_string2(self.name_card_skin_id)?;
        writer.write_i8(self.name_card_skin_template);
        writer.write_strings(&self.title)?;
        writer.write_string2(self.strategy)?;
        writer
            .write_i32(self.level)
            .write_i8(self.state)
            .write_i8(self.connection_state)
            .write_i32(self.joint_ts)
            .write_i32(self.medal_count)
            .write_u8(self.gs_channel);
        if legacy_season {
            return Ok(());
        }
        writer.write_i8(self.current_option_id);
        writer.write_list2(&self.banned_options, |writer, option| option.write(writer))?;
        write_identifiers(writer, &self.diy_chess_identifiers)
    }
}

pub struct BannedOption<'a> {
    pub option_id: i8,
    pub banned_units: Vec<BannedUnit<'a>>,
}

impl BannedOption<'_> {
    fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer.write_i8(self.option_id);
        writer.write_list2(&self.banned_units, |writer, unit| unit.write(writer))?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannedUnit<'a> {
    pub bond_id: &'a str,
    pub chess_identifiers: Vec<i16>,
}

impl BannedUnit<'_> {
    pub fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer.write_string2(self.bond_id)?;
        write_identifiers(writer, &self.chess_identifiers)
    }
}

pub struct StrategyDecisionBrief<'a> {
    pub round_finish_ts: i64,
    pub can_skip: bool,
    pub current_uid: &'a str,
    pub choices: Vec<StrategyChoice<'a>>,
}

impl StrategyDecisionBrief<'_> {
    fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer
            .write_i64(self.round_finish_ts)
            .write_bool(self.can_skip);
        writer.write_string2(self.current_uid)?;
        writer.write_list2(&self.choices, |writer, choice| choice.write(writer))?;
        Ok(())
    }
}

pub struct StrategyChoice<'a> {
    pub uid: &'a str,
    pub strategy: &'a str,
    pub pass_count: i32,
}

impl StrategyChoice<'_> {
    fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer.write_string2(self.uid)?;
        writer.write_string2(self.strategy)?;
        writer.write_i32(self.pass_count);
        Ok(())
    }
}

pub enum TeamRequest<'a> {
    Leave,
    Chat {
        emoji_group: &'a str,
        emoji_id: &'a str,
    },
    Kick {
        uid: &'a str,
    },
    ReadyInRoom {
        ready: bool,
    },
    EnemyAssignReady {
        ready: bool,
    },
    ChooseStrategy {
        skip: bool,
        strategy: &'a str,
    },
    StartMatch,
    BackTeam,
    ChangeMode {
        mode_id: &'a str,
    },
    ChangeMatchOption {
        option: u8,
    },
    GetNameCard {
        request_id: i32,
        uid: &'a str,
    },
    CancelMatch,
    ChangeMatchFlag {
        match_flag: bool,
    },
    ChangeBondGroup {
        option_id: i8,
    },
    DiyChooseReady {
        selected_identifiers: Vec<i16>,
    },
    DiyChooseRevoke,
}

impl<'a> TeamRequest<'a> {
    /// IRRP adds a prefix only to GetNameCard. Unknown IDs return None.
    pub fn decode(message_id: u32, body: &'a [u8]) -> io::Result<Option<Self>> {
        let mut reader = Reader::new(body);
        let request = match message_id {
            message_id::LEAVE_UP => Self::Leave,
            message_id::CHAT_UP => Self::Chat {
                emoji_group: reader.read_string2()?,
                emoji_id: reader.read_string2()?,
            },
            message_id::KICK_UP => Self::Kick {
                uid: reader.read_string2()?,
            },
            message_id::READY_IN_ROOM_UP => Self::ReadyInRoom {
                ready: reader.read_bool()?,
            },
            message_id::ENEMY_ASSIGN_READY_UP => Self::EnemyAssignReady {
                ready: reader.read_bool()?,
            },
            message_id::CHOOSE_STRATEGY_UP => Self::ChooseStrategy {
                skip: reader.read_bool()?,
                strategy: reader.read_string2()?,
            },
            message_id::START_MATCH_UP => Self::StartMatch,
            message_id::BACK_TEAM_UP => Self::BackTeam,
            message_id::CHANGE_MODE_UP => Self::ChangeMode {
                mode_id: reader.read_string2()?,
            },
            message_id::CHANGE_MATCH_OPTION_UP => Self::ChangeMatchOption {
                option: reader.read_u8()?,
            },
            message_id::GET_NAME_CARD_UP => Self::GetNameCard {
                request_id: reader.read_i32()?,
                uid: reader.read_string2()?,
            },
            message_id::CANCEL_MATCH_UP => Self::CancelMatch,
            message_id::CHANGE_MATCH_FLAG_UP => Self::ChangeMatchFlag {
                match_flag: reader.read_bool()?,
            },
            message_id::CHANGE_BOND_GROUP_UP => Self::ChangeBondGroup {
                option_id: reader.read_i8()?,
            },
            message_id::DIY_CHOOSE_READY_UP => Self::DiyChooseReady {
                selected_identifiers: reader.read_list2(|reader| reader.read_i16())?,
            },
            message_id::DIY_CHOOSE_REVOKE_UP => Self::DiyChooseRevoke,
            _ => return Ok(None),
        };
        reader.finish()?;
        Ok(Some(request))
    }
}

pub fn name_card(request_id: i32, json: &str) -> io::Result<Frame> {
    let mut writer = Writer::new();
    writer.write_i32(request_id).write_string2(json)?;
    Ok(Frame {
        message_id: message_id::GET_NAME_CARD_DN,
        body: writer.into_inner(),
    })
}

pub fn departure(kick_reason: Option<i8>) -> Frame {
    match kick_reason {
        Some(reason) => Frame {
            message_id: message_id::KICK_DN,
            body: vec![reason as u8],
        },
        None => Frame {
            message_id: message_id::LEAVE_DN,
            body: Vec::new(),
        },
    }
}

fn write_identifiers(writer: &mut Writer, identifiers: &[i16]) -> io::Result<()> {
    writer.write_list2(identifiers, |writer, identifier| {
        writer.write_i16(*identifier);
        Ok(())
    })?;
    Ok(())
}
