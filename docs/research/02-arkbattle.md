# 02 · ArkBattle 确定性战斗引擎调研

> 调研对象：`D:\develop\DoctorateTs\reference\ArkBattle-main`（`arkbattle@0.1.0`，GPL-3.0-or-later，ESM + TypeScript）。
> 调研方式：只读读码 + 文档，不做构建、不改文件。本快照**无 `dist/`、`node_modules/`、`external/`**，无法运行测试/演示，因此所有耗时与内存结论均为未实测。
> 证据标记：【读码】= 直接读源码；【文档】= 仓库文档/注释；【推断】= 由证据推导；【未验证】= 本快照无法确认。

## 0. 结论先行

1. **定位是「战斗片段模拟内核 + 内容库」，不是服务端**。它模拟的是明日方舟「卫戍协议」整局中的一场 tactical battle 片段（`docs/research/01-scope-and-battle-flow.md:68`），外围整局（商店、回合、LP、奖励）明确属于外部 Meta 仓库（`docs/architecture/ARCHITECTURE.md:41`）。生息演算、保全派驻不在范围内（`ARCHITECTURE.md:15`）。
2. **确定性是设计核心且基本可信**：固定 30 tick/s、整数 tick 推进、uint32 显式种子存于 State、全仓无 `Math.random`/`Date.now`/`performance.now`/`crypto.`、固定阶段顺序 + 按 id 排序、异常不发布半个 tick。测试用「双实例逐 tick deepEqual + simulateBattle 对照」验证，而不是 golden 基线。
3. **数据驱动链路完整，但偏「运行时解析官方表」**：`src/data` 直接吃官方解包表（character_table / enemy_database / 关卡 levelData / skill_table…），测试 fixtures 标明来自 Kengxxiao/ArknightsGameData 固定 commit；`src/content` 用 TS 模块写行为，不做字符串注册。仓库内**不含取表/解包/解密工具**，工具在缺失的 `external/upstream`。
4. **性能与批处理【未验证】**：仓库没有 benchmark、CI、构建产物。结构上每 tick 有十余趟全单位扫描 + 不可变 Copy-on-Write + Blocking O(B×N) 全场扫描；但 `simulateBattle` 是纯函数、无 I/O、无战斗级全局可变状态（仅按 State 键控的 WeakMap 派生缓存），天然可并行，适合封装成 Worker 任务。
5. **作为私服结算的判据**：可以当「权威重算内核 / 结算库」用，但**不能直接当完整结算服务**。硬缺口：Result 只有 4 个统计字段、没有关卡胜负与 LP/奖励（RESULT-01 P0）、部署方向缺失（DEPLOY-03 P0）、普通索敌/仇恨未完成（TARGET-01/02 P0）、内容只覆盖 4 类代表内容、无录像格式解析、无跨进程状态快照。合理分工是：ArkBattle 负责战斗规则重算与事件审计，私服外壳负责协议、结算规则、存储与反作弊政策。

## 1. 仓库形态与文档可信度

| 项 | 事实 | 证据 |
| --- | --- | --- |
| 根目录 | 只有 `docs/ src/ test/ examples/ scripts/` + 配置；无根 README、无 CI、无 benchmark | 【读码】目录枚举 |
| 构建 | `tsc -p tsconfig.json` 输出 `dist/`；无运行时依赖，只有 devDependencies；Node 22.13+ 或 24+ | `package.json:9-22` |
| 规模 | `src` 237 个 TS 文件（约 2.1 万非空行）；`test` 178 个 JS 文件（约 3.2 万行，1095 个 `test()` 用例） | 【读码】文件统计 |
| 不可运行 | `dist`/`node_modules`/`external` 均不存在；测试一律 `import ... from "../../dist/..."`；`.gitignore:1-2` 忽略 `node_modules/` 与 `dist/` | 【读码】 |
| 演示依赖 | `scripts/demo.mjs` 只是静态 HTTP 服务器，挂载 `external/upstream/{data,shared,server/sim,public}`，缺失即抛错 | `scripts/demo.mjs:8,13-20,95-98` |
| 文档定位 | `docs/architecture/` 22 篇，开头自述「这里定义项目的**目标**架构」；`06-runtime-protocol.md` 自述「仍含重构前……不能据此恢复已删除机制」 | `docs/architecture/README.md:3`；`06-runtime-protocol.md:3-5` |

