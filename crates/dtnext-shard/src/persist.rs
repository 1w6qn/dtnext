//! 分片持久化（M1）：命令日志（WAL）、快照、冷存储与启动恢复。
//!
//! 目录布局（每个分片一个子目录）：
//!
//!   <log_dir>/shard-<id>/
//!     wal-<first_seq>.log   命令日志（DTL2 帧，追加写；每次快照后换新文件）
//!     snapshot.bin          快照（blob 区 + 索引 + 48B footer；启动只读索引，懒加载）
//!     cold.log              LRU 淘汰玩家的状态（DTC1 帧；快照后可清空）
//!
//! 一致性语义：
//! - 位于内存中的玩家，每个改变状态的操作先写 WAL（write-ahead），再改状态；
//! - 快照 seq=S 表示"包含所有 seq<S 的 WAL 记录对应的状态"；写完快照后删除被覆盖的
//!   WAL 文件，并从 seq=S 开新文件；
//! - 启动按帧校验 WAL，按 uid 保存 seq>=S 的记录位置；玩家首次访问时读取并重放自己的尾部记录；
//! - 快照 hash = 按 uid 排序对 (uid, blob) 做 FNV-1a 64；用于人工校验/后续 replay 工具。

use std::collections::{BTreeSet, HashMap, hash_map::Entry};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use dtnext_state::PlayerState;
use serde_json::{Map, Value};

/// 返回候选状态中相对当前状态真正变化的持久化分区。
///
/// 持久化脏位可能来自更早的操作。跳过仍与当前状态共享内容的分区，
/// 对其余分区比较实际值，避免把写后恢复原值的操作写入 WAL。
pub(super) fn changed_partitions(
    current: &mut PlayerState,
    staged: &mut PlayerState,
) -> Map<String, Value> {
    let keys: Vec<String> = staged
        .persist_dirty_partitions()
        .into_iter()
        .map(str::to_owned)
        .collect();
    changed_partitions_for(current, staged, keys)
}

pub(super) fn changed_partitions_for<I, K>(
    current: &mut PlayerState,
    staged: &mut PlayerState,
    keys: I,
) -> Map<String, Value>
where
    I: IntoIterator<Item = K>,
    K: AsRef<str>,
{
    let mut changed = Map::new();
    for key in keys {
        let key = key.as_ref();
        if current.shares_partition(staged, key) {
            continue;
        }
        let value = staged.get(&[key]);
        if value != current.get(&[key]) {
            if let Some(value) = value {
                changed.insert(key.to_owned(), value);
            }
        }
    }
    changed
}

/// WAL 记录 magic（DTL2：uid 级命令日志）。
pub const LOG_MAGIC: &[u8; 4] = b"DTL2";
/// 加载期玩家字段修复：version=1 + 冻结分区 patch（含隐藏的原值备份）。
pub const OP_SAVE_REPAIR: u16 = 271;
/// 快照 footer magic。
pub const SNAP_MAGIC: &[u8; 4] = b"DTSF";
/// 冷存储帧 magic。
pub const COLD_MAGIC: &[u8; 4] = b"DTC1";

/// WAL 操作码：syncData（重放 = 判新会话写 lastOnlineTs/pushFlags.status、跨天刷新任务与勋章，见 apply_record）。
pub const OP_SYNC_DATA: u16 = 1;
/// WAL 操作码：useItem（payload = {itemId,instId,count}，ts=请求 now）。
pub const OP_USE_ITEM: u16 = 2;
// 3：旧基建同步，已退役，不再分配。
/// WAL 操作码：building/settleManufacture（payload = {roomSlotIdList,supplement}，ts=请求 now）。
pub const OP_SETTLE_MANUFACTURE: u16 = 4;
/// WAL 操作码：building/assignChar（payload = {roomSlotId,charInstIdList}，ts=请求 now）。
pub const OP_ASSIGN_CHAR: u16 = 5;
/// WAL 操作码：building/batchChangeWorkChar（payload = {roomSlotId?,charInstIdList?}，ts=请求 now）。
pub const OP_BATCH_CHANGE_WORK_CHAR: u16 = 6;

/// 模块 #2：/building/batchRestChar（显式清岗 + 自动补宿舍）。
pub const OP_BATCH_REST_CHAR: u16 = 12;

/// /building/useOnePresetQueue：payload 可含 index；显式索引应用该组，缺省兼容旧自动推荐。
pub const OP_USE_ONE_PRESET_QUEUE: u16 = 13;

/// /building/changeBGM：payload {musicId}，重放按同一权威表校验后写 selected/inUse。
pub const OP_CHANGE_BGM: u16 = 17;

/// 历史副手名单记录：payload {type,charInstId}。实时写入由 OP_USER_COMMIT_V2 保存分区结果。
pub const OP_SET_BUILDING_ASSIST: u16 = 18;
/// 模块 #2：/building/addPresetQueue（payload = {slotId,charInstIdList?}，ts=请求 now）。
pub const OP_ADD_PRESET_QUEUE: u16 = 14;
/// 模块 #2：/building/deletePresetQueue（payload = {slotId,index?}，ts=请求 now）。
pub const OP_DELETE_PRESET_QUEUE: u16 = 15;
/// 模块 #2：/building/editPresetQueue（payload = {slotId,index?,queue}，ts=请求 now）。
pub const OP_EDIT_PRESET_QUEUE: u16 = 16;
/// WAL 操作码：building/changeManufactureSolution（payload = {roomSlotId,targetFormulaId,solutionCount}）。
pub const OP_CHANGE_MANUFACTURE_SOLUTION: u16 = 7;
/// 建造房间（payload {roomSlotId, roomId}；重放按条件重新判定，成本扣减幂等来自状态）。
pub const OP_BUILD_ROOM: u16 = 8;
/// /building/upgradeRoom：payload {roomSlotId,targetLevel}，重放=重新过解锁/成本/电力校验。
pub const OP_UPGRADE_ROOM: u16 = 9;
/// /building/completeUpgradeRoom：v2 为 {version,roomSlotId,targetLevel}；旧空 payload 保留全量完工。
pub const OP_COMPLETE_UPGRADE_ROOM: u16 = 10;
/// /building/degradeRoom：payload {roomSlotId}。
pub const OP_DEGRADE_ROOM: u16 = 11;
/// 加工站合成（payload {formulaId, times}；合成是确定性的，重放逐字重算）。
pub const OP_WORKSHOP_SYNTHESIS: u16 = 19;
pub const OP_BUY_LABOR: u16 = 20;

/// 模块 #2：/building/setPrivateDormOwner（payload = {slotId,charInstId?}，ts=请求 now）。
pub const OP_SET_PRIVATE_DORM_OWNER: u16 = 21;

/// 清理未开辟的建造区域（payload = {roomSlotId}）。
/// 不复用旧编号 22，旧空操作不能在重放时扣费。
pub const OP_CLEAR_CONSTRUCTION_SLOT: u16 = 379;
pub const OP_BACKFLOW: u16 = 380;
/// 基建快进，分区与操作序号由 OP_USER_COMMIT_V2 原子保存。
pub const OP_BUILDING_FAST_FORWARD: u16 = 381;
/// 名片勋章展示列表；实际改动通过 OP_USER_COMMIT_V2 原子保存。
pub const OP_SET_CARD_SHOW_MEDALS: u16 = 382;
/// 界面配置随机轮换开关；与选中预设的改变一起提交。
pub const OP_CHAR_ROTATION_SET_PRESET_RANDOM: u16 = 383;

/// 模块 #2：/building/changePresetName（payload = {slotId,name?}，ts=请求 now）。
pub const OP_CHANGE_PRESET_NAME: u16 = 37;

/// 模块 #2：/building/saveDiyPresetSolution（payload = {name?,solutionId?,solution}，ts=请求 now）。
pub const OP_SAVE_DIY_PRESET_SOLUTION: u16 = 38;

/// 模块 #2：/building/changeDiySolution（payload = {roomSlotId,solution}，ts=请求 now）。
pub const OP_CHANGE_DIY_SOLUTION: u16 = 39;

/// 模块 #2：/building/editLockQueue（payload = {lockPos?,slotId?,locked?}，ts=请求 now）。
pub const OP_EDIT_LOCK_QUEUE: u16 = 40;

/// 模块 #2：/building/accelerateSolution（payload = {slotId,cost?}，ts=请求 now）。
pub const OP_ACCELERATE_SOLUTION: u16 = 41;

/// 模块 #2：/building/upgradeSpecialization（payload = {charInstId,skillIndex,instant}）。
pub const OP_UPGRADE_SPECIALIZATION: u16 = 42;

/// 模块 #2：/building/completeUpgradeSpecialization（payload = {charInstId,targetSkill}）。
pub const OP_COMPLETE_UPGRADE_SPECIALIZATION: u16 = 43;

/// 社交：好友申请红点（payload = {key,value}，重放=写 pushFlags[key]）。
pub const OP_SET_PUSH_FLAG: u16 = 44;

/// 模块 #2：/building/visitBuilding（payload = {friendId}，ts=请求 now；访客信用每日计次）。
pub const OP_VISIT_BUILDING: u16 = 45;

/// 退役：旧助战名单日志，编号保留。
pub const OP_SET_ASSIST_CHAR_LIST: u16 = 46;

/// 退役：旧名片勋章日志，编号保留。
pub const OP_SET_CARD_SHOW_MEDAL: u16 = 47;

/// 退役：旧信用领取日志，编号保留。
pub const OP_RECEIVE_SOCIAL_POINT: u16 = 48;
pub const OP_CHANGE_SECRETARY: u16 = 49;
pub const OP_CHANGE_AVATAR: u16 = 50;
pub const OP_CHANGE_RESUME: u16 = 51;
pub const OP_BIND_NICK_NAME: u16 = 52;
pub const OP_USE_RENAME_CARD: u16 = 53;
pub const OP_BUY_AP: u16 = 54;
pub const OP_EXCHANGE_DIAMOND_SHARD: u16 = 55;
pub const OP_USE_ITEMS: u16 = 56;

/// 模块 #4：/mission/confirmMission（payload = {missionId}，ts=请求 now）。
pub const OP_CONFIRM_MISSION: u16 = 57;

/// 模块 #4：/mission/confirmMissionList（payload = {missionIds}，ts=请求 now）。
pub const OP_CONFIRM_MISSION_LIST: u16 = 58;

/// 模块 #4：/mission/autoConfirmMissions（payload = {type}，ts=请求 now）。
pub const OP_AUTO_CONFIRM_MISSIONS: u16 = 59;

/// 模块 #4：/mission/confirmMissionGroup（payload = {missionGroupId}，ts=请求 now）。
pub const OP_CONFIRM_MISSION_GROUP: u16 = 60;

/// 模块 #4：/mission/confirmMultiGroupMissionList（payload = {missionGroupIds}，ts=请求 now）。
pub const OP_CONFIRM_MULTI_GROUP_MISSION_LIST: u16 = 61;

/// 模块 #4：/mission/exchangeMissionRewards（payload = {targetRewardsId}，ts=请求 now）。
pub const OP_EXCHANGE_MISSION_REWARDS: u16 = 62;

