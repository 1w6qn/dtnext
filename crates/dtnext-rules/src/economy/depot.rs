//! /depot/* 凭证规则：官方关系/物品类型优先，辅助配置补充缺失的池。
//! 使用入口在副本上扣证、发货，全部成功才提交。
//! 随机池必须显式配置权重，不把自选白名单解释成等概率随机池。

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use dtnext_data::Package;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::reward::{GrantOutcome, GrantedItem, ITEM_TYPE_ENUM, RewardBundle};
use dtnext_rules_core::item::{is_consumable_type, item_type_name, status_field, Resource};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::char_grant::{grant_char, CharGetOutcome};
use crate::grant::grant_rewards_with_chars;
use crate::random::fnv1a_add;
use crate::RuleError;

mod char_voucher_rules;
mod material_vouchers;


/// 物品表/容器。
pub use dtnext_rules_core::tables::{ITEM_TABLE, ITEMS_CONTAINER};
/// 满潜能凭证反查表（charId -> ItemId）。
pub use dtnext_rules_core::tables::FULL_POTENTIAL_CONTAINER;
/// 满潜能凭证的道具类型名；仍必须按 FullPotentialCharacters 绑定干员。
pub const FULL_POTENTIAL_TYPE: &str = "VOUCHER_FULL_POTENTIAL";
pub(crate) const ARKODC_SUPPLY_PACK: &str = "randomMaterial_act53side";
pub(crate) const FIREWORK_BUCKET: &str = "randomMaterial_act38side";
const FIREARM_WORKSHOP_GIFTBOX: &str = "randomMaterial_act42side";
const TUNING_SUPPLY_PACK: &str = "randomMaterial_leith2";
const LONE_TRAIL_SUPPLY_PACK: &str = "randomMaterial_rhine2";
const SIESTA_SUPPLY_PACK: &str = "randomMaterial_siesta2";
const REBUILD_SUPPLY_PACK: &str = "randomMaterial_act46side";
const URSUS_COMPILATION: &str = "randomMaterial_act55side";
const AMIYA_GIFTBOX: &str = "randomMaterial_amiya";
const YEAR5_SUPPLY_PACK: &str = "randomMaterial_10";
const RHODES_SUPPLY_VIII: &str = "randomMaterial_11";
const RHODES_SUPPLY_IX: &str = "randomMaterial_12";
const RHODES_SUPPLY_X: &str = "randomMaterial_13";
const THANK_YOU_2026_SUPPLY: &str = "randomMaterial_7d5";

// PRTS r430419 确认候选材料及数量。官服权重未公开，私服缺省配置显式等权。
static ARKODC_SUPPLY_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/arkodc_supply_pack.json"))
        .expect("旅行小记补给包内置配置无效")
});

// 参考池列出候选材料和数量，缺省权重采用等权，可由运营配置覆盖。
static FIREWORK_BUCKET_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/firework_bucket.json"))
        .expect("狂欢烟花桶内置配置无效")
});

// PRTS r431456 列出 19 种候选材料。缺少官服权重，部署侧 materialGacha 可覆盖等权默认值。
static FIREARM_WORKSHOP_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/firearm_workshop_giftbox.json"))
        .expect("铳械工坊赠品盒内置配置无效")
});

// 查访补给候选见 PRTS r431157。官服权重未公开，私服缺省等权。
static TUNING_SUPPLY_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/act29side_supply_pack.json"))
        .expect("查访补给内置配置无效")
});

// 企鹅物流国服首开与复刻合并样本。部署侧 materialGacha 可覆盖该权重。
static LONE_TRAIL_SUPPLY_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/act25side_supply_pack.json"))
        .expect("技术调查补给内置配置无效")
});

// 权重取企鹅物流记录的 488 份国服开箱样本频数，官服配置未公开。
static SIESTA_SUPPLY_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/act27side_supply_pack.json"))
        .expect("峯联贸易物流补给内置配置无效")
});

// PRTS r430726 列出 19 种候选材料。缺省等权，部署侧 materialGacha 可覆盖。
static REBUILD_SUPPLY_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/act46side_rescue_pack.json"))
        .expect("应急救援包内置配置无效")
});

// 官服公告只确认随机养成素材，暂无国服开箱样本。默认采用当期常规 T3 精英材料单件等权。
static URSUS_COMPILATION_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/act55side_ursus_compilation.json"))
        .expect("乌萨斯汇编集内置配置无效")
});

// PRTS r430519 列出 19 种候选材料。官服权重未公开，默认等权。
static AMIYA_GIFTBOX_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/amiya_giftbox.json"))
        .expect("兔兔礼品盒内置配置无效")
});

// 候选与排序来自 2024 年官服详情抓包。VII 官服权重未公开。
// 按企鹅物流同系列历史样本拟合为 T3 25%、T2 75%，组内等权。
static YEAR5_SUPPLY_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/year5_supply_pack.json"))
        .expect("罗德岛物资补给VII 内置配置无效")
});