结论：**以源码为事实主线、文档为设计意图**。本调研所引用的架构结论都已回源码抽查；文档与代码的出入（如旧协议文档）不作为现状证据。

## 2. 分层与入口 API（问题 1）

### 2.1 四层职责（源码实测依赖方向）

| 层 | 文件数 | 职责 | 实测依赖 |
| --- | --- | --- | --- |
| `src/core` | 185 | 战斗规则与不可变状态：battle/battlefield/unit/lifetime/projectile/geometry/navigation/common | **对 data/content/legacy 0 处导入**（源码 import 路径扫描命中 0） |
| `src/content` | 24 | 具体内容：2 干员（melantha/mudrock）、2 敌人（hound/crossbowman）、3 装置（crate/shooting-platform/tile）、4 地形、4 效果、1 弹道、2 行动 | content→core/data 206 处 |
| `src/data` | 21 | 官方表解析 + 值规范化 + 「表→Core Definition」编译（level/enemy/operator/skill/prefab/schedule/route/map/blackboard/modifier/buff-stacking…） | data→core 88 处 |
| `src/legacy` | 7 | 把 Core 适配到上游 demo/渲染（`LegacyView.pushSnapshot/pushEvents`）与测试用旧战斗构造，不承担生产协议 | legacy→core/content/data 103 处 |

【读码】依赖方向干净：`core` 不知道内容与数据格式，可独立嵌入任意宿主。文档的分层画法见 `ARCHITECTURE.md:21-43`。

### 2.2 唯一公共入口：三个函数

```ts
// src/core/battle/index.ts:1-7（只导出这些 + 类型）
initialize(input: Input): State
step(battle: State, commands: readonly Command[]): State
simulateBattle(input: Input): Result   // 循环 step 到 result === null 为止
```

- `Input`（`contract.ts:31-38`）：`map / schedule / initialUnits / initialMechanisms / predefines / deployment? / rngState` + 战斗定义 `{ predefines, maxTicks, routeMoveMultiplier }`。**一场战斗的完整初始事实都在这里，可 JSON 化（Definition 除外，见 §3.3）**。
- `Command` 的指令集合很小（8 个联合成员 / 11 个具体类型，`contract.ts:40-51`）：部署 / 撤退 / 开技能 / 关技能 / 取消行动 / 停弹道 / 预置出现 / 预置移除 / 设置或清除替代路线 / 触发分支。**这就是玩家输入面的全部内容**，规模很小，适合直接设计成战斗指令协议。
- `Event`（`contract.ts:53-89`）覆盖部署拒绝、交战、行动信号、弹道、技能、元素、阻挡建立/解除、部署、刷怪、路线、路线完成、单位移除。
- `Result`（`contract.ts:97-104`）**只有** `reason(SCHEDULE_COMPLETED|TIME_LIMIT) / elapsedTicks / spawnedCount / completedRouteCount / remainingUnitIds / unspawnedCount`。
- `State`（`state.ts:31-45`）：`definition / battlefield / mechanisms / tick / execution / deployment / lifetime / schedule / predefinedPresence / completedRouteCount / result / events / removedUnits`；`execution` 统一持有 `rngState` 与各身份计数器（`execution/state.ts:7-14`）。

### 2.3 每 tick 的固定阶段顺序（确定性骨架）

`runtime.step`（`runtime.ts:79-160`）是一串显式的纯领域操作接力：

