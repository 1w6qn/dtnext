# 05 · DoctorateTs 现状基线（高性能新服务端设计依据）

> 调研对象：`D:\develop\DoctorateTs`（Express 5 + TypeScript，Node ≥24，pnpm 11.21；主数据层默认 SQLite，可选 MySQL/PG）。
> 调研时间：2026-11-03（只读快照；未跑 git，未记录 HEAD）。方法：Node `fs` 只读统计 + `node:sqlite` 只读查询抓包索引 `tmp/capture/index.db` + 定向读码。
> 证据等级：【读码】源码/注释直接可见；【文档】仓库文档所述；【统计】本轮只读量测；【抓包】对 `tmp/capture/index.db` 的只读 SQL；【推断】由证据推出未实测；【未验证】无环境复现。

---

## 一、结论先行

1. **代码规模**：`app/` 852 个文件、240,584 行 TS（其中 `app/game/modules/` 583 文件/154,882 行）；`scripts/` 226 个代码文件/67,378 行；`lua/` 30,598 行；`tests/` 13,336 行；`packages/` 仅 3 个包/4,042 行。【统计】
2. **路由**：`app/game/routes.ts` 当前 **63 条挂载项**；2026-10-21 全路由冒烟实际扫到 **988 条**（2xx=524/4xx=448/5xx=4）。【读码】【文档】
3. **流量高度集中**：抓包 9,370 条游戏请求中，`/building/sync`（503 次/99.8MB）+`/account/syncData`（53 次/73.8MB）合计 **92.9% 响应字节**；而 **69.9% 的请求响应 <1KB**（多为轮询/心跳）。【抓包】
4. **每请求固定链路**（`app/game/app.ts`）：httpContext → bodyParser → 认证（`getPlayerData`）→ per-uid FIFO 锁 → zod 校验 → 业务 → `player.delta` getter（清补丁+触发 500ms 防抖落盘）。重请求的成本大头不是业务，而是 **1.4MB JSON.stringify/gzip 与全量存档视图**。【读码】
5. **性能数字**：静置机器 spawn→可服务 **1.66–1.75s**（负载下 3.2–3.9s）；热 `syncData` 服务端 **7.9–15ms**（stringify≈4.85ms + ETag≈1.62ms + gzip≈5.14ms），2026-10-21 加入响应字节缓存后命中 **0.5–1.0ms**；`/building/sync` CPU/req 由 **9.55ms 降到 6.99ms**；单次落盘主线程阻塞由 **9.5–12.7ms 降到 ≈3.2ms**。【文档·实测】
6. **并发**：单账号锁在 50–400 并发下已不是吞吐瓶颈，但重请求 100% 串行（`syncData` C=10 p50 106.7ms）；一个重客户端会把无锁端点 p50 从 0.26ms 抬到 14.53ms（×56）。单进程单事件循环是硬上限，多进程按 uid 分片原型 4 进程 /building/sync 吞吐 **118.8→347.6 rps（2.9×）**，未产品化。【文档·实测】
7. **数据层**：`data/excel/` 63 张游戏表 JSON（98.6MB）+ 63 个 `.meta.json`；启动 eager 加载 28 个唯一文件/46.0MB，大表懒加载 25 个文件/51.4MB + listen 后预热（阻塞 121–131ms）+ 5 分钟空闲驱逐；存档为分区级 JSON 文本缓存 → gzip level1 → SQLite `player_data` BLOB（单行 1.47M 字符 → ~150KB），9 张表、WAL+`synchronous=NORMAL`。【读码】【统计】
8. **可复用资产**：`tests/http` 20 个 `*.test.ts`/205 个用例（文档记 204）是唯一测试语料、纯 HTTP 黑盒；生成类型 `types_excel_gen` 15,948 行 + `types-playerdata` 6,146 行；协议文档 `docs/api.md` 1,665 行、`docs/design-spec.md` 2,537 行、`docs/arkhub-gateway-protocol.md` 1,352 行；另有 route-smoke/bench/抓包回放三套工具。【统计】

