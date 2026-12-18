# 黑流树海：严格节点勋章验收契约

范围：`Rlv2PassNodeStrict` 两枚。当前未启用发奖，也不从历史档补算。资源表的 `Template`、`UnlockParam` 定义主题和阈值；“非林间空地”“常规行动或实践者列表”见[已有勋章数据核对](medal-batch3-feasibility.md)。它们不能单独证明一次移动、回访或未完成事件是否计数。

## 源码里什么是证据

| 入口 | 可证明 | 不可用作严格进度 |
| --- | --- | --- |
| [`finish_grid_route`](../../crates/dtnext-rules-rlv2/src/rlv2/portal/grid.rs) | 能在移动候选态知道起点、经过、终点及当下节点类型。 | 移动即给多格写 `GRID_FINISHED`，有的格子随后改为 `EMPTY_GLADE`。可回访节点另写 `GRID_RECURSIVE`，同一坐标不是进度 ID；忽略移动失败或只按终点取值也不能证明官服计数。 |
| [`select_choice_inner`](../../crates/dtnext-rules-rlv2/src/rlv2/choice.rs) | 验证并处理活动中的 pending 事件，可在终态处分清本次实际消耗的事件与续接事件。 | 部分分支先 `resolve_scene_node` 改网格，再结算效果和生成后续场景。读到 `GRID_FINISHED` 并不证明整个场景链完成。 |
| [`battle_finish` / `battle_finish_inner`](../../crates/dtnext-rules-rlv2/src/rlv2/battle.rs) | 外层 fork 成功才应用；内层需要 active 战斗快照与 pending BATTLE，落下结果并撤下 active 快照。可作为候选日志的落点，不等于已确认严格计数语义。 | 不能用地图最终类型、战前快照存在或聚合 `stageCnt` / `visitedNodes` 代替本次事实。[黑流购物战关闭](../../crates/dtnext-rules-rlv2/src/rlv2/blackstream/battle.rs)失败也会把当前位置写成空地。 |
| [局末结算](../../crates/dtnext-rules-rlv2/src/rlv2/settle.rs) | 现有局末候选态可一次消费已验证事实，与现有奖励一起持久化。 | 从最终地图、旧档已游历格或已结算战报逆推旧进度；同一结算重放不能再累计。 |

战斗报文绑定另有缺口：[`Rlv2FinishBattleRequest`](../../crates/dtnext-contract/src/generated.rs) 解析请求，[net 路由](../../crates/dtnext-net/src/server/game_modes/rlv2.rs)只转发 `data` 和天路快照，[shard 的 `rlv2_battle_finish`](../../crates/dtnext-shard/src/rlv2.rs)把它们交给规则层候选操作。规则层 `battle_finish_with_data` 解密后仅对界园天路比对 `report.battleId` 与活动快照。黑流流程不能以现有 victory 单独证明报告属于当前节点。不要为加勋章而全局拒绝现行报文；如果版本样本没证明 ID 存在且可比对，最多让该事实不入严格统计，不改变现行战斗结算。

## 启用前须通过的验收

- 同一内容版本，分别以常规行动、实践者列表和不计模式跑隔离档。记录资源包版本、原始节点类型、移动各格、pending 事件链、动作身份、结算前后两枚勋章的进度变化。不要收集账号或整份存档。
- 必测普通移动经过非空地、空地或传送口、已探索节点再访问、可回访事件真正再结算、连续同格请求以及需后续选择的场景。用同版本实际进度差区分经过、到达、结束、回访这四种口径；不要预填正例的增量。
- 必测战斗有效成功、失败、放弃、断线打断、结果丢失后重发、缺 ID、旧战报串到新 BATTLE，以及黑流商店或游荡居民等特殊战斗。候选事实至少要有动作身份、原始类型、阶段与结果；对没有对应 active 身份的战报不记录成功事实。先用同版本脱敏样本确认正常、放弃和掉线上报的 ID 布局，不能假定版本通用。
- 离线回归必须覆盖：候选操作失败不留事实、重放不重复、真实第二次动作不按坐标去重、正常结算与有资格的正式放弃不能重复消费、开局准备退出无进度、导入老档无事实不得追记。阈值取就地资源表，补 `N-1 → N → N+1` 和同回执重试，不把表展示字段当计数逻辑。