```text
部署资源推进 → 预定义(appear/remove) → 战斗准备(取消行动) → 部署命令
→ 刷怪(日程推进) → Unit tick Hook → Effect 推进 → Elemental → Skill
→ 路线命令 → Combat(Action 全程) → Projectile → Movement → Mechanism
→ Blocking(每 tick 统一搜索) → 路线完成 → 预置/日程对账 → 结果/事件收尾
```

该顺序是**项目政策**而非官方复刻：`docs/research/00-INDEX.md:42` 明确「固定 30 tick/s 和 `Combat → Projectile → Movement` 是已接受的项目政策，无须复制官方对象 UID 队列」。

### 2.4 一场战斗怎么搭（集成样板）

`src/legacy/tactical-demo-content.ts:39-134` 是现成的最小集成链：`prepareOperator/prepareEnemy`（官方表→Profile）→ `content/operators/*.create`（Profile→Unit Definition）→ `createInput` 路线（`creation/route.ts:52`）→ `{type: "TIMELINE", spawns}` 手动排波次 → 组装 `Input`。最小可跑对局参考 `test/sim/battle.test.js:197-223`（初始化 → 每 tick step → simulateBattle 结果对照）。仓库没有正式「关卡目录 / 场景注册表」，测试与 demo 各自拼 Input（见 §4.4）。

## 3. 确定性怎么保证（问题 2）

### 3.1 五道防线（全部读码确认）

| 维度 | 做法 | 证据 |
| --- | --- | --- |
| 时间步 | `TICKS_PER_SECOND = 30`；逻辑只在整数 tick 推进；core 不读时钟 | `src/core/tick.ts:1`；`ARCHITECTURE.md:197` |
| 随机 | 自带 Rng = mulberry32 变体（`rngState = (rngState + 0x6d2b79f5) >>> 0`），seed 必须 uint32；**State 只存 `rngState` 数字**，消费后以新 State 接续 | `common/rng.ts:39-56,115-117`；`execution/state.ts:8` |
| 环境熵 | 全仓 `src` 搜 wall-clock / 随机 API（Math.random、Date.now、performance.now、crypto、new Date）= **0 处** | 【读码】grep |
| 身份/顺序 | 各身份计数器在 State；tick 内候选按 `unitId` 排序；Targeting 比较器要求追加确定性 tie-break；Effect 每次派发独立固定候选 | `execution/state.ts:9-13`；`steps/combat.ts:24-27`；`steps/movement.ts:77-80`；`targeting.md:52`；`ARCHITECTURE.md:189` |
| 失败原子性 | 异常直接抛出，赋值不发生、不发布半成品 tick；已结束战斗 step 返回原 State | `ARCHITECTURE.md:209-211`；`runtime.ts:80-82` |

浮点：位置/距离是普通 JS double，没有定点化（对照官方 Q32.32，`docs/research/01:99`）；只在少数数值归一化用半值取偶（`blocking/blocker.ts:120`、`skill/ammo.ts:41`）。故「同版本、同实现路径」可复现；跨平台的逐位一致性没有形式化保证【推断】。

### 3.2 测试怎么验证确定性

- **双实例对拍**：同一 Input 建两个 runtime，逐 tick `assert.deepEqual`，最终 State 也相等；还断言两边 `navigation` 相同（`battle.test.js:197-209,226-240,474-492`；`battle-input.test.js:324-341`）。
- **整场 walkthrough 对照**：`simulateBattle(input)` 与手动 step 的 `result` deepEqual（`battle.test.js:219`）。
- **RNG 对拍**：用 `createRng(seed)` 预测下一次 `state()`，断言战斗 State 的 `rngState` 一致（`battle.test.js:155-167`）。
- 特征：**不用 golden JSON 基线**，靠「自洽重放」。优点是不怕重构；缺点是跨版本行为变化没有自动回归基线【推断】。

### 3.3 存档 / 回放现状：只支持进程内

