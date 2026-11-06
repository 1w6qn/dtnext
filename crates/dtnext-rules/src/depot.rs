//! /depot/* —— 仓库凭证详情与使用（切片 67）。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/depot/：
//! - 凭证池两来源：可选辅助文件 data/depot/voucher.json（干员兑换券）+ item_table.Items[].VoucherRelateList
//!   反查（材料/芯片提货券，按物品 SortId 升序）；
//! - 详情端点只读；使用端点先校验持有量再扣证、按池发放；任一校验失败 fail-closed（不扣不发），
//!   由调用方回 200 空回执（与参考实现一致）；仅缺内容包/内部错误才返回 Err；
//! - 随机选择（材料凭证、干员凭证）由调用方给种子随机源：WAL 只记请求参数，重放用同一
//!   (uid, seq, ts, itemId, count) 种子即可复演同一结果。

use std::collections::HashMap;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::char_grant::{grant_char, CharGetOutcome};
use crate::item::{deduct, grant, is_consumable_type, item_type_name, status_field, GrantedItem};
use crate::RuleError;

/// 物品表/容器。
pub const ITEM_TABLE: &str = "item_table";
pub const ITEMS_CONTAINER: &str = "Items";
/// 满潜能凭证反查表（charId -> ItemId）。
pub const FULL_POTENTIAL_CONTAINER: &str = "FullPotentialCharacters";
/// 满潜能凭证的道具类型名（通用道具，任意干员可用）。
pub const FULL_POTENTIAL_TYPE: &str = "VOUCHER_FULL_POTENTIAL";

/// 凭证池条目（响应里的 ItemBundle）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoucherItem {
    pub id: String,
    pub count: i64,
    pub ty: String,
}

impl VoucherItem {
    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "count": self.count, "type": self.ty })
    }
}

/// 凭证信息（voucher.json 结构 + 材料凭证反查构造的同形结构）。
#[derive(Debug, Clone)]
pub struct VoucherInfo {
    pub voucher_type: String,
    pub pick_num: i64,
    pub bg_desc: Option<String>,
    pub extra: Value,
    pub items: Vec<VoucherItem>,
    pub start_ts: i64,
    pub end_ts: i64,
}

/// 只读凭证表（data/depot/voucher.json）：干员兑换券的可选池。
#[derive(Debug, Clone, Default)]
pub struct VoucherTable {
    map: HashMap<String, VoucherInfo>,
}

impl VoucherTable {
    /// 解析 voucher.json；条目级容错（坏条目跳过），整文件非法才报错。
    pub fn from_json(bytes: &[u8]) -> Result<Self, RuleError> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|err| RuleError::internal(format!("凭证表解析失败：{err}")))?;
        let Some(root) = value.as_object() else {
            return Err(RuleError::internal("凭证表不是 JSON 对象"));
        };
        let mut map = HashMap::new();
        for (item_id, entry) in root {
            let Some(obj) = entry.as_object() else { continue };
            let voucher_type = obj
                .get("voucherType")
                .and_then(Value::as_str)
                .unwrap_or("CHAR_VOUCHER")
                .to_string();
            let pick_num = obj.get("pickNum").and_then(Value::as_i64).unwrap_or(1).max(1);
            let bg_desc = obj
                .get("voucherBgDec")
                .and_then(Value::as_str)
                .map(|text| text.to_string());
            let extra = obj
                .get("extraDataDic")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let mut items = Vec::new();
            if let Some(list) = obj.get("itemList").and_then(Value::as_array) {
                for raw in list {
                    let Some(item) = raw.as_object() else { continue };
                    let Some(id) = item.get("id").and_then(Value::as_str) else { continue };
                    items.push(VoucherItem {
                        id: id.to_string(),
                        count: item.get("count").and_then(Value::as_i64).unwrap_or(1),
                        ty: item
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or("CHAR")
                            .to_string(),
                    });
                }
            }
            let valid = obj.get("validTimeInfo");
            let start_ts = valid
                .and_then(|value| value.get("startTs"))
                .and_then(Value::as_i64)
                .unwrap_or(-1);
            let end_ts = valid
                .and_then(|value| value.get("endTs"))
                .and_then(Value::as_i64)
                .unwrap_or(-1);
            map.insert(
                item_id.to_string(),
                VoucherInfo {
                    voucher_type,
                    pick_num,
                    bg_desc,
                    extra,
                    items,
                    start_ts,
                    end_ts,
                },
            );
        }
        Ok(Self { map })
    }

    pub fn get(&self, item_id: &str) -> Option<&VoucherInfo> {
        self.map.get(item_id)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// splitmix64 随机源：同种子 -> 同序列（跨平台一致）。
pub struct VoucherRng {
    state: u64,
}

impl VoucherRng {
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed ^ 0x9E37_79B9_7F4A_7C15,
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// [0, n) 均匀取值；n <= 1 时恒 0。
    pub fn below(&mut self, n: usize) -> usize {
        if n <= 1 {
            return 0;
        }
        (self.next_u64() % n as u64) as usize
    }
}

fn fnv1a_add(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
}

/// 凭证随机种子：(uid, WAL seq, ts, itemId, count) 的 FNV-1a 64；重放同参数 -> 同结果。
pub fn voucher_seed(uid: &str, seq: u64, now: i64, item_id: &str, count: i64) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    fnv1a_add(&mut hash, uid.as_bytes());
    fnv1a_add(&mut hash, &seq.to_le_bytes());
    fnv1a_add(&mut hash, &now.to_le_bytes());
    fnv1a_add(&mut hash, item_id.as_bytes());
    fnv1a_add(&mut hash, &count.to_le_bytes());
    hash
}