/// 模块 #5：/charBuild/setDefaultSkill（payload {charInstId, defaultSkillIndex}）。
pub const OP_SET_DEFAULT_SKILL: u16 = 63;
/// 模块 #5：/charBuild/upgradeSkill（payload {charInstId, targetLevel}）。
pub const OP_UPGRADE_SKILL: u16 = 64;
/// 模块 #5：/charBuild/changeCharSkin（payload {charInstId, skinId}）。
pub const OP_CHANGE_CHAR_SKIN: u16 = 65;
/// 模块 #5：/charBuild/changeCharTemplate（payload {charInstId, templateId}）。
pub const OP_CHANGE_CHAR_TEMPLATE: u16 = 66;
/// 模块 #5：/charBuild/changeSkinSpState（payload {skinId, isSpecial}）。
pub const OP_CHANGE_SKIN_SP_STATE: u16 = 67;
/// 模块 #5：/charBuild/boostPotential（payload {charInstId, itemId, targetRank}）。
pub const OP_BOOST_POTENTIAL: u16 = 68;
/// 模块 #5：/charBuild/setCharVoiceLan（payload {charList, voiceLan}）。
pub const OP_SET_CHAR_VOICE_LAN: u16 = 69;
/// 模块 #5：/charBuild/batchSetCharVoiceLan（payload {voiceLan}）。
pub const OP_BATCH_SET_CHAR_VOICE_LAN: u16 = 70;
/// 模块 #5：/char/changeMarkStar（payload {set}）。
pub const OP_CHANGE_MARK_STAR: u16 = 71;

/// 模块 #6：/charBuild/upgradeChar（payload {charInstId,expMats}）。
pub const OP_UPGRADE_CHAR: u16 = 72;
/// 模块 #6：/charBuild/evolveChar（payload {charInstId,destEvolvePhase}）。
pub const OP_EVOLVE_CHAR: u16 = 73;
/// 模块 #6：/charBuild/evolveCharUseItem（payload {charInstId,itemId}）。
pub const OP_EVOLVE_CHAR_USE_ITEM: u16 = 74;
/// 模块 #6：/charBuild/upgradeCharLevelMaxUseItem（payload {charInstId,itemId}）。
pub const OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM: u16 = 75;
/// 模块 #6：/charBuild/upgradeSpecializedSkillUseItem（payload {charInstId,skillIndex,itemId}）。
pub const OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM: u16 = 76;
/// 模块 #6：/charBuild/setEquipment（payload {charInstId,templateId?,equipId}）。
pub const OP_SET_EQUIPMENT: u16 = 77;
/// 模块 #6：/charBuild/unlockEquipment（payload {charInstId,templateId?,equipId}）。
pub const OP_UNLOCK_EQUIPMENT: u16 = 78;
/// 模块 #6：/charBuild/upgradeEquipment（payload {charInstId,templateId?,equipId,targetLevel}）。
pub const OP_UPGRADE_EQUIPMENT: u16 = 79;

/// 模块 #7：/homeTheme/change（payload {themeId}）。
pub const OP_SET_HOME_THEME: u16 = 80;
/// 模块 #7：/background/setBackground（payload {bgId}）。
pub const OP_SET_BACKGROUND: u16 = 81;
/// 模块 #7：/setting/perf/setLowPower（payload {newValue}）。
pub const OP_SET_LOW_POWER: u16 = 82;
/// 模块 #7：/npcAudio/changeLan（payload {charId,voiceLan}）。
pub const OP_NPC_AUDIO_CHANGE_LAN: u16 = 83;
/// 模块 #7：/charRotation/setCurrent（payload {instId}）。
pub const OP_CHAR_ROTATION_SET_CURRENT: u16 = 84;
/// 模块 #7：/charRotation/createPreset（payload {}）。
pub const OP_CHAR_ROTATION_CREATE_PRESET: u16 = 85;
/// 模块 #7：/charRotation/deletePreset（payload {instId}）。
pub const OP_CHAR_ROTATION_DELETE_PRESET: u16 = 86;
/// 模块 #7：/charRotation/updatePreset（payload {instId,data}）。
pub const OP_CHAR_ROTATION_UPDATE_PRESET: u16 = 87;
/// 模块 #2：/building/settleSale（payload = {roomSlotIdList}，ts=请求 now）。
pub const OP_SETTLE_SALE: u16 = 23;

/// 模块 #2：/building/deliveryOrder（payload = {slotId,orderId?}，ts=请求 now）。
pub const OP_DELIVERY_ORDER: u16 = 24;

/// 模块 #2：/building/deliveryBatchOrder（payload = {slotList}，ts=请求 now）。
pub const OP_DELIVERY_BATCH_ORDER: u16 = 25;

/// 模块 #2：/building/accelerateOrder（payload = {slotId,orderId,cost?}，ts=请求 now）。
pub const OP_ACCELERATE_ORDER: u16 = 26;

/// 模块 #2：会客室/线索（payload = {op, 参数...}，ts=请求 now；11 个端点共用）。
pub const OP_CLUE: u16 = 27;

/// 快照文件名。
pub const SNAPSHOT_FILE: &str = "snapshot.bin";
/// 冷存储文件名。
pub const COLD_FILE: &str = "cold.log";

const SNAP_FOOTER_LEN: u64 = 4 + 8 + 4 + 4 + 8 + 8 + 8 + 4; // 48
const WAL_HEADER_LEN: usize = 4 + 8 + 8 + 2;
const WAL_TAIL_LEN: usize = 2 + 4 + 4;
const COLD_HEADER_LEN: u64 = 4 + 8 + 2;

#[allow(dead_code)]
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
#[allow(dead_code)]
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

#[allow(dead_code)]
fn fnv1a_add(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// 一条 WAL 记录。
#[derive(Debug, Clone)]
pub struct Record {
    pub seq: u64,
    pub ts: i64,
    pub uid: String,
    pub op: u16,
    pub payload: Vec<u8>,
}

pub(super) struct PendingRecord {
    seq: u64,
    ts: i64,
    op: u16,
    payload: PendingPayload,
}

enum PendingPayload {
    Wal {
        path: Arc<PathBuf>,
        offset: u64,
        len: u32,
        crc: u32,
    },
    Owned(Vec<u8>),
}

impl PendingRecord {
    pub(super) fn save_import(seq: u64, payload: Vec<u8>) -> Self {
        Self {
            seq,
            ts: 0,
            op: OP_SAVE_IMPORT,
            payload: PendingPayload::Owned(payload),
        }
    }
}

/// 先读取并验证整个 UID 的尾部，防止读错时留下部分重放的副作用。
pub(super) fn load_pending(uid: &str, records: &[PendingRecord], base: u64) -> Result<Vec<Record>> {
    let mut files: HashMap<&Path, (File, u64)> = HashMap::new();
    let mut loaded = Vec::new();
    for record in records.iter().filter(|record| record.seq >= base) {
        let payload = match &record.payload {
            PendingPayload::Owned(payload) => payload.clone(),
            PendingPayload::Wal {
                path,
                offset,
                len,
                crc,
            } => {
                let (file, file_len) = match files.entry(path.as_path()) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => {
                        let file = File::open(path.as_path())
                            .with_context(|| format!("open wal {}", path.display()))?;
                        let file_len = file.metadata()?.len();
                        entry.insert((file, file_len))
                    }
                };
                if *offset > *file_len || u64::from(*len) > *file_len - *offset {
                    bail!("truncated wal {} at seq {}", path.display(), record.seq);
                }
                let mut payload = vec![0; *len as usize];
                file.seek(SeekFrom::Start(*offset))
                    .and_then(|_| file.read_exact(&mut payload))
                    .with_context(|| format!("read wal {} seq {}", path.display(), record.seq))?;
                if crc32fast::hash(&payload) != *crc {
                    bail!("invalid CRC in wal {} seq {}", path.display(), record.seq);
                }
                payload
            }
        };
        loaded.push(Record {
            seq: record.seq,
            ts: record.ts,
            uid: uid.to_owned(),
            op: record.op,
            payload,
        });
    }
    Ok(loaded)
}

/// 把一条记录编码成 DTL2 帧：magic|seq u64|ts i64|uid_len u16|uid|op u16|payload_len u32|crc u32|payload。
fn encode_frame(seq: u64, ts: i64, uid: &str, op: u16, payload: &[u8]) -> Vec<u8> {
    let uid_bytes = uid.as_bytes();
    let mut frame =
        Vec::with_capacity(WAL_HEADER_LEN + uid_bytes.len() + WAL_TAIL_LEN + payload.len());
    frame.extend_from_slice(LOG_MAGIC);
    frame.extend_from_slice(&seq.to_le_bytes());
    frame.extend_from_slice(&(ts as u64).to_le_bytes());
    frame.extend_from_slice(&(uid_bytes.len() as u16).to_le_bytes());
    frame.extend_from_slice(uid_bytes);
    frame.extend_from_slice(&op.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&crc32fast::hash(payload).to_le_bytes());
    frame.extend_from_slice(payload);
    frame
}

struct WalScan {
    records: Vec<(String, PendingRecord)>,
    max_seq: Option<u64>,
    valid_bytes: u64,
    bytes: u64,
}

fn read_wal_bytes(reader: &mut impl Read, out: &mut [u8]) -> io::Result<bool> {
    match reader.read_exact(out) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(err) => Err(err),
    }
}

/// 遇到撕裂或坏帧即停止；覆盖范围内的 payload 也校验，但不保存位置。
fn scan_wal(path: &Path, base: u64) -> Result<WalScan> {
    let file = File::open(path).with_context(|| format!("open wal {}", path.display()))?;
    let bytes = file.metadata()?.len();
    let mut reader = BufReader::new(file);
    let path = Arc::new(path.to_owned());
    let mut records = Vec::new();
    let mut max_seq = None::<u64>;
    let mut offset = 0;
    let mut uid_bytes = Vec::new();
    let mut payload_chunk = [0; 64 * 1024];
    'frames: while bytes - offset >= WAL_HEADER_LEN as u64 {
        let mut header = [0; WAL_HEADER_LEN];
        if !read_wal_bytes(&mut reader, &mut header)? || &header[..4] != LOG_MAGIC {
            break;
        }
        let seq = u64::from_le_bytes(header[4..12].try_into().unwrap());
        let ts = i64::from_le_bytes(header[12..20].try_into().unwrap());
        let uid_len = u16::from_le_bytes(header[20..22].try_into().unwrap()) as usize;
        let metadata_bytes = (WAL_HEADER_LEN + uid_len + WAL_TAIL_LEN) as u64;
        if metadata_bytes > bytes - offset {
            break;
        }
        uid_bytes.resize(uid_len, 0);
        let mut tail = [0; WAL_TAIL_LEN];
        if !read_wal_bytes(&mut reader, &mut uid_bytes)?
            || !read_wal_bytes(&mut reader, &mut tail)?
        {
            break;
        }
        let uid = match std::str::from_utf8(&uid_bytes) {
            Ok(uid) => uid,
            Err(_) => break,
        };
        let op = u16::from_le_bytes(tail[..2].try_into().unwrap());
        let len = u32::from_le_bytes(tail[2..6].try_into().unwrap());
        let crc = u32::from_le_bytes(tail[6..10].try_into().unwrap());
        let payload_offset = offset + metadata_bytes;
        if u64::from(len) > bytes - payload_offset {
            break;
        }
        let mut hasher = crc32fast::Hasher::new();
        let mut remaining = len as usize;
        while remaining > 0 {
            let chunk_len = remaining.min(payload_chunk.len());
            let chunk = &mut payload_chunk[..chunk_len];
            if !read_wal_bytes(&mut reader, chunk)? {
                break 'frames;
            }
            hasher.update(chunk);
            remaining -= chunk_len;
        }
        if hasher.finalize() != crc {
            break;
        }
        max_seq = Some(max_seq.map_or(seq, |previous| previous.max(seq)));
        if seq >= base {
            let record = PendingRecord {
                seq,
                ts,
                op,
                payload: PendingPayload::Wal {
                    path: Arc::clone(&path),
                    offset: payload_offset,
                    len,
                    crc,
                },
            };
            records.push((uid.to_owned(), record));
        }
        offset = payload_offset + u64::from(len);
    }
    Ok(WalScan {
        records,
        max_seq,
        valid_bytes: offset,
        bytes,
    })
}