// PRTS r431358/r431359/r431360 列出候选。IX 采用企鹅物流国服 3838 次开箱的频数。
// VIII/X 暂无开箱样本，复用 IX 的档位比例（T2 2839、T3 999），档内等权。
static RHODES_SUPPLY_VIII_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/rhodes_supply_viii.json"))
        .expect("罗德岛物资补给VIII内置配置无效")
});
static RHODES_SUPPLY_IX_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/rhodes_supply_ix.json"))
        .expect("罗德岛物资补给IX内置配置无效")
});
static RHODES_SUPPLY_X_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/rhodes_supply_x.json"))
        .expect("罗德岛物资补给X内置配置无效")
});

// 捕获只证实详情候选及顺序，没有权重；无运营配置时仅可预览。
static THANK_YOU_2026_SUPPLY_POOL: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("depot/thank_you_2026_supply.json"))
        .expect("2026感谢庆典物资补给详情无效")
});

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
    // 旧 map 的宽容解析保持不变，确保 legacy 重放不受新配置校验影响。
    raw: Map<String, Value>,
}

impl VoucherTable {
    /// 解析 voucher.json；条目级容错（坏条目跳过），整文件非法才报错。
    pub fn from_json(bytes: &[u8]) -> Result<Self, RuleError> {
        let value: Value = dtnext_json::from_slice(bytes)
            .map_err(|err| RuleError::internal(format!("凭证表解析失败：{err}")))?;
        let Some(root) = value.as_object() else {
            return Err(RuleError::internal("凭证表不是 JSON 对象"));
        };
        let mut map = HashMap::new();
        for (item_id, entry) in root {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let voucher_type = obj
                .get("voucherType")
                .and_then(Value::as_str)
                .unwrap_or("CHAR_VOUCHER")
                .to_string();
            let pick_num = obj
                .get("pickNum")
                .and_then(Value::as_i64)
                .unwrap_or(1)
                .max(1);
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
                    let Some(item) = raw.as_object() else {
                        continue;
                    };
                    let Some(id) = item.get("id").and_then(Value::as_str) else {
                        continue;
                    };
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
        Ok(Self {
            map,
            raw: root.clone(),
        })
    }

    /// 商店发券不能把解析时缺省的 -1 当作明确的永久期限。
    pub(super) fn permanent_char_pick(&self, package: &Package, id: &str) -> bool {
        let Some(raw) = self.raw.get(id) else { return false };
        if raw["voucherType"] != "CHAR_VOUCHER"
            || raw["pickNum"] != 1
            || raw["validTimeInfo"]["startTs"] != -1
            || raw["validTimeInfo"]["endTs"] != -1
        {
            return false;
        }
        let Some(info) = voucher_info(Some(package), Some(self), id) else { return false };
        raw["itemList"].as_array().is_some_and(|rows| {
            rows.len() == info.items.len()
                && rows.iter().all(|row| row["type"] == "CHAR" && row["count"] == 1)
        }) && info.items.iter().all(|item| item.ty == "CHAR")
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

    /// [0, n) 均匀取值；n <= 1 时恒 0。
    pub fn below(&mut self, n: usize) -> usize {
        if n <= 1 {
            return 0;
        }
        (crate::random::next_u64(&mut self.state) % n as u64) as usize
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

/// 单次请求的资源上限，不推断游戏经济规则；库存检查发生在分配抽样数组之前。
const MAX_VOUCHER_BATCH: i64 = 10_000;

fn item_meta(package: &Package, id: &str) -> Option<(String, String)> {
    let row = package.record(ITEM_TABLE, ITEMS_CONTAINER, id)?;
    Some((
        item_type_name(package, id)?,
        row.str("Name").unwrap_or(id).to_string(),
    ))
}

fn real_type(package: &Package, id: &str) -> Option<String> {
    item_type_name(package, id).or_else(|| {
        package
            .record(
                CHARACTER_TABLE,
                CHARS_CONTAINER,
                id,
            )
            .map(|_| "CHAR".to_string())
    })
}

fn in_time(start: i64, end: i64, now: i64) -> bool {
    (start <= 0 || now >= start) && (end <= 0 || now < end)
}

/// 原生请求的实例 0 对应默认实例；只兼容发奖器确实存在的空键，不回退到 inventory。
fn stock_instance(
    state: &mut PlayerState,
    ty: &str,
    id: &str,
    inst: Option<&str>,
    now: i64,
    count: i64,
) -> Option<String> {
    if !(1..=MAX_VOUCHER_BATCH).contains(&count) {
        return None;
    }
    if is_consumable_type(ty) {
        let mut key = match inst.unwrap_or("") {
            "" => String::new(),
            raw if raw.bytes().all(|ch| ch.is_ascii_digit()) => {
                raw.parse::<i64>().ok()?.to_string()
            }
            _ => return None,
        };
        if key == "0" && !state.contains(&["consumable", id, "0"]) {
            key.clear();
        }
        let owned = state.get_i64(&["consumable", id, &key, "count"])?;
        let ts = state.get_i64(&["consumable", id, &key, "ts"]).unwrap_or(-1);
        if owned < count || (ts > 0 && ts <= now) {
            return None;
        }
        Some(key)
    } else {
        let owned = match status_field(ty) {
            Some(field) => state.get_i64(&["status", field]).unwrap_or(0),
            None => state.inventory_count(id),
        };
        (owned >= count).then(String::new)
    }
}

/// 官方 VoucherRelateList 是自选白名单；VoucherItemType 是来源券类型，不是奖励类型。
pub fn material_pool(package: Option<&Package>, voucher_id: &str) -> Vec<VoucherItem> {
    let Some(package) = package else {
        return Vec::new();
    };
    package
        .cached_projection(|| material_vouchers::MaterialVoucherPools::compile(package))
        .items(voucher_id)
        .to_vec()
}

/// 已有官方关系时使用官方白名单；本包 CharVoucherItems 仅有 Id/DisplayType，不含池。
/// 没有 MaterialVoucherItems/OptionalVoucherItems 字段，不能凭空读取或补造。
pub fn voucher_info(
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    id: &str,
) -> Option<VoucherInfo> {
    let package = package?;
    let ty = item_type_name(package, id)?;
    if !matches!(
        ty.as_str(),
        "VOUCHER_PICK" | "OPTIONAL_VOUCHER_PICK" | "MATERIAL_ISSUE_VOUCHER"
    ) {
        return None;
    }
    let pool = material_pool(Some(package), id);
    if !pool.is_empty() {
        return Some(VoucherInfo {
            voucher_type: "MATERIAL_VOUCHER".into(),
            pick_num: 1,
            bg_desc: None,
            extra: json!({}),
            items: pool,
            start_ts: -1,
            end_ts: -1,
        });
    }
    let table = table?;
    let raw = table.raw.get(id)?;
    raw.get("itemList")?.as_array()?;
    let mut info = table.get(id)?.clone();
    if raw.get("pickNum").and_then(Value::as_i64).unwrap_or(1) <= 0 || info.items.is_empty() {
        return None;
    }
    if ty == "VOUCHER_PICK" && package.record(ITEM_TABLE, "CharVoucherItems", id).is_none() {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    for item in &mut info.items {
        if item.count <= 0 || !seen.insert(item.id.clone()) {
            return None;
        }
        item.ty = real_type(package, &item.id)?;
    }
    Some(info)
}

pub fn detail_json(info: &VoucherInfo) -> Value {
    json!({
        "voucherType": info.voucher_type, "pickNum": info.pick_num,
        "voucherBgDec": info.bg_desc, "extraDataDic": info.extra,
        "itemList": info.items.iter().map(VoucherItem::to_json).collect::<Vec<_>>(),
        "validTimeInfo": { "startTs": info.start_ts, "endTs": info.end_ts },
        "voucherDescDetail": "",
    })
}

fn voucher_detail_object<'a>(info: &'a Value, id: &str) -> Option<&'a Map<String, Value>> {
    let info = info.as_object()?;
    if info.get("voucherId")?.as_str()? != id || info.get("pool")?.as_array()?.is_empty() {
        return None;
    }
    Some(info)
}

/// 预览允许退回已知内置详情；显式但无效的运营配置不能授权实际抽取。
fn random_info(
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    id: &str,
    char_pool: bool,
    preview: bool,
) -> Option<Value> {
    let package = package?;
    let family = if char_pool {
        "VOUCHER_CGACHA"
    } else {
        "VOUCHER_MGACHA"
    };
    if item_type_name(package, id).as_deref() != Some(family) {
        return None;
    }
    let field = if char_pool {
        "charGacha"
    } else {
        "materialGacha"
    };
    if let Some(configured) = table.and_then(|table| table.raw.get(id)).and_then(|row| row.get(field)) {
        if let Some(info) = voucher_detail_object(configured, id) {
            return Some(Value::Object(info.clone()));
        }
        if !preview {
            return None;
        }
    }
    let builtin = match (char_pool, id) {
        (false, ARKODC_SUPPLY_PACK) => Some(&*ARKODC_SUPPLY_POOL),
        (false, FIREWORK_BUCKET) => Some(&*FIREWORK_BUCKET_POOL),
        (false, FIREARM_WORKSHOP_GIFTBOX) => Some(&*FIREARM_WORKSHOP_POOL),
        (false, TUNING_SUPPLY_PACK) => Some(&*TUNING_SUPPLY_POOL),
        (false, LONE_TRAIL_SUPPLY_PACK) => Some(&*LONE_TRAIL_SUPPLY_POOL),
        (false, SIESTA_SUPPLY_PACK) => Some(&*SIESTA_SUPPLY_POOL),
        (false, REBUILD_SUPPLY_PACK) => Some(&*REBUILD_SUPPLY_POOL),
        (false, URSUS_COMPILATION) => Some(&*URSUS_COMPILATION_POOL),
        (false, AMIYA_GIFTBOX) => Some(&*AMIYA_GIFTBOX_POOL),
        (false, YEAR5_SUPPLY_PACK) => Some(&*YEAR5_SUPPLY_POOL),
        (false, RHODES_SUPPLY_VIII) => Some(&*RHODES_SUPPLY_VIII_POOL),
        (false, RHODES_SUPPLY_IX) => Some(&*RHODES_SUPPLY_IX_POOL),
        (false, RHODES_SUPPLY_X) => Some(&*RHODES_SUPPLY_X_POOL),
        (false, THANK_YOU_2026_SUPPLY) => Some(&*THANK_YOU_2026_SUPPLY_POOL),
        _ => None,
    }?;
    voucher_detail_object(builtin, id).map(|info| Value::Object(info.clone()))
}

pub fn char_info_json(
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    id: &str,
) -> Option<Value> {
    random_info(package, table, id, true, true)
}

pub fn material_info_json_with_table(
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    id: &str,
) -> Option<Value> {
    let mut info = random_info(package, table, id, false, true)?;
    if matches!(id, YEAR5_SUPPLY_PACK | RHODES_SUPPLY_VIII) {
        // 官服详情只列候选材料。抽样权重由服务端配置持有。
        for row in info.get_mut("pool")?.as_array_mut()? {
            if let Some(row) = row.as_object_mut() {
                row.remove("weight");
            }
        }
    }
    Some(info)
}

/// 读取内置随机池详情。没有内置配置的凭证返回 null。
pub fn material_info_json(package: Option<&Package>, id: &str) -> Value {
    material_info_json_with_table(package, None, id).unwrap_or(Value::Null)
}

fn expand_reward(
    package: &Package,
    item: &VoucherItem,
    depth: usize,
    out: &mut Vec<VoucherItem>,
) -> Result<(), RuleError> {
    if depth > 8 || item.count <= 0 || out.len() >= MAX_VOUCHER_BATCH as usize {
        return Err(RuleError::bad_request("凭证奖励配置过大或非法"));
    }
    let ty =
        real_type(package, &item.id).ok_or_else(|| RuleError::bad_request("凭证奖励不存在"))?;
    if ty != item.ty {
        return Err(RuleError::bad_request("凭证奖励类型不匹配"));
    }
    let (container, content_field) = match ty.as_str() {
        "UNI_COLLECTION" => ("UniCollectionInfo", "UniqueItem"),
        "ITEM_PACK" => ("ItemPackInfos", "Content"),
        _ => {
            out.push(item.clone());
            return Ok(());
        }
    };
    let pack = package
        .record(ITEM_TABLE, container, &item.id)
        .ok_or_else(|| RuleError::bad_request("凭证奖励包配置缺失"))?;
    if ty == "ITEM_PACK" && pack.str("PackId") != Some(item.id.as_str()) {
        return Err(RuleError::bad_request("凭证奖励包标识不匹配"));
    }
    let list = pack
        .list(content_field)
        .ok_or_else(|| RuleError::bad_request("凭证奖励包内容配置缺失"))?;
    if list.is_empty() || list.len() > MAX_VOUCHER_BATCH as usize {
        return Err(RuleError::bad_request("凭证奖励包内容为空或过大"));
    }
    for index in 0..list.len() {
        let row = list
            .table(index)
            .ok_or_else(|| RuleError::bad_request("收藏包内容非法"))?;
        let id = row
            .str("Id")
            .ok_or_else(|| RuleError::bad_request("收藏包物品不存在"))?;
        let count = row
            .i64("Count")
            .unwrap_or(1)
            .checked_mul(item.count)
            .filter(|count| *count > 0)
            .ok_or_else(|| RuleError::bad_request("收藏包数量溢出或非法"))?;
        let ty =
            real_type(package, id).ok_or_else(|| RuleError::bad_request("收藏包物品不存在"))?;
        let declared_type = row
            .i64("Type")
            .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value));
        if declared_type != Some(ty.as_str()) {
            return Err(RuleError::bad_request("凭证奖励包内容类型不匹配"));
        }
        expand_reward(
            package,
            &VoucherItem {
                id: id.to_string(),
                count,
                ty,
            },
            depth + 1,
            out,
        )?;
    }
    Ok(())
}

/// 按真实类型发货；CHAR 分段调用公共管道，避免公共管道的每条 8 份上限截断数量。
fn grant_voucher_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    picks: &[VoucherItem],
) -> Result<GrantOutcome, RuleError> {
    let mut rewards = Vec::new();
    let mut char_count = 0i64;
    // 先合并以检查总量溢出；BTreeMap 保证结果确定。
    let mut totals: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut expanded = Vec::new();
    for item in picks {
        expand_reward(package, item, 0, &mut expanded)?;
    }
    for item in &expanded {
        if item.count <= 0 {
            return Err(RuleError::bad_request("凭证奖励数量非法"));
        }
        let ty =
            real_type(package, &item.id).ok_or_else(|| RuleError::bad_request("凭证奖励不存在"))?;
        if ty != item.ty {
            return Err(RuleError::bad_request("凭证奖励类型不匹配"));
        }
        let total = totals.entry((item.id.clone(), ty)).or_default();
        *total = total
            .checked_add(item.count)
            .ok_or_else(|| RuleError::bad_request("凭证奖励数量溢出"))?;
    }
    for ((id, ty), count) in totals {
        let current = if let Some(field) = status_field(&ty) {
            Some(state.get_i64(&["status", field]).unwrap_or(0))
        } else if is_consumable_type(&ty) {
            Some(
                state
                    .get_i64(&["consumable", &id, "", "count"])
                    .unwrap_or(0),
            )
        } else if ty == "FURN" {
            Some(
                state
                    .get_i64(&["building", "furniture", &id, "count"])
                    .unwrap_or(0),
            )
        } else if !matches!(
            ty.as_str(),
            "CHAR"
                | "CHAR_SKIN"
                | "UNI_COLLECTION"
                | "PLAYER_AVATAR"
                | "HOME_BACKGROUND"
                | "AP_GAMEPLAY"
        ) {
            Some(state.inventory_count(&id))
        } else {
            None
        };
        if current.is_some_and(|current| current.checked_add(count).is_none()) {
            return Err(RuleError::bad_request("凭证奖励库存溢出"));
        }
        if ty == "CHAR" {
            char_count = char_count
                .checked_add(count)
                .ok_or_else(|| RuleError::bad_request("干员数量溢出"))?;
            if char_count > MAX_VOUCHER_BATCH {
                return Err(RuleError::bad_request("单次凭证请求过大"));
            }
            let mut remain = count;
            while remain > 0 {
                let batch = remain.min(8);
                rewards.push(RewardBundle::new(&id, batch, &ty));
                remain -= batch;
            }
        } else {
            rewards.push(RewardBundle::new(id, count, ty));
        }
    }
    let granted = grant_rewards_with_chars(state, package, now, &rewards)?;
    if granted.items.is_empty() {
        return Err(RuleError::internal("凭证没有发出有效奖励"));
    }
    Ok(granted)
}

