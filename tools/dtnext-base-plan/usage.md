# 离线基建产出与排班

规划只修改存档副本，不联网、不改布局、不提交动作。比较布局时，对不同已建成的存档使用同一配置。仅有制造站也能规划经验；仅有贸易站可用库存赤金交单（按需降低 `gold_reserve`）。没有解锁赤金时 `goldFormulaId` 为 `null`，指定赤金配方仍须先解锁。

在桌面「玩法工具 → 离线基建规划」选择本机存档，或在仓库根目录运行以下命令。输入可为玩家 JSON 或含 `user` 的导出文件。

```powershell
. ./scripts/env.ps1
cargo run --offline -p dtnext-base-plan -- --save ./save.json --package ./data/pkg/<hash> --config ./base-plan.json
```

用 `--snapshot-db <state.redb>` 替代 `--save` 可只读已提交的本机玩家（UID 1）数据。库被占用时先正常停服。

## 配置排班

以下 `base-plan.json` 每隔 6、8、10 小时循环换班，龙门币和经验权重为 2:1。部分房间锁定配方或人员，其余制造站可自动切换赤金与作战记录。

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
| 目标与底线 | `objective` 选 `lmd`、`experience` 或 `balanced`。混合得分为 `lmd_weight × 龙门币 + exp_weight × 经验`。交单后保留 `gold_reserve`（默认期初赤金，0 可动用全部库存）。`end_gold_reserve`、`min_lmd`、`min_exp` 按期末校验。末次上线按两种赤金底线的较大值留货，含无人机加速交单；此前同时比较先交单再补产、提前留货两种选择，额外保留至多一条留货路线。原排班对照仍只保留 `gold_reserve`。 |
| 制造 | `default_production` 和按槽位优先的 `room_production` 支持 `keep`、`gold`、`experience`、`auto`，也可用 `{"formula":"3"}` 固定指定配方。自动配方从内容包已解锁的无料配方中选；经验按产出的实际经验值统计，按单位基础生产点挑选作战记录配方。不能指定未解锁或消耗材料的配方。经验、混合或设有经验下限时，未指定的默认制造策略为 `auto`。 |
| 人员 | `change_staff: false` 保留全部驻扎；`locked_rooms` 仅锁定指定槽位的人员，不锁配方。未完成施工的房间不参与。 |
| 无人机 | 默认不用。`max_drones` 含期初库存，和仅用计划内自然恢复量的 `drain_natural_drones: true` 互斥。`max_drones_per_shift` 限制单次用量。`trade_first` 先交单后经验，`experience_first` 相反，`experience_only` 只加速经验。制造加速会抵扣已完成的进度；除仅经验模式外，保底候选优先用无人机补齐赤金缺口。自然恢复模式同收益时优先多用无人机，有可用制造线时剩余量可投入下一份进度。受限时可能剩余。 |
| 搜索 | `beam`、`branches` 控制每班候选；分支足够时比较所有自动制造站的赤金／经验组合，不够时轮换混产比例与房间；`refine_rounds` 可继续组合多个房间；`boost_beam` 控制同一次上线比较多少种贸易加速顺序（1 为逐单贪心）。 |

常规搜索按目标排名留选。有正的收益下限或额外期末赤金要求时，中间班次保留排名靠前的半数方案，剩余位置优先覆盖不同的龙门币、经验、赤金和无人机收支。对龙门币、经验的正下限，各额外保留至多两条路线，分别追踪完整下限和按已过时间折算的下限（截至末次上线），达标后按主目标择优。期末赤金保底和搓玉另有保留路线，因此实际宽度可能超过 `beam`。末次结算先过滤未达标方案，再按目标排序。

精修每轮从新候选里选取不同产出的前缀，优先包含最接近达标的方案。每轮每个父节点、交单底线和搓玉模式最多扩展 6 个前缀、合计最多 `min(2 × branches, 96)` 个分支，同一制造站不重复切配方。所有已评估的可行方案均参与跨班筛选。加宽搜索可能改变留下的路线，收益没有单调保证。

### 自然恢复的无人机

`drain_natural_drones` 不再假设从空槽、零进度开始。规划和回放都保留期初库存及未满一架的进度，每次上线只可花掉计划开始后实际入库、尚未用过的整架。举例：

- 期初已满：溢出不算恢复，没有可花额度。若想动用期初库存，请改用 `max_drones`。
- 期初只空一格：第一次上线前最多新增一架；用掉后，下次上线还可以用新补入的那一架。
- 期初已有部分进度：计划内完成并入库的第一架计入额度，未完成不提前计入。最后一次上线后的恢复只计入期末库存，不会补做操作。

## 上线与换班

- 每天一次用 `"visit_schedule": {"interval_hours": 24}`，隔天改为 48，范围 1–168 小时。按星期排班用 `weekdays`、`time`（24 小时制 HH:MM）及固定的 `utc_offset_minutes`，不处理夏令时。
- 只在上线时收货、交单、加速和安排下一班。起点未上线则沿用原排班，终点未上线不补结算。长时间离线可能使仓库、订单和无人机满额。报告用 `visitAtStart` 和 `visitAtEnd` 标明上线时点。
- `max_staff_rooms_per_shift` 限制每班换人房间数。跨房调动两边都计，同房去重。设为 0 只禁止换人。实际数量见 `staffRoomsChanged`。

## 比较方案

用 `--config` 指定基准，重复 `--compare` 添加方案，共计最多 8 份。

```powershell
cargo run --offline -p dtnext-base-plan -- --save ./save.json --package ./data/pkg/<hash> --hours 168 --config ./config/base-plan.daily.local.json --compare ./config/base-plan.every-other-day.local.json --compare ./config/base-plan.weekdays.local.json
```