/// 物品真实类型/名字（item_table.Items）。
fn item_meta(package: &Package, item_id: &str) -> Option<(String, String)> {
    let record = package.record(ITEM_TABLE, ITEMS_CONTAINER, item_id)?;
    let ty = package
        .enum_name(crate::item::ITEM_TYPE_ENUM, record.i64("ItemType").unwrap_or(0))?
        .to_string();
    let name = record.str("Name").unwrap_or(item_id).to_string();
    Some((ty, name))
}

/// 余额（按物品类型三选一：status / consumable 实例 / inventory）。
fn stock_count(
    state: &mut PlayerState,
    item_type: &str,
    item_id: &str,
    inst_id: Option<&str>,
) -> i64 {
    if let Some(field) = status_field(item_type) {
        return state.get_i64(&["status", field]).unwrap_or(0);
    }
    if is_consumable_type(item_type) {
        let inst = inst_id.unwrap_or("");
        return state
            .get_i64(&["consumable", item_id, inst, "count"])
            .unwrap_or(0);
    }
    state.inventory_count(item_id)
}

fn has_stock(
    state: &mut PlayerState,
    item_type: &str,
    item_id: &str,
    inst_id: Option<&str>,
    count: i64,
) -> bool {
    count > 0 && stock_count(state, item_type, item_id, inst_id) >= count
}

/// item_table 反查：与 voucherId 关联的物品（按物品 SortId 升序）。
pub fn material_pool(package: Option<&Package>, voucher_id: &str) -> Vec<VoucherItem> {
    let Some(package) = package else {
        return Vec::new();
    };
    let Some(keys) = package.keys(ITEM_TABLE, ITEMS_CONTAINER) else {
        return Vec::new();
    };
    let mut found: Vec<(i64, VoucherItem)> = Vec::new();
    for key in keys {
        let Some(record) = package.record(ITEM_TABLE, ITEMS_CONTAINER, &key) else {
            continue;
        };
        let Some(list) = record.list("VoucherRelateList") else {
            continue;
        };
        for index in 0..list.len() {
            let Some(entry) = list.table(index) else { continue };
            if entry.str("VoucherId") != Some(voucher_id) {
                continue;
            }
            let ty = entry
                .i64("VoucherItemType")
                .and_then(|value| package.enum_name(crate::item::ITEM_TYPE_ENUM, value))
                .map(|name| name.to_string())
                .or_else(|| item_type_name(package, &key))
                .unwrap_or_default();
            let sort_id = record.i64("SortId").unwrap_or(i64::MAX);
            found.push((
                sort_id,
                VoucherItem {
                    id: key.clone(),
                    count: 1,
                    ty,
                },
            ));
            break;
        }
    }
    found.sort_by_key(|(sort_id, _)| *sort_id);
    found.into_iter().map(|(_, item)| item).collect()
}

