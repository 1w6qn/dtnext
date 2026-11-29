//! /shop/* —— 商店列表与购买状态投影（切片 69）。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/shop/ 与客户端 2.7.71 CS 契约：
//! - 商品静态售卖表在内容包外置文件 `data/shop/*.json`（LowGoodList/HighGoodList/ClassicGoodList/
//!   ExtraGoodList/LMTGSGoodList/EPGSGoodList/RepGoodList/SkinGoodList/CashGoodList/GPGoodList/
//!   FurniGoodList/SocialGoodList），内容包 `shop_client_table` 只有展示/解锁/礼包元数据；
//! - 列表响应 = 静态表 + 存档已购（REP availCount 抬升、Social charPurchase/costSocialPoint 合并、
//!   Extra lastClick 回填）+ 统一补齐 CS 响应类字段（避免客户端 null 解引用）；
//! - 列表窗口和静态/专用生成器由 `shop-schedule.json` 选择；商品、分组、整店窗口分别处理，
//!   不把卡池/活动/周期刷新压成同一种商品起止时间；购买侧仍执行自己的时间与限购校验；
//! - 商品窗口不做过期顺移（例如 `now±N 天`），缺少新载荷时不伪造下一期商品。
//! - `getGoodPurchaseState` 的 store 由请求 goodIdMap 的桶名决定（未知桶忽略），result 扁平 {goodId:1|-1}；
//! - 切片 161（task-93）：GP 礼包商店的展示数据来自官方响应载荷 `data/shop/GPGoodList.json`
//!   （取证见 `tmp/s161/NOTES.md`），并用内容包 `shop_client_table.ShopGPDataDict` 做目录校验、
//!   按组/商品时间窗和等级过滤；`condtionTriggerGroup` 沿用客户端拼写，回归资格另按玩家权益校验。

use std::path::Path;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::blob_source::{BlobSource, DirSource};
use crate::gacha::GachaTables;
use crate::RuleError;

/// 默认静态售卖表目录（内容包外置数据）。
pub const SHOP_DIR: &str = "data/shop";
/// 皮肤表/容器（过滤 SkinGoodList 中不存在的 skinId）。
pub const SKIN_TABLE: &str = "skin_table";
pub const SKIN_CONTAINER: &str = "CharSkins";
/// GP 礼包目录（内容包 `shop_client_table`）：只提供 goodId/展示名/条件类型，无价格/items。
const SHOP_TABLE: &str = "shop_client_table";
const SHOP_GP_CONTAINER: &str = "ShopGPDataDict";
const SHOP_CLIENT_CLASS: &str = "clz_Torappu_ShopClientData";

const FILE_LOW: &str = "LowGoodList.json";
const FILE_HIGH: &str = "HighGoodList.json";
const FILE_CLASSIC: &str = "ClassicGoodList.json";
const FILE_EXTRA: &str = "ExtraGoodList.json";
const FILE_LMTGS: &str = "LMTGSGoodList.json";
const FILE_EPGS: &str = "EPGSGoodList.json";
const FILE_REP: &str = "RepGoodList.json";
const FILE_SKIN: &str = "SkinGoodList.json";
const FILE_CASH: &str = "CashGoodList.json";
const FILE_GP: &str = "GPGoodList.json";
const FILE_FURNI: &str = "FurniGoodList.json";
const FILE_SOCIAL: &str = "SocialGoodList.json";
const FILE_SCHEDULE: &str = "shop-schedule.json";

