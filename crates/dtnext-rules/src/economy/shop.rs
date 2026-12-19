//! 商店列表与购买状态投影（客户端 2.7.71）。
//! shop 配置分区提供售价与商品，shop_client_table 补充展示和解锁条件。
//! shop-schedule.json 选择生成器及窗口，不顺延过期商品。GP 沿用客户端拼写 condtionTriggerGroup。

use std::collections::HashMap;

pub use dtnext_data::shop_schedule::ShopListKind;
use dtnext_rules_core::backflow::{pack_offer, PackOffer};
use dtnext_data::shop_schedule::{ListWindowPolicy, ShopGenerator, ShopSchedule};
use dtnext_data::Package;
use dtnext_rules_core::tables::{SHOP_CLIENT_CLASS, SHOP_CLIENT_TABLE as SHOP_TABLE};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::gacha::GachaTables;
use crate::{ConfigBlobs, RuleError};

mod low_local;

/// 皮肤表/容器（过滤 SkinGoodList 中不存在的 skinId）。
pub use dtnext_rules_core::character::{SKIN_TABLE, SKINS_CONTAINER as SKIN_CONTAINER};
/// GP 礼包目录（内容包 `shop_client_table`）：只提供 goodId/展示名/条件类型，无价格/items。
const SHOP_GP_CONTAINER: &str = "ShopGPDataDict";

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

pub(crate) fn store_key(kind: ShopListKind) -> &'static str {
    match kind {
        ShopListKind::Low => "LS",
        ShopListKind::High => "HS",
        ShopListKind::Classic => "CLASSIC",
        ShopListKind::Extra => "ES",
        ShopListKind::Lmtgs => "LMTGS",
        ShopListKind::Epgs => "EPGS",
        ShopListKind::Rep => "REP",
        ShopListKind::Skin | ShopListKind::VoucherSkin => "SKIN",
        ShopListKind::Cash => "CASH",
        ShopListKind::Gp => "GP",
        ShopListKind::Furni => "FURNI",
        ShopListKind::Social => "SOCIAL",
    }
}

/// 启动时加载、各分片共享的只读售卖表。
#[derive(Debug, Clone, Default)]
pub struct ShopTables {
    low: Value,
    low_local: Value,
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
    schedule: Option<ShopSchedule>,
}

