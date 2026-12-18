# 活动任务（`mission.missions.ACTIVITY`）进度推进语义调研

> 范围：官方客户端协议/数据来源、内容包 `activity_table`、官服存档、既有抓包记录与参考实现；
> 回答"活动任务进度由谁、在何时推进；本仓库应如何实现（或为何不实现）"。
> 证据分级：【读码】= 源码/数据直接可见；【统计】= 本次脚本统计；
> 【文档】= 仓库既有文档/抓包记录引用（原始抓包文件已不存在）；【推断】；【未验证】。

## 0. 结论先行

1. **活动任务的定义来自客户端热更表，进度/状态来自服务端存档，客户端既不计算也不上报进度。**
   客户端活动任务列表的"定义"来自客户端 `ActivityTable.missionData/missionGroup`，
   "状态"来自 `PlayerData.mission.missions.Activity`（即 `ACTIVITY` 桶）。【读码】
2. **官方不在登录/syncData 时全量播种 ACTIVITY 桶。** 现有官服存档（最后在线 2026-08-09 12:09 UTC+8）
   的 `ACTIVITY` 桶为 0 条；同时该存档也没有 `activity.ARK_HUB/act53side` 等分区，
   说明官方连活动状态本身也是懒创建。【读档/统计，版本错位风险见 §7.1】
3. **官方确实维护 ACTIVITY 进度，并由活动族接口下发。** 二手抓包记录称
   `/activity/arkhub/syncInfo` 的响应增量带 `mission.missions.ACTIVITY(1arkhubActivity_* 进度)`
   （R-1786877177293-0081，见 `app/game/modules/activities/arkhub/logic.ts:158-185`）。【文档】
   → 合理解释是**按活动懒播种、按活动事件推进**；具体首次播种时机未一手验证【未验证】。
4. **本仓库现状是"盲发兜底"**：`confirm_data_only_mission` 只按 `ActivityTable.MissionData` 找奖励，
   不校验 `ACTIVITY` 桶里是否有该任务、进度是否已满（`crates/dtnext-rules/src/progression/mission.rs:2154-2197`；
   审计 `docs/audit/mission.md:122-130` 已列为风险：客户端传任意未完成任务 id 也会发奖）。【读码】
5. **建议分两期**：
   - Phase 1（不依赖任何活动系统，0.5–1 天）：不播种；把活动任务领取收紧为
     "有 entry 且 `progress` 全满才发奖 + 置 `state=3`；无 entry 静默拒绝并发 warn"。
     同时补齐规范端点 `/activity/confirmActivityMission(List/Group)`（当前仓库未实现，客户端会打到 404）。
   - Phase 2（随活动族落地，每个活动族 1–3 天）：在该活动族的首个路由（如 `syncInfo`/入口页数据）
     首次调用时，按其 `MissionGroup.MissionIds` 懒播种 ACTIVITY 条目；
     进度用事件钩子（`add_progress` 的 ACTIVITY 版本）或存档回算（`CompleteAnyStage` 等）推进。
   - **不建议**照搬参考 TS 实现的"玩家加载时全量播种 + 未知模板一律可领"：
     与官方证据冲突，且在当前冻结时间会一次放出 115 条任务（§3.2）；若产品优先"可玩"，
     可作为显式开关的替代方案，见 §5.8。

## 1. 整体链路（谁定义、谁存、谁领）

```
客户端渲染活动任务页
  ├─ 任务定义：客户端热更数据 ActivityTable.missionGroup[actId].missionIds + missionData
  │    （Storage 在客户端，服务端无需下发；见 §2.1）
  ├─ 任务状态/进度：PlayerData.mission.missions.ACTIVITY[missionId]
  │    === { state: int, progress: [{ target: int, value: int }] }（服务端全权维护）
  └─ 领取：POST /activity/confirmActivityMission { missionId, activityId }
          或 /activity/confirmActivityMissionList { missionIds, activityId }
          或 /mission/confirmMission { missionId }（部分活动族走任务端点）
        响应 = playerDataDelta + items: RewardItemModel[]
```

## 2. 客户端硬约束（读码）

### 2.1 任务定义在客户端，服务端只发状态

