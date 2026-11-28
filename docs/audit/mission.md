# mission / medal 族审计（mission 6 + medal 2 = 8 条）

> 2026-11-17：既有 8 条路由的批量原子性、数字消耗品实例、布局校验、原生模型与新旧 WAL 闭环已复核；当前结果见 [本轮报告](mission-medal-2026-11-17.md)。下文保留历史切片口径。

> 2026-11-14 更新：本文件为历史切片记录。任务图/任务组前置、活动领奖条件、勋章事件与
> C# 响应字段的新修正见 [本轮综合记录](existing-routes-alignment-2026-11-14.md)、
> [mission 修正](mission-alignment-2026-11-14.md)、[medal 修正](medal-alignment-2026-11-14.md)。
> 下文“活动任务盲发暂不收紧”“任务组响应不含 items”等旧结论已被本轮修正取代。

> 范围：已实现路由里任务确认与勋章两条族的语义对齐（第一百零八切片）；第一百零九切片补上任务播种与周期刷新（遗留 #1）。审计方法/判据/纪律见 [README.md](README.md)。
> 内容包探针 `crates/dtnext-data/examples/tmp_activity_mission_probe.rs`、`tmp_group_probe.rs`、`tmp_enum_probe.rs`、`tmp_arkhub_probe.rs` 用完已删。

## 摘要

- 结论：**OK 8 / WEAK 0 / DEV 0 / BUG 0 / MISSING 0**（合计 8；一条真 BUG 与一条推送缺失已在第一百零八切片修复后重判）。
- 一句话：任务确认的进度/周期点/任务组语义与参考实现一致；本族真正的坑在**路由协议**与**数据表兜底**——
  `confirmMultiGroupMissionList` 只读 `missionGroupIds`，而官服客户端传的是 `missionIds`（批量领取整批空转）；
  `confirmMission` 对不在 `mission_table` 的活动任务/特勤干员任务直接空返回（奖励永远领不到）；勋章领取缺少 
  `medalFinish` 通用推送（客户端不刷新勋章界面）。

## 逐路由表

判定依据列：内容包/官方抓包优先；「参考」表示只有参考实现与抓包注释，未做真机验证。

### mission（6）
| 路由 | 权威依据 | 我们的实现（文件:行） | 判定 | 说明与建议 |
| --- | --- | --- | --- | --- |
| /mission/confirmMission | 内容包 mission_table.Missions + ActivityTable.MissionData + SpecialOperatorTable.NodeUnlockMissionData；参考 logic.ts:562-675 | crates/dtnext-rules/src/progression/mission.rs:1922-1968（兜底）,1969-2065（主路径） | OK | 主路径 progress 全满 + state!=3 才发；新增两类兜底（细节 1）。 |
| /mission/confirmMissionList | 参考 mission-batch.ts collectConfirmedMissionItems | crates/dtnext-rules/src/progression/mission.rs:2082-2096 | OK | 逐条 try/catch 语义：单条失败只 warn，不中断整批（第一百零八切片修）。 |
| /mission/confirmMultiGroupMissionList | 官服抓包 R-1786877191677-0085（客户端传 missionIds）；参考 mission-batch.ts:46-58 | crates/dtnext-rules/src/progression/mission.rs:2162-2185；crates/dtnext-net/src/server.rs:5217-5235；crates/dtnext-shard/src/lib.rs:5428-5445,17380 | OK | 原实现只读 missionGroupIds → 客户端传 missionIds 时 load_group 全 miss（**BUG，已修**）；现请求体拆 mission_ids/mission_group_ids 双字段（细节 2）。 |
| /mission/confirmMissionGroup | 内容包 mission_table.MissionGroups；参考 logic.ts:799-825 | crates/dtnext-rules/src/progression/mission.rs:2118-2160 | OK | 已领（missionGroups[id]!=0）直接返回；组内任务须全部 state>=3。 |
| /mission/autoConfirmMissions | 参考 logic.ts:832-847 | crates/dtnext-rules/src/progression/mission.rs:2098-2116 | OK | 按 type 遍历存档任务逐个 confirm；含新增的两类兜底（活动任务按 type 桶遍历）。 |
| /mission/exchangeMissionRewards | 内容包 PeriodicalRewards/WeeklyRewards；参考 logic.ts:854-882 | crates/dtnext-rules/src/progression/mission.rs:2187+ | OK | 已领/点数不足直接返回；扣点、标记、发奖励。请求字段 targetRewardsId 与契约一致。 |

### medal（2）
| 路由 | 权威依据 | 我们的实现（文件:行） | 判定 | 说明与建议 |
| --- | --- | --- | --- | --- |
| /medal/rewardMedal | 内容包 medal_table.MedalList；参考 medal.ts:102-149 | crates/dtnext-rules/src/progression/medal.rs:67-117；crates/dtnext-shard/src/lib.rs:18035-18068 | OK | 未完成/未知勋章/未知组/RTS 已领一律空发；领取生效后推 medalFinish（**推送缺失已修**，细节 3）。 |
| /medal/setCustomData | 参考 medal.ts:89-92；存档 PlayerMedalCustom 形状 | crates/dtnext-rules/src/progression/medal.rs:158-186 | OK | 写 custom.currentIndex + customs[index]；index 校验 1..999、布局按 normalizeMedalCustomLayout 归一化，非法输入不回写坏形状。 |

### 0) ACTIVITY 任务桶：领取语义与后续（第一百二十九切片调研，未改代码）

- 现状：`confirm_data_only_mission` 对 `activity_table.MissionData` 的活动任务**盲发**——只要 id 在表里就发 `Rewards` 并置 `ACTIVITY.<id>.state=3`，不校验进度、不要求存档里有条目（第一百零八切片的兜底，用于让活动任务「至少能领」）。
- 官方证据（本切片调研，详见 `docs/research/activity-mission-spec.md`）：① 真实官服存档 `mission.missions.ACTIVITY` 为 0 条、`activity` 分区也没有 ARK_HUB/act53side 子树 ⇒ 官方**不在登录/syncData 播种** ACTIVITY；② 二手抓包（原始包已不可复核，证据级=文档引用）显示 `/activity/arkhub/syncInfo` 的 delta 带 `1arkhubActivity_*` 进度 ⇒ 官方按活动懒维护并下发进度；③ 客户端 `ActivityMissionCheckRequest` 只带 `{missionIds, activityId}`，任务定义来自客户端热更表、不上报进度 ⇒ 进度只能服务端维护。
- 后续两期方案（写入 spec）：Phase 1「不播种 + 领取收紧为有 entry 且进度满才发 + 补 `/activity/confirmActivityMission(List/Group)` 三端点」；Phase 2「活动族首个路由懒播种（`MissionGroup.MissionIds`，窗口 `BasicInfo.StartTime..RewardEndTime`）+ 事件/存档回算推进」。
- 本仓决策：**暂不动盲发**。原因：Phase 1 的领取收紧会移除现有唯一能领到活动任务的通道（本仓没有活动进度），必须与 Phase 2 的播种/推进一起落地才有意义；而 Phase 1 的「补三端点」与当前「对齐前不新增端点」的目标冲突。已作为已知偏差记录，排在活动族端点落地之后。
- 不照搬参考实现的理由：DoctorateTs 登录时对全部活动全量播种，冻结 `1760000000` 会一次放出 115 条（`act3mainss` 9 + `act1vhalfidle` 106），其中 106 条属未实现活动，会变成「白送奖励 + 死条目」。
## 细节（BUG / 已修）

### 1) 活动任务 / 特勤干员任务无兜底领取（MISSING → 已修）

- 现象：`/mission/confirmMission` 对不在 `mission_table.missions` 的 id 直接 `return Ok(())`，客户端传活动任务 id 时 items 恒空、state 不推进。
- 数据：`activity_table.MissionData` 3701 条（如 `55sideActivity_1` 发 `act55side_token_record x50`、`1arkhubActivity_1` 发 `act1arkhub_token_seal x50`）；
  `special_operator_table.NodeUnlockMissionData` 60 条（dict，键即任务 id，如 `t_evolve_1`，条目无 rewards）。
- 修法：`confirm_data_only_mission`——特勤干员任务只置 `mission.missions.SPECIAL_OPERATOR.<id>.state=3`（无奖励）；
  活动任务发 `MissionData.Rewards` 并置 `mission.missions.ACTIVITY.<id>.state=3`，奖励含 `act1arkhub_token_seal` 时
  同步累加 `activity.ARK_HUB.act1arkhub.coin` 与 `tshop.shop_act1arkhub.coin`（只在该子树已存在时写，避免凭空造活动状态）。
- 判重：`state=3` 兼作已领取标记（官方存档无 `confirmed` 字段；参考实现为此额外加了持久化字段）。重复确认返回空 items。

### 2) confirmMultiGroupMissionList 只读 missionGroupIds（BUG → 已修）

- 现象：客户端按官服抓包传 `{"missionIds":[...]}`；旧契约只解析 `missionGroupIds`，shard 一律按任务组处理 → 每个 id 都查不到组，批量领取静默空转。
- 修法：契约 body 拆两个可选字段 `mission_ids`（wire missionIds）与 `mission_group_ids`（wire missionGroupIds, source=compat），
  重新生成 `ConfirmMultiGroupMissionListRequest`；net 透传、shard 分发/WAL payload/重放全部带上 missionIds（重放兼容只有 missionGroupIds 的旧 WAL）；
- 语义：先逐条确认 `mission_ids`（容错），再逐组确认 `group_ids`；**响应 items 只含任务奖励**，组奖励只进 delta（官方 ConfirmMissionGroup 响应无 items）。

### 3) 勋章领取缺 medalFinish 推送（WEAK → 已修）

- 现象：`/medal/rewardMedal` 只回 items + delta；参考实现发奖后 `pushMessage("medalFinish",{idList:[medalId]})`，客户端据此刷新勋章界面。
- 修法：`reward_medal` 返回 `MedalRewardOutcome{items,finished}`（finished=本次写入 rts）；shard 在 finished 时组 
  `[{"path":"medalFinish","payload":{"idList":[medalId]}}]` 走契约 response 新增的 `pushMessage` 字段（与 addonStory/unlock 同款通用信封通道）。

### 4) 任务播种与周期刷新（第一百零九切片，遗留 #1 → 已修）

- 现象：旧 `reset_periodic` 用自造 dnExt 键 `mission.dailyDay/weeklyWeek` 判跨天/跨周，且 `reset_bucket` 只重置桶内**已有**条目——
  新号（任务桶为空）不播种、跨天换任务组后旧组条目残留，`SPECIAL_OPERATOR` 与 `SPECIAL_OPERATOR_WEEKLY` 桶永远不存在。
- 参考语义（DoctorateTs `mission/logic.ts` init/dailyRefresh/weeklyRefresh、`user/status.ts` refreshTime）：
  init 幂等补 `SPECIAL_OPERATOR`（`NodeUnlockMissionData` 全部键，`state=1`、`progress=[]`）与 `SPECIAL_OPERATOR_WEEKLY`（`SoCharMissionGroupInfo` 当期组，
  gate 是 `ConstData.WeeklyTaskBoardUnlock` 关卡已通关）；dailyRefresh 删旧组条目、按当期组整桶重建（链头 `state=2`、链中 1）；
  weeklyRefresh 播种全部 `type=WEEKLY` 任务、整体重建特勤周任务桶，并清零点数与里程碑标记；唯一驱动是 `status.lastRefreshTs`（04:00 边界）。