/// 列表侧的时间窗口投影。购买侧始终独立执行商品/商店窗口校验。
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ListWindowPolicy {
    PassThrough,
    ShopEnd,
    ActiveGoodList,
    ActiveGoodsAndGroups,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ShopGenerator {
    Snapshot,
    DailyCreditRows,
    LimitedPool,
    ScheduledPackages,
    VoucherSkins,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShopScheduleFile {
    version: u32,
    stores: std::collections::HashMap<String, ScheduleEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScheduleEntry {
    generator: ShopGenerator,
    list_window: ListWindowPolicy,
}

/// 商店列表种类（与契约 handler 一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShopListKind {
    Low,
    High,
    Classic,
    Extra,
    Lmtgs,
    Epgs,
    Rep,
    Skin,
    Cash,
    Gp,
    Furni,
    Social,
    VoucherSkin,
}

impl ShopListKind {
    /// wire 名（小写，不带 get/GoodList）→ 种类。
    pub fn from_wire(name: &str) -> Option<Self> {
        Some(match name {
            "low" => Self::Low,
            "high" => Self::High,
            "classic" => Self::Classic,
            "extra" => Self::Extra,
            "lmtgs" => Self::Lmtgs,
            "epgs" => Self::Epgs,
            "rep" => Self::Rep,
            "skin" => Self::Skin,
            "cash" => Self::Cash,
            "gp" => Self::Gp,
            "furni" => Self::Furni,
            "social" => Self::Social,
            "voucher-skin" => Self::VoucherSkin,
            _ => return None,
        })
    }

    /// 商店存档键（GP 特殊：嵌套分档，读取在下方处理）。
    pub(crate) fn store_key(self) -> &'static str {
        match self {
            Self::Low => "LS",
            Self::High => "HS",
            Self::Classic => "CLASSIC",
            Self::Extra => "ES",
            Self::Lmtgs => "LMTGS",
            Self::Epgs => "EPGS",
            Self::Rep => "REP",
            Self::Skin => "SKIN",
            Self::Cash => "CASH",
            Self::Gp => "GP",
            Self::Furni => "FURNI",
            Self::Social => "SOCIAL",
            Self::VoucherSkin => "SKIN",
        }
    }
}

/// 只读静态售卖表（data/shop/*.json，启动期一次性加载，各分片共享）。
#[derive(Debug, Clone, Default)]
pub struct ShopTables {
    low: Value,
    high: Value,
    classic: Value,
    extra: Value,
    lmtgs: Value,
    epgs: Value,
    rep: Value,
    skin: Value,
    cash: Value,
    gp: Value,
    furni: Value,
    social: Value,
    rows: crate::credit_shop::CreditRows,
    schedule: std::collections::HashMap<ShopListKind, ScheduleEntry>,
}

impl ShopTables {
    /// 从目录加载 12 份静态售卖表；文件缺失按空对象处理（列表退化为空），整文件非法才报错。
    ///
    /// 现金礼包表在加载期做 fail-closed 过滤：夹具里混有测试礼包（`CS_6`
    /// `diamondNum=doubleCount=99999`、「给你们的小礼物」），若可售会一次发放 99999 源石。
    pub fn from_dir(dir: &Path) -> Result<Self, RuleError> {
        Self::from_source(&DirSource::new(dir))
    }

    /// 从任意字节源加载 12 份静态售卖表（配置库/目录同一条解析路径）。
    ///
    /// 缺失文件按空对象处理（列表退化为空），整文件非法才报错；现金礼包表的 fail-closed
    /// 过滤与 `from_dir` 完全一致。
    pub fn from_source(src: &dyn BlobSource) -> Result<Self, RuleError> {
        let mut cash = load_source(src, FILE_CASH)?;
        sanitize_cash_goods(&mut cash);
        let schedule = load_schedule(src)?;
        Ok(Self {
            low: load_source(src, FILE_LOW)?,
            high: load_source(src, FILE_HIGH)?,
            classic: load_source(src, FILE_CLASSIC)?,
            extra: load_source(src, FILE_EXTRA)?,
            lmtgs: load_source(src, FILE_LMTGS)?,
            epgs: load_source(src, FILE_EPGS)?,
            rep: load_source(src, FILE_REP)?,
            skin: load_source(src, FILE_SKIN)?,
            cash,
            gp: load_source(src, FILE_GP)?,
            furni: load_source(src, FILE_FURNI)?,
            social: load_source(src, FILE_SOCIAL)?,
            rows: crate::credit_shop::CreditRows::from_source(src)?,
            schedule,
        })
    }

    /// 静态售卖表视图（写端点按 goodId 查商品用；未识别种类返回空对象）。
    pub(crate) fn table(&self, kind: ShopListKind) -> &Value {
        match kind {
            ShopListKind::Low => &self.low,
            ShopListKind::High => &self.high,
            ShopListKind::Classic => &self.classic,
            ShopListKind::Extra => &self.extra,
            ShopListKind::Lmtgs => &self.lmtgs,
            ShopListKind::Epgs => &self.epgs,
            ShopListKind::Rep => &self.rep,
            ShopListKind::Skin | ShopListKind::VoucherSkin => &self.skin,
            ShopListKind::Cash => &self.cash,
            ShopListKind::Gp => &self.gp,
            ShopListKind::Furni => &self.furni,
            ShopListKind::Social => &self.social,
        }
    }

    /// 复刻补货增加既有商品的总限购量，继续使用同一 goodId 的累计购买记录。
    pub(crate) fn rep_list_at(&self, now: i64) -> Value {
        let mut out = self.rep.clone();
        let Some(increases) = out
            .as_object_mut()
            .and_then(|table| table.remove("stockIncreases"))
        else {
            return out;
        };
        let Some(goods) = out.get_mut("goodList").and_then(Value::as_array_mut) else {
            return out;
        };
        for increase in increases.as_array().into_iter().flatten() {
            let Some(changes) = increase
                .get("goods")
                .and_then(Value::as_object)
                .filter(|_| {
                    increase
                        .get("startTime")
                        .and_then(Value::as_i64)
                        .is_some_and(|start| (1..=now).contains(&start))
                })
            else {
                continue;
            };
            for good in goods.iter_mut() {
                let count = good
                    .get("goodId")
                    .and_then(Value::as_str)
                    .and_then(|id| changes.get(id))
                    .and_then(Value::as_i64);
                let avail = good
                    .get("availCount")
                    .and_then(Value::as_i64)
                    .filter(|avail| *avail >= 0);
                if let Some((avail, count)) = avail.zip(count.filter(|count| *count > 0)) {
                    good["availCount"] = json!(avail.saturating_add(count));
                }
            }
        }
        out
    }

    /// 已加载的售卖表份数（诊断用）。
    pub fn loaded_lists(&self) -> usize {
        [
            &self.low,
            &self.high,
            &self.classic,
            &self.extra,
            &self.lmtgs,
            &self.epgs,
            &self.rep,
            &self.skin,
            &self.cash,
            &self.gp,
            &self.furni,
            &self.social,
        ]
        .iter()
        .filter(|value| value.as_object().is_some_and(|map| !map.is_empty()))
        .count()
    }

    /// 信用商店列表：候选池存在时按当天日期种子动态生成（每日轮换），
    /// 否则退回静态基座（data/shop/SocialGoodList.json）+ 存档合并。
    pub fn social_list(
        &self,
        package: Option<&Package>,
        state: &mut PlayerState,
        now: i64,
    ) -> Value {
        if self.rows.is_empty() {
            let mut out = self.social.clone();
            ensure_array(&mut out, "goodList");
            merge_social_state(&mut out, state);
            return out;
        }
        crate::credit_shop::social_good_list(state, package, &self.rows, now)
    }

    /// 列表响应体（不含 playerDataDelta，由调用方合并）。
    pub fn list_body(
        &self,
        kind: ShopListKind,
        package: Option<&Package>,
        state: &mut PlayerState,
        now: i64,
        gacha: Option<&GachaTables>,
    ) -> Value {
        let mut out = match kind {
            ShopListKind::Low => {
                // 切片 164：载荷直接来自官服真实响应（groups/shopEndTime/groupsInfo/type 均为
                // 服务端定义字段），不再用空值覆盖；LS 的「期次轮转」由 refresh_ls_shop 负责。
                let mut out = self.low.clone();
                ensure_array(&mut out, "groups");
                ensure_array(&mut out, "goodList");
                ensure_array(&mut out, "groupsInfo");
                ensure_array(&mut out, "newFlag");
                out
            }
            ShopListKind::High | ShopListKind::Classic => {
                let mut out = if kind == ShopListKind::High {
                    self.high.clone()
                } else {
                    self.classic.clone()
                };
                ensure_array(&mut out, "goodList");
                // Keep upcoming goods visible, but never send stale countdowns to the PC client.
                if let Some(goods) = out.get_mut("goodList").and_then(Value::as_array_mut) {
                    goods.retain(|good| !good_window_ended(good, now));
                }
                if !out
                    .as_object()
                    .is_some_and(|map| map.get("progressGoodList").is_some_and(Value::is_object))
                {
                    set_field(&mut out, "progressGoodList", json!({}));
                }
                ensure_array(&mut out, "newFlag");
                out
            }
            ShopListKind::Extra => {
                let mut out = self.extra.clone();
                ensure_array(&mut out, "goodList");
                // 切片 141（D3）：这里**不做**窗口顺移。Extra（采购凭证区）静态数据是旧批次
                // （goodId 前缀 ES_xShdShopnumber2_*，16/17 条 goodEndTime=-1=无期限，1 条有限
                // 窗口已过期）；顺移会把历史限时商品改写成「now+90 天」重新常驻在售。
                // 官方该区按「批次」追加/轮换（PRTS 采购凭证区信物刷新记录 01→05），批次数据
                // 内容包没有，本轮不做轮换；过期条目在这里过滤，购买侧按原始窗口拒绝。
                let last_click = state.get_i64(&["shop", "ES", "lastClick"]).unwrap_or(0);
                set_field(&mut out, "lastClick", json!(last_click));
                set_field(&mut out, "newFlag", json!([]));
                out
            }
            ShopListKind::Lmtgs => {
                // 限定商店生成策略由 shop-schedule.json 选择；商品仍取卡池与兑换期限配置。
                let mut out = if self.generator(kind) == ShopGenerator::LimitedPool {
                    crate::limited_shop::limit_list(&self.lmtgs, gacha, now)
                } else {
                    self.lmtgs.clone()
                };
                ensure_array(&mut out, "goodList");
                set_field(&mut out, "newFlag", json!([]));
                out
            }
            ShopListKind::Epgs => {
                // 官方 EPGS 载荷只有 goodList（无 newFlag），字段原样透传。
                let mut out = self.epgs.clone();
                ensure_array(&mut out, "goodList");
                out
            }
            ShopListKind::Rep => {
                let mut out = self.rep_list_at(now);
                ensure_array(&mut out, "goodList");
                raise_avail_to_bought(&mut out, state, "REP");
                out
            }
            ShopListKind::Skin => {
                let mut out = self.skin.clone();
                filter_skin_goods(&mut out, package);
                let voucher = crate::shop_buy::review_skin_voucher_detail(package, self, now);
                let mut blindboxes = Vec::new();
                if let Some(rows) = self.skin.get("gachaGoodList").and_then(Value::as_array) {
                    for row in rows.iter().filter(|row| crate::shop_buy::blindbox_open(package, row, now)) {
                        // 重复商品先不上架；展示和购买都按同一目录。
                        if rows.iter().filter(|other| other["goodId"] == row["goodId"]).count() != 1 {
                            continue;
                        }
                        let mut row = row.clone();
                        if let Some(fields) = row.as_object_mut() {
                            fields.remove("weights");
                            fields.insert("chooseSkinVoucherInfo".into(), voucher.clone().unwrap_or(Value::Null));
                        }
                        if voucher.is_some() {
                            blindboxes.push(row);
                        }
                    }
                }
                if let Some(fields) = out.as_object_mut() {
                    fields.remove("reviewVoucherPeriods");
                }
                set_field(&mut out, "gachaGoodList", Value::Array(blindboxes));
                out
            }
            ShopListKind::Cash => {
                let mut out = self.cash.clone();
                ensure_array(&mut out, "goodList");
                out
            }
            ShopListKind::Gp => {
                if self.generator(kind) == ShopGenerator::ScheduledPackages {
                    self.gp_list(package, state, now)
                } else {
                    self.gp.clone()
                }
            }
            ShopListKind::Furni => {
                let mut out = self.furni.clone();
                ensure_array(&mut out, "goods");
                ensure_array(&mut out, "groups");
                add_furni_image_lists(&mut out);
                out
            }
            ShopListKind::Social => {
                if self.generator(kind) == ShopGenerator::DailyCreditRows {
                    self.social_list(package, state, now)
                } else {
                    let mut out = self.social.clone();
                    ensure_array(&mut out, "goodList");
                    merge_social_state(&mut out, state);
                    out
                }
            }
            ShopListKind::VoucherSkin => {
                let mut out = self.skin.clone();
                if self.generator(kind) == ShopGenerator::VoucherSkins {
                    filter_voucher_skin_goods(&mut out, package);
                } else {
                    filter_skin_goods(&mut out, package);
                }
                json!({ "goodList": out.get("goodList").cloned().unwrap_or_else(|| json!([])) })
            }
        };
        self.apply_list_window(kind, &mut out, now);
        out
    }

    fn apply_list_window(&self, kind: ShopListKind, value: &mut Value, now: i64) {
        let policy = self
            .schedule
            .get(&kind)
            .map(|entry| entry.list_window)
            .unwrap_or_else(|| default_list_window(kind));
        match policy {
            ListWindowPolicy::PassThrough => {}
            ListWindowPolicy::ShopEnd => {
                if value
                    .get("shopEndTime")
                    .and_then(value_i64)
                    .is_some_and(|end| end > 0 && now > end)
                {
                    ensure_array(value, "goodList");
                    set_field(value, "goodList", json!([]));
                }
            }
            ListWindowPolicy::ActiveGoodList => retain_open_goods(value, now),
            ListWindowPolicy::ActiveGoodsAndGroups => {
                retain_open_array(value, "goods", now);
                retain_open_array(value, "groups", now);
            }
        }
    }

    fn generator(&self, kind: ShopListKind) -> ShopGenerator {
        self.schedule
            .get(&kind)
            .map(|entry| entry.generator)
            .unwrap_or_else(|| default_generator(kind))
    }

    /// GP 礼包商店列表（切片 161）：官方响应载荷 + 内容包目录校验 + 时间窗/等级过滤。
    ///
    /// 不下发：目录外 goodId（月卡 goodId 由内容包根字段 `ShopMonthlySubGoodId` 单独放行）、
    /// 已过期组/商品、未达 `playerLevel` 的等级包。周期组对象始终补齐（客户端
    /// `PeriodicityGroup` 不能为 null）；回归条件组只展示真实可售的配置。
    pub fn gp_list(&self, package: Option<&Package>, state: &mut PlayerState, now: i64) -> Value {
        let mut out = self.gp.clone();
        if !out.is_object() {
            out = json!({});
        }
        ensure_gp_group(&mut out, "weeklyGroup");
        ensure_gp_group(&mut out, "monthlyGroup");
        for (group_key, sub) in [("weeklyGroup", "weekly"), ("monthlyGroup", "monthly")] {
            let group_id = out
                .get(group_key)
                .and_then(|group| group.get("groupId"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let group_open = out
                .get(group_key)
                .is_some_and(|group| gp_window_open(group, now));
            let mut kept: Vec<(String, Value)> = Vec::new();
            if group_open {
                if let Some(packages) = out
                    .get(group_key)
                    .and_then(|group| group.get("packages"))
                    .and_then(Value::as_object)
                {
                    for (good_id, pack) in packages {
                        if !self.gp_pack_sellable(package, state, now, good_id, pack, sub) {
                            continue;
                        }
                        if let Some(pack_group) = pack.get("groupId").and_then(Value::as_str) {
                            if !group_id.is_empty() && pack_group != group_id {
                                continue;
                            }
                        }
                        kept.push((good_id.clone(), pack.clone()));
                    }
                }
            }
            let mut packages = Map::new();
            for (good_id, pack) in kept {
                packages.insert(good_id, pack);
            }
            if let Some(group) = out.get_mut(group_key).and_then(Value::as_object_mut) {
                group.insert("packages".to_string(), Value::Object(packages));
            }
        }
        for key in ["monthlySub", "levelGP", "oneTimeGP"] {
            let sub = match key {
                "monthlySub" => "monthlySub",
                "levelGP" => "level",
                _ => "oneTime",
            };
            let mut retained: Vec<Value> = Vec::new();
            if let Some(packages) = out.get(key).and_then(Value::as_array) {
                for pack in packages {
                    let good_id = pack
                        .get("goodId")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if self.gp_pack_sellable(package, state, now, good_id, pack, sub) {
                        retained.push(pack.clone());
                    }
                }
            }
            set_field(&mut out, key, Value::Array(retained));
        }
        set_field(&mut out, "chooseGroup", json!([]));
        let conditional = out["condtionTriggerGroup"].as_array().into_iter().flatten()
            .filter_map(|row| {
                let id = row["goodId"].as_str()?;
                if !self.gp_pack_sellable(package,state,now,id,row,"backflow") { return None; }
                let offer = crate::backflow::pack_offer(state,package?,now,id)?;
                let mut row = row.clone();
                row["endDateTime"] = json!(match offer {
                    crate::backflow::PackOffer::Once { end, .. } | crate::backflow::PackOffer::Progress { end } => end,
                });
                Some(row)
            }).collect::<Vec<_>>();
        set_field(&mut out, "condtionTriggerGroup", json!(conditional));
        set_field(&mut out, "conditionChooseGroup", json!([]));
        out
    }

    /// GP 礼包是否可下发/可购买（列表与购买共用，保证两侧口径一致）。
    ///
    /// `sub` 是存档分档键（weekly/monthly/monthlySub/level/oneTime/choose）：周期组还要过组窗口；
    /// 等级包按存档 `status.level`；月卡要求 goodId 等于内容包根字段（它不在 ShopGPDataDict）。
    pub fn gp_pack_sellable(
        &self,
        package: Option<&Package>,
        state: &mut PlayerState,
        now: i64,
        good_id: &str,
        pack: &Value,
        sub: &str,
    ) -> bool {
        if !gp_good_known(package, good_id) {
            return false;
        }
        if matches!(sub, "weekly" | "monthly") {
            let group_key = if sub == "weekly" {
                "weeklyGroup"
            } else {
                "monthlyGroup"
            };
            let Some(group) = self.gp.get(group_key) else {
                return false;
            };
            if !gp_window_open(group, now) {
                return false;
            }
        }
        if !gp_window_open(pack, now) {
            return false;
        }
        match sub {
            // 月卡按内容包商品 ID 展示；已付款订单才可从支付确认入口发货。
            // 只下发不售卖（见 tmp/s161/NOTES.md §3）。
            "monthlySub" => monthly_sub_good_id(package).is_some_and(|known| known == good_id),
            "backflow" => package.and_then(|pkg| crate::backflow::pack_offer(state,pkg,now,good_id))
                .is_some_and(|offer| match offer {
                    crate::backflow::PackOffer::Once { bought, .. } =>
                        value_i64(&pack["availCount"]).is_some_and(|max| max > bought),
                    crate::backflow::PackOffer::Progress { .. } => true,
                }),
            "level" => {
                let player_level = state.get_i64(&["status", "level"]).unwrap_or(0);
                let required = pack.get("playerLevel").and_then(value_i64).unwrap_or(0);
                required <= player_level
            }
            _ => true,
        }
    }

    /// `getGoodPurchaseState`：按请求 goodIdMap 的 7 个桶逐 goodId 判 1（可买）/-1（已购/限购）。
    pub fn purchase_state(&self, state: &mut PlayerState, good_id_map: Option<&Value>) -> Value {
        let mut result = Map::new();
        if let Some(map) = good_id_map.and_then(Value::as_object) {
            for (store, ids) in map {
                let Some(ids) = ids.as_array() else { continue };
                let purchased = purchased_ids(state, store);
                for id in ids {
                    let Some(id) = id.as_str() else { continue };
                    let state_code = if purchased.iter().any(|known| known == id) {
                        -1
                    } else {
                        1
                    };
                    result.insert(id.to_string(), json!(state_code));
                }
            }
        }
        json!({ "result": Value::Object(result) })
    }


}

/// 现金礼包是否可售（fail-closed 校验，加载期过滤 + 购买前复核共用）。
///
/// 官方档位（PRTS 采购中心「源石交易所」充值表，2026-11 实读）：
/// `￥6=1(+2)、￥30=6(+6)、￥98=20(+20)、￥198=40(+40)、￥328=66(+66)、￥648=130(+130)`；
/// 非首充为 `diamondNum + plusNum`（￥30=6+1=7、￥98=20+4=24……）。因此：
/// - `diamondNum` 是单档基础量，官方最大 130；夹具里的 `CS_6 diamondNum=99999`
///   （doubleCount 也是 99999、「给你们的小礼物」）是测试礼包，必须不可售；
/// - `doubleCount` 是**首充总量**（￥30 档 12 = 6+6，而不是 6+6+1），只允许 0（无首充翻倍）、
///   `2*diamondNum`，或 6 元档已知特例（官方 1+2=3、数据 CS_1 `diamondNum=1,doubleCount=3`）。
pub(crate) fn cash_good_sellable(good: &Value) -> bool {
    let diamonds = good.get("diamondNum").and_then(value_i64).unwrap_or(0);
    let plus = good.get("plusNum").and_then(value_i64).unwrap_or(0);
    let double = good.get("doubleCount").and_then(value_i64).unwrap_or(0);
    // 单档基础量与赠送量上限：官方最大 130/55，留一个数量级余量但仍拒绝 99999 这类测试值。
    const MAX_CASH_DIAMONDS: i64 = 1_000;
    const MAX_CASH_BONUS: i64 = 1_000;
    if diamonds <= 0 || diamonds > MAX_CASH_DIAMONDS {
        return false;
    }
    if plus < 0 || plus > MAX_CASH_BONUS {
        return false;
    }
    if double < 0 {
        return false;
    }
    if double > 0 {
        let doubled = diamonds.saturating_mul(2);
        if double != doubled && !(diamonds == 1 && double == 3) {
            return false;
        }
    }
    true
}

/// JSON 整数（整数或整值浮点）。
fn value_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|f| f.round() as i64))
}