- `TemplateMissionUtil.GetMissionPlayerStateDict(TemplateMissionDataSource.ACT, playerData)`
  直接返回 `playerData.mission.missions.Activity`（`reference/client-src/Assembly-CSharp/Torappu.UI.TemplateMission/TemplateMissionUtil.cs:540-572`，
  关键行 `:562-565`）。不存在"向服务端请求任务列表"的接口。
- 活动任务组/任务定义来自客户端表：
  - `GetMissionEnumerator(ACT)` → `ActivityDB.GetMissionEnumerator(groupId)`（同文件 `:459-482`）；
  - `GetMissionGroupData(ACT)` → `ActivityDB.GetMissionGroupData(groupId)`（同文件 `:484-510`）。
- 结论：**服务端只负责把 `ACTIVITY` 桶写对**；任务文案/目标/奖励定义均由客户端热更包提供，
  服务端读取同一份内容包（`activity_table`）即可，无需在响应里下发定义。

### 2.2 状态与进度形状

- 客户端把 `MissionPlayerState.state` 直接强转为 `MissionHoldingState`：
  `NOT_OPEN=0, IN_EFFECT=1, CONFIRMED=2, FINISHED=3`
  （`Torappu/MissionHoldingState.cs:6-16`；转换点 `Torappu.UI.TemplateMission/TemplateMissionViewModel.cs:62-109`，`:69-71`）。
- 进度只取 `progress[0]` 的 `target/value`（同文件 `:73-83`）；客户端不累加、不回算。
- 官服存档的分布（`D:/develop/DoctorateTs/data/user/databases/1.json`，【统计】）：
  `DAILY` 29 条中 state 3=24、2=4、1=1；`WEEKLY` 3=28、2=4；未完成任务普遍是 `state:2` + 未满 progress。
  → **活动任务应按"进行中=2、已领取=3、未开始/日期未到=0"写**，与参考实现一致
  （`D:/develop/ref/DoctoratePy/server/mission.py:39-49` 播种 `{state:2, progress:[{target,value:0}]}`）。
- 注意：客户端"一键领取"收集的是 `state==CONFIRMED`（=2）的任务 id
  （`Torappu.Activity.Act1Lock.UI/Act1LockMissionsState.cs:452-475`，判定在 `:461`），
  所以**可领取态必须写成 state=2 + progress 满**，不能写成 3。

### 2.3 领取请求与响应

- 单任务：`Torappu.Activity/ActivityMissionCheckRequest.cs:11,15` = `{ List<string> missionIds; string activityId; }`；
  响应 `ActivityMissionCheckResponse : PlayerDeltaResponse { List<RewardItemModel> items; }`
  （`ActivityMissionCheckResponse.cs:11`）。服务码 `/activity/confirmActivityMission`、
  `/activity/confirmActivityMissionList`、`/activity/confirmActivityMissionGroup`
  （`Torappu.Activity/ActivityServiceCode.cs:9,15,24`）。
- 请求**只带要领取的 missionIds + activityId，不带任何进度**（读码）→ 进度校验只能由服务端完成，
  这也解释了"客户端只展示服务端已下发的条目"这一设计。
- 旧活动族的里程碑/任务页会按不同路径发请求：
  `Act3D5Entry._CheckMissionStatus` 先读 `PlayerData.mission.missions` + `MissionGroup.missionIds`
  组列表，再把其中 state==2 的 id 发给 `/activity/confirmActivityMission`
  （`Torappu.Activity.Act3D5/Act3D5Entry.cs:404-458`，请求构造 `:440-443`）。
- 参考实现记录的另一条路径：客户端 `/mission/confirmMultiGroupMissionList` 传 `missionIds`
  也会触发活动任务领取（`docs/design-spec.md:2137`、`crates/dtnext-rules/src/progression/mission.rs:2385-2416` 的注释与抓包记录 R-1786877191677-0085）。
- 参考实现 TS 对响应字段的修正记录：`items` 是客户端"获得奖励"提示读取的字段
  （`app/game/modules/activities/milestone/contract.ts:81-92`）；请求 schema 兼容
  `missionIds/missionIdList`、`groupId/missionGroupId`、可选 `activityId`
  （`app/game/modules/activities/shared/activity.schema.ts:92-111`）。

### 2.4 客户端不行为

- 不计算进度（无本地回算逻辑；`TemplateMissionViewModel` 只读存档）。
- 不上报进度；没有"进度同步"端点。
- 不判断任务是否属于当前活动窗口；窗口由服务端（以及客户端表的 basicInfo 用于入口展示）决定。

