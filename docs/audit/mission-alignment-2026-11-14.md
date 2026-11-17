# 既有 mission 路由语义修正（2026-11-14）

本轮只修正现有规则与响应使用的数据，不新增端点、不照搬参考实现代码。
旧 `docs/audit/mission.md` 的 OK 判断及“活动任务可盲发”“任务组响应不含 items”等历史描述，
在下列项目上由本记录与客户端 response 类取代。

## 依据

- 当前内容包 `mission_table.Missions` 的 `PreMissionIds` / `UnlockCondition` / `Param`，以及
  `MissionGroups.PreMissionGroup` / `DailyMissionPeriodInfo` / `WeeklyRewards`。
- 内容包 `uniequip_table.EquipDict` 的 `Type`：INITIAL=0 为默认证章、ADVANCED=1 为实际模组。
- 客户端 `Torappu/ConfirmMissionGroupResponse.cs`、`MissionGroupRewards.cs`、`GachaResult.cs`：
  组奖励 `items` 的每项为 `{type,id,count,charGet}`，干员结果由真实发放返回。
- 客户端 `Torappu.UI.TemplateMission/TemplateActivityConfirmMissionResponse.cs`、
  `TemplateMissionCommonConfirmResponse.cs` 与 `Torappu/RewardItemModel.cs`：
  已明确绑定的 multi-group 批量响应使用 `List<RewardItemModel>`，同样需要保留真实 `charGet`。
- `D:/develop/ref/LocalArknights/.../MissionHelper.java` 和 `game/mission.java`：
  任务状态、前置全领取、逐任务确认及周期奖励的参照。
- `D:/develop/ref/DoctoratePy/server/mission.py` 与
  `D:/develop/ref/opendoctoratepy-ex-public/server/mission.py`：模板参数、领取与周期链的线索。
  OpenBachelorS / openbachelors-roguelike 未发现可作为此处任务依赖图裁决的更强实现。
- 参考实现本身存在简化：LocalArknights 的 SUB 单链头及后缀加一假设，与内容表中的并行、
  分叉依赖不符，因此按内容表语义重写，不保留该简化。

## 修正

1. 普通任务领取必须有 `state=2`、非空且所有正目标进度达标，并满足前置/关卡条件。
   锁定节点、未知前置、未实现的解锁条件、已领取节点均不能发奖。
2. ACTIVITY / SPECIAL_OPERATOR 不再通过“任务 id 存在于表中”凭空领奖：
   要求存档内已有可领取的完整节点，检查本桶前置与关卡条件；特勤还检查归属干员已拥有。
   ACTIVITY 另外按 `MissionData.MissionGroup -> MissionGroup.Id/MissionIds -> BasicInfo` 精确绑定，
   检查组前置与 `BasicInfo.StartTime..RewardEndTime`。不拿玩法 `EndTime` 当作领奖截止。
   130 个活动任务组全量核验均能精确命中 BasicInfo，没有前缀猜测或未匹配项。
   缺乏事件源的活动仍不伪造进度，不新增活动接口。
3. 补上原来完全忽略的组级前置：MAIN 的 `main_2` 组要求 `main_1` 已完成，
   SUB 的 `sub_g_26` 要求 `main_33`，GUIDE 的 `guide_g_8` 要求 `guide_g_7`。
   无独立奖励的组，在组内任务全部领取后标为完成；导入档漏标可回填，不补发奖励。
   有独立奖励的 GUIDE 组仍须显式领取组奖励，之后下一 GUIDE 组整组开放。
   日常/周常整桶重置同时重置当前组完成标记。
4. SUB 组按真实依赖图播种：`sub_7` 与 `sub_8` 同时开放；
   `sub_7 -> sub_9`、`sub_8 -> sub_10`；领取 `sub_86` 同时开放 `sub_87..93`。
   刷新也复核已有锁定节点，修复导入档中的已满足前置；保留原进度。
   MAIN 数据没有任务级显式前置，组级前置和主线编号共同决定后续条目；
   不把 GUIDE 当成后缀串行任务。
5. 每日星期分组共用 UTC+8 的 04:00 游戏日。周六 02:00 仍为周五组，04:00 才切周末组。
   未来 `lastRefreshTs` 不触发清档，也不回拨刷新锚。旧 DAILY 组和过期特勤周任务不能换取当期奖励。
6. `HasChar` 星级为精确匹配；三星养成返还不再接受六星干员。
   精英阶段与等级按成长顺序比较，更高精英阶段的等级归一不会阻断低阶段等级目标。