/// 解析文件名 wal-<start_seq>.log 的起始序号。
fn wal_start_seq(name: &str) -> Option<u64> {
    let raw = name.strip_prefix("wal-")?.strip_suffix(".log")?;
    raw.parse().ok()
}

/// 列出目录下所有 WAL 文件，按起始序号升序。
pub fn list_wal_files(dir: &Path) -> Result<Vec<(u64, PathBuf)>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err).with_context(|| format!("list log dir {}", dir.display())),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(start) = wal_start_seq(name) {
            files.push((start, entry.path()));
        }
    }
    files.sort_by_key(|(start, _)| *start);
    Ok(files)
}

/// 删除所有起始序号 < seq 的 WAL 文件（其记录已被 seq 快照覆盖）。
pub fn delete_wal_files_before(dir: &Path, seq: u64) {
    for (start, path) in list_wal_files(dir).unwrap_or_default() {
        if start < seq {
            if let Err(err) = fs::remove_file(&path) {
                tracing::warn!(path = %path.display(), error = %err, "remove covered wal file failed");
            }
        }
    }
}

/// WAL 追加器（单文件、单线程）。
pub struct WalWriter {
    path: PathBuf,
    file: Option<File>,
    seq: u64,
}

impl WalWriter {
    /// 从 start_seq 开始写新的 WAL 文件。
    pub fn create(dir: &Path, _shard_id: u32, start_seq: u64) -> Result<Self> {
        fs::create_dir_all(dir).with_context(|| format!("create shard dir {}", dir.display()))?;
        let path = dir.join(format!("wal-{start_seq}.log"));
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("open wal {}", path.display()))?;
        Ok(Self {
            path,
            file: Some(file),
            seq: start_seq,
        })
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// 常规请求只 flush，整档导入在回包前同步 WAL。
    pub fn append(&mut self, ts: i64, uid: &str, op: u16, payload: &[u8]) -> Result<()> {
        let frame = encode_frame(self.seq, ts, uid, op, payload);
        let file = self.file.as_mut().context("wal writer is closed")?;
        let result = file.write_all(&frame).and_then(|_| {
            if op == OP_SAVE_IMPORT {
                file.sync_all()
            } else {
                file.flush()
            }
        });
        if let Err(error) = result {
            // 可能已写入半帧；关闭 writer，禁止在坏尾部之后继续追加并确认新状态。
            self.close();
            return Err(error).with_context(|| format!("append wal {}", self.path.display()));
        }
        self.seq += 1;
        Ok(())
    }

    /// 关闭当前文件（换新文件前必须先关闭，Windows 上才能删除旧文件）。
    pub fn close(&mut self) {
        if let Some(file) = self.file.take() {
            let _ = file.sync_all();
        }
    }
}

impl Drop for WalWriter {
    fn drop(&mut self) {
        self.close();
    }
}

/// 快照里一个玩家的 blob 位置。
#[derive(Debug, Clone, Copy)]
pub struct SnapshotEntry {
    pub offset: u64,
    pub len: u32,
    pub crc: u32,
}

/// 只读快照句柄：启动只读 footer + 索引，玩家 blob 按需读（校验 crc）。
pub struct Snapshot {
    file: File,
    pub seq: u64,
    pub shard_id: u32,
    /// 旧快照写入器使用的玩家集合 hash（保留字段以兼容旧文件解析）。
    #[allow(dead_code)]
    pub hash: u64,
    pub created_ts: i64,
    pub players: HashMap<String, SnapshotEntry>,
}

impl Snapshot {
    /// 打开并校验快照 footer 与索引（不校验 blob 区，按需校验）。
    pub fn open(path: &Path) -> Result<Self> {
        let mut file =
            File::open(path).with_context(|| format!("open snapshot {}", path.display()))?;
        let len = file.metadata()?.len();
        if len < SNAP_FOOTER_LEN {
            bail!("snapshot {} is too short ({} bytes)", path.display(), len);
        }
        let mut footer = [0u8; SNAP_FOOTER_LEN as usize];
        file.seek(SeekFrom::End(-(SNAP_FOOTER_LEN as i64)))?;
        file.read_exact(&mut footer)?;
        if &footer[0..4] != SNAP_MAGIC {
            bail!("snapshot {} has bad footer magic", path.display());
        }
        let index_offset = u64::from_le_bytes(footer[4..12].try_into().unwrap());
        let player_count = u32::from_le_bytes(footer[12..16].try_into().unwrap()) as usize;
        let shard_id = u32::from_le_bytes(footer[16..20].try_into().unwrap());
        let seq = u64::from_le_bytes(footer[20..28].try_into().unwrap());
        let created_ts = i64::from_le_bytes(footer[28..36].try_into().unwrap());
        let hash = u64::from_le_bytes(footer[36..44].try_into().unwrap());
        let index_crc = u32::from_le_bytes(footer[44..48].try_into().unwrap());
        if index_offset > len - SNAP_FOOTER_LEN {
            bail!("snapshot {} index offset out of range", path.display());
        }
        let index_len = len - SNAP_FOOTER_LEN - index_offset;
        file.seek(SeekFrom::Start(index_offset))?;
        let mut index = vec![0u8; index_len as usize];
        file.read_exact(&mut index)?;
        if crc32fast::hash(&index) != index_crc {
            bail!("snapshot {} index crc mismatch", path.display());
        }
        let mut players = HashMap::with_capacity(player_count);
        let mut pos = 0usize;
        for _ in 0..player_count {
            if pos + 2 > index.len() {
                bail!("snapshot {} index truncated", path.display());
            }
            let uid_len = u16::from_le_bytes(index[pos..pos + 2].try_into().unwrap()) as usize;
            pos += 2;
            if pos + uid_len + 8 + 4 + 4 > index.len() {
                bail!("snapshot {} index entry truncated", path.display());
            }
            let uid = std::str::from_utf8(&index[pos..pos + uid_len])
                .context("snapshot uid is not utf-8")?
                .to_string();
            pos += uid_len;
            let offset = u64::from_le_bytes(index[pos..pos + 8].try_into().unwrap());
            pos += 8;
            let blob_len = u32::from_le_bytes(index[pos..pos + 4].try_into().unwrap());
            pos += 4;
            let crc = u32::from_le_bytes(index[pos..pos + 4].try_into().unwrap());
            pos += 4;
            players.insert(
                uid,
                SnapshotEntry {
                    offset,
                    len: blob_len,
                    crc,
                },
            );
        }
        Ok(Self {
            file,
            seq,
            shard_id,
            hash,
            created_ts,
            players,
        })
    }

    /// 读取某个玩家的 blob（校验 crc）。
    pub fn read_blob(&mut self, uid: &str) -> Result<Option<Vec<u8>>> {
        let Some(entry) = self.players.get(uid).copied() else {
            return Ok(None);
        };
        self.file.seek(SeekFrom::Start(entry.offset))?;
        let mut blob = vec![0u8; entry.len as usize];
        self.file
            .read_exact(&mut blob)
            .with_context(|| format!("read snapshot blob for uid {uid}"))?;
        if crc32fast::hash(&blob) != entry.crc {
            bail!("snapshot blob crc mismatch for uid {uid}");
        }
        Ok(Some(blob))
    }
}

/// 流式快照写入器：先写 blob 区，再写索引与 footer，最后 tmp + rename。
///
/// M3 起玩家状态改由 `dtnext_store`（redb）保存；本写入器只保留给旧快照格式的
/// 兼容/迁移代码，不再参与运行时写路径。
#[allow(dead_code)]
pub struct SnapshotWriter {
    shard_id: u32,
    seq: u64,
    tmp_path: PathBuf,
    final_path: PathBuf,
    writer: BufWriter<File>,
    pos: u64,
    entries: Vec<(String, u64, u32, u32)>,
    hash: u64,
}

#[allow(dead_code)]
impl SnapshotWriter {
    pub fn create(dir: &Path, shard_id: u32, seq: u64) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let tmp_path = dir.join(format!("{SNAPSHOT_FILE}.tmp"));
        let final_path = dir.join(SNAPSHOT_FILE);
        let file = File::create(&tmp_path)
            .with_context(|| format!("create snapshot tmp {}", tmp_path.display()))?;
        Ok(Self {
            shard_id,
            seq,
            tmp_path,
            final_path,
            writer: BufWriter::new(file),
            pos: 0,
            entries: Vec::new(),
            hash: FNV_OFFSET,
        })
    }

    /// 追加一个玩家的完整状态 blob（调用方需按 uid 升序调用，保证 hash 稳定）。
    pub fn add(&mut self, uid: &str, blob: &[u8]) -> Result<()> {
        let offset = self.pos;
        let crc = crc32fast::hash(blob);
        self.writer.write_all(blob)?;
        self.pos += blob.len() as u64;
        let uid_bytes = uid.as_bytes();
        let len_le = (blob.len() as u32).to_le_bytes();
        self.hash = fnv1a_add(self.hash, &(uid_bytes.len() as u16).to_le_bytes());
        self.hash = fnv1a_add(self.hash, uid_bytes);
        self.hash = fnv1a_add(self.hash, &len_le);
        self.hash = fnv1a_add(self.hash, blob);
        self.entries
            .push((uid.to_string(), offset, blob.len() as u32, crc));
        Ok(())
    }

    /// 写索引与 footer，fsync 后原子替换 snapshot.bin，返回打开的新快照句柄。
    pub fn finish(mut self) -> Result<Snapshot> {
        let index_offset = self.pos;
        let mut index =
            Vec::with_capacity(self.entries.iter().map(|(uid, ..)| uid.len() + 18).sum());
        for (uid, offset, len, crc) in &self.entries {
            let uid_bytes = uid.as_bytes();
            index.extend_from_slice(&(uid_bytes.len() as u16).to_le_bytes());
            index.extend_from_slice(uid_bytes);
            index.extend_from_slice(&offset.to_le_bytes());
            index.extend_from_slice(&len.to_le_bytes());
            index.extend_from_slice(&crc.to_le_bytes());
        }
        let index_crc = crc32fast::hash(&index);
        self.writer.write_all(&index)?;
        let created_ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let mut footer = Vec::with_capacity(SNAP_FOOTER_LEN as usize);
        footer.extend_from_slice(SNAP_MAGIC);
        footer.extend_from_slice(&index_offset.to_le_bytes());
        footer.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        footer.extend_from_slice(&self.shard_id.to_le_bytes());
        footer.extend_from_slice(&self.seq.to_le_bytes());
        footer.extend_from_slice(&created_ts.to_le_bytes());
        footer.extend_from_slice(&self.hash.to_le_bytes());
        footer.extend_from_slice(&index_crc.to_le_bytes());
        self.writer.write_all(&footer)?;
        self.writer.flush()?;
        {
            let file = self.writer.get_ref();
            file.sync_all()
                .with_context(|| format!("fsync snapshot {}", self.tmp_path.display()))?;
        }
        drop(self.writer);
        fs::rename(&self.tmp_path, &self.final_path).with_context(|| {
            format!(
                "rename snapshot {} -> {}",
                self.tmp_path.display(),
                self.final_path.display()
            )
        })?;
        Snapshot::open(&self.final_path)
    }
}