- State 是不可变值，但 **Definition 里含函数**（Hook、Action 程序、Effect 回调）；文档明确「跨进程导出与恢复由序列化边界转换数据、重新关联定义和行为，不以运行时定义注册表替代恢复协议」（`ARCHITECTURE.md:234`，另见 `ARCHITECTURE.md:230,246`）。
- 全仓 `src` **没有序列化/反序列化实现**（`structuredClone`/`JSON.stringify` 命中 0）；`test/helpers/snapshot.js` 只是测试用深拷贝工具。
- 因此「存档与回放」目前 = 进程内保留旧不可变引用。**正确路线【推断】**：只持久化 `Input + commands[]`（小、可 JSON、可摘要哈希），需要时用同版本引擎重算；不要试图序列化 State。

## 4. 数据驱动内容格式（问题 3）

### 4.1 链路

`官方解包表 JSON` →（`src/data` 解析/规范化）→ `纯数据 Definition` →（`src/content` 组合 Capability/Effect/Hook）→ `Unit Definition` → `battle.initialize(Input)`。

### 4.2 Data 层关键入口（`src/data/arknights/`）

| 文件:行 | 作用 |
| --- | --- |
| `level.ts:580 / 715 / 724` | `parseLevelContent / createLevelDefinition / parseLevelDefinition`：解析关卡表（`mapData, routes, extraRoutes, waves, branches, enemyDbRefs, options, predefines, hardPredefines, tilesDisallowToLocate…`） |
| `enemy.ts:352 prepare` | `enemy_database`：取 level 0 与目标 level 分层合并 + `overwrittenData` → `Profile`（HP/ATK/DEF/法抗/攻速/BAT/移速/半径/质量/阻挡/眩晕免疫/tags…） |
| `operator.ts:513 prepare` | `character_table` 精英阶段等级插值 + 信赖 + 潜能 + 天赋候选 + 模组（`uniequip_table`/`battle_equip_table`）→ `Profile`（含 range/skill/talents/moduleTrait） |
| `skill-definition.ts` / `skill.ts` | 技能表解析与预置技能黑框解析 |
| `schedule.ts:101 compileSpawnSchedule` | 关卡波次/分支 + 敌人引用 → Core `SpawnScheduleDefinition` |
| `movement-fragment.ts:30 compileLevelMovementFragment` | 关卡+敌人 → **可直接 initialize 的 battle Input**（测试主用法） |
| `map.ts` / `route.ts` / `blackboard.ts` / `modifier.ts` / `buff-stacking.ts` / `terrain.ts` / `tick.ts` | 地块/路线/黑框/属性公式/BUFF 叠加/地形控制/秒↔tick 转换 |

### 4.3 与官方 excel 数据的关系（关键事实）

- **不是自定义 schema，直接吃解包表**。fixtures 头部记录来源：`test/fixtures/arknights/main-mode-units.json:2-15` = `Kengxxiao/ArknightsGameData @17759cc8cdf37388414145d16262a3a06f3ab25e`，路径 `excel/character_table.json`、`skill_table`、`range_table`、`uniequip_table`、`battle_equip_table`、`favor_table`、`levels/enemydata/enemy_database.json`、`enemy_handbook_table.json`。
- 敌人 fixture 是 `enemy_database` 原样结构：`Key / Value[].level / enemyData.attributes.{maxHp,atk,def,…}`，字段带 `m_defined/m_value`（`enemy_1000_gopro.json:1-40`）。
- 结论：**私服可以复用同一公开数据源**（同一批 excel/level 表），但取表、版本固定、字段校验要自己做——本仓库不含 `tools/build-data.mjs` 之类的取数工具（该工具与 `data/stages.json` 在缺失的 upstream，见 `docs/research/01:30,34,48`）。

### 4.4 Content 格式与覆盖边界