7. `HasEquipment` 只统计已解锁、确属该干员的 ADVANCED 模组。
   默认证章和 `locked=1` 占位不再计为已解锁模组。
8. 演习只推进明确要求演习的任务，不推进真实通关、击杀、助战等任务。
   `on_stage_cleared` 从已落库关卡状态回算，遵守星级和多个关卡之和，不用单关次数覆盖任务。
9. `UpgradeSkill` 分支 1 记录达到的最高等级，不把升级后的等级累加。
   两名干员分别升至 Rank2 不会完成“达到 Rank3”。
10. `DeliveryOrder` 接收实际交付的货物 id：分支 0 按 Param[2] 匹配，分支 1 计任意成功交付。
   主线程负责同步交易结算调用方，批量交付使用实际订单数。
11. mission 内部共用 `grant_mission_rewards`：一次实际发货同时构造原有 ItemBundle 汇总
    与 `MissionOutcome.reward_items` 明细。CHAR 直接调用一次 `grant_char`，保留新获/重复、
    实例 id、补偿及潜能结果；普通奖励 `charGet:null`。同一 CHAR 的各次获取不合并明细。
    multi-group 使用 RewardItemModel 明细，单组保留 `group_rewards`；AutoConfirm 仍用其 C#
    声明的 ItemBundle 汇总，单任务确认仍只有 delta。已领取任务/组返回空奖励，不重复发放。
12. 重复进度修复保留超额值，不再因归一化多份 progress 将 value 截到 target。
    找不到当前奖励组时停止兑换，避免混兑历史组。
13. 无 MAIN 节点、也没有任何 MAIN 组完成历史的新号，刷新时只播种内容表唯一的 MAIN 根组。
    当前包恰有 1 个 MAIN 根：组 `main_1`，仅任务 `main_1`，任务与组前置为空、解锁条件为空，
    起止窗口均 -1。代码按表查找唯一根，不硬编码该 id、不一次创建全部 94 条主线任务；
    多根有歧义或根窗口无效时不猜测播种。GUIDE/openServerV3 的新号启用条件仍不推断。
14. SUB 组与 GUIDE 后继组在自身完成标记为 1 时不重播；即使历史任务节点被清理，
    也不能重新生成可领取节点。MAIN 已有组完成历史但节点清理时同样不补新号根。

## 本地核验

遵守 `docs/design.md` 的无自动化测试约定，没有新增持久化测试。
使用临时 Rust example 加载真实内容包、构造最小状态并打印前后结果，人工核对后删除。
运行命令：`cargo run -q -p dtnext-rules --example mission_semantics_probe`（先加载 `scripts/env.ps1`）。

| 场景 | 修前 | 修后 |
| --- | --- | --- |
| 锁定 / 前置未满足的满进度任务 | 发奖 | 不发奖 |
| sub_7 / sub_8 并行链头 | 2 / 1 | 2 / 2 |
| sub_86 领取后的七个后继 | 仅 sub_87 为 2 | 七个全为 2 |
| 导入档：前置已领，sub_88 仍锁定 | 1 | 2 |
| 默认证章 + 未解锁模组 | 误计 2 | 0；实际解锁后为 1 |
| 演习：普通三星 / 演习任务 | 1 / 1 | 0 / 1 |
| 二星通过，要求三星的任务 | 误计 1 | 0 |
| 两次 Rank2 升级 | 4 / 3 | 2 / 3 |
| 周六 02:00 / 04:00 奖励组 | 71 / 71 | 70 / 71 |
| 指定赤金任务交付 4003 / 3003 | 未过滤 | 0 / 1 |
| guide_g_8 首获 / 再次请求 | 丢失 charGet | isNew=true，dex count=1；再次请求空奖励 |
| 已有德克萨斯后领取 guide_g_8 | 丢失 charGet | isNew=false，真实补偿，dex count 只加 1 |
| ACTIVITY 缺节点 / 已满节点 / 重复领取 | 缺节点也发奖 | false / true / false |
| ACTIVITY 活动开始前 / 进行中 | 不检查窗口 | false / true |
| ACTIVITY 玩法结束但仍在奖励期 | 不检查窗口 | true |
| ACTIVITY 奖励期截止当秒 / 截止后 1 秒 | 不检查窗口 | true / false |
| 未领 guide_g_7，伪造 guide_g_8 全任务已领 | 可发德克萨斯 | 空奖励 |
| 领取 main_1 后 MAIN/SUB 组链 | 组完成标记未写 | main_1 组标 1，main_2 state=2，sub_1 播种 |
| 领取 guide_g_1 组奖励后 | 不播种下组 | guide_g_2 的 9 个节点出现 |
| SUB 关卡达成但 MAIN 组前置未领取 | 可能提前开放 | 不播种 |
| lastRefreshTs 来自未来 | 回拨并清空点数 | 锚、任务和点数保留 |

