# 离线基建产出与排班

以下命令均在仓库根目录执行。以存档导出 JSON 和对应内容包为输入，支持裸玩家对象与包在 `user` 内的导出。只调整副本，不改布局、不联网、不提交动作。要比较不同布局，可对各自已建成的存档快照复用同一个配置。

```powershell
. ./scripts/env.ps1
cargo run --offline -p dtnext-base-plan -- --save ./save.json --package ./data/pkg/<hash> --config ./base-plan.json
```

桌面控制台中打开「玩法工具 → 离线基建规划」，直接选本机存档并展开配置，无须导出或选择 JSON。命令行也可用 `--snapshot-db <state.redb>` 代替 `--save`，读取已提交的本机玩家（UID 1）数据。数据库被服务占用时请先正常停服；规划不会写入数据库。

如果每天只上线一次，可在配置中设 `"visit_schedule": {"interval_hours": 24}`，用 `--hours 72` 比较三天收益；每隔 24 小时才允许收货、交单、加速和为下一班换人；设 `change_staff: false` 可锁定现有排班，仍会计算收货、交单和加速。`gold_reserve: 0` 允许消耗库存赤金，不要求把库存耗光；无人机超过容量会溢出，预设只分配实际攒下来的无人机。不传配置时仍保持原有默认行为。这份预设优化龙门币，不会切换到消耗材料的源石碎片配方。

`base-plan.json` 示例：每 6、8、10 小时轮换上线，龙门币和经验按 2:1 计入目标；锁住某些房间的配方或人员，其余制造站允许自动在赤金与作战记录之间切换。

```json
{
  "hours": 72,
  "shift_pattern": [6, 8, 10],
  "objective": "balanced",
  "lmd_weight": 2,
  "exp_weight": 1,
  "gold_reserve": 300,
  "end_gold_reserve": 500,
  "min_lmd": 90000,
  "min_exp": 20000,
  "drain_natural_drones": true,
  "max_drones_per_shift": 100,
  "drone_priority": "trade_first",
  "default_production": "auto",
  "room_production": {
    "slot_5": "experience",
    "slot_15": "gold",
    "slot_25": {"formula": "3"}
  },
  "locked_rooms": ["slot_34"],
  "beam": 4,
  "branches": 24
}
```

| 配置 | 用法 |
| --- | --- |
| 时间 | `start`（Unix 秒，不早于存档时钟）；`hours`（1–168 小时）；`shift_hours`（1–24 小时，默认 8）；`shift_pattern`（可替换固定间隔，循环使用，最后一段截到计划终点）。每班只在结束时收货、交单和加速。 |
| 目标与底线 | `objective` 可选 `lmd`、`experience`、`balanced`。混合目标按 `lmd_weight × 龙门币 + exp_weight × 经验` 排序。每次交单后保留 `gold_reserve`，不设则保留期初赤金；`end_gold_reserve`、`min_lmd`、`min_exp` 只在最后校验。要不吃库存，可把每班库存线设为期初赤金数量。 |
| 制造 | `default_production` 和按槽位优先的 `room_production` 支持 `keep`、`gold`、`experience`、`auto`，也可用 `{"formula":"3"}` 固定指定配方。自动配方从内容包已解锁的无料配方中选；经验按产出的实际经验值统计，按单位基础生产点挑选作战记录配方。不能指定未解锁或消耗材料的配方。经验、混合或设有经验下限时，未指定的默认制造策略为 `auto`。 |
| 人员 | `change_staff: false` 保留全部驻扎；`locked_rooms` 仅锁定指定槽位的人员，不锁配方。未完成施工的房间不参与。 |
| 无人机 | 默认不用。用 `max_drones` 指定总预算（可用期初库存）；或设 `drain_natural_drones: true` 从空槽起算，只用计划内恢复的无人机，两者不同时配置。`max_drones_per_shift` 可额外限制每次上线。优先级 `trade_first` 先提升龙门币交付，有剩余可加速经验；`experience_first` 先完成经验，再考虑交付；`experience_only` 不用无人机推进贸易或赤金。设了上限或无可加速房间时，可能留有剩余。 |
| 搜索 | `beam`、`branches` 控制每班候选；`refine_rounds` 可继续组合多个房间；`boost_beam` 控制同一次上线比较多少种贸易加速顺序（1 为逐单贪心）。 |

**隔天或只在工作日上线。** 可用 `"visit_schedule": {"interval_hours": 48}` 从计划起点每 48 小时上线一次；间隔支持 1–168 小时。按星期安排时在自备配置中填写工作日及上线时间。可改 `weekdays`、`time`（24 小时制 `HH:MM`）与 `utc_offset_minutes`（固定偏移，不处理夏令时）。计划起点若不在日程里，按原排班自然推进到第一次上线；计划截止若不在日程里，不额外收货、交单或加速。首次换班从计划内可收益的上线时段开始。报告逐段标注 `visitAtStart` 和 `visitAtEnd`。周末仓库、订单和无人机都可能在满额后停止累积。