/// 现金礼包表：剔除不可售的异常/测试条目（`goodList` 里逐项过滤，其余字段不动）。
fn sanitize_cash_goods(cash: &mut Value) {
    let Some(goods) = cash.get_mut("goodList").and_then(Value::as_array_mut) else {
        return;
    };
    goods.retain(cash_good_sellable);
}

fn load_source(src: &dyn BlobSource, name: &str) -> Result<Value, RuleError> {
    let Some(bytes) = src.blob(name) else {
        return Ok(json!({}));
    };
    match serde_json::from_slice(&bytes) {
        Ok(value @ Value::Object(_)) => Ok(value),
        Ok(_) => Err(RuleError::internal(format!(
            "商店静态表不是 JSON 对象：{name}"
        ))),
        Err(err) => Err(RuleError::internal(format!(
            "商店静态表解析失败 {name}：{err}"
        ))),
    }
}

fn load_schedule(
    src: &dyn BlobSource,
) -> Result<std::collections::HashMap<ShopListKind, ScheduleEntry>, RuleError> {
    let Some(bytes) = src.blob(FILE_SCHEDULE) else {
        return Ok(Default::default());
    };
    let schedule: ShopScheduleFile = serde_json::from_slice(&bytes).map_err(|err| {
        RuleError::internal(format!("解析商店窗口配置失败 {FILE_SCHEDULE}: {err}"))
    })?;
    if schedule.version != 1 {
        return Err(RuleError::internal(format!(
            "不支持的商店窗口配置版本: {}",
            schedule.version
        )));
    }
    let mut policies = std::collections::HashMap::new();
    for (name, entry) in schedule.stores {
        let kind = ShopListKind::from_wire(&name)
            .ok_or_else(|| RuleError::internal(format!("未知商店窗口配置: {name}")))?;
        if !generator_allowed(kind, entry.generator) {
            return Err(RuleError::internal(format!(
                "商店生成器与商店类型不匹配: {name}"
            )));
        }
        policies.insert(kind, entry);
    }
    Ok(policies)
}

