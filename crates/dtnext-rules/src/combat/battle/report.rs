//! 客户端战报编解码与公共统计投影。
//!
//! 只解释原生载荷，不判定各玩法的胜负、凭证归属、重试或奖励。
//! 调用方保留各自的 loginTime 快照/回退和错误响应，避免跨模式结算规则相互渗透。

use aes::cipher::generic_array::GenericArray;
use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

/// 原生 AES-128-CBC 密钥前缀；loginTime 必须使用该玩法认可的开战快照。
const BATTLE_KEY_PREFIX: &str = "pM6Umv*^hVQuB6t&";

/// 客户端当前登录时间取存档 `pushFlags.status`；缺失时沿用 0。开战快照由各玩法独立保存。
pub fn login_time_of(state: &mut PlayerState) -> i64 {
    state.get_i64(&["pushFlags", "status"]).unwrap_or(0)
}

/// 解密客户端战斗数据：hex → 末 16 字节 IV，其余 AES-128-CBC 密文 → JSON。
pub(crate) fn decrypt_battle_data(data: &str, login_time: i64) -> Result<Value, ()> {
    let bytes = hex::decode(data).map_err(|_| ())?;
    if bytes.len() < 32 || bytes.len() % 16 != 0 {
        return Err(());
    }
    let split = bytes.len() - 16;
    let (cipher_text, iv) = bytes.split_at(split);
    let digest = md5_bytes(format!("{BATTLE_KEY_PREFIX}{login_time}").as_bytes());
    let key = GenericArray::from_slice(&digest);
    let iv = GenericArray::from_slice(iv);
    let mut buffer = cipher_text.to_vec();
    let plain = cbc::Decryptor::<aes::Aes128>::new(key, iv)
        .decrypt_padded_mut::<Pkcs7>(&mut buffer)
        .map_err(|_| ())?;
    dtnext_json::from_slice(plain).map_err(|_| ())
}

/// 允许省略 stageId，显式传入 null 或非字符串则拒绝。
pub(crate) fn match_stage_report(
    data: &str,
    login_time: i64,
    battle_id: &str,
    stage_id: &str,
) -> Option<Value> {
    let report = decrypt_battle_data(data, login_time).ok()?;
    let matches = report["battleId"].as_str() == Some(battle_id)
        && report.get("stageId").is_none_or(|id| id.as_str() == Some(stage_id));
    matches.then_some(report)
}

pub(crate) fn marked_cheat(data: &Value) -> bool {
    match &data["isCheat"] {
        Value::Null | Value::Bool(false) => false,
        Value::String(flag) => !flag.is_empty() && flag != "0",
        flag => flag.as_i64() != Some(0),
    }
}

/// MD5（RFC 1321）——只用于推导战斗数据的 AES key，不用于安全用途。
fn md5_bytes(input: &[u8]) -> [u8; 16] {
    const SHIFTS: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    // MD5 常量表（RFC 1321 的 floor(2^32 * |sin(i+1)|)，直接写死避免浮点差异）。
    let table: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let mut state: [u32; 4] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476];
    let mut message = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_le_bytes());
    for chunk in message.chunks_exact(64) {
        let mut words = [0u32; 16];
        for (index, word) in words.iter_mut().enumerate() {
            let start = index * 4;
            *word = u32::from_le_bytes([
                chunk[start],
                chunk[start + 1],
                chunk[start + 2],
                chunk[start + 3],
            ]);
        }
        let [mut a, mut b, mut c, mut d] = state;
        for index in 0..64 {
            let (f, g) = match index / 16 {
                0 => ((b & c) | (!b & d), index),
                1 => ((d & b) | (!d & c), (5 * index + 1) % 16),
                2 => (b ^ c ^ d, (3 * index + 5) % 16),
                _ => (c ^ (b | !d), (7 * index) % 16),
            };
            let rotated = a
                .wrapping_add(f)
                .wrapping_add(table[index])
                .wrapping_add(words[g])
                .rotate_left(SHIFTS[index])
                .wrapping_add(b);
            a = d;
            d = c;
            c = b;
            b = rotated;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (index, word) in state.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    out
}

/// 解密 battleData.isCheat（客户端 encryptIsCheat：battleId 每字节 +7 后 base64）。
///
/// 非法 base64 / 非 UTF-8 解回 None（结算按无上下文处理，不抛错）。
pub fn decrypt_is_cheat(is_cheat: &str) -> Option<String> {
    let decoded = BASE64.decode(is_cheat.trim()).ok()?;
    let bytes: Vec<u8> = decoded.iter().map(|value| value.wrapping_sub(7)).collect();
    String::from_utf8(bytes).ok()
}

/// 从解密后的战报里读战斗号 / 结算状态 / 击杀数。
pub(crate) fn report_fields(report: &Value) -> (String, i64, i64) {
    let battle_id = report
        .get("battleId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let complete_state = report
        .get("completeState")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    // checkKilledCnt 是校验标志（真实战报中击杀 41 时仍为 1），不是击杀数量。
    let kills = report
        .get("killCnt")
        .and_then(Value::as_i64)
        .or_else(|| {
            report
                .get("battleData")
                .and_then(|value| value.get("stats"))
                .and_then(|value| value.get("killedEnemiesCnt"))
                .and_then(Value::as_i64)
        })
        .unwrap_or(0)
        .max(0);
    (battle_id, complete_state, kills)
}

/// 从解密后的战报里取三路战斗统计（enemyStats 数组 / extraBattleInfo 对象 / totalHeal）。
pub(super) fn battle_stats_payload(report: &Value) -> (Value, Value, i64) {
    let stats = report
        .get("battleData")
        .and_then(|value| value.get("stats"));
    let enemy_stats = stats
        .and_then(|value| value.get("enemyStats"))
        .cloned()
        .unwrap_or(Value::Null);
    let extra_info = stats
        .and_then(|value| value.get("extraBattleInfo"))
        .cloned()
        .unwrap_or(Value::Null);
    // totalHeal：活动累计治疗量勋章（ActivityBattleHeal）用；缺字段按 0 计。
    let total_heal = stats
        .and_then(|value| value.get("totalHeal"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    (enemy_stats, extra_info, total_heal)
}

pub(crate) fn merge_activity_battle_stats(report: &mut Value, battle_data: Option<&Value>) {
    let outer = battle_data.and_then(|data| data.get("stats"));
    let inner = report.pointer("/battleData/stats");
    let mut stats = serde_json::Map::new();
    for log in [outer, inner]
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
    {
        for (key, value) in log {
            let decoded = match value {
                Value::Null => None,
                Value::String(text) => {
                    Some(dtnext_json::from_str(text).unwrap_or_else(|_| value.clone()))
                }
                _ => Some(value.clone()),
            };
            if let Some(value) = decoded.filter(|value| !value.is_null()) {
                stats.insert(key.clone(), value);
            }
        }
    }
    if !stats.is_empty() && report.is_object() {
        if !report.get("battleData").is_some_and(Value::is_object) {
            report["battleData"] = json!({});
        }
        report["battleData"]["stats"] = Value::Object(stats);
    }
}