- 修法：`mission.rs` 删除 dnExt 日/周键，新增 `daily_period_groups`（一次取任务组与奖励组，星期几按 UTC+8）、`seed_target`（模板参数推目标）、`seed_node`、
  `reseed_group_bucket`（整桶重建 + changed 判定）、`reseed_daily`、`reseed_weekly`、`special_operator_board_unlocked`、`active_special_operator_weekly_ids`、
  `seed_special_operator_weekly`（未解锁清桶 / 重置整建 / 否则只补缺失）、`seed_special_operator`、`last_refresh_ts`；`reset_periodic` 改为以 `status.lastRefreshTs`
  判 day/week 并写回 now。
- 数据：`DailyMissionPeriodInfo` 12 期（冻结 1760000000 期 → `daily_g_66`/`reward_daily_g_66`，29 条）；`Missions` 1208 条（WEEKLY 32 条、13 条链）；
  `SoCharMissionGroupInfo` 2 组（当期 `soWeekTask_g_1` 3 条）；`NodeUnlockMissionData` 60 条。
- 验证：58 项断言全绿（首同步播种/目标多重集、任务板未解锁清桶、同日不重建且只补缺失、跨天换组、跨周重建、链式解锁、kill -9 不重复播种、stderr 0）；
  syncData p50 21.27 / p95 32.00ms。
- 后续结论（第一百一十四切片）：`ACTIVITY` 桶不播种是**官方行为**——真实官服存档 `mission.missions.ACTIVITY` 就是 0 条，活动任务走 `activity_table.MissionData` 兜底领取（见细节 1），不需要播种；`status.lastOnlineTs` 已改为与 `lastRefreshTs` 在刷新时同事务推进。

### 5) 勋章模板回算扩展：危机合约族 5 个模板 81 枚（第一百一十切片）

- 动机：mission 面清完后勋章引擎仍只覆盖 23 个 `template`，内容包 1679 枚勋章共 175 个 `template` 标签，未覆盖里最大的一族是危机合约；
  这 81 枚（`CrisisV2NodeSome` 25 / `CrisisTaskSome` 24 / `CrisisV2DimScoreTotal` 15 / `CrisisUnlockPermRuneSome` 12 / `CrisisV2DimScoreSome` 5）此前进度恒 0。
- 口径（参考 DoctorateTs `medal/handlers/crisis.ts`、`crisis/crisis-v2.ts`、`crisis/crisis-v2-score.ts`、`crisis/crisis-v1-claims.ts:136-160`，并用官服存档对拍校准）：
  - `CrisisV2NodeSome`：`unlockParam=[season, "<mapId>^<nodeKey>;…", target]`，达成 = 存档 `state ≥ 1`；
    主测试地节点在 `crisisV2.seasons.<season>.permanent.{challenge,runePack,reward.<id>.state}`，轮换图在 `.temporary.<mapId>.challenge`；
    主测试地 mapId 由勋章表里只可能出现在主测试地的 `pack_*`/`reward_*` 节点反推（1_1→`crisis_v2_01-01` … 5_1→05-01），不依赖外置 `data/crisisV2` 目录。
  - `CrisisV2DimScoreTotal`：门槛 300/600/620（目标恒 1），比「单局六维之和」；`CrisisV2DimScoreSome` 比 `max(scoreSingle)` ≥ 100；主测试地取 `permanent.scoreSingle`、轮换图取 `temporary.<map>.scoreTotal`。
  - `CrisisTaskSome`：完成 = `permanent.challenge.taskList.<id>.fts > 0`。
  - `CrisisUnlockPermRuneSome`：清单内 `permanent.rune.<id>` 等级 ≥ 1 的条数（参考实现「首次解锁 +1」；官服档实证不是「等级 = 3」——已达成样本 6/5/4/6/4 全 ≥ 4、未达成样本 0）。
- 修法：`medal_progress.rs` 的 `Ctx` 增 `crisis_v2/crisis_v1/crisis_perm_maps`，新增 `load_crisis_v2`/`load_crisis_v1`/`crisis_v2_permanent_maps` 与五个 `evaluate_progress` 分支；
  新条目仍只在 `progress >= target` 时创建，`fts>0` 的不改 `val`，超额进度保留（3/1、7/1）。
- 验证：39 项断言全绿（A 官服档 81 枚 done 全对拍 0 差异/0 缺失/0 虚构/0 回退、已达成 `val` 逐字节不变；B 合成档 present 12/absent 10 与超额进度、kill -9 稳定；
  C 删 `crisis`/`crisisV2` 分区后不建条目；四组 stderr 0）；syncData p50 23.31 / p95 26.48ms。
- 沿用口径：勋章进度只增不减、已达成冻结、只补达成项 —— 与切片之前的引擎规则一致，本切片只扩模板。

### 6) 勋章单场战斗统计族 7 个模板 89 枚（第一百一十一切片）

- 动机：第一百一十切片把「可从存档回算」的模板清到 28 个；内容包 1679 枚勋章共 175 个 `template` 标签，剩下数量最多的整族是**单场战斗统计**：
  `PassStageKilled` 14、`PassStageKilledLess` 4、`PassStageWithSimpleCountMore` 17、`PassStageWithSimpleCountLess` 15、
  `PassStageWithSimpleTokenCountMore` 16、`PassStageWithSimpleTokenCountLess` 21、`PassStageWithSimpleTokenCountMax` 2（89 枚，官服存档已达成 51）。
  这些章的条件只出现在解密战报里，`evaluate_progress` 返回 `None`，同步回算永远不点亮。
- 达成型 vs 累计型判据（看官服存档形状，不看参考实现）：89 枚已达成样本全部 `val=[]` 只有 `fts`（无进度条的即时章）⇒ 单场达成型；
  而 `TotalSimpleTokenCount` 27、`PassStageKilledTotal` 5 等累计型样本 `val` 非空且目标值不等于 `unlockParam`（如 param 48 → `[[80,80]]`、param 75 → `[[47,100]]`），目标推导不明，本轮不做（第一百二十九切片已派切片 W 专项推导；全部未支持模板的盘点见 `docs/research/medal-template-roadmap.md`）。
- 口径（载荷取参考 DoctorateTs `medal/handlers/stage.ts`、`stage-stats.ts`，语义按官服描述校正）：
  - 通用前置：本场 `completeState >= param[0]` 且 `stageId == param[1]`。
  - `PassStageKilled` / `PassStageKilledLess`：`param[2]` 是分号分隔的 enemyId 清单、`param[3]` 是阈值；`enemyStats` 里 `Key.enemyId` 命中求和 ≥ / ≤ 阈值。
  - `PassStageWithSimpleCountMore` / `…Less`：`param[2]`=enemyId、`param[3]`=counterType（如 `FALLDOWN`）、`param[4]`=阈值，按二者联合过滤求和 ≥ / ≤。
  - `PassStageWithSimpleTokenCountMore` / `…Less` / `…Max`：`param[2]` 是 `extraBattleInfo` 的 token 名，求和 ≥ / ≤ / ≥ 阈值（非数值 token 按出现 1 次计）。
- 与参考实现的分歧：参考实现把 `…Less` 族写成「累计场次、目标 = 最后一个参数」、`CountMore` 也按场次累加；官服 `val=[]` 与描述「完成一次且至多/至少 N」都指向单场阈值，未照抄。
- 载荷：`battleData.stats.enemyStats`（数组，行 `{"Key":{"enemyId","counterType"},"Value":N}`）与 `battleData.stats.extraBattleInfo`（对象 map，与 `tower.rs` 的 `parse_trap` 同源）。
- 修法：`medal_progress.rs` 新增 `BATTLE_MEDAL_TEMPLATES`、`BattleMedalStats`、`enemy_stat_value`/`token_stat_value`/`stage_in_spec`/`battle_template_done`、
  `record_battle_stats`（未达成且达标才写 `{id,val:[],fts:now,rts:-1}`）、`apply_battle_medals`；`battle.rs` 的 `StandardBattleFinishOutcome` 增 `medals` 并调 `battle_stats_payload` + `record_battle_stats`；
  shard 新增 WAL op 210 `OP_MEDAL_BATTLE_ACHIEVE`（payload `{medalIds}`，5 个战斗结算 route 各记一条 + 重放臂），不扩既有 finish payload。
- 验证：435 项断言全绿（A 击杀点亮 / 0 击杀不点亮 / 同 battleId 重复结算被拒；B 门槛与关卡不符不点亮；C-H 六族阈值两侧边界；I 已达成不覆盖；
  J kill -9 后靠 op 210 重放恢复；L 官服存档 51 枚与全部已有条目逐字节不变；四组 stderr 0）；battleStart p50 2.03 / p95 2.47ms、battleFinish 3.97 / 6.29ms。
- 沿用口径：达成型只写 `fts` 不写 `val`（与官服形状一致）、已达成冻结、只补不撤。

### 7) `status.lastOnlineTs` 随刷新推进（第一百一十四切片；**口径已被第一百五十七切片改判，见细节 28**）

- 现象：服务端只写 `status.lastRefreshTs`，`status.lastOnlineTs` 永远停在种子值；而社交名片（`social_profile.rs:26` 读它）与参考实现的 60s 刷新节流都依赖该字段。
- 参考语义：DoctorateTs `user/status.ts#refreshTime` 在**同一次事务**里写 `lastRefreshTs` 与 `lastOnlineTs`（timerefresh.lua:155-205：判跨期 → 执行刷新 → 写两个时间戳，节流也用存档内 `lastOnlineTs`，不引内存计时器）。
- 修法：`mission.rs::reset_periodic` 在推进 `lastRefreshTs` 的同一次写入里一并写 `status.lastOnlineTs = now`（新增 `LAST_ONLINE_PATH`），不改变刷新判定与节流口径。
- 验证：18 项断言全绿（首同步两字段同时写为冻结时间、二次同步稳定、换冻结时间重启后两字段推进、kill -9 后持久、stderr 0）；syncData p50 21.9 / p95 25.4ms。
- 顺带结论：`ACTIVITY` 桶不需要播种（真实存档 0 条），此前把它记作「遗留」是误判，已在细节 4 注明。

### 8) 勋章累计型模板族 2 族 32 枚（第一百一十七切片）