/// 冷存储里的一个玩家 blob 位置。
#[derive(Debug, Clone, Copy)]
pub struct ColdEntry {
    pub offset: u64,
    pub len: u32,
    pub base_seq: u64,
    pub crc: u32,
}

/// LRU 淘汰玩家的状态存储（追加写；快照后整体清空）。
pub struct ColdStore {
    path: PathBuf,
    file: File,
    index: HashMap<String, ColdEntry>,
    len: u64,
}

impl ColdStore {
    /// 打开（或创建）并扫描 cold 文件；撕裂的尾部会被截断。
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(COLD_FILE);
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&path)
            .with_context(|| format!("open cold store {}", path.display()))?;
        let len = file.metadata()?.len();
        let mut index = HashMap::new();
        if len > 0 {
            let mut reader = File::open(&path)?;
            let mut valid = 0u64;
            loop {
                if valid + COLD_HEADER_LEN > len {
                    break;
                }
                reader.seek(SeekFrom::Start(valid))?;
                let mut header = [0u8; COLD_HEADER_LEN as usize];
                if reader.read_exact(&mut header).is_err() {
                    break;
                }
                if &header[0..4] != COLD_MAGIC {
                    break;
                }
                let base_seq = u64::from_le_bytes(header[4..12].try_into().unwrap());
                let uid_len = u16::from_le_bytes(header[12..14].try_into().unwrap()) as usize;
                let rest_len = uid_len as u64 + 8;
                if valid + COLD_HEADER_LEN + rest_len > len {
                    break;
                }
                let mut rest = vec![0u8; uid_len + 8];
                if reader.read_exact(&mut rest).is_err() {
                    break;
                }
                let uid = match std::str::from_utf8(&rest[..uid_len]) {
                    Ok(uid) => uid.to_string(),
                    Err(_) => break,
                };
                let blob_len = u32::from_le_bytes(rest[uid_len..uid_len + 4].try_into().unwrap());
                let crc = u32::from_le_bytes(rest[uid_len + 4..uid_len + 8].try_into().unwrap());
                let blob_offset = valid + COLD_HEADER_LEN + uid_len as u64 + 8;
                if blob_offset + u64::from(blob_len) > len {
                    break;
                }
                index.insert(
                    uid,
                    ColdEntry {
                        offset: blob_offset,
                        len: blob_len,
                        base_seq,
                        crc,
                    },
                );
                valid = blob_offset + u64::from(blob_len);
            }
            if valid < len {
                tracing::warn!(path = %path.display(), len, valid, "cold store tail is torn; truncating");
                file.set_len(valid)?;
            }
        }
        Ok(Self {
            path,
            file,
            index,
            len,
        })
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn uids(&self) -> impl Iterator<Item = &String> {
        self.index.keys()
    }

    /// 追加一个被淘汰玩家的状态；base_seq = 淘汰时 WAL 的下一个序号。
    ///
    /// M3 起淘汰走状态库分区行；本方法只保留给旧 cold.log 的兼容代码。
    #[allow(dead_code)]
    pub fn append(&mut self, uid: &str, base_seq: u64, blob: &[u8]) -> Result<()> {
        let uid_bytes = uid.as_bytes();
        let mut frame =
            Vec::with_capacity((COLD_HEADER_LEN as usize) + uid_bytes.len() + 8 + blob.len());
        frame.extend_from_slice(COLD_MAGIC);
        frame.extend_from_slice(&base_seq.to_le_bytes());
        frame.extend_from_slice(&(uid_bytes.len() as u16).to_le_bytes());
        frame.extend_from_slice(uid_bytes);
        frame.extend_from_slice(&(blob.len() as u32).to_le_bytes());
        frame.extend_from_slice(&crc32fast::hash(blob).to_le_bytes());
        let blob_offset = self.len + COLD_HEADER_LEN + uid_bytes.len() as u64 + 8;
        frame.extend_from_slice(blob);
        self.file
            .seek(SeekFrom::Start(self.len))
            .with_context(|| format!("seek cold store {}", self.path.display()))?;
        self.file
            .write_all(&frame)
            .with_context(|| format!("append cold store {}", self.path.display()))?;
        self.file.flush()?;
        self.len += frame.len() as u64;
        self.index.insert(
            uid.to_string(),
            ColdEntry {
                offset: blob_offset,
                len: blob.len() as u32,
                base_seq,
                crc: crc32fast::hash(blob),
            },
        );
        Ok(())
    }

    /// 读取一个玩家的冷状态（校验 crc）。
    pub fn read(&mut self, uid: &str) -> Result<Option<(u64, Vec<u8>)>> {
        let Some(entry) = self.index.get(uid).copied() else {
            return Ok(None);
        };
        self.file.seek(SeekFrom::Start(entry.offset))?;
        let mut blob = vec![0u8; entry.len as usize];
        self.file
            .read_exact(&mut blob)
            .with_context(|| format!("read cold blob for uid {uid}"))?;
        if crc32fast::hash(&blob) != entry.crc {
            bail!("cold blob crc mismatch for uid {uid}");
        }
        Ok(Some((entry.base_seq, blob)))
    }

    /// 清空（快照已覆盖全部冷状态）。
    pub fn clear(&mut self) -> Result<()> {
        self.file.set_len(0)?;
        self.file.seek(SeekFrom::Start(0))?;
        self.len = 0;
        self.index.clear();
        Ok(())
    }
}

/// 启动恢复结果：快照 + 尾部记录 + 冷存储 + 新 WAL 写入器。
pub struct Recovery {
    pub snapshot: Option<Snapshot>,
    pub cold: ColdStore,
    pub(super) pending: HashMap<String, Vec<PendingRecord>>,
    pub wal: WalWriter,
    pub next_seq: u64,
    pub snapshot_seq: u64,
    pub pending_records: usize,
    pub snapshot_players: usize,
    pub cold_players: usize,
    torn_tails: HashMap<PathBuf, u64>,
}

impl Recovery {
    pub(super) fn advance_checkpoint(
        &mut self,
        dir: &Path,
        shard_id: u32,
        checkpoint: u64,
    ) -> Result<()> {
        let base = self.snapshot_seq.max(checkpoint);
        self.pending.retain(|_, records| {
            records.retain(|record| record.seq >= base);
            !records.is_empty()
        });
        if self.next_seq < base {
            self.wal.close();
            self.wal = open_recovered_wal(dir, shard_id, base, &self.torn_tails)?;
            self.next_seq = base;
        }
        self.snapshot_seq = base;
        Ok(())
    }
}

fn open_recovered_wal(
    dir: &Path,
    shard_id: u32,
    next_seq: u64,
    torn_tails: &HashMap<PathBuf, u64>,
) -> Result<WalWriter> {
    let path = dir.join(format!("wal-{next_seq}.log"));
    if let Some(&valid) = torn_tails.get(&path) {
        OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_len(valid))
            .with_context(|| format!("trim wal {}", path.display()))?;
    }
    WalWriter::create(dir, shard_id, next_seq)
}

/// 打开一个分片目录并恢复状态。
pub fn recover(dir: &Path, shard_id: u32, checkpoint: u64) -> Result<Recovery> {
    fs::create_dir_all(dir).with_context(|| format!("create shard dir {}", dir.display()))?;
    let snapshot_path = dir.join(SNAPSHOT_FILE);
    let snapshot = match Snapshot::open(&snapshot_path) {
        Ok(snapshot) => Some(snapshot),
        Err(err) => {
            if snapshot_path.exists() {
                // 快照写成功后旧 WAL 已删除：此时忽略损坏快照 = 静默丢状态，必须 fail closed。
                return Err(anyhow::anyhow!(
                    "snapshot {} is corrupt, refusing to start: {err:#}",
                    snapshot_path.display()
                ));
            }
            None
        }
    };
    let base = snapshot.as_ref().map_or(checkpoint, |s| s.seq.max(checkpoint));
    let mut records = Vec::new();
    let mut covered = Vec::new();
    let mut torn_tails = HashMap::new();
    for (start, path) in list_wal_files(dir)? {
        let scan = match scan_wal(&path, base) {
            Ok(scan) => scan,
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "read wal failed; skipping it");
                continue;
            }
        };
        if scan.valid_bytes < scan.bytes {
            tracing::warn!(
                path = %path.display(),
                bytes = scan.bytes,
                valid = scan.valid_bytes,
                "wal tail is torn; ignoring incomplete frame"
            );
        }
        if scan.max_seq.unwrap_or(start) < base {
            covered.push(path);
        } else if scan.valid_bytes < scan.bytes {
            torn_tails.insert(path, scan.valid_bytes);
        }
        records.extend(scan.records);
    }
    for path in covered {
        if let Err(err) = fs::remove_file(&path) {
            tracing::warn!(path = %path.display(), error = %err, "remove covered wal file failed");
        }
    }
    records.sort_by_key(|(_, record)| record.seq);
    records.dedup_by_key(|(_, record)| record.seq);
    let next_seq = match records.last() {
        Some((_, record)) => record.seq.checked_add(1).context("WAL sequence overflow")?,
        None => base,
    };
    let mut pending: HashMap<String, Vec<PendingRecord>> = HashMap::new();
    for (uid, record) in records {
        pending.entry(uid).or_default().push(record);
    }
    let cold = ColdStore::open(dir)?;
    let pending_records = pending.values().map(Vec::len).sum();
    let snapshot_players = snapshot.as_ref().map(|s| s.players.len()).unwrap_or(0);
    let snapshot_shard = snapshot.as_ref().map(|s| s.shard_id);
    let snapshot_created_ts = snapshot.as_ref().map(|s| s.created_ts).unwrap_or(0);
    let cold_players = cold.len();
    let wal = open_recovered_wal(dir, shard_id, next_seq, &torn_tails)?;
    let recovery = Recovery {
        snapshot,
        cold,
        pending,
        wal,
        next_seq,
        snapshot_seq: base,
        pending_records,
        snapshot_players,
        cold_players,
        torn_tails,
    };
    tracing::info!(
        shard = shard_id,
        snapshot_seq = recovery.snapshot_seq,
        snapshot_players = recovery.snapshot_players,
        snapshot_shard = ?snapshot_shard,
        snapshot_created_ts,
        pending_records = recovery.pending_records,
        cold_players = recovery.cold_players,
        next_seq = recovery.next_seq,
        "recovered shard state"
    );
    Ok(recovery)
}

/// 排序后的玩家 uid 集合（快照写入顺序 = hash 计算顺序）。
#[allow(dead_code)]
pub fn snapshot_uids(
    players: impl Iterator<Item = String>,
    pending: impl Iterator<Item = String>,
    cold: impl Iterator<Item = String>,
    snapshot: impl Iterator<Item = String>,
) -> Vec<String> {
    let mut set = BTreeSet::new();
    set.extend(players);
    set.extend(pending);
    set.extend(cold);
    set.extend(snapshot);
    set.into_iter().collect()
}

/// 模块 #2：/building/gainIntimacy（payload = {charInstId}，ts=请求 now）。
pub const OP_GAIN_INTIMACY: u16 = 28;

/// 模块 #2：/building/gainAllIntimacy（payload 为空，ts=请求 now）。
pub const OP_GAIN_ALL_INTIMACY: u16 = 29;

/// /building/gainAssistIntimacy：v3 含 charInstId/maxFavor，按人消费；v2 全量气泡，旧空体固定全量。
pub const OP_GAIN_ASSIST_INTIMACY: u16 = 30;