## 3. 内容包数据（`activity_table`，【统计】）

### 3.1 结构（内容包 schema: PascalCase；`D:/develop/DoctorateTs/data/excel/activity_table.json`: camelCase 视图）

包内 `activity_table` 类 `clz_Torappu_ActivityTable`（`data/pkg/<hash>/schema.json`）：
- `MissionData: vec<clz_Torappu_MissionData>`：3701 条；
  字段 `Id/SortId/Description/Type/ItemBgType/PreMissionIds/Template/TemplateType/Param/
  UnlockCondition/UnlockParam/MissionGroup/ToPage/PeriodicalPoint/Rewards/BackImagePath/FoldId/
  HaveSubMissionToUnlock/CountEndTs`。`Type` 全为 `SANDBOX_PERM`（不是桶名！桶名固定 `"ACTIVITY"`）。
- `MissionGroup: vec<clz_Torappu_MissionGroup>`：130 组，**list（非 dict）**，每项字段
  `Id/Title/Type/PreMissionGroup/Period/Rewards/MissionIds/StartTs/EndTs`。
- `BasicInfo: dict<string, clz_Torappu_ActivityTable_BasicData>`：327 条，窗口字段
  `StartTime/EndTime/RewardEndTime`（**活动有效窗口取 `StartTime..RewardEndTime`**；
  `EndTime` 是展示结束；样本中 group.StartTs/EndTs 与 BasicInfo 窗口一致）。
- 当前内容的模板分布（3701 条）：`CompleteAnyStage` 1280、`CompleteStageAct` 1179、
  `CompleteStageCondition` 131、`CompleteStageWithRelic` 24、`CompleteStageAnyType` 22、
  `CompleteStage` 2、`CompleteStageWithTechTree` 2、`CompleteStageWithCharm` 8、
  `CompleteStageOrCampaign` 3、`CompleteStageSimpleAtLeastId` 6、`CompleteStageSimpleAtMostId` 4，
  其余为活动专属模板（arkhub 7 类、halfidle 5 类、act20side/act24side/autochess 等）。

### 3.2 各时间窗下"开启且有任务的"活动规模

| `now`（冻结时间示例） | 开启活动中有任务组者 | 任务总数 | 模板构成 |
|---|---|---|---|
| 1760000000 = 2025-10-09 16:53 UTC+8（仓库当前 `frozen_time` 默认） | act3mainss、act1vhalfidle | **115** | act3mainss: CompleteAnyStage×9；act1vhalfidle: Act1Halfidle*×106 |
| 1787000000 = 2026-08-17 前后 | act53side、act1arkhub | 62 | act53side: CompleteAnyStage×27/CompleteStageAct×3/ArkodcRewardGroupAtLeast×9；arkhub: 7 类专属模板×23 |
| 1793600000 = 2026-11-02 前后 | act55side | 31 | CompleteAnyStage×28、CompleteStageAct×3 |

启示：
- **播种规模不大**（单个活动 9–106 条，峰值 115 条），存档体量不是问题
  （每条 ~60B，115 条约 7KB；syncData 当前 1.3MB/gzip 后约 232KB）。
- **大部分任务不可由通用引擎推进**：只有 `CompleteAnyStage/CompleteStage(*) / CompleteStageAct`
  能由存档回算或关卡事件推进；halfidle/arkhub 等需要各自活动状态机，
  在这些活动系统落地前播种只会产生"永远 0 进度"的死条目。

## 4. 官方语义证据

### 4.1 官服存档：登录不同步播种（主力证据，但版本错位）

- `D:/develop/DoctorateTs/data/user/databases/1.json`（1.26MB，uid=1，lv112）【读档/统计】：
  - `mission.missions` 桶：OPENSERVER 4、DAILY 29、WEEKLY 32、GUIDE 72、MAIN 82、
    **ACTIVITY 0（空对象）**、SUB 262；
  - `mission.missionGroups` 270 键，其中活动类 101 键值全为 0；无 `act55side/act1arkhub/act53side` 组；
  - `status.lastRefreshTs=lastOnlineTs=1786248546`（2026-08-09 12:09 UTC+8）；
  - `activity` 分区只有 LOGIN_ONLY/CHECKIN_ONLY/TYPE_ACT9D0/PRAY_ONLY/APRIL_FOOL/BLESS_ONLY 等
    历史残留各 1 条，**无 `ARK_HUB/act53side` 状态**。