---

## 二、事实与证据

### 2.1 代码规模与结构

| 目录 | 代码文件 | 行数 | 职责（【读码】+ AGENTS.md） |
| --- | --- | --- | --- |
| `app/core/` | 60 | 9,036 | 配置、数据库、鉴权、日志、通用工具等基础设施；**禁止依赖 `game/`、`ops/`**（AGENTS.md:59） |
| `app/game/kernel/` | 46 | 9,432 | 玩家组合根、状态引擎、事件总线、HTTP 契约、物品管道；禁止依赖 `modules/` |
| `app/game/modules/` | 583 | 154,882 | 49 个业务模块目录；`activities/` 下另有 28 个活动族；单模块最大 roguelike 98 文件/58,898 行 |
| `app/game/routes.ts` + 模块路由 | 85 个 `*routes.ts` | — | 63 条声明式挂载；51 个 `*.schema.ts`；76 个 `public.ts` 模块门面 |
| `app/ops/` | 159 | 36,103 | 控制平面：admin 52 文件/10,416 行、TUI 81/19,057、assets/automation/capture/plugin/proxy |
| `app/server.ts` | 1 | 534 | 组合根：中间件、路由装配、监听与预热 |
| `scripts/` | 226 | 67,378 | 数据管线、schema 工具、路由枚举/冒烟、bench、APK/Lua 工具链 |
| `packages/` | 27 | 4,042 | 深模块（client-host、session-contract、example），入口点边界由 dependency-cruiser 强制 |
| `lua/` | 66 | 30,598 | 客户端插件 + 内嵌 Lua 服务端（两棵树同批下发） |
| `tests/http/` | 38 | 13,074 | 唯一测试语料（20 个用例文件 + support/lua 桥接） |
| `hook/`+`native/` | 17+18 | 11,594+3,438 | Frida hook、PC 扩展载体 |

- 【统计】`app/game/modules` 体量前三：roguelike 58,898 行、activities 25,979 行、building 12,668 行；`dexnav` 最小（40 行）。
- 【读码】`app/game/kernel` 关键文件：`player-data-manager.ts` 480 行（组合根）、`player-status.ts` 213 行（状态引擎）、`save-health.ts` 34KB（落盘前健康检查）、`inventory.ts` 43KB（物品管道）、`response-projection.ts` 12KB（delta 作用域守卫）、`http/cached-json-response.ts` 18KB（响应字节缓存）。
- 【读码】分层边界现状：`app/core` 对 `@game`/`@ops` 的 2 处命中**均为注释**（`app/core/config/asset-hooks.ts:6,18`），无运行期反向依赖；但 AGENTS.md:145-147 明示模块边界的 vitest 守卫已随 T17 删除，**只剩评审约束**。
- 【文档】`app/core`/kernel 的跨层能力通过端口注入（`plugin-host-port`、`asset-hooks`、`account-port`），组合根在 `app/server.ts` 装配——新框架可沿用此"端口+组合根"结构，但不必沿用 Express。

### 2.2 路由与流量分布

**路由规模**（【读码】`app/game/routes.ts`，2026-11-03 快照）：

- 63 条挂载项：普通前缀 45 条、根级挂载（home 拆分模块/user/activity rootRouter/别名）15 条、URL 重写别名 3 条（`/crisisV2`、`/recalRune`、`/sandboxPerm`）。
- 静态枚举产物 `tmp/_ts_routes.json` 记录 982 条"源文件→路径"（`scripts/lib/dts-routes.ts`，挂载感知的静态近似，含 `app/server.ts` 的 `OLD_AUTH_ALIASES` 11 条）；根级路径前缀分布：`/api` 112、`/v2` 52、`/user` 31、`/v3` 26，活动族占大量根级路径（`/act24side`、`/autochessSeason` 等）。【统计】
- 【文档】`tmp/route-smoke/report.md`（2026-10-21）：扫描 988 条，2xx=524、4xx=448、5xx=4（全部为 `/plugin/*` 宿主端口未注入）、显式 501 未实现 12 条；重复请求二次改档 5 条、二次扣费 25 条（提示性，未判失败）。
- 【读码】`scripts/route-coverage.ts` 做的是「私服 morgan 访问日志 与 源码注册路由」的交叉统计（`pnpm run routes:coverage -- --json tmp/route-coverage.json --top 40`），可输出未覆盖端点与头部调用路由；`scripts/route-diff.ts` 则与参考实现（ODPY）做端点差集。仓库内无提交的覆盖率产物（`tmp/` 全部 gitignored），本轮未重跑，故不给覆盖率数字。【未验证】