/// 凭证信息：voucher.json 优先，其次材料凭证反查；都没有 -> None。
pub fn voucher_info(
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    voucher_id: &str,
) -> Option<VoucherInfo> {
    if let Some(info) = table.and_then(|table| table.get(voucher_id)) {
        return Some(info.clone());
    }
    let pool = material_pool(package, voucher_id);
    if pool.is_empty() {
        return None;
    }
    Some(VoucherInfo {
        voucher_type: "MATERIAL_VOUCHER".to_string(),
        pick_num: 1,
        bg_desc: None,
        extra: json!({}),
        items: pool,
        start_ts: -1,
        end_ts: -1,
    })
}

/// /depot/getVoucherDetail 的凭证体（不含 delta）。
pub fn detail_json(info: &VoucherInfo) -> Value {
    let items: Vec<Value> = info.items.iter().map(VoucherItem::to_json).collect();
    let mut map = Map::new();
    map.insert("voucherType".to_string(), json!(info.voucher_type));
    map.insert("pickNum".to_string(), json!(info.pick_num));
    map.insert(
        "voucherBgDec".to_string(),
        match &info.bg_desc {
            Some(text) => json!(text),
            None => Value::Null,
        },
    );
    map.insert("extraDataDic".to_string(), info.extra.clone());
    map.insert("itemList".to_string(), Value::Array(items));
    map.insert(
        "validTimeInfo".to_string(),
        json!({ "startTs": info.start_ts, "endTs": info.end_ts }),
    );
    Value::Object(map)
}

/// /depot/getCharGachaVoucherDetail 的 info（凭证不存在 -> None）。
pub fn char_info_json(
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    item_id: &str,
) -> Option<Value> {
    let info = voucher_info(package, table, item_id)?;
    let pool: Vec<Value> = info
        .items
        .iter()
        .map(|item| json!({ "charId": item.id }))
        .collect();
    Some(json!({
        "voucherId": item_id,
        "pickNum": info.pick_num,
        "hasSecurity": false,
        "securityRarity": 0,
        "startTime": info.start_ts,
        "endTime": info.end_ts,
        "voucherType": info.voucher_type,
        "rarityRateList": Vec::<Value>::new(),
        "pool": pool,
        "detailData": info.extra,
    }))
}

/// /depot/getMaterialVoucherDetail 的 info（材料/芯片凭证池）。
pub fn material_info_json(package: Option<&Package>, item_id: &str) -> Value {
    let pool: Vec<Value> = material_pool(package, item_id)
        .iter()
        .enumerate()
        .map(|(index, item)| {
            json!({
                "itemId": item.id,
                "itemType": item.ty,
                "itemNum": 1,
                "groupId": "1",
                "sortId": index as i64 + 1,
            })
        })
        .collect();
    json!({
        "voucherId": item_id,
        "pickNum": 1,
        "startTime": -1,
        "endTime": -1,
        "picId": item_id,
        "pool": pool,
    })
}

/// 发放一个池条目：CHAR 走干员入账（新建实例/潜能/凭证），其余按 item_table 真实类型入背包。
fn grant_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    item: &VoucherItem,
) -> Result<GrantedItem, RuleError> {
    if item.ty == "CHAR" {
        grant_char(state, package, now, &item.id, "NORMAL")?;
        return Ok(GrantedItem {
            id: item.id.clone(),
            count: 1,
            ty: "CHAR".to_string(),
        });
    }
    let ty = item_type_name(package, &item.id).unwrap_or_else(|| item.ty.clone());
    grant(state, now, &item.id, &ty, item.count)?;
    Ok(GrantedItem {
        id: item.id.clone(),
        count: item.count,
        ty,
    })
}

/// /depot/voucherGacha：从凭证池选一个指定条目。
pub fn voucher_gacha(
    state: &mut PlayerState,
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    now: i64,
    item_id: &str,
    inst_id: Option<&str>,
    char_id: &str,
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法读取凭证配置"));
    };
    let Some(info) = voucher_info(Some(package), table, item_id) else {
        return Ok(None);
    };
    let Some(picked) = info.items.iter().find(|item| item.id == char_id).cloned() else {
        return Ok(None);
    };
    let Some((voucher_type, voucher_name)) = item_meta(package, item_id) else {
        return Ok(None);
    };
    if !has_stock(state, &voucher_type, item_id, inst_id, 1) {
        return Ok(None);
    }
    deduct(state, &voucher_type, &voucher_name, item_id, inst_id, 1)?;
    let item = grant_reward(state, package, now, &picked)?;
    Ok(Some(vec![item]))
}