- 该存档最后在线时点落在当前内容表的 `act53side`（2026-08-01 起）与 `act1arkhub`
  （2026-08-08 16:00 起）窗口内，若官方登录播种，ACTIVITY 与活动分区不应为空。
- 风险：存档来自旧版本，当前 `activity_table` 是 2026-11 的内容快照，活动窗口可能被后续版本重排
  （`act1arkhub` 上线时间仓库文档记为 2026-08-18 前后，而当前表写 8-08）。
  因此该证据**支持但不单独证明**"登录不播种"。【推断】

### 4.2 ARK_HUB 抓包：官方确实下发 ACTIVITY 进度（二手）

- `app/game/modules/activities/arkhub/logic.ts:158-185` 注释：
  "官服抓包对齐（R-1786877177293-0081）：syncInfo 返回枢纽进度增量
  {`mission.missions.ACTIVITY`(1arkhubActivity_* 进度), `medal.medals`(枢纽勋章),
  `activity.ARK_HUB.act1arkhub`(状态)}——客户端据此刷新枢纽进度页"。
- 仓库文档同样记录：`docs/design-spec.md:2142`、`docs/archive/game/奇象巡展-差距分析.md:56`。
- 原始抓包目录 `D:/develop/DoctorateTs/tmp/capture` 已不存在（仅剩 npm-tools/toolkit），
  R-1786877* 文件不可复核 ⇒ 证据级【文档引用】。
- 推论：官方 ACTIVITY 条目是在玩家进入某个活动入口后被写入/下发的；
  登录 syncData 时没有必要也不应强制写入。**具体首次播种端点未验证。**

### 4.3 参考实现对比

| 实现 | ACTIVITY 播种时机 | 进度推进 | 领取校验 |
|---|---|---|---|
| TS（本项目参考，`D:/develop/DoctorateTs`） | 玩家加载后 `unlockActivity`（`app/game/modules/account/account-manager.ts:555-561`）；按 BasicInfo 窗口播种（`activities/shared/unlockActivity.ts:476-539`；任务播种 `:365-408`） | 事件驱动 MissionProgress；arkhub 用 7 类模板真实 target（`:159-177`）；其余模板"可领"兜底 | `state==2 && progress 全满`（`activities/shared/shared.ts:72-104`） |
| DoctoratePy（`D:/develop/ref/DoctoratePy`） | **登录时** `server/account.py:161` 调 `unlockActivity`，按 `basicInfo` 窗口遍历 `missionGroup.missionIds` 播种（`server/core/function/unlockActivity.py:28-46`） | 战斗结算按当前活动 `missionGroup` 逐任务调 `MissionTemplate`（`server/activity.py:506-516`）；活动专属模板类 update/check | 同组任务全完成才置组奖励（`server/mission.py:62-74`） |
| LocalArknights（Java） | 无 ACTIVITY 语义（全仓 grep 0 命中） | — | — |

- TS 的 `unlockActivity` 注释明确："其余活动任务保持原行为（state:2 + value==target，可直接领取）"
  （`unlockActivity.ts:365-369`）——这是**私服可玩性兜底**，不是官方语义。
- TS 在领取侧也有兜底：`/mission/confirmMission` 找不到 mission_table 定义时走
  `_confirmActivityTableMission`（`app/game/modules/mission/logic.ts:562-585`、
  `:706-758`），发 `MissionData.Rewards`、置 state=3，并同步 ARK_HUB 币；
  **同样不校验进度**（与官服行为是否一致未验证）。

### 4.4 官方 Lua 与其他参考实现（任务第 2/3 项的补充排查）

- **官方 Lua（`D:/develop/dts-perf-base-r2/lua/server/rules/`）没有 mission/activity 规则**：
  该目录只有 9 个文件（account/auth/consumable/general/home/medal/saverepair/timerefresh/user.lua），
  无 mission 相关文件。`timerefresh.lua` 是本项目自有的 Express 刷新逻辑移植
  （注释引用 `app/game/modules/user/status.ts#refreshTime`），不是官方服务端脚本
  ⇒ **无法用 Lua 侧证明或证伪 ACTIVITY 推进**。【读码】