**抓包流量**（【抓包】`tmp/capture/index.db`：47,249 条记录、14 个 private 会话 + 1 个 ops 会话、2026-09-09→2026-11-02；`source=private` 47,242 条）：

| 指标 | 值 |
| --- | --- |
| 方法分布 | GET 38,818 / POST 8,431 |
| 状态码 | 200: 43,487；422: 2,432；202: 486；404: 422；302: 252；400: 81；403: 43；500: 36 |
| 去除 `/plugin/automation` 等控制面后 | 9,370 条游戏请求、186.9MB 响应 |
| 响应大小分档（游戏请求） | <1KB 6,550（69.9%）；1–10KB 505；10–100KB 118；100–512KB 529（104.7MB）；≥1MB 53（73.8MB）；无记录 1,615 |
| 头部端点（按字节） | `/building/sync` 503 次/99.8MB（max 206KB）；`/account/syncData` 53 次/73.8MB（max 1.44MB）；`/u8/pay/getAllProductList` 43 次/4.2MB；`/crisisV2/getInfo` 9 次/2.1MB |
| 头部端点（按次数） | `/building/sync` 503；`/account/syncPushMessage` 302；`/config/prod/official/Android/version` 110；`/account/syncData` 53 |
| 抓包记录延迟（口径未核实，见 §四） | 游戏请求 p50 2.0ms / p90 322ms / p99 2,963ms；`syncData` 均值 51.4ms（max 356）、`building/sync` 均值 31.1ms（max 545） |

> 抓包澄清：GET 中最大头是自动化桥轮询 `/plugin/automation/poll/*`（单路由最高 7,740 次），合计 32,511 条，占**全部记录 68.8%**（占 GET 的 83.8%）；**不能把这些计入游戏流量**。会话最长 1,312 分钟（含挂机），单会话最多 4,372 条游戏请求。

### 2.3 请求链路与固定成本

按执行顺序（【读码】`app/server.ts`、`app/game/app.ts`、`app/game/modules/account/routes.ts`）：

1. **HTTP 监听特化**：`keepAliveTimeout=65s`、`noDelay`、`highWaterMark=64KB`；`UV_THREADPOOL_SIZE=min(16,max(4,核数))`。实测 32 并发 2.1MB gzip：4→16 线程池 **106.3→50.2ms（2.1×）**。【读码】【文档·实测】
2. **全局中间件**：关闭 ETag（`app.set("etag",false)`，理由：1.26MB 体 sha1 1.62ms/次且 POST 永不 304）；`compression({level:1})`（gzip 快档，排除 SSE 与 `/assetbundle/`）；`bodyParser.json()`；morgan `short` → 250ms/64KB 缓冲 stdout；可选 traffic recorder（`debug.recordTraffic`）。
3. **子应用 `app/game/app.ts`**：`express-http-context`（AsyncLocalStorage）→ 再次 `bodyParser.json()`（父层已解析，实际 no-op）→ `authMiddleware`：`strategy.resolveUid(req)` + `accountManager.getPlayerData(uid)`（未加载则**同步等待** gunzip+JSON.parse+深冻结+模块初始化，冷启动首请求 133ms）→ `responseSchemaMiddleware`（全局响应骨架校验，可关，失败仅告警）。
4. **per-uid FIFO 锁**（`acquireLock(uid)`，promise 链）：`/admin`、`/plugin/automation`、`/plugin/log` 豁免；持锁后还执行 `status.ensurePeriodicRefresh()`（账号内 60s 节流）与 `retro.ensureWeeklySupplement()`。
5. **路由处理器**：`validateBody(zod)`（`safeParse`，文档称亚微秒级）+ 业务；响应统一 `res.send(player.delta)`，delta getter 将补丁 `flat()` 转对象、清空变更、**有真实补丁才** `emit("save")` → 500ms 防抖落盘。
6. **收尾**：`gameErrorHandler` 回收物品管道队列并输出统一 JSON 错误；响应 schema 校验失败仅告警。