pub fn voucher_gacha_with_items(
    state: &mut PlayerState,
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    now: i64,
    item_id: &str,
    inst_id: Option<&str>,
    char_id: &str,
) -> Result<Option<GrantOutcome>, RuleError> {
    let package = package.ok_or_else(|| RuleError::internal("内容包缺失，无法读取凭证配置"))?;
    let Some(info) = voucher_info(Some(package), table, item_id) else {
        return Ok(None);
    };
    let Some((ty, name)) = item_meta(package, item_id) else {
        return Ok(None);
    };
    if ty != "VOUCHER_PICK" || info.pick_num != 1 || !in_time(info.start_ts, info.end_ts, now) {
        return Ok(None);
    }
    let Some(pick) = info
        .items
        .iter()
        .find(|item| item.id == char_id && item.ty == "CHAR")
    else {
        return Ok(None);
    };
    let Some(inst) = stock_instance(state, &ty, item_id, inst_id, now, 1) else {
        return Ok(None);
    };
    let mut next = state.fork();
    Resource::of(&ty, item_id, Some(&inst)).debit(&mut next, Some((package, now)), &name, 1)?;
    let out = if char_voucher_rules::duplicate_grants_token_only(package, item_id)
        && pick.ty == "CHAR"
        && pick.count == 1
    {
        // 该券有来源明确的重复兑换规则；其它凭证沿用原有的发放方式。
        let reward = RewardBundle::new(&pick.id, 1, &pick.ty);
        crate::grant::grant_rewards_with_char_granter(
            &mut next,
            package,
            now,
            std::slice::from_ref(&reward),
            crate::char_grant::grant_verified_voucher_char,
        )?
    } else {
        grant_voucher_rewards(&mut next, package, now, std::slice::from_ref(pick))?
    };
    *state = next;
    Ok(Some(out))
}

