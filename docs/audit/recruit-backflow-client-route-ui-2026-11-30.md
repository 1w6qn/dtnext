# PC 客户端路由复核：公开招募与回归

范围：2026-11-30 检查的仓库实现与 PC 国服 2.7.91。以 [HTTP 契约](../../contracts/endpoints.json) 为路由全集，共 **14 条已实现、需玩家认证的 POST**（公开招募 7、回归 7）。本篇引用既有 PC 联调与抓包，没有重新点击玩家账号上的消耗／领奖按钮，也未改变运行代码。

**证据：**「PC 成功」= 既有客户端操作见到成功效果；「PC 请求」= 已观察发包/界面，但未验证现行版本的完整成功演出；「静态」= 契约和 Rust 行为可核对，UI 触发属于待验证推定；「本地」= 明确不是已知原生按钮。招募方法、RVA 来自 [PC 路由索引](client-route-index.csv)，属原生路径引用；不据此推定所有入口都能走通。表中 `Δ` 为 `playerDataDelta`；`?` 为可选字段；`{}` 指无声明参数的 JSON 对象。服务端拒绝无认证或非法参数；领取业务条件不成立与 HTTP 参数错误相区分。

## 公开招募：7 条

槽位状态：`0` 未开、`1` 空闲、`2` 招募中、`3` 可聘用。PC 实测见[公开招募操作记录](pc-client-routes-2026-11-28.md#公开招募与寻访)。C# 方法省略共同命名空间 `Torappu.UI.Recruit`。

| 路由 | 触发与门槛 | 请求 → 响应 | 客户端表现 / C# / 证据 | Rust |
| --- | --- | --- | --- | --- |
| `/gacha/syncNormalGacha` | 公招页同步槽状态；无槽号；按服务端时间令到期的 2→3，不在这里领干员，也不要求先加急。 | `{}` → `Δ` | 已到期槽显示可聘用；旧实测同时看到办公室机会 2→3，不应归因于本请求单独发放。 `RecruitSlideState._SendSyncBuildDataService @ 0x1d65fd0`；**PC 成功**。精确回调调度点未核。 | [入口](../../crates/dtnext-net/src/server.rs#L5751) · [分片](../../crates/dtnext-shard/src/lib.rs#L2682) · [规则](../../crates/dtnext-rules/src/economy/recruit.rs#L575) |
| `/gacha/normalGacha` | 空闲槽「开始招募」配置窗确认；1–9 小时、10 分钟档；最多 3 个不重复且属于本槽的标签；1 张招聘许可与内容包算出的龙门币余额足够。普通入口不支持非 0/-1 的 `specialTagId`。 | `slotId, tagList[], duration`（秒），`specialTagId?` → `Δ` | 进入倒计时、更新余额；本次未重测扣币，旧 PC 样本币余额未变，不覆盖当前源码扣币。旧样本的 9 小时近战位招募随后取消，玫兰莎来自另一次 1 小时招募，不能核实同槽选定标签和揭晓结果是否一致。 `RecruitBuildConfigState.EventOnConfirmClick → _SendStartBuild @ 0x1d5f610`；**PC 成功**（历史扣币表现除外）。 | [入口](../../crates/dtnext-net/src/server.rs#L5781) · [分片](../../crates/dtnext-shard/src/lib.rs#L2772) · [规则](../../crates/dtnext-rules/src/economy/recruit.rs#L771) |
| `/gacha/boostNormalGacha` | 招募中点加急并确认；未到期消耗 1 张加急许可，已自然到期/已加急不重复扣；非零 `buy` 被拒绝。 | `slotId, buy?` → `result, Δ` | 加急后显示可聘用；这一步不揭晓。 `RecruitSlideState.OnConfirmFastFinish @ 0x1d63220`；同路另有 `OnBuyFastFinish @ 0x1d62f10`，但非零购买分支未验证且当前服务端拒绝。**PC 成功**（消耗加急许可）。 | [入口](../../crates/dtnext-net/src/server.rs#L5803) · [分片](../../crates/dtnext-shard/src/lib.rs#L2824) · [规则](../../crates/dtnext-rules/src/economy/recruit.rs#L839) |
| `/gacha/finishNormalGacha` | 点击已完成槽的「聘用」；接受状态 2/3 且 `realFinishTs` 已到；提前、取消后或重复领同槽被拒。 | `slotId` → `result, charGet{charInstId,charId,isNew,itemGet,potent?}, pushMessage, Δ` | 揭晓干员；重复干员可见凭证、信物；达成带奖励组的招募次数章时同包有 `medalFinish`，非每次都弹。 `RecruitSlideState.EventOnFinishBuildClick @ 0x1d61c90`；**PC 成功**（招募演出），勋章按 Rust 路径。 | [入口](../../crates/dtnext-net/src/server.rs#L5765) · [分片/封包](../../crates/dtnext-shard/src/lib.rs#L2849) · [规则](../../crates/dtnext-rules/src/economy/recruit.rs#L889) |
| `/gacha/cancelNormalGacha` | 招募中点停止并确认；限状态 2 且未自然到期。 | `slotId` → `result, Δ` | 回空闲并换标签，不返招聘许可。 `RecruitSlideState._OnConfirmStopBuild @ 0x1d64930`；**PC 成功**。 | [入口](../../crates/dtnext-net/src/server.rs#L5822) · [分片](../../crates/dtnext-shard/src/lib.rs#L2703) · [规则](../../crates/dtnext-rules/src/economy/recruit.rs#L595) |
| `/gacha/buyRecruitSlot` | 请求开启缺失/锁定槽；编号 0–3、不能跳槽，0/1 需通关 0-2，2/3 需人力办公室 2/3 级；已开启的空闲槽幂等。 | `slotId` → `Δ` | 解锁后可配置并见五个标签；本地不扣源石。旧客户端入口仍出现办公室门槛／源石不足，成功取自原生请求补发并重开页面，非该旧弹窗直接解锁。 `RecruitSlideState._SendBuySlotService @ 0x1d65850`；**PC 成功**（补发后），直点仍留缺口。 | [入口](../../crates/dtnext-net/src/server.rs#L5838) · [分片](../../crates/dtnext-shard/src/lib.rs#L2741) · [规则](../../crates/dtnext-rules/src/economy/recruit.rs#L650) |
| `/gacha/refreshTags` | 空闲槽配置窗确认刷新；实际换词需有驻员的办公室及正数联络机会；无驻员/次数时规则返回不换词的结果。 | `slotId` → `pushMessage?, Δ` | 标签变化、机会减 1；命中特殊保底才附 `recruitOnlyChangeTag`（`tagId` 为字符串），普通刷新不靠推送。 `RecruitBuildConfigState._RefreshTags @ 0x1d5f2a0`；**PC 成功**（普通刷新），特殊提示未在本批重测。 | [入口](../../crates/dtnext-net/src/server.rs#L5854) · [分片](../../crates/dtnext-shard/src/lib.rs#L2951) · [规则](../../crates/dtnext-rules/src/economy/recruit.rs#L962) |

## 回归：7 条

回归页权限先由登录同步投影到 `backflow.currentV2`。新建活动门槛为离线至少 30 天、博士等级至少 8、通关 1-10 且完成新人任务；具体任务期限和奖励以内容包为准。领奖通常要求可归属的活动、已开始且未结束；累计登录礼另按购买及独立领奖截止处理。以下六个领奖路由共用[分片事务](../../crates/dtnext-shard/src/lib.rs#L812)，实际产出奖励时 `result:0`，没有可领奖励时 `result:1`（数组为空）；不是重复请求继续给奖。已知 PC 场景和边界见[回归专题](../research/backflow.md)、[空响应复核](empty-responses-2026-11-30.md)。这些路由未核到精确托管 C# 调用方法，不以状态类或 DTO 名代替按钮调用者。

| 路由 | 触发与门槛 | 请求 → 响应 | 客户端表现 / C# / 证据 | Rust |
| --- | --- | --- | --- | --- |
| `/backflow/claim` | 本地适配调用：`once` 欢迎奖励、`checkIn` 指定签到位置、`mission` 指定已完成任务、`milestone` 指定达标馈赠、`loginPack` 已购礼包中未领且已达的登录档；无原生按钮绑定。 | `kind`，`id?`，`index?`（0 起）→ `result,reward[], Δ` | 无可证原生弹窗；不能用此接口替代原生兼容性验证。C# 不适用；**本地**，既有隔离验证与原生欢迎路由跨入口防重。 | [入口](../../crates/dtnext-net/src/server.rs#L3494) · [规则](../../crates/dtnext-rules/src/activities/attendance/backflow.rs#L527) |
| `/backflowv2/getShowDetail` | 打开回归公告里的生息演算商店预览。服务端校验 `shopIdList`，不走领奖、无活动权益写入。 | `shopIdList: string[]` → `result:0, shopInfo:{}`（现实现） | 客户端接受空映射，预览不显示实际奖励；不能记成完整预览实现。C# 未定位；**PC 成功**（空回调兼容）。 | [入口](../../crates/dtnext-net/src/server.rs#L3454) · [固定空映射](../../crates/dtnext-net/src/server.rs#L6536) |
| `/backflowv2/getDisposableReward` | 原生回归欢迎弹窗点领取；活动有效且一次性欢迎礼未领。 | 空 body 或 `{}` → `result,items[], Δ` | 首领按 `items` 展示奖励；与本地 `kind=once` 共用领取标记，不重复发放。C# 未定位；**PC 请求**＋隔离真实内容包验证 7 条实物、防重，未在本批重测成功演出。 | [入口](../../crates/dtnext-net/src/server.rs#L3463) · [规则](../../crates/dtnext-rules/src/activities/attendance/backflow.rs#L550) |
| `/backflowv2/getSignInReward` | 回归签到页点击可领的一格；非负且存在的 0 起 `index`，必须已解锁未领（`history[index]=1`）。 | `index` → `result,items[], Δ` | 原生点击与请求已复现，旧构建为 404；当前规则发奖后该格清掉可领状态。C# 未定位；**PC 请求**，新版奖励弹窗待实测。 | [入口](../../crates/dtnext-net/src/server.rs#L3466) · [规则](../../crates/dtnext-rules/src/activities/attendance/backflow.rs#L565) |
| `/backflowv2/getMissionReward` | 推定为回归任务组的领取入口；非空 `groupId`；该组仅领 `status=1`（修正后） 的任务，日常组还要求当日登录。 | `groupId` → `result,items[], Δ` | 规则把该组已完成项标为已领（1→2）并返回物品；按钮及物品弹窗尚无本批 PC 证据。C# 未定位；**静态**。 | [入口](../../crates/dtnext-net/src/server.rs#L3470) · [规则](../../crates/dtnext-rules/src/activities/attendance/backflow.rs#L565) |
| `/backflowv2/autoGetReward` | 回归任务页一键领取；范围是可领的每日／长期任务，不包括点数馈赠、签到、欢迎礼。 | 空 body 或 `{}` → `result,items[], Δ` | 本批点击后抓到 7 次 POST，HTTP 均为 200（未保留请求体）；修正前记录有 22 项旧编码 `status=1`、进度 0、积分 0，没有可领项。按 Rust 逻辑应为 `result:1, items:[]`，本批未抓到响应体，成功弹窗仍待验证。C# 未定位；**PC 请求**。 | [入口](../../crates/dtnext-net/src/server.rs#L3474) · [规则](../../crates/dtnext-rules/src/activities/attendance/backflow.rs#L565) |
| `/backflowv2/getPointReward` | 推定由回归积分馈赠领取触发；不发指定档位号，规则领全部已达门槛且未领档。 | 空 body 或 `{}` → `result,items[], Δ` | 规则更新 `stageAwardSt` 并返回礼物；单档/批领的原生入口文案及弹窗未证。本机原生网络记录有 2 次 HTTP 200，未保留回包正文；不能判定为发奖。C# 未定位；**PC 请求**。 | [入口](../../crates/dtnext-net/src/server.rs#L3477) · [规则](../../crates/dtnext-rules/src/activities/attendance/backflow.rs#L565) |

下次原生复核优先：查回归商店 `shopInfo` 服务端数据源；在隔离存档中对任务组／一键／点数三种回归领奖分别关联点击、请求、奖励列表和增量；验证签到修复后客户端能收奖，再验证办公室达级后槽位原生按钮和已确认扣币的实际 UI。

用户确认原生界面显示了完成标记；不要把这条报告归为「没点到按钮」。截图复现了 0 进度任务显示蓝色完成勾且顶部显示批领。根因是通用任务编码被用于 V2 原生回归任务。服务端修正使用 0 未完成、1 待领、2 已领，对本服已归属存档做一次映射，不改进度与积分。原生截图确认旧值 1 被视为待领；修正上线后的客户端画面待复测。

隔离正向回归：使用与本机相同的 CN 2.7.91 内容包，原编码下 99 理智时仍为未完成，一键领取为空；达到 100 理智并获得 100 剿灭点后，两项成为待领。修正后同一隔离用例也通过，验证新编码 0→1→2。领取返回 4 条物品（含 17,500 龙门币），回归积分增加 2，两项变成已领取，重复领取不发奖。对应规则测试：`native_claim_all_grants_completed_missions_once`。这只验证服务器正确发奖和防重，不验证实时客户端完成标记。

公招修正（`910439a9`）：同一隔离槽从配置到揭晓，特种＋快速复活全部保留时抽到砾；不可能组合只保留可匹配的子集。也验证了 9 小时高资优先、机械词条的时长限制、已确定结果在重启后恢复。不是原生 UI 同槽实测。

部署后实测对账：同一账号的三项真实达标任务均变为已领取，回归积分 0→5，其余 19 项仍未完成。取证是存档前后对比，未把奖励弹窗列为已验证。