**固定成本量化**（【文档】`性能瓶颈实测-2026-09-24.md` §0#8，录制器关闭后的活动 CPU 占比）：zod ≈4.3% + Express 链 ≈6% + 每请求日志 ≈2%。另外【读码】`authMiddleware` 每请求都要 `getPlayerData`（内存命中则只是 Map 查找 + `_lastAccess` 写入），是**设计上合理的固定成本**；真正的风险在冷请求与重请求的 CPU 抢占。

### 2.4 数据层

**Excel（游戏配置表）**（【读码】`app/game/excel/excel.ts`、【统计】`data/excel/`）：

- 共 63 张游戏表（98.6MB）+ 63 个 `.meta.json` 溯源文件（元数据合计 <0.1MB）。服务器实际加载两档：
  - **eager**：`EAGER_TABLES` 29 个键 → 28 个唯一文件（27 个 `data/excel/*.json` + `data/gacha_detail_table.json` 4.8MB）、合计 46.0MB，`init()` 用 `Promise.all` 并行读+parse（2026-09-24 基线的 excel 解析记为 ≈316ms，口径为所有 ≥50KB 的表合计 97MB，非当前 eager 清单）。
  - **lazy**：`LazyTableTypes` 26 个键 → 25 个文件、51.4MB；首次访问同步 `readJsonSync+JSON.parse`（10–65ms/张），listen 后按 9 张清单预热（`warmupLazyTables`，实测阻塞事件循环 121–131ms，2026-11-03 降到 212–382ms 总预热耗时），并启动 TTL 驱逐（`DTS_EXCEL_IDLE_EVICT_MIN` 默认 5 分钟；空闲后 heapUsed **212.1→142.7MB**）。
- 数据版本一致性在启动时校验（`verifyLoadedDataVersion`），失败仅告警；类型由生成器维护，禁止手改。

**存档（玩家状态）**（【读码】`app/game/kernel/player-status.ts`、`app/game/modules/account/account-manager.ts`、`app/core/db/player-data-repo.ts`）：

- 状态引擎：mutative `create(base,{enablePatches})` → draft → `finish()` 收集 patches；嵌套 update 复用同一 draft。**autoFreeze 关闭**后对 `rlv2/medal/dungeon/status/mission` 等子树做"深冻结排除"，让 finalize 跳过未变更子树。
- delta：`patchesToObject(changes.flat())`，仅当"存在非空补丁或 markDirty"才触发保存（2026-10-21 修复：空补丁批次不再每请求落盘）。
- 序列化：`toJSONString()` 全量缓存按 `_stateVersion` 失效；Roguelike current.player 的恢复字段在存档视图中剥离。
- 落盘：500ms 防抖（20 账号 15s 场景实测 154 次写）→ 按顶层分区做文本缓存（引用不变的分区复用 JSON 文本；原地可变 5 分区每次重序列化）→ gzip level1（异步 libuv 线程池）→ SQLite `player_data` 单行 BLOB；每 uid 一条 FIFO 写尾 promise。单次主线程阻塞 **9.5–12.7→≈3.2ms**，端到端 p50 **18.94→11.72ms**。
- 内存：12 个 real 账号 settle 时 heapUsed **279.3→229.1MB**（驱逐 TTL=3s）、RSS **506→422MB**；每账号 WorkingSet ≈10.5MB。落盘分区缓存每账号约 0.76M 字符（全局上限 64M 字符≈84 账号 LRU）；响应字节缓存全局 32MB + LRU。
- 其他旧 JSON：`data/user/*.json`（user.json 2.44MB、building 0.34MB、rlv2 0.31MB 等）仍在，属于模块级数据而非权威存档；权威存档在 `data/user/social.db`（当前 0.86MB + WAL 3.95MB）。

