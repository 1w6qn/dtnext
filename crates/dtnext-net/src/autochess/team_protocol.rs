//! AutoChess team service payloads for the installed client.
//!
//! Evidence is GameAssembly.dll SHA256
//! CF7956BF88A61986859EF55C026D231713E2D12CF69FFD9A19779AB491CF76FF.
//! TeamStatus.Read is RVA 0x294ee90, PlayerStatus.Read is 0x2950d20,
//! StrategyDecisionBrief.Read is 0x2951a20, and STSceneInfo.Read is 0x20d5200.
//! The 2.7.71 season layout follows AutoChessTeamStatus.Read (0x279a650)
//! and MsgAutoChessPlayerStatus.Read (0x279b3a0).

use std::io;

use super::codec::{Reader, SceneInfo, Writer};

pub mod message_id {
    pub const LEAVE_UP: u32 = 603;
    pub const LEAVE_DN: u32 = 604;
    pub const CHAT_UP: u32 = 615;
    pub const CHAT_DN: u32 = 616;
    pub const KICK_UP: u32 = 617;
    pub const KICK_DN: u32 = 618;
    pub const STATUS_DN: u32 = 802;
    pub const PLAYER_STATE_DN: u32 = 804;
    pub const READY_IN_ROOM_UP: u32 = 805;
    pub const ENEMY_ASSIGN_READY_UP: u32 = 807;
    pub const CHOOSE_STRATEGY_UP: u32 = 809;
    pub const CHOOSE_STRATEGY_DN: u32 = 810;
    pub const START_MATCH_UP: u32 = 813;
    pub const BACK_TEAM_UP: u32 = 815;
    pub const CHANGE_MODE_UP: u32 = 817;
    pub const CHANGE_MODE_DN: u32 = 818;
    pub const CHANGE_MATCH_OPTION_UP: u32 = 819;
    pub const CHANGE_MATCH_OPTION_DN: u32 = 820;
    pub const MATCH_RESULT_DN: u32 = 822;
    pub const GET_NAME_CARD_UP: u32 = 823;
    pub const GET_NAME_CARD_DN: u32 = 824;
    pub const CANCEL_MATCH_UP: u32 = 825;
    pub const CHANGE_MATCH_FLAG_UP: u32 = 827;
    pub const CHANGE_MATCH_FLAG_DN: u32 = 828;
    pub const CHANGE_BOND_GROUP_UP: u32 = 829;
    pub const CHANGE_BOND_GROUP_DN: u32 = 830;
    pub const DIY_CHOOSE_READY_UP: u32 = 831;
    pub const DIY_CHOOSE_READY_DN: u32 = 832;
    pub const DIY_CHOOSE_REVOKE_UP: u32 = 833;
}

pub mod team_state {
    pub const NONE: i8 = 0;
    pub const BUILDING: i8 = 1;
    pub const MATCHING: i8 = 2;
    pub const MATCH_SUCCEEDED: i8 = 3;
    pub const ENTER: i8 = 4;
    pub const INFO_SHOW: i8 = 5;
    pub const STRATEGY_CHOOSE: i8 = 6;
    pub const ENTER_BATTLE_COUNT_DOWN: i8 = 7;
    pub const IN_BATTLE: i8 = 8;
    pub const END: i8 = 9;
    pub const DIY_CHOOSE: i8 = 10;
}

pub mod player_state {
    pub const BUILDING_NOT_READY: i8 = 0;
    pub const BUILDING_READY: i8 = 1;
    pub const MATCHING: i8 = 2;
    pub const MATCH_FAILED: i8 = 3;
    pub const ENTER: i8 = 4;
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
    pub const MISS: i8 = 1;
    pub const OFFLINE: i8 = 2;
}

pub mod match_mode_range {
    pub const WIDE: i8 = 0;
    pub const PRECISE: i8 = 1;
}

pub mod kick_reason {
    pub const DISBAND: i8 = 0;
    pub const DISLIKE: i8 = 1;
    pub const TIMEOUT: i8 = 2;
    pub const MATE_FAIL: i8 = 3;
    pub const SCENE_START_FAIL: i8 = 4;
}

pub mod match_result_code {
    pub const SUCCESS: u8 = 0;
    pub const CANCEL: u8 = 1;
    pub const TIMEOUT: u8 = 2;
}