/// 模块 #2：/building/confirmPrivateDormIntimacy（payload = {charInstId,maxFavor}）。
pub const OP_CONFIRM_PRIVATE_DORM_INTIMACY: u16 = 31;

/// 模块 #2：/building/upgradeDiyLevel（payload 为空，ts=请求 now）。
pub const OP_UPGRADE_DIY_LEVEL: u16 = 32;

/// 模块 #2：/building/changeStrategy（payload = {slotId,strategy}）。
pub const OP_CHANGE_STRATEGY: u16 = 33;

/// 模块 #2：/building/changeSaleSolution（payload = {slotId,targetFormulaId,solutionCount}）。
pub const OP_CHANGE_SALE_SOLUTION: u16 = 34;

/// 模块 #2：/building/deleteOrder（payload = {slotId,orderId}）。
pub const OP_DELETE_ORDER: u16 = 35;

/// 模块 #2：/building/workshopDecomposition（payload = {furniId,times}）。
pub const OP_WORKSHOP_DECOMPOSITION: u16 = 36;

/// 模块 #6：邮件附件发放（payload = {items:[{type,id,count}]}，ts=请求 now）。
pub const OP_GRANT_MAIL_ITEMS: u16 = 88;

/// 模块 #8：/quest/squadFormation（payload = {squadId,slots}）。
pub const OP_SQUAD_FORMATION: u16 = 89;

/// 模块 #8：/quest/changeSquadName（payload = {squadId,name}）。
pub const OP_CHANGE_SQUAD_NAME: u16 = 90;

/// 模块 #8：/quest/unlockHideStage（payload = {stageId}）。
pub const OP_UNLOCK_HIDE_STAGE: u16 = 91;

/// 模块 #8：/quest/finishStoryStage（payload = {stageId}，ts=请求 now）。
pub const OP_FINISH_STORY_STAGE: u16 = 92;

/// 模块 #8：/quest/getMainlineCache（payload 为空，ts=请求 now）。
pub const OP_GET_MAINLINE_CACHE: u16 = 93;

/// 模块 #8：/quest/getCowLevelReward（payload = {stageId}，ts=请求 now）。
pub const OP_GET_COW_LEVEL_REWARD: u16 = 94;

/// 模块 #8：/quest/getMainlineRecordRewards（payload = {stageIds:[...]}，ts=请求 now）。
pub const OP_GET_MAINLINE_RECORD_REWARDS: u16 = 95;

/// 模块 #9：保险库存取（payload = {op,itemId,instId?,count}；op 取 lockInventory /
/// unlockInventory / lockConsumable / unlockConsumable 四值）。
pub const OP_RESLOCK: u16 = 96;

/// 模块 #9：/medal/rewardMedal（payload = {medalId,group}，ts=请求 now）。
pub const OP_MEDAL_REWARD: u16 = 97;

/// 模块 #9：/medal/setCustomData（payload = {index,data}）。
pub const OP_MEDAL_SET_CUSTOM: u16 = 98;

/// 模块 #9：/businessCard/editNameCard（payload = {flag,content}）。
pub const OP_EDIT_NAME_CARD: u16 = 99;

/// 模块 #9：/user/checkIn（payload 为空，ts=请求 now）。
pub const OP_CHECK_IN: u16 = 100;

/// 模块 #9：/user/receiveTeamCollectionReward（payload = {rewardId}，ts=请求 now）。
pub const OP_TEAM_COLLECTION_REWARD: u16 = 101;

/// 模块 #10：/storyreview/markStoryAcceKnown（payload 为空，ts=请求 now）。
pub const OP_STORY_REVIEW_MARK_ACCE_KNOWN: u16 = 102;

/// 模块 #10：/storyreview/readStory（payload = {storyId}，ts=请求 now）。
pub const OP_STORY_REVIEW_READ: u16 = 103;

/// 模块 #10：/storyreview/unlockStoryByCoin（payload = {storyId}，ts=请求 now）。
pub const OP_STORY_REVIEW_UNLOCK_BY_COIN: u16 = 104;

/// 模块 #10：/storyreview/rewardGroup（payload = {groupId}，ts=请求 now）。
pub const OP_STORY_REVIEW_REWARD_GROUP: u16 = 105;

/// 模块 #10：/storyreview/trailReward（payload = {groupId,rewardIdList}，ts=请求 now）。
pub const OP_STORY_REVIEW_TRAIL_REWARD: u16 = 106;

/// 模块 #10：/story/finishStory（payload = {storyId}，ts=请求 now）。
pub const OP_FINISH_STORY: u16 = 107;

/// 模块 #11：/charBuild/getSpCharMissionReward（payload = {charId,missionId}，ts=请求 now）。
pub const OP_SP_CHAR_MISSION_REWARD: u16 = 108;

/// 模块 #11：/charBuild/addonStory/unlock（payload = {charId,storyId}，ts=请求 now）。
pub const OP_ADDON_STORY_UNLOCK: u16 = 109;

/// 模块 #12：/gacha/syncNormalGacha（payload = {gachaVersion:3}，ts=请求 now）。
pub const OP_RECRUIT_SYNC: u16 = 110;

/// 模块 #12：/gacha/cancelNormalGacha（版本 3 payload 记录 {slotId,tags}）。
pub const OP_RECRUIT_CANCEL: u16 = 111;

/// 模块 #12：/gacha/buyRecruitSlot（版本 3 payload 记录 {slotId,tags}）。
pub const OP_RECRUIT_BUY_SLOT: u16 = 112;

/// 模块 #12：/gacha/normalGacha（版本 3 payload 记录 {slotId,tagList,duration,tags}）。
pub const OP_RECRUIT_NORMAL: u16 = 113;

/// 模块 #12：/gacha/boostNormalGacha（版本 3 payload 记录 {slotId}）。
pub const OP_RECRUIT_BOOST: u16 = 114;

/// 模块 #12：/gacha/finishNormalGacha（版本 3 payload 记录 {slotId,charId,filterTags,tags}）。
pub const OP_RECRUIT_FINISH: u16 = 115;

/// 模块 #12：/gacha/refreshTags（版本 3 payload 含 {slotId,tags,stock,hireElapsed}）。
pub const OP_RECRUIT_REFRESH_TAGS: u16 = 116;
/// 模块 #13：/retro/unlockRetroBlock（{retroId}）。
pub const OP_RETRO_UNLOCK_BLOCK: u16 = 117;
/// 模块 #13：/retro/getRetroTrailReward（{retroId,rewardId}）。
pub const OP_RETRO_TRAIL_REWARD: u16 = 118;

/// 模块 #14：/campaignV2/getBreakReward（{stageId,indexList}）。
pub const OP_CAMPAIGN_BREAK_REWARD: u16 = 119;

/// 模块 #14：/campaignV2/getExMissionReward（{missionId}）。
pub const OP_CAMPAIGN_EX_MISSION_REWARD: u16 = 120;

/// 模块 #14：/campaignV2/battleSweep（{stageId,itemId,instId}）。
pub const OP_CAMPAIGN_BATTLE_SWEEP: u16 = 121;
/// 邀请：开关接受邀请（payload {inviteType, inviteId, operate}）。
pub const OP_INVITE_SWITCH_ACCEPT: u16 = 125;
/// 邀请：处理（删除）一条邀请（payload {inviteType, inviteId, fromUid, fromIdx}）。
// op126 原为通用邀请桩，已停用，不重新分配。
/// 陷阱队：设置领域队伍（payload {trapDomainId, trapSquad}）。
pub const OP_TEMPLATE_TRAP_SET_SQUAD: u16 = 127;
/// 演出剧情：开始（解锁；payload {storyId}）。
pub const OP_PERFORMANCE_STORY_START: u16 = 128;
/// 仓库凭证：选人/选物（payload {itemId, instId, charId}）。
pub const OP_DEPOT_VOUCHER_GACHA: u16 = 129;
/// 仓库凭证：使用干员凭证（payload {itemId, instId, charId?}）。
pub const OP_DEPOT_USE_CHAR_VOUCHER: u16 = 130;
/// 仓库凭证：使用材料凭证（payload {itemId, instId, count}）。
pub const OP_DEPOT_USE_MATERIAL_VOUCHER: u16 = 131;
/// 仓库凭证：使用满潜能凭证（payload {itemId, charInstId?}）。
pub const OP_DEPOT_USE_FULL_POTENTIAL: u16 = 132;
/// 仓库凭证：使用选项凭证（payload {itemId, instId, choices, voucherCount}）。
pub const OP_DEPOT_USE_OPTION_VOUCHER: u16 = 133;

// 134..=145 原用于保全派驻命令日志，保留编号。
/// 商店写端点：购买低价值商品（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_LOW_GOOD: u16 = 146;
/// 商店写端点：购买高价值商品（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_HIGH_GOOD: u16 = 147;
/// 商店写端点：购买经典凭证商品（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_CLASSIC_GOOD: u16 = 148;
/// 商店写端点：购买额外商品（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_EXTRA_GOOD: u16 = 149;
/// 商店写端点：购买限定组合包商品（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_LMTGS_GOOD: u16 = 150;
/// 商店写端点：购买 EPGS 商品（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_EPGS_GOOD: u16 = 151;
/// 商店写端点：购买复刻商品（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_REP_GOOD: u16 = 152;
/// 商店写端点：购买信用商店商品（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_SOCIAL_GOOD: u16 = 153;
/// 商店写端点：购买现金商品（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_CASH_GOOD: u16 = 154;
/// 商店写端点：购买家具（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_FURNI_GOOD: u16 = 155;
/// 商店写端点：购买家具套装（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_FURNI_GROUP: u16 = 156;
/// 商店写端点：购买皮肤（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_SKIN_GOOD: u16 = 157;
/// 商店写端点：购买盲盒皮肤（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_GACHA_SKIN_GOOD: u16 = 158;
/// 商店写端点：购买组合包（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_GP_GOOD: u16 = 159;
/// 商店写端点：用组合包凭证兑换（payload {kind,goodId,count…}）。
pub const OP_SHOP_BUY_GP_GOOD_WITH_TICKET: u16 = 160;
/// 商店写端点：分解潜能道具（payload {kind,goodId,count…}）。
pub const OP_SHOP_DECOMPOSE_POTENTIAL: u16 = 161;
/// 商店写端点：分解经典潜能道具（payload {kind,goodId,count…}）。
pub const OP_SHOP_DECOMPOSE_CLASSIC_POTENTIAL: u16 = 162;
/// 商店写端点：使用皮肤凭证（payload {kind,goodId,count…}）。
pub const OP_SHOP_USE_VOUCHER_SKIN: u16 = 163;
/// crisis/getInfo（dirty 才记）
pub const OP_CRISIS_GET_INFO: u16 = 164;
/// crisis/battleStart
pub const OP_CRISIS_BATTLE_START: u16 = 165;
/// crisis/battleFinish
pub const OP_CRISIS_BATTLE_FINISH: u16 = 166;
/// crisis/challengeRewardTask
pub const OP_CRISIS_CHALLENGE_REWARD_TASK: u16 = 167;
/// crisis/challengeRewardPoint
pub const OP_CRISIS_CHALLENGE_REWARD_POINT: u16 = 168;
/// crisis/challengeRewardAll
pub const OP_CRISIS_CHALLENGE_REWARD_ALL: u16 = 169;
// 170：旧危机合约读列表记录，已退役，不再分配。
/// crisis/buyGoods
pub const OP_CRISIS_BUY_GOODS: u16 = 171;
/// crisis/getAllItems
pub const OP_CRISIS_GET_ALL_ITEMS: u16 = 172;
/// crisis/unlockMapRank
pub const OP_CRISIS_UNLOCK_MAP_RANK: u16 = 173;
/// crisis/unlockRune
pub const OP_CRISIS_UNLOCK_RUNE: u16 = 174;
/// crisisV2/getInfo（dirty 才记）
pub const OP_CRISIS_V2_GET_INFO: u16 = 175;
/// crisisV2/battleStart
pub const OP_CRISIS_V2_BATTLE_START: u16 = 176;
/// crisisV2/battleFinish
pub const OP_CRISIS_V2_BATTLE_FINISH: u16 = 177;
// 178 为旧快照路由保留。
/// crisisV2/getGoodList
pub const OP_CRISIS_V2_GET_GOOD_LIST: u16 = 179;
/// crisisV2/buyGood
pub const OP_CRISIS_V2_BUY_GOOD: u16 = 180;
/// crisisV2/confirmMissions
pub const OP_CRISIS_V2_CONFIRM_MISSIONS: u16 = 181;

