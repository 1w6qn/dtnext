# 养成与基建任务事件语义对齐（2026-11-15）

范围：现有事件来源、参数单位与条件回算；不增加端点或事件类型，不调整响应字段。本文仅记录本轮确认的两个偏差，不重复周期刷新、奖励发放与干员阶段比较的前轮审计。

## 1. GainIntimacy 应记录基建互动次数

### 证据

- 当前内容包 `data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793` 的实际 `load_mission` 结果：`guide_29` 参数为 `["0","1"]`。
- 对应表记录的文案为“在基建内与干员进行1次增加信赖的互动”。`daily_7019=["0","5"]`、`daily_7020=["0","10"]` 同样明确要求基建互动次数，不能将信赖点数作为次数，也不能从关卡战斗推进。
- 指定参考实现 `D:/develop/ref/DoctoratePy/server/mission.py` 的 `GainIntimacy` 使用 `gainIntimacyCount`，文档明确为“在基建内与干员进行 n 次增加信赖的互动”。
- 指定参考实现 `D:/develop/ref/LocalArknights/src/main/java/com/hypergryph/arknights/game/building.java` 的单次领取路径调用 `MissionHelper.addProgress(userData, "GainIntimacy", 1)`。

### 修前行为与可复现输入

`battle.rs` 的实时结算及奖励重放路径，均以“本次信赖点数 × 出战干员数”调用 `on_gain_intimacy`。与此同时，`gainIntimacy`、`gainAllIntimacy`、`gainAssistIntimacy` 的规则结果没有被接入任务计数。

临时 Rust 探针加载上述真实内容包，使用已解锁且进度为 0 的 `guide_29`，设置 `main_01-08.state=2` 并满足任务组前置。调用已有规则 `gain_intimacy(state, 720, 1)` 得到：

```text
base interaction applied=true favor_gain=12 guide_29=0
```

随后用同一规则结果按实际成功互动次数调用已有任务事件，得到：

```text
explicit successful-interaction count -> guide_29=1
```

这说明领取本身成功、任务解锁条件已满足，偏差位于事件来源和参数单位。

### 最小修正

- `battle.rs`：删除实时与重放路径中的两处错误 `GainIntimacy` 任务推进，仍照常发放战斗信赖。
- `mission.rs`：保留现有事件函数，明确 `count` 单位是成功基建互动次数。
- 分片接入：单领使用 `IntimacyOutcome.applied ? 1 : 0`；全领使用 `AllIntimacyOutcome.normal + assist`；助战领取使用 `AssistIntimacyOutcome.assist`。实时与对应 `OP_GAIN_*` 重放已采用相同计数。HTTP 与最终恢复结果见 [事件链集成记录](existing-route-events-alignment-2026-11-15.md)。
- 未将私人宿舍直接抬满信赖扩展为新的互动来源，也未改变信赖点数、客户端响应或现有接口签名。

## 2. DiyComfort 应由已建成宿舍快照推导

### 证据

当前内容包实际读取结果：

| 任务 | 参数 | 表文案 |
| --- | --- | --- |
| `sub_163` | `["0","2","5000"]` | 拥有2间氛围值达到5000的宿舍 |
| `sub_164` | `["1","15000"]` | 宿舍总氛围值达到15000 |

两条任务均描述玩家已有宿舍的状态。房间数不能由保存布置的次数替代；当前宿舍总氛围值不能由每次保存的房间氛围值重复相加。

### 修前行为

`on_diy_comfort` 分支 0 对每次达标保存加 1，分支 1 对每次保存加整间房氛围值。临时探针对真实 `sub_163/sub_164` 连续执行三次 `on_diy_comfort(..., 5000)`，得到：

```text
one 5000 dorm, three arrange events: sub_163=2 sub_164=15000
```

函数没有检查宿舍数量或房间快照，重复保存同一布置即可错误完成两个目标；任务通用回算也未处理 `DiyComfort`。

### 修正与验证

在 `mission.rs` 增加私有 `diy_comfort_value`，只读取 `roomSlots` 中类型为 `DORMITORY`、`state=2`、`level>=1` 且有对应宿舍 `comfort` 的房间。分支 0 统计达到 `Param[2]` 的宿舍数；分支 1 对这些宿舍的非负氛围值求和。采用饱和加法防止异常数据溢出。

`evaluate_value` 和原有 `on_diy_comfort` 均使用该快照口径。原事件调用形状保留，传入房间氛围值不再作为累加量。沿用任务进度只增不减的既有策略，保留历史最高值与超过目标的实际进度。

临时真规则探针的修后输出：

```text
one 5000 dorm, three arrange events: sub_163=1 sub_164=5000
two complete dorms plus unfinished/orphan/non-dorm: sub_163=2 sub_164=10000
three complete dorms: sub_163=3 sub_164=15000
comfort reduction: historical 3/15000 preserved
general refresh without DIY event: sub_163=2 sub_164=10000
```

其中另设未建成宿舍、没有槽位的孤儿宿舍记录、非宿舍槽位和会客室氛围值，均未被计入；最后一例不触发布置事件，仅调用 `refresh_missions`，证明已拥有的宿舍也能在通用回算路径推进。

## 检查与边界

- 临时调用探针用于复现与有限场景验证，未加入持久化自动测试；探针源文件、独立 Cargo 清单与锁文件完成后移除。
- `cargo check -p dtnext-rules --offline` 与相关文件 `git diff --check` 通过。
- 不依据当前快照下调旧存档已写入的任务最高进度，也不猜测修前错误进度的真实历史；该边界与现有任务回算策略一致。