pub fn voucher_gacha(
    state: &mut PlayerState,
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    now: i64,
    item_id: &str,
    inst_id: Option<&str>,
    char_id: &str,
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    Ok(
        voucher_gacha_with_items(state, package, table, now, item_id, inst_id, char_id)?
            .map(|out| out.items),
    )
}

struct WeightedPool {
    items: Vec<(VoucherItem, u64)>,
    total: u64,
}

/// 没有权重的真实抓包可展示详情，但不能据此推导随机概率。
fn weighted_pool(
    package: &Package,
    info: &Value,
    char_pool: bool,
    now: i64,
) -> Option<WeightedPool> {
    if info.get("pickNum")?.as_i64()? != 1
        || !in_time(
            info.get("startTime").and_then(Value::as_i64).unwrap_or(-1),
            info.get("endTime").and_then(Value::as_i64).unwrap_or(-1),
            now,
        )
    {
        return None;
    }
    if char_pool {
        if info.get("hasSecurity")?.as_bool()? {
            return None;
        }
        if !matches!(
            info.get("voucherType")?.as_str()?,
            "PickUpVoucherWith6" | "PickUpVoucherWith56" | "AdvancedVoucher"
        ) {
            return None;
        }
    }
    let list = info.get("pool")?.as_array()?;
    if list.len() > MAX_VOUCHER_BATCH as usize {
        return None;
    }
    let mut items = Vec::new();
    let mut total = 0u64;
    let mut seen = std::collections::HashSet::new();
    for row in list {
        let id = row
            .get(if char_pool { "charId" } else { "itemId" })?
            .as_str()?;
        if !seen.insert(id) {
            return None;
        }
        let count = if char_pool {
            1
        } else {
            row.get("itemNum")?.as_i64()?
        };
        let ty = real_type(package, id)?;
        if count <= 0 || (char_pool && ty != "CHAR") {
            return None;
        }
        if !char_pool && row.get("itemType")?.as_str()? != ty {
            return None;
        }
        let weight = row.get("weight")?.as_u64()?;
        if weight == 0 {
            return None;
        }
        total = total.checked_add(weight)?;
        if total > i64::MAX as u64 {
            return None;
        }
        items.push((
            VoucherItem {
                id: id.to_string(),
                count,
                ty,
            },
            total,
        ));
    }
    (!items.is_empty() && total > 0).then_some(WeightedPool { items, total })
}

