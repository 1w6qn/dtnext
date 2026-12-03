# 管理面与控制台约束

管理面承载服务端运维接口，控制台负责展示和操作入口。本文区分当前实现与后续约束；历史进度和验收流水见[归档](archive/common-docs-2026-11-17/gui-design.md)。

## 当前实现

- `dtnext-manage` 嵌入主进程，使用独立 OS 线程、运行时、监听地址与凭据。
- 提供健康、概览、分片、玩家与分区读取、指标、配置，以及抓包环的查询、导出与清空。
- 在玩家面板提供[官服存档导入](data/02-player-state.md#官服存档导入)。由目标分片执行，确认前预览账号和覆盖范围。
- 登录支持 Bearer 和会话 Cookie；会话、Origin、CSRF 与请求体上限由管理面处理。
- `/console` 使用内置 HTML 与原生 JS/CSS，不引入 Node 构建链或 CDN。按运行概览、玩家管理、游戏内容、服务诊断、请求抓包划分入口。桌面和平板使用侧栏，手机使用底部导航。抓包页打开时自动轮询，也可暂停或手动刷新。
- 管理面通过有界分片控制通道读取现有玩家；不会为未知 UID 创建账号。读取已存在的玩家仍可能触发物化、LRU 更新或迁移。

## 修改边界

- 游戏端口与管理端口分离；管理 token 与游戏 `dev_secret` 分离，认证值不写入公开日志。
- 管理线程不直接持有玩家状态引用，也不直接改玩家 redb、WAL 或存档字节。
- 新增运营写命令时，经分片执行并记录 WAL，同时定义恢复语义。
- 管理面使用自己的信封和错误语义，不复用游戏 `playerDataDelta`。
- 控制台复用已有管理 API，业务判定留在服务端；涉及真实玩家资产的操作需明确预览、授权和审计语义。
- 绑定或认证初始化失败应有明确日志，避免把管理面不可用误报为游戏面不可用。

## 配置与定位

| 要改什么 | 源码／配置入口 |
| --- | --- |
| 监听、只读、token、会话与 Origin | `crates/dtnext-core/src/config.rs` 的 `ManageConfig` |
| API、会话、抓包展示与控制台 | `crates/dtnext-manage/src/` |
| 连接分片读模型 | `crates/dtnext-bin/src/manage_backend.rs`；`dtnext-shard::ControlRouter` 统一 UID 路由 |
| 控制队列与玩家物化 | `crates/dtnext-shard/src/lib.rs` 的 `ControlRequest`、`handle_control` |
| 游戏请求抓包环 | `crates/dtnext-net/src/capture.rs` |

未配置管理监听时默认关闭；[开发样例](../config/dtnext.toml) 则显式启用本机监听。实际端口、token 路径、默认值及弃用选项见[配置说明](configuration.md)。

## Windows 原生桌面控制台

- 双击 `start-gui.cmd` 打开 GPUI 控制台（`start-gpui.cmd` 仍可用）；首次构建需 x64 MSVC Rust、VC 工具和 Windows SDK。加 `-BuildOnly -Offline` 只用本地缓存构建。GPUI 构建不影响服务端 MinGW 工作区。
- 默认在回环端口 18443/18444 启动独立本机服务。默认只读；启用存档写入后，可按 UID 预览、创建、导入、备份和恢复。覆盖或恢复前会保留备份；确认时核对源文件或恢复摘要。运行中的游戏须先退出才能导入或恢复。
- 新桌面档在 `run/native-gpui/service/<发布 ID>/normal` 或 `maxed`。旧桌面档保留原位；停服时可显式复制到空的 GPUI 档目录。不覆盖旧档、不覆盖已有 GPUI 档、不复制管理令牌。
- 客户端页可检测已签名的 PC 游戏、查看桥和插件，或启动及配置官服/本机私服。私服只使用本窗口对应的回环服务和匹配版本。内置插件管理只修改已安装桥的配置，不替换 EXE 或 DLL。
- 资源发布可选择同版本资源、离线审计分发配置，不改全局发布。原生战斗求解、回放检查、基建规划、服务诊断和项目维护报告在 `run/native-gpui/reports`；诊断仅连接本窗口所启动的服务。
- 双击 `start-history.cmd` 打开 GPUI 历史活动页，支持 `-Package`、`-GameDir` 等历史入口参数。独立入口的槽仍在 `run/activity-history`，原桌面入口的槽仍在 `run/native-gui/history`。离线检查不下载清单；实际漫游正常退出后，启动器停服并尝试恢复原连接，外部改动到配置时不覆盖。

旧 WinForms 界面已移除；共享脚本与现有存档保留。已验证离线预检查、隔离服务启停、旧档副本重启与历史槽续接；实机历史漫游进入、退出回切未验收。

## 游戏内 Lua 控制台

顶层配置 `client_lua_console = true` 且游戏服务绑定 IPv4 回环时，`HEAD /dtnext/client-lua-console/v1` 返回协议能力。开发启动脚本会启用；其他配置默认关闭。仅当前本机私服会话完成同步且匹配原生路由、探测成功，F8「日常 → Lua 控制台」才出现；切服或隐藏时清理会话输入、输出与探测。内置命令查询场景、服务、插件状态和已加载的本地插件面板，不执行任意脚本，也不授予 WebUI 管理权限。

需要写入时，仅当游戏和管理端口都绑定本机 IPv4 回环，并显式设置 `client_lua_console = true`、`[manage].lua_console_write = true` 和 `[manage].readonly = false` 才启用。在 WebUI「玩家管理」选中已存在的目标 UID，由管理员生成五分钟有效的一次性授权码。在游戏 Lua 控制台输入 `authorize` 后在密码框粘贴授权码，再输入 `gold <余额>` 预览并用 `confirm` 提交。授权仅对指定 UID 和一次龙门币写入有效；服务端核对预览和当前余额、将新状态和审计记录一并持久化。授权码不落盘、不记进命令历史，切服或收起即从客户端清除。

## DoctorateTs 功能迁移

按能力迁移，不复用旧页面、管理鉴权模型或任意命令入口。

| 功能模块 | Next 当前覆盖 | 后续差额 |
| --- | --- | --- |
| 运行与诊断 | 概览、分片指标、脱敏配置、HTTP 抓包与导出 | 服务日志／审计查看、按任务分组的抓包 |
| 玩家与存档 | UID 查询、按业务分组查看只读分区、官服存档预览和导入、定向邮件与附件补发、同账号存档备份与恢复 | 直接发放干员、全服邮件 |
| 游戏内容 | 从运行中的内容包查询活动、寻访、物品；按名称、ID、类型搜索和分页 | 活动操作、寻访规则及保底的细查；内容目录不代表玩法已实现 |
| 资源与玩法工具 | 历史活动与资源配置有服务端或命令行入口 | 资源谱系、补齐任务、地图可视化、插件仓库 Web 管理 |
| 外部接入 | 首批不迁移 | 旧版通用官服调用、CLI 执行和游戏代理不照搬；有需求时设计独立受限操作 |

游戏内容只展示当前启动所用的内容包，不扫描历史包或读取客户端账号；活动和寻访的阶段使用服务端业务时钟。服务诊断不返回凭据、路径，也不允许修改运行配置。

### 定向邮件

在「玩家管理」选择玩家后查看实际邮箱；只有可写管理台可以预览和发送。附件从正在运行的内容包解析，只接受常用材料、经验卡、龙门币、合成玉及指定通用券；收件人领取后才入账。发件不改玩家分区，不走领取 WAL；所属分片在一次持久化事务内写邮箱、编号及幂等审计回执。重试须复用预览摘要与幂等键。

### 离线基建产出与排班

以存档导出 JSON 和对应内容包为输入，支持裸玩家对象与包在 `user` 内的导出。只调整副本，不改布局、不联网、不提交动作。要比较不同布局，可对各自已建成的存档快照复用同一个配置。

```powershell
. ./scripts/env.ps1
cargo run --offline -p dtnext-bin --bin dtnext-base-plan -- --save ./save.json --package ./data/pkg/<hash> --config ./base-plan.json
```

如果每天只上线一次，直接用 `--config ./config/base-plan.daily.example.json`。这份预设按 72 小时规划，每隔 24 小时才允许收货、交单、加速和为下一班换人；设 `change_staff: false` 可锁定现有排班，仍会计算收货、交单和加速。`gold_reserve: 0` 允许消耗库存赤金，不要求把库存耗光；无人机超过容量会溢出，预设只分配实际攒下来的无人机。不传配置时仍保持原有默认行为。这份预设优化龙门币，不会切换到消耗材料的源石碎片配方。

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

**隔天或只在工作日上线。** 可用 `"visit_schedule": {"interval_hours": 48}` 从计划起点每 48 小时上线一次；间隔支持 1–168 小时。按星期安排时可直接用 `--config ./config/base-plan.weekdays.example.json`：UTC+08:00 周一至周五 20:00 上线，周末不上线。可改 `weekdays`、`time`（24 小时制 `HH:MM`）与 `utc_offset_minutes`（固定偏移，不处理夏令时）。计划起点若不在日程里，按原排班自然推进到第一次上线；计划截止若不在日程里，不额外收货、交单或加速。首次换班从计划内可收益的上线时段开始。报告逐段标注 `visitAtStart` 和 `visitAtEnd`。周末仓库、订单和无人机都可能在满额后停止累积。

**一次对比多个方案。** `--config` 是基准，可重复传 `--compare`（最多共 8 份）：

```powershell
cargo run --offline -p dtnext-bin --bin dtnext-base-plan -- --save ./save.json --package ./data/pkg/<hash> --hours 168 --config ./config/base-plan.daily.example.json --compare ./config/base-plan.every-other-day.example.json --compare ./config/base-plan.weekdays.example.json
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

### 基建快进

可写管理台的「玩家管理 → 玩家详情 → 基建快进」接受 `deltaTime`，单位为整数秒，单次 1–86400 秒。只推进所选已有存档的设施时间：制造、贸易、训练、线索搜集、招募刷新、回收、充能、心情、暖机与施工倒计时。产物继续走原有领取流程。不会推进全服时钟、每日签到、信赖气泡的自然刷新或正在进行的线索交流期限。线索交流是否有效按提交时的业务时间判断；快进获得的新线索按持久化完成序号抽取，不因同一时刻把同一段工时拆单重抽。

接口为 `POST /admin/v1/players/<uid>/building/fast-forward`。先提交 `{"deltaTime":3600}` 读取序号，再提交 `{"deltaTime":3600,"expectedSerial":0}`（用实际预览序号替换 0）。快进和消费序号由所属分片检查后写入同一条 WAL，重复使用原序号返回冲突，不会再次推进。普通游戏接口与 Lua 龙门币授权码没有该权限。操作之后重新进入基建读取进度。

### 玩家存档备份

「玩家管理」可以查看同账号备份列表。可写管理台可以创建、删除或预览恢复；每个账号最多 8 份，每份上限 8 MiB。预览列出新增、移除及改写的分区，确认时校验当前存档和备份的摘要，期间有变更则拒绝覆盖。恢复要求使用备份对应的内容包；玩家新基线和恢复前救援快照由所属分片在一次持久化事务中提交，旧 WAL 不会覆盖新基线。仅恢复玩家分区（含服务端扩展），不回退邮箱、社交、支付等独立数据；恢复前先退出客户端，恢复后重新登录。

## 后续能力

其他运营写命令、控制面持久化、审计／幂等和桌面启动器按具体任务实现。桌面入口保持薄客户端，不复制业务逻辑或直接修改玩家存档。

日常修改遵循 [AGENTS.md](../AGENTS.md) 的按需检查方式，不把历史手工验收列表作为固定流程。