- 现象：`TotalSimpleTokenCount` 27 枚、`PassStageKilledTotal` 5 枚在 `medal_progress` 里没有任何分支，同步回算永远不点亮；审计此前判「目标推导不明」——官服存档里这两族 `val` 非空，且 `val[0][1]`（目标）不等于当前内容包 `unlockParam`（如现包 48 → 存档 `[[80,80]]`、现包 75 → 存档 `[[47,100]]`）。
- 语义（内容包文案 + 客户端数据为准）：`medal_table.MedalPerData.GetMethod` 写明 `TotalSimpleTokenCount` = 活动期间累计触发某战场统计 N 次（param `[活动, 统计键, 目标, 排除关卡清单]`）、`PassStageKilledTotal` = 累计击杀清单内敌人 N 个（param `[通关门槛, 计入关卡清单, 敌人清单, 目标]`）；客户端 `data_buff_templates.json` 的 `LogExtraBattleInfo._key` 证实统计键来自战报 `extraBattleInfo`（不是物品事件）。
- 目标位规则（对拍官服档得出）：官服**首次写条目时冻结当时包里的 target**（真实档 `37side_10`=100 而现包 75、`40side_10/105`=15/30 而现包 10/20、`38side_07`=200 而现包 150）⇒ 已达成条目必须沿用 `val[0][1]`，新条目才用当前包参数；达成时 `val=[[progress,target]]` 不夹到目标（官服存在 66/30 这类超额样本）。
- 修法：战斗结算时把「本场增量」记账到 `dnExt.medal.counters.<key>`（key = 模板|活动|统计键，同活动同统计键共享累计量），刷新时用「存档基线 + 计数器」判 crosses；`BattleMedalOutcome{achieved,counters,vals}`；WAL op 210 payload 扩为 `{medalIds,counters,vals}`，重放顺序 counters→vals→fts（旧 WAL 缺字段按空处理）。
- 验证：真实档 32 枚与官服档 `val/fts/rts` 零差异；累计 19→20 跨目标、失败不计数、排除关不计数、演习不累计、kill -9 后由 WAL 恢复计数器不翻倍（46 项断言全绿）。
- 已知边界（QA3 复核记录）：① 同 counter key 的多枚勋章共享同一份基线/计数器（`40side_10`/`40side_105` 删一留一后打 10 次得 `[[19,10]]`）——这是内容包设计的共享统计键语义，非缺陷；② `30side_09` 排除项 `act30sre_tr01` 在当前内容包 `stage_table` 不存在（数据笔误，无实际影响）；③ 累计达成不单独推 `medalFinish`（只走 delta，见本文件遗留第 3 条）。
- 覆盖变化：引擎模板 35 → **37**，覆盖勋章 1249 → **1281**；剩余未支持 136 模板 318 枚 + 空模板 80 枚（族清单与建议顺序见 `docs/research/medal-template-roadmap.md`）。
### 9) 勋章单场战斗统计模板族 39 枚 / 14 模板（第一百一十九切片）

- 现象：`medal_progress` 只覆盖了 37 个模板，`PassStageWith*` / `PassStoryStageSome` 一族（45 枚）没有任何分支，同步回算永远不点亮；这一族是真「单场战斗统计」——要求在某关打出某战报数值（BossRush、trap 存活数、砍树数、部署数上限、塔、词条、enemyStats 等），与「累计型」不同，进度只看一场。
- 判据（全部对齐参考实现 `app/game/modules/medal/handlers/stage.ts`）：`completeState>=gate`（`gate=param[0].max(2)`）且 `stage_in_spec` 命中关清单；`extraBattleInfo` 的键是复合键（真实样本 `"DETAILED,<key>,..."`、`"KILL_COUNT,char_4123_ela"`），按「键名含参数子串」聚合（与 DoctoratePy `mission.py:380-399` 同口径）；`enemyStats` 行形状 `{"Key":{enemyId,counterType},"Value":N}`，EnemyActiveLess 精确匹配 (enemyId,counterType) 且缺行按 0，KillSurvive 只看 enemyId；`LessDeploy` 是**严格 `<`**；`PassStageWithActiveTotal` 是跨关累计型（走 `dnExt.medal.counters`）；`PassStoryStageSome` 数关清单内 `dungeon.stages.*.state>=3` 的枚数。
- 写档形状（真实档实测）：多数模板 `val=[[1,1]]`；`PassStageWithLessDeploy`（3 枚）与 `PassStageWithDetailDiffCountMore`（1 枚）写 `val=[]`——这是内容包/官服的真实形状，不能统一成 `[[1,1]]`。
- 修法：`record_battle_stats` 里对 12 个达成型模板复用 `battle_template_done`，`PassStageWithActiveTotal` 走 `CUMULATIVE_BATTLE_TEMPLATES`；`battle_template_writes_val` 决定是否写 val；跳过 3 模板 6 枚（`PassStageWithReedResidue` 3、`PassStageWithDeadInLess` 2、`PassStageWithoutBossShield` 1）——参考实现是占位、无战报统计键证据，跳过不产生对拍差异。
- 顺带修掉跨切片缺陷：WAL op 210 重放顺序原为「先写 val 再补 fts」，`entry_done` 判真后 fts 永远补不回（kill -9 后累计型勋章「有进度没点亮」）；改为 counters→medals（补 fts）→vals，第一百一十七切片两族同样受益。
- 验证：真实档 26 枚 `val/fts/rts` 零差异、隐藏蛋章 3/5 未达成、25side 剧情章保持达成、12 模板各「反例不达成 + 正例达成 + 写档形状」、ActiveTotal 49→50、SIGKILL 重启 fts/val 恢复且不重复（49 项断言全绿）。
- 覆盖变化：引擎模板 37 → **51**，覆盖 1281 → **1320** 枚（78.6%）；剩余 122 模板 279 枚（最大两块：活动/沙盒 120 枚、rlv2/sbv 89 枚，均阻塞在未实现端点或活动计数器）。
### 10) 勋章危机 V1 分数 / 复刻轮换 / 签到累计 / 战役消费 32 枚（第一百二十切片）

- 现象：`CrisisStageScoreBeforeTime`（12）、`RecalRuneStageScoreSome`（16）、`TotalCheckinCount`（3）、`CampaignsDiamondLimit`（1）四族无分支，回算不点亮。
- 判据与数据源：① `CrisisStageScoreBeforeTime` —— 档案 `crisis.permanent.point` 是该赛季历史最高单场风险，官方在事件时刻用 `now()<=param[3]` 判窗口，回算等价为「point≥18 且同步时刻 ≤ deadline」；**不能**用 `pointList`（领奖时间戳，实测比勋章 `fts` 晚 26~53 秒）。② `RecalRuneStageScoreSome` 参数 `[seasonId, stageId, threshold]`，读 `recalRune.seasons.<season>.stage.<stage>.record`。③ `TotalCheckinCount` 进度 = `max(checkIn.showCount, 冻结基线 + 签到事件计数器)`，签到成功与 WAL 重放各 bump 一次（与切片 119 的 WAL 顺序修复呼应）。④ `CampaignsDiamondLimit` 要求 `campaignsV2` 分区存在 + 参战记录（`instances` 任一 `maxKills>0` 或 `campaignCurrentFee>0`）+ `campaignTotalFee>=1800`。
- 跳过 14 枚：`CrisisTempClearSome` 12（param 的 `rg1..rg13` 是任务组列表且参考 handler 不使用；真实进度来自「当日 `challenge.taskList` 全部领取」事件，本仓不写 dailyTask、`v1_challenge_reward_task` 从不写 fts ⇒ 事件不可触发）、`FullPotentialOverflow` 1、`PermUpgrade` 1（无数据源）。
  - **后续（第一百三十七/一百三十九切片）**：`CrisisUseAssist` 12 枚已由助战事件实现（见「细节 18」）；`CrisisTempClearSome` 12 枚经专轮调研判定「无数据源、不做」（见「细节 20」），故本行「跳过 14 枚」现为「跳过 14 枚 = CrisisTempClearSome 12 + FullPotentialOverflow 1 + PermUpgrade 1」。
- 验证：真实档 32 枚逐枚 `{val,fts,rts}` 零差异、首同步 delta 无 medal；危机三态、复刻 8/15/0 三档、战役三态、签到 359→360 + 二次不重复 + SIGKILL 重放不双计（30 项断言全绿）。
- 系统性偏差（重要，第一百二十三切片已逐族修正）：修前实测真实档首同步有 **15 枚**差异（不是 16/17）：`PassStageSome` **13** + `CharPotential` 1 + `JoinGameDays` 1；其中 12 枚被点亮 `fts`、3 枚只被改写 `val`，`stage_complete_02` 自第一百二十一 切片后已不再补建。逐族根因与修法见「细节 13」：PassStageSome 是事件驱动（官方只在活动期按通关事件累加，活动外复刻/重打不推进）、CharPotential 是潜能换算判据错误、JoinGameDays 是时间驱动（官方按登录日历日差推进，真实档 1729/1825 是 2025-04 导入冻结值而非反例）。这说明「回算式补算」与官服「事件驱动」在时间/条件上有系统差异，后续切片仍需逐族对拍而不是假设回算=官方。
- 覆盖变化：引擎模板 51 → **55**，覆盖 1320 → **1352** 枚（80.5%）。
### 11) 集齐章（`PreMedalIdList`，空 `Template` 80 枚）事件驱动（第一百二十一 切片）

- 现象：80 枚 `Template` 为空的勋章没有通路；此前审计记作「活动纪念章、需要活动→勋章映射」。调研（`docs/research/activity-medal-spec.md`）证伪：空 `Template` 集合与内容包 `PreMedalIdList` 非空集合 **1:1 重合（80/80）**，与活动表无关（活动表 `medalGroupId`/`ungroupedMedalIds` 只是 UI 分组）。
- 官方语义：真实档 17 枚已达成章的 `fts` == 「最后一张前置章 fts」（17/17 逐秒相等）；77 组中 16 组全达成 → 16/16 点亮，61 组未全 → 0/61；`stage_complete_02`（前置先达成、章后进表）至今 `fts=-1` ⇒ 只在「前置章达成事件」结算，登录不回溯。客户端无发章请求，属服务端权威副作用，**无阻塞端点**。
- 修法：`refresh_medals` 维护 `newly_finished: HashSet<String>`（第一轮两处写 `fts` 分支插入），第二轮集齐章逐枚门控 `if !pre.iter().any(|id| newly_finished.contains(id.as_str())) { continue; }`；已达成条目不动。原实现每轮无条件跑第二轮，会导致真实档首次登录补建 `stage_complete_02`（与官服差 1 枚，`docs/perf` 早有记录）。
- 验证：真实档 80 枚逐键与官服一致（17 达成、`stage_complete_02` null、63 未达成）；删前置章 `fts` 后同轮点亮且 `fts==now`；后续 syncData 逐字节稳定、delta 无 medal；SIGKILL 重启一致、stderr 空（26 项断言全绿）。
- 覆盖变化：集齐章 80 枚进入可达成通路，覆盖 1352 → **1432** 枚（85.3%）。
- 已知边界：曾被旧逻辑补发过的存档不回滚（符合官服「已达成不动」）；WAL 重放不补发集齐章（未构造历史 WAL 用例）。
### 12) mission 引擎数据口径对齐（第一百二十二切片）