fn generator_allowed(kind: ShopListKind, generator: ShopGenerator) -> bool {
    match kind {
        ShopListKind::Lmtgs => matches!(generator, ShopGenerator::LimitedPool),
        ShopListKind::Gp => matches!(generator, ShopGenerator::ScheduledPackages),
        ShopListKind::Social => matches!(generator, ShopGenerator::DailyCreditRows),
        ShopListKind::VoucherSkin => matches!(generator, ShopGenerator::VoucherSkins),
        _ => matches!(generator, ShopGenerator::Snapshot),
    }
}

fn default_generator(kind: ShopListKind) -> ShopGenerator {
    match kind {
        ShopListKind::Lmtgs => ShopGenerator::LimitedPool,
        ShopListKind::Gp => ShopGenerator::ScheduledPackages,
        ShopListKind::Social => ShopGenerator::DailyCreditRows,
        ShopListKind::VoucherSkin => ShopGenerator::VoucherSkins,
        _ => ShopGenerator::Snapshot,
    }
}

fn default_list_window(kind: ShopListKind) -> ListWindowPolicy {
    match kind {
        ShopListKind::Extra | ShopListKind::Skin | ShopListKind::VoucherSkin => {
            ListWindowPolicy::ActiveGoodList
        }
        ShopListKind::Furni => ListWindowPolicy::ActiveGoodsAndGroups,
        _ => ListWindowPolicy::PassThrough,
    }
}