/// /gacha/advancedGacha（高级寻访单抽；payload {poolId,useTkt,itemId,charIds}）。
pub const OP_GACHA_ADVANCED: u16 = 182;
/// /gacha/tenAdvancedGacha（高级寻访十连；payload {poolId,useTkt,itemList,charIds}）。
pub const OP_GACHA_TEN_ADVANCED: u16 = 183;
/// /gacha/choosePoolUp（选择卡池 UP；payload {poolId,chooseChar}）。
pub const OP_GACHA_CHOOSE_POOL_UP: u16 = 184;
/// /gacha/getFreeChar（限定池 300 抽赠送；payload {poolId}）。
pub const OP_GACHA_FREE_CHAR: u16 = 185;

/// /recalRune/battleStart（重构符文战斗上下文；payload {seasonId,stageId,runes}）。
pub const OP_RECAL_RUNE_BATTLE_START: u16 = 186;
/// /recalRune/battleFinish（计分/通关/最高分；payload {seasonId,stageId,state,score,runes,hp}）。
pub const OP_RECAL_RUNE_BATTLE_FINISH: u16 = 187;
/// /recalRune/gainSeasonReward（赛季奖励；payload {seasonId,senior,items}）。
pub const OP_RECAL_RUNE_SEASON_REWARD: u16 = 188;
/// 退役：旧模板商店读列表补币记录，编号保留。
pub const OP_TEMPLATE_SHOP_GET: u16 = 189;
/// 模板商店购买只重放 shopVersion:2 的结果收据。
pub const OP_TEMPLATE_SHOP_BUY: u16 = 190;
/// 退役：旧支付发货日志。现行确认将订单与玩家分区原子落盘。
pub const OP_PAY_CONFIRM: u16 = 191;
/// 模块 #25：/trainingGround/battleStart（payload {stageId,battleId}）。
pub const OP_TRAINING_GROUND_BATTLE_START: u16 = 192;
/// 模块 #25：/trainingGround/battleFinish（payload {stageId,first,items}）。
pub const OP_TRAINING_GROUND_BATTLE_FINISH: u16 = 193;
/// /campaignV2/battleStart（通用战斗内核）。
pub const OP_CAMPAIGN_V2_BATTLE_START: u16 = 194;
/// /campaignV2/battleFinish（通用战斗内核）。
pub const OP_CAMPAIGN_V2_BATTLE_FINISH: u16 = 195;
/// /quest/battleStart（通用战斗内核）。
pub const OP_QUEST_BATTLE_START: u16 = 196;
/// /quest/battleFinish（通用战斗内核）。
pub const OP_QUEST_BATTLE_FINISH: u16 = 197;
/// /quest/saveBattleReplay（payload {stageId,battleReplay}）。
pub const OP_QUEST_SAVE_REPLAY: u16 = 198;
/// 退役：旧符文开战日志，编号保留。
pub const OP_RUNE_BATTLE_START: u16 = 200;
/// 退役：旧符文结算日志，编号保留。
pub const OP_RUNE_BATTLE_FINISH: u16 = 201;

/// /charBuild/addonStage/battleStart（标准 start payload；悖论模拟 mem_ 关卡）。
pub const OP_CHAR_BUILD_ADDON_START: u16 = 208;
/// /charBuild/addonStage/battleFinish（标准 finish payload + addon 进度条目）。
pub const OP_CHAR_BUILD_ADDON_FINISH: u16 = 209;

/// 战斗结算新达成的勋章与累计计数增量（payload {medalIds:[...],counters:[[key,delta],...],
/// vals:[[id,progress,target],...]}；重放补写 medal.medals[id].fts/val 与 dnExt.medal.counters）。
pub const OP_MEDAL_BATTLE_ACHIEVE: u16 = 210;

/// 战斗结算推进的模组（uniequip）任务 (missionId,value,target) 列表
/// （payload `{missions:[[id,value,target],...]}`；重放写 `equipment.missions`）。
pub const OP_EQUIP_MISSION_PROGRESS: u16 = 211;

/// 凭证区月度轮转（payload 空，ts=请求 now；重放按同一 `dnExt.shop.lsResetMonth`
/// 基线与记录时间戳重算，幂等）。列表端点触发轮转时写一条，保证崩溃后轮转与
/// 之后的购买记录按原顺序重放。
pub const OP_SHOP_REFRESH_MONTHLY: u16 = 212;

/// GP 礼包周/月组轮转（payload 空，ts=请求 now；重放按同一官方载荷与记录时间戳重算，
/// 幂等）。列表端点触发组 id 变化时写一条，保证崩溃后轮转与购买记录按原顺序生效。
pub const OP_SHOP_REFRESH_GP: u16 = 213;

/// /rlv2/createGame（payload {theme,mode,modeGrade,predefinedId,activityId}；重放用
/// record.ts 作 now，pending 里的确定性随机因此与实时一致）。
pub const OP_RLV2_CREATE_GAME: u16 = 214;
/// /rlv2/chooseInitialRelic（payload {select}）。
pub const OP_RLV2_CHOOSE_INITIAL_RELIC: u16 = 215;
/// /rlv2/chooseInitialRecruitSet（payload {select}）。
pub const OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET: u16 = 216;
/// /rlv2/giveUpGame（无业务参数）。
pub const OP_RLV2_GIVE_UP_GAME: u16 = 217;
/// /rlv2/finishEvent（确认开局事件或进入第 1 层，无业务参数；重放使用请求时间）。
pub const OP_RLV2_FINISH_EVENT: u16 = 218;
/// /rlv2/confirmPredict（确认预测，payload 空）。
pub const OP_RLV2_CONFIRM_PREDICT: u16 = 219;
/// /rlv2/moveAndBattleStart（payload {to:{x,y},battleId}；重放用 record.ts 作 now 复算 stage/fts）。
pub const OP_RLV2_MOVE_AND_BATTLE_START: u16 = 220;
/// /rlv2/battleFinish（payload {completeState,killCnt,interrupt,giveUp}，已解密的权威结果）。
pub const OP_RLV2_BATTLE_FINISH: u16 = 221;
/// /rlv2/chooseBattleReward（payload {index,sub}；领取一组战斗奖励）。
pub const OP_RLV2_CHOOSE_BATTLE_REWARD: u16 = 222;
/// /rlv2/finishBattleReward（payload 空；清 BATTLE_REWARD 并回到 WAIT_MOVE）。
pub const OP_RLV2_FINISH_BATTLE_REWARD: u16 = 223;
/// /rlv2/moveTo（payload {to:{x,y}}；重放用 record.ts 作 now 复算 fts/场景/商店随机）。
pub const OP_RLV2_MOVE_TO: u16 = 224;
/// /rlv2/selectChoice（payload {choice}；重放用 record.ts 作 now 复算发奖/链式场景/进层地图）。
pub const OP_RLV2_SELECT_CHOICE: u16 = 225;
/// /rlv2/activeRecruitTicket（payload {id}；重放用 record.ts 作 now 复算候选 list）。
pub const OP_RLV2_ACTIVE_RECRUIT_TICKET: u16 = 226;
/// /rlv2/recruitChar（payload {ticketIndex,optionId}；候选与希望都在存档里，重放确定）。
pub const OP_RLV2_RECRUIT_CHAR: u16 = 227;
/// /rlv2/closeRecruitTicket（payload {id}）。
pub const OP_RLV2_CLOSE_RECRUIT_TICKET: u16 = 228;
/// /rlv2/diceChoice（payload {choice}；LEAVE/REROLL，重放用 record.ts 复算 REROLL 投点）。
pub const OP_RLV2_DICE_CHOICE: u16 = 229;
/// /rlv2/gameSettle（payload 空；消费 pending 里的 GAME_SETTLE，重放确定性来自已写入的 brief/record）。
pub const OP_RLV2_GAME_SETTLE: u16 = 230;

/// 玩家请求前的任务周期刷新（payload 空；只更新周期任务/点数与 lastRefreshTs，不改会话密钥）。
pub const OP_MISSION_PERIOD_REFRESH: u16 = 231;

/// /rlv2/shopAction（以及 2.7.91 的 buyGoods/leaveShop 别名；payload {buy,recycle,leave}）。
///
/// 232-250 在历史版本中已被旧 rlv2 商店/任务实现占用；即使当前工作树删除了
/// 那些模块，旧 WAL 仍可能重放，因此新版统一入口使用 251，避免语义串线。
pub const OP_RLV2_SHOP_ACTION: u16 = 251;
/// /rlv2/refreshShop（payload 空；r2 保留延迟换货 marker，重放仍按记录时间复算）。
pub const OP_RLV2_REFRESH_SHOP: u16 = 252;
/// /rlv2/bankPut（payload 空；每次投入 1 源石锭并结算 BankRewards）。
pub const OP_RLV2_BANK_PUT: u16 = 253;
/// /rlv2/bankWithdraw（payload {count?}；fee_add/exchange 两种取款语义）。
pub const OP_RLV2_BANK_WITHDRAW: u16 = 254;
/// /rlv2/confirmTraderReturn（payload 空；消费 player.status.traderReturn）。
pub const OP_RLV2_CONFIRM_TRADER_RETURN: u16 = 255;
/// /rlv2/shopBattleStart（payload 空；开商店战斗并冻结商店为战后零价状态）。
pub const OP_RLV2_SHOP_BATTLE_START: u16 = 256;
/// /rlv2/readEndingChange（payload 空；确认结局变化提示并回 WAIT_MOVE）。
pub const OP_RLV2_READ_ENDING_CHANGE: u16 = 257;
/// /rlv2/setPinned（payload {id:string|null}；全局置顶主题，单值）。
pub const OP_RLV2_SET_PINNED: u16 = 258;
/// /rlv2/chooseInitialExploreTool（payload {select}；消费开局探索工具 pending）。
pub const OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL: u16 = 259;
/// /rlv2/confirmZoneReward（payload {itemType}；消费区域奖励展示 key）。
pub const OP_RLV2_CONFIRM_ZONE_REWARD: u16 = 260;
/// /rlv2/rerollNode（payload {nodeIndex}；rogue_4 节点变化）。
pub const OP_RLV2_REROLL_NODE: u16 = 261;
/// /social 原生校验规则版本；46/47/48 保留历史 WAL 解释。
pub const OP_SET_ASSIST_CHAR_LIST_V2: u16 = 262;
pub const OP_SET_CARD_SHOW_MEDAL_V2: u16 = 263;
pub const OP_RECEIVE_SOCIAL_POINT_V2: u16 = 264;
/// 已校验并编码成功的玩家状态提交（payload {operation,partitions}）。
/// 保存实际改变的分区，旧 op 继续按旧规则重放；拒绝请求不进入此日志。
pub const OP_USER_COMMIT_V2: u16 = 265;
/// 回溯初始化与周机会刷新；冻结实际分区，旧 syncData WAL 不追加新行为。
pub const OP_RETRO_REFRESH: u16 = 266;
/// 社交事实提交：已验证的分区 patch（含源 outbox／接收去重），旧记录不重算新规则。
pub const OP_SOCIAL_COMMIT: u16 = 267;
/// 回溯通关奖励补领的业务操作号；成功变更由 OP_USER_COMMIT_V2 冻结实际分区。
pub const OP_RETRO_PASS_REWARD: u16 = 268;