#[derive(Clone, PartialEq, Eq)]
pub struct TeamStatus<'a> {
    pub team_state_end_ts: i64,
    pub state: i8,
    pub match_flag: bool,
    pub mode_range: i8,
    pub mode_id: &'a str,
    pub owner_uid: &'a str,
    pub monster_keys: Vec<&'a str>,
    pub boss_id: &'a str,
    pub players: Vec<PlayerStatus<'a>>,
    pub scene: SceneInfo<'a>,
    pub strategy_decision_brief: StrategyDecisionBrief<'a>,
    pub stage_id: &'a str,
}

impl<'a> TeamStatus<'a> {
    pub fn decode(body: &'a [u8]) -> io::Result<Self> {
        let mut reader = Reader::new(body);
        let status = Self::read(&mut reader)?;
        reader.finish()?;
        Ok(status)
    }

    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let mut writer = Writer::new();
        self.write(&mut writer)?;
        Ok(writer.into_inner())
    }

    pub fn encode_season(&self, banned_bonds: &[&str]) -> io::Result<Vec<u8>> {
        let mut writer = Writer::new();
        self.write_layout(&mut writer, Some(banned_bonds))?;
        Ok(writer.into_inner())
    }

    pub fn read(reader: &mut Reader<'a>) -> io::Result<Self> {
        Ok(Self {
            team_state_end_ts: reader.read_i64()?,
            state: reader.read_i8()?,
            match_flag: reader.read_bool()?,
            mode_range: reader.read_i8()?,
            mode_id: reader.read_string2()?,
            owner_uid: reader.read_string2()?,
            monster_keys: reader.read_list2(|reader| reader.read_string2())?,
            boss_id: reader.read_string2()?,
            players: reader.read_list2(PlayerStatus::read)?,
            scene: read_scene_info(reader)?,
            strategy_decision_brief: StrategyDecisionBrief::read(reader)?,
            stage_id: reader.read_string2()?,
        })
    }

    pub fn write(&self, writer: &mut Writer) -> io::Result<()> {
        self.write_layout(writer, None)
    }

    fn write_layout(&self, writer: &mut Writer, banned_bonds: Option<&[&str]>) -> io::Result<()> {
        writer
            .write_i64(self.team_state_end_ts)
            .write_i8(self.state)
            .write_bool(self.match_flag)
            .write_i8(self.mode_range);
        writer.write_string2(self.mode_id)?;
        writer.write_string2(self.owner_uid)?;
        if let Some(banned_bonds) = banned_bonds {
            writer.write_list2(banned_bonds, |writer, value| {
                writer.write_string2(value)?;
                Ok(())
            })?;
        }
        writer.write_list2(&self.monster_keys, |writer, value| {
            writer.write_string2(value)?;
            Ok(())
        })?;
        writer.write_string2(self.boss_id)?;
        writer.write_list2(&self.players, |writer, player| {
            player.write(writer, banned_bonds.is_some())
        })?;
        self.scene.write(writer)?;
        self.strategy_decision_brief.write(writer)?;
        if banned_bonds.is_none() {
            writer.write_string2(self.stage_id)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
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

impl<'a> PlayerStatus<'a> {
    pub fn read(reader: &mut Reader<'a>) -> io::Result<Self> {
        Ok(Self {
            uid: reader.read_string2()?,
            nick_name: reader.read_string2()?,
            nick_number: reader.read_string2()?,
            avatar_type: reader.read_string2()?,
            avatar_id: reader.read_string2()?,
            secretary: reader.read_string2()?,
            secretary_skin_id: reader.read_string2()?,
            secretary_skin_sp: reader.read_bool()?,
            name_card_skin_id: reader.read_string2()?,
            name_card_skin_template: reader.read_i8()?,
            title: reader.read_list2(|reader| reader.read_string2())?,
            strategy: reader.read_string2()?,
            level: reader.read_i32()?,
            state: reader.read_i8()?,
            connection_state: reader.read_i8()?,
            joint_ts: reader.read_i32()?,
            medal_count: reader.read_i32()?,
            gs_channel: reader.read_u8()?,
            current_option_id: reader.read_i8()?,
            banned_options: reader.read_list2(BannedOption::read)?,
            diy_chess_identifiers: reader.read_list2(|reader| reader.read_i16())?,
        })
    }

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
        writer.write_list2(&self.title, |writer, value| {
            writer.write_string2(value)?;
            Ok(())
        })?;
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannedOption<'a> {
    pub option_id: i8,
    pub banned_units: Vec<BannedUnit<'a>>,
}

impl<'a> BannedOption<'a> {
    /// BannedOption.Read, RVA 0x29501e0.
    pub fn read(reader: &mut Reader<'a>) -> io::Result<Self> {
        Ok(Self {
            option_id: reader.read_i8()?,
            banned_units: reader.read_list2(BannedUnit::read)?,
        })
    }

    pub fn write(&self, writer: &mut Writer) -> io::Result<()> {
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

impl<'a> BannedUnit<'a> {
    /// BannedUnit.Read (0x2950260) uses ReadListInt16 for its List<int> field.
    pub fn read(reader: &mut Reader<'a>) -> io::Result<Self> {
        Ok(Self {
            bond_id: reader.read_string2()?,
            chess_identifiers: reader.read_list2(|reader| reader.read_i16())?,
        })
    }

    pub fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer.write_string2(self.bond_id)?;
        write_identifiers(writer, &self.chess_identifiers)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrategyDecisionBrief<'a> {
    pub round_finish_ts: i64,
    pub can_skip: bool,
    pub current_uid: &'a str,
    pub choices: Vec<StrategyChoice<'a>>,
}

impl<'a> StrategyDecisionBrief<'a> {
    pub fn read(reader: &mut Reader<'a>) -> io::Result<Self> {
        Ok(Self {
            round_finish_ts: reader.read_i64()?,
            can_skip: reader.read_bool()?,
            current_uid: reader.read_string2()?,
            choices: reader.read_list2(StrategyChoice::read)?,
        })
    }

    pub fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer
            .write_i64(self.round_finish_ts)
            .write_bool(self.can_skip);
        writer.write_string2(self.current_uid)?;
        writer.write_list2(&self.choices, |writer, choice| choice.write(writer))?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrategyChoice<'a> {
    pub uid: &'a str,
    pub strategy: &'a str,
    pub pass_count: i32,
}

impl<'a> StrategyChoice<'a> {
    /// MsgStrategyChoice.Read, RVA 0x2951370.
    pub fn read(reader: &mut Reader<'a>) -> io::Result<Self> {
        Ok(Self {
            uid: reader.read_string2()?,
            strategy: reader.read_string2()?,
            pass_count: reader.read_i32()?,
        })
    }

    pub fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer.write_string2(self.uid)?;
        writer.write_string2(self.strategy)?;
        writer.write_i32(self.pass_count);
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MatchResult<'a> {
    pub ret_code: u8,
    pub address: &'a str,
    pub team_id: &'a str,
    pub team_token: &'a str,
}

impl<'a> MatchResult<'a> {
    /// ResponseProtocol.OnRead (0x555c510) directly reads this body (0x294b020).
    pub fn read(reader: &mut Reader<'a>) -> io::Result<Self> {
        Ok(Self {
            ret_code: reader.read_u8()?,
            address: reader.read_string2()?,
            team_id: reader.read_string2()?,
            team_token: reader.read_string2()?,
        })
    }

    pub fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer.write_u8(self.ret_code);
        writer.write_string2(self.address)?;
        writer.write_string2(self.team_id)?;
        writer.write_string2(self.team_token)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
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
            // AutoChessTeamChooseStrategyUp.OnWrite, RVA 0x294be50.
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
            // AutoChessTeamDiyChooseReadyUp.OnWrite, RVA 0x294c050.
            message_id::DIY_CHOOSE_READY_UP => Self::DiyChooseReady {
                selected_identifiers: reader.read_list2(|reader| reader.read_i16())?,
            },
            message_id::DIY_CHOOSE_REVOKE_UP => Self::DiyChooseRevoke,
            _ => return Ok(None),
        };
        reader.finish()?;
        Ok(Some(request))
    }

    pub fn message_id(&self) -> u32 {
        match self {
            Self::Leave => message_id::LEAVE_UP,
            Self::Chat { .. } => message_id::CHAT_UP,
            Self::Kick { .. } => message_id::KICK_UP,
            Self::ReadyInRoom { .. } => message_id::READY_IN_ROOM_UP,
            Self::EnemyAssignReady { .. } => message_id::ENEMY_ASSIGN_READY_UP,
            Self::ChooseStrategy { .. } => message_id::CHOOSE_STRATEGY_UP,
            Self::StartMatch => message_id::START_MATCH_UP,
            Self::BackTeam => message_id::BACK_TEAM_UP,
            Self::ChangeMode { .. } => message_id::CHANGE_MODE_UP,
            Self::ChangeMatchOption { .. } => message_id::CHANGE_MATCH_OPTION_UP,
            Self::GetNameCard { .. } => message_id::GET_NAME_CARD_UP,
            Self::CancelMatch => message_id::CANCEL_MATCH_UP,
            Self::ChangeMatchFlag { .. } => message_id::CHANGE_MATCH_FLAG_UP,
            Self::ChangeBondGroup { .. } => message_id::CHANGE_BOND_GROUP_UP,
            Self::DiyChooseReady { .. } => message_id::DIY_CHOOSE_READY_UP,
            Self::DiyChooseRevoke => message_id::DIY_CHOOSE_REVOKE_UP,
        }
    }

    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let mut writer = Writer::new();
        match self {
            Self::Leave
            | Self::StartMatch
            | Self::BackTeam
            | Self::CancelMatch
            | Self::DiyChooseRevoke => {}
            Self::Chat {
                emoji_group,
                emoji_id,
            } => {
                writer.write_string2(emoji_group)?;
                writer.write_string2(emoji_id)?;
            }
            Self::Kick { uid } => {
                writer.write_string2(uid)?;
            }
            Self::ReadyInRoom { ready } | Self::EnemyAssignReady { ready } => {
                writer.write_bool(*ready);
            }
            Self::ChooseStrategy { skip, strategy } => {
                writer.write_bool(*skip);
                writer.write_string2(strategy)?;
            }
            Self::ChangeMode { mode_id } => {
                writer.write_string2(mode_id)?;
            }
            Self::ChangeMatchOption { option } => {
                writer.write_u8(*option);
            }
            Self::GetNameCard { request_id, uid } => {
                writer.write_i32(*request_id);
                writer.write_string2(uid)?;
            }
            Self::ChangeMatchFlag { match_flag } => {
                writer.write_bool(*match_flag);
            }
            Self::ChangeBondGroup { option_id } => {
                writer.write_i8(*option_id);
            }
            Self::DiyChooseReady {
                selected_identifiers,
            } => {
                write_identifiers(&mut writer, selected_identifiers)?;
            }
        }
        Ok(writer.into_inner())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum TeamNotification<'a> {
    Leave,
    Chat {
        uid: &'a str,
        emoji_group: &'a str,
        emoji_id: &'a str,
    },
    Kick {
        reason: i8,
    },
    Status(TeamStatus<'a>),
    PlayerState {
        state: u8,
        connection_state: u8,
        uid: &'a str,
    },
    StrategyDecision(StrategyDecisionBrief<'a>),
    ModeChanged {
        mode_id: &'a str,
    },
    MatchOptionChanged {
        option: u8,
    },
    MatchResult(MatchResult<'a>),
    NameCard {
        request_id: i32,
        json: &'a str,
    },
    MatchFlagChanged {
        match_flag: bool,
    },
    BondGroupChanged {
        option_id: i8,
    },
    DiyChooseReady {
        selected_identifiers: Vec<i16>,
    },
}

impl<'a> TeamNotification<'a> {
    pub fn decode(message_id: u32, body: &'a [u8]) -> io::Result<Option<Self>> {
        let mut reader = Reader::new(body);
        let notification = match message_id {
            message_id::LEAVE_DN => Self::Leave,
            message_id::CHAT_DN => Self::Chat {
                uid: reader.read_string2()?,
                emoji_group: reader.read_string2()?,
                emoji_id: reader.read_string2()?,
            },
            message_id::KICK_DN => Self::Kick {
                reason: reader.read_i8()?,
            },
            message_id::STATUS_DN => Self::Status(TeamStatus::read(&mut reader)?),
            // AutoChessTeamPlayerStateDn.OnRead, RVA 0x294c2f0.
            message_id::PLAYER_STATE_DN => Self::PlayerState {
                state: reader.read_u8()?,
                connection_state: reader.read_u8()?,
                uid: reader.read_string2()?,
            },
            message_id::CHOOSE_STRATEGY_DN => {
                Self::StrategyDecision(StrategyDecisionBrief::read(&mut reader)?)
            }
            message_id::CHANGE_MODE_DN => Self::ModeChanged {
                mode_id: reader.read_string2()?,
            },
            message_id::CHANGE_MATCH_OPTION_DN => Self::MatchOptionChanged {
                option: reader.read_u8()?,
            },
            message_id::MATCH_RESULT_DN => Self::MatchResult(MatchResult::read(&mut reader)?),
            // GetNameCardDn.OnRead RVA 0x2950440, with RRPairMsgProcessor prefix.
            message_id::GET_NAME_CARD_DN => Self::NameCard {
                request_id: reader.read_i32()?,
                json: reader.read_string2()?,
            },
            message_id::CHANGE_MATCH_FLAG_DN => Self::MatchFlagChanged {
                match_flag: reader.read_bool()?,
            },
            message_id::CHANGE_BOND_GROUP_DN => Self::BondGroupChanged {
                option_id: reader.read_i8()?,
            },
            message_id::DIY_CHOOSE_READY_DN => Self::DiyChooseReady {
                selected_identifiers: reader.read_list2(|reader| reader.read_i16())?,
            },
            _ => return Ok(None),
        };
        reader.finish()?;
        Ok(Some(notification))
    }

    pub fn message_id(&self) -> u32 {
        match self {
            Self::Leave => message_id::LEAVE_DN,
            Self::Chat { .. } => message_id::CHAT_DN,
            Self::Kick { .. } => message_id::KICK_DN,
            Self::Status(_) => message_id::STATUS_DN,
            Self::PlayerState { .. } => message_id::PLAYER_STATE_DN,
            Self::StrategyDecision(_) => message_id::CHOOSE_STRATEGY_DN,
            Self::ModeChanged { .. } => message_id::CHANGE_MODE_DN,
            Self::MatchOptionChanged { .. } => message_id::CHANGE_MATCH_OPTION_DN,
            Self::MatchResult(_) => message_id::MATCH_RESULT_DN,
            Self::NameCard { .. } => message_id::GET_NAME_CARD_DN,
            Self::MatchFlagChanged { .. } => message_id::CHANGE_MATCH_FLAG_DN,
            Self::BondGroupChanged { .. } => message_id::CHANGE_BOND_GROUP_DN,
            Self::DiyChooseReady { .. } => message_id::DIY_CHOOSE_READY_DN,
        }
    }

    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let mut writer = Writer::new();
        match self {
            Self::Leave => {}
            Self::Chat {
                uid,
                emoji_group,
                emoji_id,
            } => {
                writer.write_string2(uid)?;
                writer.write_string2(emoji_group)?;
                writer.write_string2(emoji_id)?;
            }
            Self::Kick { reason } => {
                writer.write_i8(*reason);
            }
            Self::Status(status) => status.write(&mut writer)?,
            Self::PlayerState {
                state,
                connection_state,
                uid,
            } => {
                writer.write_u8(*state).write_u8(*connection_state);
                writer.write_string2(uid)?;
            }
            Self::StrategyDecision(brief) => brief.write(&mut writer)?,
            Self::ModeChanged { mode_id } => {
                writer.write_string2(mode_id)?;
            }
            Self::MatchOptionChanged { option } => {
                writer.write_u8(*option);
            }
            Self::MatchResult(result) => result.write(&mut writer)?,
            Self::NameCard { request_id, json } => {
                writer.write_i32(*request_id);
                writer.write_string2(json)?;
            }
            Self::MatchFlagChanged { match_flag } => {
                writer.write_bool(*match_flag);
            }
            Self::BondGroupChanged { option_id } => {
                writer.write_i8(*option_id);
            }
            Self::DiyChooseReady {
                selected_identifiers,
            } => {
                write_identifiers(&mut writer, selected_identifiers)?;
            }
        }
        Ok(writer.into_inner())
    }
}

fn read_scene_info<'a>(reader: &mut Reader<'a>) -> io::Result<SceneInfo<'a>> {
    Ok(SceneInfo {
        scene_id: reader.read_string2()?,
        address: reader.read_string2()?,
        token: reader.read_string2()?,
    })
}

fn write_identifiers(writer: &mut Writer, identifiers: &[i16]) -> io::Result<()> {
    writer.write_list2(identifiers, |writer, identifier| {
        writer.write_i16(*identifier);
        Ok(())
    })?;
    Ok(())
}