- 动机：mission 路由判定此前已 OK（切片 108/109），但**引擎口径**与官服存档仍有多处偏差：目标位靠猜、HasChar 漏判精英阶段/职业筛选恒失败、事件与领取把超额进度夹回 target、周期奖励档位表不随期替换、SUB 关卡条件解锁链不常驻、特勤干员两桶无条件播种。
- 目标位 `target_of`：官方 `progress[0].target` 既不是恒 1 也不是「Param 里最大正整数」，而是按模板参数位取值。用内容包 1208 条任务参数 + 真实官服档 477 条任务节点全量对拍重写后 **0 差异**（HasChar/HasRoom=Param[1]、HasEquipment=Param[3]、`CompleteStage` 分支 0/2=Param[2]、分支 3/4=Param[1]、`StageWithAssistChar`/`NormalGacha`=Param[2]、`DiyComfort`=Param[1]…）；播种（SUB/周期/特勤周任务）、链式推进与回算共用同一口径。旧实现「最大正整数」会把 `sub_163` 的 target 写成 5000（官方 2）。
- 回算模板：`HasChar` 补 `Param[2]` 精英阶段门槛并返回真实命中数；**`Profession` 是 int 枚举**（`enum__Torappu_ProfessionCategory`，Amiya=32=CASTER），旧实现按字符串读恒空 ⇒ 带职业筛选的 HasChar 任务此前**永远无法完成**；`HasRoom`/`HasEquipment` 返回真实计数（`guide_54`=2/2、`sub_20004`=4）。
- 事件与领取不夹取：真实档已领取条目存在 `value>target`（`sub_11`=2/1、`guide_34`=12/1、`guide_64`=13000/5000、`guide_66`=22795/500），事件累加不再 `.min(target)`、领取写 `max(value,target)`、回算只增不减。
- 周期刷新：跨天/跨周把 `missionRewards.rewards.DAILY/WEEKLY` **整表替换**为当期奖励组档位 id（值 0），旧期 id 不保留（真实档 DAILY 恰为当期 `reward_daily_g_70` 10 个 id、WEEKLY 13 个）；手动兑换只接受当期组档位（旧期 id 防刷）。
- 解锁链：内容包 1208 条任务的 `UnlockCondition` **只有 `StageCondition` 一种**（59 条：SUB 14 / GUIDE 45）。链中任务在「前置已领、关卡条件后满足」时会永久卡 state=1，故每次关卡通关补扫 state 1→2，并补跑 SUB 组解锁（参考实现 `onStageCleared→syncSubMissions`），组头索引缓存避免每次扫全表。
- 特勤干员播种（裁决）：`SPECIAL_OPERATOR` / `SPECIAL_OPERATOR_WEEKLY` 只在玩家**拥有对应特勤干员**（`NodeUnlockMissionData.Value.MissionGroup` = 特勤干员 charId，命中 `troop.chars[].charId`）时播种，周任务另需 `ConstData.WeeklyTaskBoardUnlock`（main_03-08）已通关；真实官服档两个特勤干员都没有、也确实没有这两个桶 ⇒ 官方并非登录无条件播种（参考实现 init 全量补种是私服便利）。已存在的旧桶不删（不回滚纪律）。
- 裁决 Q6（`progress` 29 项重复）：保留归一化。硬证据：DoctorateTs 自身注释 `mission/logic.ts:1144-1149` 承认「原实现每次 init 都 push → `1.json` 已出现 29 份重复条目」；29 项只出现在 `state∈{1,2}` 的 11 个节点，477 条已领取节点 progress 长度全为 1；三个参考实现都只读 `progress[0]`。
- 遗留 2（ACTIVITY 盲发）：**按证据保留**。`activity_table.MissionData.CountEndTs` 3673/3701 为 -1，任务无窗口/进度字段；客户端 `ActivityMissionCheckRequest` 只带 `{missionIds,activityId}` 不上报进度，收紧必须与活动播种+进度通道（需新端点）一起落地，否则 98% 会被永久拒绝且不解决「未完成也发奖」。
- 验证：`tmp/slice-mission/probe.mjs` **87 断言全绿**（真实档首同步 oracle 18：missionGroups 270/OPENSERVER/MAIN/SUB 零差异、DAILY/WEEKLY 换当期组、档位表整表替换、无 SO 两桶、二次同步逐字节稳定；领取/链式/兑档/超额/幂等/SIGKILL WAL 20；跨天+3 天周末组/跨周 12；SO 门控 7；回算 7；解锁 sweep+事件不夹取 5；批量/自动/组/多组/活动 13）。门禁 build 0 warning、contract 310/348/309/348；syncData p50 未回退、battleFinish +0.5ms（解锁 sweep + SUB 同步，组头已缓存）。

### 13) 勋章事件驱动修正（第一百二十三切片）

- 动机：第一百二十切片记录的系统性偏差「回算真实档会补亮官服未点亮的章」修前实测为 **15 枚**（不是 16/17）：`PassStageSome` 13 + `CharPotential` 1 + `JoinGameDays` 1（12 枚点亮 fts、3 枚仅改写 val；`stage_complete_02` 已被切片 121 门控）。
- `PassStageSome`（13 枚）：官服只在**活动期间按通关事件**累加进度，活动结束后在主线/别传（retro 档案）复刻重打不再推进；存档 `dungeon.stages` 是历史累计状态，登录回算会把活动外通关补齐（`13d5_06` 官服 3/8 而 8 关全 state=3、`13side_07` 6/10 而 10/10、`22side_08` 6/8 而 7/8）。修法：回算路径退出；活动窗口取内容包 `activity_table.BasicInfo.<actId>.{StartTime,EndTime}`，`battleFinish` 在本场关卡命中清单且处在窗口内时把「清单内达标关卡数」写回 `val`（半程进度进 WAL op210 `vals`，达标写 `fts`）；活动外不复现，已有 `val` 冻结语义保留。
- `CharPotential`（1 枚）：官方 `getMethod` 文案「提升潜能至满级」= `potentialRank >= unlockParam[1]`；旧实现 `rank+1` 把 rank4 的 `char_286_cast3` 误计（`medal_growth_potential_03` 官服 0/2、本仓 1/2）。交叉验证 `_01` 三人 rank5 → 官服 3/3、`_02` ethan rank5 → 1/2。
- `JoinGameDays`（1 枚）：官方在 `syncData` 推进「加入游戏天数」（内嵌 Lua `rules/medal.lua:15-30,45-160`：日历日差、只推进存档已有条目、`fts>0` 不改、不凭空建条目），且用 **1-based 日历日差**（官服档 `joingame_01..05` 的 fts 反推：UTC+8 日差 99/364/729/1094/1459，+1 == 目标 100/365/730/1095/1460，5/5 命中；elapsed floor 全差 1）。真实档 `val=[[1729,1825]]` 是 2025-04 导入时的冻结值（latest medal fts=2025-01-22，之后私有服未再推进），不是「官方不推进」的反例；冻结时钟 1760000000 下该章点亮属时间驱动差异（dual-clock 1744900000 下 1812/1825 不点亮）。
- 集齐章事件丢失（QA4 M1）：`battleFinish` / 干员密录直写 `fts` 的路径把新达成 id 落 `dnExt.medal.pendingFinished`，`refresh_medals` 启动并入 `newly_finished`、结算后清空（中途 Err 保留重试）；WAL op210 重放臂同样落 pending。补 QA4 §5-2：集齐章点亮后插入 `newly_finished` 并结算到不动点（防嵌套前置）。
- 覆盖扩展：`SimpleTokenCountMoreInManyStages` 1 枚落地（`extraBattleInfo` 键名含统计名求和 ≥ 阈值、`val=[]` 与官服样本一致）；引擎模板 55 → **56**、覆盖 1432 → **1433** 枚（85.4%）。
- 保留（有证据）：`CrisisUseAssist` 12 + `CrisisV2UseAssist` 5（危机战斗走 `crisis.rs` 自己的 `battle_finish`、不经标准内核；V1 赛季→关卡映射在外部 `data/crisis*`，scope 内无法稳定映射）；`FullPotentialOverflow` 1（隐藏特殊节点反馈章，无字段/事件源）；`PermUpgrade` 1（肉鸽局内「印象固化」计数，rlv2 未实现）。`medalFinish` 达成本事件时机保留现状（`battleFinish`/`finishNormalGacha` 响应契约无 `pushMessage` 字段，改时机需扩契约形状；仅 2 枚带奖励组，syncData 补推一轮内可见）。
- 验证：`tmp/medal-align/probe.mjs` **54 断言全绿**——真实档首同步（1760000000）PassStageSome 13 + CharPotential 1 零差异、694 枚已达成逐字节不变、`stage_complete_02` 不补发；dual-clock 1744900000 下事件族零差异、JoinGameDays 1812/1825 不点亮；M1 live/WAL 双路径 + SIGKILL 恢复；活动窗口内 1/10→2/10→10/10 点亮、窗口外不推进；rewardMedal items+medalFinish+rts、重复空发；累计族 SIGKILL 重放不翻倍。qa4 `probe_rev.mjs` 22 PASS / 1 FAIL（唯一 FAIL 是原缺陷证据断言 B5，B4 已转 PASS）。



### 14) medalFinish 完成事件即时推送（Phase 1：公开招募 2 枚奖励组章，第一百三十一切片）

- 动机：细节 3 / 遗留 3 记录「官服在勋章完成事件瞬间推、本仓在下次 syncData 回算时补推」，toast 迟一拍；Phase 1 按 `docs/research/medal-finish-push-spec.md` §11 先把成本最小的招募族落到完成事件上。
- 数据：内容包 1679 枚勋章里只有 2 枚同时是「累计型」且带非空 `MedalRewardGroup`——`medal_player_recruitcount_03`（300 次，reward group `default`）与 `_05`（1000 次）。
- 实现：`medal_progress::settle_event_counter_medals(state, pkg, now, "RecruitCount")` 做**事件内定向结算**——读 `dnExt` 冻结基线 + 计数器，只对 `fts <= 0` 且进度达标的章写 `val=[[progress,target]]`（目标沿用存档已有值）与 `fts=now`，并把新达成 id 落 `pendingFinished`（集齐章事件不能丢）；返回「带奖励组」的 id。`recruit::finish_normal_gacha` 在 `record_recruit` 之后调用，`FinishOutcome` 增 `finished_medals`；shard 组装 `[{"path":"medalFinish","payload":{"idList":[...]}}]` 交给 `finish_normal_gacha_body`。WAL op115 payload 不变（重放确定性重算，`fts>0` 自动跳过、不推）。
- 契约：`/gacha/finishNormalGacha` 的 `response_layout.fields` 在 `char_get` 后加 `{name:push_message,wire:pushMessage,kind:json,source:compat}`，重新生成后计数不变（310/348/309/348）。
- 验证：`tmp/slice-medal-push/probe.mjs` **23 断言全绿**——基线 299 的 `_03` 一次招募后 `val=[[300,300]]/fts=冻结时间/rts=-1` 且同响应 push 恰一条；`_05`（基线 999）同理；已全达成、第二次招募、syncData 补推均为空；未同步直接 finish 也能事件内冻结基线；无奖励组章点亮只写状态不推送；真实档招募不改变任何勋章；kill -9 重启后保持、stderr 空。
- 遗留：Phase 2（12 个 battleFinish 里已有 `outcome.medals` 的 5 个端点加推）以真机抓包为门槛；Phase 3（计数器模板通用定向结算）暂缓；断连丢 toast 不重放（状态已落档，与既有口径一致）。

### 15) 活动/沙盒可回算勋章 5 模板（第一百三十二切片）