fn ensure_array(value: &mut Value, key: &str) {
    if !value
        .as_object()
        .is_some_and(|map| map.get(key).is_some_and(Value::is_array))
    {
        set_field(value, key, json!([]));
    }
}

fn set_field(value: &mut Value, key: &str, field: Value) {
    if let Some(map) = value.as_object_mut() {
        map.insert(key.to_string(), field);
    }
}

/// 商品时间窗是否仍然开放：`goodStartTime/startTime` 未到或 `goodEndTime/endTime` 已过 → false。
///
/// `-1`/`0`/缺失表示该侧无期限（静态表用 `goodEndTime=-1` 表示无期限或未配置，不能当成
/// 1970 年过期）。切片 141（D3）删除参考实现 `_keepStaticGoodsOpen` 的窗口顺移：过期条目
/// 直接不下发，避免历史限时商品以 `now±N 天` 的假窗口永久常驻。列表与购买共用本判定。
pub(crate) fn good_window_open(good: &Value, now: i64) -> bool {
    let start = good
        .get("goodStartTime")
        .and_then(value_i64)
        .or_else(|| good.get("startTime").and_then(value_i64))
        .or_else(|| good.get("startDateTime").and_then(value_i64))
        .or_else(|| good.get("saleBegin").and_then(value_i64));
    if let Some(start) = start {
        if start > 0 && now < start {
            return false;
        }
    }
    !good_window_ended(good, now)
}