impl ShopTables {
    /// 缺失的货单按空表处理，非法数据报错。加载时剔除异常现金礼包。
    pub fn from_source(src: &ConfigBlobs) -> Result<Self, RuleError> {
        let mut cash = load_source(src, FILE_CASH)?;
        sanitize_cash_goods(&mut cash);
        let schedule = load_schedule(src)?;
        let mut gp = load_source(src, FILE_GP)?;
        supplement_local_level_gp(src, &mut gp)?;
        let low = load_source(src, FILE_LOW)?;
        let low_local = if src.contains_key(low_local::FILE) {
            load_source(src, low_local::FILE)?
        } else if low["shopEndTime"].as_i64().is_some_and(|end| end > 0)
            && low["groups"].as_array().is_some_and(|groups| !groups.is_empty())
            && low["goodList"].as_array().is_some_and(|goods| !goods.is_empty())
        {
            low_local::bundled()?
        } else {
            Value::Null
        };
        Ok(Self {
            low,
            low_local,
            high: load_source(src, FILE_HIGH)?,
            classic: load_source(src, FILE_CLASSIC)?,
            extra: load_source(src, FILE_EXTRA)?,
            lmtgs: load_source(src, FILE_LMTGS)?,
            epgs: load_source(src, FILE_EPGS)?,
            rep: load_source(src, FILE_REP)?,
            skin: load_source(src, FILE_SKIN)?,
            cash,
            gp,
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

    /// 合同和累计消费始终按当前玩家投影；缺少候选池时仅从快照补普通货品。
    pub fn social_list(
        &self,
        package: Option<&Package>,
        state: &mut PlayerState,
        now: i64,
    ) -> Value {
        let mut out = crate::credit_shop::social_good_list(state, package, &self.rows, now);
        if !self.rows.is_empty() {
            return out;
        }
        let Some(goods) = out.get_mut("goodList").and_then(Value::as_array_mut) else {
            return out;
        };
        let Some(snapshot_goods) = self.social.get("goodList").and_then(Value::as_array) else {
            return out;
        };
        // 玩家快照里的合同和账号进度不构成目录。合同占第一栏，
        // 其余栏仍使用原普通商品 ID、价格和物品；缺项不造货。
        let remaining_slots = crate::credit_shop::shelf_slots(package).saturating_sub(goods.len());
        goods.extend(
            snapshot_goods
                .iter()
                .filter(|good| {
                    good.get("item")
                        .and_then(|item| item.get("type"))
                        .and_then(Value::as_str)
                        .is_some_and(|kind| kind != crate::credit_shop::CHAR_TYPE)
                })
                .take(remaining_slots)
                .cloned(),
        );
        for (index, good) in goods.iter_mut().enumerate() {
            set_field(good, "slotId", json!(index + 1));
        }
        out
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
                // LS 的分组与截止时间来自官服载荷，期次由 refresh_ls_shop 切换。
                let mut out = self.low_at(now).into_owned();
                ensure_array(&mut out, "groups");
                ensure_array(&mut out, "goodList");
                ensure_array(&mut out, "groupsInfo");
                ensure_array(&mut out, "newFlag");
                out
            }
            ShopListKind::High | ShopListKind::Classic => {
                // Keep upcoming goods, but don't clone expired rows simply to discard them.
                let mut out = copy_good_list(self.table(kind), |rows| {
                    rows.iter()
                        .filter(|row| !good_window_ended(row, now))
                        .filter(|row| voucher_skin_offer_visible(row, package, state))
                        .cloned()
                        .collect()
                });
                ensure_array(&mut out, "goodList");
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
                // PRTS 采购凭证区按批次追加信物，缺少下一批货单时不能顺延旧商品。
                let last_click = state.get_i64(&["shop", "ES", "lastClick"]).unwrap_or(0);
                set_field(&mut out, "lastClick", json!(last_click));
                set_field(&mut out, "newFlag", json!([]));
                out
            }
            ShopListKind::Lmtgs => crate::limited_shop::list_body(self, gacha, now),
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
                let mut out = copy_good_list(&self.skin, |rows| skin_goods(rows, package, false));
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
            ShopListKind::Social => self.social_list(package, state, now),
            ShopListKind::VoucherSkin => {
                // This response only carries goodList; do not clone the rest of the skin catalogue.
                let goods = match self.skin.get("goodList") {
                    Some(Value::Array(rows)) => Value::Array(skin_goods(
                        rows, package, self.generator(kind) == ShopGenerator::VoucherSkins,
                    )),
                    Some(other) => other.clone(),
                    None => Value::Array(Vec::new()),
                };
                Value::Object(Map::from_iter([("goodList".to_owned(), goods)]))
            }
        };
        self.apply_list_window(kind, &mut out, state, now);
        out
    }

    pub(crate) fn low_at(&self, now: i64) -> std::borrow::Cow<'_, Value> {
        if !shop_window_ended(&self.low, now) && self.low["groups"].as_array().is_some_and(|groups| !groups.is_empty()) {
            return std::borrow::Cow::Borrowed(&self.low);
        }
        low_local::catalog(&self.low_local, now)
            .map_or(std::borrow::Cow::Borrowed(&self.low), std::borrow::Cow::Owned)
    }

    pub(crate) fn low_shop_ended(&self, now: i64) -> bool {
        shop_window_ended(self.low_at(now).as_ref(), now)
    }