fn pick_weighted(pool: &WeightedPool, rng: &mut VoucherRng) -> VoucherItem {
    let value = crate::random::next_u64(&mut rng.state) % pool.total;
    pool.items
        .iter()
        .find(|(_, end)| value < *end)
        .expect("validated weighted pool")
        .0
        .clone()
}

pub fn prepare_material_voucher_with_table(
    state: &mut PlayerState,
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    now: i64,
    id: &str,
    inst: Option<&str>,
    count: i64,
    rng: &mut VoucherRng,
) -> Result<Option<Vec<VoucherItem>>, RuleError> {
    let package = package.ok_or_else(|| RuleError::internal("内容包缺失，无法读取凭证配置"))?;
    if !(1..=MAX_VOUCHER_BATCH).contains(&count)
        || item_type_name(package, id).as_deref() != Some("VOUCHER_MGACHA")
    {
        return Ok(None);
    }
    if stock_instance(state, "VOUCHER_MGACHA", id, inst, now, count).is_none() {
        return Ok(None);
    }
    let Some(info) = random_info(Some(package), table, id, false, false) else {
        return Ok(None);
    };
    let Some(pool) = weighted_pool(package, &info, false, now) else {
        return Ok(None);
    };
    Ok(Some(
        (0..count).map(|_| pick_weighted(&pool, rng)).collect(),
    ))
}

