# PC 客户端路由复核（第三批）：账号、任务与分享

依据当前[路由契约](../../contracts/endpoints.json)，本批覆盖 **11 条已实现 POST**：`/account/*` 4、`/mission/*` 6、`/share/confirmShareMission` 1；不把玩法各自的任务端点或 SDK 的 `/user/*` 算入。「原生实测」指既有 2.7.91 PC 业务请求、客户端模型或画面证据，表中注明证到哪一步；「原生静态」指方法内的原生路径引用（见[路由索引](client-route-index.csv)），不是按钮成功录像；「服务端」指静态或隔离 HTTP 证据。未登录只能调用 `login`；其余校验玩家 `uid`、`secret`。下文 Δ = `playerDataDelta`（`modified`／`deleted`），问号为可选。实体领奖与客户端展示分开确认。

## 账号（4 条）

| 路由 | 原生触发／门槛 | 请求 → 成功响应 | UI／证据 | Rust |
| --- | --- | --- | --- | --- |
| `/account/login` | 「开始唤醒」后，原生 SDK 授权完成，`LoginViewController._UpdateSDKIdAndLogin @ 0x1e7fc10`。托管模式需有效游戏令牌；单账号模式取配置 UID，开发模式用符合命名规则的令牌作为 UID。 | 服务端只读可选 `token:string`（宽松解析）；原生 DTO 另有 `uid,assetsVersion,clientVersion,platform,deviceId,deviceId2,deviceId3,networkVersion,udtVersion`，本分支不消费。→ `result:0,uid,secret,serviceLicenseVersion:0,majorVersion`；无效令牌为业务错误，不等同于 HTTP 401。 | 建立会话并进入同步，不直接发奖、不是登录画面消失的唯一阶段。**原生实测**：后续全量同步后进入大厅。 | [入口](../../crates/dtnext-net/src/server.rs#L982) · [会话](../../crates/dtnext-net/src/state.rs#L282) |
| `/account/syncData` | 登录成功回调 `LoginViewController._LoginServiceSuccess @ 0x1e7dcc0`；有效会话；分片按时间及状态刷新。 | 原生 DTO `platform:PlatformKey`；处理器不读业务 body。→ `result:0,ts,user,pushMessage?,Δ`；`user` 是玩家公开全量，Δ 固定空（不是没有状态），可协商 gzip。 | 加载玩家模型并进大厅；任务、活动数据、各种提示状态可随全量初始化；本包可能附启动提示。**原生实测**：HTTP 200、进入大厅并绑定存档；不证明每一项红点都正确。 | [入口](../../crates/dtnext-net/src/server.rs#L1009) · [分片](../../crates/dtnext-shard/src/lib.rs#L602) · [响应](../../crates/dtnext-shard/src/player/sync.rs#L15) |
| `/account/syncStatus` | 客户端发起状态同步，`SyncServiceController.StartSync @ 0x15e4150` 与回调 `…<StartSync>b__2 @ 0x15e5a00`；原生实测包括进入／返回主页。 | 原生定义 `modules:long`；Rust 不读取。→ `ts,result:{},pushMessage?,Δ`；`result` 声明为模块 ID → JObject 字典，当前固定空。 | 状态差分仍会应用；渠道当前可携活动状态和 `act55side` 投递，不能凭 HTTP 200 或空 `result` 判定每模块已刷新。**原生实测**：从启动到导航可同步；字段缺口见下。 | [入口](../../crates/dtnext-net/src/server.rs#L1022) · [分片](../../crates/dtnext-shard/src/lib.rs#L718) · [响应](../../crates/dtnext-shard/src/player/sync.rs#L224) |
| `/account/syncPushMessage` | 原生空闲探针 `Torappu.Network.IdelPeriodGameServerProbe._OnIdelIntervalEnd @ 0x2cc7540`；需有效会话。 | 无已确认原生业务字段；Rust 不读取 body。→ `now,next=now+60,pushMessage?,Δ`。 | 静默轮询；有事件才按消息 `path` 派发、按 Δ 更新状态，空包不产生奖励提示。**原生实测**：空闲连续三次 200 未打断页面；不同消息的演出不在这条健康检查证明范围。 | [入口](../../crates/dtnext-net/src/server.rs#L1034) · [分片](../../crates/dtnext-shard/src/lib.rs#L918) · [响应](../../crates/dtnext-shard/src/player/sync.rs#L232) |

## 通用任务领奖（6 条）

从同一批次的任务状态和进度判定：当前普通任务 `state=2` 是活动中，不表示进度已满；领取还查解锁、进度、适用活动／周期，成功写 `state=3`。无效 JSON／必填缺失与一个合法但不可领的任务 ID 不同：后者往往是 200 + 空增量。历史、活动、主线／支线的实际可领范围由任务配置和分区决定，没有专门的 `/mission/archive` 或 `/mission/campaign` 路由。C# `MissionState` 省略命名空间 `Torappu.UI.Mission`。本批没有再操作真实账户。

| 路由 | 触发／门槛 | 请求 → 响应 | UI／证据 | Rust |
| --- | --- | --- | --- | --- |
| `/mission/confirmMission` | 点领一条任务；日常、周常、普通引导及特殊干员等共享入口。按当前任务及分支验证。 | `missionId:string` → **仅 Δ**。 | 常规日常／周常先入任务点，档位提示须由独立兑换流程触发；非周期任务可能直接入账，不能以没 `items` 判没发。 `SendConfirmMissionRequest @ 0x1ded790`，另有 `_SendSoCharSingleRequest @ 0x1def180`。**原生实测**：确认状态 3；旧版存在金币到账但未弹提示，见下。 | [入口](../../crates/dtnext-net/src/server.rs#L5650) · [封包](../../crates/dtnext-shard/src/player/progression.rs#L21) · [规则](../../crates/dtnext-rules/src/progression/mission.rs#L4498) |
| `/mission/autoConfirmMissions` | 任务列表按类型一键领取；`type` 按存档任务桶（如 `DAILY`、`WEEKLY`、`GUIDE`）；逐个检查，只确认可领项，周期达标档位仍可在本事务兑换。 | `type:string` → `items[],Δ`。 | `items` 可给本次获得提示，Δ 更新任务／点数／资产，没可领项则无物品。 `SendAutoConfirmMissionsRequest @ 0x1ded250`。**原生实测**：日常出现 500 龙门币提示、GUIDE 实际到账。 | [入口](../../crates/dtnext-net/src/server.rs#L5682) · [封包](../../crates/dtnext-shard/src/player/progression.rs#L80) · [规则](../../crates/dtnext-rules/src/progression/mission.rs#L4569) |
| `/mission/confirmMissionList` | 指定数组里的任务批领；逐项检查，重复、未知 ID 或失败项不挡其余合法项。具体原生页面按钮未定位。 | `missionIds?:string[]`（缺省为空）→ `items[],Δ`。 | 原生网络层已用兼容形状 DTO 解析、实得基础作战记录，非已查明同名原生 C# DTO／专用弹窗。**原生实测**（呼叫、模型和奖励）；无精确路径 RVA。 | [入口](../../crates/dtnext-net/src/server.rs#L5666) · [封包](../../crates/dtnext-shard/src/player/progression.rs#L50) · [规则](../../crates/dtnext-rules/src/progression/mission.rs#L4531) |
| `/mission/confirmMissionGroup` | 领任务组奖励；组已解锁、在允许窗口、普通组成员都已领取且组未领；特殊干员组另有专用判断。 | `missionGroupId:string` → `items[],Δ`，`items` 为任务组奖励项模型，支持 `charGet`。 | 组标记 0→1；原生验证了组凭证及干员奖励结构（包括重复干员的实例、潜能道具／凭证）。 `SendConfirmMissionGroupRequest @ 0x1ded4f0`、`SendConfirmSOCharMissionGroupRequest @ 0x1deda20`。**原生实测**（引导组；特殊干员分支仅静态）。 | [入口](../../crates/dtnext-net/src/server.rs#L5698) · [封包](../../crates/dtnext-shard/src/player/progression.rs#L113) · [规则](../../crates/dtnext-rules/src/progression/mission.rs#L4615) |
| `/mission/confirmMultiGroupMissionList` | 模板任务页批量确认；先处理任务 ID，再逐组处理兼容 ID，逐项校验；既有原生证据确认的是 `missionIds`。 | `missionIds?:string[],missionGroupIds?:string[]`（两者缺省为空）→ `items[],Δ`，当前 `items` 包含同次发放的任务和兼容组奖励。 | 历史 PC 确认任务列表分支的模板 DTO 解码、任务状态和奖励到账；兼容组回执已通过 V080 隔离 HTTP 复验，当前 PC 的发送和奖励弹窗未复验。 | [入口](../../crates/dtnext-net/src/server.rs#L5714) · [封包](../../crates/dtnext-shard/src/player/progression.rs#L147) · [规则](../../crates/dtnext-rules/src/progression/mission.rs#L4705) |
| `/mission/exchangeMissionRewards` | 客户端发起兑换日常／周常点数档位；目标必须属于当期、未领、点数足够；旧 ID、点数不足、重复无真实发奖。 | `targetRewardsId:string` → **仅 Δ**。 | 扣点、亮已领取档位、入账；奖励提示由客户端档位流程消费，不能靠添加任意 `items` 修好。 `SendExchangeMissionRewardsRequest @ 0x1dedcc0`。**原生实测**：已领不重复；周常扣 2 点并得赤金 +10，现行松耦合单领→兑换的提示还缺复测。 | [入口](../../crates/dtnext-net/src/server.rs#L5734) · [封包](../../crates/dtnext-shard/src/player/progression.rs#L184) · [规则](../../crates/dtnext-rules/src/progression/mission.rs#L4741) |

## 分享任务（1 条）

| 路由 | 触发／门槛 | 请求 → 响应 | UI／证据 | Rust |
| --- | --- | --- | --- | --- |
| `/share/confirmShareMission` | 跨 App 分享页确认分享任务。需要已配置的 `shareMissionId`、活动窗口内、满足配置上限；未知条件模板不当作无条件发奖。 | `shareMissionId:string` → `items[],Δ`；按配置更新 `share.shareMissions[id].counter`。 | 现行已读配置为无限计数且无奖励，空 `items` 正常，不能据此修成发奖，也不代表外部分享真完成。 `Torappu.UI.CrossAppShare.CrossAppSharePage._ConfirmCrossAppShareMission @ 0x2437320`。**原生静态**，未外发、未重新实测。 | [入口](../../crates/dtnext-net/src/server.rs#L2593) · [分片](../../crates/dtnext-shard/src/lib.rs#L2149) · [规则](../../crates/dtnext-rules/src/account/share.rs#L11) |

## 实现问题与下一次取证

1. **已复现的旧单领提示缺失，修复后待原生闭环。** 旧客户端操作 `daily_7101` 时，在只返回 Δ 的 `confirmMission` 中自动兑换 `reward_daily_692`，500 龙门币直接入账，绕过档位领取提示。当前源码已停掉单领中的自动档位兑换，保留一键领中的 `items` 汇总。隔离 HTTP 已查周常点数、赤金、防重；还应在同一份临时存档抓「单任务确认→档位兑换」两个请求与提示、同槽状态，区别「只涨点」「到账无弹窗」和「没到账」。见[原生任务领取记录](pc-client-routes-2026-11-28.md#任务领取)、[任务／勋章专项](mission-medal-2026-11-17.md)。
2. **当前可定位的同步契约缺口：`syncStatus.modules` 未消费，`result` 恒空。** 接收名义上为模块位掩码，实际上不校验、不转发；每次按同一套分片刷新并回空模块映射，虽另有 Δ，不能证明它能替代索引模块回调。优先抓同一 PC 页切换前后的 `modules` 值、官服模块键和 Rust Δ 的对应关系，再决定补哪几位，不能盲填所有模块或把空映射说成整条空响应。入口和封包见账号表；[旧空响应核对](empty-responses-2026-11-30.md)。
3. **旧版兼容分支的回执缺口（已修复）。** 旧路径可能发放组奖励但不列入批量 `items`；现行路径合并同次实际发放的 `RewardItemModel`，不会二次发奖。2026-12-10 用 V080 `guide_g_1` 在隔离服对照：单领的组回执为寻访凭证 ×1，混合批领同时返回基础作战记录 ×5 和寻访凭证 ×1；两者持久化状态一致、重试不再发。当前 PC 的批量奖励弹窗仍待复验。见[当前入口](../../crates/dtnext-net/src/server/handlers/progression.rs#L580)与[回包](../../crates/dtnext-shard/src/player/progression.rs#L147)。
4. **静态待验证：跨周期未刷新即可领旧周常。** `confirm_one_version` 明确锁当前日常组、特勤周任务，却没有在普通 `WEEKLY` 分支查玩家周期锚；三个通用领取入口直接调用规则，没有先运行登录周期重置。若玩家跨周仍保留旧已达标节点，先请求领奖再同步，需查是否会发旧奖励、把旧点数计进新周期，或被后续 reset 清掉。这是代码路径假设，不算已复现；用隔离时钟分别测试「跨周直接单领／批领／档位兑换」与「先同步再操作」，再决定将周期刷新放入领取事务还是拒绝过期锚。
5. **活动红点的定位不能只看 HTTP 200 或是否收到 PushMessage。** 先确定页面、`activityId`、任务 ID／组 ID 与时间窗；同步前后对比该任务的 `mission.missions`、组领取标记和对应 `activity` 分区的启用／可领状态；另记录相关推送类型。已见普通任务状态 2 可尚未达标，不能只以数字 2 判断红点应亮；本批未复现某一个具名活动红点，应在原生 UI 核对具体红点读取分区及角标消失前后状态。可从 [活动任务专题](../research/activity-mission-spec.md) 和[状态同步具体刷新路径](../../crates/dtnext-shard/src/lib.rs#L718)继续追。

### 累积修复后核对

- 六条通用领奖路由先在候选状态刷新日／周周期，再领奖或兑换；会话时间不变。刷新、有效任务奖励和领取标记合在同一次已校验的分区日志提交。旧 WAL 的任务语义不改。隔离 HTTP 在**尚未调用同步**的旧周存档上分别尝试单领、列表和兑换，三个请求均先刷新周任务，没有用旧积分发奖；构建通过。
- 批量兼容输入 `missionGroupIds` 直接使用同一次组发货生成的 `RewardItemModel`，不调用第二次发货。PC 类型契约中的 `MissionGroupRewards` 与 `RewardItemModel` 具有相同四个字段（`id/type/count/charGet`）；原生 `missionIds` 的结构不变。隔离 HTTP 验证 `guide_g_1` 领取有实际物品回执，重试及重启后不再次发放。未重拍原生物品窗口。
- `syncStatus.modules/paramDict` 的模块回执尚无实际字段样例，不填猜测的 `result`。没有具名活动红点样例，不按 200 或 PushMessage 批量改角标。