    fn apply_list_window(
        &self,
        kind: ShopListKind,
        value: &mut Value,
        state: &mut PlayerState,
        now: i64,
    ) {
        let policy = self
            .schedule
            .as_ref()
            .and_then(|schedule| schedule.get(kind))
            .map(|entry| entry.list_window)
            .unwrap_or_else(|| default_list_window(kind));
        match policy {
            ListWindowPolicy::PassThrough => {}
            ListWindowPolicy::ShopEnd => {
                if shop_window_ended(value, now) {
                    let Some(goods) = value.get_mut("goodList").and_then(Value::as_array_mut) else {
                        return;
                    };
                    // The client builds its group views from these rows and subtracts its purchase counts.
                    for good in goods {
                        if let Some(id) = good.get("goodId").and_then(Value::as_str) {
                            let count = bought_count(state, store_key(kind), id);
                            good["availCount"] = json!(count);
                        }
                    }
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
            .as_ref()
            .and_then(|schedule| schedule.get(kind))
            .map(|entry| entry.generator)
            .unwrap_or_else(|| kind.generator())
    }

    /// 客户端要求 PeriodicityGroup 非空，回归条件组仅展示可售配置。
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
            if let Some(group) = out.get_mut(group_key).and_then(Value::as_object_mut) {
                let Some(packages) = group.get_mut("packages").and_then(Value::as_object_mut) else {
                    group.insert("packages".to_owned(), Value::Object(Map::new()));
                    continue;
                };
                if group_open {
                    packages.retain(|good_id, pack| {
                        self.gp_pack_sellable(package, state, now, good_id, pack, sub)
                            && pack.get("groupId").and_then(Value::as_str)
                                .is_none_or(|id| group_id.is_empty() || id == group_id)
                    });
                } else {
                    packages.clear();
                }
            }
        }
        for key in ["monthlySub", "levelGP", "oneTimeGP"] {
            let sub = match key {
                "monthlySub" => "monthlySub",
                "levelGP" => "level",
                _ => "oneTime",
            };
            if let Some(packages) = out.get_mut(key).and_then(Value::as_array_mut) {
                packages.retain(|pack| {
                    let id = pack.get("goodId").and_then(Value::as_str).unwrap_or_default();
                    self.gp_pack_sellable(package, state, now, id, pack, sub)
                });
                if sub == "oneTime" {
                    if let Some(package) = package {
                        for pack in packages.iter_mut() {
                            describe_local_free_gift_expiry(package, pack);
                        }
                    }
                }
            } else {
                set_field(&mut out, key, Value::Array(Vec::new()));
            }
        }
        set_field(&mut out, "chooseGroup", json!([]));
        let conditional = out["condtionTriggerGroup"].as_array().into_iter().flatten()
            .filter_map(|row| {
                let id = row["goodId"].as_str()?;
                if !self.gp_pack_sellable(package,state,now,id,row,"backflow") { return None; }
                let offer = pack_offer(state,package?,now,id)?;
                let mut row = row.clone();
                row["endDateTime"] = json!(match offer {
                    PackOffer::Once { end, .. } | PackOffer::Progress { end } => end,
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
            "monthlySub" => monthly_sub_good_id(package).is_some_and(|known| known == good_id),
            "backflow" => package.and_then(|pkg| pack_offer(state,pkg,now,good_id))
                .is_some_and(|offer| match offer {
                    PackOffer::Once { bought, .. } =>
                        value_i64(&pack["availCount"]).is_some_and(|max| max > bought),
                    PackOffer::Progress { .. } => true,
                }),
            "level" => {
                let player_level = state.get_i64(&["status", "level"]).unwrap_or(0);
                let required = pack.get("playerLevel").and_then(value_i64).unwrap_or(0);
                if required > player_level {
                    return false;
                }
                let Some(series) = level_gp_series(pack) else {
                    return true;
                };
                if crate::shop_buy::gp_purchase_limit_reached(state, sub, good_id, pack) {
                    return false;
                }
                let mut offers = self.gp["levelGP"].as_array().into_iter().flatten()
                    .filter(|row| level_gp_series(row) == Some(series) && gp_window_open(row, now))
                    .filter_map(|row| Some((row["goodId"].as_str()?, value_i64(&row["playerLevel"])?, row)))
                    .filter(|(id, _, _)| gp_good_known(package, id));
                // A historically sparse catalog may already have issued a
                // later stage. Do not make that player return to earlier rows.
                let last = offers.clone().filter(|(id, _, row)| {
                    crate::shop_buy::gp_purchase_limit_reached(state, sub, id, row)
                }).map(|(_, level, _)| level).max().unwrap_or(0);
                required > last && !offers.any(|(_, level, _)| level > last && level < required)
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
                let history = state.get(&["shop", store]);
                let mut purchased = purchase_counts(history.as_ref());
                let catalog = match store.as_str() {
                    "HS" => Some(&self.high),
                    "CLASSIC" => Some(&self.classic),
                    _ => None,
                };
                // 阶梯完成只记在 progressInfo；同一套时装也可能在另一家店取得。
                // 两者都不能靠补写本店购买流水来表示。
                if let Some(catalog) = catalog {
                    for good in catalog["goodList"].as_array().into_iter().flatten() {
                        let Some(id) = good["goodId"].as_str() else { continue };
                        let completed = good["progressGoodId"].as_str()
                            .and_then(|key| history.as_ref()?.get("progressInfo")?.get(key))
                            .and_then(|entry| entry["count"].as_i64())
                            .is_some_and(|count| count > 0);
                        let owned = good["item"]["type"] == "CHAR_SKIN"
                            && good["item"]["id"].as_str().is_some_and(|skin| {
                                crate::shop_buy::owns_skin(state, skin)
                            });
                        if completed || owned {
                            purchased.insert(id, 1);
                        }
                    }
                }
                for id in ids {
                    let Some(id) = id.as_str() else { continue };
                    let state_code = if purchased.get(id).is_some_and(|count| *count > 0) {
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

fn load_source(src: &ConfigBlobs, name: &str) -> Result<Value, RuleError> {
    let Some(bytes) = src.get(name) else {
        return Ok(json!({}));
    };
    match dtnext_json::from_slice(bytes) {
        Ok(value @ Value::Object(_)) => Ok(value),
        Ok(_) => Err(RuleError::internal(format!(
            "商店静态表不是 JSON 对象：{name}"
        ))),
        Err(err) => Err(RuleError::internal(format!(
            "商店静态表解析失败 {name}：{err}"
        ))),
    }
}

fn load_schedule(src: &ConfigBlobs) -> Result<Option<ShopSchedule>, RuleError> {
    let Some(bytes) = src.get(FILE_SCHEDULE) else {
        return Ok(None);
    };
    dtnext_json::from_slice(bytes).map(Some).map_err(|err| {
        RuleError::internal(format!("解析商店窗口配置失败 {FILE_SCHEDULE}: {err}"))
    })
}

fn shop_window_ended(value: &Value, now: i64) -> bool {
    value
        .get("shopEndTime")
        .and_then(value_i64)
        .is_some_and(|end| end > 0 && now > end)
}

fn default_list_window(kind: ShopListKind) -> ListWindowPolicy {
    match kind {
        ShopListKind::Low => ListWindowPolicy::ShopEnd,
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

/// 商品窗口的 -1、0 或缺失值表示该侧无期限。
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

fn supplement_local_level_gp(src: &ConfigBlobs, gp: &mut Value) -> Result<(), RuleError> {
    const FILE: &str = "local-level-gp.json";
    const BUNDLED: &[u8] = include_bytes!("../../../../data/shop/local-level-gp.json");
    let Some(offers) = gp.get_mut("levelGP").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    let extra: Value = dtnext_json::from_slice(src.get(FILE).map(Vec::as_slice).unwrap_or(BUNDLED))
        .map_err(|err| RuleError::internal(format!("本机等级礼包配置无效：{err}")))?;
    let Some(anchor) = extra["anchorGoodId"].as_str() else {
        return Ok(());
    };
    if !offers.iter().any(|row| row["goodId"] == anchor
        && crate::shop_buy::diamond_level_gp_price(row, "level").is_some())
    {
        return Ok(());
    }
    for row in extra["levelGP"].as_array().into_iter().flatten() {
        let Some(id) = row["goodId"].as_str().filter(|id| !id.is_empty()) else {
            return Err(RuleError::internal("本机等级礼包缺商品 ID"));
        };
        if offers.iter().any(|existing| existing["goodId"] == id) {
            continue;
        }
        if crate::shop_buy::diamond_level_gp_price(row, "level").is_none()
            || row["items"].as_array().is_none_or(Vec::is_empty)
        {
            return Err(RuleError::internal("本机等级礼包缺游戏内价格或物品"));
        }
        let mut row = row.clone();
        row["displayName"] = json!(format!("【本机】{}", row["displayName"].as_str().unwrap_or(id)));
        offers.push(row);
    }
    Ok(())
}

fn describe_local_free_gift_expiry(package: &Package, pack: &mut Value) {
    if !crate::shop_buy::is_free_gp(pack)
        || pack["availCount"] != 1
        || pack["currencyUnit"] != "DIAMOND"
    {
        return;
    }
    let (Some(good), Some(items)) = (pack["goodId"].as_str(), pack["items"].as_array()) else {
        return;
    };
    let updates: Vec<_> = items.iter()
        .filter(|row| row["type"] == "RENAMING_CARD" && row["count"] == 1)
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            let days = super::shop_items::free_gift_days(package, good, id).ok()??;
            Some((id.to_owned(), days))
        }).collect();
    for (id, days) in updates {
        if let Some(info) = pack["specialItemInfos"][id].as_object_mut() {
            let desc = info.get("specialDesc").and_then(Value::as_str).unwrap_or_default();
            info.insert("specialDesc".to_owned(), json!(format!(
                "{desc}本机服：领取后 {days} 天到期。"
            )));
        }
    }
}

/// The two native level ladders are independent. Other payment shapes are
/// not interpreted as a level progression.
fn level_gp_series(pack: &Value) -> Option<bool> {
    if crate::shop_buy::is_free_gp(pack) {
        Some(true)
    } else if crate::shop_buy::diamond_level_gp_price(pack, "level").is_some() {
        Some(false)
    } else {
        None
    }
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

/// 官服 playerDataDelta 显示，周/月礼包仅在新组开放且组 ID 改变时清空对应限购记录。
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
    let low = tables.low_at(now);
    let end = low.get("shopEndTime").and_then(value_i64).unwrap_or(-1);
    if end > 0 && now > end { return Vec::new() }
    let Some(group) = state.get_str(&["shop","LS","curGroupId"]) else { return Vec::new() };
    let Some(groups) = low.get("groups").and_then(Value::as_array) else { return Vec::new() };
    let Some(end) = groups.iter().position(|id| id.as_str() == Some(group.as_str())) else { return Vec::new() };
    groups.iter().take(end + 1).skip(1).filter_map(Value::as_str).map(str::to_owned).collect()
}

/// 官服 getLowGoodList 的 playerDataDelta 在换期时清空购买记录和累计消费。
/// 首组 ID 中 _Group_ 之前的部分是期次，过期载荷不能触发轮转。
pub fn refresh_ls_shop(
    state: &mut PlayerState,
    tables: &ShopTables,
    now: i64,
) -> Result<bool, RuleError> {
    let effective = tables.low_at(now);
    let Some(low) = effective.as_object() else {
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
    if shop_window_ended(&effective, now) {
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
    let history = state.get(&["shop", store]);
    let bought = purchase_counts(history.as_ref());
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
        let Some(&count) = bought.get(id) else { continue };
        let static_avail = map.get("availCount").and_then(Value::as_i64).unwrap_or(0);
        if static_avail > 0 && count > static_avail {
            map.insert("availCount".to_string(), json!(count));
        }
    }
}

/// 直接从只读目录构造可见行；其他字段和未知形状保持原样。
fn copy_good_list(table: &Value, mut project: impl FnMut(&[Value]) -> Vec<Value>) -> Value {
    let Some(fields) = table.as_object() else { return table.clone() };
    Value::Object(fields.iter().map(|(key, value)| {
        let out = match (key.as_str(), value) {
            ("goodList", Value::Array(rows)) => Value::Array(project(rows)),
            _ => value.clone(),
        };
        (key.clone(), out)
    }).collect())
}

/// 普通皮肤按目录过滤后的顺序编号；凭证皮肤保留原 slotId。时间窗仍在编号后处理。
fn skin_goods(rows: &[Value], package: Option<&Package>, voucher_only: bool) -> Vec<Value> {
    rows.iter()
        .filter(|good| !voucher_only || good.get("isRedeem").and_then(Value::as_bool) == Some(true))
        .filter(|good| good.get("skinId").and_then(Value::as_str)
            .is_some_and(|id| skin_exists(package, id)))
        .cloned()
        .enumerate()
        .map(|(index, mut good)| {
            if !voucher_only {
                good["slotId"] = json!(index + 1);
            }
            good
        })
        .collect()
}

// QCObject has no owned marker. Avoid showing a direct purchase the
// native transaction would refuse; wallet, stock, and wardrobe stay untouched.
fn voucher_skin_offer_visible(good: &Value, package: Option<&Package>, state: &mut PlayerState) -> bool {
    let item = &good["item"];
    item["type"] != "CHAR_SKIN"
        || item["id"].as_str().is_some_and(|id| voucher_skin_can_acquire(package, state, id))
}

pub(crate) fn voucher_skin_can_acquire(
    package: Option<&Package>, state: &mut PlayerState, id: &str,
) -> bool {
    !id.is_empty() && skin_exists(package, id) && !crate::shop_buy::owns_skin(state, id)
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

/// 一次扫描列表所需的已购 ID 和最高数量；顶层 info 优先，GP 分档共用同一口径。
/// 只要有 ID 就算已购（即便 count 缺失、为零或为负），与购买状态投影保持一致。
fn purchase_counts<'a>(history: Option<&'a Value>) -> HashMap<&'a str, i64> {
    let mut counts = HashMap::new();
    let Some(map) = history.and_then(Value::as_object) else { return counts };
    let mut include = |rows: &'a [Value]| {
        for item in rows {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                let count = item.get("count").and_then(Value::as_i64).unwrap_or(0);
                let best = counts.entry(id).or_insert(0);
                *best = (*best).max(count);
            }
        }
    };
    if let Some(rows) = map.get("info").and_then(Value::as_array) {
        include(rows);
    } else {
        for group in map.values() {
            if let Some(rows) = group.get("info").and_then(Value::as_array) {
                include(rows);
            }
        }
    }
    counts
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

/// The local service cannot create external payment orders. Keep the native list
/// shape, but omit cash-only offers; free and owned-ticket GP stay visible.
pub fn project_shop_without_payment(
    kind: ShopListKind,
    body: &mut Value,
    package: Option<&Package>,
    state: &mut PlayerState,
) {
    match kind {
        ShopListKind::Cash => set_field(body, "goodList", json!([])),
        ShopListKind::Gp => {
            let prices = package.map(|package| {
                state.object_rows(&["inventory"]).into_iter().flatten()
                    .filter(|(_, row)| row.as_i64().is_some_and(|count| count > 0))
                    .filter_map(|(id, _)| crate::shop_buy::gp_ticket_price(package, &id))
                    .collect::<std::collections::BTreeSet<_>>()
            }).unwrap_or_default();
            retain_local_gp(body, &prices);
        }
        _ => {}
    }
}

fn retain_local_gp(body: &mut Value, prices: &std::collections::BTreeSet<i64>) {
    let allowed = |pack: &Value, tickets: bool| {
        crate::shop_buy::is_free_gp(pack)
            || (tickets && pack["currencyUnit"].as_str() != Some("DIAMOND")
                && pack["price"].as_i64().is_some_and(|p| prices.contains(&p)))
    };
    for key in ["weeklyGroup", "monthlyGroup"] {
        if let Some(packs) = body.get_mut(key).and_then(|g| g.get_mut("packages"))
            .and_then(Value::as_object_mut)
        {
            packs.retain(|_, pack| allowed(pack, true));
        }
    }
    for (key, tickets) in [("levelGP", true), ("oneTimeGP", true), ("chooseGroup", true), ("condtionTriggerGroup", false)] {
        if let Some(packs) = body.get_mut(key).and_then(Value::as_array_mut) {
            packs.retain(|pack| allowed(pack, tickets)
                || (key == "levelGP"
                    && crate::shop_buy::diamond_level_gp_price(pack, "level").is_some()));
        }
    }
    set_field(body, "conditionChooseGroup", json!([]));
    set_field(body, "monthlySub", json!([]));
}

#[cfg(test)]
#[test]
fn local_gp_visibility_keeps_free_and_ticket_only() {
    let mut state = PlayerState::default_minimal();
    let original = json!({"goodList":[{"price":12}],"newFlag":[]});
    let mut cash = original.clone();
    project_shop_without_payment(ShopListKind::Cash, &mut cash, None, &mut state);
    assert_eq!(cash, json!({"goodList":[],"newFlag":[]}));
    let mut normal = original.clone();
    project_shop_without_payment(ShopListKind::Social, &mut normal, None, &mut state);
    assert_eq!(normal, original);
    let mut body = json!({
        "weeklyGroup":{"groupId":"x","packages":{"paid":{"price":99},"free":{"price":0,"availCount":1}}},
        "oneTimeGP":[{"price":6},{"price":12},{"price":0,"availCount":0}],
        "monthlySub":[{"price":6}],
        "condtionTriggerGroup":[{"price":6},{"price":0,"availCount":1}],
    });
    retain_local_gp(&mut body, &[6].into_iter().collect());
    assert_eq!(body["weeklyGroup"]["groupId"], "x");
    assert_eq!(body["weeklyGroup"]["packages"], json!({"free":{"price":0,"availCount":1}}));
    assert_eq!(body["oneTimeGP"], json!([{"price":6}]));
    assert_eq!(body["monthlySub"], json!([]));
    assert_eq!(body["condtionTriggerGroup"], json!([{"price":0,"availCount":1}]));
}

#[cfg(test)]
#[test]
#[ignore = "requires the installed e79 release"]
fn voucher_skin_shelves_use_ownership_and_keep_valid_transactions() -> Result<(), RuleError> {
    use crate::{PlayerEdit, ShopInputs, ShopPurchase, purchase_shop_good};
    use dtnext_state::WalletCurrency;

    let release = std::path::PathBuf::from(std::env::var_os("DTNEXT_REGRESSION_RELEASE").unwrap());
    let package = Package::open(std::fs::read_dir(release.join("pkg")).unwrap()
        .next().unwrap().unwrap().path())?;
    let mut source = ConfigBlobs::new();
    for file in [FILE_HIGH, FILE_CLASSIC] {
        source.insert(file.to_owned(), std::fs::read(release.join("configs/shop").join(file)).unwrap());
    }
    let tables = ShopTables::from_source(&source)?;
    let now = 1_797_664_200;
    let mut player = PlayerState::default_minimal();
    player.wallet_set(WalletCurrency::HggShard, 1000)?;
    player.wallet_set(WalletCurrency::ClassicShard, 1000)?;
    let owned = "char_120_hibisc@nian#1";
    let offered = "char_002_amiya@winter#1";
    let shelf = |kind, player: &mut PlayerState, id| {
        tables.list_body(kind, Some(&package), player, now, None)["goodList"]
            .as_array().unwrap().iter().any(|good| good["goodId"] == id)
    };
    let buy = |player: &mut PlayerState, kind, id: &str| {
        purchase_shop_good(PlayerEdit::new(player), ShopInputs {
            package: Some(&package), shop: &tables, gacha: None, voucher: None,
            free_cash: false, gacha_skin_seed: None,
        }, now, &ShopPurchase::Store { kind, good_id: id.to_owned(), count: 1 })
    };

    crate::grant_reward(&mut player, Some(&package), now,
        &crate::RewardBundle::new(owned, 1, "CHAR_SKIN"))?;
    let prior = player.to_bytes();
    for (kind, owned_sku, other_sku) in [
        (ShopListKind::High, "HS_31001", "HS_31002"),
        (ShopListKind::Classic, "KS_6001", "KS_6002"),
    ] {
        assert!(!shelf(kind, &mut player, owned_sku));
        assert!(shelf(kind, &mut player, other_sku));
        let mut stale_client = player.fork();
        assert!(matches!(buy(&mut stale_client, kind, owned_sku), Err(RuleError::BadRequest(_))));
        assert_eq!(stale_client.wallet_balance(WalletCurrency::ClassicShard), 1000);
        assert_eq!(stale_client.wallet_balance(WalletCurrency::HggShard), 1000);
        assert_eq!(bought_count(&mut stale_client, store_key(kind), owned_sku), 0);
    }
    assert_eq!(player.to_bytes(), prior);
    assert_eq!(player.get_i64(&["skin", "characterSkins", owned]), Some(1));
    assert_eq!(tables.purchase_state(&mut player, Some(&json!({
        "HS":["HS_31001", "HS_31002"], "CLASSIC":["KS_6001", "KS_6002"]
    })))["result"], json!({"HS_31001":-1,"HS_31002":1,"KS_6001":-1,"KS_6002":1}));

    let outcome = buy(&mut player, ShopListKind::Classic, "KS_6002")?.require_accepted()?;
    assert!(outcome.items.iter().any(|item| item.id == offered && item.ty == "CHAR_SKIN"));
    assert_eq!(player.wallet_balance(WalletCurrency::ClassicShard), 600);
    assert_eq!(player.wallet_balance(WalletCurrency::HggShard), 1000);
    assert_eq!(player.get_i64(&["skin", "characterSkins", offered]), Some(1));
    assert_eq!(bought_count(&mut player, "CLASSIC", "KS_6002"), 1);
    assert_eq!(bought_count(&mut player, "HS", "HS_31002"), 0);
    let mut reload = PlayerState::from_save_json(&player.to_bytes())?;
    assert!(!shelf(ShopListKind::Classic, &mut reload, "KS_6002"));
    assert!(!shelf(ShopListKind::High, &mut reload, "HS_31002"));
    Ok(())
}