- 格式：**TS 模块显式组合**，如 `content/operators/melantha/unit.ts:36-56` 的 `Definition extends UnitDefinition & Pick<CapabilityDefinitions, "action"|"blocker"|…> { profile; direction }`；行动写在各角色 `action.ts`，技能/天赋/模组分别组合。文档明确「不通过字符串动态装载技能或 Effect 程序」（`docs/architecture/content.md:9`）。
- 关卡不在 content 里：仓库没有关卡清单/场景库；卫戍关卡数据在上游 `data/stages.json`（`docs/research/01:48`）。生产化需自建「官方关卡表 → Input」编译器，样板就是 `tactical-demo-content.ts`。
- 覆盖**很小**：仅 2 干员 / 2 敌人 / 3 装置 / 4 地形 / 4 效果 / 1 弹道；文档自述「Data 配置和四个代表内容已跑通；不能推定所有天赋、技能、敌人及分支模板已实现」（`tactical-semantics.md:88`）。全量私服内容 = 内容工程，不是配置开关。

## 5. 单场模拟性能与批处理（问题 4）

### 5.1 可确认的事实

- **无 benchmark、无 CI、无构建产物**（目录枚举 + `bench|perf` 文件名搜索 0 命中）；本快照**无法给出单场耗时、QPS、内存数字**【未验证】。
- 每 tick 成本结构【读码】：
  - 十余趟全单位扫描：各 step 普遍 `units.all(battle).filter(...).map(...).toArray()`（`runtime.ts:92-123` 及 `steps/*.ts`）。
  - 不可变 Copy-on-Write：`battle/unit.update` 会复制 `units` Map 并重建 `lifetime.dependencies` 投影（`battle/unit.ts:45-94,164-202`）；`events` 每 tick 新建数组。
  - Blocking：每 tick 对每个 blocker 扫全场其余单位做距离比较（`blocking/operations.ts:457-465`，`425-448`）→ O(B×N)，再逐关系 `update`。文档明说「先稳定语义，再优化性能」（`blocking.md:19`；`ARCHITECTURE.md:175`）。
  - Navigation：`initialize` 时为 WALK/FLY 各建一张寻路 Map（`battlefield/state.ts:16-20`）；某目标点首次查询跑全图 Dijkstra + smoothing（`navigation/field.ts:18-108`），结果按 Map 实例缓存在 WeakMap（`navigation/cache.ts:7-47`）——**初始化成本可能高于单 tick**，且缓存随 State/Map 身份，不跨战斗共享。
  - 规模：单场上限由关卡 `maxTicks` 决定；样例 `act1autochess_01` 为 1350 tick ≈ 45 秒逻辑（`battle.test.js:151`）。
  - 内存与数据加载：Definition 是模块级静态对象、可跨场共享；每场 State 自带 `battlefield`（units Map + WALK/FLY 导航 Map + 每个已查询目标点的 Field 数组，量级 O(格子数)）。引擎不保留历史 tick（`events` 每 tick 重建），但调用方若保留旧 State 引用，COW 会保留整条版本链，录像/快照场景要控制引用。Data 层是**运行时解析**（测试里每次 `readFileSync` + `parse`），没有预编译缓存或注册表（`battle.test.js:53-55`）。
- **批处理能力【读码】**：`simulateBattle`（`runtime.ts:162-170`）循环 step 到结束、无命令、无 I/O、无模块级可变状态；Definition 是模块级静态对象，可跨场共享引用；唯一进程内状态是 WeakMap 派生缓存（随 State 回收）。

### 5.2 对高性能设计的启示（推断，待实测）