本地 GNU Rust 工具链未安装 rustfmt；未为此次修正安装工具链组件。
`cargo check -p dtnext-rules` 通过，`git diff --check` 无空白错误。
特勤归属索引全量检查：2 个 OperatorBasicData 干员 id，60 条任务的 MissionGroup 全部属于这两个 id，未匹配 0 条。

### CHAR 奖励与新号/历史组补充核验

独立临时 harness 直接引用当前三个 crate 并加载同一真实内容包，未修改共享测试或生产 fixture。
运行前使用 `scripts/env.ps1` 指向既有项目内 CARGO_HOME / RUSTUP_HOME / TEMP；
命令为 `cargo run --offline --manifest-path tmp/mission-readonly-review/Cargo.toml --target-dir target --quiet`。
核验结束后已删除该临时目录。

- 全量统计：MissionTable.Missions 1208 条中 **1 条**带 CHAR 奖励：
  `act4mainssPermanent_5 -> char_4226_veen ×1`（RETRO）；
  ActivityTable.MissionData 3701 条中 **86 条**带 CHAR 奖励，包含当前开放活动的
  `55sideActivity_5 -> char_4246_dminon ×1`，以及历史 `52sideActivity_4 -> char_4232_hbound ×1` 等；
  普通 MissionGroups 中另有 `guide_g_8 -> char_102_texas ×1`。
  因此仅在单组响应捕获 charGet 不够，multi-group 的 RewardItemModel 必须使用真实发货明细。
- `55sideActivity_5`：首次领取普通币条目 charGet=null，干员条目 isNew=true、实例 id=1、
  itemGet 含实际凭证，dex count=1；同请求重复返回 0 个条目，count 仍 1。
  模拟已有干员的合法领取条件后，返回 isNew=false、同一实例 id、真实潜能道具/凭证/potent，
  dex count 恰增加到 2，没有因补造 charGet 多发一次。
- 新号最小状态刷新后 MAIN 桶只含 `main_1`，state=2、进度 0/1；
  写入实际主线通关状态后刷新并领取，main_1 变 3，main_2 变 2，SUB 新手组恰播种 6 条。
- 历史 SUB 组节点齐全时，连续两次 sync_sub_missions 的状态字节完全相同，已领节点维持 state=3。
  `sub_g_1=1` 且 SUB 桶已清理时，不重建 sub_1，任务数保持 0；
  GUIDE 下组已完成但节点已清理时，领取上组也不重建下组；
  MAIN 存在已完成组但 MAIN 桶为空时，不重建新号根。

## 边界

- 本轮未对官服在线会话做新抓包；临时状态回放证明代码路径变化，不能替代端到端官服认证。
- 没有补活动任务事件源、特勤节点事件源、openServerV3 流程或新端点。
  GUIDE 仅补既有组奖励领取后的组链，不为缺少注册期证据的新号无条件启用历史 GUIDE 任务。
- DAILY / WEEKLY 的锁定任务是否在前置领取前预累积全部事件，现有参考实现存在冲突；
  本轮保留原有“进行中才累积”的口径，激活不清掉已存进度，待更强抓包证据裁决。
- **跨日尚未 syncData 的领取/兑换问题已于 2026-11-15 续修。** 修前公共领取入口和
  exchange_mission_rewards 不先执行 reset_periodic；相邻工作日可复用同一 daily_g_70，
  仅校验当前组不能识别旧周期。独立 probe 用上一游戏日的 lastRefreshTs、旧满进度/点数，
  直接调用 confirm_mission 与 exchange_mission_rewards，两者均发奖且刷新锚未推进。
  当时已查五个参考项目，未找到足以裁决“领取前自动刷新”的明确实现证据，故首轮暂未改动。
  续修已把周期刷新与登录副作用分离，在请求分发前先写独立 WAL 231 再重置；
  普通领取核心不插入隐式刷新，保留旧日志重放语义。HTTP、事件顺序与强制重启结果见
  [2026-11-15 续修记录](existing-routes-alignment-2026-11-15.md)。
- 保留既有已领取状态和历史超额进度，不因新条件判定撤回玩家历史奖励。