- **opendoctoratepy-ex-public**（`D:/develop/ref/opendoctoratepy-ex-public/server/`）：
  只实现 DAILY/WEEKLY 领取（`mission.py:195-198` 的 `confirmMissionList/confirmMissionGroup`；
  路由注册 `app.py:441-445`），无 `ACTIVITY` 桶读写 ⇒ 该实现不覆盖活动任务。【读码】
- **OpenBachelorS**（`D:/develop/ref/OpenBachelorS`）：仅加载 `activity_table`
  （`src/openbachelors/util/player_data.py:39,412`），未播种/推进 `mission.missions.ACTIVITY`；
  其任务播种只覆盖爬塔（`player_data.py:480`）与图鉴收集（`:661`）。【读码】
- 因此"服务端应播种/推进 ACTIVITY"的可实现性证据只来自 TS 与 DoctoratePy 两个私服实现，
  二者都选择"登录播种 + 事件推进"；官服行为仍以 §4.1/4.2 为准。【推断】

## 5. 建议 spec（按活动懒播种 + 事件推进）

### 5.1 原则

1. **禁止**在 `refresh_missions` / `sync_data`（`crates/dtnext-shard/src/lib.rs:4557-4592`，
   调用点在 `:4573-4577`）里播种 ACTIVITY——与官方证据冲突。
2. ACTIVITY 条目只允许由"活动族路由"创建：该活动族的第一个需要活动状态的请求
   （典型是入口/同步接口，如 `/activity/arkhub/syncInfo`）在返回 delta 前调用播种函数。
3. 播种幂等：已存在的 missionId 一律不覆盖（保留 progress/state/已领标记）。
4. 可领取态 = `state:2` + `progress[0].value >= target`；领取后 `state:3`。
5. 领取必须有校验：有 entry 且进度满；无 entry 不允许发奖（Phase 1 即可落地）。

### 5.2 数据源 helper（加在 `crates/dtnext-rules/src/progression/mission.rs`）

读法先例：`crates/dtnext-rules/src/multiplayer/vec_break.rs:59-100`（`root_record` + `record(ACTIVITY_TABLE,"BasicInfo",id)`）、
`mission.rs:37-39`（常量）、`mission.rs:2085-2099`（MissionData 遍历）。

```rust
struct ActivityMissionDef { id, template, template_type, param: Vec<String>, group: String, rewards }
struct ActivityGroupDef { id, mission_ids: Vec<String>, start_ts, end_ts, rewards }

fn activity_mission_def(pkg, mission_id) -> Option<ActivityMissionDef>
    // root_record("activity_table","clz_Torappu_ActivityTable")?
    //   .list("MissionData") 线性查 Id == mission_id
    //   字段：Template/Param/MissionGroup/Rewards（rewards_of 复用 mission.rs:138-158）
fn activity_group(pkg, group_id) -> Option<ActivityGroupDef>
    // root.list("MissionGroup") 线性查 Id == group_id；读 MissionIds/StartTs/EndTs/Rewards
fn activity_window(pkg, act_id) -> Option<(i64, i64)>
    // package.record("activity_table","BasicInfo",act_id)?
    //   .i64("StartTime") / .i64("RewardEndTime")
```

注意：当前 pack 的 `MissionGroup` 是 **list**（schema `vec:clz_Torappu_MissionGroup`，每项有 `Id`），
不能按 `record(...,"MissionGroup",id)` 的 dict 方式读；`MissionData` 同理是 list（3701 条线性扫，
可一次性建 `HashMap<&str, index>` 或按需扫描；单活动一次性调用，性能可接受）。

### 5.3 播种（幂等）

```rust
fn seed_activity_missions(state, pkg, act_id, now) -> usize {
    let (start, reward_end) = activity_window(pkg, act_id)?;   // 缺窗口则不播
    if !(start <= now && now <= reward_end) { return 0; }       // 只播窗口内活动
    let group = activity_group(pkg, act_id)?;                   // 无任务组则不播
    let mut touched = 0;
    for mid in group.mission_ids {
        if state.contains(&["mission","missions","ACTIVITY",mid]) { continue; } // 幂等
        let Some(def) = activity_mission_def(pkg, &mid) else { continue };
        let Some(target) = activity_target(&def) else { continue }; // 未支持模板：不播（见 §5.8）
        state.set_value(&["mission","missions","ACTIVITY",mid],
            json!({"state": 2, "progress": [{"target": target, "value": 0}]}))?;
        touched += 1;
    }
    touched
}
```