**SQLite/数据库**（【读码】`app/core/db/`）：9 张表（`friends`、`friend_requests`、`friend_request_log`、`visited`、`users`、`replays`、`battle_infos`、`battle_records`、`player_data`）；异步 `prepare/exec/transaction`、`?` 占位符；SQLite 打开 `PRAGMA journal_mode=WAL`、`synchronous=NORMAL`、`busy_timeout=5000`；MySQL/PG 通过 `drivers/load.ts` 动态加载，未做性能验证。

### 2.5 性能基线（4 份归档文档汇总）

环境基线（4 份文档共同口径）：Windows 10.0.26300 / Intel i9-14900HX 32 逻辑核 / Node v24.21.0 / pnpm 11.21.0 / 客户端与服务端**同机回环**；wall rps 同状态可差 ±25%，CPU ms/req 离散度 ±5%，**所有前后对比取同窗口配对中位**。

| 维度 | 关键数字 | 文档（日期） | 证据 |
| --- | --- | --- | --- |
| 启动（静置） | spawn→TCP 1.66/1.72/1.75s；listen 1.70s；首条业务日志（tsx 引导+模块图）897ms；预热 +121–131ms | 性能调研 2026-10-10 | 【文档·实测】 |
| 启动（有负载） | spawn→TCP 3.2–3.9s（×1.4–2.3，vitest 刚结束时） | 同上 | 【文档·实测】 |
| 启动（更早基线） | `pnpm start:quick` 2.0–2.5s；直接 `node --import tsx` 1.40/1.52s；excel 解析 ≈316ms | 性能瓶颈实测 2026-09-24 | 【文档·实测】 |
| 冷首 `syncData` | 服务端 133ms / 客户端 121–171ms（含存档懒加载） | 2026-09-24 | 【文档·实测】 |
| 热 `syncData` | 服务端 7.9ms（09-24）；11.6ms 不压缩 / 15.0ms gzip（10-10，1.40MB） | 09-24 / 10-10 | 【文档·实测】 |
| `syncData` 成本归因 | stringify 4.85ms + ETag/sha1 1.62ms + gzip 5.14ms + 传输地板 ≈3ms；mutative update 仅 0.025ms | 2026-10-10 | 【文档·实测】 |
| `syncData` 优化后 | 响应字节缓存命中：gzip 15.5–18ms→**0.5–1.0ms**（客户端 28.9→3.5ms）；identity 0.5–0.7ms | 性能优化 2026-10-21 | 【文档·实测】 |
| storm（同 uid 并发 syncData） | c20 31.0→2777.8 rps（p50 620.79→6.25ms）；c50 33.2→3636.4 rps（p50 1498.88→12.63ms） | 2026-10-21 | 【文档·实测】 |
| light（轻请求） | c1 2139→7748 rps；c64 8049.5→23095 rps（p50 6.44→2.58ms） | 2026-10-21 | 【文档·实测】 |
| mixed（加权混合） | 1724.4→2255.1 rps；p99 36.63→26.98ms | 2026-10-21 | 【文档·实测】 |
| `/building/sync` | 203KB、p50 17ms、占会话请求约 8%（09-24）；CPU/req 9.55→6.99ms（10-21）；10.17→7.69ms（11-03） | 09-24/10-21/11-03 | 【文档·实测】 |
| 单账号锁 | 50 并发轻请求 p50 1.04→30.8ms、吞吐 ×1.6（09-24）；后续修正：≤400 并发下锁与无锁差异在噪声内，但重请求 100% 排队（syncData C=10 p50 106.7ms） | 09-24 / 10-10 | 【文档·实测】 |
| 重客户端干扰 | 持续 syncData 期间无锁端点 p50 0.26→14.53ms、p99 0.57→61.68ms（×56） | 2026-10-10 | 【文档·实测】 |
| 落盘 | 每 556ms 一次、p50 17ms、占空比 ~3%（09-24）；主线程阻塞 9.5–12.7→≈3.2ms（10-21） | 09-24 / 10-21 | 【文档·实测】 |
| 录制器（traffic recorder） | 全量复放 2,019 请求：会话 7.47→2.60s（2.9×）、p50 2.99→0.79ms（3.8×）；20s 写 19,398 文件/30.4MB；raw 直通后 syncData CPU/req 46.09→31.64ms、p50 28.26→15.35ms | 09-24 / 10-21 | 【文档·实测】 |
| 内存（12 账号） | 预热后 heap 212.1MB；settle heap 279.3→229.1MB、RSS 506→422MB；进程树 381.5→329.2MB（启动单进程化） | 2026-11-03 | 【文档·实测】 |
| 多进程分片（原型） | 8 账号 /building/sync：1 进程 118.8 rps → 4 进程 347.6 rps（2.9×），路由正确 8/8；未产品化 | 2026-10-21 | 【文档·实测】 |
| 门禁 | 全量 vitest 63.9s/486 文件/5,869 用例（10-10）；HTTP 套件 20 文件/204 用例 37.7s（11-03） | 10-10 / 11-03 | 【文档】 |