- 动机：`docs/research/activity-medal-implementation.md` 把 118 个未支持模板逐个判定为「可回算 6 / 需事件 12 / 无数据源 46」+ 相邻 2 个可回算；先做真实档能零差异对拍的 5 个模板（5 枚）。
- 数据与语义（`medal_progress.rs::evaluate_progress`）：`ActivityUnlockSiracusaArea` 数 `siracusaMap.area` 值 > 0 的清单区域（9/9）；`ActivityLikeOperaComment` 数 `siracusaMap.opera.like` 键数（10/10）；`ActivityTechTreeActive` 清单求交 `deepSea.techTrees`（5/5）；`ActivityTreasureGain` 参数 36 个全部带 `_rep`，先归一成基名再求交 `deepSea.treasures`（存档 42 键 = 36 基名 + 6 个 `_rep` 变体，36/36）；`CharmUnlock` 求交 `charm.charms`（48/48）。目标位取参数数量，缺省回退清单长度。
- 验证：`tmp/slice-medal-area/probe.mjs` **55 断言全绿**——真实档 5 枚 `{val,fts,rts}` 逐字节不变 + 勋章键集不增不减；半程档只增不减（5/9、3/10、3/5、30/36、40/48）且不提前点亮；条目缺失但分区已满时按达成补建 `val=[[目标,目标]]`、`fts=冻结时间`；kill -9 重放保持；stderr 空。
- 未做（有证据地保留）：`ActivityFinishCharCardTask`（按 task state==2 得 7、按 taskRing.state==3 得 10，正好对应两枚官服 val，需口径裁决）、`GainCarAccessories`（回算 34 会超官服事件时点 20/30）、`ActVecBreakV2PassStageBeforeTime`（缺首通时间戳，只能近似）；需事件族 12 模板/20 枚与无数据源 46 模板/81 枚见调研文档 §8 优先级。
- 引擎模板 56 → **61**，覆盖 1344 → 1349 枚（+集齐章 80 = 1429，85.1%）；审计判定计数不变（medal 面仍 147/80/24/10/14 = 275）。

### 16) 活动/矢量突破勋章 10 模板 18 枚（事件族 P1，第一百三十四切片）

- 动机：`docs/research/activity-medal-implementation.md` 把 118 个未支持模板分成「可回算 6 / 需事件 12 / 无数据源 46」，本切片落「需事件」里不需要新路由、且战报已有统计源的那一批：10 模板 18 枚。
- 数据：`medal_table.medalList[].unlockParam` 实测——单场 Flag 族 4 模板 8 枚（`ActivityPassStageWithSimpleTokenCountMore` 2、`ActVecBreakV2LevelSimpleEventAtLeast` 4、`ActVecBreakV2PassStageWithEnemyKilled` 1、`ActVecBreakV2PassStageWithSkillUsed` 1），累计族 6 模板 10 枚（`ActivityKilledTotal` 3、`ActivityBattleHeal` 1、`ActivityCutTree` 1、`ActivityConfinementTotal` 1、`Act25SideSimpleEventAtLeast` 1、`ActVecBreakV2SimpleEventAtLeast` 3）。
- 语义：Flag 族 `param[0]` 是活动 id（不是门槛），`battle_template_done` 头部按模板分流到 `activity_flag_done`；累计族 `counter_key=模板|活动[|统计键]`，`cumulative_battle_delta` 增 `pkg/now` 两参并以 `activity_cumulative_gate` 门控（关卡属于该活动 + 活动窗口覆盖 now + `completeState>=2`）。活动归属先按 `stage_activity_id` 前缀、回退 `stage_table.Stages[zoneId]` → `activity_table.ZoneToActivity`。`ActivityKilledTotal` 只数 `HP_ZERO`（参考实现 `DoctoratePy/server/mission.py:877` 同口径）；`ActivityBattleHeal` 读 `battleData.stats.totalHeal`（`BattleMedalStats` 增 `total_heal`）。
- 实现：`crates/dtnext-rules/src/progression/medal_progress.rs`（10 模板常量 + `activity_flag_done`/`stage_belongs_to_activity`/`activity_cumulative_gate` + 6 条 `cumulative_target`/`counter_key`/`cumulative_battle_delta`/`evaluate_progress` 分支）、`crates/dtnext-rules/src/combat/battle.rs`（`battle_stats_payload` 三元组）。无 WAL、无契约改动。
- 验证：`tmp/s134/probe.mjs` **63 断言全绿**——A act35side/frozen 1756500000、B act3break/1791500000、C act1break/1748000000、D act48side/1768000000（含非活动关反例、20 杀不建半程、50 杀补 `[[50,50]]`、治疗 500000 补 `[[500000,500000]]`）、E 窗口外不创建、F 真实档旧半程条目逐字节不变；kill -9 WAL 重放稳定、各 case stderr 空。PERF syncData p50 20.13 / p95 25.30ms。
- 未验证（WEAK）：`ActivityCutTree`、`ActivityConfinementTotal`、`Act25SideSimpleEventAtLeast` 的活动关卡已从现内容包 `stage_table` 移除，无法开战，只做静态核对（与已测 `ActivityKilledTotal` 共用 `battle_info_stat` 分支）；`ActVecBreakV2SimpleEventAtLeast` 的 `param[1]`（1/3）含义未明已忽略；Flag 族不做活动窗口门控（与既有单场族一致）。
- 引擎模板 61 → **71**，覆盖 1429 → **1447** 枚（86.2%）；审计判定计数不变（medal/mission 面仍 8/0/0/0/0）。

### 17) 活动/沙盒勋章 P2 三模板 6 枚（第一百三十五切片）

- 动机：第一百三十二/一百三十四切片落完「可回算 5 枚」与「需事件 P1 18 枚」后，[activity-medal-implementation.md](../research/activity-medal-implementation.md) 的 P2 还剩三个只读存档的模板；本轮按「官服 val 是事件时点冻结值、回算只保证达成正确」的口径落地。
- 数据：`medal_activity_21side_10/105`（`ActivityFinishCharCardTask`，参数 `[7]`/`[10]`，真实档 val `[[7,7]]`/`[[10,10]]`）、`medal_activity_20side_05/055`（`GainCarAccessories`，参数 `[34 件自走车装备清单, 20/30]`，val `[[20,20]]`/`[[30,30]]`）、`medal_activity_act1break_055/act2break_055`（`ActVecBreakV2PassStageBeforeTime`，参数 `[活动, 3, 12 关清单, deadline]`，真实档无条目）。
- 语义：`ActivityFinishCharCardTask` 进度 = `siracusaMap.card` 中「所有 taskRing.state==3」的角色数（真实档 10；用 `task.state==2` 口径只得 7，与第二枚官服 val 矛盾）；`GainCarAccessories` 进度 = 清单与 `car.accessories` 求交（真实档 34）；`ActVecBreakV2PassStageBeforeTime` 进度 = 清单内 `dungeon.stages[state] >= 门槛` 的关数，**目标 = 清单关数**（数据无目标位），`now > deadline` 时返回 None（过期不可达，且不改小已有 val）。
- 实现：`crates/dtnext-rules/src/progression/medal_progress.rs::evaluate_progress` 三个分支（约 100 行），复用「进度只增不减 / 不夹目标 / 半程不建条目 / `fts>0` 冻结」框架；无事件、无 WAL、无契约改动。
- 验证：`tmp/s135/probe.mjs` **50 断言全绿**——A 真实档 6 枚零差异 + 勋章总数不变；B 自走车 18 件半程不建 → 21 件 `[[21,20]]` → 34 件两枚一次点亮；C 卡片 7 人 `[[7,7]]`、10 人 `[[10,10]]`、缺分区不 panic；D 核心突破 5/12 不建、12/12 截止前 `[[12,12]]`、截止后不建；E kill -9 保持；G 已有半程条目更新且未达标不补 fts；H 截止边界。PERF syncData p50 39.18 / p95 66.11ms。
- 未验证（WEAK）：两族官服 val 为事件时点冻结值，新档回算会写入当前总数（超过目标），达成状态一致但 val 形状不同；`ActVecBreakV2PassStageBeforeTime` 的 deadline 不可验真（存档无首通时间戳），截止后一律不点亮属保守口径。
- 引擎模板 71 → **74**、覆盖 1447 → **1453 枚（86.5%）**；审计判定计数不变。
### 18) 危机合约助战勋章 `CrisisUseAssist` 12 + `CrisisV2UseAssist` 5（第一百三十七切片）

- 动机：危机族最后一组「需战斗事件」的章——17 枚 `*UseAssist`，参数形如 `["rune_season_<n>_1","5"]` / `["crisis_v2_season_<n>_1","5"]`（赛季 + 目标次数）。真实官服档 val 形如 `[[1,5]]`，另有 4 枚条目不存在。
- 数据源：危机战斗端点此前不记录助战。客户端 `CrisisV1/V2BattleStartRequest` 继承 `CrisisStartBattleBaseRequest`（含 `squad`/`assistFriend`），但契约只声明 `stageId`/`rune`（V2 为 `mapId`/`runeSlots`）⇒ 与 V2 battleFinish 同一先例：从原始 JSON 只读 `assistFriend`（非 null / 非空串 = 用助战），不改契约。
- 实现：`net/server.rs::battle_assist_used`；`crisis.rs` 把 `usedAssist` 写进 v1Pending/v2Pending；V1 finish 有 pending 即计数（无战报可判通关），V2 仅 `completeState>=3` 计数；`medal_progress.rs::record_crisis_assist` 落 `dnExt.medal.counters`（键 `模板|赛季`），evaluate 两分支目标取 `param[1]`。WAL start payload 带 `usedAssist`，重放可复现。
- 验证：`tmp/s137/probe.mjs` **171 断言全绿**——真实档 17 枚逐枚 `{val,fts,rts}` 零差异；当前赛季 4 次不亮 / 5 次点亮 `[[5,5]]` / 6 次冻结；未用助战不亮；V2 失败战不计数；kill -9 不翻倍；两次 sync 稳定。
- 已知偏差（WEAK）：V1 无战报，「带助战但失败」也会 +1（官方条件含通关）；V2 `completeState=2` 不计（严格 3 星）；`assistFriend` 形状未抓真实包。

### 19) 活动勋章 `ActVecBreakV2PassStageWithBuff`（`act3break_055`，第一百三十八切片）

- 语义：12 个核心突破关全部首通，且**首通那一场**携带的战备补给都在允许的 8 个 rune（`act3break_rune01..08`）内。参数 `[门槛, 12 关清单, 目标数, 允许 rune 清单]`。
- 难点：客户端 `activatedBuff` 元素是 `activity_table.TypeActVecBreakV2Data[赛季].BattleBuffDict` 的 rune id、只保留最新一份；battleStart/finish 都不带 buff 列表 ⇒ 必须开战快照。
- 实现：`vec_break.rs` 在 `offense_start` 把 `activatedBuff ∩ BattleBuffDict` 写进 dnExt marker（过滤 `defend_finish` 注入的 stageId 脏元素）；首通（首次 3 星）落逐关快照 `dnExt.vecBreak.medalClear.<stageId>`；`medal_progress.rs` 新增分支逐关判定 subset；WAL start/finish payload 带 `buffSnapshot`/`firstClear`/`medal_clear_snapshot`，旧 WAL 缺字段跳过不回填。
- 验证：`tmp/s138/probe.mjs` **54 断言全绿**——真实档首同步零变更、`val=[[12,12]]`、重复通关不计数、非法 rune 不可补救、半程不建条目、kill -9 重放不翻倍、dnExt 不泄漏。
- 未验证（WEAK）：战报内 buff 口径未证实（只信开战快照）；「完成」按首次 3 星；旧档不回算；模板不校验活动窗口。