**一次对比多个方案。** `--config` 是基准，可重复传 `--compare`（最多共 8 份）：

```powershell
cargo run --offline -p dtnext-base-plan -- --save ./save.json --package ./data/pkg/<hash> --hours 168 --config ./config/base-plan.daily.local.json --compare ./config/base-plan.every-other-day.local.json --compare ./config/base-plan.weekdays.local.json
```

每个方案从同一存档、内容包和时间窗独立求解。时间窗跟随基准配置（或显式传入的 `--start-ts`、`--hours`）；其他各自的目标、约束和日程仍独立生效，其他显式 CLI 参数则覆盖每个方案。报告并排列出净龙门币、经验、合成玉、搓玉材料消耗、期末赤金、无人机、收货时点数、带操作的上线数及换班房间数，并附相对基准的差值。`settlementVisits` 不含计划起点；`visitsWithActions` 包含班初动作与期末操作，若同一时刻既结算上一班又开启下一班只算一次。要看完整班表加 `--compare-details`。个别方案不可行时保留其他结果及错误说明；比较模式用 JSON 内的 `status`（`ok`、`partial`、`error`）判断是否全部成功，基准无法求解时不给相对差值。

**限制换班操作。** 在配置里设 `"max_staff_rooms_per_shift": 2`，任一班次开始最多改动两间房的人员安排。跨房调动会把原房间和目标房间都计入；同一间房在该次上线重复调整只计一次。设为 `0` 禁止换人，收货、交单、加速以及改配方不受这项限制。每班报告 `staffRoomsChanged`。

**定量搓玉。** 在日常预设或常规配置上加入以下字段（两个 slot ID 必须换成存档里的已建成房间）：

```json
{
  "min_lmd": 0,
  "orundum": {
    "min": 600,
    "manufacture_slot": "slot_25",
    "trade_slot": "slot_24",
    "formula": "13",
    "accelerate_orders": true,
    "material_budget": {"30012": 120}
  }
}
```

`orundum.min` 指区间内实际交付新增的合成玉，不计期初玉、碎片或未交订单。规划器在上线时比较开玉站和切回赤金/龙门币；在达到合成玉目标及其他硬约束的候选里，默认选期末净赚龙门币最多的班表。龙门币和材料按存档库存与真实结算规则扣除；`min_lmd` 默认 0，搓玉模式下可设为负数，表示允许净亏的额度，而非允许钱包透支。配方 `13` 为固源岩，`14` 为装置，以存档对应内容包的解锁要求为准。玉站配方优先级高于 `default_production`，不能同时给这间制造站设 `room_production`。贸易站必须已解锁开采协力。切回时不会删除排队中的旧订单；保留足够碎片可继续交付。`accelerate_orders` 默认关闭；打开后只为能立即交付、且目标未达成的玉单用无人机，不加速制造源石碎片。可选的 `material_budget` 按材料 ID 限制计划期内实际消耗的总量：`30012` 是固源岩，`30062` 是装置；不填仍按现有库存，设 `0` 只用已有碎片。预先已完成但尚未领出的批次若结算扣料，也计入预算。报告列出累计和逐班的消耗。期末未找到达标方案时，错误会列出同一条最接近候选实际达到的数值和差额；这不是全局无解证明。

不传配置仍支持原有参数，例如 `--hours 48 --shift-hours 8 --gold-reserve 0 --drain-natural-drones`，默认优化龙门币，只收取赤金并用原有排班搜索。显式 CLI 参数覆盖 JSON 同名选项；`--shift-hours` 会禁用配置中的 `shift_pattern` 和 `visit_schedule`，恢复旧的固定间隔模式。配置里的 `visit_schedule` 与 `shift_pattern` 不能同时使用；前者优先于配置里的 `shift_hours`。需要关闭配置文件中的自然恢复模式时，将 `drain_natural_drones` 设为 `false`。未知配置项会报错，不会静默回退。

报告含有效 `configuration`、原排班对照、选中方案的累计龙门币/经验、每班赤金、实际恢复/消耗/剩余无人机和有序动作。`actionsAtStart` 是班初动作，`operationsAtEnd` 保留收货、交单及加速顺序。对照不加速，不执行强制换配方。开局库存、现存订单、原料交付限制与技能耦合由现行规则处理；有界搜索未找到符合下限的方案时会报错，不代表数学上已证明无解。
