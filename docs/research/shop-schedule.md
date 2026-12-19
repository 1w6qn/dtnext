# 商店时间窗与生成策略

本页把商店的**列表生成、显示窗口、购买窗口、库存刷新**分开记录。时间窗不是统一的 `start/end`：有的作用于商品，有的作用于整店/分组；有的只让客户端隐藏条目，有的由服务端列表或购买校验执行。

运行配置为 [`data/shop/shop-schedule.json`](../../data/shop/shop-schedule.json)。它选择当前商店生成器和列表侧窗口策略；商品价格、奖励、分组、卡池详情等仍来自该店的 JSON 或内容包。配置缺失时使用 Rust 内置的兼容默认值。已有的购买校验与库存刷新仍独立执行，列表显示配置不能放宽购买规则。

## 当前分类

| 商店 | 生成/窗口来源 | 列表窗口策略 | 购买与刷新规律 |
| --- | --- | --- | --- |
| `LS` 资质凭证 | `LowGoodList.json` 期次快照；整店截止字段 `shopEndTime` | `shop_end`，期次结束后保留分组与商品，剩余库存显示为零 | 按期次 ID 轮转并清 `info`；周期锚点为 UTC+8 每月 1 日 04:00。可购买商品和价格来自当前期次快照。 |
| `HS` 高级凭证 | `HighGoodList.json` 商品级 `goodStartTime/goodEndTime` | `pass_through`，生成列表时剔除已结束条目，保留未开始商品及窗口字段 | 购买按商品窗口校验；月度只重置指定月商品/阶梯状态，不清常驻皮肤或历史记录。干员合同随标准池变化，当前没有自动生成器。 |
| `CLASSIC` 通用凭证 | `ClassicGoodList.json` 商品级窗口及 `progressGoodList` | `pass_through`，同高级凭证列表剔除已结束商品 | 月度刷新限定进度项；常驻皮肤购买记录保留。商品轮换仍由配置快照提供。 |
| `ES` 采购凭证 | `ExtraGoodList.json` 商品级 `goodEndTime` | `active_good_list` | 列表与购买均尊重原始商品窗口；月度仅清特定模组数据块记录。其他信物批次无可信固定周期表。 |
| `LMTGS` 限定商店 | 当前 LIMITED 卡池详情 + `LimitedShopSchedule` 兑换截止；外置表只合并当期池条目 | `pass_through`，专用生成器已完成窗口筛选 | 卡池结束不等于商店关闭；以独立兑换截止为准。商品和契约跟随当期池。 |
| `EPGS` 活动寻访参数 | `EPGSGoodList.json` 快照；`startTime` 是上架锚点，本载荷无结束时间 | `pass_through` | 无限库存；无可证的固定重置周期。不能从 `startTime` 推算截止日。 |
| `REP` 情报凭证 | `RepGoodList.json` 快照；条目有 `startTime`，无结束时间 | `pass_through` | 购买记录影响可见库存；批次补货时间无完整配置源，不按固定月周期重置。 |
| `Skin` / `VoucherSkin` | `SkinGoodList.json` 商品窗口 + 内容包皮肤目录 | `active_good_list` | 皮肤存在性/兑换类型另行筛选；没有统一日/月刷新。 |
| `Cash` 现金商品 | `CashGoodList.json` | `pass_through` | 当前商品载荷没有销售时间字段；支付与首购记录不是时间窗。 |
| `GP` 礼包 | `GPGoodList.json` 组窗与商品窗，内容包校验礼包目录/等级 | `pass_through`，由礼包专用生成器处理组和商品窗口 | 周/月购买额度在有效 `groupId` 变化时重置，不等同日历月。月卡走支付订阅链。 |
| `FURNI` 家具 | `FurniGoodList.json` 商品与分组窗口 | `active_goods_and_groups` | 商品/组分别过滤；没有通用周期轮转。 |
| `SOCIAL` 信用商店 | `credit-shop-rows.json` 日期候选池 + 内容包干员解锁组 | `pass_through`，由每日生成器产生当日商品 | UTC+8 每日 04:00 换日，购买记录惰性清理；商品由日期种子生成。随机/折扣规则与候选池仍是独立配置。 |
| `templateShop` 活动模板商店 | `templateShop.json` 商品目录/分组；活动窗口优先取内容包 `activity_table.BasicInfo.TemplateShopId` | 独立模板商店逻辑，不走 `shop-schedule.json` | 活动起点取 `StartTime`，结束优先 `RewardEndTime`，否则 `EndTime`；商品分组另有开放时间、前置组与购买限额。 |

## 配置字段

- `generator`：`snapshot`、`limited_pool`、`scheduled_packages`、`daily_credit_rows`、`voucher_skins`。专用生成器负责在配置快照上叠加卡池/分组/日期派生数据；`LMTGS/GP/SOCIAL/VoucherSkin` 必须使用各自专用生成器，避免列表与购买路径使用不同商品集合。
- `listWindow`：`pass_through` 保留上游窗口字段；`shop_end` 在 `shopEndTime` 后按玩家已购数量返回商品库存，供客户端渲染分组和售罄状态；`active_good_list` 按商品自身窗口筛选；`active_goods_and_groups` 分别按窗口筛选家具商品与分组。
- 修改列表策略不会改变购买校验、状态重置或价格/奖励。新增窗口类型前，必须先确认其列表与购买语义及时间字段，再扩展枚举和资源形状校验。

## 证据与限制

- 规则入口：[官方商店载荷调研](official-shop-payloads.md)、[商店月轮转调研](shop-monthly-rotation-notes.md)、[商店写入规格](shop-write-spec.md)；代码入口：`crates/dtnext-rules/src/economy/shop.rs`、`shop_buy.rs`、`credit_shop.rs`、`limited_shop.rs`、`template_shop.rs`。
- 资质凭证区与信用商店的 04:00 边界、商品窗口字段和各表的实际载荷来自仓库记录的官服抓包/存档及内容包；机制说明可对照 [PRTS 采购中心](https://prts.wiki/w/采购中心)。
- `data/shop/*.json` 是可更新的载荷/配置，不保证代表最新官方完整商品目录。标准池合同轮换、采购凭证区补货、EPGS/REP 关闭时间等没有足够数据时不从相邻日期或商品 `startTime` 猜算。
- 阿的「妙手玄心」属于往期活动时装，可在高级和通用凭证区兑换。Windows 2.8.01 的时装商店图集缺少其直购商品图，旧直购条目会触发 `Missing Portrait`。[官服公告](https://ak.hypergryph.com/news/3064) · [PC 路由审计](../audit/pc-client-routes-2026-11-28.md#客户端错误日志)
- The legacy ordinary skin shop source no longer advertises Jackie (纵身一跃, Record Restoration) or Beanstalk (未完成的礼物, Starlight Fair) as permanent Originium offers. The e79 skin table labels both as event rewards. This changes the fallback shelf only, preserves existing ownership and reward channels, and does not replace or verify a native portrait. Rebuild the resource config normally to propagate the source change.