### 2.6 可复用资产

| 资产 | 现状 | 新服务端如何复用 |
| --- | --- | --- |
| `tests/http/**` | 20 个 `*.test.ts`（as 7/gs 8/lua 5）、205 个 `it()`（2026-11-03 文档写 204，本轮 grep 205）、13,074 行；每文件独立子进程+临时 cwd+回环端口+隔离 DB；禁止 import 应用模块、禁止 fs/child_process/vi.mock（eslint 强制） | 作为**可执行协议规格**：只需替换 support 层的启动器（当前拉 `app/server.ts`），保持 HTTP 契约即得回归；断言只写客户端可观察结果，适合跨实现一致性验证。 |
| 协议文档 | `docs/api.md` 1,665 行（部分覆盖）、`docs/design-spec.md` 2,537 行（业务协议与历史证据）、`docs/arkhub-gateway-protocol.md` 1,352 行、`docs/data-workflow.md`、wiki 用户/开发手册 | 直接作为端点语义与响应形状字典；与 `reference/client-src` 的 C# 反编译结果交叉核对。 |
| 生成类型 | `types_excel_gen.ts` 15,948 行/444KB；`types-playerdata.ts` 6,146 行/176KB；61 个 FBS schema（`scripts/vendor/fbs-schemas`） | 数据模型/报文类型可直接移植；生成器 `scripts/generate-types.ts`、`scripts/cs2schema.ts` 可复用。 |
| 数据管线 | `scripts/official-excel.ts`（官方热更→`data/excel/*.json` + meta）、`schema:check/crosscheck/audit`、`update-data.ts` | 数据资产（63 张表 98.6MB + 63 个 meta）与增量校验可原样复用，避免重新逆向。 |
| 路由/流量工具 | `scripts/lib/dts-routes.ts`（挂载感知静态枚举）、`route-diff`、`route-smoke`（988 条 + JSON/MD 报告）、`route-coverage`（访问日志×源码覆盖） | 新服务端上线前用它做"路由对照 + 全端点冒烟 + 未覆盖清单"。 |
| 压测/回放 | `scripts/bench/`（`pnpm run bench` 场景 light/storm/building/mixed/save/traffic/memory，沙箱隔离、CPU ms/req 判据）、`scripts/server-replay.ts`、抓包库 47k 条（含请求体） | 作为新旧实现的**同口径 A/B 基线**；抓包库可作回放语料（注意其中 68.8% 是自动化桥轮询）。 |

### 2.7 运行时与配置事实（决定新服务端可替换边界）