- 单场（百单位级、分钟级）在 Node 上大概率是**几十~几百 ms** 量级，但必须实测后再定 SLA；若做全量玩家战斗高并发权威重放，单线程串行必然成瓶颈。
- 优化优先级（按结构判断）：① 关卡编译产物与静态数据跨战斗共享（含 Navigation field 预热/按关卡 LRU）；② 把每 tick 全量扫描改成按能力/空间索引；③ Blocking 加空间索引；④ COW 热点（Map 拷贝）换持久化容器；⑤ 事件与快照生成开销。**改造前先补 benchmark**（当前 0 基线）。
- 并行化天然可行：一场 = 一个纯函数任务；用 `worker_threads` / 子进程池，一 job 一场，硬超时用 `worker.terminate`。

## 6. 作为私服「战斗结算」的接口关系（问题 5）

### 6.1 它能提供什么

1. **权威重算内核**：Input + commands 完全显式、无外部依赖；同版本 + 同 seed → 同结果（`ARCHITECTURE.md:19`）。
2. **事件级审计流**：Event 覆盖部署/刷怪/阻挡/路线/弹道/技能/移除，可用于对账与定位，比只比最终数字更可靠。
3. **规则唯一实现源**：伤害/治疗/元素/技能/阻挡/路线/寻路均有设计文档（22 篇）与大量测试（1095 用例），可作为战斗规则实现基线。
4. **集成形态**：文档明确 Core「可以在服务器、浏览器和无界面测试中使用；时钟、网络、文件和渲染由外层负责」（`ARCHITECTURE.md:33`）——**同进程库**比独立服务更贴合其设计。

### 6.2 直接当结算服务的硬缺口（文档自述 + 读码）

| 缺口 | 内容 | 证据 |
| --- | --- | --- |
| 结果太薄 | 仅 `SCHEDULE_COMPLETED/TIME_LIMIT` + 4 个统计；没有关卡生命（LP）、星级、掉落、奖励、模式胜负 | `contract.ts:97-104`；`tactical-semantics.md:87`（RESULT-01 P0）；`docs/research/01:231` |
| 部署方向 | `DeployRequest` 只有 `cardId + tilePosition`，方向固定在 Definition，无法表达同卡两次不同朝向 | `deployment/operations.ts:14-21`；`tactical-semantics.md:81`（DEPLOY-03 P0） |
| 索敌/仇恨 | 普通仇恨事实与标准排序未接入，现内容显式用 distance 比较器 | `tactical-semantics.md:54-55`（TARGET-01/02 P0） |
| 内容覆盖 | 2 干员 / 2 敌人 / 3 装置 / 4 地形 | `src/content/`；`tactical-semantics.md:88`（CONTENT-01） |
| 无录像解析 | 全仓无 battleReplay / 解密 / 录像相关代码；demo 注释里的 `recordings/*.json` 来自缺失 upstream | 【读码】grep 0；`examples/legacy/render-demo.js:2-5` |
| 无跨进程快照 | 见 §3.3；State 含函数，不能 JSON 往返 | `ARCHITECTURE.md:234` |
| 版本敏感 | 确定性以「相同程序版本」为前提；行为随 content/data 版本变化 | `ARCHITECTURE.md:19` |

### 6.3 三种可落地模式与取舍

- **A. 重放校验（推荐先做）**：服务端保存 `{engineVersion, contentVersion, dataVersion, seed, inputDigest, commands[]}`，用引擎重算 → 对比 `Result` 与事件摘要。前提是**能拿到客户端操作流**；只有最终结果时无法校验（引擎不是推断器）。
- **B. 服务端权威模拟**：服务端自己 `step` 并把 Event 下发客户端（客户端只做表现）。引擎 API 支持，难点在内容覆盖与协议，不在引擎。
- **C. 客户端权威、服务端不校验**：官方是否校验战斗结果，**本仓库无证据**【未验证】。
- **规则差异风险**：项目明确「大语义遵从官方、小差异从简」，且存在**有意不同于官方**的项目规则——弱点伤害、HEAL_FREE、固定出征顺序、30Hz 固定阶段（`tactical-semantics.md:12-14`；`00-INDEX.md:42-46`）。因此**不能把它当作「与客户端逐帧一致」的判据**；冲突时应以服务端为权威，而非要求引擎复刻客户端。