pub fn prepare_material_voucher(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    id: &str,
    inst: Option<&str>,
    count: i64,
    rng: &mut VoucherRng,
) -> Result<Option<Vec<VoucherItem>>, RuleError> {
    prepare_material_voucher_with_table(state, package, None, now, id, inst, count, rng)
}

pub fn apply_material_voucher_with_table(
    state: &mut PlayerState,
    package: &Package,
    table: Option<&VoucherTable>,
    now: i64,
    id: &str,
    inst: Option<&str>,
    picks: &[VoucherItem],
) -> Result<Option<GrantOutcome>, RuleError> {
    if picks.is_empty() || picks.len() > MAX_VOUCHER_BATCH as usize {
        return Ok(None);
    }
    let Some((ty, _name)) = item_meta(package, id) else {
        return Ok(None);
    };
    if ty != "VOUCHER_MGACHA" {
        return Ok(None);
    }
    let Some(info) = random_info(Some(package), table, id, false, false) else {
        return Ok(None);
    };
    let Some(pool) = weighted_pool(package, &info, false, now) else {
        return Ok(None);
    };
    if picks
        .iter()
        .any(|pick| !pool.items.iter().any(|(allowed, _)| pick == allowed))
    {
        return Ok(None);
    }
    replay_material_voucher(state, package, now, id, inst, picks)
}

/// 只用于已经持久化的 v2 WAL 计划：实际结果不再受运营改池影响。
/// 仍检查券型、库存、实例时效、奖励真实类型及资源上限，客户端不能提供此计划。
pub fn replay_material_voucher(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    inst: Option<&str>,
    picks: &[VoucherItem],
) -> Result<Option<GrantOutcome>, RuleError> {
    if picks.is_empty() || picks.len() > MAX_VOUCHER_BATCH as usize {
        return Ok(None);
    }
    let Some((ty, name)) = item_meta(package, id) else {
        return Ok(None);
    };
    if ty != "VOUCHER_MGACHA" {
        return Ok(None);
    }
    let count = picks.len() as i64;
    let Some(inst) = stock_instance(state, &ty, id, inst, now, count) else {
        return Ok(None);
    };
    let mut next = state.fork();
    Resource::of(&ty, id, Some(&inst)).debit(&mut next, Some((package, now)), &name, count)?;
    let out = grant_voucher_rewards(&mut next, package, now, picks)?;
    *state = next;
    Ok(Some(out))
}

