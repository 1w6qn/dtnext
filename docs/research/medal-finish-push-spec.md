# 勋章完成事件 medalFinish 推送可行性调研

> 任务：task-52（round 131）。范围：只读调研，不改产品代码。
> 项目：D:/develop/DoctorateNext（Rust 版明日方舟私服）。
> 证据分级：【读码】= 反编译客户端/本仓源码直读；【统计】= 脚本计数；【文档】= 本仓既有文档/参考资料；【推断】= 由证据推导；【未验证】= 无直接证据；【查无】= 检索后没有。
> 日期：2026-11-11。
>
> 2026-12-04 实现更新：下文 op210 的调用点反映调研时的代码。现行普通关卡将勋章与战斗结果一起写入分区，剿灭和悖论模拟继续使用独立勋章事件。见[持久化设计](../design.md#8-持久化日志即事实)。

## 0. 结论（TL;DR）

1. **推送信封可行，且成本低。** `pushMessage` 是客户端 `PlayerDeltaResponse` / `PlayerInitResponse` 的基类字段；battleFinish 结算路径显式读取并派发它；本仓契约生成器对 response_layout 是通用的，任意端点加一个 `push_message` 字段即可生成编码参数，**不需要改 contract-gen 代码**。
2. **"官服在每次勋章完成事件都推 medalFinish" 目前没有真机证据。** 手头的三个来源互相冲突：
   - 客户端能力：任意勋章 id 都能弹 toast（不需要奖励组）；
   - 官方 Lua 参考（实为本项目自有移植）：只对 `rewardPending` 推，即只对带 `medalRewardGroup` 的 2 枚招募徽章推；
   - Express 参考：rewardMedal 推、80 枚集齐章无条件推、addonStory/unlock 推。
   - 本仓现状已经同时在用两套口径：syncData 回算只推奖励组（slice116），addonStory 却推 396 枚无奖励组的 `CharStoryUnlock` 徽章（slice119 附近实现）。这说明"只推奖励组"不是客户端硬约束，只是某个参考实现的口径。
3. **建议分阶段：**
   - **Phase 1（低风险、可立即做）**：只给带奖励组的 2 枚招募徽章（`medal_player_recruitcount_03` / `_05`）在完成事件端点 `/gacha/finishNormalGacha` 即时推；保留 syncData 回算兜底（fts 已写则不会重复推）。
   - **Phase 2（覆盖主要战斗族）**：5 个已经能拿到"本场新达成勋章 id"的 battleFinish 端点直接推（rules 侧零额外判定）。
   - **Phase 3（可选）**：制造/签到/技能升级等计数器模板改为事件内定向结算后再推；mission/活动商店/登录回算族保留 syncData 补推。
4. **主要成本不在推送信封，在"事件侧完成判定 + 去重 + WAL/断连语义"**：招募/制造/签到目前只 `bump_counter`，完成判定仍只在 syncData 的 `refresh_medals` 里发生。

## 1. 客户端是否支持任意响应携带 pushMessage

### 1.1 基类链（已证实）

- `Torappu/IPlayerPushMsgResponse.cs:7-12`：接口，唯一成员 `List<PlayerPushMessage> AchievePushMessages()`。
- `Torappu/PlayerDeltaResponse.cs:8-32`：`abstract class PlayerDeltaResponse : IPlayerPushMsgResponse`；字段 `[JsonProperty("playerDataDelta")] PlayerDataDelta`、`[JsonProperty("pushMessage")] List<PlayerPushMessage> pushMessage`（初始化为 new List），并实现 `AchievePushMessages`。
- `Torappu/PlayerInitResponse.cs:9-32`：`abstract class PlayerInitResponse : IPlayerPushMsgResponse`；`user: JObject` + 同样的 `pushMessage`。`SyncDataResponse.cs:7-24 : PlayerInitResponse { int result; long ts; }`。
- `Torappu/PlayerPushMessage.cs:9-18`：`{ string path; JObject payload; }`，常量 `PUSH_MSG_FIELD="pushMessage"`。
- 全仓统计：549 个类声明继承 `PlayerDeltaResponse`（`docs/research/04-client-protocol.md:55,127`【文档/统计】）。
- 非 `PlayerDeltaResponse` 响应的兜底：`PlayerDataRequestHandler.cs:54-99` 定义 `ExtraPushMsgContainer`，`:354-377 _CreateRespMeta` 在响应类型不是 `IPlayerPushMsgResponse` 且原始文本含 `"pushMessage"` 时解析进 `PlayerResponseMeta.extraPushMsg`；但全 C# 搜 `extraPushMsg` 只有声明，`_ProcessPlayerData` 反编译失败 ⇒ 兜底是否真正应用【未验证】。目标端点全部是 `PlayerDeltaResponse` 子类，不依赖它。

### 1.2 battleFinish 路径显式消费（已证实，最重要的可行性证据）

- `Torappu.UI.BattleFinish/BattleFinishIndexState.cs:214-221`（OnResume）与 `:310-317`（_PreprocessOnBattleFinishResponse）都调用 `UIPushMessageHandler.BattleFinish_NotifyPushMessage(commonFinishBattleResponse.pushMessage / response.pushMessage)`。
- `Torappu.UI/UIPushMessageHandler.cs:417-428 BattleFinish_NotifyPushMessage` 与 `:402-413 UISender_NotifyPushMessages` 最终都进入同一个 `:432-450 _NotifyPushMessage`（按 path 聚合到 `s_reduceMap`，`:306`），没有"仅战斗结束特殊处理"的差异。
- 因此 **battleFinish 响应中的 pushMessage 与普通响应走完全相同的客户端派发链路**。【读码】

### 1.3 12 个 battleFinish 端点的真实响应类（已逐个核对）

客户端真实类名与契约内部名不同，不能按契约名判断。真实类全部继承 `CommonFinishBattleResponse`（`: PlayerDeltaResponse`）或 `DefaultFinishBattleResponse`（`: CommonFinishBattleResponse`）：

- `Torappu/FinishBattleServiceConfig.cs:8`：泛型约束 `where TResponse : CommonFinishBattleResponse`，所有注册的 finish-battle 配置必须满足。
- `Torappu/CommonFinishBattleResponse.cs:10`：`public abstract class CommonFinishBattleResponse : PlayerDeltaResponse, IFinishBattleResult, IAlertResponse`。
- `Torappu/DefaultFinishBattleResponse.cs:8`：`: CommonFinishBattleResponse`。
- 已核实的类（文件 → 基类）：
  - `QuestBattleFinish`：`Torappu.Battle.UI/UIBattleFinishServiceState.cs:120` 直接使用 `DefaultFinishBattleRequest, DefaultFinishBattleResponse` 调 `/quest/battleFinish` ⇒ `DefaultFinishBattleResponse`。
  - `CampaignFinishBattleResponse` → Common；`CrisisV2BattleFinishResponse` → Common；`RuneFinishBattleResponse` → Common；`RecalRuneBattleFinishResponse` → Common；`TrainingCampBattleFinishResponse` → Common；`HandBookAddonStageBattleFinishResponse` → Common。
  - `ClimbTowerBattleFinishResponse` → Default；`Act1FootballBattleFinishResponse` → Default；`ArcadeFinishBattleResponse` → Default；`VecBreakV2OffenseFinishBattleResponse` / `VecBreakV2DefenseFinishBattleResponse` → Default。
  - `ActMultiV3BattleFinishResponse` → 直接 `: PlayerDeltaResponse`（同样支持）。
  ⇒ **12 个 battleFinish 端点全部支持 pushMessage**。【读码】

### 1.4 其它候选事件端点的真实响应类（已核实）

- `FinishNormalGachaResponse.cs:6 : PlayerDeltaResponse`（招募完成，RecruitCount 事件点）。
- `BuildingSettleManufactResponse.cs:6`、`BuildingSettleSaleResponse.cs:6`、`BuildingWorkshopSynthesisResponse.cs:7`、`CheckInResponse.cs:8`：均 `: PlayerDeltaResponse`。
- `UpgradeCharResponse.cs:6`、`UpgradeSkillResponse.cs:6`：`: PlayerDeltaResponse`。
- `AdvancedGachaResponse.cs:6`、`TenAdvancedGachaResponse.cs:6`、`NormalGachaResponse`：`: PlayerDeltaResponse`（部分带 `IGachaResultHolder`）。
- `GetRewardMedalResponse.cs:7`：`class GetRewardMedalResponse : PlayerDeltaResponse`（`items: List<ItemGet>`），即 `/medal/rewardMedal`。
- `/charBuild/addonStory/unlock` 的真实客户端类名未在反编译树中找到同名 `AddonStoryUnlock*` 类（契约名是内部名），但该端点的现有契约已声明 pushMessage 且已有实现；实际类名待定。【未验证】

### 1.5 medalFinish 的消费端（已证实）

- `Torappu.UI/UIPushMsgPath.cs:9`：`public const string MEDAL_FINISH = "medalFinish"`，在 131 条 path 白名单内。
- `Torappu.UI/MedalToastTrigger.cs:76`：`public static void HandleMessage(List<MedalPushMsgPayload> msgList)`。
- `Torappu.UI/MedalPushMsgPayload.cs:7-12`：`public struct MedalPushMsgPayload { public List<string> idList; }`（`dump.cs:720438-720442` 同）。
- `MedalToastTrigger.cs:84-99`：对 idList 逐个 `MedalDB.GetMedalDataById(id)`，取到就加进 toast 队列 ⇒ **任意勋章 id 都能弹**，不要求有奖励组；无展示字段的白名单限制（除 path 本身）。【读码】
- 注册点：C# 侧没有 `medalFinish` 的静态注册（全 C# 只有 `UIPushMsgPath.MEDAL_FINISH` 常量）；`UIPushMessageHandler.cs:355-386 _EnsureHandlers` 会注册静态 `s_handlers` 以及 `GetLuaHandlersToRegister`（`:294`，`LuaHandlerGenerator`，`:86-99 MsgLuaHandler`）提供的 Lua handler ⇒ `medalFinish` 的注册在 Lua 侧，反编译 C# 中不可见。【推断/未验证】

**本节结论：客户端不存在"哪些响应可以推"的限制；只要 path 在白名单、payload 形状是 `{idList:[string]}`，就会进 toast。** 

## 2. 本仓契约/生成器现状与改动成本

### 2.1 现状统计【统计】

- `contracts/endpoints.json`：310 个端点；envelope 分布 `delta=281`、`plain=28`、`init=1`；带 `response_layout` 的 259 个；`crates/dtnext-contract/src/generated.rs` 的 `RESPONSE_COUNT=259`。
- 全表只有 2 个端点声明 `pushMessage`：
  - `/medal/rewardMedal`：`contracts/endpoints.json:6264-6282`，字段 `push_message`（wire `pushMessage`）在 `:6272-6276`；生成体 `generated.rs:8533-8537 medal_reward_medal_body(items, push_message, delta)`。
  - `/charBuild/addonStory/unlock`：`:6835-6854`，字段在 `:6843-6847`；生成体 `generated.rs:7975-7979 char_build_addon_story_unlock_body(rewards, push_message, delta)`。
- `/account/syncData` 没有 layout（envelope=init），本仓在 `crates/dtnext-shard/src/lib.rs:16937-16944` 手工在 `user` 之后拼 `pushMessage`。
- 12 个 battleFinish 端点、gacha、building、checkIn 等全部**未**声明 pushMessage（均为 0）。

### 2.2 生成器行为（已证实，改动成本低）

- `tools/contract-gen/src/main.rs:1739-1797 render_responses`：对每个有 layout 的端点，layout 里**每个 field 变成一个函数参数**（delta 特判为 `delta`，其余用 `name`），按顺序拼 JSON。加 `push_message` 只需在 layout 里加一条：
  ```json
  { "name": "push_message", "wire": "pushMessage", "kind": "json", "source": "compat" }
  ```
- `check_response_layout`（`main.rs:1133-1192`）只校验 `source=client` 的字段；`source=compat` 的 push_message 不需要 type-map 条目（现有两条先例即如此）。
- 契约计数不变：端点数/服务码数/覆盖数/type mapping 数都不受影响，`cargo xtask contract --check` 应通过；生成的 `*_body` 函数多一个 `&[u8]` 参数，**每个 Shard 调用点要补一个 push 字节参数**。
- 改动点数量（当前代码）：
  - 12 个 battleFinish 端点共 **18 个** `*_battle_finish_body` 调用点（含 shell/重复分支：`lib.rs:6841, 7588, 7846, 8593, 8614, 8761, 8782, 8927, 8948, 9087, 9235, 9241, 9329, 9354, 9719, 9743, 9844` 等）。
  - `/gacha/finishNormalGacha`：1 处 `lib.rs:6371`；`/building/settleManufacture`：1 处 `:17144`；`/building/workshopSynthesis`：1 处 `:17172`；`/user/checkIn`：1 处 `:18418`。
  - 若 Phase 1 只做招募：1 条契约字段 + 重新生成 + 1 个调用点。
- 附注：`/trainingGround/battleFinish` 契约 `envelope=plain`，但 layout 含 `playerDataDelta`、客户端类实际是 `TrainingCampBattleFinishResponse : CommonFinishBattleResponse` ⇒ 契约 envelope 元数据陈旧/不一致；加 push 时应顺手修正（不影响生成逻辑，仅元数据）。

## 3. 事件点 × 勋章模板族矩阵

内容包 `medal_table.json` 共 1679 枚，模板族分布见 `tmp/slice-medal-push/NOTES.md`（CharStoryUnlock=396、PassStageSome=205、空模板集齐章=80、PassTower=59、GotCharsBeforeTime=57、MissionCompleteSome=54、RecruitCount=12、JoinGameDays=8、TotalCheckinCount=3、BuildingManufactureProductTimes=5、BuildingWorkshopSynthesisGroupByID=4 等）。仅 2 枚带 `medalRewardGroup`：`medal_player_recruitcount_03`（RecruitCount, 300 次）、`medal_player_recruitcount_05`（RecruitCount, 1000 次）——两者都在 `/gacha/finishNormalGacha` 完成。【统计/读码】

| 事件端点（handler） | 客户端响应类基类 | 支持 push | 该端点可完成的勋章族 | 事件内是否已有"本轮新达成"数据 | 阻塞点 |
|---|---|---|---|---|---|
| /quest/battleFinish | DefaultFinishBattleResponse | 是 | PassStageSome / PassStageKilled / SimpleCount* / CharFavor 等 | 是：`outcome.medals`（`lib.rs:8740 log_battle_medals`） | 无（契约加 push 即可） |
| /campaignV2/battleFinish | CampaignFinishBattleResponse : Common | 是 | CampaignsComplete / PassStage* | 是：`lib.rs:8572` | 同上 |
| /charBuild/addonStage/battleFinish | HandBookAddonStageBattleFinishResponse : Common | 是 | 手册/悖论相关 PassStage* | 是：`lib.rs:8906` | 同上 |
| /rune/battleFinish | RuneFinishBattleResponse : Common | 是 | PassStageSome / 活动族 | 是：`lib.rs:9309` | 同上 |
| /activity/vecBreakV2/battleFinish | VecBreakV2OffenseFinishBattleResponse : Default | 是 | 活动族标记 | 是：`lib.rs:9697` | 同上 |
| /crisis/battleFinish | CrisisV1BattleFinishResponse : Common | 是 | CrisisStageScoreSome 等 | **否**（未调用 record_battle_stats） | 需先确认/接勋章结算 |
| /crisisV2/battleFinish | CrisisV2BattleFinishResponse : Common | 是 | CrisisV2* | 否 | 同上 |
| /tower/battleFinish | ClimbTowerBattleFinishResponse : Default | 是 | PassTower | 否 | 同上 |
| /recalRune/battleFinish | RecalRuneBattleFinishResponse : Common | 是 | RecalRuneStageScoreSome | 否 | 同上 |
| /trainingGround/battleFinish | TrainingCampBattleFinishResponse : Common | 是 | 训练场相关 | 否 | 契约 envelope 需修正 |
| /activity/football/battleFinish | Act1FootballBattleFinishResponse : Default | 是 | 活动族 | 否 | 需接勋章结算 |
| /activity/arcade/battleFinish | ArcadeFinishBattleResponse : Default | 是 | 活动族 | 否 | 同上 |
| /gacha/finishNormalGacha | FinishNormalGachaResponse : PlayerDeltaResponse | 是 | RecruitCount（含 2 枚奖励组章） | 仅 "count 已 bump"，未判完成（rules/recruit.rs:681） | 需事件内定向结算 RecruitCount |
| /gacha/advancedGacha、tenAdvancedGacha、normalGacha | 均 : PlayerDeltaResponse | 是 | CharNum / GotCharsBeforeTime / GotItemBeforeTime / CharPotential | 否（进度由 refresh 回算） | 事件内判定成本高 |
| /building/settleManufacture | BuildingSettleManufactResponse : PlayerDeltaResponse | 是 | BuildingManufactureProductTimes | 仅 bump（rules/manufacture.rs:345） | 需定向结算 |
| /building/workshopSynthesis | BuildingWorkshopSynthesisResponse : PlayerDeltaResponse | 是 | BuildingWorkshopSynthesisGroupByID | 仅 bump（rules/workshop_synth.rs:1399） | 需定向结算 |
| /building/settleSale | BuildingSettleSaleResponse : PlayerDeltaResponse | 是 | BuildingRecycleProductCount（待核） | 未知 | 需核对模板 |
| /user/checkIn | CheckInResponse : PlayerDeltaResponse | 是 | TotalCheckinCount | 仅 bump（lib.rs:18412） | 需定向结算 |
| /charBuild/upgradeChar / upgradeSkill / upgradeCharLevelMaxUseItem | 均 : PlayerDeltaResponse | 是 | CharEvolveCount / CharSkillCount / CharSkillSpecCount | 否 | 需事件内判定 |
| /charBuild/addonStory/unlock | 未定位到真实类名 | **已实现 push** | CharStoryUnlock（396 枚） | 是（规则返回 medal id） | 无 |
| /medal/rewardMedal | GetRewardMedalResponse : PlayerDeltaResponse | **已实现 push** | 领取（非完成） | 是 | 无 |
| /account/syncData | SyncDataResponse : PlayerInitResponse | **已实现 push** | JoinGameDays、集齐章、所有回算模板 | 是（`refresh.finished_ids`） | 无（现有） |

说明：
- battleFinish 端点中只有 5 个在 shard 里调用了 `log_battle_medals`（`lib.rs:8572/8740/8906/9309/9697`），这 5 个能直接拿到 `outcome.medals`；其余 7 个的规则内核没有返回勋章达成列表，事件推之前要先让规则侧产出。
- 80 枚空 Template 集齐章的完成事件 = "最后一张前置章首次达成"的那个端点；若该端点在事件内不结算集齐章，则仍要等下一次 syncData（现有 `dnExt.medal.pendingFinished` + refresh 第二轮机制，`crates/dtnext-rules/src/progression/medal_progress.rs:80/:1644/:1758`）。
- mission（54 枚）、PlayerLevel（3 枚）、JoinGameDays（8 枚）等完成点分散或只在登录回算，建议保留 syncData 补推。

## 4. 官方/参考实现口径对照（证据分级）

### 4.1 官方 Lua 参考（D:/develop/dts-perf-base-r2/lua/server/rules/medal.lua）

- 只实现 `JoinGameDays` 一个模板（`TEMPLATE="JoinGameDays"`，`:34`）；只在该模板首次达标时写 `fts`（`:139-141`），且**只在该勋章 `medalRewardGroup` 非空时**把 id 加入 `rewardPending`（`:148-152`）。
- `Medal.PushCompleted`（`:173-178`）只排空 `rewardPending`：`server:PushMessage("medalFinish",{ idList = pending })`；注释 `:162-171` 称与 Express 一致——"medalFinish 只写在 rewardMedal 里、rewardMedal 只在有 `medalRewardGroup` 时调用"。
- 调用点：`lua/server/rules/account.lua:49-75` 的 `/account/syncData`：`:68 medal.JoinGameDays(ctx,{ts})` → `:69 medal.PushCompleted(ctx.server, minfo)` → 返回 `{result,ts,user}`。**全仓未找到其它 `PushCompleted` 调用点**【统计】。
- 推送附着：`lua/server/init.lua:400-491`，`:425-426` 注释"pushMessage 必须在编码之前挂上"，`:482-491 _AttachPush` 把请求级 `self._push` drain 后合并进 `res.pushMessage`，**不区响应类型**；`:662 Server:PushMessage(path,payload)`。
- 证据级别：**这是本项目的自有移植，不是官方语义来源**（`docs/research/activity-medal-spec.md:183` 已明确）；其"只推 rewardPending"是观察/推断，不是抓包实证。

### 4.2 Express TS 参考（D:/develop/DoctorateTs/app 与 D:/develop/dts-perf-base-r2/app）

- `app/game/kernel/player-data-manager.ts:147-153` 维护 `_pushMessages`；`:247-260 get delta`：`base={playerDataDelta}`，队列非空时 `base.pushMessage=队列` 并清空 → **所有用 `player.delta` 的端点都会带出队列里的推送**；`:274-276 pushMessage(path,payload)`。
- `app/game/modules/medal/medal.ts:102-149 rewardMedal`：发奖后 `:147 this._player.pushMessage("medalFinish",{idList:[args.medalId]})`（注释"随本次响应下发"）。
- `medal.ts:157-173 onMedalComplete`：先 `_settleCollectionMedals()`，若有 `medalRewardGroup` 再走 rewardMedal。
- `medal.ts:183-222 _settleCollectionMedals`：无 template 且 `preMedalIdList` 非空的集齐章，前置全部达成且自身 `fts<=0` ⇒ 写 `fts=now`、markDirty、**无条件 pushMessage("medalFinish",{idList:[m.medalId]})**（`:214`）。
- `app/game/modules/character/routes.ts:288-300`：`/charBuild/addonStory/unlock` 返回 `{rewards:null, pushMessage:[{path:"medalFinish",payload:{idList:[medalId]}}], ...player.delta}`；注释"对齐官服响应"。
- `character/charBuild.ts:213-228`：注释"勋章完成推送消息（对齐官服 addonStory/unlock 响应的 pushMessage[0]）"；pushMessage 用通用 `RoguelikePushMessage[]`。

### 4.3 本仓现状

- slice116：`refresh_medals` 只对带奖励组的章收集 `finished_ids`，syncData 响应在 user 后追加 `medalFinish`；带推送响应不写 body cache；WAL 重放不重推（[勋章审计](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/route-audit-2026-11.md#L415-L421)）。
- rewardMedal：`medal_reward_response` 在领取生效时推（`lib.rs:18330-18363`，契约字段先例）。
- addonStory：`addon_story_unlock_response` 解锁返回 medal 时推（`lib.rs:18593-18627`）。
- ⇒ **本仓同时存在"只推奖励组"（syncData）与"无奖励组也推"（addonStory）两种口径**；这不是新引入的矛盾，而是既有实现。

### 4.4 官方真机抓包

- **查无。** `docs/audit/mission.md:195` 与 `docs/research/activity-medal-spec.md:228` 都标注"缺少真机抓包直接证据"。当期性能记录只列出"syncData 的 pushMessage 只有 serverNotice"之类观察（[当期实测](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/2026-11-04-m2-building-sync.md#L6203)）。

**口径结论：**
- 客户端能力层面：任意事件响应都可以携带 `medalFinish`（已证实）。
- 官方语义层面："只推 rewardPending" vs "所有首次达成" 无一手证据；Lua 是自有移植，Express 自称对齐官服但也没附抓包。
- 因此 spec 的推荐必须把"与官服一致"标注为【未验证】，实现上先做可验证、低风险的部分。

## 5. 推荐方案（分阶段）

### Phase 1：招募奖励组章的事件推（低风险，建议先做）

- 范围：`medal_player_recruitcount_03`（300 次）、`_05`（1000 次），内容包中仅有的两枚带 `medalRewardGroup` 的章。
- 事件点：`/gacha/finishNormalGacha`（`recruit_finish`，`lib.rs:6318-6378`；规则 `finish_normal_gacha` 在 `rules/recruit.rs:635-683`，`:681 record_recruit` 只 bump 计数器）。
- 实现要点：
  1. rules 侧新增"事件内定向结算 RecruitCount"（读计数→对 12 枚 RecruitCount 章中 `fts<=0` 且达标者写 `fts=now`、记入返回值；仅奖励组章进 push 列表）。可复用现有 refresh 的计数器判定逻辑，不要整轮 refresh。
  2. shard 在 `recruit_finish` 中把返回值与 `outcome.char_get` 一起组装；契约给 `/gacha/finishNormalGacha` 加 `push_message` 字段；生成体调用点补 push bytes（`lib.rs:6371`）。
  3. WAL：op115 已记录 `slotId/charId/filterTags/tags`，重放时 `finish_normal_gacha` 会再次 `record_recruit`，但重放不推；状态回填与 live 一致（现有模式）。
  4. syncData 的 refresh 仍保留：fts 已写则不会识别为"首次点亮"，不会重复推。
- 覆盖：2 枚；客户端效果 = 招募累计达标瞬间弹章（与官方"完成即弹"的期望一致）。
- 契约/质量门：310/348/309/348 不变；`cargo xtask contract --check` 通过；无 tests。

### Phase 2：battleFinish 的 5 个已有达成列表端点事件推（推荐，改动小）

- 范围：`/quest/battleFinish`、`/campaignV2/battleFinish`、`/charBuild/addonStage/battleFinish`、`/rune/battleFinish`、`/activity/vecBreakV2/battleFinish`。
- 依据：这 5 个 handler 已经拿到 `outcome.medals`（本场首次达成 id），并且 `log_battle_medals` 已经把它们写 WAL（op210），推送只是把同一列表塞进响应；不需要新增完成判定。
- 契约：5 个端点各加 `push_message` 字段；生成体 5 组调用点补参数（含 shell 分支的调用点要传空数组）。
- 集齐章：若希望"最后一张前置章在战斗中点亮时同响应弹集齐章"，需要在事件内调用集齐章结算（复用 refresh 第二轮、输入=本场新达成 ∪ pending）；否则接受集齐章下次 syncData 补推。建议 Phase 2 先不做集齐章同响应，减少 WAL/去重复杂度。
- 其余 7 个 battleFinish 端点：先由规则侧补齐"本场新达成"返回值（或确认它们不产生勋章），再按同模式加；不要在没有数据源时硬推。

### Phase 3：其它计数器/养成模板（可选）

- building（制造/合成/回收）、checkIn、upgradeChar/upgradeSkill、gacha 抽卡族、activity shop：需要"事件内定向结算对应模板"的规则改造，成本中等；可逐族推进。
- mission / PlayerLevel / JoinGameDays / 集齐章：完成点分散或登录回算，保留 syncData 补推。
- 若官方最终证明只对奖励组推，则 Phase 2/3 的超集推送需要回退；因此 Phase 1 先用最小口径做真机对照。

## 6. WAL / 推送一致性（实现必须遵守）

1. **先状态与 WAL，后响应**：现有事件 handler 都是先改状态/写 WAL、再组装 body；推送只能在组装响应时加，不能在状态未落档前发。
2. **WAL 重放不推送**：`lib.rs:11442-11452` 已有先例（replay syncData 只回填、不推 `medalFinish`，注释"崩溃重试会重复弹窗，且可能无人接收"）。新增事件 op 的重放分支必须同样跳过 push；已有 op115/197/… 的重放路径也不推。
3. **断连即丢提示，状态不丢**：live 响应丢失时 toast 丢失，但 fts 已落档；由于 refresh 只对"首次点亮"推，丢失的提示不会在下次 syncData 补发——这是既有 slice116 已记录的风险（`docs/design.md:1659`），事件推不会改善也不会恶化，需文档化。
4. **带 push 的响应不得进 body cache**：当前只有 syncData 有 `self.cache`（`lib.rs:16864/16911/16965-16974`）和 building sync 有 `building_cache`（`:17098`）；12 个 battleFinish、gacha、building settle、checkIn 均无 body cache，天然满足。若未来给事件端点加缓存，必须把"本响应有无 push"纳入缓存判定。
5. **去重**：同一事件只推一次，条件 = 本轮确实"首次写 fts"；不能按"勋章已达成"推（会每次请求都弹）。多枚勋章同一响应可合并为一个 `medalFinish` 的 idList（与现有 `sync_data_response` 行为一致）。
6. **幂等/重试**：事件端点的 seqnum 串行由网络层保证；不要为推送新增独立队列（参考实现的队列是进程内瞬态，重启即丢；本仓直接拼响应更稳）。

## 7. 验证方案

### 7.1 服务端探针（若进入实现轮）

建议目录 `tmp/slice-medal-push/probe.mjs`，复用 `tmp/slice-medal6/probe.mjs` 的起服/SSE/HTTP/SIGKILL 模式；重点断言：

1. **Phase 1 招募**：种存档招募槽位 `realFinishTs` 已过、`medal_player_recruitcount_03` 未达成且计数器=299 → 调 `/gacha/finishNormalGacha`，断言响应含 `pushMessage=[{path:"medalFinish",payload:{idList:["medal_player_recruitcount_03"]}}]`、`medal.medals[..].fts` 写入、`rts` 仍为 -1；第二次同请求无 push。
2. **Phase 1 无完成**：计数未达标 → 响应 `pushMessage` 为空/省略（按实现口径），不误弹。
3. **Phase 2 战斗**：种子存档中某 `PassStageSome` 差一场 → `/quest/battleFinish` 首次响应含本场达成 id；重复相同 battleFinish 无 push；`log_battle_medals` 的 WAL 内容与响应 idList 一致。
4. **WAL/重启**：SIGKILL -9 后重启，重放后状态与重启前一致，`stderr` 空，且重放路径未产生 push（检查日志无推送/客户端响应无 push——重放本身无响应，主要断言状态一致）。
5. **契约**：`cargo xtask contract --check` 仍输出 `up to date (310 endpoints, 348 service codes, 309 covered, 348 type mappings, ...)`。
6. **质量门**：`cargo build --workspace --all-targets` 0 warning；无 `tests`/`#[cfg(test)]`。

### 7.2 真机验证（必须，Phase 1 完成后）

- 用客户端/ MCP 驱动：招募完成瞬间观察是否弹勋章 toast；抓 `/gacha/finishNormalGacha` 响应确认 `pushMessage` 形状；同时对照官服同请求（若能抓）确认是否同样携带 `medalFinish`。
- 若官服不推而客户端也不弹（官方可能用别的刷新入口），需回退 Phase 1 并记录结论。

## 8. 与既有时机差的关系

- 事件推只覆盖"发生事件的那个请求"的端点；登录回算（JoinGameDays、集齐章、mission 等）仍由 syncData 补推，时机差仍在。
- battleFinish 12 个端点中只有 5 个当前有达成列表数据；其余 7 个在规则侧补齐前无法事件推。
- 断连丢提示问题不因事件推而消失。
- 若官方实为"只推奖励组"，Phase 2 会让 80 枚集齐章 + 部分模板产生官服没有的 toast；因此**真机对照是 Phase 2 的前置门槛**。本仓当前 addonStory 的 396 枚无奖励组推送本身就与 slice116 口径冲突，建议在真机验证时一并确认。

## 9. 最终建议

1. **可行**：客户端信封、契约生成、WAL 模式都支持；不建议引入独立推送队列。
2. **先做 Phase 1**（招募 2 枚奖励组章，`/gacha/finishNormalGacha`），成本最小、与现有 reward-group 口径一致、可立即真机对照。
3. **Phase 2 以真机抓包为门槛**：确认官服是否在 battleFinish 等响应推 `medalFinish`；若确认，则 5 个已有 `outcome.medals` 的端点是零判定成本的最佳落点。
4. **Phase 3 不急于做**：计数器模板需要规则侧定向结算，mission/活动商店/抽卡族成本更高，收益（toast 即时性）有限。
5. **spec 未验证项**：官服真实推送时机与范围（无抓包）；medalFinish 的 Lua 注册点；`extraPushMsg` 兜底是否生效；addonStory 真实客户端类名；`/trainingGround/battleFinish` 契约 envelope 陈旧。

## 10. 关键证据索引

| 主题 | 位置 |
|---|---|
| pushMessage 基类字段 | `Assembly-CSharp/Torappu/PlayerDeltaResponse.cs:8-32`；`PlayerInitResponse.cs:9-32` |
| battleFinish 消费 push | `Torappu.UI.BattleFinish/BattleFinishIndexState.cs:214-221,310-317`；`Torappu.UI/UIPushMessageHandler.cs:402-450` |
| 12 个 battleFinish 响应类 | `CommonFinishBattleResponse.cs:10`、`DefaultFinishBattleResponse.cs:8`、`FinishBattleServiceConfig.cs:8` 及各 *BattleFinishResponse.cs |
| 其它事件响应类 | `FinishNormalGachaResponse.cs:6`、`BuildingSettleManufactResponse.cs:6`、`CheckInResponse.cs:8`、`UpgradeCharResponse.cs:6`、`GetRewardMedalResponse.cs:7` 等 |
| medalFinish 消费 | `Torappu.UI/UIPushMsgPath.cs:9`、`MedalToastTrigger.cs:76`、`MedalPushMsgPayload.cs:7-12`；注册：`UIPushMessageHandler.cs:294,355-386`（Lua handler） |
| 契约先例 | `contracts/endpoints.json:6264-6282,6835-6854`；`generated.rs:8533,7975`；生成器 `tools/contract-gen/src/main.rs:1739-1797` |
| 本仓现有推送 | `crates/dtnext-shard/src/lib.rs:16937-16944`（syncData）、`:18330-18363`（rewardMedal）、`:18593-18627`（addonStory） |
| WAL 重放不推 | `crates/dtnext-shard/src/lib.rs:11442-11452` |
| 战斗达成列表 | `crates/dtnext-rules/src/combat/battle.rs:1536-1549`；`crates/dtnext-shard/src/lib.rs:4564-4584`（op210） |
| 官方 Lua 口径 | `D:/develop/dts-perf-base-r2/lua/server/rules/medal.lua:139-178`；`account.lua:49-75`；`lua/server/init.lua:400-491` |
| Express 口径 | `D:/develop/DoctorateTs/app/game/modules/medal/medal.ts:102-222`；`app/game/kernel/player-data-manager.ts:147-260`；`app/game/modules/character/routes.ts:288-300` |
| 既有审计 | `docs/audit/mission.md:195`；[勋章审计](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/route-audit-2026-11.md#L415-L421)；`docs/research/activity-medal-spec.md:16,157,176,183-184,228` |

## 11. 实现清单（待下一轮执行）：Phase 1 招募奖励组章事件推送

> 状态：本轮不实现（lead m02193 决策：另一条线正在改 `crates/dtnext-shard/src/lib.rs`，避免同文件并发写冲突）。本小节只固化清单与验收口径，供下一轮切片直接执行；下列行号以当前 HEAD 为基准，执行前需重新定位。

### 11.1 目标与范围

- 对象：2 枚带 `medalRewardGroup` 的 `RecruitCount` 章——`medal_player_recruitcount_03`（unlockParam `["300"]`、reward groupId `default`、item `voucher_recruitR5_pick2:1`）与 `medal_player_recruitcount_05`（`["1000"]`、同奖励）。
- 事件端点：POST `/gacha/finishNormalGacha`（客户端 `FinishNormalGachaResponse : PlayerDeltaResponse`，已具备 `pushMessage` 字段）。
- 行为：本次 finish 使某枚上述章首次达成（`fts` 由 `<=0` 变 `now`）时，在**同一个响应**里下发 `pushMessage=[{path:"medalFinish",payload:{idList:[medalId]}}]`；只写 `fts`，`val` 形状不变，`rts` 仍为 -1（领奖仍走 `/medal/rewardMedal`）。
- syncData 的现有回算推送保留为兜底：事件侧已写 `fts`，后续 syncData 不会重复推。
- 不在本切片：其余 7 个无达成数据的 battleFinish 端点、集齐章同响应推送（Phase 2）、计数器模板通用定向结算（Phase 3）。

### 11.2 涉及文件与改动点（按写作用域）

1. `crates/dtnext-rules/src/progression/medal_progress.rs`
   - 新增事件内定向结算函数（建议 `pub fn settle_event_counter_medals(state: &mut PlayerState, pkg: &Package, now: i64, template: &str) -> Vec<String>`），只处理指定模板族：读基线 + 计数器，对 `fts <= 0 && progress >= target` 的章写 `fts = now` 并返回 id；不跑整轮 `refresh_medals`、不改其它 37 模板族判定、不动 `reward_medal`。
   - 复用/注意的现有函数：`record_recruit` :762-765（`bump_counter(state, "RecruitCount", 1)`）；`counter_key` :538-590（RecruitCount 键即模板名）；`counter_value` :647-652 读 `dnExt.medal.counters.<key>`；`bump_counter` :654-660；`counter_progress` :798-815（`base + counter`）；`additive_baselines` :592-613（取存档同模板 `val[0][0]` 最大值）；`freeze_baselines` :620-645（首次把基线写进 `dnExt.medal.baseline.<key>`）。
   - 关键顺序：**先 freeze/读取基线再比较**，否则以 0 起算永远不达标；基线已存在时不得重新从存档推导（注释明确会重复累计）。
2. `crates/dtnext-rules/src/economy/recruit.rs`
   - `finish_normal_gacha` :635-683：在 `:679` grant_char、`:681` `record_recruit` 之后调用上面的结算；返回值增加 `finished_medals: Vec<String>`（或等价字段）。失败/无达成返回空。
3. `crates/dtnext-shard/src/lib.rs`（下一轮改前先确认另一线已提交，禁止并发写；只动 `recruit_finish` 调用点）
   - `recruit_finish` :6318-6378：组装 push 字节（空为 `b"[]"`），把调用改为 `finish_normal_gacha_body(0, &char_get, &push, part.as_bytes())`（当前调用 :6371-6375）。
   - WAL `OP_RECRUIT_FINISH` op115 payload 保持 `{slotId,charId,filterTags,tags}`（:6329-6336），不新增字段：重放调用 `finish_normal_gacha` 确定性重算；**重放路径不发送响应、不推**。结算函数以 `fts > 0` 幂等跳过，重放不会重复点亮/重复推。
4. `contracts/endpoints.json`
   - `/gacha/finishNormalGacha`（entry :6962-7006，`response_layout` :6987-7004）的 `fields` 在 `char_get` 与 `playerDataDelta` 之间插入：`{"name":"push_message","wire":"pushMessage","kind":"json","source":"compat"}`。
   - 重新生成：`cargo xtask contract` → `crates/dtnext-contract/src/generated.rs`；`finish_normal_gacha_body`（当前 :8407-8412）增加 `push_message: &[u8]` 参数。
   - 预期计数不变：310 endpoints / 348 service codes / 309 covered / 348 type mappings；`RESPONSE_COUNT` 仍 259；`cargo xtask contract --check` 通过。
5. `tmp/slice-medal-push/probe.mjs` + `tmp/slice-medal-push/NOTES.md`（探针与实施记录；NOTES 已有调研笔记，可追加）。

### 11.3 推送 JSON 与调用口径

- 有达成：`[{"path":"medalFinish","payload":{"idList":["medal_player_recruitcount_03"]}}]`；多枚合并进同一个 `idList`。
- 无达成：`b"[]"`。与既有先例一致：`crates/dtnext-shard/src/lib.rs:18348-18357`（rewardMedal）、`:18611-18617`（addonStory）。
- 带 push 的响应不得写入 body cache；`/gacha/finishNormalGacha` 当前无 body cache（缓存仅 syncData `:16864/16965-16974` 与 building sync `:17098`），保持未缓存。
- 客户端消费链已证：`BattleFinishIndexState` 同款机制，`MedalToastTrigger.cs:76` 对任意勋章 id 生效；Lua handler 注册见 `UIPushMessageHandler.cs:294,355-386`。

### 11.4 WAL / 重放 / 断连口径

- live：先改状态、写 WAL op115，再组装响应并推。
- replay：只回填状态（确定性重算），不发送响应、不推；实现后检查重放分支没有 push 路径。
- 断连：toast 丢失但 `fts` 已落档；下次 syncData 因 `fts > 0` 不再补推（既有 slice116 风险，写 NOTES 即可）。
- 幂等：一次 finish 重试/重放不得重复推；结算只对 `fts <= 0` 的章生效，不按「已达成」推。

### 11.5 探针种子与场景

种子难点（已实测）：RecruitCount 计数器在 dnExt 分区（`dnExt.medal.counters.RecruitCount`，`bump_counter` :654-660）；`/admin/cheat` 是空实现（`crates/dtnext-net/src/server.rs:3176-3181` 只解析 `CheatRequest` 后返回 `{"status":0,"result":0}`），无法通过 HTTP 直接置 299/999。

可行方案：每个 case 用独立 `log_dir`（dnExt 为空）+ 定制 `seed_save` JSON（基于 `D:/develop/DoctorateTs/data/user/databases/1.json` 复制后编辑 `medal.medals`）：

- 首次 syncData / refresh 时 `freeze_baselines` 会用存档里同模板徽章 `val[0][0]` 的最大值作为 `RecruitCount` 基线（`additive_baselines` :592-613）。
- 测 `_03`（target 300）：seed 中 `medal_player_recruitcount_03 = {fts:-1, val:[[299,300]]}`，`_05` 保持低 val/无 val → 基线 299；再完成一次公开招募（counter 1）→ 进度 300 → 本次点亮 `_03`。
- 测 `_05`（target 1000）：seed `_05 = {fts:-1, val:[[999,1000]]}` → 基线 999 → 一次 finish 点亮 `_05`（同 key 取全模板最大 val，两枚不要同时置高；此 case 下 `_03` 也会同时达成）。
- 前提：探针先 login/syncData 固化基线；同时要求实现保证「直接 finish 也能正确 freeze/读基线」，探针可加一条直接 finish 用例。

探针断言：

1. 达标 finish：HTTP 200；响应 `pushMessage` 恰一条 `medalFinish`，`idList=[目标章]`；`user.medal.medals[目标]` 的 `fts=now`、`val` 形状不变、`rts=-1`；响应 delta 含勋章变化。
2. 未达标 finish：push 为空数组（或按实现口径省略），不得误弹。
3. 第二次 finish / 重复请求：无 push（`fts > 0` 幂等）。
4. 随后 syncData：不补推该章；勋章整段 canonical 逐字节稳定。
5. SIGKILL -9 重启：状态一致（`fts` 保持）、stderr 空；WAL 重放不产生 push。
6. 质量门：`cargo build --workspace --all-targets` 0 warning；`cargo xtask contract --check` 输出 310/348/309/348；仓库无 tests / `#[cfg(test)]`。

### 11.6 验收与交接

- 改动文件清单：`contracts/endpoints.json`、`crates/dtnext-contract/src/generated.rs`（重新生成）、`crates/dtnext-rules/src/progression/medal_progress.rs`、`crates/dtnext-rules/src/economy/recruit.rs`、`crates/dtnext-shard/src/lib.rs`（仅 `recruit_finish` 调用点，等另一线提交后）、`tmp/slice-medal-push/probe.mjs`、`tmp/slice-medal-push/NOTES.md`。
- 真机验证：完成后用客户端观察招募达标瞬间 toast，并抓 `/gacha/finishNormalGacha` 响应；无真机则按既有惯例标「未验证」。
- 风险回顾：官服真实推送范围/时机无抓包；push 丢失不重放（与既有实现一致）；Phase 2 若确认 battleFinish 也推，可复用同一结算函数。