/// 计划材料凭证发放（随机有放回抽取 count 次）；池空或 count 非法 -> None。
pub fn plan_material_voucher(
    package: Option<&Package>,
    item_id: &str,
    count: i64,
    rng: &mut VoucherRng,
) -> Result<Option<Vec<VoucherItem>>, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法读取凭证配置"));
    };
    if count <= 0 {
        return Ok(None);
    }
    let pool = material_pool(Some(package), item_id);
    if pool.is_empty() {
        return Ok(None);
    }
    let mut picks = Vec::with_capacity(count as usize);
    for _ in 0..count {
        picks.push(pool[rng.below(pool.len())].clone());
    }
    Ok(Some(picks))
}

/// 结算材料凭证：校验持有量 -> 扣证 -> 按计划发放。
pub fn apply_material_voucher(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    item_id: &str,
    inst_id: Option<&str>,
    picks: &[VoucherItem],
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    if picks.is_empty() {
        return Ok(None);
    }
    let Some((voucher_type, voucher_name)) = item_meta(package, item_id) else {
        return Ok(None);
    };
    let count = picks.len() as i64;
    if !has_stock(state, &voucher_type, item_id, inst_id, count) {
        return Ok(None);
    }
    deduct(state, &voucher_type, &voucher_name, item_id, inst_id, count)?;
    let mut out = Vec::with_capacity(picks.len());
    for pick in picks {
        out.push(grant_reward(state, package, now, pick)?);
    }
    Ok(Some(out))
}

/// 计划干员凭证发放：池 = itemList 中 type == CHAR 的条目；池空 -> None。
pub fn plan_char_voucher(
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    item_id: &str,
    rng: &mut VoucherRng,
) -> Result<Option<VoucherItem>, RuleError> {
    let Some(info) = voucher_info(package, table, item_id) else {
        return Ok(None);
    };
    let pool: Vec<&VoucherItem> = info.items.iter().filter(|item| item.ty == "CHAR").collect();
    if pool.is_empty() {
        return Ok(None);
    }
    Ok(Some(pool[rng.below(pool.len())].clone()))
}

/// 结算干员凭证：校验持有量 -> 扣证 -> 发放随机干员。
pub fn apply_char_voucher(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    item_id: &str,
    inst_id: Option<&str>,
    picked: &VoucherItem,
) -> Result<Option<CharGetOutcome>, RuleError> {
    let Some((voucher_type, voucher_name)) = item_meta(package, item_id) else {
        return Ok(None);
    };
    if !has_stock(state, &voucher_type, item_id, inst_id, 1) {
        return Ok(None);
    }
    deduct(state, &voucher_type, &voucher_name, item_id, inst_id, 1)?;
    let outcome = grant_char(state, package, now, &picked.id, "NORMAL")?;
    Ok(Some(outcome))
}

/// 解析 choices：[{id,count}] 且 count 为正整数、id 非空。
fn parse_choices(choices: &Value) -> Option<Vec<(String, i64)>> {
    let list = choices.as_array()?;
    let mut out = Vec::with_capacity(list.len());
    for raw in list {
        let entry = raw.as_object()?;
        let id = entry.get("id")?.as_str()?;
        if id.is_empty() {
            return None;
        }
        let count = entry.get("count")?.as_i64()?;
        if count <= 0 {
            return None;
        }
        out.push((id.to_string(), count));
    }
    Some(out)
}