## 7. 独立结算服务的架构要求（问题 6，建议）

1. **进程模型**：`worker_threads` 或子进程池，一 job 一场战斗；worker 内加载**同一版本** content/data 模块，用业务参数（stageId/关卡数据版本/阵容/seed）构造 Input。**不要跨线程传 Definition**（含函数，不可序列化）。
2. **无状态化**：引擎不持有战斗级可变单例（唯一进程级共享是 WeakMap 派生缓存 `navigation/cache.ts:7-47`，按 State 弱引用回收）；不跨请求缓存 State，每请求从 Input 重建。
3. **超时与资源保护**：`maxTicks` + 实体/命令数量上限做预算；硬超时 `worker.terminate`；入参校验（地图尺寸、初始单位数、命令数、tick 上限）防恶意负载。
4. **版本治理**：确定性依赖版本（`ARCHITECTURE.md:19`）；战斗记录必须持久化 engine/content/data 三版本 + 输入摘要；结果不一致先按版本隔离复现。
5. **批处理与吞吐**：一场一 job，池内并行；同关卡共享静态编译产物（现需外置缓存，见 §5.2）；先建 benchmark 再谈优化。
6. **结果产物**：在引擎外定义结算 DTO（击杀/漏怪/费用/撤退/技能次数/事件摘要 hash）；引擎的 `Result` 不够（见 §6.2）。
7. **存储**：存「输入 + 命令 + 结果摘要」（录像=可重算输入），不存 State（含函数且随实体增长）。
8. **运行环境**：Node ≥22.13、纯 ESM、无运行时依赖；产物需自行 `tsc` 构建；**GPL-3.0-or-later**（`package.json:6`）——作为服务端分发/修改的开源义务需法务确认（本调研不作法律结论）。

## 8. 未验证与风险清单

1. **性能数据全部未验证**：无构建产物、无 benchmark；§5.2 的「几十~几百 ms」是推断，不是实测。
2. **演示/legacy 链路不可复核**：`external/upstream` 缺失，`scripts/demo.mjs` 与 `examples/legacy/render-demo.js` 无法运行；「渲染联调可用」未验证。
3. **与官方一致度只有文档自述声明**：无逐机制回归基线；tactical-semantics 仍有明确不一致的 P0（索敌、部署方向、结果结算）。
4. **数据版本绑定客户端**：fixtures 固定 GameData commit；换数据版本需重新验证行为（未验证）。
5. **跨平台浮点逐位一致**未做形式化验证【推断】；同一 Node 版本、同一平台内按设计可复现。
6. **战斗录像/客户端操作流**：格式、是否加密、服务端能否获取，均在本仓库之外【未验证】——这是私服「服务端权威结算」的前置未知，需另立调研。
7. **许可证**：GPL-3.0-or-later 对闭源私服/二次分发的约束需单独确认。
8. **文档与代码可能不同步**：`docs/architecture` 是目标架构；本调研结论已尽量以源码为准，但未逐条核对 22 篇文档。

## 9. 给本项目（DoctorateNext）的 3 条直接建议

1. **把它当「结算内核库」而不是「结算服务」**：同进程 ESM 导入，或封装成 Worker 任务；接口收敛为 `(stageId, formation, seed, commands[]) → (Result, Events)`。
2. **自研三件套再上生产**：① 官方表取数/版本固定（复用 Kengxxiao 数据源）；② 「关卡+阵容 → Input」编译器（以 `tactical-demo-content.ts` 为样板）；③ 结算 DTO + 事件摘要 + 输入摘要格式。
3. **先补 benchmark 再谈高性能**：至少覆盖「典型关卡 × 10/50/120 单位」的单场耗时与内存；以数据决定是 Worker 池、同关卡共享缓存，还是替换 COW/Blocking 实现。