/// 明确以 Minimal 创建的新账号的 v3 寻访来源见证；导入与旧日志不推定新账号。
pub const OP_GACHA_FRESH_ORIGIN: u16 = 269;

/// 初代危机合约归档：活动进度与实际发货分区收据。
pub const OP_RUNE_ARCHIVE_COMMIT: u16 = 270;

/// 形艺特辑：版本化状态与隐藏 JPEG 缩略图分区收据。
pub const OP_GALLERY_COMMIT: u16 = 272;
/// 愚人节活动：version=1 的已提交分区结果，包含独立战斗/直播凭证与实际奖励。
pub const OP_APRIL_FOOL_COMMIT: u16 = 273;
/// /user/recvLongTermCheckInReward（累计签到奖励）；成功变更由 OP_USER_COMMIT_V2 冻结实际分区。
pub const OP_LONG_TERM_CHECK_IN_REWARD: u16 = 274;
/// /quest/editStageSixStarTag（六星关卡词条保存）；成功变更由 OP_USER_COMMIT_V2 冻结实际分区。
pub const OP_EDIT_SIX_STAR_TAG: u16 = 275;
/// /quest/confirmSixStarReward（六星里程碑领奖）；成功变更由 OP_USER_COMMIT_V2 冻结实际分区。
pub const OP_CONFIRM_SIX_STAR_REWARD: u16 = 276;
/// /cg/addCgCollection 与 /cg/removeCgCollection；收藏列表变更由 OP_USER_COMMIT_V2 冻结实际分区。
pub const OP_CG_COLLECTION: u16 = 277;
/// /mainlineClue/*（解锁、阅读、领奖）；变更由 OP_USER_COMMIT_V2 冻结实际分区。
pub const OP_MAINLINE_CLUE: u16 = 278;
/// /troop/pinSpecialOperator；置顶 charId 变更由 OP_USER_COMMIT_V2 冻结实际分区。
pub const OP_PIN_SPECIAL_OPERATOR: u16 = 279;
/// 特勤节点。本次写入的分区随 OP_USER_COMMIT_V2 提交。
pub const OP_UNLOCK_SPECIAL_OPERATOR_NODE: u16 = 303;
// 280：旧基建时间推进，已退役，不再分配。
/// 当前基建时钟的版本化 WAL 操作码；实时请求和新版历史重放共用。
pub const OP_BUILDING_ELAPSED_RECYCLE: u16 = 281;
/// op 281 的空载荷只启用回收站；版本 1 同时启用会客室保底。
pub const BUILDING_ELAPSED_CLUE_GUARANTEE: u8 = 1;
/// 版本 2 增加制造站仓库容量限制。
pub const BUILDING_ELAPSED_WAREHOUSE: u8 = 2;
/// 版本 3 在开始计时时锁定订单种类和基础时长。
pub const BUILDING_ELAPSED_FIXED_ORDERS: u8 = 3;
/// 版本 4 启用宿舍单体回复的目标锁定。
pub const BUILDING_ELAPSED_DORM_LOCK: u8 = 4;
/// 版本 5 为建成的空白贸易站启动首单。
pub const BUILDING_ELAPSED_TRADE_INIT: u8 = 5;
/// 版本 6 用实际训练时间计算下一次专精的减时。
pub const BUILDING_ELAPSED_TRAIN_ASSIST: u8 = 6;
/// 版本 7 在全程协助结束时按教官归属武道积分。
pub const BUILDING_ELAPSED_TRAIN_WISDOM: u8 = 7;
/// 版本 8 扩展「公事公办」覆盖的中枢回复技能。
pub const BUILDING_ELAPSED_CONTROL_EXPANSION: u8 = 8;
/// 版本 9 分开计算「坚毅随和」的全员与同派系回复。
pub const BUILDING_ELAPSED_CONTROL_FACTION_MOOD: u8 = 9;
/// 版本 10 会客室空岗消费时间但不增加搜集进度。
pub const BUILDING_ELAPSED_CLUE_IDLE: u8 = 10;
/// 版本 11 在办公室联络次数满库时暂停心情消耗。
pub const BUILDING_ELAPSED_HIRE_IDLE_MOOD: u8 = 11;
/// 版本 12 只给符合派系人数门槛的贸易站应用对应中枢加成。
pub const BUILDING_ELAPSED_CONTROL_TRADE_THRESHOLD: u8 = 12;
/// 版本 13 按所在宿舍计算带有本房限定的资源点产出。
pub const BUILDING_ELAPSED_LOCAL_DORM_POINTS: u8 = 13;
/// 版本 14 在定时线索完成时结算技能倾向。
pub const BUILDING_ELAPSED_CLUE_TENDENCY: u8 = 14;
/// 版本 15 对齐回收站倒计时与产出结算的秒边界。
pub const BUILDING_ELAPSED_RECYCLE_COMPLETION: u8 = 15;
/// 版本 16 修正宿舍自身、排除自身与具名联动恢复的技能作用域。
pub const BUILDING_ELAPSED_DORM_SKILL_SCOPES: u8 = 16;
/// 版本 17 使用结算后的实际心情，包括浮点值。
pub const BUILDING_ELAPSED_PRECISE_AP: u8 = 17;
/// 版本 18 按请求时刻的心情排行自动换班预设。
pub const BUILDING_ELAPSED_TIMED_AUTO_PRESET: u8 = 18;
/// 版本 19 按宿舍进驻顺序触发「患难之交」。
pub const BUILDING_ELAPSED_DORM_ENTRY_ORDER: u8 = 19;
/// 版本 20 接入加工站按配方适用的固定心情成本修正。
pub const BUILDING_ELAPSED_WORKSHOP_AP_COST: u8 = 20;
/// 版本 21 将车尔尼的宿舍恢复限制为一名未满心情的同宿舍干员。
pub const BUILDING_ELAPSED_DORM_MEASURE_SCOPE: u8 = 21;
/// 版本 22 按当前锁定订单应用贸易长单技能的个人心情减耗。
pub const BUILDING_ELAPSED_TRADE_LONG_MOOD: u8 = 22;
/// 版本 23 按同站派系成员是否存在应用额外订单效率。
pub const BUILDING_ELAPSED_TRADE_PARTNER_PRESENCE: u8 = 23;
/// 版本 24 按贸易站古米在岗条件应用制造站作战记录生产力。
pub const BUILDING_ELAPSED_MANUFACTURE_PARTNER_PRESENCE: u8 = 24;
/// 版本 25 按宿舍其他干员数量应用 `dorm_rec_oneself2` 自身恢复。
pub const BUILDING_ELAPSED_DORM_SELF_COUNT: u8 = 25;
/// 版本 26 将加工站宿舍心情阈值从严格小于修正为含等于。
pub const BUILDING_ELAPSED_WORKSHOP_DORM_THRESHOLD: u8 = 26;
/// 版本 27 将回收站个人心情减耗投影到 `buff.apCost.self`。
pub const BUILDING_ELAPSED_RECYCLE_MOOD_COST: u8 = 27;
/// 版本 28 将赤金产线提供技能跨贸易站共享，但不回馈提供者所在站。
pub const BUILDING_ELAPSED_TRADE_GOLD_LINE_GLOBAL: u8 = 28;
/// 版本 29 叠加解析一个生产技能描述中的多段资源点效率条件。
pub const BUILDING_ELAPSED_MULTI_RESOURCE_SPEED: u8 = 29;
/// 版本 30 使 `manu_prod_spd&trade` 仅影响赤金制造配方。
pub const BUILDING_ELAPSED_MANUFACTURE_TRADE_GOLD_SCOPE: u8 = 30;
/// 版本 31 按内容包配方类型筛选 `manu_formula_spd` 生产力。
pub const BUILDING_ELAPSED_MANUFACTURE_FORMULA_SPEED_SCOPE: u8 = 31;
/// 版本 32 修正“消除自身心情消耗影响”仅抑制干员自耗技能，不清除房间基础消耗。
pub const BUILDING_ELAPSED_MANUFACTURE_SELF_COST_SCOPE: u8 = 32;
/// 版本 33 修正 `manu_constrLv` 的设施等级和排除活动室。
pub const BUILDING_ELAPSED_FACILITY_LEVEL_SCOPE: u8 = 33;
/// 版本 34 仅在训练室存在进行中的技能专精时应用 `control_train_spd`。
pub const BUILDING_ELAPSED_CONTROL_TRAINING_SCOPE: u8 = 34;
/// 版本 35 实现 `meet_team&char`，并只放大实际生效的会客室派系倾向。
pub const BUILDING_ELAPSED_CLUE_TENDENCY_SCOPE: u8 = 35;
/// 版本 36 由内容包贸易站相位选择新普通订单的权重档位。
pub const BUILDING_ELAPSED_TRADE_ORDER_RARITY: u8 = 36;
/// 版本 37 按技能描述排除活动室人员，修正基建计数型技能范围。
pub const BUILDING_ELAPSED_ACTIVITY_ROOM_EXCLUSION: u8 = 37;
/// 版本 38 使固定两件交付订单按实际交付数选择周期。
pub const BUILDING_ELAPSED_TRADE_ORDER_DURATION_SCOPE: u8 = 38;
/// 版本 39 初始化直达基建/干员操作中的新控制中枢技能投影。
pub const BUILDING_ELAPSED_CONTROL_STATIC_SKILL_SCOPE: u8 = 39;
/// 版本 40 在 04:00/16:00 生成 normal/assist/private 信赖气泡，替代逐秒累积。
pub const BUILDING_ELAPSED_FAVOR_BUBBLES: u8 = 40;
/// 41：加工站按配方显示铁匠及晶体技能，不重新解释旧 WAL。
pub const BUILDING_ELAPSED_WORKSHOP_FORMULA_WIRE: u8 = 41;
/// 中枢派系效果按技能数据中的名单结算，既有日志保留旧档案字段判定。
pub const BUILDING_ELAPSED_CONTROL_FACTION_ROSTER: u8 = 42;
/// Correctly decode training and workshop skills and restore missing manufacturing capacities.
pub const BUILDING_ELAPSED_SKILL_DATA_FIXES: u8 = 43;
/// 在建制造站使用已完工相位的基础仓容。
pub const BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE: u8 = 44;
/// /building/settleRecycleRoom（payload: {roomSlotIdList}）。
pub const OP_SETTLE_RECYCLE_ROOM: u16 = 282;
/// /building/boostRecycleRoom（payload: {roomSlotId,costItemList}）。
pub const OP_BOOST_RECYCLE_ROOM: u16 = 283;
/// /rlv2/getTicketAssistList：通用分区提交的操作标识，冻结候选及其一次性招募效果。
pub const OP_RLV2_GET_TICKET_ASSIST_LIST: u16 = 284;
/// /rlv2/recruitAssistChar；结果从招募券上已冻结的助战列表读取。
pub const OP_RLV2_RECRUIT_ASSIST_CHAR: u16 = 285;
/// /rlv2/stashRecruitTicket（payload {index}）。
pub const OP_RLV2_STASH_RECRUIT_TICKET: u16 = 286;
/// /rlv2/useStashedTicket（payload {id}；record.ts 决定重建候选）。
pub const OP_RLV2_USE_STASHED_TICKET: u16 = 287;
/// /rlv2/specialZone/leave（payload 空）。
pub const OP_RLV2_SPECIAL_ZONE_LEAVE: u16 = 288;
/// /rlv2/gridZone/moveTo（payload {route}）。
pub const OP_RLV2_GRID_ZONE_MOVE_TO: u16 = 289;
/// /rlv2/gridZone/moveAndBattleStart（payload {route,stageId,squad,battleId}）。
pub const OP_RLV2_GRID_ZONE_MOVE_AND_BATTLE_START: u16 = 290;
/// /rlv2/gridZone/emptyStep（payload 空）。
pub const OP_RLV2_GRID_ZONE_EMPTY_STEP: u16 = 291;
/// /rlv2/gridZone/readStepZero（payload 空）。
pub const OP_RLV2_GRID_ZONE_READ_STEP_ZERO: u16 = 292;
/// /rlv2/scrap/changeVehicle（payload {instId}；null 表示步行）。
pub const OP_RLV2_SCRAP_CHANGE_VEHICLE: u16 = 293;
/// /rlv2/scrap/loseScrap（payload {instId}）。
pub const OP_RLV2_SCRAP_DISCARD: u16 = 294;
/// /rlv2/scrap/identify（payload {count}；以 record.ts 重算结果）。
pub const OP_RLV2_SCRAP_IDENTIFY: u16 = 295;
/// /rlv2/sacrificeChoice 的 rogue_6 废品交换（payload {choice,leave}）。
pub const OP_RLV2_SCRAP_SACRIFICE_CHOICE: u16 = 296;
/// /rlv2/normal/unlockBuff（payload {theme,buff}）。
pub const OP_RLV2_UNLOCK_BUFF: u16 = 297;
pub const OP_RLV2_EXPEDITION_CHOICE: u16 = 298;
pub const OP_RLV2_CONFIRM_EXPEDITION_RETURN: u16 = 299;
pub const OP_RLV2_CLAIM_SAMPLES: u16 = 300;
pub const OP_RLV2_PURCHASE_LEVELS: u16 = 301;
pub const OP_RLV2_REFRESH_MONTH_MISSION: u16 = 302;
/// 官服存档导入后的完整玩家镜像，包含经校验的目标 UID。
pub const OP_SAVE_IMPORT: u16 = 304;
/// 活动登录与签到；已提交分区由 OP_USER_COMMIT_V2 冻结并恢复。
pub const OP_ACTIVITY_CHECKIN: u16 = 305;
/// 奇象巡展玩家状态，使用 OP_USER_COMMIT_V2 记录已提交分区。
pub const OP_ARKHUB: u16 = 306;
pub const OP_AUTOCHESS: u16 = 307;
pub const OP_ACT46SIDE: u16 = 308;
/// 视相博物馆玩家状态，使用 OP_USER_COMMIT_V2 记录已提交分区。
pub const OP_ARCADE: u16 = 309;
pub const OP_ACT35SIDE: u16 = 310;
pub const OP_ARKODC: u16 = 311;
pub const OP_ACT55SIDE: u16 = 312;
pub const OP_ACT38SIDE: u16 = 313;
/// 相谈室·御影玩家状态，随 OP_USER_COMMIT_V2 记录已提交分区。
pub const OP_ACT44SIDE: u16 = 314;
pub const OP_ACT54SIDE: u16 = 315;
pub const OP_ACT29SIDE: u16 = 316;
/// 活动迷雾关卡解锁回执。
pub const OP_UNLOCK_STAGE_FOG: u16 = 317;
/// 沃伦姆德焦朽事记同步和关卡入口初始化（分区回执）。
pub const OP_WOLUMONDE_REFRESH: u16 = 318;
/// 沃伦姆德活动任务领取（分区回执）。
pub const OP_ACTIVITY_MISSION: u16 = 319;
pub const OP_ACT3D0: u16 = 320;
pub const OP_ACT12SIDE: u16 = 321;
pub const OP_ACT13D5: u16 = 322;
pub const OP_ACT24SIDE: u16 = 323;
pub const OP_ACT13SIDE: u16 = 324;
/// 愚人号地图进度与奖励，随 OP_USER_COMMIT_V2 保存已提交分区。
pub const OP_ACT17SIDE: u16 = 325;
pub const OP_ACT20SIDE: u16 = 326;
/// 叙拉古人地图进度与奖励，随 OP_USER_COMMIT_V2 记录已提交分区。
pub const OP_ACT21SIDE: u16 = 327;
/// 孤星调查、关卡和技术转化，共用已提交分区的重放。
pub const OP_ACT25SIDE: u16 = 328;
/// 火山旅梦营业、关卡进度与奖励，随 OP_USER_COMMIT_V2 保存已提交分区。
pub const OP_ACT27SIDE: u16 = 329;
/// 泰拉饭图鉴进度与奖励，随 OP_USER_COMMIT_V2 记录已提交分区。
pub const OP_ACT36SIDE: u16 = 330;
/// 制铳师之夜订单、收益及战斗，随 OP_USER_COMMIT_V2 记录已提交分区。
pub const OP_ACT42SIDE: u16 = 331;
/// 无忧梦呓的大厅、关卡和奖励，随 OP_USER_COMMIT_V2 记录已提交分区。
pub const OP_ACT45SIDE: u16 = 332;
/// 绿野幻梦关卡和解密进度，随 OP_USER_COMMIT_V2 保存已提交分区。
pub const OP_ACT19SIDE: u16 = 333;
/// 水晶箭行动，随 OP_USER_COMMIT_V2 保存已提交分区。
pub const OP_ACT32SIDE: u16 = 334;