各方案共用存档、内容包和基准时间窗，可用 `--start-ts`、`--hours` 覆盖。目标、约束和日程各自生效，显式 CLI 选项覆盖全部方案。加 `--compare-details` 查看完整班表。

单方案及对比报告中的 `evaluatedCandidates` 为搜索实际评估次数，`objectiveValue` 为主目标得分。评估加宽搜索的收益时，保持目标、权重、约束与日程一致，只调整搜索参数。报告列出收支、经验、合成玉与材料、期末赤金、无人机、上线和换班房间数及相对基准的差值。`settlementVisits` 不含起点，`visitsWithActions` 按操作时点去重。

看 JSON 的 `status`（`ok`、`partial`、`error`）判断成功范围。失败方案保留错误，基准失败时不算差值。

## 定量搓玉

将以下字段加入配置，两个槽位 ID 换成存档中已建成的房间。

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

- `orundum.min` 只计计划内新增交付的合成玉。上线时比较开玉站与切回赤金、龙门币的收益，达标后默认选净龙门币最多的方案。`min_lmd` 默认 0，负值允许净亏，钱包仍须足额。
- 配方 13 用固源岩（`30012`），14 用装置（`30062`）。以内容包解锁条件为准，贸易站须解锁开采协力。玉站覆盖 `default_production`，同一制造站禁设 `room_production`。
- 切回后旧订单保留，有碎片仍可交付。`accelerate_orders` 默认关闭，启用后只加速目标未达时可立即交付的玉单，不加速碎片制造。
- `material_budget` 按材料 ID 限制实际消耗，含计划前已完成但领取时才扣料的批次。材料预算不替代仓库和钱包限制。省略预算时按可用库存与龙门币排产，已有玉单足够时只安排所缺碎片；设 0 可使用现有碎片或已预付的批次。报告列出逐班与累计材料支出（含预付）。

## 用穷举检查搜索质量

单方案命令加 `--check-quality`，例如对三间制造站用以下配置跑两班。

```json
{
  "hours": 16,
  "shift_hours": 8,
  "objective": "balanced",
  "change_staff": false,
  "default_production": "auto"
}
```

参考搜索逐班枚举各自动制造站保持现状或切换可用配方的笛卡尔积，不使用束搜索的候选生成、排序剪枝或分支上限。两者共用离线推进、收货交单策略与终局评分，并分别复跑选中班表。适用范围为固定人员、贸易站初始均为 `O_GOLD`、每间制造站有生效的制造策略、`refine_rounds=0`、不用无人机、不搓玉、不设 `end_gold_reserve`。最多 24 段，按每站不操作及各配方计算的累计评估上界不得超过 20,000。超限可固定部分制造站或缩短时长。该参数不能与 `--compare` 合用。

`qualityCheck.objectiveGap` 为穷举最优主目标减去规划值，混合目标使用配置权重。差为 0 表示本例在上述范围内主目标最优，`rankMatched` 还要求所有平分规则一致。排名不一致时，`referenceShifts` 给出参考班表，便于逐班定位差异。`evaluated` 为实际评估的班次候选总数。若穷举有解而束搜索失败，错误会给出参考目标值。该检查不验证自由换班、交单策略或规则本身的最优性。

### 2026-12-15 离线对照

基线为 `f02dd781`，内容包 `690cf02040c4`，同一份三制造、三贸易、400 干员存档，起点 `1796590802`，期初赤金 777，每 8 小时上线。以下默认固定人员、自动配方、16 小时。10 组均与穷举的完整终局排名一致，双方输出均通过离线重放。

| 目标 | 设置 | 结果（龙门币 / 经验） |
|---|---|---|
| 龙门币、经验、等权混合、经验权重 2 | 无收益下限 | 分别为 37500 / 0、5500 / 24000、31000 / 11000、18500 / 19000 |
| 龙门币 | 经验至少 16000、22000 | 分别为 18500 / 19000、5500 / 24000。旧版首组少 500 龙门币，第二组未找到解 |
| 经验 | 龙门币至少 16000、32000，另将第二组改为 `beam=1` | 分别为 18500 / 19000、34000 / 5000、34000 / 5000。旧版后两组未找到解 |
| 等权混合 | 24 小时，`slot_15` 保持原配方 | 42500 / 16000 |

另做窄搜索对照。经验目标、龙门币至少 16000 时，把 `branches` 降为 2，实得经验 17000，穷举为 19000。龙门币目标、经验至少 22000 时同样缩窄分支，搜索漏解，穷举仍有解。自由换班时，龙门币至少 32000 的经验目标由旧版未找到解变为 34000 / 5000，新版评估了 144 个候选。自由换班仅核对动作与收益，以上样本不能推断其他布局的最优率。

## 命令行与报告

不传配置时默认优化龙门币、只收赤金，可用 `--hours 48 --shift-hours 8 --gold-reserve 0 --drain-natural-drones`。显式参数覆盖 JSON，未知字段报错。`visit_schedule` 优先于 `shift_hours`，与 `shift_pattern` 互斥。命令行 `--shift-hours` 禁用两种日程，改用固定间隔。

报告含生效配置、原排班对照、累计收益、逐班赤金与无人机收支。对照不加速、不强制换配方。`actionsAtStart` 列班初动作，`operationsAtEnd` 按序列出收货、交单和加速。有界搜索未达标时列出同一最接近方案的实得与差额，仍可能存在其他解。

每份成功计划均从同一存档推至规划起点的状态重新解析并按序执行输出的动作，不再运行搜索。按真实离线规则核对换班、收支、目标与期末状态；有班表时另核对逐班明细与原排班。校验失败不会返回成功计划。完整报告的 `replay.best` 列出复跑的班次、动作、交单和无人机统计。此校验不是服务器请求或客户端实测，不证明全局最优。