- **入口与进程**：`index.ts` 负责进程兜底与 CLI，`app/server.ts#main()` 是组合根；`pnpm start` 已改为 `node --import tsx index.ts`（2026-11-03 单进程化，进程树 4→3）。CommonJS + `tsconfig` 路径别名（`@game/@core/@excel/@utils/@ops`），无 `src/` 目录。【读码】
- **依赖栈**：Express 5 + zod 4 + mutative + compression + morgan + express-http-context2 + body-parser；SQLite 走 **Node 24 内置 `node:sqlite`**（无 better-sqlite3 原生依赖），MySQL/PostgreSQL 为可选动态驱动。新实现若不换协议，可不保留 Express，但 `zod schema` 与路由表语义可平移。【读码】【文档】
- **双应用结构**：根 app 承载 `/auth`、`/config/prod`、`/api/*`、`/assetbundle`、`/admin`、`/plugin/*`、抓包与代理；根路径最后挂载 `app/game` 子应用。子应用独立关闭 ETag/X-Powered-By（父应用设置不继承）。【读码】`app/server.ts:215-420`、`app/game/app.ts:30-32`
- **数据目录按 `process.cwd()` 解析**（`data/...`）：4 份性能文档的沙箱隔离都靠"复制 `data/` 到临时 cwd 再起服"，新服务端做 A/B 与回归时可复用同一手法。【文档】
- **鉴权/控制面**：`authMode=single`（固定 uid，任意 secret 归一）或 `real`（secret→uid）；后台用 HttpOnly+`SameSite=Strict` Cookie + `X-CSRF-Token`，权限分 viewer/operator/admin；`/plugin/automation` 与 `/plugin/*` 无鉴权（绑非回环地址时启动告警）。【读码】【文档】
- **时间与加密**：`config.virtualtime` 可冻结服务器逻辑时钟（冻结期每日刷新/基建产能/AP 不推进）；`userTimestamp()` 同时用作响应 `ts` 与客户端战斗数据的加密 key，必须"同源一次取值"。【读码】`sync-actions.ts:48-58`
- **配置**：`data/config.json` + `PORT`/`BIND_HOST`/`DB_*` 环境变量；账号配置变更需重启，后台会话为进程内存储——多进程/热重载方案必须重新设计这一层（旧多进程原型未产品化的原因之一）。【读码】【文档】

---

## 三、对高性能设计的启示

1. **协议/状态语义是核心资产，运行时不是**：24 万行 `app/` 里真正难以重建的是 `playerDataDelta` 语义、存档分区形状与活动/肉鸽状态机；新服务端应优先保证**响应字节级兼容**，用 `tests/http` + 抓包回放当验收，再替换运行时（Rust/Go/多进程 Node 均可）。
2. **把"重响应"做成产物而不是每请求计算**：1.4MB `syncData` 的 12ms 里 4.85ms stringify + 5.14ms gzip；字节缓存命中可到 0.5–1ms。设计上应为每个玩家维护"快照版本 + 预编码 identity/gzip Buffer"，状态变更时失效/重建，避免在请求路径上做大对象序列化。
3. **状态引擎选型**：mutative patch 只值 0.025ms，但全量快照视图（`toJSONString`）是热点；新设计可用**不可变快照 + 结构共享**（或 SQLite 物化视图）让 `user` 全量序列化只发生在变更后，而不是每次同步。
4. **并发模型**：per-uid 单写者是对的（避免 draft 丢变更），但单事件循环下重请求排队会把整体 p50 抬高（C=10 p50 106.7ms）。建议 actor/邮箱模型 + 按请求类型的准入（重请求合并/限流），并保留已验证的"多进程按 uid 分片"路线（原型 2.9×），需补齐配置一致性与状态所有权（多进程未产品化的原因见 2026-10-21 §5）。
5. **启动与内存预算**：单进程 eager excel 46.0MB（基线记录解析 ≈316ms）+ 预热 121–131ms 阻塞；多进程原型每进程 eager 解析约 350MB RSS，这是分片路线的硬约束。新设计应评估**共享只读数据段**（mmap/共享内存/独立数据服务）或二进制表格式（项目已有 fbs 基础设施），把每进程常驻从 350MB 降下来。
6. **持久化照搬正确经验**：分区级 diff + 文本缓存 + 异步 gzip + SQLite WAL/NORMAL + per-uid FIFO，已把主线程阻塞压到 ≈3.2ms；新设计无需重造，但应解决多进程共享 SQLite 的写者归属（当前原型依赖 WAL 共享，未验证产品化）。存档 1.47M 字符→150KB gzip 的压缩比说明"文本 JSON + gzip"仍可接受，不必上二进制存档。
7. **固定成本要专项治理**：关闭 ETag（POST 无 304）、访问日志缓冲、keep-alive/noDelay/64KB HWM、libuv 线程池 16、避免 recorder 常开、避免每请求双 body-parser/多余中间件。这些在旧实现已逐项实测有效（light c64 8,049→23,095 rps），新框架应作为默认配置而非后补。
8. **性能目标建议**：以旧实现 2026-10-21 的配对数字为下限——mixed 2,255 rps、building serial 128.8 rps、light c64 23,095 rps、storm 命中态 2,778–3,636 rps、单进程 12 账号 heap ≈229MB、bench memory（8 账号）进程树 WorkingSet 稳态 ≈591MB；同时以 `tests/http` 全绿 + route-smoke 0 新增 5xx 为功能门槛。