/// 矢量突破的活动刷新及 V2 业务，以已提交分区记录。
pub const OP_VEC_BREAK: u16 = 335;
/// 故事集限时进度、里程碑和战斗奖励以 OP_USER_COMMIT_V2 记录已结算分区。
pub const OP_STORY_COLLECTION: u16 = 336;
pub const OP_BOSS_RUSH: u16 = 337;
pub const OP_MAINLINE_BP: u16 = 338;
/// 特别公开招募入口以 OP_USER_COMMIT_V2 保存。
pub const OP_RECRUIT_ONLY: u16 = 339;
/// 争锋频道玩家进度及结算回执，随 OP_USER_COMMIT_V2 保存。
pub const OP_ENEMY_DUEL: u16 = 340;
/// 逐影集趣的活动状态、战斗凭证和领奖结果随 OP_USER_COMMIT_V2 保存。
pub const OP_ACT_DP: u16 = 341;
pub const OP_FLOAT_PARADE: u16 = 342;
pub const OP_MAIN_BUFF: u16 = 343;
pub const OP_ACT5D0: u16 = 344;
pub const OP_MAINSS: u16 = 345;
/// 限时收集进度与领奖，随 OP_USER_COMMIT_V2 保存已提交分区。
pub const OP_COLLECTION: u16 = 346;
/// 阵地足球进度、战斗凭证和奖励，随 OP_USER_COMMIT_V2 保存已提交分区。
pub const OP_ACT_FOOTBALL: u16 = 347;
pub const OP_ACT42D0: u16 = 348;
/// 共竞目标投影与玩家领奖，随 OP_USER_COMMIT_V2 恢复已提交分区。
pub const OP_TEAM_QUEST: u16 = 349;
/// 次生预案的活动进度、生产余量和战斗回执由 OP_USER_COMMIT_V2 恢复。
pub const OP_HALFIDLE: u16 = 350;
/// 别传活动的钱包、战斗凭证及结算分区随 OP_USER_COMMIT_V2 恢复。
pub const OP_ACT9D0: u16 = 351;
/// 促融共竞赛季进度、奖励和对局回执，随 OP_USER_COMMIT_V2 保存已提交分区。
pub const OP_MULTIPLAY_V3: u16 = 352;
/// 联锁竞赛的编队、驻守、战斗与奖励由 OP_USER_COMMIT_V2 保存已提交分区。
pub const OP_INTERLOCK: u16 = 353;
/// 隐秘战线与尘封密室的结算、解锁与奖励以已提交分区记录。
pub const OP_FIFTH_ANNIV: u16 = 354;
/// 多维合作的活动状态随 OP_USER_COMMIT_V2 保存。
pub const OP_MULTIPLAY: u16 = 355;
pub const OP_MULTIPLAY_VERIFY2: u16 = 356;
/// 初版矢量突破的战斗、驻防和领奖，随 OP_USER_COMMIT_V2 保存。
pub const OP_VEC_BREAK_ORIGINAL: u16 = 357;
pub const OP_RLV2_COPPER: u16 = 367;
pub const OP_DEFAULT_ACTIVITY: u16 = 370;
/// 首期卫戍协议的对局、任务和奖励随 OP_USER_COMMIT_V2 保存。
pub const OP_AUTOCHESS_VERIFY1: u16 = 358;
/// 保全派驻的对局、候选、战斗凭证与奖励随 OP_USER_COMMIT_V2 保存。
pub const OP_TOWER: u16 = 359;
/// 回流剿灭训练窗口与客户端投影，随 OP_USER_COMMIT_V2 恢复已提交分区。
pub const OP_CAMPAIGN_RETURN_TRAINING: u16 = 360;
/// 萨卡兹的无终奇语局内操作，由 OP_USER_COMMIT_V2 记录变更分区。
pub const OP_RLV2_SARKAZ: u16 = 362;

/// 好友隐私设置，随 OP_USER_COMMIT_V2 记录变更分区。
pub const OP_SET_FRIEND_PRIVATE: u16 = 371;
/// 生日绑定与分享计数/奖励分区，由 OP_USER_COMMIT_V2 原子保存。
pub const OP_BIND_BIRTHDAY: u16 = 372;
pub const OP_CONFIRM_SHARE_MISSION: u16 = 373;

/// 沙洲遗闻的演算进度、存档和战斗凭证，随 OP_USER_COMMIT_V2 保存。
pub const OP_SANDBOX_V2: u16 = 374;
/// 重启锚点的演算、战斗凭证和发奖分区随 OP_USER_COMMIT_V2 保存。
pub const OP_SANDBOX_V3: u16 = 375;
/// 灰蕈迷境的对局、进度和发奖由 OP_USER_COMMIT_V2 恢复已提交分区。
pub const OP_ACT12D6: u16 = 376;
/// 基建解锁和抽池通知观察点，使用 OP_USER_COMMIT_V2 分区提交。
pub const OP_BUILDING_PUSH_REFRESH: u16 = 377;
/// 通用解锁观察点，使用 OP_USER_COMMIT_V2 分区提交。
pub const OP_SYSTEM_PUSH_REFRESH: u16 = 378;
/// 水月与深蓝之树地区委托。
pub const OP_RLV2_NODE_MISSION: u16 = 368;
/// /rlv2/useTotem（载荷 {totemIndex,nodeIndex}）。
pub const OP_RLV2_USE_TOTEM: u16 = 361;