pub fn apply_material_voucher_with_items(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    inst: Option<&str>,
    picks: &[VoucherItem],
) -> Result<Option<GrantOutcome>, RuleError> {
    apply_material_voucher_with_table(state, package, None, now, id, inst, picks)
}

pub fn apply_material_voucher(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    inst: Option<&str>,
    picks: &[VoucherItem],
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    Ok(
        apply_material_voucher_with_items(state, package, now, id, inst, picks)?
            .map(|out| out.items),
    )
}

pub fn plan_char_voucher(
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    id: &str,
    rng: &mut VoucherRng,
) -> Result<Option<VoucherItem>, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法读取凭证配置"));
    };
    let Some(info) = random_info(Some(package), table, id, true, false) else {
        return Ok(None);
    };
    // 此入口没有业务时间，真实时效在 apply 强校验；这里只校验配置/权重。
    let Some(pool) = weighted_pool(
        package,
        &info,
        true,
        info.get("startTime")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0),
    ) else {
        return Ok(None);
    };
    Ok(Some(pick_weighted(&pool, rng)))
}

pub fn apply_char_voucher_with_table(
    state: &mut PlayerState,
    package: &Package,
    table: Option<&VoucherTable>,
    now: i64,
    id: &str,
    inst: Option<&str>,
    picked: &VoucherItem,
) -> Result<Option<CharGetOutcome>, RuleError> {
    if picked.ty != "CHAR" || picked.count != 1 {
        return Ok(None);
    }
    let Some((ty, _name)) = item_meta(package, id) else {
        return Ok(None);
    };
    if ty != "VOUCHER_CGACHA" {
        return Ok(None);
    }
    let Some(info) = random_info(Some(package), table, id, true, false) else {
        return Ok(None);
    };
    let Some(pool) = weighted_pool(package, &info, true, now) else {
        return Ok(None);
    };
    if !pool.items.iter().any(|(allowed, _)| allowed == picked) {
        return Ok(None);
    }
    replay_char_voucher(state, package, now, id, inst, picked)
}

/// 只用于 v2 WAL 中已保存的干员抽取结果，跳过可变运营池配置。
pub fn replay_char_voucher(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    inst: Option<&str>,
    picked: &VoucherItem,
) -> Result<Option<CharGetOutcome>, RuleError> {
    if picked.ty != "CHAR"
        || picked.count != 1
        || real_type(package, &picked.id).as_deref() != Some("CHAR")
    {
        return Ok(None);
    }
    let Some((ty, name)) = item_meta(package, id) else {
        return Ok(None);
    };
    if ty != "VOUCHER_CGACHA" {
        return Ok(None);
    }
    let Some(inst) = stock_instance(state, &ty, id, inst, now, 1) else {
        return Ok(None);
    };
    let mut next = state.fork();
    Resource::of(&ty, id, Some(&inst)).debit(&mut next, Some((package, now)), &name, 1)?;
    let out = grant_char(&mut next, package, now, &picked.id, "NORMAL")?;
    *state = next;
    Ok(Some(out))
}

pub fn apply_char_voucher(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    inst: Option<&str>,
    picked: &VoucherItem,
) -> Result<Option<CharGetOutcome>, RuleError> {
    apply_char_voucher_with_table(state, package, None, now, id, inst, picked)
}

fn parse_choices(choices: &Value) -> Option<BTreeMap<String, i64>> {
    let list = choices.as_array()?;
    if list.is_empty() || list.len() > MAX_VOUCHER_BATCH as usize {
        return None;
    }
    let mut out = BTreeMap::new();
    for raw in list {
        let id = raw.get("id")?.as_str()?;
        let count = raw.get("count")?.as_i64()?;
        if id.is_empty() || count <= 0 {
            return None;
        }
        let total: &mut i64 = out.entry(id.to_string()).or_default();
        *total = total.checked_add(count)?;
    }
    Some(out)
}