/// /depot/useOptionVoucher：校验链全部通过才扣证发放，返回原样回显的 [(id, count)]。
pub fn use_option_voucher(
    state: &mut PlayerState,
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    now: i64,
    item_id: &str,
    inst_id: Option<&str>,
    voucher_count: Option<i64>,
    choices: &Value,
) -> Result<Option<Vec<(String, i64)>>, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法读取凭证配置"));
    };
    let consume_count = voucher_count.unwrap_or(1);
    if consume_count <= 0 {
        return Ok(None);
    }
    let Some(choices) = parse_choices(choices) else {
        return Ok(None);
    };
    let Some(info) = voucher_info(Some(package), table, item_id) else {
        return Ok(None);
    };
    let Some((voucher_type, voucher_name)) = item_meta(package, item_id) else {
        return Ok(None);
    };
    if !info.items.is_empty() {
        let allowed = |id: &str| info.items.iter().any(|item| item.id == id);
        if choices.iter().any(|(id, _)| !allowed(id)) {
            return Ok(None);
        }
    }
    let pick_num = info.pick_num.max(1);
    if choices.len() as i64 > pick_num.saturating_mul(consume_count) {
        return Ok(None);
    }
    for (id, count) in &choices {
        let pool_count = info
            .items
            .iter()
            .find(|item| &item.id == id)
            .map(|item| item.count)
            .unwrap_or(1);
        if *count > pool_count {
            return Ok(None);
        }
    }
    if !has_stock(state, &voucher_type, item_id, inst_id, consume_count) {
        return Ok(None);
    }
    deduct(state, &voucher_type, &voucher_name, item_id, inst_id, consume_count)?;
    for (id, count) in &choices {
        grant_reward(
            state,
            package,
            now,
            &VoucherItem {
                id: id.clone(),
                count: *count,
                ty: item_type_name(package, id).unwrap_or_default(),
            },
        )?;
    }
    Ok(Some(choices))
}

/// 满潜能凭证 -> 持有该干员的实例（显式 charInstId 优先，否则按 itemId 反查 charId）。
pub fn full_potential_target(
    state: &mut PlayerState,
    package: Option<&Package>,
    item_id: &str,
    char_inst_id: Option<i64>,
) -> Option<i64> {
    if let Some(inst_id) = char_inst_id {
        return Some(inst_id);
    }
    let package = package?;
    let keys = package.keys(ITEM_TABLE, FULL_POTENTIAL_CONTAINER)?;
    let char_id = keys.into_iter().find(|key| {
        package
            .record(ITEM_TABLE, FULL_POTENTIAL_CONTAINER, key)
            .and_then(|record| record.str("ItemId").map(|value| value == item_id))
            .unwrap_or(false)
    })?;
    let inst_keys = state.object_keys(&["troop", "chars"])?;
    for raw_key in inst_keys {
        let Ok(inst_id) = raw_key.parse::<i64>() else {
            continue;
        };
        let matched = state
            .get(&["troop", "chars", raw_key.as_str()])
            .and_then(|value| value.get("charId").and_then(Value::as_str).map(|id| id == char_id))
            .unwrap_or(false);
        if matched {
            return Some(inst_id);
        }
    }
    None
}

/// /depot/useFullPotentialItem：把目标干员潜能提到上限（消耗 1 件满潜能凭证）。
pub fn use_full_potential(
    state: &mut PlayerState,
    package: Option<&Package>,
    item_id: &str,
    char_inst_id: Option<i64>,
) -> Result<bool, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法读取凭证配置"));
    };
    let Some(target_inst) = full_potential_target(state, Some(package), item_id, char_inst_id)
    else {
        return Ok(false);
    };
    let Some(char_id) = state
        .get(&["troop", "chars", target_inst.to_string().as_str()])
        .and_then(|value| value.get("charId").and_then(Value::as_str).map(|id| id.to_string()))
    else {
        return Ok(false);
    };
    let Some(record) = package.record(
        crate::char_ops::CHARACTER_TABLE,
        crate::char_ops::CHARS_CONTAINER,
        &char_id,
    ) else {
        return Ok(false);
    };
    let Some((item_type, _)) = item_meta(package, item_id) else {
        return Ok(false);
    };
    if item_type != FULL_POTENTIAL_TYPE {
        return Ok(false);
    }
    let max_potential = record.i64("MaxPotentialLevel").unwrap_or(6).max(1);
    let target_rank = max_potential - 1;
    let outcome = crate::char_ops::boost_potential(
        state,
        Some(package),
        target_inst,
        item_id,
        target_rank,
    )?;
    Ok(outcome.changed)
}

/// 读取满潜能反查（供启动期日志/诊断）。
pub fn full_potential_count(package: Option<&Package>) -> usize {
    package
        .and_then(|package| package.keys(ITEM_TABLE, FULL_POTENTIAL_CONTAINER))
        .map(|keys| keys.len())
        .unwrap_or(0)
}