`activity_target` 的最小实现（先覆盖能自洽的模板，其余返回 None **不播种**）：
- `CompleteAnyStage`：target=1（param[1] 是关卡集合，param[2] 是通关状态门槛；见
  `mission.rs:646-658` 的 `evaluate_value` 同口径逻辑，可抽公用函数）。
- `CompleteStageAct`：target=param[2]（累计通关目标，PC 2.7.91 内容包的 act55side 为 15、45、85 次）。
- `ArkhubMissionCompleted` → 1；`ArkhubDailyMissionCompleted` → param[4]；
  `ArkhubCreatureCollection/Captured/Exchange/PassDexBattle/PublishPixelArt/CollectPixelArt` → param[2]
  （与 `unlockActivity.ts:159-177` 的 `arkhubMissionTarget` 对齐，字段语义需按 param 实测）。
- `ArkodcRewardGroupAtLeast` → param[3]。
- 理想城专属任务由[圆形广场规则](../../crates/dtnext-rules/src/activities/missions/act20side.rs)处理，完成记录按期保存，领取沿用活动任务接口。其他未接入的活动模板返回 None。

> 当前 `activity_table` 的 `MissionGroup.Rewards` 在样本（act1arkhub/act53side/act55side）里均为
> 空数组；组奖励若出现，走 `/activity/confirmActivityMissionGroup`（§5.5），别写进 mission.missionGroups。

### 5.4 进度推进（两条路，按模板选）

1. **存档回算（推荐先做）**：`CompleteAnyStage`/`CompleteStage(*) / CompleteStageAct` 的进度
   可由 `dungeon.stages[*].state/completeTimes` 算出。现有 `evaluate_value`
   （`mission.rs:619-676`）已实现 `CompleteAnyStage`（`:646-658`）与 `CompleteStage` 分支 0；
   新增"ACTIVITY 版本的 refresh"：遍历 `mission.missions.ACTIVITY` 中 `state==2` 的条目，
   用 `activity_mission_def` 取模板/param，复用 `evaluate_value`，写回 `value`（封顶 target）。
   触发点：活动族路由返回前、或 `/account/syncData` 之后已有的 `refresh_missions` 末尾（**只回算已存在条目，不播种**）。
2. **事件推进（活动系统就绪后）**：新增
   ```rust
   pub fn add_activity_progress(state, pkg, template, delta/值来源) -> usize
   ```
   逻辑与 `add_progress`（`mission.rs:765-802`）相同：只推进 `state==2`、未满、模板匹配的任务；
   区别是遍历 `mission.missions.ACTIVITY` 并可附加 param 过滤（如 arkhub 的 activityId/collectionKey）。
   调用点与现有事件源并列（战斗结算、活动动作 handler）；每个活动族接入时补模板分支。

### 5.5 领取校验（`confirm_data_only_mission` 改造）

现状（`mission.rs:2154-2197`）：state 已是 3 → 静默；否则**无条件**置 3 并发 `MissionData.Rewards`。
建议改为：

```rust
fn confirm_data_only_mission(...) {
    if is_special_operator_mission(...) { ...保持现状... }
    let Some(entry) = state.get(&["mission","missions","ACTIVITY",mission_id]) else {
        tracing::warn!(mission = mission_id, "activity mission has no ACTIVITY entry; reject grant");
        return Ok(());                       // 无 entry：不发奖（堵盲发漏洞）
    };
    if state_of(...) == 3 { return Ok(()); } // 已领
    if !progress_full_activity(entry) {       // 有 entry 但未满：静默
        return Ok(());
    }
    // 发奖 + 置 state=3 + sync_arkhub_mission_coin（现有逻辑）
}
```

兼容性：
- 客户端只会展示/提交服务端下发过的条目（§2.1/2.2），正常玩家不受影响；
- 旧存档里已被盲发领取的活动任务 `state=3`，仍走"已领"分支；
- Phase 1 没有播种时，玩家客户端活动任务页本来就没有条目（NOT_OPEN），不会被要求领取。