/// choices.count 是实发量；按每次产出的池条目 count 折算选择次数，重复 id 聚合校验。
pub fn use_option_voucher_with_items(
    state: &mut PlayerState,
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    now: i64,
    id: &str,
    inst: Option<&str>,
    voucher_count: Option<i64>,
    choices: &Value,
) -> Result<Option<GrantOutcome>, RuleError> {
    let package = package.ok_or_else(|| RuleError::internal("内容包缺失，无法读取凭证配置"))?;
    let consume = voucher_count.unwrap_or(1);
    if !(1..=MAX_VOUCHER_BATCH).contains(&consume) {
        return Ok(None);
    }
    let Some(choices) = parse_choices(choices) else {
        return Ok(None);
    };
    let Some(info) = voucher_info(Some(package), table, id) else {
        return Ok(None);
    };
    if !in_time(info.start_ts, info.end_ts, now) {
        return Ok(None);
    }
    let Some((ty, name)) = item_meta(package, id) else {
        return Ok(None);
    };
    if !matches!(
        ty.as_str(),
        "OPTIONAL_VOUCHER_PICK" | "MATERIAL_ISSUE_VOUCHER"
    ) {
        return Ok(None);
    }
    let Some(required) = info
        .pick_num
        .checked_mul(consume)
        .filter(|value| *value <= MAX_VOUCHER_BATCH)
    else {
        return Ok(None);
    };
    let mut actual = 0i64;
    let mut rewards = Vec::new();
    for (choice, count) in choices {
        let Some(pool) = info.items.iter().find(|item| item.id == choice) else {
            return Ok(None);
        };
        if pool.count <= 0 || count % pool.count != 0 {
            return Ok(None);
        }
        let picks = count / pool.count;
        let Some(total) = actual.checked_add(picks) else {
            return Ok(None);
        };
        actual = total;
        // 客户端以当前选择次数直接比较 limitPick；不臆造随 voucherCount 倍增。
        if let Some(limit) = info
            .extra
            .get(&choice)
            .and_then(|entry| entry.get("limitPick"))
            .and_then(Value::as_i64)
            .filter(|limit| *limit >= 0)
        {
            if picks > limit {
                return Ok(None);
            }
        }
        rewards.push(VoucherItem {
            id: choice,
            count,
            ty: pool.ty.clone(),
        });
    }
    if actual != required {
        return Ok(None);
    }
    let Some(inst) = stock_instance(state, &ty, id, inst, now, consume) else {
        return Ok(None);
    };
    let mut next = state.fork();
    Resource::of(&ty, id, Some(&inst)).debit(&mut next, Some((package, now)), &name, consume)?;
    let out = grant_voucher_rewards(&mut next, package, now, &rewards)?;
    *state = next;
    Ok(Some(out))
}

pub fn use_option_voucher(
    state: &mut PlayerState,
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    now: i64,
    id: &str,
    inst: Option<&str>,
    voucher_count: Option<i64>,
    choices: &Value,
) -> Result<Option<Vec<(String, i64)>>, RuleError> {
    Ok(
        use_option_voucher_with_items(
            state,
            package,
            table,
            now,
            id,
            inst,
            voucher_count,
            choices,
        )?
        .map(|out| {
            out.items
                .into_iter()
                .map(|item| (item.id, item.count))
                .collect()
        }),
    )
}

pub fn full_potential_target(
    state: &mut PlayerState,
    package: Option<&Package>,
    item_id: &str,
    char_inst_id: Option<i64>,
) -> Option<i64> {
    let package = package?;
    if item_type_name(package, item_id).as_deref() != Some(FULL_POTENTIAL_TYPE) {
        return None;
    }
    if let Some(inst) = char_inst_id {
        let key = inst.to_string();
        let char_id = state
            .get(&["troop", "chars", &key])?
            .get("charId")?
            .as_str()?
            .to_string();
        return package
            .record(ITEM_TABLE, FULL_POTENTIAL_CONTAINER, &char_id)
            .is_some_and(|row| row.str("ItemId") == Some(item_id))
            .then_some(inst);
    }
    let mut keys = state.object_keys(&["troop", "chars"])?;
    keys.sort();
    for key in keys {
        let Ok(inst) = key.parse::<i64>() else {
            continue;
        };
        let Some(char_id) = state.get(&["troop", "chars", &key]).and_then(|row| {
            row.get("charId")
                .and_then(Value::as_str)
                .map(str::to_string)
        }) else {
            continue;
        };
        if package
            .record(ITEM_TABLE, FULL_POTENTIAL_CONTAINER, &char_id)
            .is_some_and(|row| row.str("ItemId") == Some(item_id))
        {
            return Some(inst);
        }
    }
    None
}

pub fn use_full_potential(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    item_id: &str,
    char_inst_id: Option<i64>,
) -> Result<bool, RuleError> {
    let package = package.ok_or_else(|| RuleError::internal("内容包缺失，无法读取凭证配置"))?;
    let Some(inst) = full_potential_target(state, Some(package), item_id, char_inst_id) else {
        return Ok(false);
    };
    let key = inst.to_string();
    let Some(char_id) = state.get(&["troop", "chars", &key]).and_then(|row| {
        row.get("charId")
            .and_then(Value::as_str)
            .map(str::to_string)
    }) else {
        return Ok(false);
    };
    let Some(record) = package.record(
        CHARACTER_TABLE,
        CHARS_CONTAINER,
        &char_id,
    ) else {
        return Ok(false);
    };
    let max = crate::char_ops::max_potential_rank(&record);
    let out = crate::char_ops::boost_potential(state, Some(package), now, inst, item_id, max)?;
    Ok(out.changed)
}

pub fn full_potential_count(package: Option<&Package>) -> usize {
    package
        .and_then(|package| package.keys(ITEM_TABLE, FULL_POTENTIAL_CONTAINER))
        .map(|keys| keys.len())
        .unwrap_or(0)
}