fn good_window_ended(good: &Value, now: i64) -> bool {
    good.get("goodEndTime")
        .and_then(value_i64)
        .or_else(|| good.get("endTime").and_then(value_i64))
        .or_else(|| good.get("endDateTime").and_then(value_i64))
        .or_else(|| good.get("saleEnd").and_then(value_i64))
        .or_else(|| good.get("end").and_then(value_i64))
        .is_some_and(|end| end > 0 && now > end)
}

/// 列表投影：过滤掉窗口未开始/已结束的商品（`goodList` 不存在的形状原样返回）。
fn retain_open_goods(value: &mut Value, now: i64) {
    retain_open_array(value, "goodList", now);
}

fn retain_open_array(value: &mut Value, field: &str, now: i64) {
    let Some(goods) = value.get_mut(field).and_then(Value::as_array_mut) else {
        return;
    };
    goods.retain(|good| good_window_open(good, now));
}

/// 补齐 GP 周期组对象（客户端 `PeriodicityGroup` 不能为 null；缺字段按无期限/空包处理）。
fn ensure_gp_group(value: &mut Value, key: &str) {
    let missing = !value
        .as_object()
        .is_some_and(|map| map.get(key).is_some_and(Value::is_object));
    if missing {
        set_field(
            value,
            key,
            json!({ "groupId": "", "startDateTime": -1, "endDateTime": -1, "packages": {} }),
        );
        return;
    }
    if let Some(group) = value.get_mut(key).and_then(Value::as_object_mut) {
        group
            .entry("groupId".to_string())
            .or_insert_with(|| json!(""));
        group
            .entry("startDateTime".to_string())
            .or_insert_with(|| json!(-1));
        group
            .entry("endDateTime".to_string())
            .or_insert_with(|| json!(-1));
        if !group.get("packages").is_some_and(Value::is_object) {
            group.insert("packages".to_string(), json!({}));
        }
    }
}

/// GP 对象时间窗：官方载荷用 `startDateTime/endDateTime`（-1/0 表示无期限）。
fn gp_window_open(value: &Value, now: i64) -> bool {
    if let Some(start) = value.get("startDateTime").and_then(value_i64) {
        if start > 0 && now < start {
            return false;
        }
    }
    if let Some(end) = value.get("endDateTime").and_then(value_i64) {
        if end > 0 && now > end {
            return false;
        }
    }
    true
}