---

## 四、未验证与风险

1. **抓包数据代表性有限**：47k 条中约 68.8% 是自动化桥 `/plugin/automation/poll` 轮询；游戏请求 9,370 条、`syncData` 仅 53 次且跨 14 个会话（最长 1,312 分钟含挂机），**不能代表真实在线分布**；抓包 `latency_ms` 口径未核实（可能含传输/代理），本文只作相对参考。【未验证】
2. **性能数字是历史快照且口径不同**：4 份文档对应不同 HEAD（09-24/10-10/10-21/11-03），配置（gzip、recorder、缓存）与机器负载不同；跨文档数字不可直接相减，只能作方向与量级参考；同机回环未测 LAN/真机 RTT。
3. **异步一致性风险仍在**：`syncData` 坚称"同一请求只读一次 delta"、`delta` getter 有副作用（清补丁+触发保存）；新实现若并发/流式化，必须保留"单写者+单次 delta 消费"约束，否则会出现客户端看到奖励但存档丢失（`player-status.ts:33-38` 记录过这类事故）。
4. **分区缓存依赖未强制的新增约束**：`IN_PLACE_MUTABLE_TOP_KEYS`、`deepFreezeExcept`、落盘健康检查三者必须同步维护；新增原地写分区若漏登记，`NODE_ENV=test`/`SAVEPATH_VERIFY_JSON=1` 的逐字节守卫会抛错，但**生产路径无守卫**。这是新数据层设计时应显式建模的"可变分区白名单"。
5. **模块边界已无机械门禁**：T17 后架构/边界 vitest 守卫删除，只靠评审；本轮抽查 `app/core` 无运行期反向依赖，但无法保证 583 个模块文件全干净。新项目若复用代码，需要重建边界门禁。
6. **路由静态枚举有已知盲区**：`scripts/lib/dts-routes.ts` 的 rewrite 前缀映射需与 `routes.ts` 手工同步，动态/条件注册靠显式规则；988 条是 2026-10-21 快照，当前 63 条挂载与当时已略有差异。真实端点全量清单应以运行时 route-smoke + 抓包为准。
7. **数据/版本风险**：`data/excel` 98.7MB 对应特定客户端版本（文档提及 2.7.71/2.7.91 等），`.meta.json` 只在更新管线中校验；换服务的首轮必须重跑 schema:check/audit 与数据版本校验，不能假定数据与客户端匹配。
8. **未覆盖**：MySQL/PostgreSQL 性能、capture 官服转发模式、Lua 内嵌服务端接管路径、24h 长稳与内存泄漏、多进程分片产品化、服务器端战斗校验的真实设备链路。
