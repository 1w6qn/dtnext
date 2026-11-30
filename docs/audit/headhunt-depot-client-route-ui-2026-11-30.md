# 寻访与仓库凭证：客户端路由复核（第五批，2026-11-30）

范围：5 条非公招的 `/gacha/` 与全部 8 条 `/depot/`，均为已实现、需会话鉴权的 POST。公招见[第二批](recruit-backflow-client-route-ui-2026-11-30.md)。下文区分三种证据：PC 2.7.91 服务字面量引用、[此前同版实际 UI 或原生回调](pc-client-routes-2026-11-28.md)、当前 Rust 源码及本地表。本批未操作现用账号、不扣费、不发奖。旧实机成功不代表当前包所有池或券都可用。

## 优先修的缺口

1. **P1 · 仓库凭证扣发成功可能未入 WAL（代码确认，未做故障注入）。** `commit_depot_request` 构造成功响应后调用 `log_record`；下层 `ShardStore::append` 只记录追加错误，调用仍继续 `publish_state`。因此在 WAL 追加失败时，五条仓库写路由都能返回成功、客户端能看到奖励或潜能变化，但这笔操作没有正常进入恢复日志，重启可能丢失。与寻访已检查 `append_optional_checked_json` 的逻辑不同。应先确保 WAL 成功再发布状态；用隔离故障验证「不回成功、不扣券、不发奖，后续可恢复」。实现：[仓库提交](../../crates/dtnext-shard/src/lib.rs#L6303)、[包装器](../../crates/dtnext-shard/src/lib.rs#L477)、[存储追加](../../crates/dtnext-shard/src/storage.rs#L119)、[寻访对照](../../crates/dtnext-shard/src/commit.rs#L509)。
2. **P1 · 随机物资券详情缺数据时会把玩家踢到重登弹窗（历史 PC 2.7.91 实机确认）。** 「2026感谢庆典物资补给」打开详情，服务端 HTTP 200、`{"info":null}`；客户端显示「与神经网络断开连接，请重新登录」，并非连接实际中断。另一张有配置的「罗德岛物资补给VII」同流程成功。完全缺详情仍会走 null。该具体券在历史实机记录后已有 21 项可信内置预览，不能把旧记录当成当前无修复；结构残缺的运营配置仍可在本轮修复前遮住内置详情。应优先补可信详情，同时用原生客户端确认缺数据时能处理的业务失败返回；不能为开放使用随意编造随机权重。证据：[实机](pc-client-routes-2026-11-28.md#L318)、[返回分支](../../crates/dtnext-shard/src/lib.rs#L6282)、[既有数据边界](depot-2026-11-16.md#随机配置边界)。
3. **P1 · 自选 UP 可以成功保存，却仍被寻访拒绝（当前代码和缺表项确认；未在现用账号复现，运行中的实际池名单须另查）。** `choosePoolUp` 只检查选择元数据、角色有效性、是否已选以及回归池资格，不检查 `effective_detail`。双路 draw 要求有效详情；普通全角色兜底不覆盖 SPECIAL、BACKFLOW 或其他受保护专属池。当前仓库详情文件中 `SPECIAL_77_0_4`、`LIMITED_79_0_1` 均无专属条目；前者仍是已有审计记录的自选例。不要据此声称这两个历史池在当前本机时钟显示，也不要拿普通池填专属池。修复应让选择确认和抽取对池可用性有统一判断，并补合法专属详情；FESCLASSIC 单独有从中坚池组合的取数分支，不能概括为所有自选都无兜底。代码：[自选写入](../../crates/dtnext-rules/src/economy/gacha.rs#L3113)、[抽取入口判定](../../crates/dtnext-rules/src/economy/gacha.rs#L2538)、[兜底范围](../../crates/dtnext-rules/src/economy/gacha.rs#L761)。
4. **P2 · 随机干员券用完后，再点击「使用」没有说明（历史 PC 2.7.91 实机确认）。** 返回旧详情，按钮仍可点；再次提交得到 200、空 `charGet`，没有动画或库存提示，也没有再次扣发。随机材料、可选材料和自选干员凭证也存在 200 空奖励的拒绝结构，但本批只确认了随机干员券的客户端表现，不能外推为其它券都有相同界面现象。证据：[实机](pc-client-routes-2026-11-28.md#L319)、[实例校验](../../crates/dtnext-rules/src/economy/depot.rs#L315)、[随机干员券响应](../../crates/dtnext-shard/src/lib.rs#L6366)。

另记两个实现边界，不当成当前已复现的客户端故障：

- `getVoucherDetail` 契约解析 `instId`，网络层却只传 `itemId`；同一物品不同实例的有效期、持有量不会改变详情。使用接口仍按实例检查。只有官方或同版客户端证明详情应按实例分化后，才确定如何改响应。
- `getPoolDetail` 的 `gachaObjGroupType=0..4` 当前仅校验并回显，不切换详情数据。旧原生 DTO 和历史空分组证据不足以断定这五个值都对应可见分组，不把它列为实锤。另，draw 把 `now == endTime` 视为过期，限定赠送领奖截止判断为 `now > endTime`；客户端是否能在该秒操作尚未验证。

## 逐条路由

`*` 是契约必填；`Δ` 是 `playerDataDelta`。原生符号摘自 PC 2.7.91 路径引用，RVA 只对该构建有效。UI 一栏注明是历史操作、原生回调还是读码推断。仓库三条详情都是 plain、无 Δ；其他均返回 Δ。

| 路由 | 客户端入口与触发条件 | 输入 → 输出 | UI 与证据 | 服务端代码 |
|---|---|---|---|---|
| `/gacha/getPoolDetail` | 寻访横幅点「查看详情」；`RecruitGachaPoolDetailState.SendGetDetailRequest @ 0x1d603d0` | `poolId*`, `gachaObjGroupType` → `detailInfo,gachaObjGroupType,hasRateUp,Δ`；缺省分组 0 | PC 实机：新人池详情面板加载；`hasRateUp` 是六星软保底提升标识，不表示普通 UP 名单。缺详情报错，当前分组值不切换内容。 | [网络](../../crates/dtnext-net/src/server.rs#L4365) · [分片](../../crates/dtnext-shard/src/lib.rs#L4387) · [规则](../../crates/dtnext-rules/src/economy/gacha.rs#L3003) |
| `/gacha/choosePoolUp` | 自选弹窗填满所需档位并确认；`RecruitSpecialGachaUpCharListDialog._SendChoosePoolUpRequest @ 0x1d7bda0`、`RecruitUpCharSlotSelectDialog._SendChoosePoolUpRequest @ 0x1d800a0` | `poolId*,chooseChar*`（档位字典，每档为候选 ID 数组）→ `result,Δ`；0 保存，1 拒绝 | 原生回调：已存选择写入寻访模型；不是发干员。成功选择不保证池能抽，见缺口 3。 | [网络](../../crates/dtnext-net/src/server.rs#L4380) · [分片](../../crates/dtnext-shard/src/lib.rs#L4417) · [规则](../../crates/dtnext-rules/src/economy/gacha.rs#L3113) |
| `/gacha/advancedGacha` | 寻访页确认单抽，或当前横幅的免费／券入口；`RecruitSlideState._SendGachaReq @ 0x1d65a90` | `poolId*,useTkt*,itemId` → `result,charGet,Δ` | PC 实机：揭晓一名干员、刷新余额／券、计数和信物；原生拒绝时不表示实际完成一次抽取。 | [网络](../../crates/dtnext-net/src/server.rs#L4329) · [分片](../../crates/dtnext-shard/src/lib.rs#L4261) · [规则](../../crates/dtnext-rules/src/economy/gacha.rs#L2824) |
| `/gacha/tenAdvancedGacha` | 寻访页确认十连；`RecruitSlideState._SendTenGachaReq @ 0x1d663b0` | `poolId*,useTkt*,itemList` → `result,gachaResultList,Δ`；分片兼容数组、映射和单 ID | PC 实机：绘制十个结果及其信物等收益；余额、券和保底随 Δ 更新。单抽用 `charGet`，十连不读该顶层字段。 | [网络](../../crates/dtnext-net/src/server.rs#L4347) · [分片](../../crates/dtnext-shard/src/lib.rs#L4324) · [规则](../../crates/dtnext-rules/src/economy/gacha.rs#L2852) |
| `/gacha/getFreeChar` | 限定池达到本池赠送阈值后点领取；`RecruitSlideState._SendRecruitFreeCharReq @ 0x1d65cd0` | `poolId*` → `result,items,Δ`；成功为含 `charGet` 的 CHAR 物品，不能领取为 1、空列表 | 原生回调：已领取标记更新，已有同名干员发对应信物，历史样本抽数及契约币不变。不是免费单抽或契约商店兑换。 | [网络](../../crates/dtnext-net/src/server.rs#L4396) · [分片](../../crates/dtnext-shard/src/lib.rs#L4465) · [规则](../../crates/dtnext-rules/src/economy/gacha.rs#L3149) |
| `/depot/getVoucherDetail` | 自选干员／发放券／自选物资界面入场，或支持券的时装详情；`ItemRepoChooseCharState.OnEnter @ 0x264f640`、`ItemRepoOptionalVoucherState.OnEnter @ 0x265c8c0`、`ItemRepoIssueVoucherState.OnEnter @ 0x2658540`、`ItemRepoDetailState._FetchVoucherSkinV2ItemList @ 0x2654e50` | `itemId*,instId` → `voucherType,pickNum,voucherBgDec,extraDataDic,itemList,validTimeInfo,voucherDescDetail`；缺配置 `{}`；当前忽略 `instId` | PC 实机：自选干员列表返六人；高级材料提货券出现材料选择。缺详情返回空对象的实际 UI 尚未验证。 | [网络](../../crates/dtnext-net/src/server.rs#L5192) · [分片](../../crates/dtnext-shard/src/lib.rs#L6251) · [规则](../../crates/dtnext-rules/src/economy/depot.rs#L401) |
| `/depot/getCharGachaVoucherDetail` | 仓库随机干员券详情或商店购买详情；`ItemRepoGachaDetailView._SendGetChar @ 0x26b1760`、`ShopDetailChooseGPState.OnTransToDetail @ 0x24e6710` | `itemId*` → `info` 随机干员券详情；缺配置为 null | PC 实机：独立单人测试池可打开；说明区域是否有内容取决于返回的说明列表，不应把该夹具当作官服池。 | [网络](../../crates/dtnext-net/src/server.rs#L5207) · [分片](../../crates/dtnext-shard/src/lib.rs#L6271) · [规则](../../crates/dtnext-rules/src/economy/depot.rs#L504) |
| `/depot/getMaterialVoucherDetail` | 看随机物资补给；另有活动日常入口；`ItemRepoGachaDetailView._SendGetItem @ 0x26b19e0`、`Act25sideDailyHarvestState._SendGetItem @ 0x38f4240` | `itemId*` → `info` 随机物资券详情；缺配置为 null | PC 实机：已配置券显示候选；缺配置实测显示重登弹窗。 | [网络](../../crates/dtnext-net/src/server.rs#L5221) · [分片](../../crates/dtnext-shard/src/lib.rs#L6282) |
| `/depot/voucherGacha` | 自选详情选定一名干员并确认；`ItemRepoChooseCharDetailState.SendBuy @ 0x26ad6c0` | `itemId*,instId,charId*` → `items,Δ`，成功含嵌套 `charGet` | PC 实机：选择煌后揭晓煌，券减少，已有同名干员的信物到账；规则拒绝仍可为 200 空 `items`。 | [网络](../../crates/dtnext-net/src/server.rs#L5235) · [分片](../../crates/dtnext-shard/src/lib.rs#L6338) · [规则](../../crates/dtnext-rules/src/economy/depot.rs#L687) |
| `/depot/useCharGachaVoucher` | 仓库随机干员券点「使用」；`ItemRepoDetailState._SendItemVoucherRequest @ 0x2655e70` | `itemId*,instId` → `charGet[],Δ`；没券／过期／缺有效配置可为空 | PC 实机：成功有干员揭晓和信物；耗尽后重复点无明确提示，不重复领取。 | [网络](../../crates/dtnext-net/src/server.rs#L5253) · [分片](../../crates/dtnext-shard/src/lib.rs#L6366) · [规则](../../crates/dtnext-rules/src/economy/depot.rs#L983) |
| `/depot/useMaterialVoucher` | 随机补给页选开启数量并确认；`ItemRepoUseVoucherItemState.SendItemVoucherRequest @ 0x2662260` | `itemId*,instId,count` → `itemGet,Δ`；实际消耗与发奖一起提交 | PC 实机：物资补给VII 数量 5→4、获得酮凝集 ×1。详情有候选不一定代表服务端已有抽取权重。 | [网络](../../crates/dtnext-net/src/server.rs#L5270) · [分片](../../crates/dtnext-shard/src/lib.rs#L6419) · [规则](../../crates/dtnext-rules/src/economy/depot.rs#L868) |
| `/depot/useOptionVoucher` | 物资自选／发放凭证完成选择后确认；`ItemRepoOptionalVoucherState._OutputConfirm @ 0x265db30`、`ItemRepoIssueVoucherState._OutputConfirm @ 0x2659480` | `itemId*,instId,voucherCount,choices` → `itemGet,Δ`；批次总量须能按配置折算 | PC 实机：高级材料提货券选择固源岩组后扣券和发放；随机凭证不走此入口。 | [网络](../../crates/dtnext-net/src/server.rs#L5308) · [分片](../../crates/dtnext-shard/src/lib.rs#L6493) · [规则](../../crates/dtnext-rules/src/economy/depot.rs#L1074) |
| `/depot/useFullPotentialItem` | 干员潜能界面，点击绑定信件并确认；`CharacterInfoPotentialState.OnVoucherClick @ 0x26c72a0` | `itemId*`，历史兼容 `charInstId,targetRank` → `Δ`；目标由物品配置决定 | PC 实机：格拉尼潜能达到最高等级提示，信件扣一封；不发随机干员，已满不重复消费。 | [网络](../../crates/dtnext-net/src/server.rs#L5290) · [分片](../../crates/dtnext-shard/src/lib.rs#L6474) · [规则](../../crates/dtnext-rules/src/economy/depot.rs#L1234) |

原生操作与回调结果可对照 [PC 2.7.91 仓库](pc-client-routes-2026-11-28.md#L82)、[新人池](pc-client-routes-2026-11-28.md#L178)、[自选与限定赠送](pc-client-routes-2026-11-28.md#L186)。当前实现的契约与确切原生调用位置汇入[全路由 CSV](client-route-index.csv)。

## 本轮修复与验证

- 仓库写路由换用检查型 WAL 追加，持久化失败直接返回错误，不发布候选状态。用独立测试服实际锁住 WAL 文件的待写区间：第一次兑换成功且库存 2→1；再次兑换返回 500，库存、干员、道具和寻访分区均不变；更换进程后只恢复首次成功的扣发。
- 自选 UP 与真实寻访共用开放时段和可用详情判断，提前用原契约的 `result:1` 拒绝，不落选择或业务日志；恢复已接受选择不采用当前详情前置条件。隔离 HTTP 覆盖在期缺详情的 `SPECIAL_77_0_4`、过期 FES、自选有效 FES 首次成功与重复拒绝。
- 预览结构残缺的运营配置不再覆盖已有的可信内置详情；实际开启仍拒绝残缺配置，不从预览推导权重。用缺项覆盖复测 2026 感谢庆典物资补给，能读取 21 项官服捕获候选；库存 1 张的情况下开启不发奖、库存仍为 1。没有补编任何概率。
- 缺少可信详情的未知券尚无经过原生验证的可读错误返回。已耗尽随机干员券的使用按钮与提示仍是原生交互缺口；原生成功 DTO 只含奖励列表和增量，暂未用未验证的特殊错误码或虚构奖励强制弹提示。
- 本轮离线编译通过。测试用独立状态、监听端口和进程，没有操作现用账号，未部署；没有宣称本轮复测了原生 UI。

### 中坚甄选详情补修

当前内容包的 `FESCLASSIC_79_0_1` 可从中坚池补出名单及概率，但原兜底没有客户端详情条目与分组。PC 原生枚举 1／2 分别为选择前／选择后；已有历史中坚甄选详情使用 `FES_CLASSIC_CHAR`、`FES_CLASSIC_UP_CHAR`、`AVAIL_CHAR` 和 `RATE_UP_6` 渲染。现只为无详情条目的中坚甄选生成两组，人数取当前池配置，已有详情原样保留，不修改概率、可抽名单、保底或锚定 UP。

隔离 HTTP 复现旧二进制给该池两组均回 200、条目空及分组空；新二进制两组均可解析成正确区间，名单和概率之前后相同，`FESCLASSIC_76_0_2` 现成详情逐值一致。没有复测运行中的原生客户端或复现另报的 500。