/// GP 目录校验：goodId 必须在内容包 `ShopGPDataDict`；月卡 goodId 由根字段单独指定。
///
/// 内容包未加载时无法校验（纯静态降级/单测），保持旧行为放行。
fn gp_good_known(package: Option<&Package>, good_id: &str) -> bool {
    let Some(package) = package else {
        return true;
    };
    if good_id.is_empty() {
        return false;
    }
    if package
        .record(SHOP_TABLE, SHOP_GP_CONTAINER, good_id)
        .is_some()
    {
        return true;
    }
    monthly_sub_good_id(Some(package)).is_some_and(|known| known == good_id)
}

/// 内容包根字段 `ShopMonthlySubGoodId`（月卡 goodId 的唯一权威来源）。
pub fn monthly_sub_good_id(package: Option<&Package>) -> Option<String> {
    let package = package?;
    let root = package.root_record(SHOP_TABLE, SHOP_CLIENT_CLASS)?;
    let id = root.str("ShopMonthlySubGoodId")?;
    if id.is_empty() {
        return None;
    }
    Some(id.to_string())
}

/// GP 周期组轮转（切片 161）：官方 pdd 实证——周/月组 id 变化时改写
/// `shop.GP.<sub>` 为 `{curGroupId: 新组, info: []}`（清掉上一期限购账本）。
///
/// 幂等：同组重复调用不改状态；返回是否发生轮转（调用方据此写 WAL，崩溃重放按同一
/// 载荷/时戳重算）。组窗口未开放时不轮转（fail-closed，避免把有效期内的账本改成过期组）。
pub fn refresh_gp_shop(
    state: &mut PlayerState,
    tables: &ShopTables,
    now: i64,
) -> Result<bool, RuleError> {
    let mut changed = false;
    for (group_key, sub) in [("weeklyGroup", "weekly"), ("monthlyGroup", "monthly")] {
        let Some(group) = tables.gp.get(group_key) else {
            continue;
        };
        let Some(group_id) = group.get("groupId").and_then(Value::as_str) else {
            continue;
        };
        if group_id.is_empty() || !gp_window_open(group, now) {
            continue;
        }
        let current = state
            .get_str(&["shop", "GP", sub, "curGroupId"])
            .unwrap_or_default();
        if current == group_id {
            continue;
        }
        state.set_value(
            &["shop", "GP", sub],
            json!({ "curGroupId": group_id, "info": [] }),
        )?;
        changed = true;
    }
    Ok(changed)
}

pub(crate) fn active_unlocked_low_groups(state: &mut PlayerState, tables: &ShopTables, now: i64) -> Vec<String> {
    let low = &tables.low;
    let end = low.get("shopEndTime").and_then(value_i64).unwrap_or(-1);
    if end > 0 && now > end { return Vec::new() }
    let Some(group) = state.get_str(&["shop","LS","curGroupId"]) else { return Vec::new() };
    let Some(groups) = low.get("groups").and_then(Value::as_array) else { return Vec::new() };
    let Some(end) = groups.iter().position(|id| id.as_str() == Some(group.as_str())) else { return Vec::new() };
    groups.iter().take(end + 1).skip(1).filter_map(Value::as_str).map(str::to_owned).collect()
}

/// 资质凭证区（LS）期次轮转（切片 164）：官服 getLowGoodList 的 playerDataDelta 实证——
/// 服务端按当前期次改写 `shop.LS={curShopId,curGroupId,info:[],lggCostTotal:0}`。
///
/// 期次 id 从载荷 `groups[0]` 推导（`lggShdShopnumber91_Group_1` ⇒ shopId
/// `lggShdShopnumber91`）；shopEndTime 已过则不轮转（fail-closed，避免把存档改成过期期次）。
/// 幂等：期次/分组一致时不写状态；返回是否发生轮转（调用方据此写 WAL）。
pub fn refresh_ls_shop(
    state: &mut PlayerState,
    tables: &ShopTables,
    now: i64,
) -> Result<bool, RuleError> {
    let Some(low) = tables.low.as_object() else {
        return Ok(false);
    };
    let Some(group_id) = low
        .get("groups")
        .and_then(Value::as_array)
        .and_then(|groups| groups.first())
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    else {
        return Ok(false);
    };
    let Some((shop_id, _)) = group_id.split_once("_Group_") else {
        return Ok(false);
    };
    if shop_id.is_empty() {
        return Ok(false);
    }
    let end = low.get("shopEndTime").and_then(value_i64).unwrap_or(-1);
    if end > 0 && now > end {
        return Ok(false);
    }
    let cur_shop = state
        .get_str(&["shop", "LS", "curShopId"])
        .unwrap_or_default();
    let cur_group = state
        .get_str(&["shop", "LS", "curGroupId"])
        .unwrap_or_default();
    // curGroupId 是本期已解锁组；同一期升级分组不能清空消费与购买记录。
    if cur_shop == shop_id && !cur_group.is_empty() {
        return Ok(false);
    }
    state.set_value(&["shop", "LS", "curShopId"], json!(shop_id))?;
    state.set_value(&["shop", "LS", "curGroupId"], json!(group_id))?;
    state.set_value(&["shop", "LS", "info"], json!([]))?;
    state.set_value(&["shop", "LS", "lggCostTotal"], json!(0))?;
    Ok(true)
}