### 20) `CrisisTempClearSome` 12 枚：结论「不做」（第一百三十九轮调研，未改代码）

- 结论：**忠实实现不可行，且从现有端点事件也无法回算**，维持跳过。
- 证据：内容包 12 枚只有 `unlockParam=[赛季, "rg1..rg13", "10"]` 与 GetMethod，无任务条件；官服档 `crisis.season.<s>.temporary.challenge.taskList` 只保留最后一天 `dailyTask_N`（形状 `{fts,rts}`），4_1/6_1 的 `dailyTask.rts` 与 `temporary.pointList["8"]` 逐秒相等，12 枚 `val[0][0]=0..7/10` 且 `fts` 全 -1——官方只留累计天数、无逐日明细。
- 数据源查无：`data/crisis/cc*.json` 的 tempStageGroup 全空、无 `dailyTask`/`rgN`；schema 只有 8 个危机类；2.7.71 客户端已无 V1 协议/UI 入口；Lua/OpenBachelorS/opendoctoratepy 均无实现（DoctorateTs 的 `crisis-v1-claims.ts` 把 `permanent.normalTask` 当每日任务属错误建模）。本仓全仓 `grep dailyTask/CrisisTempClearSome = 0`，`v1_challenge_reward_task` 要求 `fts>=0` 而全仓无代码写该 `fts`，新赛季调用是 no-op。
- 若将来要做，需先自建「每日轮换任务定义 + temporary 每日状态 + dailyTask 领取写入 + dnExt 按赛季+游戏日去重计数」，且无权威来源、无真机可验。导入的官服档里既有 `val` 由 `fts>0` 冻结，不会回退。
### 21) 成长静态族勋章 3 模板 15 枚（第一百四十三切片）

- 范围：`CharSkillCount` 7 枚（`medal_growth_skill_01..07`，参数 `[目标, 7]`，目标 1/25/60/75/100/200/300）、`CharEvolvePhase` 2 枚（`medal_rogue_5_12`=char_4195_radian、`medal_rogue_6_12`=char_4230_mcnist，参数 `[charId, "2"]`）、`GainSixStarGroupPoint` 6 枚（`medal_stage_sixstarpoint_01/015/02/025/03/035`，参数 `[main_15/16/17, 7 或 15]`）。
- 语义：`CharSkillCount` 数 `troop.chars[*].mainSkillLvl>=param[1]` 的干员数；`CharEvolvePhase` 按 **charId**（不是 instId）找任一 `evolvePhase>=param[1]`，进度 1/1；`GainSixStarGroupPoint` 读 `dungeon.sixStar.groups.<group>.point`（客户端 `PlayerSixStar.groups → PlayerSixStarMilestone.point`），分区/群缺失不建条目。
- 官服对拍锚点：真实档 `troop.chars` 317 人、`mainSkillLvl>=7` 恰 **134**，与官服 `medal_growth_skill_06` 的 `val=[[134,200]]` 精确吻合 ⇒ 官服写「达成时的进度值」且**不夹目标**，与引擎既有框架一致。
- 实现：`crates/dtnext-rules/src/progression/medal_progress.rs::evaluate_progress` 三个分支，复用「半程不建条目 / 进度只增不减 / `fts>0` 冻结」；无事件、无 WAL、无契约改动。
- 验证：`tmp/s144/probe.mjs` **54 断言全绿**——真实档 1190 枚零差异（5 枚已达成逐字节不变、`skill_06` 保持 `[[134,200]]`）；删条目重建 5 枚点亮 `[[134,1..100]]`、134<200/300 不建；全员 7 级 317 人一次点亮 06/07 且 kill -9 重启不变；进化 E1 不亮、E2 点亮 `[[1,1]]`；`sixStar` point=7/15 分别点亮对应两枚；无奖励组不推 `medalFinish`。PERF syncData p50 22ms / p95 36ms。
- 未验证：`GainSixStarGroupPoint` 只读 `point`，不校验 `rewards/state`（官方是否要求领奖未证实）；官方 `val` 是事件时点冻结值，回算会写当前总数（达成状态一致、数值可能超目标）。

### 22) 集成战略静态族勋章 5 模板 28 枚（第一百四十四切片）

- 范围：`Rlv2PassNode` 4 枚（medal_rogue_1..4_02，参数 `[rogue_N, 200]`）、`Rlv2EndingCollect` 6 枚（medal_rogue_1..6_03 与同族，参数 `[主题, 2]`）、`Rlv2CollectRelic` 6 枚（..._07，参数 `[主题, 100]`）、`Rlv2GetTeamReward` 6 枚（..._09，参数 `[主题, 3]`）、`Rlv2BpLevel` 6 枚（medal_rogue_1..4_10 + rogue_3/4_03，参数 `[主题, 65]`）。
- 数据源：`rlv2.outer.<theme>`——`record.stageCnt`（关卡→通关次数）、`record.endingCnt.<mode>.<endingId>`、`collect.relic.<relicId>.state`、`monthTeam.reward`、`bp.point`（源流堆栈累计点数）。本仓尚无 rlv2 玩法端点写这些分区，本切片属「引擎侧先就绪 + 导入档回算」。
- 语义：`Rlv2PassNode` 进度 = `stageCnt` 各值合计（重复通关累计；官服 `val` 211/226/201/215 是达成时冻结值，当前合计只更大）；`Rlv2EndingCollect` = NORMAL + MONTH_TEAM 两模式结局 id 去重并集（GetMethod「常规行动或实践者列表/月度小队下」，EASY/CHALLENGE/HARD 不计）；`Rlv2CollectRelic` = `collect.relic` 里 `state==2` 件数；`Rlv2GetTeamReward` = `monthTeam.reward` 键数；`Rlv2BpLevel` = 按 `roguelike_topic_table.Details.<theme>.Milestones[].{Level,TokenNum}` 取 tokenNum ≤ `bp.point` 的最高 Level。
- 官服对拍锚点：rogue_1..4 的 `bp.reward` 键数 155/170/155/140 与按 `bp.point` 55000/61000/55000/49000 换算出的等级逐枚相等 ⇒ `point` 是累计点数、阈值换算口径正确；20 枚已达成章 `fts>0` 全部冻结、rogue_5/6 八枚在存档无数据。
- 实现：`crates/dtnext-rules/src/progression/medal_progress.rs`——`Rlv2Theme` 快照 + `load_rlv2`（一次读 `rlv2.outer` 全部主题）+ `rlv2_bp_level` + `evaluate_progress` 五分支；复用「半程不建条目 / 进度只增不减 / `fts>0` 冻结」；无事件、无 WAL、无契约改动。
- 验证：`tmp/s144/probe.mjs` **99 断言全绿**——真实档勋章分区逐字节不变（`JoinGameDays` 随冻结时钟推进，单列断言）、20 枚已达成逐字节一致、rogue_5/6 不建条目、二次同步稳定；零进度整分区不变；半程/恰好达标逐项分界（199/200 节点、NORMAL+MONTH_TEAM 2/3 结局且 EASY/CHALLENGE 不计、state==1 不计 99/100 收藏品、2/3 委托、18600→64 级 / 19000→65 级）；既有条目半程只改 val 不点亮、到目标点亮；kill -9 重启保持；无奖励组不推 `medalFinish`。PERF syncData p50 18-21ms / p95 21-26ms（三次 fresh 复跑）。
- 未验证：BP 等级不校验 `MaxBpLevel`/赛季上限；`stageCnt` 合计口径未与官服事件流逐笔对拍（只有冻结 val 的兼容性证据）；本仓 rlv2 端点写入分区后需真机回归「进度推进 → 勋章点亮」链路。

### 23) 生息演算 Sbv2 静态勋章 9 模板 10 枚（第一百四十五切片）

- 范围：medal_sandbox_1_02/03/05/06/07/09/10/11/12/125，对应 `Sbv2UpgradeBase` / `Sbv2FinishQuest` / `Sbv2UnlockCook` / `Sbv2PlaceBuilding` / `Sbv2PassRiftLevel` / `Sbv2CatchAnimal` / `Sbv2UnlockTech` / `Sbv2SurviveDays` / `Sbv2KillBoss`。
- 数据源：`sandboxPerm.template.SANDBOX_V2.<主题>`（主题 `sandbox_1`）。真实档 `D:/develop/DoctorateTs/data/user/databases/1.json` 的该分区为空（Sbv2 12 枚里 9 枚是已达成冻结值）；字段级 oracle 来自参考存档 `D:/develop/ref/LocalArknights/user.json`（127 个节点、baseLv=8、bossKill 17、cook.book 53、tech.unlock 54、quest.complete 含 `mainline3c`、build.animal 满仓、riftInfo.difficultyLvMax 为 `{"hunt_dungeon_1":7,"random_dungeon_1":7}`）与 `D:/develop/ref/OpenBachelorS/data/sandbox_tmpl.json:6592`。
- 语义：`Sbv2UpgradeBase` 进度 = `base.baseLv`；`Sbv2FinishQuest` 判 `quest.complete` 精确含参数（实证元素即 `mainline3c`，不做过宽前缀）；`Sbv2UnlockCook` = `cook.book` 键数；`Sbv2PlaceBuilding` 扫 `main.stage.node[*].building[].key` 是否命中参数建筑 id；`Sbv2PassRiftLevel` 解析参数 `difficulty_3` 的等级 3，判任一地图的 `difficultyLvMax` 值 >= 3；`Sbv2CatchAnimal` = `build.animal` 里参数清单动物 id 的只数和（清单为空时统计全部）；`Sbv2UnlockTech` = `tech.unlock` 长度；`Sbv2SurviveDays` = 各主题 `main.game.day` 的最大值（`challenge` 模式只统计 `status.isChallenge==true` 的局，无匹配主题返回 None）；`Sbv2KillBoss` = `base.bossKill` 长度。
- 跳过：`Sbv2BattleFinishWithChar` 1 枚（参数 `[sandbox_1, char_4023_rfalcn, 10]`，存档无按干员战斗计数）；`Sbv2PassRiftCount` 1 枚（`riftInfo` 只有 teamLv/fixFinish/reserveTimes/difficultyLvMax，没有探索次数；`difficultyLvMax` 只有 hunt/random 两张图、键数最大 2，参考实现按值求和会把一次高难度通关当成多次探索，按「无数据源」跳过）。
- 实现：`crates/dtnext-rules/src/progression/medal_progress.rs`——`sandbox_v2_topic`（按主题取分区）/`sandbox_v2_topics`（取全部主题，缺失回 `{}`）两个读取器 + `evaluate_progress` 九分支；复用「半程不建条目 / 进度只增不减 / `fts>0` 冻结」；无事件、无 WAL、无契约改动。
- 验证：临时 Rust example 探针（`crates/dtnext-rules/examples/tmp_s145_probe.rs`，跑完已删）**61 断言全绿**——真实档 26 枚沙盒章逐条零差异、勋章总数 1190、全场变更 id 仅 `medal_player_joingame_06`；九个模板的半程/达标正反例、`build.animal` 不夹目标且节点 `enemy_*` 不计、无分区不 panic、二次同步稳定、既有半程条目只改 val 不点亮；syncData release first 28.9ms / steady 14.1ms（debug 构建 284/183ms）。
- 未验证：`Sbv2SurviveDays` 是否应读 `summary.<topic>.day` / `inChallenge`（现取 `main.game.day` 与 `status.isChallenge`，参考存档两者一致）；`Sbv2CatchAnimal` 取已捕获库存与参考实现读节点口径不同（参数命名空间决定了前者）；`Sbv2PlaceBuilding` 只认 `node.building`，不认 `build.book` 的图纸存量。
- **语义修正（第一百四十八切片，见「细节 25」）**：本节 4 处口径随后被官方真实抓包 `1002.json`、官方客户端类与内容表推翻——`Sbv2SurviveDays` 应读 `challenge.best.day`、`Sbv2PassRiftLevel` 只认 `random_dungeon_*`、`Sbv2CatchAnimal` 应合并兽栏 `node.animal`、`Sbv2FinishQuest` 应精确匹配；`sandbox_v2_topics` 已删除。