另需补齐规范端点（当前 `contracts/endpoints.json`/generated.rs 无 `/activity/confirmActivityMission*`，
只有 `/mission/confirmMission` 兜底路径）：
- `/activity/confirmActivityMission {missionId, activityId?}` → `{items, playerDataDelta}`；
- `/activity/confirmActivityMissionList {missionIds, activityId?}` → `{items, playerDataDelta}`；
- `/activity/confirmActivityMissionGroup {groupId|missionGroupId, activityId?}` → `{items, playerDataDelta}`。
实现可复用 `confirm_data_only_mission` 的判定与奖励发放，只是响应体带 `items`。

### 5.6 奖励发放与 ARK_HUB 币

- 奖励取 `ActivityTable.MissionData.Rewards`（`rewards_of`，`mission.rs:138-158`）；
- 含 `act1arkhub_token_seal` 时，现有 `sync_arkhub_mission_coin`（`mission.rs:2120-2142`）
  只在 `activity.ARK_HUB.act1arkhub.coin` / `tshop.shop_act1arkhub.coin` **子树已存在**时累加
  （避免凭空造状态）。懒播种实现时要注意：若这些子树还没建，币会"静默丢失"——
  应在播种时同时创建活动状态（对齐 §4.2 的 syncInfo delta 形状），或把币写入改为"不存在也创建"。
- 发放奖励后置 `state=3`（客户端据此把任务从"可领"移走，且防重复）。

### 5.7 性能与写入

- 播种只在活动入口一次（每个活动 ≤106 条，通常 ≤39 条），不在 `/account/syncData` 路径；
- `ACTIVITY` 桶是 `mission.missions` 的子对象，随存档整体落盘/下发；
  115 条 ≈7KB，相对 syncData 1.3MB 可忽略；
- 回算型刷新建议只在活动族路由或 `refresh_missions` 末尾做，且"无条目则零成本"（一次对象键遍历）。

### 5.8 替代方案（若产品要求"现在就能玩活动任务"）

照搬 TS：玩家加载时按 BasicInfo 窗口全量播种 + 未知模板一律 `value=1/target=1` 可领。
- 优点：任何活动任务列表都能显示、能领，客户端无空页；
- 代价：当前 `frozen_time=1760000000` 会立即多出 115 条任务（act3mainss 9 + act1vhalfidle 106），
  其中 106 条属于尚未实现的活动系统，按兜底将**直接白送奖励**；与官方存档证据冲突；
  需显式配置开关（如 `[activity] seed_missions_at_login=true`）并在文档标注"非官方语义"。

## 6. 验证方式（无自动化测试，用端到端探针）

时间窗选择：把 `frozen_time` 设为 `1793600000`（act55side 窗口内）或 `1787000000`（act53side+act1arkhub）。
建议探针（`tmp/slice-activity/probe.mjs`，Node 24，起服后 fetch + SIGKILL）：

1. **不播种断言**：登录后 `POST /account/syncData`，断言
   `mission.missions.ACTIVITY` 不存在或为空（对齐 §4.1 官方行为）。
2. **盲发收紧**：`POST /mission/confirmMission {"missionId":"53sideActivity_1"}`，
   断言响应 `items` 为空、`playerDataDelta.modified.mission.missions.ACTIVITY` 无该条目、
   服务日志出现 "no ACTIVITY entry" warn；重复请求同样无奖励。
3. **正路径（Phase 2）**：调用活动入口路由（如已实现 `/activity/arkhub/syncInfo`）后，
   断言 delta 带 `mission.missions.ACTIVITY["1arkhubActivity_*"]` 且 `progress[0].target>0`；
   再构造/推进一次对应事件（关卡通关或活动动作），断言 `value` 增加到 target，
   `/mission/confirmMission` 能发放奖励且 `state=3`。
4. **回算正确性**：对 `CompleteAnyStage` 任务，先在存档 `dungeon.stages[stageId].state` 置够门槛，
   再触发活动刷新，断言 `value>=target`。
5. **性能**：活动入口路由 p50/p95（40 次）应无显著回归（播种一次性 ≤39 条）。

## 7. 未验证 / 风险

1. **官方懒播种的确切触发点未验证**：抓包原文不可得；"syncInfo 首次下发"是从 TS 注释反推的。
   官方也可能在活动状态首次创建时（任意活动动作）就写 ACTIVITY，而非入口读接口。
2. **官服存档版本错位**：存档的版本对应旧 activity_table，窗口时间可能被后续版本重排，
   因此"登录不播种"是中等强度证据（结合 4.2 的抓包才算自洽）。
