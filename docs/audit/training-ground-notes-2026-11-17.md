# `/trainingGround` 规则补修依据（2026-11-17）

本文只记录本域规则依据与修改摘要；整轮 `/quest`、`/trainingGround` 集成、构建、隔离请求、原生调用及 WAL 验收由主报告汇总。没有把静态读码视作已运行验证。

## 已确认的依据

| 依据 | 结论 |
| --- | --- |
| 官方内容包 `7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`，`story_review_meta_table.TrainingCampData` | `Consts.UnlockStageId=main_03-08`；`StageData` 收录 `ch_1` 至 `ch_7`；`Consts.RewardItem={Id:4003,Count:200,Type:12}`。探针原始结果见 `tmp/quest-training-2026-11-17/package-evidence.jsonl` 第一行。 |
| 2.7.71 反编译 `Assembly-CSharp/Torappu.UI.TrainingCamp/TrainingCampStageSelectState.cs:16,73` | 训练场使用通用 Start/Finish 服务配置，Finish 类型为 `TrainingCampBattleFinishRequest` / `TrainingCampBattleFinishResponse`。 |
| 同目录 `TrainingCampStartBattleRequest.cs`、`TrainingCampBattleFinishRequest.cs`、`TrainingCampBattleFinishResponse.cs` | 开战请求只声明 `stageId`；结算请求继承 `CommonFinishBattleRequest`；响应继承 `CommonFinishBattleResponse` 并增加 `firstRewards`。 |
| `Assembly-CSharp/Torappu/CommonFinishBattleRequest.cs` | 通用请求含 `data` 和 `battleData`；后者承载 `isCheat`、`completeTime`，并非胜负结果。不能把可解出的 battleId 当成通关证据。 |
| `Torappu.Common/Torappu/PlayerBattleRank.cs`、`PlayerStageState.cs` | 战斗等级 `FAIL=1/PASS=2/COMPLETE=3`；主线状态 `UNLOCKED=0/PLAYED=1/PASS=2/COMPLETE=3`。开战入口按主线通关态 2/3 放行，胜利按战报等级 2/3 判定。 |
| `Assembly-CSharp/Torappu/PlayerTrainingCampStage.cs`、本仓真实种子存档 | 训练场进度是 `{stageId,state,rts}`；既有通关档使用 `state=3`，继续保留该客户端表示。 |

反编译根为 `D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/`。同时只读核对 `D:/develop/DoctorateTs/data/excel/story_review_meta_table.json`，其入口、奖励与七关数据同官方内容包探针一致。该 JSON 只作交叉核对，运行时仍由内容包加载。

参考服务端的 context-only 训练场实现曾被直接采用，但它忽略了真实请求已有的加密战报，会在失败或坏 data 时授予首通，不能继续作为本域行为依据。

## 规则变更

实现范围限定为 `crates/dtnext-rules/src/game_modes/training_ground.rs`：

- 加载 `Consts.UnlockStageId`；缺失前置通关、未知训练关、空战斗号均拒绝开战，不覆盖已有凭证。
- 开战凭证继续位于隐藏 `dnExt.trainingGround.pending`，增加 `loginTime` 快照，避免后续登录时间变化破坏在途战报解密。
- 结算复用通用 AES 解密器，要求加密 `data` 中的 `battleId` 与开战凭证一致，且 `completeState` 为 1/2/3；外层 `isCheat` 存在时也必须匹配。空、损坏、跨战斗、非法等级战报返回 `result=1` 并保留凭证。
- 有效失败（1）仅消费本次凭证，返回 `result=0`；不写通关进度、不发首通奖。有且仅有有效胜利（2/3）且此前未通关时，记录 `state=3/rts` 并发内容包配置的首通奖励。
- 重复通关不改原 `rts`、不重复发奖；凭证被消费后的重复结算返回拒绝结果。
- 首通进度、发奖和凭证消费全部在 `PlayerState::fork()` 副本内完成。写入或发奖失败不会发布部分状态；需要额外上下文而未实际发货的奖励也不会吞掉首通。

## 共享调用与 WAL 集成要求

- `TrainingGroundStart` 增加 `login_time: i64`；START WAL 必须保存这个精确快照。
- `battle_start_replay(state, now, stage_id, battle_id, login_time: Option<i64>)`：新记录传 `Some(snapshot)`；旧记录缺字段传 `None`，按其恢复现场的 `pushFlags.status` 回填。重放不重新检查现行内容包和入口，避免拒绝历史已提交事件。
- `battle_finish(state, tables, data: Option<&str>, is_cheat: Option<&str>, now)`：网络／分片需把原生 `data` 传入，不能只传 `isCheat`。
- `TrainingGroundFinish` 增加 `result`，默认拒绝为 1，落定结算为 0；响应按通用基类输出。
- 原 `op193` 的 `first/items` 是历史已提交结果，旧重放保留其解释，不用新胜负校验回溯取消奖励。重放本身也改用副本，确保奖励恢复与进度／凭证变更一起发布。

规则副本只解决业务处理的失败原子性；分片必须在 WAL 追加成功后发布状态，并处理 WAL 写失败，不能把规则副本提交视为日志已持久化。

## 本子任务验证范围

已完成指定文件局部 `rustfmt --edition 2021` 和 `git diff --check`。未新增自动化测试，也未运行独立 Cargo 构建，避免和主代理的统一生成／构建重复。

待主代理的集成验收覆盖：未解锁开战拒绝；合法失败无奖；首通 200 合成玉；已通关幂等及原 `rts` 保留；空／损坏／不匹配战报保留凭证；开战后登录时间变化仍按快照解密；原生请求／响应反序列化；新 START 快照恢复、旧 START 缺省兼容、旧 FINISH 结果恢复及真实 WAL 重放对拍。

## PC 2.8.01：满配模板与预览资源分开核对

- 满配模板以当前内容包的训练场关卡和普通入口条件生成原生 `trainingGround.stages` 记录，使用首通相同的发奖函数，不生成战斗凭证或战报。此路径不参与普通登录、已有存档迁移或新手模板。
- 26-12-16-17-03-02-23582173 的 Windows 原生清单要求 `arts/ui/trainingcamp/stageiconbig/icon_hub.4bfb3c.ab`。官方同版对象是单文件标准 ZIP（2271 字节），解包后的文件为 2786 字节；本机发行路由返回相同对象。安装资源目录和热更缓存未找到该精确文件，老版本 `icon_hub.04d4d6.ab` 不能替代。
- 两个图标 Hub、关卡地图、完成进度是独立输入。历史原生界面绑定在地图和进度之前尝试加载两份图标，但尚无本次客户端实际失败调用或修复后画面。不能把同版资源可取或原生进度已投影当作实机渲染通过。