### 24) 生息演算 Sbv3 静态勋章 7 模板 7 枚（第一百四十七/一百四十八切片）

- 范围：medal_sandbox_2_03/04/06/08/09/10/11，对应 `Sbv3BaseUpgrade` / `Sbv3QuestFinish` / `Sbv3GainCookbook` / `Sbv3ClearDebris` / `Sbv3PassDungeon` / `Sbv3TechUnlock` / `Sbv3DeployBuilding`。
- 数据源：`sandboxPerm.template.SANDBOX_V3.<主题>`（主题 `sandbox_2`）。真实档该分区为空；字段级 oracle 来自参考存档 `D:/develop/ref/LocalArknights/user.json` 的 `SANDBOX_V3.sandbox_2`——`base.level=12`、`base.debris` 43 条、`inventory.cookbook` 21、`tech.unlock` 57、`dungeon.difficulty_0..5` 全 `state=2`、`quest.complete` 为 questLine id（`mainline1..4`）；另可回退 `summary.SANDBOX_V3.<主题>.baseLv`。
- 语义：`Sbv3BaseUpgrade` = `base.level`（缺失回退 `summary.baseLv`）；`Sbv3QuestFinish` 按 questLine 语义判主线完成（参数是任务 id 如 `mainline4_7`，`quest.complete` 存 line id `mainline4`；任务 id 去掉末段数字得 line，line 命中即计，另兼容 `quest.pending` 中同 id 且 `state>=1`）；`Sbv3GainCookbook` = `inventory.cookbook` 键数；`Sbv3ClearDebris` = `base.debris` 条数；`Sbv3PassDungeon` = `dungeon.difficulty.difficulty_<n>` 中 `state>=2` 且 `n >= param[2]` 的关卡数；`Sbv3TechUnlock` = `tech.unlock` 长度；`Sbv3DeployBuilding` = `base.building` 里装饰建筑个数（参数 `[主题,"DECORATION",目标]`，`kind!=DECORATION` 返回 None）。
- 装饰建筑识别：内容表 `sandbox_perm_table.json` 的 `baseTrapData[].trapType==5 (DECORATION)` 是权威口径，但该表只备份 `BasicInfo(2)`/`ItemData(632)` 两个索引、`questData`/`baseTrapData` 在嵌套字典里，本仓数据层 `Record` 无嵌套字典读取器 ⇒ 暂按 itemId 前缀 `<主题>_building_base_decoration` 判定（现内容包 20 个 DECORATION item 全部命中该前缀），代码注释已标注。
- 跳过：`Sbv3BattleTaskCount` 2_05、`Sbv3ElectricScore` 2_07、`Sbv3DungeonKillEnemyType` 2_12/2_125（共 3 模板 4 枚）——存档只有当前局 `current.save` 字段（`battleTaskCount`/`electricScore`/`killEnemyType`），没有终身静态计数，只能事件驱动，按「不做」记录。
- 实现：`crates/dtnext-rules/src/progression/medal_progress.rs`——`sandbox_v3_topic` 读取器 + `evaluate_progress` 七分支；复用「半程不建条目 / 进度只增不减 / `fts>0` 冻结」；无事件、无 WAL、无契约改动。
- 验证：临时 Rust example 探针（`crates/dtnext-rules/examples/tmp_s147_probe.rs`，跑完已删）**54 断言全绿**（与「细节 25」共用）；真实档 1190 枚零差异、不造 Sbv3 条目；参考档删条目重算 12/21/43/6/57 保持 `fts=-1`（未达标）、line id 与 pending 完成态点亮、2/3 装饰建筑分界、缺分区不 panic；release syncData first 35.9ms / steady 15.9ms。

### 25) 沙盒勋章语义修正（第一百四十八切片，QA9 对拍）

- 触发：QA9（`tmp/qa9/REPORT.md`，173 断言探针）+ `docs/research/sandbox-v2v3-medal-semantics.md`，证据分级：官方客户端类（`PlayerSandboxV2*.cs`）、官方真实抓包 `D:/develop/DoctorateTs/reference/tmp/account/syncData/1002.json`（含 Sbv2 真实进度）、内容表 `sandbox_perm_table.json`/`sandbox_table.json`。
- 修正 ① `Sbv2SurviveDays`：改读 `challenge.best.day`（历史最佳险途天数），并只取 `param[0]` 主题；进度 = `max(challenge.best.day, status.isChallenge ? main.game.day : 0)`。旧实现跨主题扫 `main.game.day`，在官方档（`challenge.best.day=99999`、`main.game.day=1`）上永远不计。
- 修正 ② `Sbv2PassRiftLevel`：只统计 `riftInfo.difficultyLvMax` 中 `random_dungeon_*` 键的值（百变陌域），`hunt_dungeon_*`（狩猎陌域）不计；难度等级仍从参数 `difficulty_3` 解析。内容表 `difficulty_3.riftId=random_dungeon_1`、`hunt_difficulty_3.riftId=hunt_dungeon_1` 是两套地图。
- 修正 ③ `Sbv2CatchAnimal`：进度 = `main.stage.node[*].animal[].enemy[]` 里命中参数清单的 `count` 之和 + `build.animal` 里命中清单的存量（兽栏已放入 + 道具库存两处）；旧实现只读 `build.animal`，官方真实档该项全 0 而 `node.animal` 有 `sandbox_1_animal_7 count=1`（`medal_sandbox_1_09` 已达成）。
- 修正 ④ `Sbv2FinishQuest`：`quest.complete` 精确匹配参数（去掉 `starts_with("参数_")` 前缀推断；内容数据无 `mainline3c_*` 这样的子任务）。
- 修正 ⑤ `Sbv3QuestFinish`：见「细节 24」questLine 映射（原实现直接判 `quest.complete` 是否含任务 id，官方档只有 line id ⇒ 永远不亮）。
- 新增 ⑥ `Sbv3DeployBuilding`（2_10，1 枚）：见「细节 24」。
- 回归：真实档 1190 枚零差异（唯一变更 `medal_player_joingame_06`）、官方真实抓包 `1002.json` 勋章分区逐字节不变且 `medal_sandbox_1_09` 保持已达成；`cd /d D:\develop\DoctorateNext && .\scripts\env.ps1; cargo build --release -p dtnext-bin` 后 54 断言全绿；contract 310/348/309/348。
- 教训：真实档 `fts>0` 冻结会把错误的回算口径完全隐藏（真实档 Sbv2 分区为空、10 枚已达成），必须用「带真进度的官方抓包 / 参考存档 + 删条目重算」才能暴露；`docs/audit/mission.md` 的语义描述必须与代码同步，否则下一轮还会照着旧口径修。
- 未验证：`Sbv3DeployBuilding` 依赖 itemId 命名约定而非内容表 trapType；`Sbv2CatchAnimal` 是否应去重（同一动物多节点重复捕获）；`challenge.best.day` 与「当前挑战局天数」取 max 在跨局场景是否等价（无真机验证）。

### 26) 官服真实存档对拍修正勋章口径（第一百五十一 切片）

- 触发：用户授权的 checkin 云端账号（zhu1w6qn / uid 230847132）抓取官服真实存档（971,634B、60 分区、medal 1204 枚 / 48 枚 `fts>0`），以「seed 导入 → 删除 `medal.medals` → 重算 → 逐枚对比」对拍；抓档链路与脚本见 `docs/research/official-save-medal-recalc.md`。
- 结果：修复前重算 35 枚已达成，其中 5 枚官服未达成（误点亮）；修复后 30 枚，与旧输出相差恰好这 5 枚，无新增漏达成、无 val 回退。官服原样导入（case A）1204 枚只有 `medal_player_joingame_08` 的进度差 19 天（官服档抓取前 19 天最后一次同步，JoinGameDays 自那时停滞），其余逐字节一致。
- 修正 ① `BuildingGotFurnitureThemeCount`（`medal_build_furniset_01..05`）：官服口径「集齐的主题数」= 拥有的该主题家具件数 ≥ 内容包该主题件数。官服档 142 件家具 / 13 个主题，集齐 4 个（`furniM_set_basicRoom` 15/15、`furni_set_photoStudio` 19/19、`furni_set_snowVenue` 18/18、`furni_set_warehouse` 12/12），官服 val `[[4,5]]`/`[[4,10]]`；旧实现数去重主题数 13 ⇒ 两枚误点亮。实现：`furniture.rs::FurnitureIndex` 增 `theme_totals` / `theme_total()` / `complete_theme_count()`，`furniture_theme_count` 改为调用它（`insert()` 同步维护主题总数）。
- 修正 ② `CharmUnlock`（`medal_activity_12side_11`）与 `GainCarAccessories`（`medal_activity_20side_05/055`）退出回算：官服档 `charm.charms` 恰好 48 键且与参数清单完全一致、值全 1，官服 val 却是 `[[1,48]]` `fts=-1`；`car.accessories` 已有清单全部 34 件，官服 val `[[0,20]]`/`[[0,30]]`。⇒ 官方口径是「活动期内新获取事件计数」，不是拥有量；存档无获得时间，本仓也无解锁标志物/获取自走车装备的端点，回算只能造误达成。两条活动窗口（`act12side` 1627963200–1629748799、`act20side` 1660190400–1661975999）均已关闭，窗口门控也只能做到「不回算」。实现：两个分支直接 `None`，保留存档原值、待有事件源再按窗口累加。
- 修正 ③ `Sbv3BaseUpgrade`（`medal_sandbox_2_03`）：去掉 `summary.SANDBOX_V3.<主题>.baseLv` 回退。官服档 `SANDBOX_V3.sandbox_2=null`、`summary.baseLv=1`，官服 val 却是 `[[0,5]]` ⇒ 只认主题档 `base.level`（无档按 0）；旧回退会把 0 写成 1（case A 的第二个差异，修复后消失）。
- 验证：`tmp/s151/probe.mjs` **28 断言全绿**（A 原样导入：id 集合/custom 不变、唯一差异 `joingame_08` 只涨进度；B 删分区重算：相对旧输出恰少 5 枚、0 误达成、无新增漏达成、已达成 val 不回退；C 5 条半程条目逐字节保留、额外条目全部 `fts>0`；D `furniset_01` 回算 `val=[[4,1]]` 且点亮；全 case stderr 空）；`tmp/s151/probe-real.mjs` **5 断言全绿**（真实档 `1.json` 1190 枚：无删除、唯一新增 `medal_player_joingame_07`、共有差异只有 `joingame_06` 的时间门槛新达成、二次同步逐字节相同）。
- 覆盖：引擎模板 101 → **99**、覆盖 1531 → **1528 枚（91.0%）**、未支持 148 → **151 枚 / 75 模板**。删档实验里 18 枚「官服已达成而未重建」是实验固有损失（删 `medals` 会连 `dnExt` 计数器基线一起丢，计数器族无法从存档反推历史），修复前后一致，不属回归。
- 教训：验证 oracle 的强度决定结论强度——「真实档零差异」对 `fts>0` 已冻结的章是弱检查；必须用「带真进度的官服档 + 删档重算」才能暴露确定性误达成。另：字段结构相似的参考实现只能给线索，口径裁决要官服数值。
- 未验证/后续：只有 1 个官服样本（level 60 小号），高等级/活动进行中的窗口内行为未验证；「半程不建条目」口径不变（官服有 `[[4,5]]` 这类半程条目，我们仍不凭空补建）；`CharmUnlock` / `GainCarAccessories` 真正支持需先有对应事件端点（本轮不新增端点）。

