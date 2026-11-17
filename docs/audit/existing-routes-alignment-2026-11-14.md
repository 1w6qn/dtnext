# 已实现路由语义修正（2026-11-14）

本轮只修正现有规则、响应契约和重放副作用，不新增业务端点。任务开始时清单为 327 条；
最终检查期间共享工作区的另一批肉鸽改动使清单变为 329 条，本轮保留其当前声明。
其中没有规则处理器的肉鸽商店声明仍返回 404，不实现或伪造成功处理。
工作区原有管理面、IL2CPP、抓包和肉鸽改动保持原状；它们不属于本轮语义结论。

## 证据口径

- 行为参考为 `D:/develop/ref/` 下 DoctoratePy、LocalArknights、OpenBachelorS、
  openbachelors-roguelike、opendoctoratepy-ex-public。只取其状态转换与数据字段含义，
  不移植业务代码，也不把全解锁种子、无条件发奖或占位响应视为官服规则。
- 数值、任务图、任务组图、活动窗口和关卡条件使用当前官方内容包
  `data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793/`。
- 响应字段使用
  `D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/` 中的 C# 类。
  不能从路径推导类名的映射写入 `contracts/type-overrides.json`，再重新生成类型映射和响应代码，
  不直接修改生成物。
- 本地官服存档仅用于只读形状、幂等及兼容性核验；没有修改参考存档或现用玩家数据库。

## 任务与勋章

详细证据和状态探针结果分别记录在：

- [mission 修正](mission-alignment-2026-11-14.md)
- [medal 修正](medal-alignment-2026-11-14.md)

任务同时校验状态、正目标满进度、任务前置、任务组前置与关卡条件。
SUB 按真实图处理并行和分叉；无独立奖励的完整组补完成标记，GUIDE 领奖后开放下一组。
新号没有 MAIN 节点、也没有 MAIN 组完成历史时，只播种内容表唯一的 MAIN 根组；
已完成组不会因节点清理而重新生成可领奖任务。
活动任务通过准确的任务—组—活动绑定检查 `StartTime..RewardEndTime`，不把玩法结束误当奖励截止。
没有进度节点的活动/特勤任务不会再因一个已知 id 获得奖励。

普通任务和活动任务的批量 `RewardItemModel` 也保留本次实际发货产生的 `charGet`：
当前普通任务表有 1 条、活动任务表有 86 条 CHAR 奖励。
同次发货同时投影为普通 `ItemBundle` 汇总与逐次干员明细，不二次调用发货，也不合并丢失干员结果。

勋章修正包含正目标领奖、`PlayerPerMedal.reward`、Int32 坐标、真正击杀事件、复合统计键、
原活动/复刻的套组与开放窗口、缺失统计和真实零值的区别、同事件集齐章以及累计进度的恢复基线。
`OP_MEDAL_BATTLE_ACHIEVE` 现在先冻结原基线，再恢复 counters/fts/val，避免恢复后重新刷新双计。

## 响应契约

| 现有路径 | C# 依据 | 本轮处理 |
| --- | --- | --- |
| `/mission/confirmMission` | `ConfirmMissionResponse` | 仅增量信封，移除额外 `items` |
| `/mission/exchangeMissionRewards` | `ExchangeMissionRewardsResponse` | 仅增量信封，移除额外 `items` |
| `/mission/confirmMissionGroup` | `ConfirmMissionGroupResponse` / `MissionGroupRewards` | 返回 `items`，保留真实 `charGet`；发干员只执行一次 |
| `/mission/autoConfirmMissions` | `AutoConfirmMissionsResponse` | 保持 `List<ItemBundle> items` |
| `/mission/confirmMultiGroupMissionList` | `TemplateActivityConfirmMissionConfig` / `TemplateMissionCommonConfirmResponse` | 显式绑定 `missionIds` 与 `List<RewardItemModel> items`；旧组 id 输入仍标为兼容字段 |
| `/medal/rewardMedal` | `GetRewardMedalRequest/Response` / `PlayerDeltaResponse` | 使用实际类名，并校验继承的 `pushMessage` |
| `/quest/finishStoryStage` | `SpecialStoryStageRewardRequest/Response` | 仅 `rewards` 与增量，不套用战斗响应的 `result/alert/unlockStages` |
| `/charBuild/getSpCharMissionReward` | `GetSpCharMissionRewardRequest/Response` | 显式绑定客户端类与 `items` |
| `/charBuild/addonStory/unlock` | `HandBookUnlockStoryCharBuildRequest/Response` | 显式绑定 `rewards`、继承的推送和增量 |
| `/storyreview/rewardGroup` | `StoryReviewRewardRequest/Response` | 显式绑定 `items` 与增量 |

`/mission/confirmMissionList` 在现有 C# 导出中没有确定的响应类绑定，仍保留内部聚合响应；
没有为了消除未匹配项而猜测它与另一个响应类相同。

## 剧情与养成条件链

- 剧情关结算与战斗开局共用 `StageData.UnlockCondition` 校验；未知、非剧情、未开放或
  前置未满足时不写通关状态、不发奖，也不解锁后继。重复首通不重复奖励。