/// REP：`availCount` 抬到已购数量，避免客户端 `RemainCount = availCount - 已购` 为负。
fn raise_avail_to_bought(value: &mut Value, state: &mut PlayerState, store: &str) {
    let bought = purchased_ids(state, store);
    let Some(goods) = value.get_mut("goodList").and_then(Value::as_array_mut) else {
        return;
    };
    for good in goods {
        let Some(map) = good.as_object_mut() else {
            continue;
        };
        let Some(id) = map.get("goodId").and_then(Value::as_str) else {
            continue;
        };
        if !bought.iter().any(|known| known == id) {
            continue;
        }
        let count = bought_count(state, store, id);
        let static_avail = map.get("availCount").and_then(Value::as_i64).unwrap_or(0);
        if static_avail > 0 && count > static_avail {
            map.insert("availCount".to_string(), json!(count));
        }
    }
}

/// 皮肤商店：过滤皮肤表不存在的 skinId，并按过滤后顺序重排唯一 slotId。
fn filter_skin_goods(value: &mut Value, package: Option<&Package>) {
    let Some(goods) = value.get_mut("goodList").and_then(Value::as_array_mut) else {
        return;
    };
    let wanted: Vec<Value> = goods
        .iter()
        .filter(|good| {
            let Some(skin_id) = good.get("skinId").and_then(Value::as_str) else {
                return false;
            };
            skin_exists(package, skin_id)
        })
        .cloned()
        .collect();
    *goods = wanted
        .into_iter()
        .enumerate()
        .map(|(index, mut good)| {
            if let Some(map) = good.as_object_mut() {
                map.insert("slotId".to_string(), json!(index + 1));
            }
            good
        })
        .collect();
}

/// 凭证皮肤：静态表标 `isRedeem` 且皮肤存在的条目（当前数据无此类商品 → 空列表）。
fn filter_voucher_skin_goods(value: &mut Value, package: Option<&Package>) {
    let Some(goods) = value.get_mut("goodList").and_then(Value::as_array_mut) else {
        return;
    };
    goods.retain(|good| {
        let redeem = good
            .get("isRedeem")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let Some(skin_id) = good.get("skinId").and_then(Value::as_str) else {
            return false;
        };
        redeem && skin_exists(package, skin_id)
    });
}

pub(crate) fn skin_exists(package: Option<&Package>, skin_id: &str) -> bool {
    match package {
        Some(package) => package
            .record(SKIN_TABLE, SKIN_CONTAINER, skin_id)
            .is_some(),
        None => true,
    }
}

/// 家具商店：`Group.imageList` 补空数组（CS 类有该字段，静态数据无）。
fn add_furni_image_lists(value: &mut Value) {
    let Some(groups) = value.get_mut("groups").and_then(Value::as_array_mut) else {
        return;
    };
    for group in groups {
        if let Some(map) = group.as_object_mut() {
            map.entry("imageList".to_string())
                .or_insert_with(|| json!([]));
        }
    }
}

/// 社交商店：静态基座 + 存档 `charPurchase` / `costSocialPoint` 合并（玩家优先）。
fn merge_social_state(value: &mut Value, state: &mut PlayerState) {
    let Some(map) = value.as_object_mut() else {
        return;
    };
    if !map.get("charPurchase").is_some_and(Value::is_object) {
        map.insert("charPurchase".to_string(), json!({}));
    }
    if let Some(Value::Object(saved)) = state.get(&["shop", "SOCIAL", "charPurchase"]) {
        if let Some(Value::Object(base)) = map.get_mut("charPurchase") {
            for (char_id, count) in saved {
                base.insert(char_id, count);
            }
        }
    }
    if let Some(cost) = state.get_i64(&["shop", "SOCIAL", "costSocialPoint"]) {
        map.insert("costSocialPoint".to_string(), json!(cost));
    } else if !map.get("costSocialPoint").is_some_and(Value::is_i64) {
        map.insert("costSocialPoint".to_string(), json!(0));
    }
    if !map.get("creditGroup").is_some_and(Value::is_string) {
        map.insert("creditGroup".to_string(), json!("creditGroup1"));
    }
}

/// 存档某商店已购 goodId 列表（兼容 `{info:[{id,count}]}` 与 GP 嵌套 `{sub:{info:[...]}}`）。
fn purchased_ids(state: &mut PlayerState, store: &str) -> Vec<String> {
    let Some(node) = state.get(&["shop", store]) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let Some(map) = node.as_object() else {
        return out;
    };
    if let Some(info) = map.get("info").and_then(Value::as_array) {
        for item in info {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                out.push(id.to_string());
            }
        }
        return out;
    }
    for sub in map.values() {
        let Some(info) = sub.get("info").and_then(Value::as_array) else {
            continue;
        };
        for item in info {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                out.push(id.to_string());
            }
        }
    }
    out
}

/// 存档某商店某 goodId 的已购次数（GP 嵌套分档时取各档最大值）。
pub(crate) fn bought_count(state: &mut PlayerState, store: &str, good_id: &str) -> i64 {
    let Some(node) = state.get(&["shop", store]) else {
        return 0;
    };
    let Some(map) = node.as_object() else {
        return 0;
    };
    let mut best = 0;
    let mut entries: Vec<&Value> = Vec::new();
    if let Some(info) = map.get("info").and_then(Value::as_array) {
        for item in info {
            entries.push(item);
        }
    } else {
        for sub in map.values() {
            if let Some(info) = sub.get("info").and_then(Value::as_array) {
                for item in info {
                    entries.push(item);
                }
            }
        }
    }
    for item in entries {
        if item.get("id").and_then(Value::as_str) == Some(good_id) {
            let count = item.get("count").and_then(Value::as_i64).unwrap_or(0);
            best = best.max(count);
        }
    }
    best
}

// 合同：store_key 仅用于诊断/未来购买层，先保留占位避免 dead_code 噪音。
#[allow(dead_code)]
fn store_key_of(kind: ShopListKind) -> &'static str {
    kind.store_key()
}