3. **客户端对缺失条目的表现未实测**：`MissionPlayerState` 缺失时客户端大概率按 NOT_OPEN 渲染；
   需真机确认活动任务页不会报错/空白崩溃（尤其"一键领取"路径）。
4. **领取拒绝语义未知**：官方未完成时返回什么（空 delta？错误码？）未验证；
   参考实现与 current 仓库都是静默返回。客户端 `onBlock: (_) => true` 会吞掉错误
   （`Act1LockMissionsState.cs:496-501`），静默可接受但需真机回归。
5. **`/activity/confirmActivityMission*` 三端点未实现**：客户端旧活动族会打到 404；
   属端到端覆盖缺口，建议单独切片补齐（contract 目前也没有这三条路由）。
6. **ARK_HUB 币静默丢失**：`sync_arkhub_mission_coin` 仅写已存在子树；懒播种若不建活动状态，
   领取奖励中的 token_seal 不会镜像到 hub 币。
7. **任务模板语义依赖 param 口径**：`activity_table` 各活动模板的 param 位置不统一
   （如 arkhub 用 param[2]/param[4]，CompleteStageAct 用 param[2]），必须逐活动核对，
   不能只按 template 名复用。
8. **组奖励**：`MissionGroup.Rewards` 当前样本为空；若后续版本非空，
   需确认活动组奖励是否也走 `/activity/confirmActivityMissionGroup` 且是否要写
   `mission.missionGroups[actId]`（未验证，勿照搬 mission_table 的组合逻辑）。

## 附录 A：关键证据索引

- 客户端
  - `reference/client-src/Assembly-CSharp/Torappu.UI.TemplateMission/TemplateMissionUtil.cs:459-572`
  - `reference/client-src/Assembly-CSharp/Torappu.UI.TemplateMission/TemplateMissionViewModel.cs:62-109`
  - `reference/client-src/Assembly-CSharp/Torappu/MissionHoldingState.cs:6-16`
  - `reference/client-src/Assembly-CSharp/Torappu.Activity/ActivityMissionCheckRequest.cs:11,15`
  - `reference/client-src/Assembly-CSharp/Torappu.Activity/ActivityMissionCheckResponse.cs:7-11`
  - `reference/client-src/Assembly-CSharp/Torappu.Activity/ActivityServiceCode.cs:9,15,24`
  - `reference/client-src/Assembly-CSharp/Torappu.Activity.Act1Lock.UI/Act1LockMissionsState.cs:452-507`
  - `reference/client-src/Assembly-CSharp/Torappu.Activity.Act3D5/Act3D5Entry.cs:404-458`
- 内容包/存档
  - `D:/develop/DoctorateNext/data/pkg/<hash>/schema.json`（`clz_Torappu_MissionData/MissionGroup/ActivityTable_BasicData`）
  - `D:/develop/DoctorateTs/data/excel/activity_table.json`（basicInfo 327 / missionGroup 130 / missionData 3701）
  - `D:/develop/DoctorateTs/data/user/databases/1.json`（ACTIVITY 0 条；lastOnlineTs=1786248546）
- 本仓库
  - `crates/dtnext-rules/src/progression/mission.rs:36-48,78-94,161-195,396-452,619-676,714-802,1729-1765,2085-2197,2329-2416`
  - `crates/dtnext-rules/src/multiplayer/vec_break.rs:39-100,191-195`
  - `crates/dtnext-shard/src/lib.rs:4557-4592`（syncData 调 refresh_missions）
  - `docs/audit/mission.md:21,36-44,75,122-130`
- 参考实现/文档
  - `D:/develop/DoctorateTs/app/game/modules/activities/shared/unlockActivity.ts:159-177,365-408,476-539`
  - `D:/develop/DoctorateTs/app/game/modules/mission/logic.ts:271-298,529-549,562-585,706-758`
  - `D:/develop/DoctorateTs/app/game/modules/activities/shared/shared.ts:26-104`
  - `D:/develop/DoctorateTs/app/game/modules/activities/arkhub/logic.ts:158-185`
  - `D:/develop/DoctorateTs/docs/design-spec.md:2054,2137-2142`
  - `D:/develop/DoctorateTs/docs/archive/game/奇象巡展-差距分析.md:40,56`
  - `D:/develop/ref/DoctoratePy/server/mission.py:39-74`