- 主线推荐指针使用官方 `StageData.SlProgress`，真实通关、剧情结算及重放共用推进逻辑。
  只选精确下一序号的唯一候选，并验证前置与开放时间；已存在的更后指针不回退，未知旧指针
  不覆盖。下关已在存档或本关没有反向解锁边，都不妨碍独立推进。
  例如 `main_00-01 -> tr_01 -> main_00-02`、
  `main_06-09 -> sub_06-1-1 -> sub_06-1-2 -> main_06-10`；
  缺失的序号 223、337–340，以及有两个候选的序号 174 均不猜测跨越。
- 异格任务的阶段和等级按先阶段、再同阶段等级比较；精二 1 级不会被精一 80 级门槛误拒。
- 密录检查 `StoryGetTime` 与 AWAKE/FAVOR；重复解锁保留原剧情时间及勋章 `fts/rts/reward`，
  不重置领奖状态，也不重复推送。确实缺失的勋章可以按原解锁时间补齐。
- 剧情回顾补建前校验 `UnLockType`、时间、`StageCount/RequiredStages` 闭区间及前置剧情。
  密录要求已有 `troop.addon` 解锁记录；碎片剧情仍必须扣币。已有解锁条目不回退。
- 回顾组奖励逐一核对内容表中的剧情 id 已解锁，不能用重复条目凑数量；不猜测要求 `rc>0`。

## 贸易事件与重放

`settleSale`、单笔交付、批量交付及其三条 WAL 重放路径共用同一事件投影：
先结算时间，再只读快照实际订单，交付成功后按货物 id 和订单笔数推进任务。
指定货物任务只接受该货物，通用任务按真实订单数计，不再按有响应的房间数计。
空房间、未知订单、已交付重试不会增加进度。

重复房间在批量交付时只处理一次，避免第二次空库存覆盖第一次的真实 `delivered` 收益。
副手报告和客户端返回因此都保留正确金额。

## 验证方法与边界

遵循仓库不新增自动化测试的约定，使用临时内存状态探针和隔离服务 HTTP 回放；
探针源文件用后删除。服务使用单独的临时配置、种子和状态库，不访问现用状态库。

### 最终核验（2026-11-15）

- `cargo build -p dtnext-bin --offline` 通过。
- `scripts/type-map.ps1 -Check`：348 条映射、40 条有证据的人工映射，与生成物一致。
- `scripts/contract.ps1 -Check`：按最终共享清单的 329 条声明核对，与生成物一致。
- `cargo check --workspace --offline` 与修改文件的 `git diff --check` 通过。
- 隔离 HTTP 验证了单任务、任务组、点数兑换、勋章领奖、剧情关、异格任务、三种贸易交付
  及带干员奖励的批量任务，字段与上述 C# 契约一致；拒绝、重复请求没有额外发货。
- 无种子、没有 mission 分区的最小账号，经实际 `/account/syncData` 后只有一个 MAIN 根任务
  `main_1`（`state=2, progress=[{target:1,value:0}]`），未提前播种 SUB；连续同步完整内容一致。
- `55sideActivity_5` 返回实际重复干员结果：`char_4246_dminon` 的 `isNew=false`、实例 2、
  两项实际补偿；`act4mainssPermanent_5` 返回新干员 `char_4226_veen` 的 `isNew=true`、
  实例 100 和一项实际补偿。两条任务重复请求均 `items=[]`。
- 批量交付包含重复房间、空房间、未知房间：3 笔实际订单推进通用任务 3、赤金任务 2，
  `slot_a` 保留 3 项实际收益；重复请求不推进任务。
- 剧情 `st_09-04` 在下关已在档的情况下把主线指针推进到 `st_10-01`；
  未满足前置的 `st_05-01` 返回空奖励和空增量；两者响应都只有 `rewards/playerDataDelta`。
- 用真实 AES-CBC 格式战报执行 live 并按其 outcome 构造重放，核对主线、教程、子线、
  缺号、重复序号、未来窗口、演习、失败及已有较晚指针，live/replay 一致。
- 强制终止隔离进程后重启，9 份完整 `user` 状态逐路径一致，覆盖组奖励、三种交付、
  勋章、异格任务、剧情指针和两类任务干员。恢复后再领两条干员任务仍无奖励；
  原有干员累计获取数为 2，新干员为 1，未重复发货。
- 已停止隔离服务，临时 Rust 探针源文件已删除，没有新增持久化测试。
- 最后一次生成检查发现共享生成物被另一批肉鸽输出覆盖：包含清单中已没有的两个旧声明，
  同时丢失本轮的 C# 绑定。已备份该输出，按当前清单及类型映射重新生成；
  保留当前清单中的其它改动，仅对缺少处理器的声明维持 404 拒绝，避免增加业务端点。
  重新构建后再次核验 9 份恢复状态、任务/剧情响应字段和两个商店声明的 404，结果保持一致。

本轮不新增活动/特勤事件源，不重做新号 GUIDE/openServerV3 初始化，不实现未支持的勋章模板。
锁定日周任务是否应在前置领取前预累计事件，参考实现存在冲突，保持原有口径。
周期领取入口在客户端未先同步时使用旧进度/点数的问题，已在
[2026-11-15 续修](existing-routes-alignment-2026-11-15.md) 中通过请求前独立周期刷新解决；
同步新会话时间维护与旧领取日志重放语义保持分离。
活动套组推导与关卡条件判断没有经过官服在线逐请求抓包验证，不能把本轮结果解释为
全部已实现路由、全部模板已经与官服完全一致。