### 27) Sbv3 成就桥接勋章 2 模板 2 枚（第一百五十六切片）

- 背景：第一百四十七切片按「只有当前局字段」跳过 `Sbv3BattleTaskCount`（`medal_sandbox_2_05`，param `["sandbox_2","20"]`）与 `Sbv3ElectricScore`（`medal_sandbox_2_07`，param `["sandbox_2","3000"]`）；第一百四十一轮调研（`docs/research/sandbox-perm-and-stale-audit.md` §2.4/2.5）找到可只读桥接的成就字段。
- 字段（客户端 `PlayerSandboxV3Collect` → `sandboxPerm.template.SANDBOX_V3.<主题>.collect`）：`pending.achievement: {成就id: [cur, max]}`、`complete.achievement: [成就id]`。
- 口径：`complete` 含成就 → 进度取内容表成就阈值（`achieve_3_26`=「累计完成 50 个关卡内任务」→ 50；`achieve_2_3`=「能源产能达到 4000」→ 4000）；否则取 `pending[id][0]`；无条目或 `cur<=0` 不建条目（不写 0 进度）。勋章目标仍取 `unlockParam[1]`（20 / 3000），达成时 `val=[[progress,target]]`、`fts=now`，进度只增不减、达成后冻结。
- 版本陷阱：同名成就 id 在 V2/V3 含义不同（V2 `achieve_3_26` 是「参加 7 次庆典比赛」、`achieve_2_3` 是「部署 8 个种植箱集群」），桥接只按 V3 内容表解释，不能拿 V2 抓包当 oracle。
- 边界：桥接只服务导入档；本仓没有 sbv 玩法路由，自建进度仍需要任务领奖事件（未实现）。成就阈值 50/4000 都高于勋章阈值 20/3000，因此桥接给的是「已完成」下界而非完整进度条。
- 验证：`tmp/s156/probe.mjs` 21 PASS/0 FAIL —— 真实档（无 SANDBOX_V3 档）不新增两枚（唯一新增是时间驱动的 `medal_player_joingame_07`）；pending 半程更新既有条目 `[[7,20]]`/`[[1200,3000]]` 不点亮；pending 超阈值 `[[25,20]]`/`[[3300,3000]]` 点亮；complete 取 50/4000 下限并点亮；0 进度/无关成就不建条目；既有 `fts>0` 条目冻结；二次同步幂等；kill -9 后条目逐字节一致、stderr 空。

### 28) syncData 会话语义：三个时间戳只在登录时推进（第一百五十七切片）

- 触发：用户要求「在时间尺度上观察每次同步的变化」（观察工具 `tmp/sync-observe/probe.mjs`，每 1s 一次连续 8 分钟、476 样本、真实档 seed、真实时钟），随后要求「对比官服」（checkin 云端 zhu1w6qn 账号，`/root/probe/observe.cjs`，10s 间隔 × 36 次）。
- 本机现象：每次 syncData 响应 `status.lastRefreshTs`、`status.lastOnlineTs`、`pushFlags.status` 都被推进到当前时刻；476 次里逐次 diff 恒为 3 个叶子、`distinctChangedPaths=3`、`kindCount={"every-sync":3}`，响应字节数恒 1,312,399B（min=max）。1/2/5/10/15/30/60/120/300s 各 offset 下变更路径数仍为 3 ⇒ 没有周期性事件，纯粹是这三个字段每请求写。
- 官服观察：36 次成功样本 `avgChangedLeaves=0`、`maxChangedLeaves=0`、`distinctChangedPaths=0` ⇒ 同一会话内 syncData 用户对象完全不变；`avgBytes=971,918`（首末均 971,869B JSON）、`avgMs=279.7`。产物 `tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/observe/{summary.json,samples.json,first-syncData.json,last-syncData.json}`。
- 官服跨会话证据（两次抓档）：2026-11-11 17:52 档 `lastRefreshTs=1794344437`、`lastOnlineTs=pushFlags.status=1794419570`；2026-11-12 08:43 登录档 `lastRefreshTs=1794430811`、`lastOnlineTs=pushFlags.status=1794444213` ⇒ ① `lastOnlineTs == pushFlags.status == 本次登录时刻`；② `lastRefreshTs` 只在「跨天后首次登录」推进（11-11 05:00 → 11-12 05:00 区间内），不是每次同步、也不是每次登录都写。
- 参考实现对照：`D:/develop/ref/DoctoratePy/server/account.py:142-143`（accountSyncData）与 `:194-195`（accountSyncStatus）每个请求都写 `lastOnlineTs=time()`、`lastRefreshTs=userTimestamp()`；`LocalArknights account.java:259/358` 在登录处写 `lastOnlineTs`。本仓第一百一十四切片照参考实现「每次刷新同事务写两个时间戳」，此次按官服证据改判。
- 修法（`crates/dtnext-rules/src/progression/mission.rs::reset_periodic`）：`lastRefreshTs` 只在 `day_due`（跨天/首见）写；`lastOnlineTs` 与 `pushFlags.status` 只在 `new_session = lastOnlineTs<=0 || now-lastOnlineTs>=60`（新常量 `SESSION_GAP_SECONDS`）时写。`crates/dtnext-shard/src/lib.rs` 的 live `sync_data_response` 删掉每请求 `set_push_flags_status(ts)`；`OP_SYNC_DATA` 重放删掉无条件 `set_push_flags_status(record.ts)`，改为依赖重放里的 `refresh_missions` 走同一判定（live/重放确定性一致）。`crates/dtnext-state/src/lib.rs` 删除已无调用方的 `set_push_flags_status`。
- 阈值依据：官服 10s 间隔连续 36 次不变、隔夜登录必变 ⇒ 新会话周期落在 10s~15h；参考实现注释提到 60s 刷新节流，取 60s（当日断言 59s 不写、60/61s 写）。服务端没有登录事件（`/account/login` 不触碰玩家状态），只能用间隔近似。
- 验证：`tmp/s157probe/probe.mjs` **38 断言全绿** —— A 真实档同会话连续 5 次用户对象与除顶层 `ts` 外响应体逐字节相同（`playerDataDelta` 恒空）、`lastOnlineTs==pushFlags.status`、第六次仍相同；B seed `lastOnlineTs=now-10` 不推进；C 同会话(5s)+跨天锚只推进 `lastRefreshTs`、DAILY 桶重建；C2 `now-61` 视为新会话、`pushFlags` 跟随、不跨天不动锚；D kill -9 重启后三字段与崩溃前一致、用户对象逐字节相同；E1 官服档冻结导入（`frozen_time=1794419578`，与 `lastOnlineTs` 差 8s）三字段一律不写、除 `medal` 外逐路径一致；E2 真实时钟视为新会话推进三字段、`building/troop/inventory/gacha/rlv2` 零意外差异、二次同步幂等。
- 回归：`tmp/s152/probe.mjs` 官服档首同步 total diff **4→1**（仅 `medal_player_joingame` 进度差）、dirty 分区 **3→1**；`tmp/s152/verify.mjs` 40/40、`verify-tower.mjs` 18/18。
- 已知残留（QA14 建议修，未阻塞）：① 未来时间戳未加守卫——若存档 `lastRefreshTs` 大于当前时刻（时钟回拨/导入异常档），本判定会视为跨天并重建一次 DAILY 桶、同时把锚回拨到 `now`；静态推断非本切片引入的回归，正常档不会出现。② 60s 是启发式，长期方案是在登录路径显式打会话标记（当前 `/account/login` 不触碰玩家状态）。③ 跨版本 WAL 兼容：修前写入的 `OP_SYNC_DATA` 重放时按新判定重算，只会让 `lastOnlineTs`/`pushFlags.status` 停留在上次新会话值（展示值漂移，不回拨状态、无解密风险——battleStart/tower/crisis 重放都用 payload 快照，不依赖重解 `pushFlags`）。
- 取舍/未验证：用 60s 间隔近似登录，崩溃后 60s 内快速重连会少写一次 `lastOnlineTs`（只影响社交名片与战斗 key 的时刻展示，不产生错误状态）；官服「会话内不发日常任务重置、跨天登录才重置」的完整时序只由两份抓档推出，未在官服跨 04:00 连续同步验证。
## 遗留 / 未验证
1. **任务播种**（**第一百零九切片已修**，见「细节 4」）：参考实现在 init 里把 `SpecialOperatorTable.NodeUnlockMissionData` 的 60 条任务播种到 `SPECIAL_OPERATOR` 桶（state=1），
   并刷新日常/周常任务组；旧实现只在确认领取时按需创建 state 条目，不做登录播种 → 客户端任务列表里看不到这些任务。
   当前已按内容包数据 + 参考语义实现（ACTIVITY 桶仍保持「按需创建」，官方初始为空，见切片108）。
2. **活动任务完成度**：兜底领取与参考实现一致，不校验进度（只防重复），即客户端传未完成任务 id 也会发奖。第一百二十九切片已调研（见「细节 0」与 `docs/research/activity-mission-spec.md`）：官方按活动懒维护进度、本仓缺播种与推进通道，收紧领取必须与 Phase 2 一起落地，故暂不动，风险保持。
3. **medalFinish 推送时机**：第一百一十六切片已补「首次达成」推送，但口径收紧为「只有带 `MedalRewardGroup` 的勋章」（内容包 1679 枚仅 2 枚）；**第一百三十一切片**已把公开招募族改为「完成事件同响应推送」（见「细节 14」），其余 7 个无达成数据的 battleFinish 端点仍不推（Phase 2 待真机抓包确认），断连丢 toast 不重放。
4. `/medal/setCustomData` 的 index 校验（1..999 数字串）严于参考实现（直接存）；客户端正常只发已存在索引，未见反例。
