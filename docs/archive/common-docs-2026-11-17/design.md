> 2026-11-17 改写前快照。本文保留原文，仅调整本地 Markdown 链接。当前入口见[重写后文档](../../design.md)；旧章节号、阶段状态与统计仅供追溯。普通路径仍按原文件位置或仓库根目录解读。

---

# DoctorateNext · 从零设计的明日方舟高性能服务端

> 版本：2026-11-03 第二版（替代第一版；第一版已归档到 archive/design-v1.md）。
>
> **测试策略（2026-11-05 起）：本项目不写自动化测试。** 用户要求移除并禁止编写任何测试；正文中历史条目提到的
> 测试/冒烟脚本均已被移除，仅作历史记录，不代表当前仓库状态。
> 本文是**从零开始的设计**，不是现有实现的移植方案。参考项目（DoctorateTs、OpenDoctoratePy、OpenBachelor、ArkBattle、Stronghold）与 8 份调研只作为**行为规格与证据来源**；它们的架构、模块形状、状态分区、验收方式不作为设计输入。

---

## 0. 为什么重做

第一版设计有一个根本问题：它把"现有服务端"当成了设计的起点。

| 第一版的继承假设 | 后果 |
| --- | --- |
| 沿用现有 54 个存档分区、988 个端点的模块划分 | 设计变成"给现有业务换个运行时"，没有回答"系统应该怎么分解" |
| 沿用 excel JSON → 类型 → 运行时对象的管线 | 数据层只在旧管线末端优化，跳不出"98MB JSON 常驻"的框架 |
| 以"按流量把旧模块逐个迁到 Rust"为实施主线 | 工程重心是移植旧代码，而不是用新架构重新实现规则 |
| 以旧的 HTTP 测试套件与 bench 数字作为验收中心 | 目标被旧实现的性能画像锚定 |
| 语言选型围绕"Go vs Rust"而不是围绕系统需求 | 技术决策来自对比表，而不是第一性原理 |

第二版反过来：**先列出不可变约束，再从性能成本结构推导架构；数据、协议、状态全部重新设计来源与表示。** 旧实现只在两件事上出现：作为行为参照（对拍 oracle：真实存档/抓包回放 + 人工核验）和作为存档导入的兼容目标。

### 0.1 核心判断

**服务端本质上是一个"玩家状态机 + JSON 投影缓存 + 顺序日志"，瓶颈不在游戏逻辑，而在字节的表示、编码、压缩与跨线程协调。** 因此：

- 状态按**玩家分片、分片独占**，热路径无锁、无跨核共享、无异步运行时竞争；
- 状态是**类型化的紧凑结构**，JSON 是它的**投影**，大响应是**预渲染片段的拼接**（热路径近似 memcpy）；
- 持久化是**追加日志**（日志即事实，状态是缓存），不是"定期把大对象写进数据库"；
- 数据直接使用**官方 FlatBuffers 二进制表**（mmap 零拷贝），不经过 JSON 物化；
- 协议类型、校验器、JSON 编码器从**客户端契约生成**，手写代码只留给游戏规则。

---

## 1. 不可变约束

设计自由只存在于服务端内部。服务端外部只有三样东西不能改。

### 1.1 客户端会话契约（唯一硬约束）

| 事实 | 对设计的含义 |
| --- | --- |
| HTTP/1.1 POST + JSON，keep-alive；确认 gzip | 网关必须是 HTTP/1.1 + JSON + gzip；内部可以任意二进制 |
| 登录响应头下发 seqnum，后续请求带 uid/secret/seqnum，服务端回写 | 每玩家请求天然串行；服务端无需为同一玩家设计并行写 |
| 单次 syncData 1.29-1.46MB（gzip ~200KB）；building/sync ~203KB；70% 请求 <1KB | 成本由**字节**决定；大响应必须走缓存/预渲染 |
| 请求 ≥60KB 走 multipart（部件名 json/json_info） | 网关必须支持 multipart，不能只做 application/json |
| 客户端 gzip 靠魔数嗅探 + 手动解压 | 响应压缩只需正确 gzip 语义，不要额外编码花样 |
| 资源链 Range/HEAD、可中途 abort、禁 gzip | 资源面按 CDN 语义实现，与游戏 API 分离 |
| 客户端已被 patch（信任任意证书/允许明文） | 安全边界只能在服务端：secret、seqnum、限流、票据 |

### 1.2 数据与协议的来源

- **数据**：官方热更包里的 TextAsset 就是 FlatBuffers（0x80 头 + FBO）；FBS schema 可从社区/客户端还原（OpenArknightsFBS 61 张、OpenBachelorM 1,816 张跨 38 版本）。部分表是 AES-CBC JSON 或 BSON。
- **协议**：客户端反编译的请求/响应类、ServiceCode 表、抓包会话，是端点与字段的唯一权威。
- 数据层与协议层都可以**直接从官方产物生成**，不需要经过任何第三方服务端的 JSON/TS 类型中间态。

### 1.3 可选的兼容约束

现有存档（DoctorateTs 的 gzip JSON player_data、OpenBachelor 的 delta 覆盖层）可以导入到新状态模型，导出用于回滚。**这是工具，不是架构约束。**

---

## 2. 性能的第一性原理

### 2.1 一次请求的钱花在哪

以 syncData 为例（旧实现实测，语义不变）：

| 环节 | 成本 | 是否可结构性消除 |
| --- | --- | --- |
| 业务规则（状态更新、查表） | ~0.025ms | 已经不是瓶颈 |
| 状态 → JSON | 4.85ms / 1.26MB | **可**：片段缓存后只剩 memcpy（~0.1-0.2ms） |
| ETag/哈希 | 1.62ms | 可（POST 无 304，直接不做） |
| gzip | 3.4-5.1ms | **可**：按版本缓存；未命中才压缩 |
| 传输 1.4MB | ~3ms（回环） | 不可消除（物理） |
| Express 路由 + zod + 日志 | ~0.3ms + 12% 活动 CPU | 可（静态路由、生成校验、默认无逐请求日志） |
| 跨请求互相阻塞（事件循环） | 一个重请求让全站 p99 恶化 50-100× | 可（分片/多核，重请求只占一个核） |

结论：**真正的结构性浪费只有四类**——重复序列化、重复压缩、重复哈希、以及"所有玩家共享一个执行线程"。

### 2.2 由成本结构推出的四条设计律

1. **能缓存成字节的，绝不缓存成对象**：响应在状态版本未变时是常量字节流。
2. **能 memcpy 的，绝不重新编码**：把大响应拆成"每分区预渲染片段 + 版本"。
3. **能独占的，绝不共享**：玩家状态按分片独占；共享的只有只读数据与只读索引。
4. **能顺序写的，绝不做随机写**：持久化是一条追加日志 + 定期快照，而不是"每请求更新一行大对象"。

### 2.3 目标（推导值，非旧实现的数字）

| 指标 | 目标 | 推导 |
| --- | --- | --- |
| 轻请求 p99 | ≤2ms（同机回环） | 网络地板 ~0.3ms + 解析/路由 <0.1ms + 编码 <0.1ms + 队列 <0.5ms |
| syncData（命中缓存）p99 | ≤10ms | memcpy 0.2ms + 传输 3ms + 队列/调度余量 |
| syncData（未命中）p99 | ≤40ms | 编码 2-3ms + gzip 3-5ms + 传输 3ms + 余量；且不拖累其它分片 |
| 单分片（1 核）活跃玩家 | 500-1,000 | 1 req/s/玩家、平均 CPU ~50µs、重端点为突发 |
| 单机 8 分片活跃玩家 | 4,000-8,000 | 线性 ×8 |
| 每玩家常驻内存 | ≤600KB（活跃） | 类型化状态 + 整型 ID 化 |
| 冷启动 | ≤300ms | mmap 数据包（无解析）+ 日志尾部重放 + 快照索引 |
| 崩溃恢复（正常停机后） | ≤1s | 快照 + 尾部日志 |
| 资源面 | 单机 ≥1GB/s（页缓存命中） | sendfile/TransmitFile，磁盘与网卡为限 |

### 2.4 不追求

- 不追求"单机 10 万玩家"；追求"单核容量可预测、尾延迟稳定、可以按分片线性加核"。
- 不追求"零停机热升级"；追求"重启后确定性恢复"。
- 不追求"通用事件溯源框架"；只做单进程内、按分片的追加日志。

---

## 3. 架构

### 3.1 全景

    ┌──────────────────────────────────────────────────────────┐
    │  IO Reactor（1-2 线程，epoll/IOCP）                       │
    │  accept / 解析 HTTP / 鉴权(secret→uid) / 按 uid 路由      │
    └───────────────┬──────────────────────────────────────────┘
                    │ SPSC 队列（请求字节，通常 <2KB）
        ┌───────────┼───────────┬───────────┬───────────┐
        ▼           ▼           ▼           ▼
    ┌────────┐  ┌────────┐  ┌────────┐  ┌────────┐
    │Shard 0 │  │Shard 1 │  │Shard 2 │  │Shard N │
    │独占核  │  │独占核  │  │独占核  │  │独占核  │
    │玩家状态│  │玩家状态│  │玩家状态│  │玩家状态│
    │定时器  │  │定时器  │  │定时器  │  │定时器  │
    │日志写  │  │日志写  │  │日志写  │  │日志写  │
    └───┬────┘  └───┬────┘  └───┬────┘  └───┬────┘
        │ 响应 Bytes（所有权移交，零拷贝）    │
        └───────────┴───────────┴───────────┘
                    ▼
    IO Reactor 写 socket
    ┌──────────────────────────────────────────────┐
    │ 共享只读：数据包（mmap FBO）、契约、索引      │
    │ 辅助线程：压缩池、快照、指标、管理 API        │
    │ 独立进程（可选）：实时会话服（TCP 房间）      │
    └──────────────────────────────────────────────┘

### 3.2 分片模型：share-nothing

- **分片数 = 可用核数**（可配置 1..N）；每个分片是一个 OS 线程 + 独占的玩家状态表 + 独占的定时器 + 独占的日志文件。
- **路由键 = uid**：uid 哈希到分片；同一玩家的所有请求永远落在同一分片，天然串行（客户端本身也串行）。
- **分片之间没有共享可变状态**：不共享玩家对象、不共享锁、不共享缓存。跨分片操作只走消息（§3.5）。
- **共享只读**：数据包（mmap）、契约表、只读索引在所有分片间共享，无锁读。

### 3.3 为什么是"分片独占"，不是"共享状态 + 锁/actor"

| 方案 | 问题 |
| --- | --- |
| 共享内存 + per-player 锁（第一版） | 锁本身不难，但跨核 cacheline 争用、调度抖动、死锁顺序、await 与锁的组合都会搞坏尾延迟；也无法做确定性重放 |
| actor-per-player（每玩家一个 task） | 任务数随玩家线性增长、调度与内存开销大；客户端已保证串行，actor 没有额外收益；跨玩家操作要额外协议 |
| 无状态 worker + 外部存储（Redis/DB） | 每次请求要把 1.4MB 状态序列化/反序列化到外部存储，网络往返吃掉全部收益 |
| 微服务 | 私服规模不需要；拆分会把"一次玩家操作"变成分布式事务 |
| **share-nothing 分片** | 与客户端串行模型同构；热路径无同步原语；可确定性重放；线性扩展；跨玩家操作可用消息补齐 |

分片的代价是跨玩家操作与负载不均，二者都有明确解法（§3.5、§3.6）。

### 3.4 线程与工作划分

| 角色 | 数量 | 职责 |
| --- | --- | --- |
| IO reactor | 1-2 | accept、HTTP 解析、鉴权（secret→uid）、按 uid 路由、写响应、连接生命周期 |
| Shard | N = 核数 | 解码请求、执行 handler、变更状态、生成 delta、编码响应、追加日志、定时器 |
| 压缩池 | 1-2 | 大响应 gzip（缓存未命中时），不阻塞分片 |
| 快照线程 | 1 | 周期性把分片状态写成快照（与分片协作，避免停顿） |
| 管理/指标 | 1 | /metrics、pprof、admin、健康检查（独立监听） |

分片内是同步代码：没有 async/await、没有锁、没有跨线程回调。所有等待都是队列边界。

### 3.5 跨玩家操作

多数是读多写少：好友列表、访问他人基建、排行榜、联机匹配。

- **读**：副本索引。账号/社交的只读索引（uid→昵称、好友关系、等级等）由变更消息增量维护，每个分片持有一份只读副本（最终一致，秒级）。
- **写**（增删好友、访问对方基建）：向对方分片发送命令消息，带 request id 与超时；对方分片在自己的串行上下文执行并回执；命令消息本身也进对方日志，保证可重放。
- **强一致的双写**（交易、赠送）：使用"发起方日志先记意图 + 对方分片幂等执行 + 回执"的两阶段记录；不引入分布式事务，只保证最终一次生效。
- **多人玩法**：实时会话服独立进程（§9.6），主服只签发票据与收结算，不做实时广播。

**v1 实现（第四十二切片）**：好友/申请/备注/星标这层跨账号关系目前由 reactor 侧 `SocialStore`
统一持有（单进程互斥 + 独立 redb，见 §8.9），没有走分片消息；只有「好友申请红点」这类玩家状态字段
通过 `SetPushFlag` 落到目标玩家所在分片（WAL OP_SET_PUSH_FLAG=44）。分片消息 + 副本索引留到多分片
社交（跨分片好友上限、在线状态、访客）时再上。

### 3.6 负载不均

大 R 玩家（活跃、重请求多）可能压垮单个分片。措施：① 分片内按玩家做请求限流与重请求预算；② 玩家可被迁移到其他分片（状态 = 快照块，迁移是拷贝 + 双写切换，低频）；③ 极端情况把单个玩家的重请求（战斗验证）丢到独立 worker 池。默认不实现自动迁移（v1），先做限流与预算，实测有热点再迁移。

### 3.7 故障隔离

- 单玩家 handler panic：分片内 catch_unwind，返回协议错误，状态回滚（§8.6），分片继续服务。
- 单分片挂死：其它分片不受影响；watchdog 检测到分片超时 → 记录、停止该分片接入、尝试重放恢复（v2）。
- 压缩/快照/会话服线程崩溃：不影响主链路；重启对应角色。

---

## 4. 请求生命周期

1. reactor 读连接、解析请求行/头；从 secret 头查 uid（只读鉴权表；未命中走登录路径）。
2. 构造 RequestEnvelope { uid, service_code, body, headers, conn_id, request_id }，按 uid 哈希投递到目标分片的 SPSC 队列。
3. 分片循环取请求：按 service_code 查生成的 handler 表；用生成的解码器解析 body（多为 <2KB）；生成式校验。
4. 从分片玩家表取玩家（不在则从快照懒加载）；进入命令上下文（时钟、RNG、数据版本、outbox）。
5. 执行 handler：状态变更 + dirty path 标记；返回业务数据与错误码。
6. 生成响应：编码业务数据 + delta（dirty path 集 → modified/deleted）；大响应走分区片段缓存；标记脏分区。
7. 追加日志记录（§8）；按持久性等级决定是否等待 group commit。
8. 响应字节（Bytes）所有权交给 reactor；reactor 写 socket（keep-alive）。
9. 提交后副作用：outbox（推送、指标、跨分片消息）异步派发。
10. 定时器/时间推进：分片在自己的循环里按需产生 TimeAdvance 命令，与外部请求排队执行（顺序确定）。

### 4.1 背压与超时

- 每分片队列有界（如 4096）；满则 reactor 对该连接返回 503 / 断开。
- 单请求有预算（如 20ms）；超预算记录并降级（重请求可异步化）。
- 连接输出缓冲有界；慢客户端超过水位断开（不占内存）。
- 全局/每 IP/每 uid 令牌桶在 reactor 层；登录单独档位。

---

## 5. 状态表示与 JSON 投影

### 5.1 类型化状态，而非通用 JSON 树

> 状态树清单、字段表、内存预算与 dirty 粒度候选见 [docs/data/02-player-state.md](../../data/02-player-state.md)，真实存档形状见 [docs/data/02b-save-shape.md](../../data/02b-save-shape.md)。

- 每个玩家的状态是生成出来的 Rust 结构树：字段名与 JSON 键一致、类型按契约生成；枚举用 Rust enum；ID 用整型（char/stage/item 的字符串 ID 在加载时映射为 u32，内部只用整型）。
- 为什么不用 serde_json::Value 或通用补丁库：那会把每次请求变成"遍历整棵对象树 + 动态分配"，正是旧实现 4.85ms stringify 的来源；类型化状态可以用生成代码把编码写成连续写字节。

### 5.2 分区、路径 ID、dirty 位

- 状态按客户端 user 的顶层键分成若干分区（数量由契约决定，不沿用旧存档的 54 个）。每个可写字段在生成期获得一个 PathId（u32）。
- 每个玩家有一个 **dirty 位集**（bitset，按 PathId 索引）；所有写入经 StateMut 包装，写入即置位。
- delta 生成不需要通用 diff：遍历 dirty 位（通常个位数），按 PathId → 路径 + 编码器写成修改树。

> **实现现状（M1）**：本轮先落地了 5.1-5.3 的"惰性"版本，而不是完整生成式结构体——
> 每个分区保留原始紧凑 JSON 字节（种子/快照恢复时与源缓冲共享，零拷贝），第一次被修改或深读时才解析成有序键表 + 整型/原始字节叶子；
> 编码与 delta 都直接写字节。dirty 粒度从 PathId bitset 退化为"分区 + 字符串路径"，热写路径（useItem/AP/货币）已全部走整型槽。
> 取舍：先用小改动拿到主要收益（加载快 5.4×、delta 亚微秒、未碰过的分区零成本），
> 生成式 52 分区结构体与 PathId bitset 留到需要压 600KB/活跃玩家预算时再做；字节保真由真实存档逐字节测试兜底。
>
> **服务端自用状态：`dnExt` 隐藏分区**。规则层为跨请求上下文（战斗凭证、战斗回放、抽卡保底、预设队列锁、会客室信用日等）
> 需要写状态，但这些键不属于客户端 user 契约。它们统一放在顶层分区 `dnExt` 下（`dtnext-rules/src/ext.rs` 的
> `ext_get/ext_set/ext_remove` 封装）；state 层对该分区只置持久化脏位、不置 delta 脏位，`user_bytes()` 与 delta 投影
> 都跳过它 → 随 redb/WAL 持久化、永不下发客户端。旧存档里的同类键由 `ext::migrate` 在物化时搬到 `dnExt` 并删除（§8.10）。

### 5.3 响应编码与片段缓存

- 每个分区有一个 Option<Bytes> 片段缓存（最近一次编码结果）+ 版本号。分区被修改时版本 +1，下次 syncData 重新编码该分区。
- syncData 的 user 全量 = 按固定顺序拼接各分区片段（+ 头尾）；命中时是 memcpy 级成本，未命中只重编码脏分区。
- 独立的小端点响应也缓存：键 = (service_code, 用到的状态版本, 参数摘要)；命中直接发字节。
- gzip 缓存：键 = (响应身份, 版本)；未命中交压缩池；小响应在分片内直接压（<16KB 成本低于调度）。

### 5.4 JSON 编码器生成

- 生成 encode_user、encode_partition_x、encode_delta；编码到预分配缓冲区，避免中间 String。
- 与 JS 语义对齐：不转义 <>&；整数用整型；浮点仅在确有浮点的字段使用并逐字节对拍；null/缺省语义按契约生成。
- 每个生成的编码器都配一个 golden test（同一状态对象 → 期望字节）。

### 5.5 未知字段与版本兼容

- 每个分区保留 extra: Bytes（原始 JSON 子串）；官方新字段透传不丢。
- 未知字段不会被修改（不参与 dirty 位）；需要修改时只能等契约更新。
- 契约版本与客户端版本绑定；一个服务端进程只服务一个契约版本（多版本 = 多进程/多数据包，v2）。

### 5.6 内存预算

- 目标活跃玩家 ≤600KB：字符串 ID 全部整型化、地图用稠密数组按 ID 索引、避免 String 作为 HashMap 键。
- 每个分片的玩家表是稠密数组 + LRU 槽位；不活跃玩家可以序列化到快照并从内存移除（阈值可配）。
- 分片内存预算显式配置（如 1GB/分片），超限按 LRU 卸载，不依赖分配器运气。

---

## 6. 协议契约生成

### 6.1 输入

> 端点/类/字段清单与生成器输入规格见 [docs/data/03-protocol.md](../../data/03-protocol.md)。

- 客户端反编译类（请求/响应字段、JSON 名称、类型、枚举）；
- ServiceCode 表（348 个常量，前导斜杠不统一，需要归一化）；
- 抓包会话（真实请求体/响应体，作为 round-trip 语料）；
- FBS schema（表数据专用，不参与 HTTP 协议）。

### 6.2 产物（crates/contract，全部生成）

- 请求/响应结构体 + 解码/编码器；
- 校验器（类型、范围、枚举；失败返回协议错误码，不返回 HTML 500）；
- 端点注册表：service_code → handler id + 请求类型 + 响应类型；
- 错误码枚举（对照客户端 ResponseStatus/ResponseError）；
- 响应 schema 快照（字段名/类型/必选性），用于回归。


> 实现现状（B 第一步，2026-11-04）：6.1 的"客户端反编译类"尚未接入，当前输入仍是手写清单
> `contracts/endpoints.json`；但已从"只有端点骨架"推进到**请求体解析生成**：
>
> - 清单里每个端点可带 `body` 段：`mode` = `lenient`（任何 body 都不报错，login）、`nullable-object`
>   （空体/null 用默认值，非法 JSON 报错，settleManufacture）、`optional-object`（空体= 官方"自动换班"，
>   batchChangeWorkChar）、`strict-object`（必须有对象体，assignChar/useItem）；
> - `fields` 描述 Rust 字段名、JSON 线名与兼容别名（如 `roomSlotId|slotId`、`charInstIdList|charInstIds|list`）、
>   类型（string / string-or-number / i64 / i64-list / string-list）与是否必填；
> - `tools/contract-gen` 生成 `dtnext_contract::request::<Xxx>Request { .. }` 与 `parse(&[u8])`，
>   字段提取/别名/数字字符串/缺省/类型校验统一落在手写的 `dtnext-contract/src/body.rs` runtime；
> - `dtnext-net` 不再有手写 `parse_*`（旧的 5 个已删除），400 行为由生成代码 + body mode 决定；
> - 每个实现端点还带 `handler`（kebab-case，生成期校验唯一）与 `auth`；生成器输出 `Handler` 枚举、
>   `Endpoint { handler, auth }` 与 `find_endpoint(method, path)`。`dtnext-net::handle()` 不再出现 path 字符串：
>   查契约表 → 按 `auth` 鉴权（login/server_time 的 `auth=false` 跳过）→ match 生成的 `Handler` 分发；
>   未实现的 planned 端点仍返回 404（与旧行为一致）。新增端点只改清单 + 一个 handler 分支。
>
> **B 第三步（2026-11-04）：客户端服务码面与覆盖率**。6.1 里"ServiceCode 表（348 常量，归一化）"已落地为
`contracts/service-codes.json`（348 行 / 347 唯一路径 / 44 域 / 1 对同路径别名 `/building/visitBuilding`；
`raw_path` 保留无前导斜杠与尾随空格等原始字面量，`path` 是归一化结果；`match` 记录路径与客户端常量的对应
方式：exact 193 / segment 134 / loose 15 / missing 6）。生成器据此做两件事：

- **路径面锚定（fail-closed）**：端点表里声明为 client 的路径必须出现在服务码面里，否则 `contract-gen` 报错
  （防止凭空发明路径）；server_time 这类不属客户端服务码的端点显式标 `"surface": "generic"`。
- **生成 `dtnext_contract::surface`**：`ServiceCode { code, path, kind, refs, implemented }` 静态表 + `find(path)`
  + `domain(path)`；`implemented` 由端点表回填，`scripts/contract.ps1 -Report` 打印 44 域的 codes/done/pct。
  当前覆盖率：account 4/4、building 4/64、user 1/23，其余 0（共 9 个服务码被 11 个端点覆盖）。

> 这解决了 6.1 的"ServiceCode 表"输入缺口。
>
> **B 第四步（2026-11-04）：客户端类型映射抽取 + 类型名 fail-closed**. 6.1 的"客户端反编译类"缺口有了第一版
> 机器可读输入：`tools/type-map-gen` 扫反编译树（23,170 个 .cs / 24,518 个类）产出 `contracts/type-map.json`。
> Cpp2Il 产物把方法体抹成 `return default`，调用点没有字面量，所以证据只有两种：
> ① 路径/类名约定（分词后重排匹配：`exact` > `domain-stripped` > `suffix` > `prefix-*` 三档前缀容错）；
> ② 极稀疏的 `BindToResponse<T>("path", …)` 字面量（13 条去重后）——作为 ground truth 校验：**13/13 命中**。
> 覆盖：348 条路径中 173 条同时拿到请求+响应类、6 条只有请求、3 条只有响应、166 条未匹配。
> 每条映射还带响应基类（据此推 envelope：`PlayerDeltaResponse`→delta、`PlayerInitResponse`→init、无基类→plain）
> 与类字段清单（含继承链，供下一步生成请求/响应类型用）。
>
> `contract-gen` 现在做类型名 fail-closed 校验：声明为 client 类型的端点，request/response 类名与 envelope 必须与
> 类型映射一致；服务端自有类型必须显式 `"type_source": "internal"`（server_time 两条、syncPushMessage 没有客户端类）。
> 这轮直接修正了 5 个凭空发明的类型名（`AssignCharRequest`→`BuildingAssignCharRequest`、
> `SettleManufactureRequest`→`BuildingSettleManufactRequest`、`BatchChangeWorkCharRequest`→
> `BuildingBatchChangeWorkCharRequest`、`SyncStatusRequest`→`PlayerSyncStatusRequest`、syncData 响应→`SyncDataResponse`），
> 并生成 `dtnext_contract::types`（348 行静态表 + `find(path)`）与 `Endpoint.client_surface/client_types` 标记。
>
> **B 第五步（2026-11-04）：请求体字段级 fail-closed**. 名字对齐之后把字段也对齐：`contracts/type-map.json` 的每条映射
> 带客户端类字段清单（含继承链，例如 `BuildingAssignCharRequest { roomSlotId: string, charInstIdList: List<int> }`、
> `BuildingSettleManufactRequest { roomSlotIdList: List<string>, supplement: int }`、`UseItemRequest { instId: int, itemId: string, cnt: int }`）。
> `contract-gen` 逐字段校验：body 里声明为 client 的字段必须在客户端请求类里存在同名 wire 名，且类型能对上
> （`string`→string/string-or-number、`int`→i64/string-or-number、`List<int>`→i64-list、`List<string>`→string-list，
> 其余复杂类型不校验）；客户端类没有的字段必须显式 `"source": "compat"`。
>
> 负例实测（两例都以退出码 1 失败，消息点名客户端类与字段清单）：把 assignChar 的 `roomSlotId` 写成 `roomSlotIDX`；
> 把 settleManufacture 的 `roomSlotIdList` 类型写成 `i64`。
> `BuildingBatchChangeWorkCharRequest` 在客户端没有字段（官方换班空体），清单里的 `roomSlotId`/`charInstIdList`
> 因此标 `compat`——差异被数据记录，不再埋在代码注释里。
> 生成的 `dtnext_contract::types` 增加 `FieldSpec { name, ty }` 与每条的 `request_fields`/`response_fields`，
> 为下一步生成响应类型/编码器准备好字段契约。
>
> **B 第七步（2026-11-04）：统一错误响应与成功状态码生成**. `dtnext-net` 里最后两块手写常量也搬进契约：
>
> - `contracts/errors.json` 收 3 条 JSON 错误（`{ code, status, body, note }`，body 与旧实现**逐字节一致**）→
>   生成 `dtnext_contract::errors`：`ErrorDef { code, status, body }` + `BAD_REQUEST`/`MISSING_SECRET`/
>   `SHARD_UNAVAILABLE` + `ALL`/`find(code)`/`body_bytes(def)`；`dtnext-net` 的 `bad_request()`/`unauthorized()`/
>   `service_unavailable()` 改为 `error_response(errors::XXX)`。生成期校验：code 为 UPPER_SNAKE 且唯一、
>   status ∈ 4xx/5xx、body 必须是 JSON 对象。
> - 端点表的 `status`（200 默认 / 202）进入生成物 `Endpoint { status }`；成功响应统一走
>   `shard_reply(result, endpoint.status)`（202 → ACCEPTED，其余 OK），旧的 `shard_response`/`shard_accepted`
>   双分支合并。声明 202 的三个端点：batchChangeWorkChar / completeUpgradeRoom / useOnePresetQueue（与抓包一致）。
> - 404 仍是 Express 默认 HTML（body 里动态插入 method/path），不适合静态表，继续手写。
> - 契约测试锁住三条错误 body 的字节、202 集合与"实现端点的 status 只能是 200/202"。
>
> **B 第八步（2026-11-04）：响应字段抽取修正 + 响应形状一致性**. 把类型映射从"类名对得上"推进到"字段可执行校验"：
>
> - 修 `type-map-gen` 字段抽取：Cpp2Il 反编译字段常带初始化器（`public long ts = -1L;`），原实现按
>   `public <ty> <name>;` 拆分会整条丢弃。修后 9 条映射补回 9 个字段（`/building/sync` 声明 `playerDataDelta`+`ts`；
>   8 条 `battleStart` 的 `battleId`），type-map stats 177 同时命中 / 162 未匹配。
> - `contract-gen` 新增 fail-closed：已实现的 delta 端点，其客户端响应类必须声明 `playerDataDelta`。
> - 新测试 `crates/dtnext-net/tests/response_shape.rs`：19 个已实现 POST 端点各发一组合法请求，断言 status 等于
>   端点声明值、无 gzip、**顶层 JSON 键全部落在客户端响应类声明的字段集合**、delta 端点必带 `playerDataDelta`；
>   有意的多余键（syncData 空 `playerDataDelta`、syncStatus `result:{}`）用 `EXTRA_KEYS` 登记证据。
>   两条 GET server_time 断言 `data.serverTime` 是冻结值。
> - 契约测试 `response_field_extraction_includes_initializers`、`implemented_delta_endpoints_declare_player_data_delta`。
>
> **B 第九步（2026-11-04）：请求体值域校验生成**. 值域约束从 handler/规则层搬进 manifest：
>
> - `contracts/endpoints.json` 的 `body.fields[].check` 支持 `min`/`max`（整数）与 `non_empty`/`len_max`（字符串）；
>   `contract-gen` 生成到 parse 里：`crate::body::require_i64_in("cnt", body.i64(...)?, Some(1), None)?` 之类。
> - 运行时 `dtnext_contract::body` 新增 `require_i64_in`/`require_i64_in_opt`/`require_string`/`require_string_opt`，
>   `BodyError` 新增 `OutOfRange`/`BadLength`；违反约束与类型错误同层 → 400 `BAD_REQUEST`（body 逐字节一致），
>   字符串长度按 `chars().count()`。
> - 生成期 fail-closed：类型与约束组合不相容（str-or-number/列表带 check、str 带 min/max、int 带字符串约束）、
>   `min > max`、`len_max = 0` 都让生成失败。
> - 只对「参考实现会报错」的字段加约束：`/user/useItem.cnt >= 1`、`/building/changeBGM.musicId` 非空且 ≤128；
>   参考实现 clamp/忽略的字段（settle supplement、changeManufactureSolution solutionCount、upgradeRoom targetLevel
>   的负数）**故意不加**，保住既有钳制语义——契约测试同时断言「拒绝」与「放行」两侧。
> - 测试：contract `value_checks_run_inside_generated_parsers`、`crates/dtnext-net/tests/body_checks_http.rs`
>   （400 body 字节、鉴权优先、128 字符通过长度检查后落到业务错误）。
>
> **B 第十步（2026-11-05）：响应体编码器生成**. 响应信封从 shard 手写搬到契约：
>
> - `contracts/endpoints.json` 的 `response_layout.fields` 声明顶层字段顺序与种类：`i64`、`bool`、`json`（调用方
>   给已序列化片段）、`delta`（brace-less 增量，运行时装花括号）。`contract-gen` 生成
>   `dtnext_contract::response::<handler>_body(...) -> Vec<u8>`（当前 19 个端点）。
> - 运行时 `dtnext_contract::encode::body(&[(&str, Part)])` 统一拼 `{"k":v,...}`，`EMPTY_DELTA` 给空增量；
>   生成期 fail-closed：只有已实现端点可声明 layout、字段名去重、必须且只能有一个 delta 字段、
>   声明为 client 的字段必须在客户端响应类里存在且种类相容（i64↔数值、bool↔bool、delta↔PlayerDataDelta）。
> - `syncStatus` 的 `result:{}` 是客户端类没有的兼容字段（抓包实测），标 `source: compat`；
>   `syncData`（需要 `user` 整段拼接）、login、server_time 仍手写，是仅剩的三个信封例外。
> - `dtnext-shard` 的 19 个响应构造改调生成函数（`take_delta_part()` 提供 brace-less 增量），
>   字节与旧实现逐字节一致（契约测试 `generated_response_bodies_match_the_legacy_wire_bytes` + 冒烟复核）。
>
> **B 第十一步（2026-11-05）：业务 result 码与动态错误模板**. 契约最后两类手写响应搬进清单：
>
> - `contracts/results.json`（`{ version, results: [{ code, result, body, note }] }`）描述业务 result 码：
>   **HTTP 200 + 固定 `{"result":N}`** 响应体，生成 `dtnext_contract::results::{ResultDef, ALL, find, body_bytes}`；
>   首个条目 `LOGIN_INVALID_TOKEN`（result 3）已在 login 失败分支生效。业务 result 与传输层错误形状不同
>   （200 而非 4xx/5xx，无 msg），所以单独成表而不是塞进 errors.json。
> - `contracts/errors.json` 增加**动态文案模板**：body 内允许一个 `{msg}` 占位符，生成 `body_with_msg(def, msg)`
>   （`encode::fill_template` 用 `serde_json` 转义后替换）。新增 `INTERNAL_SERVER_ERROR`（500）、`SHARD_ERROR`（503）、
>   `RULE_BAD_REQUEST`（400）与 `RULE_INTERNAL_ERROR`（500）；`wire_code` 字段把生成标识与线上 code 分开
>   （规则层生成名 `RULE_*`，线上仍是 `BAD_REQUEST`/`INTERNAL_ERROR`）。
> - `dtnext-shard::ShardError::{unavailable,internal}` 与 `From<RuleError>` 改走模板；`dtnext-rules` 的手写
>   `RuleError::to_body` 删除——规则层只产生文案，信封与状态码归契约。
> - 校验与测试：模板恰好一个 `{msg}`、填入样例后是含 msg 的 JSON 对象、body code == wire_code；results body
>   的 result 与声明值一致；契约测试 `dynamic_error_templates_match_the_legacy_bodies`、
>   `business_results_match_the_legacy_bodies` 锁住字节。
>
> 仍未做：枚举/跨字段校验（当前只有单字段范围/长度）；162 条未匹配路径需要抓包或更强证据（`BindToResponse`
> 之外的调用点被 Cpp2Il 抹掉）；规则层仍自行决定用哪个错误码（只是不再拼 body）。
### 6.3 生成质量验收

1. 抓包中每个请求 body 都能被生成解码器解析（字段覆盖率报告）。
2. 抓包中每个响应都能被生成编码器"重编码后语义等价"（键集合/类型/值一致；只允许空白与键序差异）。
3. 每个端点的 handler 注册覆盖率报告（未实现端点必须显式返回"未实现"，不能返回空成功）。

### 6.4 手写部分只剩规则

规则 handler 的签名（生成注册、手写实现）：

    fn handle(ctx: &mut CommandCtx, req: &C2S_Xxx) -> Result<CtxResult<S2C_Xxx>, GameError>;

CommandCtx 提供：玩家状态访问（带 dirty 标记）、时钟、RNG、数据包视图、outbox、请求 id。规则代码里不出现 JSON、不出现网络、不出现存储。

### 6.5 为什么不是手写 988 个端点

客户端的端点面是"契约"而不是"业务"：字段名、类型、错误码由客户端固定。生成它们、把精力放在规则上（真正有差异的部分），是从零设计能控制住 24 万行遗产级复杂度的唯一办法。

---

## 7. 数据：官方 FlatBuffers 直接零拷贝

### 7.1 构建期：data-package 工具

> 字段级清单、manifest/index 格式与失败模式见 [docs/data/04-assets.md](../../data/04-assets.md)；表清单见 [docs/data/01-tables.md](../../data/01-tables.md)。

输入 = 官方热更 bundle（.dat = ZIP，内含 AB；AB 内的 TextAsset = 0x80 头 + FlatBuffer）。

步骤：

1. 解包、提取每张表的 FlatBuffer 字节；
2. AES-CBC JSON 表 / BSON 表单独处理（解密/转换，转成统一的 FlatBuffer 或保留原始字节 + 访问器）；
3. 为每张表生成**索引 sidecar**：按主键排序的 (id / string offset) → record offset 数组（构建期完成，运行期二分）；
4. 输出内容包：pkg/<content-hash>/tables/*.fbo + index.bin + manifest.json（版本、来源、hash、表清单）。

### 7.2 运行期

- mmap 内容包；生成的访问器用 flatbuffers 零拷贝读取（生命周期绑定 mmap）；
- 跨表引用（char→skill→buff）通过 sidecar 索引在构建期展开成偏移数组，运行期 O(1)/O(log n)；
- 进程内不分片复制：所有分片共享同一份只读页；
- 启动 = 校验 manifest + mmap + 读索引头，**没有 JSON 解析、没有对象物化**。

### 7.3 版本与热切换

- 内容包按 content_hash 寻址、不可变；current 指针原子切换；
- 进行中的玩家操作固定使用进入时的数据版本（结构上持有 Arc<DataPackage>）；
- 长流程（战斗、肉鸽）在创建时记录 content_hash，恢复时若包不在本地则拒绝续局（显式），不静默换表。

### 7.4 风险

- schema 与客户端版本不匹配 → 只服务"契约 + 数据包"都匹配的客户端版本（启动时校验 manifest 的 clientVersion/majorVersion）。
- 官方表结构变化 → data-package 工具失败要 fail-fast，不产出半个包。

---

## 8. 持久化：日志即事实

### 8.1 数据结构

状态是缓存，事实是日志。每个分片一个目录 `log/shard-N/`，里面是一条当前 WAL（`wal-<first_seq>.log`，只含 seq >= 文件名的记录）：

    record = "DTL2"(4B) | seq:u64 | ts:i64 | uid_len:u16 | uid | op:u16 | payload_len:u32 | crc32:u32 | payload

- op 是生成的操作 ID（对应 handler）；payload 是命令的规范化参数（不是原始请求：不含 secret、不含无意义字段）。
- 日志是追加写、顺序 IO；每条记录写完只 flush 不 fsync（kill -9 依赖页缓存，见 §8.3 的落库顺序），快照完成后整条 WAL 退役。
- 定时推进写成 TimeAdvance 记录（{from_ms, to_ms}），重放时由分片重新派发定时事件，保证与在线执行同一顺序。

### 8.2 持久性等级

| 等级 | 命令类型 | 响应时机 |
| --- | --- | --- |
| DURABLE | 经济、抽卡、结算、领奖、存档修改 | 等 group commit（≤5ms 批量 fsync）后响应 |
| BUFFERED | 偏好、UI 状态、推送已读 | 进入日志缓冲即响应；崩溃最多丢最后几 ms |
| NONE | 纯读、心跳 | 不写日志 |

group commit 由分片内的日志写入器完成：多个命令合并一次 fsync，延迟主要取决于 fsync 周期，不随并发恶化。

### 8.3 快照：redb 状态库

快照不再是"每玩家一大块 blob 写进 snap 文件"，而是 redb 嵌入式 KV（M3 已落地）：

- 每分片一个 `state.redb`，4 张表：`parts`（key = `uid + 0x1f + 顶层分区名`，value = 该分区的紧凑 JSON 字节）、
  `player_meta`（uid → 8B LE base_seq）、`shard_meta`（`snapshot_seq`）、`aux`（分片级非玩家数据：邮件库 `mail:*`、支付订单 `pay:*`，写入走 `aux_set_durable`）。
- 只写被改过的分区（dungeon 263KB；普通写只碰 status 53KB），而不是整玩家 1.32MB；玩家第一次从种子构造时还没有基线，
  首写落全量分区镜像，之后退化为增量（实测首写 52 分区 / 1,319,161B / 13ms，之后 1 分区 / 53,577B / 6-13ms）。
- 玩家按分区懒加载：启动不读状态，玩家第一次被访问时 `load_player` 前缀扫 `parts` 行，未命中回退种子。
- 落库顺序（kill -9 安全的关键）：事务用 `Durability::None`（原子、不 fsync，与 WAL 同语义）→ 快照收尾一次
  `flush_durable`（Immediate 提交并写 `snapshot_seq`）真正落盘 → 之后才删除旧 WAL。顺序颠倒会同时丢掉未 fsync 的提交与被删的 WAL。
- 快照边界以库里的 `snapshot_seq` 为准：启动时 `base = max(WAL 恢复出的旧快照序号, state.redb.snapshot_seq)`，
  只把 `seq >= base` 的记录放进 pending，并按 base 起新 WAL（否则新记录序号会小于 base_seq 被当成"已覆盖"丢弃）。
- 触发：收到请求后检查间隔，同时分片循环用 `recv_timeout(snapshot_interval_ms/2)` 轮询，空闲分片也按周期落库。
- 磁盘：redb 大值写有 ~2x 写放大（实测 1.32MB 状态连写后 4.2MB），重新打开与优雅关停时 `compact()` 回收（回到 2.1MB）。
- 旧格式迁移：启动时若发现 `snapshot.bin` / `cold.log`，逐玩家拆成顶层分区行导入 `state.redb` 并 `flush_durable` 后才删除旧文件。
- 服务端自用状态放隐藏分区 `dnExt`（战斗凭证/回放/保底计数等），随 redb 落库但不参与 `user_bytes` 与 delta（§8.10）。
- 另有全局配置库 `data/config.redb`（reactor 独占打开，`config` 表）：内容包之外的静态配置（shop/crisis/crisisV2/depot/gacha/mail seed）首次启动从 `data/` 一次性导入（已存在的行不覆盖），之后以库为唯一来源，分片只接收解析后的内存表。配置没有 WAL 副本，写入用 `Durability::Immediate`；导入是「缺 key 才写」，因此运行期改外置文件不会生效，需先删 `data/config.redb`（或删对应 key）再重启；社交单独一个控制面库（§8.9）。

### 8.4 恢复与状态 hash

- 启动：读快照索引 → 重放日志尾部到最新 seq → 对每 N 条命令计算滚动状态 hash，与日志中的 hash 记录比对；
- 不一致 = 数据损坏或规则版本不匹配：拒绝服务该分片并告警，不静默覆盖（fail-closed）；
- 提供 replay 工具：离线重放日志，做回归/调试/反作弊。

### 8.5 磁盘预算

- 活跃 1,000 玩家 × 1 req/s × ~150B/记录 ≈ 150KB/s/分片；一天 ~13GB——需要日志压缩与保留策略（滚动窗口 + 快照）。
- 实际命令量更低（不是每个请求都写日志）；按分片配置 log_retention。

### 8.6 命令事务与失败语义

- handler 在分片内执行；失败时回滚到该命令开始前的状态（命令级 undo 记录），不向日志写记录。
- 一旦日志写入并 fsync，命令视为已提交；响应丢失（连接断开）由客户端重试 + request id 幂等（分片保留最近 N 个 request id 的回执）处理。
- 外部副作用（发邮件、推送、跨分片消息）走 outbox，提交后异步派发，失败重试，不阻塞响应。

### 8.7 为什么是 redb 而不是 SQLite/关系库

- 玩家状态仍是"大文档 + 顺序访问"，关系库的价值（查询、联表、事务隔离）在热路径用不上，所以不用 SQL 库，只用一个嵌入式 KV 放快照。
- 选型基准（Windows 本机、每事务 1 行、redb `Durability::None` / sqlite WAL+`synchronous=OFF`）：
  redb 2KB 写 17.8µs、64KB 512µs、1.3MB 4.7ms、读 1.3MB 0.75ms；sqlite 55.8µs / 479µs / 12.4ms、读 1.3MB 10ms。
  redb 纯 Rust、单文件、无 C 工具链、读快，所以选它；代价是大值写有 ~2x 空间放大 → 按顶层分区分行，只写改过的分区。
- 日志仍是唯一事实源；状态库只是"最后一个快照"的可恢复载体，删库最多回到种子 + WAL 重放，不会成为第二事实源。
- 管理面（账号、好友、邮件索引）如果将来需要事务查询，再单独引控制面库，与玩家状态库解耦。

### 8.8 存档导入/导出

- import：读旧实现的 gzip JSON 存档（或官方存档）→ 转成新状态 → 生成初始日志记录（Import op）→ 建快照；
- export：从快照/日志导出旧格式 JSON，用于回滚或迁移到其他实现；
- 导入是单向工具，不是运行时依赖。

### 8.9 跨玩家数据：社交关系

好友/申请/备注/星标是跨账号数据，不能塞进单玩家 WAL（一次操作要同时改两个账号，且要能按账号查询）。
v1 由 reactor 侧 `SocialStore`（`crates/dtnext-net/src/social.rs`）持有独立控制面库 `data/social.redb`（配置项 `social_path`）：
redb `aux` 行 `social:state` 存整份状态 `players[uid] = {friends[{uid,alias,create_ts,star}], requests[{from,ts}], request_log[{to,ts}]}`，
纯状态机在 `crates/dtnext-social`。每次更新先在候选副本执行，`aux_set_durable` 成功后再发布到内存（Immediate fsync；社交状态没有 WAL 副本）；提交失败向调用方返回错误，保留旧内存状态。
单进程单写者、社交写频率低；旧 `data/social.json` 只在首次启动导入一次（缺失即跳过，损坏则拒绝启动而不是静默清空），`social_path` 现在必须是 redb 路径（旧部署若显式指向 `.json` 需改回缺省或指向新库）。redb 损坏 fail-fast 拒绝启动。
好友关系本身不写分片 WAL；「红点」等玩家状态由所属分片维护。跨玩家礼物／访问／助战事实采用源 outbox、目标 receipt 与确认消息，不跨分片直接修改玩家内存。

2026-11-16 社交复核：资料查询从分片驻留、pending WAL 和状态库合并真实 UID，已有冷账号走恢复路径，未知账号不再回退种子资料。玩家侧助战／勋章板／领奖新写入使用 op262／263／264，旧 op46／47／48 保留 legacy 解释。社交库与红点 WAL 仍不是跨库事务；验证及未完成边界见 [社交报告](../../audit/social-2026-11-16.md)。

2026-11-17 缺口实施：op267 以 version=1 分区 patch 同时提交本账号变更与 outbox／receipt；目标持久化成功后源才 ack，源同步时限量重试。日结、昨日摘要和事件去重在隐藏 `dnExt.socialCredit`；关系库是红点修复依据。Quest／CampaignV2 的提供者随原 START WAL、信用与 outbox 的精确子路径 patch 随原 FINISH WAL，checked 追加成功后才发布 fork。WAL 追加失败封锁该 writer 并令 store_ok=false；本轮没有重构所有历史日志调用。规则口径、迟到补奖与验证边界见 [缺口报告](../../audit/social-gaps-2026-11-17.md)。

### 8.10 服务端扩展分区 dnExt（不下发客户端）

规则层需要跨请求保留、但客户端契约里没有的键，统一放顶层分区 `dnExt`，不再塞进客户端 user 对象：

| 组 | 新键 | 旧位置 |
| --- | --- | --- |
| battle | `pendingBattle` / `lastBattle` / `replays.<stageId>` | `dungeon.pendingBattle` / `dungeon.lastBattle` / `dungeon.battleReplays` |
| crisis | `v1Pending` / `v2Pending` | `crisis.pendingBattle` / `crisisV2.pendingBattle` |
| tower | `pending` | `tower.current.pendingBattle` |
| recalRune | `pending` | `recalRune.pendingBattle` |
| trainingGround | `pending` | `trainingGround.pendingBattle` |
| vecBreak | `<season>.pendingDefend` / `pendingOffense` | `activity.VEC_BREAK_V2.<season>.pendingDefend` / `pendingOffense` |
| openServer | `refreshDay` | `openServer.openServerRefreshDay` |
| gacha | `normal.<pool>.nonHit` / `limit.<pool>.freeDay` | `gacha.normal.<pool>.nonHit` / `gacha.limit.<pool>.freeDay` |
| building | `presetQueues` / `maxLevelReached` | `building.presetQueues` / `building.maxLevelReached` |
| building | `favor.<charInstId>`（信赖结算基准时间） | `building.chars[].lastFavorAddTime` |
| building | `hireRefresh.<slotId>`（旧存档刷新次数兼容值） | `building.rooms.HIRE[].refreshStock` |
| building | `trainingMaxPoint.<slotId>`（训练时长上限） | `building.rooms.TRAINING[].trainee.maxPoint` |
| clue | `receiveCount.<slotId>`（会客室当日接收计次） | `building.rooms.MEETING[].clueReceiveCount` |
| meetingBoard | `visitCreditDay` / `visitCreditCount` / `visitCreditIds` | `status.visitCreditDay` / `…Count` / `…Ids` |

- 可见性：`mark_dirty` / `mark_partition_whole` 对 `dnExt` 只置持久化脏位；`user_bytes()` 与
  `take_delta_json_with_forced()` 跳过该分区。它不占响应字节、不出现在 syncData/delta 里，但随快照与 WAL 重放持久化。
- 迁移：`dtnext-rules/src/ext.rs::migrate` 在 `ShardStore::materialize` 里调用一次，按上表把旧键搬到 `dnExt` 再
  `remove_value`；旧存档（含已上线服务器的存档）启动即自动清理，幂等（搬迁条数为 0 时不写日志、不产生 delta）。
- WAL 重放：相关规则函数全部改为读写 `dnExt`，重放路径与在线路径共用同一份规则代码；WAL payload 不含 `dnExt`（它是状态不是请求参数）。
- 嵌套字段（`building.chars[].lastFavorAddTime`、`rooms.HIRE[].refreshStock`、`rooms.TRAINING[].trainee.maxPoint`、
  `rooms.MEETING[].clueReceiveCount`）也在同一套迁移里搬进 `dnExt`：它们的读改写走 `ext_get/ext_set`，accrue 热路径
  （信赖基准、训练进度上限）改为读写 `dnExt.building.favor|trainingMaxPoint.<id>`；实测 building/sync p50 1.99ms，
  与迁移前同量级，且这些写不再弄脏 building 分区。
- 取舍：不做"服务端字段名单 + 序列化时过滤"的通用机制（要遍历整棵树、容易漏键），用独立分区换来 O(1) 过滤与清晰键空间。

---

## 9. 规则层

### 9.1 命令与事件

- 每个端点 = 一个**命令**；handler 是纯函数式签名（§6.4），只依赖 CommandCtx。
- handler 可以产生**领域事件**（发邮件、任务进度、活动里程碑）；事件在提交后按顺序派发（outbox），并可在重放中重建。
- 定时事件（体力恢复、基建产出、每日刷新）由分片定时器生成 TimeAdvance 命令，统一走命令管线。

### 9.2 确定性规则

所有规则必须可在"同一日志 + 同一内容包 + 同一二进制"下重放出完全相同的状态：

- 时间只从 ctx.now() 取（来自日志/时间推进，不取系统时钟）；
- 随机只从 ctx.rng() 取（每命令 seed 记录在日志里）；
- 浮点：能用定点/整数就用；必须浮点的地方固定运算顺序、禁用平台差异函数（sin/cos 等用查表或定点实现）；
- 迭代顺序：所有 HashMap 迭代改为有序容器或显式排序；
- 外部副作用不进状态计算。

#### 实现现状（M2 第二次实现：心情档位引擎，2026-11）

`changeScale`（基建里干员心情的 raw AP/秒消耗/恢复速率）是此前明确记录的功能缺口：派驻/换班后不重算。
现在按参考实现的语义在 `crates/dtnext-rules/src/mood.rs` 落地，并用官方存档对拍验证：

- **完全数据驱动**：干员 -> 基建技能来自内容包 `building_data.Chars[charId].BuffChar[].BuffData[]{BuffId, Cond{Level, Phase}}`，
  技能定义在 `building_data.Buffs[buffId]`；没有硬编码干员表。技能可用条件按 `Cond.Level/Cond.Phase` 过滤，
  目标房间按 `Buff.RoomType` 位标志过滤（实测 1=CONTROL、2=POWER、4=MANUFACTURE、512=TRADING、16=DORMITORY…），
  干员注意力涣散（`ap <= 0`）时技能失效。
- **速率换算**：心情 1 点 = 360,000 raw AP，1 点/小时 = 100 raw AP/秒，故 `changeScale` 直接用
  `round(点/小时 × 100)`。
- **宿舍**：`round((1.5 + 0.1×level + comfort×0.0004 + 控制中枢宿舍全局加成) × 100)`；
  中枢 `control_dorm_rec` 的「所有宿舍干员心情每小时恢复 +0.05」按同组取最高档折算为 +5。
  宿舍技能按 buffId 前缀分四种作用域：all（全员，同种取最高）、self（仅施放者）、
  single（除施放者外心情最低且未满者）、shared（总量均分给心情未满成员）；宿舍语境下涣散干员的
  宿舍技能仍生效。同时把 `rooms.DORMITORY[slotId].buff.apCost` 写成官方线格式
  （`all` 不含结构基础、`single.{target,value}`；`self`/`exclude`/`point` 不投影），
  真实存档 4 个宿舍 `all = 5`、`single = {null, 0}` 逐值复现。
- **宿舍「患难之交」**（`dorm_exchangeAp`）：`assignChar` 换班后、重算档位之前，从列表第 2 位起逐个检查，
  满心情（`ap >= 8640000`）的持有者与「前一位」互换 `ap`，空位跳过；互换写进状态并随 WAL 重放（`ap` 在
  `building.chars` 分区内）。
- **`dorm_recExcludeOther`**（「自身恢复 N/时，同时无法获得其他来源提供的心情恢复效果」）：按独占口径，
  该干员在宿舍的档位只取自身技能点数（+2/时 → 200），不叠加结构基础/氛围/中枢/其他宿舍技能。
  参考实现把它当 `all` 类处理（给全宿舍加分且自己仍叠加基础，得 605），与描述语义不符，本实现按描述实现并记录偏离。
- **宿舍资源点消费型恢复**（`dorm_rec_all&bd`）：「该宿舍内所有干员的心情每小时恢复 +0.2，每有 5 点无声共鸣，
  该宿舍内所有干员的心情每小时恢复额外 +0.01（同种效果取最高）」→ `floor(池/步长) × Y` 并入房间级加成，
  与 `all` 同组取最高；步长取「每…」子句内的数字（描述开头的 +0.2 是基础值，不能当步长）。资源池用本端
  全基建口径（参考实现用房间局部池，偏离记录在模块文档）。真实存档 0 写入；cello 站入 `slot_9`（13 人宿舍、
  13 点无声共鸣）→ 405→427 = +0.2 基础 + 2 档 × 0.01。
- **输出房**（制造/贸易/加工/会客/人力/发电）：基础 -65，制造/贸易另有头数减免（2 人 +5、3 人 +10），
  再叠加房间级减免与技能自身的心情消耗修正（`心情每小时消耗<@cc.vdown>+0.25</>` → -25；
  `<@cc.vup>-0.25</>` → +25；同组取已解锁最高档）。
  **与参考实现的偏离**：参考实现把输出房基础写成 -55 再叠加头数减免（3 人得 -45），但官方存档
  MANUFACTURE/TRADING 3 人房是 -55，只有「基础 -65 + 减免 +10」能同时解释存档里的 -55/-80/-30/-13，
  因此按实测口径实现（偏离写在模块文档里）。
- **控制中枢线格式投影**：重算时把 `rooms.CONTROL[slotId].buff` 写成官方形状——`global.apCost`、
  逐干员 `apCost.<instId>`、其他设施 `manufacture/trading/meeting/hire/power.apCost`、`dormitory.recover`。
  来源是中枢成员的 `control_mp_*` 技能描述：`control_mp_cost` 基础 +0.05；`&faction` 系列按「每个派系干员」
  计数（`<$cc.g.sp>`→异格 `IsSpChar`、`<$cc.g.X>`→`GroupId`、`<$cc.tag.X>`→`TeamId`、
  `<$cc.nation.X>`→`NationId`，数据取 `character_table.Characters`）；同组取最高档后
  **`global` 取各持有者最大值、逐干员 `apCost` 取各持有者之和**；`control_mp_expand_double`（其他设施 +0.1、
  魔王额外 +0.1）与 `control_mp_lonely`（部分设施 +0.1）取较高者落到对应设施，`control_dorm_rec` → `dormitory.recover`。
  真实存档复现 `global = 25`、5 名中枢干员 `apCost = 75`、5 个设施 `apCost = 10`、`dormitory.recover = 5`；
  changeScale 不含这部分（官方存档中枢成员也是 0）。
- **控制中枢生产系数投影**：同一投影写官方线格式的 `manufacture.speed`/`trading.speed`/
  `meeting.speedUp`/`training.speed`（小数比例，与房间 `buff.speed` 同口径；真实存档 0.78/0.45/0.65 即同单位）。
  来源是中枢成员的 `control_prod_*`/`control_bd_spd*`/`control_tra_*`/`control_meeting*`/
  `control_upMeeting*`/`control_train_spd*` 技能（前缀映射目标房间），同种效果（去 `[xxx]` 后缀）取最高后求和；
  条件技能支持 token（与某派系同驻中枢，持有者自身不算）、「每个进驻在<房间>的<派系>干员」、
  「每个存在 N 名<派系>干员的贸易站」、「基建内每有 N 名<派系>干员（含『最多 +X%』上限）」；
  资源点步进 `control_mp_bd&trade` / `control_prod_bd_spd` 与外势/实地二选一按实时池求值，
  贵金属专用制造系数只作用于 `M_GOLD` 配方房间。
  合成用例：kalts/amiya/lmlee/ascln → 0.02/0.07/0.25/0.05，hsgma2 与陈同驻 → 0.03，
  svash2 + 3 名谢拉格干员的贸易站 → 0.10；真实存档四个字段重算回 0（响应体积不变）。
  制造/贸易/训练系数同时回灌对应房间 `buff.speed`（官方存档该值已含中枢加成），会客系数由 `clue` 读取 `meeting.speedUp`；训练叶子 `trainee.speed` 随房间 speed 同步刷新。
- **加工站 buff 投影**（`crates/dtnext-rules/src/workshop.rs`）：`rooms.WORKSHOP[slotId].buff` 按官方线格式写——
  `rate[W_*]`（副产品概率倍率，中性 1）、`goldFree[W_*]`（龙门币减免）、`cost`/`costRe`/`costForce`/`costDevide`
  （四类心情消耗修正，官方每间只有一个对象）、`recovery {type, pace, recover}`（每 N 次无副产品恢复心情）。
  技能取自进驻干员的 WORKSHOP buff（`Targets` 的 `F_BUILDING/F_EVOLVE/F_SKILL/F_ASC` 换算成 `W_*`，
  多目标时结构的 `type` 取第一个）。中性结构逐字段对齐真实存档（`goldFree {W_EVOLVE: 0}`、
  `apRate {all:{"2880000":1}}`、`costFormula: null`、`fFix {asRarity:{}}`），真实存档 slot_32 空槽重算 **0 写入**。
  合成用例（真实内容包）：kalts 任意材料 +70% → 四个 `W_*` rate = 1.7、`all` 保持 1；mudrok →
  `costForce {W_EVOLVE, 2}`；mgllan → `costRe {W_BUILDING, 4, -2}`；crow → `cost {W_SKILL, 2, 1}`；
  lolxh → `costDevide {W_BUILDING, 4, 4}`；thorns → `recovery {W_BUILDING, 2, 0}`；blemsh → `goldFree.W_EVOLVE = 1`。
  未投影：`frate`/`fFix`/`activeBonus`/`costFormula` 与条件、资源点、计数型技能（`formula_dorm`/`formula_drop`/
  `&ext`/`formula_frost`/`formula_rub`/`formula_cost5`/`formula_cost&dorm`）；加工站配方级心情结算（apCost 通道）仍未做。
- **宿舍条件/计数型技能**：`DormConditionKind` 把描述里的计数/条件语义结构化——`&profession`（基建内每名
  职业关键词干员，如「行医」→ `SubProfessionId == wandermedic`）、`&group`（`<$cc.g.X>` → `GroupId` 相等，
  如「岁」= `sui`）、`&tired`（心情低于 N 点的成员额外加成，N 点 = N×360000 AP）、`&unfull`（每名心情未满成员）、
  `&lv`（当前宿舍每级）、`dorm_powToRecAll`（每间发电站），均支持「最多生效 N 名」上限。
  固定式与条件式技能按「去 `[xxx]` 后缀」的组名比较**折算后的总值取最高**（不叠加），逐成员条件（`&tired`）
  在算档位时按成员心情单独判定；宿舍线格式 `buff.apCost.all` 只投影与成员无关的部分。
  真实存档宿舍成员没有这些技能，oracle 仍 `changed = 0`；未建模 `dorm_hireToRecAll` 的招募位计数、
  `&tag` 逐目标阵营加成、`&bd` 资源点倍率。
- **房间心情消耗修正投影**：`rooms.<type>.<slot>.buff.apCost.self[<inst>]` 写「点/小时 × 100」的**消耗减少量**
  （`心情每小时消耗 +0.25` → `-25`，`-0.25` → `+25`，`-0.52` → `+52`；同组取最高档后折算），覆盖
  MANUFACTURE/TRADING/HIRE/POWER/MEETING（TRAINING 的 `apCost` 是数字、宿舍的 `all/single/exclude` 归宿舍投影）。
  真实存档逐值复现（制造 slot_25 `{"295": -25}`、贸易 slot_14 三人各 `+25`、发电 slot_7 `{"41": 52}`）⇒ 重算 0 写入；
  换班迁移时新房间写值、旧房间同名条目写 0（delta 只表达路径改写，0 与官方「条目缺失」等价），涣散后技能失效归零。
- **房间生产系数投影**：`rooms.<room>.<slot>.buff.speed`（POWER 是 `buff.laborSpeed`）= 每个在岗干员
  `*_spd` 族技能百分比（同组去 `[xxx]` 后缀取最高）之和 + 房间基础系数；基础系数由官方存档 7 个房间实例
  反推（制造/贸易 +0.03、发电/人力/训练 +0.05，见 `crates/dtnext-rules/src/room_speed.rs`）。
  fail-safe：房间内出现计数型/条件型技能（描述含「每…间/条/名/个/级/点」）或 buff 带 `sSpeed`/
  `flag.ignoreGlobalSpeed` 特殊分流时整间跳过、保留官方值；会客室线索速度口径未确认也跳过。
  真实存档重算 0 写入；换班热路径复用 `recompute_char_scales` 已解析的在岗干员与激活技能（避免二次解析）。
  同房工作人数、同站派系/具名干员与全基建派系计数按实时排班求值，覆盖 `trade_ord_spd&share` /
  `trade_ord_spd_par` / `manu_formula_spd&bd` / `manu_prod_spd&bd`；条件不成立只保留基础值。
  `trade_ord_spd&tag` 按派系设施数、`trade_ord_spd&meet` 按会客等级、`trade_ord_spd&formula`
  按制造配方 BuffType 种类数计算。贸易订单上限按站级基础 + 可静态求值技能增量投影到
  `buff.limit` / `stockLimit`；依赖其他干员总效率或订单差的动态上限技能暂不展开。
- **加工站合成**：`/building/workshopSynthesis` 的规则层在 `crates/dtnext-rules/src/workshop_synth.rs`——
  配方表来自内容包 `building_data.WorkshopFormulas`（68 条：`ItemId`/`Count`、`GoldCost`、`ApCost`、
  `BuffType`、`Costs`、`RequireRooms`、`RequireStages`），解锁 = 房间类型位标志计数 + 曾达等级
  （`building.maxLevelReached` 合并）+ `dungeon.stages[stageId].state >= rank`；成本修正从加工站干员的
  WORKSHOP 技能描述解析（`心情消耗恒定为 N` 覆盖、`N 的配方全部 ±X` 等值档、`N 以上的配方全部 ±X` 阈值档、
  `全部除以 D`、`减免龙门币消耗`），同组去 `[xxx]` 后缀取更高档且 absolute 优先、`Targets` 的 `F_*` 与配方
  `BuffType`（`W_*`）逐条比对。可合成次数按「材料 → 龙门币手续费 → 干员心情」依次钳制；
  无进驻干员/涣散时技能不生效也不扣心情；响应 200 identity 无 ts（`{results, playerDataDelta}`，
  `results.count` 是合成次数），不可承担/未解锁 → `results: null` + 空 delta。
- **合成副产物与蓄力**（同一文件）：先算计划（`plan_workshop_synthesis`，只读状态）→ 写 WAL → 再执行
  （`apply_workshop_synthesis`），因此随机结果不需要写进 WAL：种子 = FNV-1a(uid, 记录 seq, ts, formulaId, times)
  走 splitmix64，实时与重放逐字一致（无持久化分片用进程内计数器补 seq）。副产物 = 配方 `ExtraOutcomeRate`
  × 「副产品的产出概率」技能倍率（锚点子句第一个 `<@cc.vup/vdown>`，`宿舍内每有` 按宿舍低心情人数放大，
  同组去 `[xxx]` 取最高后连乘、上限 1）逐次判定，命中按 `ExtraOutcomeGroup` 权重抽一件；
  `WorkshopBonus`（charId → `ws_bonus{tier}_{threshold}`）每合成累积 1 点，满格后 `bonusActive = 1`、
  下一次必出并把首个蓄力位清零；`workshop_formula_recovery` 的余数写 `statistic.noAddition` 并按
  `apCostPer × 触发次数` 回补心情（上限 8,640,000）。
 - **指定副产物**（同一文件）：`workshop_formula_drop[0x0]`「产出 T{d} 品质的副产品时，副产品必定为 X」——
   `Targets` 须含配方类型；概率判定命中后，抽中的副产物 `rarity == d` 时替换成 X（`item_table.Items` 的
   name → id 索引，名称查不到保留原产物），**不消耗额外随机数**；`ItemCatalog` 由分包一次性建双向索引。
   真实内容包 4 条（均 `F_EVOLVE`、cond L1/P2）：rockr→聚酸酯组、serum→异铁组、ray→固源岩组、caledo→酮凝集组。
  - **概率条件项**（同一文件）：`WorkshopProbContext` 一次扫描提供宿舍在岗心情/名字与全基建资源点池
   （由在岗干员技能实时产出汇总，见下条；无内容包时回退读 `rooms.*.*.buff.point` 存量），`extra_outcome_multiplier` 再叠加三类条件：
   宿舍心情阈值（`workshop_formula_dorm` 的 4/20/12 点从描述解析，人数 = `ap < N×360000`）、资源点按步长
   加成（`workshop_formula_frost`：每位情报储备 +5%、乌萨斯特饮 ≥4 瓶 +15%）、具名干员进驻宿舍
   （`workshop_proc_probability&ext`：`CharNameIndex` 由 `character_table.Characters` 的 Name→charId 建索引）。
   - **阈值心情成本与宿舍门槛成本**（同一文件）：`workshop_formula_cost2` 的「概率 + 心情消耗为 N 以上的配方 -X」
   两段本就分别由 `extra_outcome_multiplier` 与 `parse_cost_rule` 的 delta 分支覆盖，本切片补回归测试锁定
   （blemsh E2 + formula 12 = 1,440,000 且 ×1.4；ju E2 = 2,160,000 且 ×1.8）。新增的是 `workshop_formula_cost&dorm`
   （「宿舍内每有 M 名心情 N 以下的干员时，心情消耗为 K 的配方 -1」）：由 `dorm_cost_condition` 解析门槛 N 与步长 M，
   只有 `ctx.dorm_low_mood(N) >= M` 才让这条规则参与求值——参考实现对该族整条 skip，本端首次建模。
   成本计算拆出 `effective_ap_cost_with(buffs, formula, ctx)`，`effective_ap_cost` 以默认上下文委托；
   `plan_workshop_synthesis` 先构造一次 `prob_ctx`，成本与概率共用。实测 ironmn + formula 15（4 点 W_EVOLVE）
   在 9 名 10 点心情宿舍下 1,440,000、10 名 → 1,080,000、14 点心情不计。
   未实现：任务事件。
  - **资源点生产端**（新 `crates/dtnext-rules/src/resource_points.rs`）：`stationed_chars` 一次扫描 roomSlots 得到
   在岗干员与三个口径（宿舍在岗人数、**有干员**宿舍等级和、除通道/电梯外设施等级和）；
   `resource_point_produce` 按子句分派四类产出：宿舍人数乘算（`(该)宿舍内每有 N 名干员`）、自身心情档位
   （`当自身心情大于/处于 N 时`，阈值 N×360000 AP；同描述两子句按档位互斥）、宿舍等级（`当前宿舍每级提供 N 层/个`）、
   无条件标签（标签后数值优先，带 % 的视为加成跳过）；`manu_constrLv` 工程机器人 = `min(上限, 设施等级和)`。
   消费子句（`每 N 点/瓶/个 X`）与派系/子职业计数（`名<$cc.g.X>`）按各自消费方/作用域处理；
   办公室等级口径的「每个招募位」产出已在第二百切片接入。
   `resource_pool_from_state` 汇总全部在岗干员产出后套 `每 N 点 X 转化为 M 点 Y` 规则（最多 4 轮至稳定），
   再丢掉 ≤0 的键。真实存档 oracle：池**恰好** `{bd_malist: 64}`（73 → 上限 64；其余 42 人无产出），
   与官方存档 `MANUFACTURE.slot_25.buff.point` 一致。
  - **中枢派系资源点产出**（同一模块）：`control_mp_bd*[000]` 一族的「控制中枢内每有 N 名<派系>干员，
    则 <资源> +M」按术语表（`gamedata_const.TermDescriptionDict`，名字匹配）统计**控制中枢在岗**人数，
    产出 = M × floor(人数 / N)。派系标签取「中枢内每有」之后第一个 `<$cc.g.X>`/`<$cc.tag.X>`；
    步长 N 既可能是富文本标签也可能是纯数字（官方中枢技能写纯数字）。名单只在控制中枢成员的技能描述
    真的含该句式时才解析（真实存档常态不解析，热路径不付角色表读取成本）。`ResourcePointCtx` 新增
    `control_factions: HashMap<String, i64>`（术语 → 命中人数），因此池/投影入口多一个
    `package: Option<&Package>` 参数。真实存档：灰烬（P2，技能激活）+ 战车（P1，技能未激活但占派系人数）
    站进 `slot_34` → `bd_ash = 2` 并投影成 `CONTROL.slot_34.buff.point`；只留战车 → 归零；
    火龙S黑角（L1P0 即生效）→ `bd_felyne = 2`。
  - **资源点房间投影**（同一模块）：官方线格式把产出落在持有者所在房间的 `rooms.<type>.<slot>.buff.point`。
    `write_from_active` 接收 `recompute_char_scales` 已扫好的 (槽位, 房间类型, 等级, 在岗实例) 与已解析技能，
    按房间聚合产出后逐标签比对写回（同房间多人累加）。写盘口径：只处理已有 `buff` 对象的房间（不凭空创建
    房间 buff）、≤0 标签不创建（官方 `point: {}` 保持空对象）、不再产出的旧标签归零（状态层没有键删除，
    沿用 apCost 投影的「0 ≈ 缺失」约定）。真实存档 0 写入；malist 换房后 slot_25→0 / slot_15→64。
  - **资源点消费端**（`room_speed` 重写）：房间 `buff.speed` / `buff.laborSpeed` 由在岗技能 + 全基建资源池 +
    宿舍等级算出。`每 N 点 <$cc.bd_x> +M%` 类消费技能按 `floor(points/N)×M%` 折算（无上限）；
    `每间宿舍每级 +2%` 按**全宿舍等级和**（含空宿舍，与宿舍恢复口径不同）；制造站同时统计 `manu_prod_spd*`
    与 `manu_formula_spd*` 两族（真实存档 slot_25 的 0.78 = 0.30+0.25+64/16×5%+0.03）。
    真实存档 9 间（制造 2、贸易 2、发电 3、人力 1、训练 1）0 写入；`sSpeed` 特殊分流（slot_5）与赤金生产线
    计数（slot_6）整间透传；会客室口径不同（官方 0）不投影。替换资源点持有者后 speed 与 `buff.point` 同步变化。
  - **贸易站赤金生产线**（同一模块）：`trade_ord_spd&gold` / `trade_ord_line_gold` 的「每有 N 条赤金生产线 +M%」按产线数折算，
    产线数 = 制造站中 `formulaId` 配方 `BuffType == "M_GOLD"` 的房间数 + `trade_ord_line_durin` 提供者按**杜林族在岗人数**
    折算（名单来自 `gamedata_const.TermDescriptionDict` 的 `cc.tag.durin` 描述，每名 1 条、上限 4；不按 GroupId/Tag 判族）。
    真实存档 slot_6 官方 0.48 = 冰酿 4×5% + 图耶 5%+15% + 绮良 5% + 基础 3%，本模块独立算出同一值（投影 0 写入）；
    绮良「额外提供 2 条」不反馈进计数（若反馈会得 0.55/0.58，与官方矛盾）。slot_25 配方改非赤金或撤下至简 → slot_6 0.28。
  - **设施数量类技能 → `buff.sSpeed` + 归零标记**（同一模块）：`manu_prod_spd&power` / `&manu` / `&trade` 的
    「每个发电站 / 每名站内干员 / 每个贸易站 +M%」按设施数折算（发电站/贸易站取全基建房间数、`&manu` 取当前房间在岗人数，
    步长只从「每(有/个)」紧邻处取数）。官方把这一族单列进 `buff.sSpeed`（真实存档 slot_5 = 0.45+0.15+0.15 = 0.75），
    房间 `speed` 仍含它（0.78 = 0.75+0.03）。归零技能（描述含「其他干员提供的生产力全部归零（不包含根据设施数量提供
    加成的生产力）」）只抹掉非持有者的普通生产力（资源点/宿舍等级/赤金产线计数也算普通），设施数量类保留，并把
    `flag.ignoreGlobalSpeed` 置 1；技能撤离后写 0（状态层无键删除，沿用「0 ≈ 缺失」）。真实存档 0 写入；
    换普通干员 → sSpeed 0.75→0、flag 1→0；weedy+2 名 +25% → 0.48/0.45；拆一间发电站 → 0.53/0.50。
- **时间线顺序**：换班/清岗类入口先用旧房间 speed 把制造、贸易、训练推进到请求时刻，再改排班并重算；
  避免新 speed 被追溯应用到换班前的历史区间。导入训练无服务端 `maxPoint` 时按 `completeUpgradeTime` 兜底完成。
- **接线**：`assignChar`/`batchChangeWorkChar`/`batchRestChar`/`useOnePresetQueue` 改完排班后同步重算，
  因此端点 delta 会带 `building.chars.<instId>.changeScale` 路径（中枢 buff 投影走整分区脏标记 `building`）。
- **oracle**：真实存档 312 个 `building.chars` 条目、43 名在岗干员，重算后 **changed = 0**（逐值等于官方值）。
- **成本**：稳态 0.155–0.201 ms/次（release，真实存档；只做路径级读取，在岗干员技能行每人只解析一次；
  加工站 buff 投影再 +13%、宿舍条件/计数型技能再 +14%）；
  首次 5.5–7.4 ms（机器噪声区间；首次解析 building/roomSlots/troop 分区，与玩家物化一次性成本合并）。
  首版实现因克隆整棵 `building`/`troop` 子树达 2.889 ms/次，改为状态层新增的
  `get_str`/`object_keys` 路径级读取后降到 0.149 ms/次；宿舍作用域 +5%、中枢心情投影 +13%；
  生产系数投影复用已读 `charId` 建在岗分布，稳态不变（首版重复读 troop.chars 曾到 0.396 ms）；
  房间生产系数投影再 +15~25%（0.276–0.299 ms/次，首版逐间重解析时 0.445 ms）；
  资源点生产端只在加工站概率条件里按需调用（真实存档空加工站不触发），中枢派系计数只在控制中枢成员
  带该句式技能时才解析术语名单；资源点消费端进换班热路径后再 +18%
  （0.477 ms/次，同机基线 0.405：池汇总 ~24µs + speed 写入 ~25µs）；赤金生产线族复用同一扫描，稳态 0.335–0.388 ms/op（同机噪声区间，无主测回归）；设施数量类与 sSpeed/flag 校验再 +20%
  （0.460–0.463 ms/op，含 3 个制造站各 2 次额外字段比较）。
- 制造排产上限读 `building_data.ManufactInputCapacity`，ShardWorker 缓存并同时供实时请求与 WAL 重放；
  缺包回退 99。
- **未实现**：
  合成概率的 `&ext`/`formula_frost`/`formula_rub` 条件与资源点（人间烟火）倍率、
  `&tag`/`&bd` 条件、
  中枢 `point`/`roomCnt`/`notOwned` 子字段、`control_mp_* 资源点`的阈值类条件
  （若/小于/指定干员入驻）与 `&tag` 逐目标阵营口径未建模（派系计数已覆盖，见上）。中枢 `hire.spUp{base,up}`/`sSpeed`/`roomSpeed` **判定不做**：客户端反编译树
  全树搜索 spUp/roomSpeed/speedUp 零命中（客户端不消费），无权威口径可对拍。

### 9.3 定时器

- 每分片一个时间轮（最小堆），保存"下次该做什么"；到点生成命令；
- 玩家级周期事件惰性计算：状态里存 last_settled_at，请求到来时先补算到 now（补算本身是确定性的，且写进日志的 TimeAdvance）；
- 活动切换 = 换数据版本 + 生成一次"活动快照"命令。

### 9.4 幂等与重试

- 请求自带 request_id（或由 seqnum 派生）；分片保留每玩家最近 N 条 (request_id → 响应摘要)；
- 重复请求直接回放上次响应（字节级），不重复执行；
- 日志里的命令带 request_id，重放时可重建幂等表。

### 9.5 战斗

- 战斗 = 确定性模拟：固定 tick（如 30Hz）、整数/定点、输入 = (关卡、阵容、seed、操作流)；输出 = 结果 DTO + 事件摘要。
- 服务端验证策略三档（配置）：
  1. 不校验（私服默认低风险）；
  2. 统计校验（校验客户端上报的结果字段是否在合法范围、掉落与关卡/难度一致）；
  3. 全量重放（用客户端战斗日志 + seed 重算，对比结果）。
- 重放成本高：放独立 worker 池（不在分片内），单场有超时与内存上限；结果作为"验证事件"写回分片。
- 战斗引擎是独立 crate：可离线跑、可批量跑、可作为客户端一致性工具。

### 9.6 实时会话服

- 独立进程/端口（TCP，自研帧，非 HTTP）：房间状态机、每房间一个 actor（独占状态 + 有界 mpsc）、编码一次广播。
- 主服职责：匹配、签发短期票据（uid/room_id/mode/stage/exp/nonce，HMAC）、收结算（幂等 settlement id）。
- 该进程不写玩家日志；房间态可丢（重连窗口内重建）；结算结果通过命令回主服落日志。

### 9.7 内容与模组

- 数据层：内容包（表）+ 资源覆盖层（mod）+ 契约版本，三者独立寻址；
- 规则层不动态加载：不支持运行时插件/脚本；需要新规则就发新二进制（私服场景可接受）。

---

## 10. 资源面

### 10.1 内容寻址

- 资源以 bundle 文件为最小单位，按内容 hash 存档；清单（hot_update_list）在构建期预生成（含 gzip 预压缩、ETag）；
- 资源路径与游戏 API 完全分离（独立监听/进程/前置 CDN）；
- 客户端 Range/HEAD/abort 语义必须完整：206 + Content-Range、HEAD 只回头、连接关闭立即释放、禁止 gzip 资源包。

### 10.2 发送

- sendfile（Linux）/TransmitFile（Windows）零拷贝；或前置 Caddy 卸载；
- 页缓存即缓存：资源文件被 OS 缓存，服务端不需要自己做 LRU；
- mod 覆盖层：启动扫描 mod/*.dat（ZIP，条目 = AB 相对路径），构建只读覆盖索引；热更清单四元组口径必须与客户端一致（md5=内层 AB、abSize=内层 AB、totalSize=zip、cid 从 1,000,000 起）；fail-closed 校验（路径穿越、zip 炸弹、重名）。

---

## 11. 运维与可观测

### 11.1 指标（每分片 + 全局）

- 请求：按 service_code 的 QPS、p50/p99、响应字节、错误码；
- 分片：队列深度、处理时间、dirty 分区数、缓存命中率、玩家常驻数、卸载次数；
- 日志：追加速率、fsync 延迟、队列深度、快照耗时、重放耗时；
- 资源：吞吐、Range 命中、慢客户端数；
- 进程：RSS、分配计数、线程数。

### 11.2 日志与追踪

- tracing 结构化日志，默认 info；每请求日志关闭，按 sampled/慢请求开启；
- 慢命令（>预算）记录 service_code、uid、耗时、dirty 规模；
- 支持双跑：同一命令在 shadow 分片执行并对比（v2）。

### 11.3 配置与启动

- 配置 TOML：分片数、端口、数据包路径、日志目录、持久性策略、限流、管理员；
- 启动流程：校验配置 → 加载内容包 → 打开日志 → 快照恢复 → 分片就绪 → reactor 监听（全部就绪才接流量）；
- 优雅停机：停止 accept → 停止路由 → 每个分片 drain（等待在途命令 + fsync）→ 关日志 → 退出码 0。

### 11.4 部署形态

| 形态 | 配置 | 用途 |
| --- | --- | --- |
| 本地单人 | shards=1，无 admin | 自己的机器 |
| 单机社区服 | shards=cores，单机 | 500-8,000 活跃 |
| 多节点（v2） | 分片分布 + 前端路由 | 更大规模 |

### 11.5 安全

- secret 校验、seqnum 权威、登录限流；
- 请求体上限、HTTP 超时、连接上限；
- 资源路径白名单、mod fail-closed；
- 管理面独立监听 + token + 只读默认；
- 会话服票据短期签名，禁止明文 token。

> 管理面、Web 控制台与桌面启动器的约束清单见 [GUI 约束](../../gui-design.md)。

---

## 12. 性能模型与验收

### 12.1 单分片预算（推算）

| 操作 | CPU 预算 | 内存 |
| --- | --- | --- |
| 轻请求（解码+handler+编码） | ≤50µs | — |
| building/sync（203KB，命中片段缓存） | ≤300µs | — |
| syncData（1.4MB，命中片段缓存） | ≤0.5ms（memcpy 为主） | — |
| syncData（未命中） | ≤8ms（编码 2-3ms + gzip 4-5ms） | — |
| 日志追加 + fsync | fsync 周期 5ms 内批量 | 日志缓冲 ≤4MB |
| 玩家常驻 | — | ≤600KB |
| 分片玩家表 | — | ≤1GB（超限 LRU） |

> 实现现状（M2 第一 … 第十三切片，2026-11-04）：`/building/sync` 用强制 delta 直写字节，恒带完整
> building 分区与 `event.building`；identity 193,017B、gzip 27,915B（14.5%），缓存命中 identity 0-1ms（HTTP 层）。
> 第二切片加入制造站生产累计：按 `building_data.ManufactFormulas` 推进 processPoint/remain/output、
> 刷新 lastUpdateTime 并重算倒计时（只累计不结算）。第三切片 `/building/settleManufacture` 把累计产出结算
> 入包（扣 MATERIAL/GOLD、余额不足部分结算、免费配方 supplement 补货），响应只带变化路径的 delta。
> 第四切片被动结算：充能恢复（LaborRecoverTime/buffSpeed、封顶 maxValue）、312 干员心情 AP（elapsed×changeScale、
> clamp 8,640,000、基线无条件推进）、48 人信赖（写 troop.chars/charGroup，不封顶）；常数取 `building_data` 根记录。
> 500 玩家混合负载（冻结时钟缓存命中口径）实测 buildingSync 17,867 rps / p99 2.51ms、syncData 29,782 rps / p99 2.88ms、
> 总 59,558 rps（见 docs/archive/2026-11-04-m2-building-sync.md）。
> 实时时钟口径（每秒被动结算 + 缓存每秒失效）下，单玩家每秒 building/sync 的 CPU 成本：第四十五切片消除 tick 深拷贝后
> tick 约 1.5ms；第四十八切片把信赖（约 930 次 String 分配/哈希）改成 `PlayerState::contains` 逐人查键、并把 delta 从
> 「分区编码 → DeltaNode → 整段 JSON String → delta_part 再拷 → body 再拷」改成单遍装配（delta 0.6-1.3ms → 0.3-0.6ms），
> 实测 tick 约 0.8ms + delta 约 0.35ms + body/gzip ≈ **1.2-1.6ms/玩家/秒**；500 玩家 1Hz 轮询实测 buildingSync p50 1.66ms / p99 17.49ms。
> 第五切片 /building/assignChar 是第一个房间交互端点：容量取 building_data.Rooms[roomId].Phases[level-1].MaxStationedNum，
> 超编/未知槽/训练锁返回 200 + 空 delta（不写状态），TRAINING 同步 trainer/trainee 的 state/targetSkill/speed，
> 响应只带变化路径（identity、无 ts），WAL 先写 OP_ASSIGN_CHAR 再改状态。这类端点不进入吞吐门槛口径：
> 客户端按操作触发（非轮询），且变更本身很小。
> 第六切片 /building/batchChangeWorkChar：空体 `{}` 是官方客户端“换班”按钮的抓包行为，语义 = 全局自动换班——遍历所有
> roomSlots，按 `presetQueue` 逐组算平均心情比例 `clamp(ap/8,640,000,0,1)`，排除含训练位干员与涣散（ap<=0）的组，
> 严格大于才换（平手取先出现组），随后先清其它房间再整体写入；显式请求只改指定房间/排班。响应 **202** + delta，
> 未知槽位 no-op，WAL 记 OP_BATCH_CHANGE_WORK_CHAR=6。为回放确定性房间按键名排序遍历（参考实现用对象插入顺序）。
> 第七切片 /building/changeManufactureSolution：先把当前配方 accrue 到 now 并结算已产出（复用 settle 内部逻辑），
> 再把房间切到目标配方从头累计（state=1、formulaId=target、cwt=-1、remain=min(99,solutionCount)、output=0、pp=0）；
> 未知房间/未知配方（=未解锁的替身判断）返回 200 + 空 delta；响应 `{"change":false,"playerDataDelta":{...}}`（参考实现
> `res.send({change, ...player.delta})`，抓包 change 恒 false）、WAL 记 OP_CHANGE_MANUFACTURE_SOLUTION=7。
> 该路径的客户端类名省略了 Solution，启发式类型映射匹配不到，因此类型映射新增手工覆盖通道
> `contracts/type-overrides.json`（evidence 必填、生成期 fail-closed 校验路径/类名），覆盖条目 confidence 记 manual-override。
> 第八切片 /building/buildRoom（建房间）：按内容包相位做三重前置校验——解锁条件（RoomUnlockConds[condId].Number[*]，
> Type 是 RoomType 位标志：CONTROL=1/POWER=2/MANUFACTURE=4/FUNCTIONAL=3710，FUNCTIONAL 统计非电梯/走廊的功能房间数）、
> 成本（BuildCost.Items：GOLD 比 status.gold、其余比 inventory；Labor 比 building.status.labor.value）、
> 电力（余额 − 原房间耗电 + 新房间耗电 ≥ 0；余额 = 全部已建房间相位电量之和，POWER 正其余负）。
> 通过后扣成本、slot.state=1（建造中）、roomId/level=1、维护 building.maxLevelReached、completeConstructTime = now + max(1, Time)，
> 并在 building.rooms[roomId][slotId] 缺失时补 {state:1}；拒绝一律 200 + 空 delta。响应 {"playerDataDelta":{...}}（identity、无 ts），
> WAL 记 OP_BUILD_ROOM=8，重放按同一状态重新过校验（成本不会重复扣）。
> 第九切片房间生命周期：`/building/upgradeRoom`（200 + delta）按「目标等级钳制 → 是否已满级 → 解锁条件 → 成本 → 电力」
> 顺序校验后扣成本、level=target、state=1、维护 maxLevelReached，**不写 completeConstructTime**（参考实现同样不写，
> 所以随后 complete 会立即完成）；`/building/completeUpgradeRoom`（**202** + delta）遍历 48 槽把 state=1 且
> completeConstructTime<=now 的置 2，并**无条件**刷新 event.building 到下一个本地 04:00/16:00 边界（与 building tick
> 共用 `dtnext-rules::reset::next_daily_boundary`）；`/building/degradeRoom`（200 + delta）在 canLevelDown=false（CONTROL 等）、
> level<=1、或降级会增加耗电且电力不足时返回空 delta，否则 level-1/state=2 且不返还材料。解锁条件改为**位标志计数语义**
> （实测 CONTROL#2 的 Type=11902 是多类组合，原先「类型精确等于某 flag」的判定会误判）。WAL 记
> OP_UPGRADE_ROOM=9 / OP_COMPLETE_UPGRADE_ROOM=10 / OP_DEGRADE_ROOM=11；completeUpgradeRoom 的客户端类名是
> BuildingUpgradeCompleteRoom*（词序倒置），类型映射加入第 2 条手工覆盖。单次延迟（debug、单连接）upgrade 成功 p50 1.44ms、
> 满级拒绝 1.11ms、complete 202 1.20ms、degrade 1.05ms。
> 第十切片 /building/batchRestChar（批量休息）：客户端请求类没有任何字段（官方空体），body 用 optional-object +
> 兼容字段 charInstIdList|charInstIds|list。语义 = ① 显式清岗：列表里 >0 的 instId 从所有房间的 charInstIds 位置换成 -1；
> ② 自动补宿舍：候选 = building.chars 中不在任何房间且 ap<=0 的干员（按 instId 升序），宿舍按 (床位数降序, 槽位名升序)
> 依次填，空床直接入住（宿舍锁定也填），占床且未锁且床主满心情（>=8,640,000）→ 让位替换。响应 **200**（与
> batchChangeWorkChar 的 202 不同）+ {"playerDataDelta":{...}}，不缓存、不带 ts；WAL 记 OP_BATCH_REST_CHAR=12。
> 参考实现的 _recomputeCharScales 与 pushMessage 未实现（buff 系统依赖）。真实存档空气体恒为空 delta（没有 ap<=0 的空闲干员）。
> 第十一切片 /building/useOnePresetQueue（使用推荐预设队列）：客户端服务码 BUILDING_USE_PRESET_QUEUE 的路径多一个 One
> （CS 类名 BuildingUsePresetQueue*），类型映射加第 4 条手工覆盖。语义 = 在房间 presetQueue 里按 _pickHighestApPreset 规则挑
> 平均心情比例最高的一组（排除训练位干员组、排除含涣散 ap<=0 的组、平手取先出现组），把这组干员从其它房间清位后整体写入
> 目标房间；参考实现的 _recomputeCharScales 未实现。响应 202 + {"playerDataDelta":{...}}，WAL 记 OP_USE_ONE_PRESET_QUEUE=13。
> 第十二切片预设队列增删改（/building/addPresetQueue、/deletePresetQueue、/editPresetQueue）：三条都是客户端 exact 类型映射
> （BuildingAddPresetQueueRequest{slotId} / BuildingDeletePresetQueueRequest{slotId,index} /
> BuildingEditPresetQueueRequest{slotId,index,queue:List<int>}），body 用 optional-object + 别名（slotId|roomSlotId、
> queue|charInstIdList）。语义 = 槽位无 roomId、房间对象缺失、参数越界、edit 缺 queue 全部 no-op（参考 _roomPresetQueue
> 返回 null 且不创建对象）；add 追加当前排班整组（可被 charInstIdList 覆盖）；同值写入不标脏。官方线格式 room.presetQueue
> 只有干员组数组，没有名称/锁定（参考实现的 building.presetQueues[slot].name/locked 是私服扩展，未实现）。
> 响应 200 + {"playerDataDelta":{...}}（identity、无 ts），WAL 记 OP_ADD_PRESET_QUEUE=14 / OP_DELETE_PRESET_QUEUE=15 /
> OP_EDIT_PRESET_QUEUE=16；单次延迟 edit 真改状态 p50 0.62ms、add+delete 一对 1.25ms。
> 第十三切片基建设置：/building/changeBGM 只在 id 命中内容包 building_data.MusicData.MusicDatas 时写
> building.music.selected 与 inUse=true（未知 id 或内容包缺失 fail-closed 回 400 BGM_UNKNOWN），同值重复空 delta；
> /building/setBuildingAssist 校验 charInstId 真实存在于 troop.chars（-1 = 清空位放行），同一干员已在其它位则先置 -1
> 再写目标位，未知实例回 400 CHAR_INST_NOT_FOUND，type 越界 no-op（参考实现会把 JS 数组撑成稀疏数组）。
> 两条都是 200 + {"playerDataDelta":{...}}（identity、无 ts），WAL 记 OP_CHANGE_BGM=17 /
> OP_SET_BUILDING_ASSIST=18；业务错误码进 contracts/errors.json（body 逐字节稳定、不带具体 id），由
> dtnext_contract::errors 生成、分片层 business_error() 直出。setBuildingAssist 的类名省略 Building 前置词，
> 类型映射加第 5 条手工覆盖。剩余 48 个 building POST 端点（accelerateOrder/deliveryOrder/settleSale/clue 系列等）
> 与事件驱动缓存失效属后续切片；房间生产系数 `buff.speed` 已由规则引擎投影（基础系数 +0.03/+0.05 由官方存档反推；计数型技能房间 fail-safe 透传官方值）。
> 第三十五切片无人机购买：`/building/buyLabor` 的规则层在 `crates/dtnext-rules/src/labor.rs`——
> `buyCount = buyCount ?? costAp × ApToLaborRatio`（内容包 `building_data`，官方 ratio 2）；
> 中枢等级（`roomSlots` 里 CONTROL 的最高 `level`）≥ `ApToLaborUnlockLevel`（官方 4）时走理智路径
> `apCost = ceil(buyCount / ratio)`、`status.ap -= apCost`、`labor.value = min(value + buyCount, maxValue)`；
> 未解锁走私服兼容口径 `androidDiamond -= buyCount`、`labor.value += 10 × buyCount`（同样封顶）。
> 手数非正 / 余额不足 / 缺 labor 对象一律 **200 + 空 delta**（参考实现直接 `return`）；溢出封顶时费用照扣。
> 响应 `{"playerDataDelta":{...}}`（identity、无 ts），WAL 记 OP_BUY_LABOR=20，重放按同一状态重算（费用不会重复扣）。
> 第三十六切片宿舍指派/清空：`/building/setPrivateDormOwner` 与 `/building/cleanRoomSlot` 的规则层在
> `crates/dtnext-rules/src/housing.rs`——私有宿舍在 `building.rooms.PRIVATE[slotId]`，成功时写 `owners=[charInstId]` 与
> 该干员 `chars[].privateRooms=[slotId]`，并把旧主人从 privateRooms 摘掉、把新主人在**其它**私人宿舍 owners 里的残留清掉
> （参考实现用 `filter(r!==slotId)+append` 会留下已清空槽位，按「一干员一私人宿舍」改进）；`charInstId` 与 `charInsId`
> 两种拼写都收，都缺 → 200 空 delta；槽位不存在 → 空 delta。`/building/cleanRoomSlot` 把 `charInstIds` 全置 -1 并
> 立即重算 changeScale（参考实现不重算，本项目 changeScale 是服务端权威字段）。两条都是 200 + `{"playerDataDelta":{...}}`
> （identity、无 ts），WAL 记 OP_SET_PRIVATE_DORM_OWNER=21 / OP_CLEAN_ROOM_SLOT=22，重放幂等。
> 第三十七切片贸易站订单链路：`/building/settleSale`（202）、`/building/deliveryOrder`（200）、
> `/building/deliveryBatchOrder`（200）、`/building/accelerateOrder`（202）的规则层在 `crates/dtnext-rules/src/trading.rs`
> ——时间线推进 `accrue_trading` 对每间 `state=1` 的贸易站按 `elapsed × (1 + rooms.TRADING[slot].buff.speed)` 累加
> `next.processPoint`，越过 `next.maxPoint` 生成一张订单（`processPoint -= maxPoint`、`order += 1`）直到订单数到站级上限
> （`building_data.tradingData.phases[].orderLimit`，官方 Lv1/2/3 = 6/8/10）或点数不足；同时写 `next.speed = 1 + buff.speed`、
> `stockLimit = orderLimit`、`lastUpdateTime = now`。订单抽签用 `(uid, instId)` 的 splitmix64，站级条数分布
> Lv1 `{2:100}` / Lv2 `{2:60,3:40}` / Lv3 `{2:30,3:50,4:20}` 确定性可重放：贵金属单 `delivery = 3003×count`、
> `gain = 4001×count×goldRate`（`building_data.goldItems["3003"]` = 500）并把 `maxPoint` 改写为 8640/12600/16560 秒；
> `O_DIAMOND` 策略生成 `3141×2 → 4003×20` 且不改 `maxPoint`。结算扣 delivery（不钳制、允许负，与参考实现一致）并发 gain
> （`GOLD` 进 `status.gold`、`DIAMOND_SHD` 进 `status.diamondShard`，其余进 inventory）。`settleSale` 结算列表内每间房的全部订单
> 并清空 `stock`、`lastUpdateTime = now`；`deliveryOrder` 按 `orderId`（缺省队首）结算一张并从队里移除；`deliveryBatchOrder`
> 逐房结算全部订单并在响应补 `delivered: {slotId: [gain bundles]}`；`accelerateOrder` 的 `droneCost = cost > 0 ? cost :
> ceil(maxPoint / tradingReduceTimeUnit)`（官方 180 秒/架），无人机不足 → 空 delta，否则扣 `labor.value` 并结算该单。
> 四个端点都是 `{"playerDataDelta":{...}}`（identity、无 ts），WAL 记 OP_SETTLE_SALE=23 / OP_DELIVERY_ORDER=24 /
> OP_DELIVERY_BATCH_ORDER=25 / OP_ACCELERATE_ORDER=26，重放先按记录 ts 推进时间线再调规则层（与实时路径同序）。
> 特殊订单（`trade_ord_pepe` / `closure` / `law` / `against` / `long`）与 `deleteOrder` 本切片不做。
> 第三十八切片会客室/线索：getClueBox（200）、getDailyClue（202）、getMeetingroomReward（200）、putClueToTheBoard（202）、
> putClueToTheBoardAuto（202）、receiveClueToStock（202）、sendClue（202）、sendClueAuto（202）、takeClueFromBoard（200）、
> deleteOwnClue（202）、deleteReceiveClue（202）的规则层在 `crates/dtnext-rules/src/clue.rs`——常数读 `clue_data`
> （inventoryLimit 10 / outputBasicBonus 20 / transferBonus 20 / recycleBonus 5 / expiredDays 10 / receiveTimeBonus 15-10-5 /
> ClueTypes 7 阵营，缺包逐项回退）；状态在 `building.rooms.MEETING` 首槽 ownStock / receiveStock / board（`{[阵营]: clueId}`）/
> dailyReward / socialReward / clueReceiveCount / infoShare，线索 `{id, type, number, uid, name, nickNum, chars, inUse,
> ts = now + expiredDays×86400}`，id 随机段由 `(uid, now, 库存)` splitmix64 确定性推出（重放逐字一致）；写入只对变化的
> MEETING 字段做叶子级 `set_value`（官方槽位带 20 件 diySolution 家具，整对象会污染 delta）。getDailyClue 在 dailyReward 非空 /
> 无进驻干员 / ownStock 满时 no-op，否则入库存 + dailyReward + socialPoint+20 + hasClues=1；sendClue 从 ownStock 移入
> receiveStock（uid 改接收方、ts 重置、+20）；receiveClueToStock 移回 ownStock 并按当日计次发 15/10/5；上板只写
> `board[type]=id` 与 `inUse=1`（线索仍留在 ownStock）、取回只清 board 与 inUse；删除自有线索 +5 并清 board 孤儿；
> getClueBox 先清理过期（无 ts 补 ts、`ts ≤ now` 删除并清上板索引、再清 board 孤儿）后返回 ownStock+receiveStock；
> getMeetingroomReward 把 socialReward.daily+search 一次性入账并清零、infoShare.reward=0，响应
> `{rewards:[{id/type:"SOCIAL_PT", count}], playerDataDelta}`。11 个端点共用 WAL op OP_CLUE=27（payload 带 op 与参数），
> 重放按 op 调同一规则函数。getClueFriendList / getInfoShareReward / 访客与留言板社交端点依赖好友系统，留待社交切片。
> 第三十九切片基建编辑与干员互动：gainIntimacy（202）、gainAllIntimacy（202）、gainAssistIntimacy（202）、
> confirmPrivateDormIntimacy（200）、getAssistReport（200）、getThumbnailUrl（200）、upgradeDiyLevel（202）、
> changeStrategy（200）、changeSaleSolution（202）、deleteOrder（202）、workshopDecomposition（202）分别在
> `crates/dtnext-rules/src/intimacy.rs` / `furniture.rs` / `diy.rs` 与 `trading.rs` 的追加段：
> 信赖增量 `max(round(BasicFavorPerDay / 60), 1)`（内容包 `building_data`，官方 720 → 12）同时写
> `troop.chars[inst].favorPoint` 与 `troop.charGroup[charId].favorPoint`、不封顶（与参考实现一致，可以超过
> `favor_table.MaxFavor`）；gainAllIntimacy 扫在岗槽位与 `building.assist` 去重，响应 `{normal, assist,
> privateRelated:0}`（privateRelated 的宿舍互动由客户端驱动，服务端恒 0）；confirmPrivateDormIntimacy 直接抬到
> `favor_table.MaxFavor`（官方 25570）；getAssistReport 返回 4 条空报告（ts 向前 0/-1/-2/-4 天）、getThumbnailUrl
> 返回空 url 列表（缩略图生成属客户端本地能力）。upgradeDiyLevel 只把 `event.building` 刷到下一个 04:00/16:00
> 边界（参考实现不扣费；随后的 building/sync tick 会按「最近完成时刻」重算该字段，因此刷新后可能立刻被收敛，
> 属既有 tick 语义而非回退）。changeStrategy 直写 `rooms.TRADING[slot].strategy`、changeSaleSolution 写
> `strategy` 与 `stockLimit`（`O_DIAMOND` 需站级 ≥ `TradingStrategyUnlockLevel`=3，不足时忽略策略但仍写库存上限）、
> deleteOrder 按 `instId` 从 `stock` 过滤。家具分解读 `building_data.CustomData.Furnitures`（2918 条：Comfort /
> ProcessedProductId / ProcessedProductCount）一次性建成 `FurnitureIndex`，扣除 `count -= times`（不足或缺失 no-op）
> 后按 `ProcessedProductId ?? "30012"` × `ProcessedProductCount ?? 2` × times 入 inventory。
> **语义变更**：`accrue_trading` 不再每个 tick 用站级 `order_limit(level)` 重写 `stockLimit`（否则
> changeSaleSolution 写入的 solutionCount 会被下一次 sync 抹掉），改为 `stored_limit.min(order_limit(level)).max(1)`
> 的上限保护，库存上限的所有权归 changeSaleSolution。9 个写端点各占一个 WAL op（OP_GAIN_INTIMACY=28 …
> OP_WORKSHOP_DECOMPOSITION=36），gainAllIntimacy 重放按 `BasicFavorPerDay` 重算、confirm 把 `maxFavor` 记进
> payload（跨内容包重放一致），getAssistReport / getThumbnailUrl 只读不写 WAL。
> 第四十切片自定义方案 / 预设队列 / 家具锁定 / 无人机加速：`changeDiySolution`（**200**）按 `roomSlots[slot].roomId`
> 找房间（slot_36 是会客室 → 只写 `rooms.MEETING[slot].diySolution`，不重算 comfort），写 `diySolution` 并用
> `FurnitureIndex::solution_comfort`（墙纸/地板/carpet[].id/other[].id）重算 `comfort`；`saveDiyPresetSolution`（202）
> key = `name ?? String(solutionId)`，家具 id 必须命中 `building_data.CustomData.Furnitures`（未知家具 no-op 不落键），
> 清洗后只留 `{wallPaper,floor,carpet?,other?}` 且摆放项 `coordinate` 只保留 `{x,y}`（客户端会带 `dir`）；
> `changePresetName`（202）写私服扩展元数据 `building.presetQueues[slotId].name`；`editLockQueue`（202）CS 形态
> `{lockPos:{slotId:int[]}}` 写 `rooms.DORMITORY[slot].lockQueue`，旧形态 `{slotId,locked}` 写
> `presetQueues[slot].locked`，未知槽位一律 fail-closed（空 delta）。`presetQueues` 缺失时必须**整体读改写**建表：
> `PlayerState::set_value` 会把非整数 JSON 落成 Raw 字节叶子，先写空对象再写子路径会命中 `hits a non-object`。
> `accelerateSolution`（202）在 `crates/dtnext-rules/src/manufacture.rs`：制造结算从 `accrue_manufacture` 拆出
> `accrue_manufacture_with(&formula)` 供加速路径复用；`cost>0` 时 1 架无人机 = 180 秒 → 进度
> `cost × 180 × (1 + buff.speed)`，按 `CostPoint` 折算产出并受 `remainSolutionCnt` 限制（不足则不扣不写）；
> cost 缺省 → 立即完成 1 个方案、无人机消耗 `max(1, ceil(costPoint / max(1, 180×(1+speed))))`、写
> `completeWorkTime=now`。契约 `contract-gen` 新增字段类型 `json` / `bool`（`serde_json::Value` / `bool`，accessor
> `json`/`required_json`/`bool`/`required_bool`，`bool` 接受 true/false 与 0/1；这两类不支持 value 校验）。5 个写端点各占
> 一个 WAL op（OP_CHANGE_PRESET_NAME=37 … OP_ACCELERATE_SOLUTION=41）。
> 第四十一切片干员特殊化：`upgradeSpecialization`（202）与 `completeUpgradeSpecialization`（202）的规则层在
> `crates/dtnext-rules/src/specialization.rs`——档位数据读 `character_table.Characters[charId].Skills[i].SpecializeLevelUpData[L-1]`
> 的 `LvlUpTime` / `LevelUpCost`（`enum__Torappu_ItemType`，GOLD 走 `status.gold`） / `UnlockCond.Phase`。门控顺序：
> 技能 `unlock=1` → `specializeLevel<3` → `evolvePhase>=2` → `mainSkillLvl>=7` → 档位配置存在 → `phase>=UnlockCond.Phase`
> → 训练室定位（优先该干员已占的训练位，其次空位）→ 同室他人 `state=1` 拒绝 → 档位 ≤ 房间 `roomSlots[slot].level`
> → 材料足额（扣费发生在起训）→ 武道判定；任一失败 202 + 空 delta（`SpecReject` 只进日志）。起训写
> `skill.state=1/completeUpgradeTime=now+ceil(LvlUpTime/有效速度)`、`trainee{charInstId,state:1,targetSkill,processPoint:0,speed:有效速度,maxPoint:LvlUpTime}`、
> `trainer.state=1`、`lastUpdateTime`；`completeUpgradeSpecialization` 先 `accrue_training` 再要求 `trainee.state==2`
> （否则空 delta），结算 `specializeLevel+1;state=0;completeUpgradeTime=-1` 并复位 trainee/trainer 到 WAITING(3)、
> `targetSkill=-1`。`accrue_training` 只推进 `state==1` 的 TRAINING 槽位（`processPoint += elapsed × speed`），到顶写
> `state=2` 并把 `processPoint` 钉在 `maxPoint`；速度变化后按剩余点数重算 ETA。已接入 `/building/sync` tick（与被动/贸易结算同序）。武道
> （`train_spd_bd&reduceTime`）：教官未涣散 + `buff.reduceTimeBd.cnt>=3` + 目标职业匹配 `buff.targets[0]` + 目标 1 级
> → 立即完成并清 `cnt=0/activated=false/reset=true`；每次完成训练按档位加点（1/2/3 → +1/+2/+3，上限 3，对齐
> `mastery.ts::accumulateWisdom`）并写 `fulltime=true`、`activated = cnt>=3`。默认按时长训练，配置项 `specialization_time_zero` 仅供本地即时完成验证，
> WAL payload 显式记 `instant` 使重放与配置解耦。WAL 记 OP_UPGRADE_SPECIALIZATION=42 / OP_COMPLETE_UPGRADE_SPECIALIZATION=43。
> 已知取舍：训练加速（协助位 +5%、`train_spd_reduceTime` 满 5 小时 −50%、`train_spd&profession` 职业加速）未实现，
> 时长按官方 `LvlUpTime` 计，客户端只读服务端下发的 `completeUpgradeTime/maxPoint`，表现一致但训练偏慢。
> 第四十二切片社交好友（9 端点）：跨玩家关系不进玩家存档，由 reactor 侧 `SocialStore`（`crates/dtnext-net/src/social.rs`，
> `data/social.redb` 的 aux 行 `social:state`，配置项 `social_path`）持有；纯状态机在 `crates/dtnext-social`（`SocialState{players[uid]:
> PlayerSocial{friends,requests,request_log}}`）。写端点校验顺序 自己 → 已是好友 → 已有未处理申请 → 冷却
> （`requestSameFriendCd` = 14400s，拒绝一律 400 BAD_REQUEST + 文案：「不能向自己发送好友请求」「对方已是你的好友」
> 「好友请求已发送，请勿重复发送」「申请过于频繁，请 N 分钟后再试」）；`processFriendRequest` action=1 时双向登记好友
> 并清双方收件箱，返回 `friendNum`；`deleteFriend` 双向删除并清星标；
> `setFriendAlias` 只改已有好友行（非好友静默忽略）；`setStarFriendList` 覆盖式、仅好友、去重、上限
> `maxStarFriendNum`=5 并回 `newIdList`。红点走玩家状态：sendFriendRequest 对目标、processFriendRequest 在本账号
> 收件箱清空时对本账号各发一次 `SetPushFlag{key:"hasFriendRequest", value}`（WAL `OP_SET_PUSH_FLAG=44`，重放逐字写
> `pushFlags`）；好友图本身不写 WAL，由 SocialStore 直接落盘（每次 update 先改内存再 `aux_set_durable`，
> redb 文件损坏 fail-fast 拒绝启动）。读端点按请求 `idList` 逐个取名片：`social_profile`（`crates/dtnext-rules/src/social_profile.rs`）
> 只读状态拼 FriendDataWithNameCard（nickName / nickNumber（存档里可能是数字）/ level / avatar / assistCharList（引用
> 不存在的干员实例跳过）/ teamV2 / board / infoShare / nameCardStyle / medalBoard…，缺失字段给协议默认值），uid 用查询方
> 指定账号覆盖种子存档里的 status.uid；`friendAlias` 返回调用方全部好友备注、`resultIdList` 原样回显；`searchPlayer`
> envelope 为 plain 并附 `friendStatusList`（0 陌生人 / 1 已发送 / 2 好友）。非驻留账号名片回退种子基线（不物化陌生 uid，
> 避免好友列表/搜索把陌生账号全部拉进分片内存；已知限制：重启后尚未登录的玩家名片是种子基线，不含 WAL 增量），
> 模板按分片缓存一次（`ShardWorker::profile_baseline`，实测 65ms/次 → p50 0.53ms/次）。契约 60 → 69 端点
> （服务码覆盖 58 → 67，RESPONSE_COUNT 56 → 65）。
> 第四十三切片留言板（5 端点）：规则层在 `crates/dtnext-rules/src/meeting_board.rs`，全部落在会客室首槽
> （`building_data.MeetingSlotId`，真实存档 slot_36）的 `messageLeave` / `infoShare`。`getMessageBoardContent` 懒初始化
> `messageLeave{inUse:false,lastVisitTs:0,lastShowTs:0,lastUpdateSpTs:0,sp:{lastWeek,lastWeekSum,thisWeek,thisWeekSum}}` 并把
> `lastShowTs` 推进到 now，返回 `weeklyVisit=sp.thisWeek / lastWeekVisit=sp.lastWeekSum / lastWeekSpReward=sp.lastWeek`；
> `messageLeave` 必须整字段读改写（`PlayerState::set_value` 会把非整数 JSON 落成 Raw 叶子，子路径写会命中 hits a non-object）。
> `getOthersMessageBoardContent` 取 `body.uid ?? body.friendId`，空或等于自己返回空板（`lastShowTs=now`），否则向目标分片发
> `ShardRequest::MessageBoardSnapshot` 只读对方 `messageLeave`（驻留玩家读状态；非驻留回退种子模板基线，模板按分片缓存），
> delta 恒空。`confirmMessageBoardReward` 在 `sp.lastWeek>0` 时 `status.socialPoint += lastWeek`、`sp.lastWeekSum += lastWeek`、
> `sp.lastWeek=0`、`lastUpdateSpTs=now`，返回 `[{id:"SOCIAL_PT",type:"SOCIAL_PT",count:N}]`（否则 `[]`）。`startInfoShare` 先
> `accrue_char_ap`（`lastApAddTime` 必推进）再写 `infoShare{ts:now,reward:(socialReward.daily+socialReward.search>0?1:0)}`；
> `sendEmoji` 是 202 纯透传。WAL 复用 `OP_CLUE=27` 的三个 op 名（`messageBoardContent`/`confirmBoardReward`/`startInfoShare`），
> 重放走同一批 rules 函数（now=记录 ts），实测 kill -9 后逐值复原。已知差异（模块头注释记录）：`thisWeekVisitors`/
> `lastWeekVisitors`/`todayVisit` 恒为空/0（参考实现有好友访客时间线，本项目尚未记录），任务事件（`StartInfoShare`）不 emit
> （本仓库无任务系统），`sendEmoji` 不落任何表情记录（参考实现亦不落）。契约 69 → 74 端点（服务码覆盖 67 → 72，building 53 → 58，
> RESPONSE_COUNT 65 → 70）。
> 第四十四切片会客室社交读取/访客（5 端点，building 服务码至此 64/64 全覆盖）：读端点全在 reactor 侧用好友图 +
> 分片名片拼装——`getInfoShareVisitorsNum` 直接返回好友数；`getClueFriendList` 取 `{uid,nickName,nickNumber,level}`；
> `getRecentVisitors` 取 `{uid,nickName,nickNumber,secretary,secretarySkinId,level,ts}`（ts=status.registerTs，
> 私服无真实访问时间线，对齐参考实现「访客=好友列表」的口径）；`getInfoShareReward` 在返回
> `{list: VisitorInfo[]}`（alias 恒 null、avatar=ASSISTANT 形态 `id:"<secretary>#1"`）之外推进状态：
> `accrue_char_ap` → `infoShare{ts:now, reward:(daily+search>0?1:0)}` → 主动信用
> `socialReward.search = min(search + 好友数 × friendSlotInc, creditInitiativeLimit)`，`friendSlotInc` 读
> `building_data.MeetingData.Phases[roomSlot.level-1]`（缺省 CreditGuaranteed）；该端点只回 delta 内层片段，由
> reactor 拼 list + delta 成完整响应。`visitBuilding`（202）只对真实好友计次（自访/陌生 uid/空直接空 delta），
> 访问方 `status.socialPoint += visitorBonus`（内容包 30），并用服务端扩展字段
> `visitCreditDay/visitCreditCount/visitCreditIds` 做「每日 10 次 + 同一好友每日 1 次」限次（dayKey=floor(now/86400)，
> 跨日重置）；WAL `OP_VISIT_BUILDING=45`（payload `{friendId}`，重放用记录 ts 保证跨日确定性），
> getInfoShareReward 复用 `OP_CLUE=27` 的新 op `infoShareReward{friendCount}`。已知取舍：任务事件（VisitBuilding /
> StartInfoShare）仍不 emit（无任务系统）；访客仍是「好友列表」而非真实访问记录，`thisWeekVisitors/lastWeekVisitors/todayVisit`
> 维持空/0。契约 74 → 79 端点（服务码覆盖 72 → 78，building 64/64，RESPONSE_COUNT 70 → 75）。
> building 的 64 个 POST 服务码与 social 的 13 个服务码均已全部实现；后续是社交扩展（好友上限/红点推送面）、
> 事件驱动缓存失效、任务系统事件。

> 第四十五切片（性能，building/sync 每 tick 深拷贝消除）：实时口径下 tick 的最大固定成本原是对大分区的整对象深拷贝——
> `accrue_char_ap` 克隆 `building.chars`（真实存档 312 人 / 76,769B，1.2-1.8ms）、`accrue_favor` 逐人克隆
> `building.chars`/`troop.chars`/`charGroup`（0.5-1.5ms）、`building::tick` 克隆 `building.rooms`（32,412B，0.3-0.5ms）。
> 改为 `PlayerState::object_keys` 取键 + 标量叶子读写后，剖面 tick 2.9-5.6ms → **约 1.5ms**（被动结算 0.5-1.6ms、
> 房间倒计时 0.02-0.115ms）；冻结门槛不变（46,573 rps、buildingSync p99 3.32ms），实时 1000 req/s 混合负载
> buildingSync p50 4.59→3.06ms、p99 33.44→22.30ms（−33%）。等价性用旧/新二进制对拍（3 个冻结时刻 × 2 次调用 +
> 两次 tick 的 WAL 重放，响应逐字段一致）。注意 `accrue_trading` 把 `next` 整体写回会塌成 `Val::Raw` 字节叶子，
> tick 内必须整体克隆这个小对象再读 `maxPoint/processPoint/speed`。
> 剩余优化：按分区缓存编码结果 + 事件驱动失效（`event.building` 每秒变化导致 (ts, version) 缓存每秒失效）。
> 第四十六切片社交剩余 4 端点（social 服务码至此 **13/13** 全覆盖）：`getSortListInfo` 的拼装在 reactor 侧完成——
> type 0 以 `SocialStore.players` 的键集合作候选，`social_profiles` 批量取名片后按 `nickName`+`nickNumber` 精确匹配，
> 每项只回 `uid`+`level`；type 1 按请求 `sortKeyList` 裁剪好友名片（uid 必带，缺键静默跳过）；type 2 回待处理申请者
> 完整名片；响应末附调用方 `starFriendList`。三个写端点走分片 rules：`setAssistCharList` 校验
> `troop.chars` 存在（未知 400）后整段写 `social.assistCharList`；`setCardShowMedal` 校验
> EMPTY/CUSTOM/TEMPLATE，TEMPLATE 从内容包 `medal_table.MedalTypeData[activityMedal|rogueMedal|""]` 的
> `GroupData[templateGroup].MedalId` 取模板勋章、按 `MedalList[].AdvancedMedal` 展开进阶章、再用玩家
> `medal.medals` 过滤，整对象写 `social.medalBoard`；`receiveSocialPoint` 在 `yesterdayReward.canReceive=1` 时把
> `assistAmount+comfortAmount` 计入 `status.socialPoint` 并清零三项（否则空增量）。WAL
> `OP_SET_ASSIST_CHAR_LIST=46` / `OP_SET_CARD_SHOW_MEDAL=47` / `OP_RECEIVE_SOCIAL_POINT=48`；契约 79 → 83 端点
> （服务码覆盖 78 → 82，social 13/13，RESPONSE_COUNT 75 → 79）。已知取舍：type 0 的搜索候选限于已登记账号
> （SocialStore 里出现过的 uid），不是全服账号库；重放仍是懒物化——非驻留账号的只读名片走种子基线，目标账号被
> 写请求物化后才体现其 WAL 写入（与 42-45 切片一致）。

> 第四十七切片（user 域基础端点，user 服务码 1 → **9/23**）：`changeSecretary` 从 `troop.chars[charInstId]`
> 取 charId 写 `status.secretary`/`secretarySkinId`（实例不存在静默 no-op），`changeAvatar` 用内容包
> `display_meta_table.PlayerAvatarData.AvatarList` 校验 AvatarId（未知 400）后整体写 `status.avatar`，
> `changeResume` 直接写 `status.resume`；`bindNickName` 用参考实现的四段判定（0 通过 / 1 空或 >16 /
> 2 特殊字符 / 3 敏感词 admin·ban·banned·forbidden·root），只有 0 才写；`useRenameCard` 先按
> `check_use_item` 消耗 1 张改名卡再写昵称；`buyAp` 每日额度（`buyApRemainTimes`，缺省 10，日界按
> `lastRefreshTs` 惰性重置）扣 `ApBuyCost` 至纯源石、发 `OneDiamondAp` AP，额度耗尽回 `result:1`；
> `exchangeDiamondShard` 按 `DiamondToShdRate`（内容包 180）把至纯源石换成碎片，余额不足回
> `{result:1,errMsg}` 且不改状态；`useItems` 对 `items[]` 做整批 `check_use_item` 预检再逐项 `use_item`，
> 回礼包产物 `items`。规则层新增 `crates/dtnext-rules/src/user_profile.rs`；`item.rs` 拆分出
> `check_use_item`/`item_meta`/`grant_ap`，其中 `grant_ap` 先按 `lastApAddTime` 做自然恢复（封顶 maxAp）
> 再叠加物品量——**物品 AP 不再按 maxAp 封顶**（参考实现语义），修正真实存档 ap=853 > maxAp=178 时
> AP 补给 0 发放的偏差；`/user/useItem` 同样受益。WAL `OP_CHANGE_SECRETARY=49` … `OP_USE_ITEMS=56`；
> 契约 83 → 91 端点（服务码覆盖 82 → 90，user 1 → 9/23，RESPONSE_COUNT 79 → 87）。已知取舍：
> 每日刷新只实现了 buyAp 额度这一项（其它 dailyRefresh 内容未做）；头像只校验 AvatarList 的 id、
> 不校验 type；改名卡不校验昵称内容（与参考一致）；SDK 会话类端点（auth/login/register/sms/phone/
> idcard/agreement）本地私服不需要，保持未实现。

> 第四十九切片（任务域 6 个端点，mission 服务码 **6/6**）：结算语义按存档而不是内存列表——
> `mission.missions[type][missionId]` 必须存在、`progress[]` 每项 `value>=target`、`confirmed` 未置位，才写
> `state=3`/`confirmed=1`；DAILY/WEEKLY 先把 `MissionData.PeriodicalPoint` 加到 `missionRewards.dailyPoint/weeklyPoint`，
> 再遍历存档里该类型的 `missionRewards.rewards[type]`，只兑换「未领（=0）+ 属当前生效奖励组 + 点数够」的周期奖励
> （`PeriodicalRewards`/`WeeklyRewards` 的 `PeriodicalPointCost`，扣点、置 1、发奖励）；其它类型直接发任务 `Rewards`。
> 当前生效组：daily 用 `DailyMissionPeriodInfo.PeriodList[]` 按 `weekday=(now/86400+3)%7+1` 命中时间窗取 `RewardGroupId`；
> weekly 取 `WeeklyRewards` 里 `BeginTime<=now<=EndTime` 且 GroupId 字典序最小者。任务组：`missionGroups[gid]` 已 1 → no-op；
> 组内 mission 全部 `state>=3` 才发组奖励并置 1。兑换端点同理（已领/点数不足/未知 id → 空增量）。奖励发放新增
> `crates/dtnext-rules/src/grant.rs`：status 货币（GOLD→`status.gold`、TKT_GACCHA→`gachaTicket` 等）、`AP_GAMEPLAY` 走
> `grant_ap`、`FURN` 写 `building.furniture[id].count`+`solution.furnitureTs[id]`、`CHAR_SKIN` 写
> `skin.characterSkins/skinTs`、consumable 型写 `consumable[id][""].count`、其它写 `inventory`，并按 `type|id` 合并回包
> `items`；**CHAR 奖励需要角色域（charBuild 未实现），本切片 fail-closed 跳过并 warn**。WAL `OP_CONFIRM_MISSION=57` /
> `OP_CONFIRM_MISSION_LIST=58` / `OP_AUTO_CONFIRM_MISSIONS=59` / `OP_CONFIRM_MISSION_GROUP=60` /
> `OP_CONFIRM_MULTI_GROUP_MISSION_LIST=61` / `OP_EXCHANGE_MISSION_REWARDS=62`（重放用记录 ts 重算奖励组）。契约 91 → 97 端点
> （服务码覆盖 90 → 96、mission 6/6，`RESPONSE_COUNT` 87 → 93）。已知取舍：日常/周常任务进度仍直接读存档（无事件驱动
> 推进）；`MissionGroup.PreMissionGroup` 领取时不校验（参考实现同样只在任务面校验）；任务表外的 `OPENSERVER` 桶按未知
> 任务 no-op。

> 第五十切片（charBuild 基础养成 10 端点 + `/char/changeMarkStar`，charBuild **10/24**、char 1/1）：纯状态写入面——
> `setDefaultSkill`（-1 或已解锁技能下标）/`upgradeSkill`（从当前档到目标档逐档累计 `AllSkillLvlup[].LvlUpCost`，材料不足或超
> `skills` 上限拒绝）/`changeCharSkin`（默认皮免持有、`#2` 精英皮需 evolvePhase≥2、其余需在 `skin.characterSkins`；皮肤必须
> 属于该干员）/`changeCharTemplate`（模板须在 `CharPatchTable.Infos[charId].TmplIds`；首次切换按基础形态复制
> `{skinId,defaultSkillIndex,skills,currentEquip,equip}`；空串或自身 charId 切回基础形态，写 `currentTmpl=null` 代替参考实现的
> 删键，状态层无 remove API）/`changeSkinSpState`/`boostPotential`（道具白名单 = PotentialItemId/ClassicPotentialItemId/
> ActivityPotentialItemId + VOUCHER_FULL_POTENTIAL，`targetRank.clamp(current+1, MaxPotentialLevel)` 后扣 1 件）/
> `setCharVoiceLan`/`batchSetCharVoiceLan`/`lockChar`/`sellChar`（2.7 客户端无 locked 字段、官方已下架出售，只校验实例存在）
> + `changeMarkStar`（请求键 `set`，兼容 `chrIdDict`）。规则层新增 `crates/dtnext-rules/src/char_ops.rs`；WAL
> `OP_SET_DEFAULT_SKILL=63` … `OP_CHANGE_MARK_STAR=71`（lock/sell 无写入不记 WAL）。契约 97 → **108** 端点（服务码覆盖
> 96 → **107**、charBuild 10/24、char 1/1，`RESPONSE_COUNT` 93 → 104）。已知取舍：`lockChar` 不落任何字段（客户端不读）；
> `boostPotential` 一次可跳到 max（与参考一致）；`currentTmpl` 用 null 代替缺键；`changeCharSkin` 遇到未知皮肤/跨干员回空增量
> （参考实现抛 400，客户端正常流程不会触发）。
> 第五十一切片把 charBuild 的养成进阶 5 个服务码落地（charBuild **15/24**、服务码覆盖 107 → **112/348**）：
> `upgradeChar`（经验卡按 `ExpItems[].GainExp` 折算，先校验库存与金币再一次性扣；满级也消耗经验卡并清 exp；升级用
> `gamedata_const.CharacterExpMap[phase][level-1]` 与 `CharacterUpgradeCostMap[phase][level-1]` 推进到 `Phases[phase].MaxLevel`）
> / `evolveChar`（dest>current、`Phases[dest]` 存在、当前阶段满级、`EvolveCost` + `EvolveGoldCost[rarity][dest-1]` 足额；成功后
> phase=dest、level=1、exp=0、dest≥2 写 `skin=<charId>#2`）/ `evolveCharUseItem` / `upgradeCharLevelMaxUseItem`
> / `upgradeSpecializedSkillUseItem`（券家族前缀 + 尾位稀有度匹配；专精券要求该技能 `unlock==1`，成功后
> `specializeLevel=3`/`state=0`/`completeUpgradeTime=-1`）。升级与精英化后按 `char-skills.ts` 的
> reconcileCharSkills/reconcileCharEquips 语义重建技能解锁与模组槽（技能按 `Skills[].phase` 校正 unlock、补齐并重排，
> 校正 defaultSkillIndex；模组补 `{hide,locked,level}`、精二后按 `ShowEvolvePhase` 解锁并把 currentEquip 指向首个已解锁；
> 阿米娅整条跳过模组校正）。规则层新增 `crates/dtnext-rules/src/char_growth.rs`，内容包读取新增嵌套 
> `List<int>` 支持（`crates/dtnext-data/src/record.rs` 的 `int_lists()`：官方 FBO 把 `List<int>` 展开成只含一个
> 向量字段的子表，内层 soffset 为负、vtable 在子表之后）。WAL `OP_UPGRADE_CHAR=72` … `OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM=76`；
> 契约 108 → **113** 端点（`RESPONSE_COUNT` 104 → 109）。已知取舍：模组 ItemCost 是嵌套容器暂不可读，因此只做槽位
> reconcile、不实现模组升级扣费；`getSpCharMissionReward` 的 `char_meta_table.SpCharMissions` 也是嵌套结构，暂缓；
> 经验卡按 id 聚合、先整批校验再扣，部分失败不留半成品状态。
> 第五十二切片补上 charBuild 的模组 3 个服务码（charBuild **18/24**、服务码覆盖 112 → **115/348**）：
> `setEquipment`（模块 `CharId` 必须属于该干员或模板；`templateId` 非空时复制基础形态 `{skinId,defaultSkillIndex,skills,currentEquip,equip}`
> 到模板补丁；条目缺省 `{hide:1,locked:1,level:1}`，`locked!=0` 拒绝；成功后只写 `currentEquip`）/
> `unlockEquipment`（条件 = `unlockEvolvePhase` 阶段、`unlockLevel` 等级、`unlockFavors["1"]` 信赖（缺省不要求），
> `missionList` 非空时还要求 `equipment.missions[id].value>=target`（`target<=0` 视为未完成）；扣 `itemCost[1]` 后
> `hide=0,locked=0`，响应带 `result`（0 成功、1 缺参））/ `upgradeEquipment`（未解锁拒绝；`targetLevel` 必须大于当前且
> `<=maxLevel`（`itemCost` 最大键），按 `unlockFavors[targetLevel]` 校验信赖，材料为 `itemCost[old+1..=target]` 逐档累加）。
> 规则层新增 `crates/dtnext-rules/src/equip.rs`；模组数据未扩展 reader：`ItemCost`（`vec:dict__int__list_clz_Torappu_ItemBundle`）
> 与 `UnlockFavors` 被 schema 解析成 `Kind::VecTable`（Key/Value 子表），`record.list()` + `.i64("Key")`/`.list("Value")`
> 即可读取。WAL `OP_SET_EQUIPMENT=77` / `OP_UNLOCK_EQUIPMENT=78` / `OP_UPGRADE_EQUIPMENT=79`；契约 113 → **116** 端点
> （`RESPONSE_COUNT` 109 → 112）。已知取舍：未实现模组任务模板播种（`equipment.missions` 缺失时视为未完成）；
> 模板补丁沿用第五十切片的「整体读改写 tmpl」路径、不删键。
> 第五十三切片补上主页/设置/界面配置/在线心跳 10 个服务码（服务码覆盖 115 → **125/348**）：
> `/homeTheme/change` 与 `/background/setBackground` 校验 `display_meta_table.HomeBackgroundData` 的
> `HomeBgDataList[].BgId` / `ThemeList[].Id`（未知 → 400），写 `homeTheme.selected` / `background.selected`；
> `/setting/perf/setLowPower` 只接受 0/1（契约 `check{min,max}` 生成 400），写 `setting.perf.lowPower`；
> `/npcAudio/changeLan` 未知干员回 200 `{result:1}` 空增量，语种必须命中客户端白名单
> （NONE/JP/CN_MANDARIN/EN/KR/CN_TOPOLECT/LINKAGE/ITA/GER/RUS/FRE/SPA），写 `npcAudio[id].npcShowAudioInfoFlag`。
> `/charRotation/*` 四个端点按 `char-rotation-manager.ts`：`setCurrent` 同步 current/background.selected/homeTheme.selected/
> secretarySkinId/secretary（秘书优先 `troop.chars[profileInst].charId`，缺失按 profile 的 `#` 前缀回退）；
> `createPreset` 取数值最大预设 id +1 写默认预设（不动 current、回 `instId`）；`deletePreset` 缺键也成功；
> `updatePreset` 未知预设 400，data 字段逐个覆盖并同步全局选中项（兼容 `secretarySkinId`/`secretaryCharInstId`）。
> `/online/v1/ping`、`/online/v1/loginout` 是固定 body 的 stub（plain envelope、无 delta，响应由 net 手拼）。
> 状态层：`PlayerState` 没有 remove API 且整对象写回会把分区落成 Raw，所以预设增删改统一「整分区读 → 改 Map → 整分区写回」；
> selected/secretary 等仍写标量叶子。规则层新增 `crates/dtnext-rules/src/home.rs` 与 `char_rotation.rs`；
> WAL `OP_SET_HOME_THEME=80` … `OP_CHAR_ROTATION_UPDATE_PRESET=87`；契约 116 → **126** 端点（`RESPONSE_COUNT` 112 → 120）。
> 已知取舍：不触发设置类任务事件；`npcAudio` 缺条目时只补 `npcShowAudioInfoFlag`（2.7 客户端已无 `voiceLan` 字段）。
> 第五十四切片补上邮件 5 个服务码（mail **5/5**、服务码覆盖 125 → **130/348**）：
> `/mail/getMetaInfoList`（plain envelope：客户端响应类没有 PlayerDeltaResponse 基类，响应体手拼 `{"result":[MailMetaInfo]}`）、
> `/mail/listMailBox`、`/mail/receiveMail`、`/mail/receiveAllMail`、`/mail/removeAllReceivedMail`。
> 邮件库按玩家归属：存进**玩家所属分片**的 `state.redb` aux 表——`mail:<uid>` 一行存该账号邮件 JSON 数组，`mail:seq` 记
> mailId 计数器（多分片各自独立，单账号内唯一）。字段形状对齐 `Torappu.ListMailBoxResponse.MailItem`——`mailId/type/uid/items[{type,id,count}]/from/subject/content/
> createAt/expireAt/receiveAt/state/style{route,banner}/collectionId`；线上 `type` 是数字枚举（FROM_PERSON=0/FROM_SYSTEM=1/SURVEY=2，
> `style.route` 同理），附件 `MailReward.type` 是字符串枚举；元信息 `MailMetaInfo` 用 `createAt`（客户端类字段名 `createTime`）。
> aux 写走 `Store::aux_set_durable`（Immediate fsync）——aux 行没有 WAL 重放兜底。配置 `mail_path` 只作旧 `data/mails.json`
> 的一次性导入来源（导入后置 `mail:imported`，之后不读写）；种子模板（`{"mails":[...]}`，含 `expireDays` 或绝对 `expireAt`）在启动时由 `mail_seed_file`
> 一次性导入配置库 `mail/seed.json`，分片从配置库读取，账号**首次访问邮箱**时写入种子邮件（已存在账号不重复发）——等价于参考实现里运营侧 `sendMail` 的静态版本。
> 领取是两阶段：分片先把 `receiveAt/state` 写入 aux 行（durable），再把附件串成 `MailGrantItems` 入账，由既有
> `rules::grant_rewards` 发放（GOLD/DIAMOND/MATERIAL/FURN/CHAR_SKIN/consumable/AP…），WAL `OP_GRANT_MAIL_ITEMS=88`
> 记录实际附件（`{items:[{type,id,count}]}`）以便重放；入账失败或分片出错时用 `revert_claim` 复位标记。
> 过期判定只对 `0 < expireAt <= now` 生效；`removeAllReceivedMail` 仅删请求命中的邮件，
> 且**未领取但仍有附件**的邮件保留。契约 126 → **131** 端点（`RESPONSE_COUNT` 120 → 125）。
> 已知取舍：领取两阶段的极端崩溃窗口（标记已 durable、发放未落盘）仍可能丢一封邮件的附件；
> `mailCollection/getList`（收藏品归档）未实现。

> 第五十五切片做 building/sync tick 的常数因子优化（服务码/端点不变）。剖析（instrumented release、实时 1Hz）：tick 0.6-1.2ms
> （AP 240-300µs、信赖收集 40µs + 循环 95µs）、building 整分区编码 218-430µs、tail 70-200µs、gzip 370-620µs。
> 状态层新增 `Val::Float(f64)`（`from_json` 对非整数 `Number` 落 Float 而非 Raw，`write_f64` 与旧 `serde_json` 输出逐字节一致），
> `get_f64` 直接走 `f64_at`（不再构造 `Value`），新增 `set_f64`/`Obj::{leaf_f64,set_leaf_f64,leaf_str,entries_mut}`、
> `encoded_eq` 零分配快路径；`PlayerState::advance_char_ap`/`favor_stamp`/`add_favor_point` 把「逐人克隆对象再读改写」
> 换成一次遍历 `entries_mut`；`building::tick` 把 `mark_partition_whole("building")` 提到函数开头，tick 内约 800 次
> 逐标量写入不再记录脏路径。效果：AP 阶段 240-300 → **71-90µs（约 3.5×）**；与旧二进制对拍（3 个冻结时刻 × 8 个响应，
> 含 kill -9 后 WAL 重放）**24/24 逐字节一致**；实时 buildingSync p50 1.66→**1.35ms**、p99 17.49→**15.02ms**，
> 冻结混合 49,843→**52,765 rps**。已知取舍：信任分片内 tick 一定会重建整个 building 分区（所以开头就标 whole），
> 其它调用方（如重放）若只想局部标脏需自行 `mark_partition_whole`；编码子树缓存仍未做。

> 第五十六切片把响应 gzip 后端从 miniz_oxide 换成 zlib-rs（`flate2` 的 `zlib-rs` feature，压缩级别仍是 level 1），
> 并把输出缓冲容量改成 `input/6 + 64`（实测压缩比 1:6.4，避免输出扩容拷贝）。服务内 gzip 阶段 p50 408.6 → **260.4µs**、
> min 298.6 → 202.0µs（约 1.5×），压缩后字节 +5.7%（building/sync 28.1 → 29.7KB、syncData 216 → 232KB）。
> 压缩比与 CPU 的取舍可用级别调节：zlib-rs L2 是 24,587B / 278µs（更小 12%、慢约 110µs），当前选 L1 以 CPU 优先。
> HTTP 层验证：`/building/sync` 与 `/account/syncData` 的 gzip 响应经 zlib `gunzip` 后与 identity 逐字节一致。

> 第五十七切片补任务域（quest 9/13）。规则层新增 `quest.rs`：编队（`squadFormation`/`changeSquadName`，实例存在性校验、
> 槽位归一化为 `{charInstId,skillIndex,currentEquip}`）、关卡存在性（`StageTable.Stages`，fail-closed）、隐藏关
> （`dungeon.hideStages[id].unlock=1`）、剧情首通（state=3 + `SixStarDisplayRewardList`，缺字段回退 DIAMOND 4002×1，
> 已通关幂等不发奖）、牛关（`S_extraInfo[0].Rewards`，物品类型以 ItemTable 为准，任一缺定义整批拒发且不写已领标记）、
> 主线节点（`zone_table.ZoneRecordGroupedData`：bind 关卡全部 state≥1 且至少一条在请求集合才发 `RecordReward` 并写
> `mainline.record[recordId]=1`）、主线缓存（发 `mainline.cache` 后置 `[]`）。参考实现里 `unlockStageFog` 是 no-op，本实现同口径。
> getAssistList 走「好友 → 其它已登记账号 → 自己」候选队列（上限 20），按名片 `assistCharList` 取首个匹配职业的干员、
> charId 去重、最多 6 条；职业查询是新的只读分片请求 `QuestCharProfessions`（内容包静态数据，不物化玩家）。
> WAL 新增 7 个可重放 op（`OP_SQUAD_FORMATION=89` … `OP_GET_MAINLINE_RECORD_REWARDS=95`）；`unlockStageFog` 不写 WAL。
> 不做 `battleStart`/`battleFinish`（无战斗内核）与 `saveBattleReplay`/`getBattleReplay`（依赖 `battleStart` 的账号侧战斗登记）。
> 已知取舍：剧情首通的解锁链 `scanUnlockChain` 未实现（`unlockStages` 恒空）；`getAssistList` 的洗牌与
> `starFriendAssistList/allowAskTs` 不下发；新关卡必须逐叶子写（`set_value(Value::Object)` 会落成 Raw 叶子，
> 之后按嵌套路径读取会失败）。契约 131 → **140** 端点（`RESPONSE_COUNT` 124 → 133）。

> 第五十八切片补保险库 / 勋章 / 名片 / 签到 / 团队收集（reslock **4/4**、medal **2/2**、businessCard **2/2**、user **11/23**）。
> 规则层新增 4 个模块：`reslock.rs` 按 `item_table.Items.CanReslock` 校验资格，inventory 与
> `consumable[itemId][instId].count` 双侧移入/移出（移出不再校验资格，计数归零保留条目；consumable 计数
> 只写标量叶子，避免整桶 Raw 叶子破坏后续 grant）；`medal.rs` 的 `rewardMedal` 四重判定（未获得 / 已领
> `rts != -1` / 未完成（`fts<=0 && val[0][0] < val[0][1]`）/ 奖励组不存在）后发奖并写 `rts=now`，
> `setCustomData` 把布局归一化为 `{layout:[{id,pos:[number...]}]}`（字符串先 JSON.parse，非法项丢弃），
> index 缺省 `"1"` 且限定 1..999；`business_card.rs` 以 `display_meta_table.NameCardV2Data` 的
> SkinData / RemovableModuleData ∪ FixedModuleData 为白名单，flag 1/2/4 分别写 `componentOrder` /
> `skin.selected` / `misc`，客户端在非对应模式显式传 null 时形状不符→不写（不报 422），未知 id 回 400。
> `checkin.rs`：「刷新靠事件总线」在本地没有事件系统，改为请求时惰性刷新——存档新增 
> `checkInRefreshDay`（day key = `(now+4*3600)/86400`，官方 UTC+8 04:00 日界）：首次见只记日期，
> 换日且 `canCheckIn != 1` 时置 1 且 `checkInRewardIndex += 1`；月组按 `SignStartTime/SignEndTime` 命中，
> 月卡窗口（`status.monthlySubscriptionStartTime/EndTime` 覆盖 now）追发 `MonthlySubItem[currentMonthlySubId]` 的
> 对应档位。团队收集按 `handbook_info_table.TeamMissionList[rewardId]` 的 PowerId/FavorPoint，统计
> `troop.chars` 按 charId 去重的最大信赖（干员 `MainPower` 的 NationId/GroupId/TeamId 匹配势力），
> 达标才写 `collectionReward.team[rewardId]=1` 并入账。
> 已知取舍：签到懒刷新依赖请求触发，玩家整日不登录时不会提前翻页（下次登录首次请求补齐）；月卡订阅的
> `MonthlySubItem` 只取 index 1（长度不足取 0），未实现多档叠加；团队收集不处理「势力未开放」。
> 契约 140 → **150** 端点（`RESPONSE_COUNT` 133 → 143），WAL 新增 
> `OP_RESLOCK=96` … `OP_TEAM_COLLECTION_REWARD=101` 六个可重放 op。
>
> **第一百零五切片（签到月卡订阅奖励 + 改名卡昵称校验，session DEV #4/#5）**
>
> 签到响应里的 `subscriptionRewards` 原先恒空：本仓把内容包的 `MonthlySubItem` 当成「记录表 + Value 字段」用
> `package.record(...)` 读，而它实际是 `dict<string, list<MonthlyDailyBonusGroup>>`——容器类
> `clz_Torappu_MonthlyDailyBonusGroup`、值类型 `dict__string__list_clz_Torappu_MonthlyDailyBonusGroup`，主键索引的 offset 指向
> **值向量的长度字段位置**，不是记录表也不是字段 soffset，所以 `has("Value")/has("Items")` 全 false。
> 数据层因此新增 `List::from_vector(buf, vec_pos, class, schema)` + `Package::record_list(table, field, key)`（读 containers meta 的 class、
> 索引 offset、再按类 schema 解一组结构体）；`checkin.rs` 用它取 `CurrentMonthlySubId`（`mCard_1`）的档位列表，按
> `StartTime<=now<=EndTime` 选当前档（`mCard_1_2`：4003×200 + `ap_supply_lt_80`×1），都不覆盖则回退最后一档，再 `list("Items")` 发奖。
>
> 改名卡语义按客户端 wire 与参考实现的 `CheckNickName` 修：先校验物品类型（`RENAMING_CARD`/`RENAMING_CARD_2` 白名单，复用
> `item::item_meta`），再 `evaluate_nick_name`；结果码非 0 时直接回 `{result}` 且**不写任何状态**（不扣卡、不改昵称），
> 通过后才 `use_item` 扣 1 张并写 `status.nickName`——与 `bindNickName` 判定同源，避免「昵称非法但卡被扣、还回成功」。
>
> 已验证（真实存档种子 + 冻结 1762500000）：40 项断言全绿——A 9（档位/奖励/delta/同日二次空）、B 10（三类非法昵称码 2/1/3 且不动卡、
> 非改名卡 400、合法昵称 result0 + 卡 0、无卡 400）、C 6（kill -9 重启不重复消耗/不发钱）、D 3（月卡过期对照组订阅奖励为空）。
> 延迟 checkIn 0.54/2.61ms、useRenameCard(非法) 0.46/0.61ms。取舍：一次只取覆盖 now 的单档；昵称判定顺序与参考实现一致
> （后者覆盖前者：超长且含特殊字符 → 2）。

> 第五十九切片补剧情回顾（storyreview **5/5**）与剧情推进（story **1/1**）。组 key 推导沿用参考实现 `_groupKeyOf`：
> storyId 本身是组 key → 最长 `groupKey_` 前缀 → 首段兜底（含 `min` 不含 `mini` 时补成 `mini`）。
> `readStory` 组内 story `rc += 1` 并把新值放进响应 `readCount`（参考实现省略该字段）；`unlockStoryByCoin` 组存在且
> story 未解锁时推入 `{id,uts:now,rc:0}` 并扣 1 个 `STORY_REVIEW_COIN`（余额不足 400）；`rewardGroup` 以
> `rts > 0` 判定已领取（参考实现的 `if (group.rts)` 会把默认值 `-1` 当真值，属真值判断 bug，本实现按语义意图取正数），
> 领取写 `rts=now` 并发 `story_review_table.StoryReviews[groupId].Rewards`；`trailReward` 从
> `story_review_meta_table` 的 `MiniActTrialData.MiniActTrialDataMap[groupId].RewardList` 里按请求 id 过滤、
> 跳过已登记 `trailRewards` 的条目后发放并登记；`finishStory` 校验 `story_table.Stories` 后写 `status.flags[storyId]=1`
> （items 恒空）。奖励统一走 `grant_rewards`，因此 `CHAR` 类型仍按既有策略跳过（未实现干员入队），`PLAYER_AVATAR` 落 inventory。
> 已知取舍：参考实现在 finishStory 里同步 ODC 教程主题与两个勋章事件，本项目没有事件系统故不做；`readStory` 未命中
> 组/剧情时按参考实现静默空增量。契约 150 → **156** 端点（`RESPONSE_COUNT` 143 → 149），WAL 新增
> `OP_STORY_REVIEW_MARK_ACCE_KNOWN=102` … `OP_FINISH_STORY=107` 六个可重放 op（回顾组与 `status.flags` 都按整对象
> 读改写，避免 Raw 叶子塌陷）。

> 第六十切片补 charBuild 收尾 4 个端点：异格干员任务奖励（`/charBuild/getSpCharMissionReward`）、干员密录解锁
> （`/charBuild/addonStory/unlock`）与 charBuild 侧两个专精别名（`/charBuild/upgradeSpecialization`、
> `/charBuild/completeUpgradeSpecialization`；与 `/building/*` 同名端点语义一致，只是服务码不同，net 复用同一对
> `ShardRequest`，因此不新增 WAL）。异格任务从 `char_meta_table.SpCharMissions`（`dict__string__list_dict__string__clz_Torappu_SpCharMissionData`，
> 要按两层 `vec<{Key,Value}>` 逐层遍历）定位，任务不存在 / `troop.charMission[charId][missionId] == 2` / `CondType=EVOLVE_PHASE`
> 的 `Param=[phase, level]` 不达标都回 400，通过后写标记并走 `grant_rewards`。密录以
> `handbook_info_table.HandbookDict[charId].HandbookAvgList` 的 `StorySetId` 校验归属，随后依次校验「已持有该干员」、
> `UnlockParam` 里的 `AWAKE`（`UnlockParam1/2` 是字符串，精英化 + 等级）与 `FAVOR`（显示信赖 0~200 经
> `favor_table.FavorFrames` 换算成内部 `favorPoint`，缺表按 `ceil(favor/200*MaxFavor)`）：通过后写
> `troop.addon[charId].story[storyId] = {fts:now, rts:now}`，并把 `medal_table.MedalList` 中 `Template=CharStoryUnlock`、
> `UnlockParam` 命中 (charId, storyId) 的勋章写进 `medal.medals`（`rts=-1`），响应带
> `pushMessage:[{path:"medalFinish", payload:{idList:[medalId]}}]`（参考实现重复解锁仍回同一勋章，本实现保持一致）。
> 已知取舍：参考实现的密录解锁会额外 emit ODC 事件与干员档案刷新，本项目没有事件系统故不实现；异格任务的 `CHAR` 奖励
> 仍按既有策略跳过（未实现干员入队）。契约 156 → **160** 端点（`RESPONSE_COUNT` 149 → **153**），WAL 新增
> `OP_SP_CHAR_MISSION_REWARD=108`、`OP_ADDON_STORY_UNLOCK=109` 两个可重放 op。

> **第六十一切片（公开招募 + 干员获取，gacha 7/12）**：招募状态机落在 `recruit.normal.slots[slotId]`，每个槽位
> `{state(1 空/2 进行中/3 可领取), tags[5], selectTags[{tagId,pick}], startTs, durationInSec, maxFinishTs, realFinishTs}`。
> 七个端点：`syncNormalGacha` 只把到期的 `state=2` 推到 3（不改时间戳）；`cancelNormalGacha` / `buyRecruitSlot` 重置为
> 空槽并重新摇 5 个标签（`buy` 只允许 `0..=现有槽数`，否则 400「未知招募位」）；`normalGacha` 写进行中槽位并扣 1 张
> 招聘许可（7001 `TKT_RECRUIT`）；`boostNormalGacha` 仅在 `state=2` 时把 `realFinishTs=now` 推到 3 并扣 1 张加急许可
> （7002 `TKT_INST_FIN`）；`refreshTags` 要求 `building.rooms.HIRE` 里有干员进驻，读 `refreshCount ?? refreshStock`，
> 用一次减一（第 3 个网位/人脉见底后不再刷新）；`finishNormalGacha` 校验「槽位存在 / 已开始 / 已完成」后出干员、
> 回写 `selectTags.pick`（玩家选的词条里结果干员不具备的置 0）、把槽位重置成空槽。
>
> 标签生成：`RecruitData` 首次访问时从 `gacha_table` 载入 `GachaTags`（去掉末尾两个性别 tag）、`RecruitRarityTable`、
> `SpecialTagRarityTable` 与 `RecruitDetail` 解析出的可招募名单（按星级分段、去富文本、按 `/` 切名；名单里是客户端本地化名，
> 因此同时匹配 `Name` 与 `Appellation`，最终 166 人），再对每个干员用 `TagList`（中文标签名反查 TagId）与 `Position`（1 近战位/
> 2 远程位）、`Profession` 建 tag 集合。`refreshTagList` 按官方权重（6★ 0.21%、5★ 0.52%、4★ 14.99%、3★ 79.11%、2★ 3.51%、
> 1★ 0.55%）每次抽 10 个稀有度组、每组随机一人取并集，直到 >=5 再采样 5 个排序。`generateValidTags` 从玩家勾选里随机取
> 0~3 个，按 `min(round(duration/60))` 查 `RecruitRarityTable`（缺省 540 分钟 → 2-4 星；>=540 分钟时若勾选含 11/14 则
> 覆盖成 6/5 星），候选按命中词条数降序；无匹配时上限 +1 并按 `[5,15,77,2,1]` 加权抽稀有度组。
>
> 干员获取：`char_grant::grant_char` 复用 `char_growth` 的技能/模组归一化（`reconcile_skills` / `reconcile_equips` 改为
> `pub(crate)`）。新干员用 `troop.curCharInstId` 作实例号，逐标量写默认字段（1 级、0 信赖、0 潜、`skin="{charId}#1"`、
> 默认语音 `CN_MANDARIN`）后归一化技能与模组，`curCharInstId+=1`，发 1 张 4004 高级凭证；`dexNav.character[charId]`
> 记 `{charInstId, count:1}`。重复干员累加 dex 计数、发 1 个潜能道具，未满潜时写 `potentialRank+1` 并回
> `potent{delta:1, now}`，再按稀有度发凭证（6★/5★ 高级凭证、4★ 及以下资质凭证，重复超过 6 次 ×1.5）。
> 已知取舍：参考实现的 `from=CLASSIC` 分支按星级发 `classic_normal_ticket` 已实现，但经典招募本身没有开放端点；
> 干员获取在第六十三切片接入了 `grant.rs` 的 `CHAR` 奖励分支（任务/邮件/轨迹发干员）。契约 160 → **167** 端点、服务码 166/348，
> WAL 新增 `OP_RECRUIT_SYNC=110` … `OP_RECRUIT_REFRESH_TAGS=116`；随机结果（标签/干员/人脉余额）全部写进 WAL payload，
> 重放不重抽。

> **第六十二切片（回溯域 3 端点，retro 3/3）**：`retro_table` 是 `clz_Torappu_RetroStageTable`，根记录给
> `InitRetroCoin=2` / `RetroCoinPerWeek=3` / `RetroUnlockCost=1`，容器给 `RetroActList`（44 个插曲）、
> `RetroTrailList`（34 条轨迹，每条 `StageList` + `TrailRewardList[{TrailRewardId,StarCount,RewardItem}]`）。
> `/retro/unlockRetroBlock`：块列表来自玩家档 `retro.block`（31-34 个 `{locked,open}`），校验「块存在 → 未开放 →
> `retro.coin >= RetroUnlockCost`」，通过后扣结晶并置 `locked=0/open=1`；失败（未知/已开/余额不足）回 `result:1` 且不写档。
> `/retro/getRetroTrailReward`：按 `(retroId,rewardId)` 查奖励，星级门槛是 `StageList` 各关 `dungeon.stages[stageId].state`
> 之和（单关封顶 3 星）；未达标、未知奖励、已领（`retro.trail[retroId][rewardId] != 0`）都回空 `items`；通过后写标记再走
> `grant_reward`（家具/皮肤/材料等既有类型；`CHAR` 在第六十三切片接入前会被跳过且不写标记以免吞奖励）。
> `/retro/getRetroPassReward`：参考实现的奖励源是手工维护的 `activity_table.retroData.rewards`，官方内容包与 `schema.json`
> 都没有这个字段，因此恒回空 `items`（占位实现）；每周结晶补充（`retro.supplement` 周重置 + 登录补发）属签到/状态刷新链路，
> 本切片未接。契约 167 → **170** 端点、服务码 169/348，WAL 新增 `OP_RETRO_UNLOCK_BLOCK=117`、`OP_RETRO_TRAIL_REWARD=118`。

> **第六十三切片（CHAR 奖励接入发放管道）**：`grant.rs` 原先对 `CHAR` fail-closed（warn + 不记已领），导致回溯轨迹 30 个
> 干员奖励、任务与邮件里的干员奖励永远发不出去。本切片给 `grant_reward` / `grant_rewards` 增加 `package: Option<&Package>`
> 参数（规则层 17 处调用点透传，`char_grant::push_grant` 同步透传），`CHAR` 分支改为调用
> `char_grant::grant_char(state, package, now, id, "NORMAL")`：新干员建档（1 级 / 精 0 / 潜 0 / 默认皮 / 归一化技能模组 /
> `curCharInstId` 自增 / 1 张 4004 高级凭证）、重复干员累加 dex 计数并发潜能道具与凭证；数量按 `count.clamp(1, 8)` 循环，
> 缺内容包时仍 fail-closed 返回 false（调用方不写已领标记）。重放分支同样改为传包引用
> （`OP_GRANT_MAIL_ITEMS` 用 `package.map(|value| &**value)`，`mail_grant_items_response` 用 `self.package.as_deref()`）。
> 验证覆盖四条真实链路：回溯轨迹领重复干员、删档种子走新干员路径、任务 `act4mainssPermanent_5` 发 `char_4226_veen`、
> 邮件种子 CHAR 附件；kill -9 后 WAL 重放不重复发干员。契约仍 170 端点 / 169 covered。

> **第六十四切片（剿灭作战 campaignV2 3 端点）**：`campaign_table` 没有手工数据依赖（Campaigns 37 / CampaignMissions 4 / CampaignGroups 21 /
> CampaignRegions 37 / CampaignZones 16），因此与 crisis（符文点位在参考仓库手工 json）、gacha 剩余 5 个、depot 不同，可以整段实现。
> 每周合成玉上限取存档 `campaignsV2.campaignTotalFee`（缺省 1800），周界用 `(days+3).div_euclid(7)`（`days=(ts+14400).div_euclid(86400)`）
> 比较，即 UTC+8 每周一 04:00 归零；`/campaignV2/getBreakReward` 按 `BreakLadders` 的 `killCnt` 与存档 `maxKills` 判定，
> `rewardStatus[index]=1` 幂等，`indexList` 空为一键全部达标档，累计 fee 按本周剩余额度封顶；`/campaignV2/getExMissionReward` 走 0/1/2
> 状态机，因未接 battleFinish，领取前按全部委托的最大 `maxKills` 惰性刷新 0→1；`/campaignV2/battleSweep` 的三重前提
> （`maxKills>0`、`EXTERMINATION_AGENT` 消耗品实例、理智 ≥ `StageTable.ApCost`）全部通过才扣卡扣理智并发合成玉，否则 `result:1` 不消耗。
> `campaignsV2` 必须整对象读改写（`rewardStatus` 是数组，状态层会落成 Raw 叶子，子路径写会报 non-object）。契约 170 → **173** 端点、
> 服务码 172/348，WAL 新增 `OP_CAMPAIGN_BREAK_REWARD=119`、`OP_CAMPAIGN_EX_MISSION_REWARD=120`、`OP_CAMPAIGN_BATTLE_SWEEP=121`。
> 已知缺口：battleStart/battleFinish 未实现（依赖战斗内核），`maxKills` 只能由存档/运营给出，委托任务靠领取时惰性刷新推进。
> **第六十五切片（开服签到 3 端点 + 邀请 4 端点 + 邮件收藏列表）**：这三个小域都只依赖官方内容包与存档，
> 无参考仓库手工数据依赖。开服签到读 `open_server_table`（根类 `clz_Torappu_OpenServerSchedule` 的 `Schedule`
> 两段窗口、`DataMap[id].ChainLoginData`/ `CheckInData` 的 `Item{ItemId,ItemType,Count}`），存档
> `openServer.{chainLogin,checkIn}.history[i]==1` 表示该档已达成未领取；参考实现依赖 `refresh:daily` 事件推进，
> 本实现改为请求时惰性刷新（`openServer.openServerRefreshDay` 日键：首访推进一天、跨天推进一天且连签间隔 >1 天重置，
> 活动窗口外用 `isAvailable=false` 冻结进度），这样无需全局事件总线也能在重启后自洽。
> `getChainLogInReward`/`getOpenServerCheckInReward` 按客户端 `ActivityItemModel` 回单条对象（不可领取 `null`），
> `getChainLogInFinalRewards` 回数组并要求第 7 档 `history[6]==1`；奖励统一走 `grant_rewards`（含第六十三切片的 CHAR 管道）。
> 邀请写存档 `invite[inviteType][inviteId]`：`switchInviteAccept` 写 `closeAccept=(operate==0)`，
> `processInvite` 按 `(fromUid,fromIdx)` 从 `inviteList` 删条；`refreshInviteList` 的客户端响应类型是
> `PlayerEmptyDeltaResponse`（只回增量）、`sendInvite` 恒 `result:0`，两者没有可写状态，不做无依据的字段发明。
> 邮件收藏把嵌套的 `display_meta_table.MailArchiveData.MailArchiveInfoDict`（manifest 未登记为顶层容器，
> 只能 `root_record(...).table("MailArchiveData").list("MailArchiveInfoDict")` 逐条取 `Key`）投影成
> `{collections:[...],extra:[]}`。契约 173 → **181** 端点、服务码 180/348，
> WAL 新增 `OP_CHAIN_LOGIN_REWARD=122`、`OP_CHAIN_LOGIN_FINAL_REWARDS=123`、`OP_OPEN_SERVER_CHECKIN_REWARD=124`、
> `OP_INVITE_SWITCH_ACCEPT=125`、`OP_INVITE_PROCESS=126`。
> 已知取舍：开服签到 V3（长签/里程碑/礼包）不属于这 3 个端点；`fullOpen` 只做结构占位；连签与累计签到共用一个日键，
> 跨多日登录只补一天（与参考实现一致）。
> **第六十六切片（陷阱队 / 演出剧情 / 遥测与管理 stub / 矢量突破赛季记录，6 端点）**：`/templateTrap/setTrapSquad` 写
> `templateTrap.domains[id].squad`，缺参或存档已建模 `domains` 但缺该领域时回 `{result:1, ...player.delta}`（不建脏键）；
> `/performanceStory/startStory` 的合法 id = `display_meta_table.StoryVariantData` 中 `Template` 以 `PerformanceStory`
> 开头的变体键与 `StoryId`（未登记 400），写 `performanceStory.unlock[id]=1`；`/survey/startSurvey`、`/admin/cheat`、
> `/admin/getVersion` 为遥测/管理目录的 stub（plain，恒 `{}` / `{status:0,result:0}`）；`/vecBreakV2/getSeasonRecord` 只读投影
> 当前赛季（`TypeActVecBreakV2Data` 中 `BasicInfo.StartTime` 最大者，实测 act3break）的 32 关状态（核心突破 12 + 全力以赴 4
> + 特别战线 16）、已通关的最高核心突破层与 `activity.VEC_BREAK_V2` 的 `activatedBuff/bestShowTs/squads`。陷阱队与演出剧情
> 都整分区读改写（嵌套对象在状态层是 Raw 叶子），同值写入不产生 delta 也不写 WAL；新增 WAL `OP_TEMPLATE_TRAP_SET_SQUAD=127`、
> `OP_PERFORMANCE_STORY_START=128`。取舍：admin/cheat 只保证路径可达、不执行作弊；赛季记录每次请求遍历内容包嵌套 dict（未缓存），
> release p50 1.80ms。
> **第六十七切片（仓库/凭证 8 端点，depot 8/8）**：`dtnext-rules/src/depot.rs`（新建，约 680 行）把凭证拆成三层：
> ① `VoucherTable`（可选数据文件 `data/depot/voucher.json`，28 条 CHAR_VOUCHER，配置 `voucher_path`）提供干员池；
> ② `material_pool` 从内容包 `item_table.Items[*].VoucherRelateList`（条目只有 `VoucherId`/`VoucherItemType` 两个字段，
> 池物品 id 就是遍历到的 key）反查材料/芯片池，按 `SortId` 升序，实测 9 个池（材料凭证 21 项、芯片自助盒 8 项）；
> ③ `FullPotentialCharacters`（38 条）提供干员 → 满潜道具反查。余额按物品类型三选一：
> status 字段 / `consumable[itemId][instId].count` / `inventory[itemId]`（复用 `item.rs` 的 `status_field`/`is_consumable_type`，
> 并把 `deduct`/`grant` 提升为 `pub(crate)` 供本模块复用）。
> 读端点：getVoucherDetail（voucher.json 优先，其次材料池合成 `MATERIAL_VOUCHER`；未知凭证回空体 + 增量）、
> getCharGachaVoucherDetail（`{info:null}` 或 pool 映射 `{charId}`；材料凭证也回 info——参考实现同口径）、
> getMaterialVoucherDetail（pool 逐项带 groupId/sortId）。写端点：voucherGacha（charId 必须在该池 itemList 内且持有 ≥1，
> 扣 1 张后 `grant_char` 或按真实物品类型发放）；useCharGachaVoucher（池 = itemList 中 `type=="CHAR"`，随机源是
> splitmix64 的 `voucher_seed(uid,seq,now,itemId,count)`，抽中结果先写 WAL 再应用）；useMaterialVoucher（count 正整数、
> 有放回抽 count 次，picks 写 WAL）；useFullPotentialItem（目标 = `MaxPotentialLevel-1`，走 `char_ops::boost_potential`，
> 并为 `itemType==VOUCHER_FULL_POTENTIAL` 的逐干员道具放行——原先只认三个 itemId 白名单）；useOptionVoucher
> （voucherCount 正整数 → choices 形状 → 凭证存在 → id 白名单 → 条数 ≤ pickNum×consume → 单项 count ≤ 池内 count → 持有足量，
> 任一失败 200 空回执且不扣证）。新增 WAL `OP_DEPOT_VOUCHER_GACHA=129` … `OP_DEPOT_USE_OPTION_VOUCHER=133`，
> 重放分支用 payload 里记录的结果（不重抽）。`ShardOptions.voucher_path` 在分片启动时一次性读入 `Arc<VoucherTable>`，
> 缺失只 warn（干员池禁用），不影响材料/满潜凭证。契约 187 → **195** 端点、服务码 194/348。
> 已知取舍：useOptionVoucher 拒绝路径也会先记一条 WAL（重放为 no-op）；材料池顺序依赖内容包 SortId。

> **第六十八切片（保全派驻 / 爬塔 12 端点，tower 12/12）**：规则层新建 `dtnext-rules/src/tower.rs`（约 1800 行）。
> 状态机 `tower.current.status.state` 8 值：NONE → INIT_GOD_CARD → INIT_BUFF → INIT_CARD → STANDBY →
> (RECRUIT | SUB_GOD_CARD_RECRUIT | END)，本实现给 createGame/initGodCard/initGame/initCard/battleStart/battleFinish/recruit/
> chooseSubGodCard 加严格守卫（非法顺序 400），只有 settleGame 不设守卫（客户端放弃局也必须能结算清空，避免死锁）。
> 内容包访问全部 Option 降级：Towers{Levels,HardLevels,CardId,TowerType,StageNum}、Levels{LayerNum,LevelId}、
> DetailConst{Lower/HigherItemId+Limit、SweepCostCount、SquadMemStartTime、CharRecruitTimes、CharRecruitChoiceCount}、
> RewardInfoList(HardMode) 6 档、SeasonInfos{StartTs,EndTs,Towers}、MissionGroup→MissionData{Template,Param,Rewards}、
> MainCards/SubCards/TacticalBuffs(Profession 枚举对齐八职业)。
> 战斗数据是客户端 AES-128-CBC/PKCS7 载荷：hex 解码后末 16B 为 IV，key = md5("pM6Umv*^hVQuB6t&" + loginTime)，
> loginTime 取存档 pushFlags.status（syncData 刷新）；本实现自带 RFC1321 MD5（常量表写死，避免浮点 sin 差异）与 aes/cbc/hex
> 依赖（workspace 已有）。只有 completeState 2/3 视为通关（参考实现 0/1 之外即通关）；battleStart 写
> current.pendingBattle 作为一次性凭证，battleFinish 校验它等于 layer[coord].id 后消费——这是比参考实现多的一层守卫；
> 但 completeState 仍完全由客户端自述，没有战斗内核凭证/去重。
> 通关级联：layer.pass=1、coord+1、halftime.count=CharRecruitTimes；状态按 `coord==2 && layerCount>=3` → SUB_GOD_CARD_RECRUIT、
> 最后一层 → END、否则 RECRUIT。recruit 每层两轮（count>1 递减保持 RECRUIT，否则清零 STANDBY），!giveUp 按 charId 取首个实例
> 写 cards[len+2] 并推进 TowerRecruit 任务；chooseSubGodCard 写 subGodCardId 并去重追加 outer.pickedGodCard。
> settleGame 按已 pass 层（经 Levels.LayerNum 折算层号）领首通奖（8 档 token，持有上限 60/24），写 best/hardBest，
> 全通且普通 → unlockHard，训练塔（TowerType==0）→ outer.training，当期赛季塔全通 → canSweep/canSweepHard，
> 全通 → hasTowerPass=1 与 season.passWithGodCard[godCard] 去重追加，now>=SquadMemStartTime 且编队非空 →
> season.slots[tower] 按 godCard 覆盖/追加 {godCardId,squad}，推进 7 种赛季任务模板
> （TowerCardPassLayer/Challenge/Squad/SquadWithProfession/SettlePass/SettleLayer/Recruit），最后清空 current。
> layerReward 比参考实现严：layers 缺省 = 本局已 pass 层，且只允许 ≤ best 或本局已 pass 层（拒绝 R2 任意塔白领）；
> 幂等标记是 outer.towers[tower].reward[]。seasonMissonsAward 按任务 hasRecv/value≥target 发奖。
> sweepGame 需 canSweep/canSweepHard；itemId 存在才扣 SweepCostCount（默认 2，扣费直写 inventory），一次性领 1..towerLevels 全层奖，
> 返回 reward 的持有数区间（from/to = 扣费后的库存 before/after）、ts/tower/isHard/best。三种奖励路径都统一走 `item::grant`
> （验证中修掉了「只返回 GrantedItem 不写库存」的静默 bug）。
> 随机源：候选刷新与招募用显式种子 `tower_seed(uid,seq,now,tag)`（FNV-1a + splitmix64），WAL 记录 seed，重放同候选/同顺序。
> WAL 新增 `OP_TOWER_CREATE_GAME=134` … `OP_TOWER_SWEEP_GAME=145`；battleFinish 只记 {completeState,trap,seed}，
> 重放走 `battle_finish_replay` 不再解密原始 data。契约 195 → **207** 端点、服务码覆盖 206/348（RESPONSE_COUNT 185）。
> 已知取舍：completeState 不可信（无凭证/无 battleId 去重）；season.id 不换代（R9，与参考实现一致），
> 存档 season.id 与当期不一致时 passWithGodCard/slots/canSweep 都不写；layerReward 的「≤best」限制拒绝跨塔补领历史层。

> **第一百零六切片（保全派驻报酬周期 / tally / 扫荡入库，battle DEV #7/#8）**
>
> 第六十八切片的 tower 只做了「首通奖按层领 + 持有上限 60/24 封顶」，`DetailConst` 的周期语义整块没实现：`/tower/battleFinish`
> 的 `drop` 恒 `[]`、`isNewRecord` 恒 false、`reward` 不回，`/tower/sweepGame` 也不把扫荡报酬入库（审计 battle DEV #7/#8）。
> 参考实现同样没实现（tower-spec R9/R14/R17），语义按内容包 + 客户端契约重建：`season.period` 是「本月 16 日 04:00（+8）起共 4 个周期」
> 的窗口（`PERIOD_CYCLE_LEN=4`、`PERIOD_REFRESH_DAY=16/04:00`、`LOCAL_TZ_OFFSET=8h`，用 Hinnant `civil_from_days`/`days_from_civil` 做日期换算），
> `cur = cycles_since(season.start) % 4 + 1`，每期 `items = {LowerItemId:60, HigherItemId:24}`；换期（`termTs` 变化或 `cur` 变化）时重置 `items`，
> 只有 `cur` 从 4 回绕到 1 才清 `outer.towers[*].reward[]`（已领层记录按周期作废，`best/hardBest` 保留）。
> 层报酬来自 `levels[layerId].DropInfo.DisplayDropInfo`（`ItemId/MinCount/MaxCount`）：`battleFinish` 通关后按层累加进 `current.reward{low,high}`，
> 回 `drop[{itemId,before,after,max}]`（before/after 是层内累计值）、`isNewRecord=(coord+1)>best/hardBest`、`reward{low,high}.{from,to}`；
> `settleGame` 把累计的 tally 按本期剩余额度截断后入库并清 `current.reward`（首通奖仍按 `RewardInfoList` 另发，两者不共用额度）；
> `sweepGame` 逐层累加同一份 drops 后按额度入库（`sweep_tally` 只计算返回，由 `sweep_game` 与周期清理记录一起 `grant`，避免双发）；
> `claim_layer_rewards` 去掉「按 60/24 库存封顶」——周期清理记录不占本期额度。`create_game/settle_game/layer_reward/season_mission_award/sweep_game`
> 进入时都先 `ensure_period`，新增 `pub fn refresh_period` 挂到 `syncData` 与 WAL 重放（与 `refresh_monthly_shop` 同为读档补齐）；
> `battleFinish` 响应补 `reward/offer/show`（`contracts/endpoints.json` 重新生成），WAL payload 的 `trap` 改存 `[[id,alias],...]`（原先存对象、重放解析恒空）。
>
> 已验证（真实存档 + 冻结 1760000000 落在 `tower_season_9` 第 2 周期）：**125 项断言全绿**——A 新档全流程（周期 `termTs=1760558399/items 60/24/cur=2`，
> `tower_n_07` 六层 drop 累计 2/0→5/1→8/3→12/5→16/7→20/10、`isNewRecord` 全 true，settle 后库存 389/182→429/202、`period.items` 40/14、
> `best=6/reward[1..6]/canSweep`，三次 sweep 依次 +20/+10、+20/+4、+0/+0）；B 额度截断（seed 5/3 → settle 只发 5/3）；
> C 周期刷新（旧 termTs 重置且 4→2 跨派驻周期边界清记录；season 首周期 1 亦清记录）；D kill -9 后同 WAL 重启 stderr 0、库存/周期/记录保持。
> 延迟 syncData p50 22.69/p95 25.85ms、sweepGame 0.54/1.14ms。已知取舍：`DisplayDropInfo` 的 MinCount==MaxCount（定值）故取 min；
> `sweepGame` 的 `itemId` 缺省不扣扫荡费保留「代理卡」语义（官方无对应卡池，审计原判定如此）；`current.reward` 是官服没有的键，
> 但客户端 `battleFinish.reward` 语义需要它，继续保留。

> **第一百零七切片（battleStart 开局条件 / 理智保护期 / 战力提示 + unlockStageFog 协议边界）**
>
> 第九十二切片只校验了 `unlockCondition` 解锁链，`stage_table.StageStartConds`（4 条）与 `ApProtectZoneInfo`（6 条）整块没用，`DangerLevel` 也没进 `StandardBattleStage`（审计 battle DEF #1）。
> 本切片补齐三块：开局条件读 `RequireChars[{CharId, EvolvePhase}]` 与 `IsNotPass`，编队槽位 `squad.slots[].charInstId` → `troop.chars` 比 `evolvePhase`，
> `IsNotPass` 只在 `dungeon.stages[stage].state < 2` 时校验（数据 4 条均为 true；要求的是精英化不可逆的阿米娅，已通关存档必然仍满足）；
> 理智保护期按 `Stage.ZoneId` 查 `ApProtectZoneInfo[zone].TimeRanges` 覆盖 now 判定（与 `noCostFirst/apCost==0/usePracticeTicket` 同效，
> `isApProtect=1`、`inApProtectPeriod=true`、`apFailReturn` 仍回 21 但实扣 0）；`notifyPowerScoreNotEnoughIfFailed` 按 `DangerLevel`（精英1/精英2 LV.n）
> 与编队干员 `evolvePhase/level` 比较，只提示不拒绝。被拒 `return rejected` 且零副作用（不扣理智、不写凭证），WAL payload 已含 `apCharged` 故重放一致。
> `excludeAssists` 由「编队槽位只引用本玩家 troop.chars、助战走 `assistFriend` 独立字段」天然满足，不额外实现。
>
> `/quest/unlockStageFog` 由 MISSING 改判 OK：CS `UnlockStageFogResponse` 仅继承 `PlayerDeltaResponse`、无字段，`PlayerDungeon` 无迷雾持久字段，
> 迷雾是客户端本地状态；参考实现（DoctorateTs `quest/routes.ts:231-236`、opendoctoratepy `server/quest.py:421-422`）同为 no-op，故空 delta 即正确，不伪造 dungeon 字段。
>
> 已验证 66 项断言：开局条件（8-16/14-19 未通关时非精英二阿米娅被拒且 `ap` 不变、E2 扣 21/24；已通关 `isNotPass` 短路；拒绝后换编队可开战只扣一次）、
> 保护期（frozen 1715000000 下 `main_14-01` 不扣理智且 `isApProtect=1`，窗口外 1760000000 正常扣 21）、战力提示、kill -9 重启后 `ap/startTimes` 保持。
> battleStart 延迟 p50 0.50 / p95 1.04–1.22ms。审计 battle 面 37/27/4/1/7（合计 137/82/24/10/14 = 267）。
> **第一百零九切片（任务播种与周期刷新语义：SPECIAL_OPERATOR / 特勤周任务 / DAILY 换组 / WEEKLY 全量 + `status.lastRefreshTs` 锚）**
>
> 切片108 的取舍里写了「任务不做登录播种」，本轮补上：参考实现 `MissionManager.init` 每次登录幂等补 `SPECIAL_OPERATOR`（`SpecialOperatorTable.NodeUnlockMissionData` 60 条，
> `{state:1, progress:[]}`）与 `SPECIAL_OPERATOR_WEEKLY`（`MissionTable.SoCharMissionGroupInfo` 当期组，gate 是 `SpecialOperatorTable.ConstData.WeeklyTaskBoardUnlock`
> 关卡 `completeTimes>0||state>=2`），`status.refreshTime` 则按 `status.lastRefreshTs` 判 day/week（04:00 边界）触发 dailyRefresh/weeklyRefresh。
> 旧实现 `reset_periodic` 用自造的 dnExt `dailyDay/weeklyWeek` 判定，且 `reset_bucket` 只重置**已有**条目：新号桶为空时不播种、跨天换组后旧组条目残留，
> 特勤两桶永不出现。
>
> 改为官方语义：`reset_periodic` 以 `status.lastRefreshTs` 为锚（判完写回 now，客户端可见）；跨天整桶重建 DAILY 为 `DailyMissionPeriodInfo` 当期组，
> 跨周整桶重建 WEEKLY（`Missions` 里全部 `type=WEEKLY`，周常没有周期组表，`WeeklyRewards` 只是里程碑）并整体重建 SO_WEEKLY；同时清 `dailyPoint/weeklyPoint`
> 与 `rewards.<bucket>` 领取标记。播种节点：链头（`PreMissionIds` 空）`state=2`、链中 1，`progress[0].target` 按模板参数推——
> `CompleteStageAnyType` 的 `Param[2]` 是星数不是次数，取 `Param[1]`；`NormalGacha`/`StageWithAssistChar` 取 `Param[2]`；未知模板兜底取最大正整数。
> `DailyMissionPeriodInfo` 同时给任务组（`MissionGroupId`）与奖励组（`RewardGroupId`），本轮把 `daily_reward_group` 拆成 `daily_period_groups` 一次取出，星期几按 UTC+8。
>
> 数据实测：`daily_g_66` 29 条（`daily_6601..6629`，13 条链）、`weekly_g_7` 32 条（13 条链）、当期特勤周任务 3 条（`soWeekTask_1/2/3`，目标 500/1000/1）。
>
> 验证 58 项断言全绿：首同步四桶条数与目标多重集精确匹配（DAILY 29 / WEEKLY 32 / SO 60 / SO_WEEKLY 3）、`lastRefreshTs` 推进、任务板未解锁时 SO_WEEKLY 空桶、
> 同日二次同步不重建且 SO_WEEKLY 只补缺失、跨天（+1 天，纯 WAL 重放）DAILY 换组归零而 WEEKLY 逐字节不变、跨周（+7 天）WEEKLY 与 SO_WEEKLY 重建且点数清零、
> 链头确认后下一任务解锁、再 kill -9 不重复播种、四次运行 stderr 均 0 字节；syncData p50 21.27 / p95 32.00ms。审计计数不变（mission 面 8 条已全 OK，播种属实现缺口而非判定变更），
> 但 [mission.md](../../../audit/mission.md) 的遗留 #1 已标「已修」。
> **第一百一十切片（勋章模板回算：危机合约族 5 个模板 81 枚）**
>
> mission 面清完后，`crates/dtnext-rules/src/medal_progress.rs` 仍只覆盖 23 个模板，内容包 1679 枚勋章共 175 个 `template` 标签，未覆盖里最大的一族是危机合约：
> `CrisisV2NodeSome` 25、`CrisisTaskSome` 24、`CrisisV2DimScoreTotal` 15、`CrisisUnlockPermRuneSome` 12、`CrisisV2DimScoreSome` 5（合计 81 枚，旧引擎进度恒 0）。
> 口径全部取自已实现端点写出的存档字段，不新增端点、不依赖外置 `data/crisisV2` 目录：
>
> - 节点族 `CrisisV2NodeSome`：`unlockParam = [season, "<mapId>^<nodeKey>;…", target]`，达成 = 存档 `state ≥ 1`（`ACTIVED` 待领也算）；
>   主测试地节点在 `crisisV2.seasons.<season>.permanent.{challenge,runePack,reward.<id>.state}`，轮换图在 `.temporary.<mapId>.challenge`。
>   主测试地 mapId 由勋章表反推——`pack_*`（指标集）与 `reward_*` 节点只存在于主测试地，扫该赛季 `CrisisV2NodeSome` 节点清单即可（实测 1_1→`crisis_v2_01-01`、2_1→02-01、3_1→03-01、4_1→04-01、5_1→05-01）。
> - 分数族 `CrisisV2DimScoreTotal` / `CrisisV2DimScoreSome`：前者比「单局六维之和」≥ 门槛（300/600/620，目标恒 1），后者比 `max(scoreSingle)` ≥ 100；
>   主测试地取 `permanent.scoreSingle`，轮换图取 `temporary.<mapId>.scoreTotal`。
> - `CrisisTaskSome`：`[season, "normalTask_1;…", target]`，完成 = `permanent.challenge.taskList.<id>.fts > 0`。
> - `CrisisUnlockPermRuneSome`：`[season, 3 级词条 id 清单, target 4]`，计数 = **清单内 `permanent.rune.<id>` 等级 ≥ 1 的条数**。
>   参考实现是「首次解锁 +1」，官服存档实证同口径：已达成样本条数 6/5/4/6/4 全 ≥ 4，未达成样本 0（若按「等级 = 3」统计只有 0-2 条，会全部误判）。
>
> 实现：`Ctx` 增 `crisis_v2/crisis_v1/crisis_perm_maps` 三字段，新增 `json_dims`/`collect_state_keys`/`load_crisis_v2`/`load_crisis_v1`/`crisis_v2_permanent_maps` 与五个 `evaluate_progress` 分支；
> 新条目仍只在 `progress >= target` 时才创建（避免给真实存档凭空补半程条目），`fts>0` 的已达成勋章不再改 `val`，超额进度保留（节点 3 个/目标 1 → `val=[[3,1]]`）。
>
> 验证 39 项断言全绿：A 官服存档（81 枚）done 全对拍 0 差异 / 0 缺失 / 0 虚构 / 0 回退，已达成 `val` 逐字节不变、二次同步稳定；
> B 合成档 present 12 / absent 10（610 ≥ 600 通过、620 未达、4/7 条词条通过、`pack` 2/8 部分不算）与超额进度保留，kill -9 重启后逐字节稳定；C 删 `crisis`/`crisisV2` 分区后 81 枚不建条目；
> syncData p50 23.31 / p95 26.48ms。本轮是引擎模板覆盖扩展，路由判定计数不变（参 [summary.md](../route-audit-2026-11.md) 四之二十七）。
> **第一百一十一切片（勋章单场战斗统计族 7 个模板 89 枚：结算时记账）**
>
> 第一百一十切片把「能从存档回算」的模板清到 28 个，剩下数量最多的整族是依赖**单场战斗过程**的统计章：
> `PassStageKilled` 14、`PassStageKilledLess` 4、`PassStageWithSimpleCountMore` 17、`PassStageWithSimpleCountLess` 15、
> `PassStageWithSimpleTokenCountMore` 16、`PassStageWithSimpleTokenCountLess` 21、`PassStageWithSimpleTokenCountMax` 2（合计 89 枚，官服存档已达成 51）。
> 它们的条件只出现在解密后的战报 `battleData.stats` 里，存档回算不出来，所以在战斗结算时记账：
> `syncData` 的 `refresh_medals` 对这些模板的 `evaluate_progress` 返回 `None`，不会覆盖结算写下的 `fts`。
>
> 判据以官服存档形状 + 描述为先。89 枚里已达成样本全部 `val=[]`、只有 `fts`（无进度条 ⇒ 达成型），语义是「本场满足条件即点亮」：
> 先要求本场 `completeState >= param[0]` 且 `stageId == param[1]`，再按模板比统计量——
> `PassStageKilled` 比 `enemyStats` 中 `param[2]` 列出的 enemyId 求和 ≥ `param[3]`；`PassStageKilledLess` 同构但为 ≤；
> `PassStageWithSimpleCountMore/Less` 按 `(enemyId, counterType)` 对 `param[2]/param[3]` 求和比 `param[4]`；
> `TokenCountMore/Less`、`TokenCountMax` 按 `extraBattleInfo` 的 token 名求和比阈值（非数值 token 按出现 1 次计）。
>
> 与参考实现的分歧：DoctorateTs `medal/handlers/stage.ts` 把 `…Less` 族实现成「累计场次、目标 = 最后一个参数」，`CountMore` 也按场次累加，
> 但官服存档里这些章达成后 `val` 为空（没有任何进度条），描述也是「完成一次且至多/至少 N」；照抄会把「至多 4」读成「打 4 场」，因此不照抄。
>
> 实现：`crates/dtnext-rules/src/medal_progress.rs` 末尾新增 `BATTLE_MEDAL_TEMPLATES`、`BattleMedalStats{stage_id, complete_state, enemy_stats, extra_info}`、
> `enemy_stat_value`/`token_stat_value`/`stage_in_spec`/`battle_template_done`、`record_battle_stats`（未达成且达标才写 `{id,val:[],fts:now,rts:-1}`）
> 与 `apply_battle_medals`（重放幂等补 `fts`）；`battle.rs` 的 `StandardBattleFinishOutcome` 增 `medals`，胜利分支补 `battle_stats_payload` 与记账调用；
> `crates/dtnext-shard/src/lib.rs` 新增 `log_battle_medals` 与 WAL op 210 `OP_MEDAL_BATTLE_ACHIEVE`（payload `{medalIds}`），5 个战斗结算 route 各记一条、重放臂调 `apply_battle_medals`。
> 勋章单列 op 而非扩既有 finish payload——否则 5 个 handler × 2 个重放解析器都要改；顺序也保证崩溃最多丢勋章不丢战斗奖励。
>
> 验证 435 项断言全绿：A 击杀 1 次即点亮且 `val=[]`、0 击杀不点亮、同 `battleId` 重复结算被拒；B 门槛不足/换关不点亮；
> C-H 六族阈值两侧边界与 counterType 写错；I 已达成章 `fts` 不被覆盖；J kill -9 重启后三枚章 `fts` 逐值不变（只能来自 op 210 重放）；
> L 官服存档 51 枚已达成与全部条目逐字节不变；四次运行 stderr 均 0 字节；battleStart p50 2.03 / p95 2.47ms、battleFinish 3.97 / 6.29ms。
> 本轮是引擎覆盖扩展，路由判定计数不变（参 [summary.md](../route-audit-2026-11.md) 四之二十八）。
> **第一百一十七切片（累计型战斗统计勋章：`TotalSimpleTokenCount` 27 + `PassStageKilledTotal` 5）**
>
> 累计型与单场统计的关键差别是「进度跨场累加、目标是活动期总量」，因此不能靠同步回算得出：必须在战斗结算时把增量记账。记账键 = `模板|活动|统计键`（同活动同统计键的多枚章共享一个累计量），值放 `dnExt.medal.counters.<key>`，刷新时按「存档基线 + 计数器」与目标位比较。
>
> 目标位有一个只有对拍官服档才能发现的性质：**官方首次写条目时冻结当时内容包的 target**（真实档 `37side_10` 冻结 100、现包 param 已改 75；`40side_10/105` 冻结 15/30，现包 10/20），所以已达成条目要沿用 `val[0][1]`、新条目才用当前包 param，且成功时 `val=[[progress,target]]` 不夹到目标（官服有 66/30 这类超额样本）。参数第 4 段是**排除**关卡清单，不是计入清单。
>
> 崩溃一致性：op 210 的 payload 从 `{medalIds}` 扩为 `{medalIds,counters,vals}`，重放时先补计数器、再恢复冻结 val、最后补 fts；旧 WAL 缺字段按空处理。
> **第一百一十八切片（`/charBuild/upgradeSkill` 精英化前置 + 解锁/条件链对拍）**
>
> 条件链审计此前只看「读侧」（关卡解锁判定），这一轮补「写侧」：技能升级需要按目标档位校验干员精英化阶段。数据口径来自 `character_table` 的 `AllSkillLvlup.UnlockCond`——5/6/7 级要求 `PHASE_1`，2/3/4 级无门槛，没有任何档位要求 `PHASE_2`（参考实现注释写「7 级需精二」，与数据不符，以数据为准）。
>
> 同时把条件链的读写两侧全部对拍了一遍：`battleStart` 的 `UnlockCondition`（PASS=2 / COMPLETE=3，含 `#f#` 与活动关）、`finishStoryStage` 的锚点解锁（`st_* → main_*`，`state`/`noCostCnt` 幂等）、`campaignV2` 关卡闸门、无条件关不播种等；49 项断言中只有技能档位一处真实缺陷，其余 0 差异。
> **第一百三十七切片（危机合约助战勋章 `CrisisUseAssist` 12 + `CrisisV2UseAssist` 5）
>
> 危机战斗此前完全不记录「是否使用助战」，所以 17 枚 `*UseAssist` 章无源。客户端 `CrisisV1/V2BattleStartRequest` 继承 `CrisisStartBattleBaseRequest`（含 `assistFriend`），但契约只声明了 `stageId`/`rune`（V2 为 `mapId`/`runeSlots`）——沿用 V2 battleFinish 的 raw-body 先例，从原始 JSON 只读该继承字段，不改契约形状。
>
> 计数落在 `dnExt.medal.counters`（键 `模板|赛季`），勋章引擎按「存档基线 + 计数器」回算，目标取 `param[1]`，已完成冻结。V1 无战报可判通关，只要 pending 存在就计数（与参考实现同口径，属已知偏差）；V2 只在 `completeState>=3` 计数。WAL start payload 带 `usedAssist`，重放可复现、kill -9 不翻倍。
>
> 验证 171 项断言：真实官服档 17 枚逐枚零差异、4 次不亮/5 次点亮/6 次冻结、未用助战不亮、V2 失败战不计数、重启稳定；syncData 16.9ms。
>
> **第一百三十八切片（活动勋章 `ActVecBreakV2PassStageWithBuff` + 开战战备快照）
>
> `act3break_055` 的条件是「12 个核心突破关全部首通，且首通那场携带的战备补给都在允许的 8 个 rune 内」。难点在数据可得性：客户端 `activatedBuff` 存的是 `BattleBuffDict` 的 rune id、只保留最新一份，battleStart/finish 都不带 buff 列表 ⇒ 必须在开战瞬间快照。
>
> 实现把 `activatedBuff ∩ BattleBuffDict`（过滤 `defend_finish` 注入的 stageId）写进 `offense_start` 的 dnExt marker，首通（首次 3 星）时落逐关快照 `dnExt.vecBreak.medalClear.<stageId>`（永不下发）；勋章引擎按 `[门槛, 12 关清单, 目标数, 允许 rune 清单]` 逐关判定 subset 并计数。WAL start/finish payload 带 `buffSnapshot`/`firstClear`/`medal_clear_snapshot`，旧 WAL 缺字段时跳过不回填。
>
> 验证 54 项断言：12 关全首通 `[[12,12]]`、重复通关不计数、非法 rune 首通不可补救、半程不建条目、坏档不 panic、kill -9 重放补回且不翻倍、存档脏元素保留证明过滤在快照侧；12 关首通 57ms。
>> **第一百三十九切片（/gacha/buyRecruitSlot 招募位解锁条件：0-2 通关 + 办公室 2/3 级，上限 4）
>
> 内容包 `gamedata_const.normalRecruitLockedString` 给出四条解锁文案，恰好对应四个招募位：`通关0-2后解锁` ×2、`人力办公室2级后解锁`、`人力办公室3级后解锁`。这既证明「招募位上限 4、受办公室等级约束」是数据驱动，也证明扩展招募位不收费（审计原判「不扣费」不成立为缺陷）。
>
> 实现：`recruit.rs` 新增 `MAX_RECRUIT_SLOTS=4`、`RECRUIT_UNLOCK_STAGE="main_00-02"`、`RECRUIT_SLOT_HIRE_LEVEL=[2,3]` 与 `hire_room_level`（取 `building.roomSlots` 中 `roomId=="HIRE"` 的最高 `level`）；live 路径校验越界 → 400、0/1 槽要求 `dungeon.stages[main_00-02].state>=2`、2/3 槽要求办公室等级，原有「槽位必须连续」保留。WAL 重放路径（`tags` 携带记录值）跳过新校验——重放时建筑等级与关卡状态可能已与记录时刻不同，校验会误伤重放。
>
> 验证 78 项断言：真实档四槽全可买；0-2 未通关、无办公室、越界、乱序、负数/缺字段全部拒绝；办公室 2/3 级逐级放开；kill -9 重放与快照模式保持；延迟 p50 0.72ms。
> **第一百四十切片（抽卡井参数复核 + 联动 120 井账本）
>
> economy D4「`getFreeChar` 井参数写死」经复核是**陈旧结论**——42802c2 起已由内容包 `LimitParam` 数据化（11 个 LIMITED 池 `hasFreeChar=true`/`freeCount=300`；老池 `hasFreeChar=false` 但 `limitedCharId` 非空，两个字段要同判），本轮只用探针把语义钉住、不改代码。真正缺的是 D5：联动池 120 井。
>
> 数据给出三种井：老式 `guaranteeTarget6Count=120`（6 池，命中即收尾）、新式 `loopTarget6Count=120`（3 池，命中后 `count` 重置、可反复）、ATTAIN 族 `attainRare6Num=1`（8 池，只计数）。官服档铁证是 `must6Count = 120 - gacha.normal[pool].cnt`，说明井是「第 120 抽必出目标」而不是「再抽 120 次」。实现集中在 `gacha.rs`：`pull_one` 先算 `ordinal=pity.cnt+1`，到点强制目标 6★，抽后推进 `gacha.linkage`/`gacha.attain` 账本，recorded 回放复用同一函数；`pool_detail` 透传井参数。shard/net/契约零改动。
>
> 验证 116 项断言：真实档 gacha 全量零差异、119/120/121 抽边界、循环井重置、ATTAIN 上限、getFreeChar 门槛、kill -9 不翻倍；getPoolDetail 0.52ms / advancedGacha 0.56ms。
>
> **第一百四十一切片（商店过期窗口：整体顺移 → 按窗口过滤）
>
> 第六十九切片为了让夹具商品在冻结时刻可见，把 High/Classic/Extra 的 `goodStartTime`/`goodEndTime` 整体顺移到 now 附近——这在语义上是伪造有效期：过期商品永远可买、真实上架窗口被抹平。改为按商品自身窗口过滤（`-1`/`0`/缺失 = 无期限，`now==end` 仍开放），列表与两条直购路径共用同一判定。
>
> 代价是 fail-closed：内容包没有 `shop_table`，High/Classic/Extra 没有官方商品清单与周期，只能信夹具里的窗口字段 ⇒ 冻结时刻高级区与资质凭证区为空（high 19→0、classic 3→0、extra 17→16）。这是「宁可少发也不卖过期商品」的取舍，等补到官方清单再换数据源。
>
> 验证 66 项断言：过期不下发、窗口内与静态表逐项一致、两次列表逐字节一致、过期直购拒绝、合法购买扣费发货、`now==end` 边界、kill -9 持久；high 0.67ms / extra 0.41ms。
>
> **第一百四十二切片（家具分解副产物 + 加速单位复核）
>
> DEV-4「加速单位硬编码」是陈旧判定：第八十九切片起 `manufacture.rs:33-39` 就按内容包 `ManufactReduceTimeUnit` 取数，`trading.rs:94` 同理，活路径与 WAL 重放同源。真正缺的是 DEV-6：`ProcessedByProductPercentage`/`ProcessedByProductGroup` 从未使用。
>
> 内容包 2.7.71 的 2918 条家具里两个字段全 0/全空 ⇒ 现网没有副产物语义。实现仍按数据补齐（百分比 clamp 0..100、加权池 `ItemCount`/`Weight` 缺省 1），并解决随机性持久化：WAL 只记 `{furniId, times}`，随机源改为 `dnExt.building.decomposeSeq` 计数器 + `(counter, furniId, times)` 哈希播种，活路径与重放同一前置状态 ⇒ 同序同结果，shard 零改动。官方数据下永不进随机分支、不建 dnExt。
>
> 验证 193 项断言：真实档 building/inventory 零差异、真实包分解主产物不变、合成索引覆盖互斥/加权/概率/`ItemCount`/确定性、SIGKILL 重放一致；syncData 23-40ms、accelerateSolution 1ms。
>
> **第一百四十三切片（成长静态族勋章 3 模板 15 枚）
>
> `docs/research/medal-batch3-feasibility.md` 的 A 档头一批：`CharSkillCount` 7 枚（数技能等级 ≥7 的干员）、`CharEvolvePhase` 2 枚（持有指定干员并达到精英 2）、`GainSixStarGroupPoint` 6 枚（读 `dungeon.sixStar.groups.<group>.point`）。共同点是纯回算、零事件。
>
> 真实档给了很强的对拍锚点：`troop.chars` 317 人里 `mainSkillLvl>=7` 恰 134，与官服 `medal_growth_skill_06` 的 `val=[[134,200]]` 精确吻合——说明官服写的是「达成时的进度值」且不夹目标，与引擎既有框架一致。验证 54 项断言：真实档 1190 枚零差异、删条目重建 5 枚 `[[134,1..100]]`、全员 7 级点亮 06/07、进化 E1/E2 分界、sixStar point 7/15 分界、kill -9 稳定；syncData 22ms。

> **第一百四十四切片（集成战略静态族勋章 5 模板 28 枚）
>
> `docs/research/medal-batch3-feasibility.md` A 档 TOP5 的第 2 项。这批勋章的特殊之处是：数据源（`rlv2.outer`）由尚未实现的 rlv2 玩法端点写入，但引擎侧只需要读现存分区做纯回算——先落地不会制造假进度（分区不在时进度为 0、半程不建条目），导入官服档与将来端点写入后会自动生效。
>
> 等级换算是本切片唯一的「非直读」：`bp.point` 只是累计点数，等级要按内容表 `roguelike_topic_table.Details.<theme>.Milestones[].{Level,TokenNum}` 的 tokenNum 阈值求。官服档给了精确 oracle：rogue_1..4 的 `bp.reward` 键数 155/170/155/140 与换算等级逐枚相等，说明 `point` 是累计点数、等级 = 阈值不超过 point 的最高 Level。
>
> 结局口径来自 GetMethod 文案（「常规行动或实践者列表/月度小队下」）：只并 `endingCnt.NORMAL` 与 `endingCnt.MONTH_TEAM` 的结局 id 去重，EASY/CHALLENGE/HARD 不计。验证 99 项断言：真实档零差异（20 枚冻结、rogue_5/6 不建）、零进度整分区不变、五个模板各自的半程/恰好达标分界（199/200 节点、2/3 结局、99/100 收藏品、2/3 委托、64/65 级）、既有条目半程只更新 val、kill -9 重启保持；syncData p50 18-21ms。

> **第一百四十五切片（生息演算 Sbv2 静态勋章 9 模板 10 枚）
>
> 沙盒族的关键难点是「本仓不写 sandboxPerm，真实档该分区为空」，但参考存档 `D:/develop/ref/LocalArknights/user.json` 带完整 `sandboxPerm.template.SANDBOX_V2.sandbox_1`：127 个节点、baseLv 8、bossKill 17、cook.book 53、tech.unlock 54、quest.complete 含 `mainline3c`、build.animal 满仓、`riftInfo.difficultyLvMax` 为 `{"hunt_dungeon_1":7,"random_dungeon_1":7}`。它不能当勋章 val 的 oracle（该存档 1570 枚章全是 `val=[]` 的占位），但足以逐字段校准读取口径。
>
> 两个口径被实证推翻：`Sbv2PassRiftLevel` 的参数 `difficulty_3` 不是 `difficultyLvMax` 的键（键是陌域地图 id、值是最高通关难度），要解析出 3 后与值比较；`Sbv2CatchAnimal` 的参数 id 是 `sandbox_1_animal_17;sandbox_1_animal_7`，与节点上待捕的 `enemy_*` 不是同一套命名空间，正确来源是 `build.animal` 的已捕获库存。`Sbv2PassRiftCount` 找不到探索次数（`riftInfo` 只有 teamLv/fixFinish/reserveTimes/difficultyLvMax），与 `Sbv2BattleFinishWithChar` 一起按「无数据源」跳过，不伪造进度。
>
> 验证 61 项断言：真实档 26 枚沙盒章零差异（全场变更只有时间驱动的 JoinGameDays）、九个模板各自的正反例与不夹目标、无 sandboxPerm 分区不 panic、二次同步稳定、半程条目只改 val 不点亮。

> **第一百四十九切片（危机 V2 confirmMissions 重复发币修复）
>
> 第一百四十六切片的取证探针抓到一处真实经济缺陷：同一份商店币既累加 `crisisV2.shop.coin`，又被塞进 `grant_rewards` —— 后者的未知类型默认分支走 `inventory_add`，于是币在库存里凭空多出一份，响应条目再与发放结果按 id+type 合并，客户端看到 600 而存档只 +300。修法是把「记档」与「发放」两个通道拆开：币只走 `shop.coin`，响应仍合成一条币条目（数值等于增量），其余奖励照旧走统一发放管线。
>
> 同轮还修掉一个隐性的副作用：`store_crisis_v2` 原来无条件写回，`ensure_crisis_v2_root` 会补齐 `currentSeason` 等缺省键，导致对真实档的空调用也产生 delta。改成 `claimed` 门控后，「没有节点迁移」的调用真正零副作用。WAL 格式与 shard 接线未动——重放复用同一个函数，所以修复自动覆盖重放路径（kill -9 后 `shop.coin` 不翻倍）。
>
> 验证 106 断言：单币/多币/仅币三条路径、响应与状态增量一致、无假币残留、真实档空调用逐字节零差异、四个相邻端点回归、SIGKILL 重放幂等。
> **第一百五十切片（商店凭证区月度轮转：LS/HS/CLASSIC/ES，真实档首同步不再误清购买历史）
>
> economy 审计 B1「限购/购买记录永不重置」是玩家可见的经济缺陷：资质凭证区官方每月 1 日 4:00 清空购买记录并重置库存，而我们全仓没有任何轮转，玩家首月买满后永久不可再买。本轮按 PRTS 原文取到四个凭证区的官方周期（LS 每月全清；HS 的寻访/中坚凭证、加急许可、模组数据块每月 4:00 刷新；CLASSIC 的中坚凭证每月 4:00 清除；ES 的模组数据块每月月初重置 4 次），内容包与 `shop_client_table` 都没有「限购周期/重置时刻」字段，所以实现只能是「全局规则 + goodId 前缀族」，而不是逐商品数据化。
>
> 轮转做成惰性、幂等、重放一致：存档里记 `dnExt.shop.lsResetMonth`，同月与时钟回拨都不动档；**基线缺失时先按 `shop.LS.curShopId` 反推存档月份**——同月只记基线、能证明落后才清、无法反推就保守不清。这一条是旧实现的真 bug：无月键时无条件清 `shop.LS.info`，导入真实档首同步就会丢 14 条购买历史。跨月清理只清官方有周期的那几块（LS.info、HS.info+progressInfo、CLASSIC.progressInfo、ES 的 `ES_xShdShopMonth*` 条目），常驻/批次商品（REP、ES 信物）无数据源不做，宁可少清不发明语义。
>
> 验证 241 断言：真实档同月首同步逐字节不变、跨月按官方重置、04:00 前后 1 秒边界、回拨 no-op、kill -9 重放不翻倍；另分清「数据源缺失」（无法数据化）与「实现偷懒」（有数据没读）两类结论，后者不该记在 B1 名下。
> **性能优化轮（building/sync 的结算与编码快路径，响应逐字节等价）
>
> `/building/sync` 是每玩家每秒一次的端点，客户端必须拿到完整 building 才能渲染倒计时，所以「少发」不是选项，只能在每秒都跑的结算与编码里省。带 PROF 打点实测服务端约 956µs/请求（tick 310 + encode 357 + gzip 289），gzip 已是最优实现，热点落在 `accrue_trading`（每间贸易站整对象克隆/重建，131µs）与 JSON 编码。
>
> 保留的改动都是**输出等价变换**：trading 走标量叶子快路径（只有真要生成订单才回落对象级逻辑）、`array_len` 扫原始字节、`write_i64` 两位 LUT、对象编码前缀缓存、`encoded_eq` 的 Int/Float 等价判定。撤掉了两项「看起来更划算」的：整值浮点归一成整数叶子（会让 `get_i64` 从 `None` 变 `Some`，QA10 用它复现了会客室 speed 220→160 的语义回归）、整值浮点写整数文本（1344 处 wire 字面量漂移，语义等价但让逐字节回归门失效）。
>
> 验证用「干净 HEAD vs 定稿」双口径：frozen 响应逐字节等价 4/4 PASS；realtime 交错 B/A/A/B 的服务端 CPU/请求 723.6µs → 604.2µs（−16.5%，两对同向），syncData p99 −21%，真实时钟 buildingSync gzip p50 −11.7%。frozen 口径下 BodyCache 命中直接返回缓存字节，对本轮优化不敏感——这既是测量方法问题，也是「先想清楚优化在不在关键路径上」的问题。

> **第一百五十二切片（官服存档全分区对拍：首同步不再洗掉商店购买记录、tower 奖励周期语义按官服口径）
>
> 第一百五十一切片把 oracle 换成了官服存档，但只验了 medal 分区。这一轮把对拍面扩大到**全部 60 个存档分区**：同一个官服档 seed 进来，`frozen_time` 设成抓取时刻，跑一次 `/account/syncData` 后与官服文件逐键 deep-diff。修复前 55 个分区逐字节一致（mission/building/troop/inventory 全对），只有 5 个分区 55 条差异——于是问题被精确压到 shop（47 条）与 tower（4 条）两处。
>
> shop 的 47 条差异不是语义缺口，而是**我们的轮转逻辑把官服档当成跨月**：`refresh_monthly_shop` 用 `shop.LS.curShopId` 反推存档月份（`N=(year-2019)*12+month-4`），官服档 `lggShdShopnumber90` 被算成 2026-10，于是首同步就清掉了 HS.info 31 条。调研用官方 `getLowGoodList` 抓包（2026-11-08 返回 `number91`、`shopEndTime=2026-12-01 03:59:59+08`）证明：编号是服务端**在列表请求时**按当前时间生成、syncData/登录不推进，存档 90 只代表该账号 11 月后没开过这个区。修法因此是「删掉反推 + 首见只记基线 + 轮转移到列表端点」，并且把月度重置从「整块清数组」改成「只归零当月商品编号的 progress key」——官服档 HS.info 31 条里有 30 条是 `count=0` 的常驻皮肤结构项（新号模板 `defaultSyncData.json` 就带 HS/CLASSIC 各 29 条），整块清空等于洗掉玩家的常驻购买记录。
>
> tower 的 4 条差异暴露的是三个方向相反的错误：`period.items` 官方是**本周期已入库累计数**（参考实现 `tower.py` `items += reward`、客户端 `ZoneHomeClimbTowerToDoModel` 用 items/limit 画进度条），我们当成剩余额度还在周期开始预置 60/24；`cur` 是 0 基，且锚点是赛季内第一个 16 日 04:00 边界（season1 2022-12-15 12:00 与 season7 2024-12-05 10:00 都是中途开赛，直接用 `StartTs` 会多 1，官服两档都是 cur=1）；`outer.squad` 无编队时官方省略字段，我们预建了 `[]`。
>
> 验证：全分区差异 55 → 4（只剩 JoinGameDays、pushFlags、status 两条时间驱动），shop 与 tower 分区首同步逐字节一致；`tmp/s152/verify.mjs` 40 断言 + `tmp/s152/verify-tower.mjs` 18 断言覆盖跨月列表轮转、当月 key 归零/旧 key 保留、syncData 只读、真实档导入不丢记录、扫荡累计封顶与满额零发放。教训：**把对拍面从「一个分区」扩到「全部分区」是性价比最高的验证升级**——55 个分区逐字节一致既证明了既有实现，也把剩余差异压缩到可以逐条根因分析的两处；而「读端点不改存档」这类看似保守的设计，一旦带上了时间推断，就会在首同步就产生不可逆的数据删除。
> **第一百五十三切片（战斗掉落体系：`DisplayDetailRewards` 结算 + WAL 按结果重放）
>
> `battleFinish` 的四个奖励数组此前恒传 `b"[]"`，审计 DEV-2 一直挂着「掉落体系缺失」。这一轮先把内容包摸清：`StageDropInfo` 的首通/通关/通过/完成四个奖励表在 3658 关里**整包全空**，唯一有数据的是 `DisplayDetailRewards`（3101 关 / 13098 条）——也就是说官方客户端的奖励展示表就是唯一可结算数据源。实现按 `DropType` 分桶：dt1/dt8 仍走首通（dt8 源石进 `status.androidDiamond`）、dt2→`rewards`、dt3→`unusualRewards`、dt4→`additionalRewards`、`Type=FURN`→`furnitureRewards`；每命中 1 件（数据没有 Count 字段，不发明数量）。
>
> 概率是唯一没有官服证据的部分：`OccurPercent` 只给频度词，具体百分比沿用参考实现的社区反推（ALWAYS 100 / ALMOST 75 / USUAL 40 / OFTEN dt2 15·dt4 20 / SOMETIMES dt2 3·dt3 4·dt4 1），在 NOTES 里明确标 WEAK；随机源用 battleId+stageId+条目序号哈希（FNV-1a + splitmix64，无新依赖），保证同一场战斗可复现、跨战斗随机。
>
> 崩溃一致性按「WAL 记结果、重放不重掷」：campaign/quest/addon/rune/vecBreak 五条 finish 的 payload 记录本次实际入账的四类掉落，重放直接按载荷发放；否则重放会重新掷概率导致掉落漂移。验证 109 断言，覆盖真实档同步零掉落、必发条目分类、概率档边界、演习/失败零掉落、重复 finish、kill -9 恰好 +1 与首通 dt8 仅一次。

> **第一百五十四切片（buildRoom 上限/产能投影复核：重复任务，无代码改动）
>
> 这一轮唯一「无事可做」的切片：任务照 `docs/audit/building.md:110-114` 的「DEV-2 未修」正文生成，但同一文件上文就有「DEV-2 已修（第八十九切片）」记录，实现 commit `a16748d` 早在 2026-11-09 就落地（MaxCount 校验、capacity 投影、升级/降级重算）。独立探针 60 断言复核后确认行为与参考实现一致，**刻意不改**：把「upgradeRoom 请求即写 capacity」当成新需求会偏离参考实现的升级语义。旧正文已改为指向已修记录的指针，避免以后再派重复任务。

> **第一百五十五切片（加工站资源点生产端与 `&bd` 倍率族：修 6 条假产出）
>
> `workshopSynthesis` 的配方/概率/保底早就实现，缺的是「资源点池子」——技能描述里的产出端没有接进 `resource_points`，导致加工站产出与官服对不上。这一轮补两族：办公室「每个招募位（额外位 = 办公室等级）」、控制中枢「每个 `<$cc.g.sui>` 岁干员进驻在宿舍/活动室以外设施 → `b1+5`，最多 5 名」。更值得注意的是**反向**问题：原解析把 6 条「消费」或「阈值」句式误当成「产出」（制造站/贸易站/会客室/加工站都有），这次重写句式识别（富文本步长、纯数字、「每拥有」、关键词包裹）逐个修掉，并抽出通用 `resource_point_scaled_percent` 供加工站与概率副产物复用。
>
> `&bd` 倍率族按纪律**不实现**：778 条 buff 里 19 条含 `&bd`，全部不属于 WORKSHOP 配方技能（WORKSHOP 109 条内 0 实例），没有数据实例的语义不发明；加工站唯一的资源点消费 frost 走通用解析，静态探针给出 1.5/1.55/1.6/1.65/1.7 五档。任务事件本就在分片层实时与 WAL 重放两条路径接线，本切片只补证据。验证 90 断言，含真实档首同步零差异、办公室 Lv3/Lv1 投影与 unassign 归零、300 次合成的事件入库与副产物比例、kill -9 不双发。

> **第一百七十二切片（集成战略 rlv2 首批 4 路由：建局 / 选分队 / 选招募组 / 放弃）**
>
> 契约里 37 条 `/rlv2/*` 全是 `implemented:false`，真实存档 `rlv2` 129KB 但服务端零读写。这一片只做不依赖地图生成的链，`finishEvent` 与 zone1 生成留第一百七十三切片。
>
> 数据口径全部回到内容包：Init 行按 `(ModeId, ModeGrade, PredefinedId)` 三元组选中（`ModeGrade` 可 null、null 行按 0 比），开局分队候选只有 `InitialBandRelic`（没有 Bands 表，`BandRef` 是升级组），招募组只有中文 `Desc`，模块初值按 `Modules.<theme>` 的组件是否存在（rogue_1 空、rogue_2 san/dice、rogue_6 gridZone/weather/scrap）。`outer.<theme>` 只补缺失键，已有存档不重写。
>
> 抓包给了两条可逐值对拍的 golden：`chooseInitialRelic select="2"` 得到 `r_0=rogue_2_band_22` + `dice.id=rogue_2_dice_5` + `maxLevel 11`；`chooseInitialRecruitSet recruit_group_2` 得到 tank/caster/sniper 三张券。两者都逐字节对上，说明「候选过滤 + 分队 Buff 应用 + 券组选择」三处解析正确。放弃按官方僵尸态把 `current` 八节置 null（不是 `current:null`）。
>
> 取值：`finishEvent` 必进层地图，官方生成按主题 adapter 有硬编码排布，没有真机抓包定不死 zone 键（1000+ vs 层号）与列数，硬写会产出一张客户端不认的地图，因此只落 S1 开局；不叠科技树与难度修正，抓包里的 veteran 数值不当作公式。
> **第一百七十三切片（syncData 刷新门控：用「状态版本号 + 游戏日 + TTL」做缓存失效）**
>
> `refresh_missions` + `refresh_medals` 是**回算型**刷新：1679 枚勋章逐条按存档算一遍 12ms，状态没变时纯幂等。它们原来挂在每次 syncData 上，于是客户端每 15~30s 一次的同步都在做同样的工作；更糟的是 WAL 重放逐条重放 syncData 记录时也各回算一次，崩溃恢复时间随同步次数线性增长（400 条 ≈ 3.4s）。
>
> 这一片给刷新加门控：把「刷新后的版本号、刷新时刻、04:00 游戏日」写进 `dnExt.sync.refreshGate`，下次同步版本号吻合（门控写入自身 +1）、游戏日相同、距上次 ≤60s 就跳过。**正确性靠 `PlayerState::version()`**：任何真实写入都会 +1，所以「有变化」永远不会被跳过；重启后版本号归零必然重算一次；跨 04:00 由 day 失配兜住。门控对 live 与重放**同一套判定**，所以重放不再是线性开销。
>
> 结果：稳态 syncData 15ms → 2ms（p50 14.89 → 1.84ms），kill -9 重放启动 3.4s → 0.31s；rules 层命中门控 0.001ms，写入后仍 12.4ms（证明失效是即时的）。代价是纯时间窗类勋章最多晚 60s 生效——这是有意的上界，换取的是不再把 12ms 花在幂等空转上。
> **第一百七十四切片（rlv2 4 路由审计 + 契约元数据：官方 wire 的兼容字段不是客户端字段）**
>
> 第一百七十二切片把 rlv2 开局链做出来时，`giveUpGame` 的无对局分支回 `result:1`——那是从「有/无对局」推断出来的形状。这一轮审计把官方真实客户端抓包翻出来对拍：僵尸态两条样本（474B / 212B）都是 `{result:"ok", modified.rlv2.current:{8 节 null}}`，而 2.7.71 的 `RoguelikeTopicGiveUpGameResponse` **只有基类 `PlayerDeltaResponse`、没有 result 字段**。结论是两条：无对局也回 `"ok"`（官方 wire 恒定，不看有没有对局），并且这个字段客户端根本不读、只是兼容占位。
>
> 同一轮把 `misc.md` 挂了几十轮的契约元数据缺口补掉：reslock 的 lockInventory/lockConsumable、templateTrap/setTrapSquad 在 `type-map.json` 里是 `null/plain`（与 `endpoints.json` 的 delta 矛盾），performanceStory 是 `None/Plain`（客户端请求类其实存在）。修法不是改启发式规则，而是走 `contracts/type-overrides.json` 的手工覆盖出口（每条必须带 evidence 说明启发式为何不命中），重新生成后 type-map 从 185 → 192 request+response、未匹配 155 → 147。`/performanceStory/startStory` 的 response 仍然保持 `null`：2.7.71 CS 树里只有 abstract `ExaminResponse`，没有具体响应类——**「没有类」时 null 才是对齐，「猜一个类」反而是污染**。
>
> QA17 又抓出一层：切片171 手工改过 `type-map.json` 的 12 条 `/user/*` 映射，但从没写进 overrides，于是本轮全量重生成把它们冲掉（4 条变 null、6 条 `fields=[]`、`checkIn`/`login` 字段错乱）。`type-map -Check` 是绿的——它只校验「工作区文件与当前生成器自洽」，不校验「与上一提交语义连续」。修法是给 OverrideDef 增加 `request_fields`/`response_fields`（类名解析不到字段时手工落字段，例如类在 `Torappu.UI.*` 子目录、或 HGSDK 与 Torappu 同名类并存），把 12 条按 HEAD 逐项持久化，再重生成；回归 diff 只剩 confidence（exact → manual-override）。**教训：生成物的手工修正必须落在生成器的输入里，不能只落在生成物里。**
>
> **审计覆盖本身也要对账**：本轮把「按路径去重已审 310 / implemented 314」的差集重新算了一遍，发现此前只有 rlv2 4 条被记为未覆盖，实际 `/char/changeMarkStar` 与 `/retro/` 3 条也从未审过——补审立刻抓出一个真缺陷（见下），说明「未覆盖率」是审计的第一类指标，不能靠记忆维护。
>
> **补审抓到 M1：奖励类型分派缺两个分支**。回溯轨迹 1_3 发 `UNI_COLLECTION`（家具收藏包 `uni_set_pizza`）、1_5 发 `PLAYER_AVATAR`，而 `grant_reward` 只认 FURN/CHAR/…，其余全落到 `inventory_add`：16 件家具没到账、头像没写 `avatar.avatar_icon`、还把 `uni_set_pizza`/`avatar_activity_GK` 这两个「不是物品的 id」写进 inventory。修法照参考实现 `inventory.ts:646-676` 的「类型转换转发」范式：PLAYER_AVATAR 直接写 `{ts,src:"other"}`；UNI_COLLECTION 读内容包 `item_table.UniCollectionInfo[id].UniqueItem`（实测 55 条、内容物全 FURN），按枚举名逐条递归发放、响应 items 也展开；`retro_trail_reward` 改走 `grant_rewards` 才能拿到展开后的 items。**同一个 `grant_reward` 被任务/邮件/活动/回溯共用，所以这类缺陷不是「一个端点坏了」，而是所有奖励管线在遇到新 ItemType 时都会静默丢奖励——新增类型时必须先查参考实现的 handler 表。**
>
> 新增 `docs/audit/rlv2.md` 逐条判定 4 条路由：3 OK / 1 WEAK。OK 的依据是两条抓包 golden（选分队 `r_0=rogue_2_band_22`+`dice=rogue_2_dice_5`+`maxLevel 11`；选招募组 tank/caster/sniper 三券）；WEAK 是对局中放弃缺官方 17KB 结算 pending（`state=PENDING` + `GAME_SETTLE` + `record.brief`）——那要等 `finishEvent`/`gameSettle` 才有结算数据可写，硬造会让客户端停在无法收尾的 PENDING 态。验证 `tmp/s176/probe.mjs` 51 断言（含无对局不写 WAL、错误请求不写档、kill -9 两轮重放），回归 s174 54/0、s175 19/0。
> **第一百七十七切片（rlv2 moveAndBattleStart / battleFinish：编号是「创建次数」，战报只有 data 权威）**
>
> 战斗闭环的两个端点被 404 挡了很久，这一轮补齐。开战请求里 `stageId`/`squad` 都是客户端本地选择，**权威只有 `to` 坐标**——服务端按 `to` 从当前层地图取节点，节点没有 `stage` 就用内容包 `Stages` 前缀 `ro{N}_{n|e|b}_{zone}_` 键控挑一个写回去（连同 `fts`）。这不只是「少读两个字段」：把客户端传的 `stageId` 当权威会让重放依赖请求体里一个可伪造的串，而 `to` 加 WAL 里的 `ts` 就能把「挑哪个关卡」变成输入确定的纯函数。
>
> 结算请求里 `battleLog` 是 base64+ZIP 的 Journal、`data` 是 AES-128-CBC 战报，只有后者有 `completeState`。密钥不是常量：`key = md5("pM6Umv*^hVQuB6t&" + pushFlags.status)`（`loginTime` 存在玩家档里），`data` 是 hex(密文 || IV)。我们直接复用 `tower.rs` 里已经验证过的解密路径，而不是另写一份——**同一套加密格式在仓库里只应有一个实现**，否则下次格式细节修正会漏掉一族端点。`completeState>=2` 判胜（2 非完美 / 3 三星），三星额外 +3 经验并累加 `conPerfectBattle`。
>
> 最值得记的是 pending 的 `index:"e_N"`。它看起来像「第 N 个待办」，实际把同一账号的抓包按 seq 串起来会发现它是**事件创建计数器**：`createGame` 造 `e_0..e_2`（带支援 `e_3`），之后每发一次招募券新建一个 RECRUIT、索引继续加，`finishEvent` 造 `PREDICT e_6`，开战造 `BATTLE e_7`，结算造 `BATTLE_REWARD e_8`，一层层走到 `GAME_SETTLE e_22/e_45/e_55`。所以编号既不等于消费数、也不等于 `pending` 长度，wire 里还没有任何字段能表达它——**这类「客户端可见但服务端私有」的计数器必须自己持久化**（落 `dnExt["rlv2","eventSeq"]`），否则崩溃重放会把新事件重新编号成 `e_0`，与客户端已缓存的索引冲突。教训：先把编号规则从抓包链里证明出来，再决定要不要硬编码。
>
> 奖励组是这一片唯一主动留下的 WEAK：每关的 `rewards[]` 分组、金币公式、藏品/招募券概率只存在于参考实现 `battle.ts:664-1230`，没有任何内容包表或官方样本能证伪/证实（`show` 的 1..14 语义也不明）。硬编一套看起来合理的奖励比空 `rewards` 更糟——**空骨架至少是「未实现」，假奖励会污染经济且难回溯**。同理，胜利后地图展开官方发生在 `finishBattleReward`，本片不写 `map`；终战判定用 `zone_end || node.type&4`（zone1 唯一的 BATTLE_SHOP 终点带 `zone_end`，boss 节点靠类型位）。
>
> 探针这轮踩了三个坑，都是「加断言时才发现测量本身有副作用」：① `syncData` 自己会写 WAL（刷新 `pushFlags`），WAL 字节断言之间夹一次 sync 就会假失败；② 无局调用 `battleFinish` 会先解密再判状态，想测「当前没有进行中的战斗」必须用正确 `loginTime` 加密的合法战报；③ 真实 zone1 没有 boss 节点，终战分支只能用合成档（最小合法 `rlv2.current`）验证。**先想清楚每个断言在测什么副作用，再写断言。**
>
> **第一百七十八切片（rlv2 chooseBattleReward / finishBattleReward：背包在 current 下，不在 player 里）**
>
> 官方存档的 `rlv2.current` 是 `{player,record,map,inventory,game,troop,buff,module}` 八节，`inventory`/`module`/`buff` 与 `player` 平级。第一版把奖励写进 `player.inventory`，探针在「钥匙 5→4」处立刻炸：种子档的钥匙在 `current.inventory`，实现读不到 ⇒ 所有背包类奖励都写进了玩家自己新造的假背包。**发奖函数必须以 `current` 为单位传参**，`player` 只是它的一节；同理 `DICE_POINT` 写 `current.module.dice.count`、`CAPSULE` 写 `current.buff.capsule`。
>
> 其余口径：未知奖励组/已领取组静默返回（官方无错误码，参考实现同口径）；`done` 先置 1 再发奖（重放幂等靠它）；EXP 走 `PlayerLevelTable` 循环升级但**无三星 +3**（三星加成在 battleFinish 已结算）；奖励**生成**只有参考实现单源，本片只消费不生成。
>
> **第一百八十一切片（rlv2 moveTo：非战斗节点与 key 边）**
>
> 1. **moveTo 的权威输入只有 `to`**：51 份官方响应里请求恒 `{to:{x,y}}`；服务端按坐标找当前层节点、校验 next 邻接、写 `cursor/trace/state`，响应只回 `current{player,map}`（key 边再加 `inventory`）。
> 2. **`position=null` 是层入口而非异常**：入口列的合法 x 是该层最小 x 列；把 null 当「任意位置」会让客户端越过入口列直接跳到中段。
> 3. **层推进属于 `selectChoice`/事件结算，不属于 moveTo**：moveTo 只产 SCENE/BATTLE_SHOP 事件；把 `{zone+1,position:null}` 写进 moveTo 会让层终点在事件未结算时提前开新层。
> 4. **内容包没有商品与选项权重**：BATTLE_SHOP 的 `goods/priceId` 与 SCENE 的选项子集只能从抓包拟合，必须标 WEAK 并写清偏差，不能冒充官方数据。
> **第一百八十七切片（rlv2 BATTLE_SHOP：价格是 ceil 不是 floor，折扣与「保留折扣」是两个字段）**
>
> 半价店把 `priceCount` 写成 `cost/2`，在成本为 1 的 boss 藏品上直接算成 0——r3 的 371 条抓包快照全部是 `ceil(origCost×0.5)`（4→2、1→1）。**价格永远向上取整**，否则「1 金币藏品」会变成免费。
>
> 第二条：`_retainDiscount` 不是实付折扣。r3/r4 半价店的 `_retainDiscount` 恒为 1，折扣由 `displayPriceChg=true` 表达；r2 则把每件的 `rd`（0.4/1/1.5）写进 `_retainDiscount`、`displayPriceChg` 只在 `rd≠1` 时为真。把两者混成一个字段会让客户端显示价与实际扣费不一致。
>
> 第三条：r4 的 `recycleGoods` 与 `bank.withdrawLimit` 只在 r4 抓包里出现，内容包没有回收价表——价格 1/2 与条数只能按 122 份快照分布拟合并标 WEAK；没抓包的主题（r1/r5/r6）宁可沿用旧口径也不猜。
> **第一百八十五切片阶段2（rlv2 gameSettle：结算是 pending 事件，端点只消费）**
>
> 结算不是「在端点里算分」，而是 `giveUpGame`/`battleFinish` 压一个 `GAME_SETTLE` pending、端点只消费它：失败、放弃、终战三条路径共用同一段生成代码，WAL 重放只需空 payload + 已落盘的 `brief/record` 就能复算 `outer` 记账。把结算逻辑放进端点会让三条入口各写一份，且重放要记录全部输入。
>
> 第二条：`popReport=success==1` 与 `detailStr` 一起压进事件——客户端用它们渲染结算页；`detailStr` 是 base64+zlib(stored)，本仓没有压缩依赖也要保证字节形状对得上（客户端 inflate 后才解析）。
>
> 第三条：`covered` 口径按客户端 `ServiceCode.cs` 算——`/rlv2/gameSettle` 与 `createGame`/`giveUpGame` 同属 topic 级常量（客户端没有），所以端点数 +1、covered 不变（322）；审计里不要为了凑 covered 伪造 service-code 行。
> **第一百八十六切片（rlv2 diceChoice：骰子事件只消费队列头部，重投是「同组档位」不是重掷全部）**
>
> 骰子事件的协议约束藏在客户端行为里：`RoguelikeDicePage._EventOnComplete` 只在 `pending[0]` 是 `DICE` 时发请求，所以服务端必须严格校验「头部就是 DICE」并只消费它——把 DICE 当普通事件在队列里任意位置查找，会让后面的事件被提前结算。
>
> 第二条：**发奖会改 pending 队列**。LEAVE 的 `result.reward` 里可能含招募券，发奖时 `RECRUIT` 会**前插**到队列头部；第一版按位置 0 删除 DICE，删掉的正是新插进来的 RECRUIT。正确顺序是「先发奖、再重读 pending、按事件 `index` 精确移除」。这类「结算副作用改变自身输入」的坑，靠单测很难覆盖，只能靠真实链路的 delta 断言。
>
> 第三条：**重投不是重掷全部，而是同组档位重选**。官方 19/19 REROLL 样本都符合「按 `DicePointMax` 升序取第一个 `roll <= max` 的事件」，且骰面数来自 `module.dice.id → Dice.DiceFaceCount`（12 面骰 25 次重投出现 >6 直接证伪硬编码 6 面）。S 阶段只重选事件、不重生成 mutation/reward/virtue（旧结果只进 `_history`），因为官方唯一 REROLL 样本的旧结果没有 mutation，无法验证效果重生成，宁可留 WEAK 也不猜。
>
> 第四条：**随机必须可重放**。种子用 `seed(now, theme, "dice-reroll|index|history_len|group")`，实时路径与 WAL 重放共用 `record.ts`，kill -9 前后 `current` 逐字段一致且不重复写 op229——「随机端点」的 WAL 重放正确性不靠记录结果，而靠把随机输入全部显式化。
> **第一百八十四切片（rlv2 招募链：枚举序号不是位掩码，字符串 key 与数字 instId 不能混用）**
>
> 招募券的 `ProfessionList` 存的是 `ProfessionID` **枚举序号**（WARRIOR=0/SNIPER=1/TANK=2/MEDIC=3/SUPPORT=4/CASTER=5…），而 `character_table.Characters[].Profession` 是 `ProfessionCategory` **位掩码**（`1<<ProfessionID`，术师=32）。两者直接相等比较会让「坦克票」拿到 42 个狙击、术师票 0 个候选——这类「同名不同编码」的数据坑只有按位掩码还原才能通过票池非空/职业分布的断言。
>
> 第二条：**同一个「编号」在两个容器里是两种类型**。`troop.chars` 的 key 是 `"1"/"2"/"3"` 字符串、`instId` 是数字 1/2/3（官方抓包），而 `recruitChar` 响应里的 `chars[0].instId` 保留的是**选项号字符串**。把两者当同一个值会让客户端选中项与队伍实例对不上；实现里分开处理（响应原样回候选、入队时重编号）。
>
> 第三条：**候选形状按抓包而不是参考实现精简**。参考实现把 `skills/equip` 清空，官方抓包 res1051 的 `chars[0]` 与 res1049 候选逐字段相等；实现保留 `skills/equip/currentEquip`，并把 E2 干员首次招募降为 E1 满级（`gamedata_const.MaxLevel[rarity][1]`、`exp=0`）。希望成本曲线内容包没有表，只能按参考实现拟合并标 WEAK。
>
> **第一百八十五切片（rlv2 gameSettle：结算是纯函数，先对拍抓包再接网）**
>
> 结算同时改 `current`（清空八节）与 `outer`（bp/buff 记账），还要生成 17KB 的 `detailStr`——把它先做成**不接网的纯函数**，用 6 份官方抓包的 pre/expected 逐字段对拍（48 断言），比先接端点再调试快得多，也让阶段2 的接线只关心 WAL/契约/forced delta。
>
> 第二条：**浮点常量要按抓包字面量写**。官方 `buff=1.2000000000000002`，而 `1.0+0.2` 在 f64 里恰好等于 1.2，拼不出该值；factor 从内容包 f32 读入时必须按最短十进制串解析（`1.2f32 as f64` 会变 `1.2000000476837158`），否则 score/bp 会整体偏移。
>
> 第三条：**zlib 压缩不是必须的，inflate 兼容才是**。rules 依赖里没有 flate2，用 zlib stored block（0x78 0x01 + BTYPE=00 + adler32）客户端同样能 inflate；体积偏大是已知 WEAK，先不为此加依赖。
>
> **第一百八十三切片（rlv2 迷雾：公开面与真值必须分离，揭示可回退）**
>
> 迷雾不是「少发几个字段」，而是**两套地图**：客户端看到的 `type=256(UNKNOWN)+visibility` 只是渲染提示（2=战斗位、1=普通位），真实 `type/stage` 存在服务端私有 `dnExt.rlv2.truth`。把真值写进 wire 等于免费开图；把 masked 节点当普通节点又会让客户端点不动。第一版在旧档（无 truth）上试图「猜」真实类型，结论是**宁可直接 400「迷雾节点缺少关卡信息」也不猜**——猜错会开出错误的关卡，比报错难查得多。
>
> 第二条：**揭示是可回退的**。1701→1703 证明官方会把「不在当前 vision 窗口、也未访问」的列重新隐藏；单调揭示会让客户端提前看到未来布局。实现因此把揭示做成 `recompute_fog` 纯函数（visited(fts>0) ∪ [cursor_x, cursor_x+vision) ∪ BOSS 列），每次响应重算，而不是在旧值上叠加。
>
> 第三条：**预分配而不是重放随机**。`finishBattleReward` 要把 `cursor` 邻接的战斗节点 stage 写进公开地图，但 WAL 重放时没有 `now`/RNG 可用；做法是生成层时就把隐藏战斗节点的 stage 预分配到 shadow，结算时只做拷贝，重放因此逐字节确定。
>
> 第四条：**vision 是账本不是显示值**。rogue_3 的 key 边扣的正是 `module.vision`（`UnlockRouteItemId=rogue_3_vision`），照搬「扣 consumable」会误报钥匙不足；vision 初值来自分队 `immediate_reward`，难度 `modeGrade>=12` 再进 zone1/3/5 各 -1。

> **第一百八十二切片（rlv2 selectChoice：层推进判据是「本层最大 x 列」，不是 zone_end）**
>
> 第一百八十一切片留下一条错判：以为层推进只发生在 `zone_end:true` 的节点。89 组官方 selectChoice 抓包把这条推翻了——n=243 停在 `(4,1)`（本层最大 x 列）的节点是 **WISH type=512**，不是 zone_end；n=159/343 停在 x=3/2（<max）则一律 WAIT_MOVE。结论：**层末的判据是「本层最大 x 列」，不是节点标志位**；抓包能同时证伪「参考实现这么说」和「上一轮我们这么以为」。
>
> 其余口径：WISH 的 `choiceAdditional[choice].rewards` 不下发 items，而是塞进随后 DICE 事件的 `dice.result.reward`；`GAME_INIT_SUPPORT` 的 scene 在 `content.initSupport.scene`（不是 `content.scene`），结算后只移除 SUPPORT 事件、`player.state` 保持 INIT；发奖后按 event index **精确**移除旧事件（`gain_recruit_ticket` 会前插 RECRUIT，按位置删会删错）。
>
> 另一条工程教训：**no-op 不要写 WAL**。`chooseBattleReward` 对未知组/已领组/sub 不匹配都返回成功（官方无错误码），第一版无条件记 op222，WAL 从 66B 涨到 151B 且重放时要再判一次；改成返回 `changed: bool`、只有 true 才记，重放路径语义不变。

> **第一百八十切片（rlv2 地图 2..7 层：zone1 冻结、同 seed 可复算）**
>
> 扩展生成器时把 zone1 的输出锁成硬门，比「看代码觉得没变」可靠：`tmp/s180/verify.mjs` 先对 HEAD 跑 24 条 zone1 基线，再要求新生成器逐字节相同。层间种子用 `fnv1a(seed,"map|zone|{theme}|{zone}")` 重新派生，保证「同 seed 同层同结果」与「层间不相关」。没有抓包的层（rogue_1/4/5/6 的 ≥2 层）只能按参考实现投影，必须在文档里写明是投影而不是官方形状。
>
> **第一百七十六切片（rlv2 confirmPredict：没有对局时 player 不是缺失，而是 state=NONE）**
>
> `finishEvent` 让 rogue_3 停在 `PENDING + pending=[PREDICT]`，`confirmPredict` 是这条链的下一步：官方 15 份抓包都是「空请求体 → `playerDataDelta` 只含 `current.player`（`PENDING`→`WAIT_MOVE`、删 PREDICT），其余 player 字段逐值不变」。
>
> 实现里最容易写错的是**「没有对局」的判据**：真实档 `user.rlv2.current.player` 永远存在，只是默认对象 `state:"NONE"`。第一版沿用「player 缺失即无局」，于是无局请求回的是「当前没有待确认的预测」——错误文案不会让客户端崩，是探针把它抓出来的。结论：**状态机判断要落在 state 上，不要落在对象是否存在上**；同类默认值（`cursor{zone:0,position:null}`、`toEnding:""`）也不要当有效数据。
>
> 另一个取舍是 delta 的「上下文节」：官方把 `record`/`map` 一并放进 `modified`（内容不变），我们只写 `player`。客户端本来就持有这两节，语义等价，但响应节数比官方少——这类「无害但不逐字节一致」的差异按 WEAK 记，不硬造重写逻辑。
>
> 崩溃一致性按普通 outbox 处理：op219 payload 为空（纯状态迁移，可由当前档重算），重放必须幂等——重放后再调 `confirmPredict` 得到 400，不允许把 `WAIT_MOVE` 回滚成 `PENDING`，也不允许重复消费 PREDICT。

> **第一百七十五切片（rlv2 finishEvent：地图生成器必须同时是重放器）**
>
> `finishEvent` 是开局链的最后一步：没有它，客户端选完分队/招募组后点「进入第一层」就断。官方取证有 12 份真实客户端响应，参考实现 `map.ts` 也有一整套生成算法——但**两者在 zone1 布局上冲突**：官方 rogue_1 zone1 是 6 列 13 节点（1/3/1/4/3/1），参考实现是 4 列 7 节点（x2 硬编码 2 个 INCIDENT、x3 一个 SHOP）；官方 rogue_2 中间列会出现 3 节点，参考实现受 `yMax[1]=2` 限制永远最多 2；官方 rogue_3 起点固定 2 个战斗节点、终点固定 2 个 `BATTLE_SHOP`。按既定证据优先级（内容包 ≈ 官方抓包 > 客户端 wire > 参考实现），全部按抓包实现，把参考实现降级为「边/类型权重/rogue_4/5/6 形状」的线索。**教训：参考实现是另一个人的复刻，它对官方行为的描述只在抓包没覆盖的地方最有用。**
>
> 抓包还给出节点字段的**白名单**：`index/pos/next/type` + 可选 `stage/visibility/zone_end`，没有 `refresh/hidden`（参考实现有）。多写字段客户端不会报错，但会让「与官服逐字节对齐」这件事永远做不到；所以生成器只写白名单字段，并让探针把「字段 allowlist」当成硬断言。
>
> **地图是随机结果，但重放必须是确定的**。实现上把生成做成纯函数 `generate_zone(pkg, theme, zone, seed)`，随机全部来自 `splitmix64 + FNV-1a(seed, key)` 的键控序列，seed 由 `(now, theme, modeGrade)` 派生——因为 WAL 重放时 `record.ts` 就是这个 `now`，所以「createGame → 崩溃 → 重放 finishEvent」和「不崩溃直接 finishEvent」得到逐字节相同的地图，不需要把整张地图塞进 WAL payload，也不需要额外持久化 run seed。这是「生成器与重放器同构」的做法：**只要输入都在 WAL 里，随机函数就必须是它们的一个纯函数。**
>
> 状态机按主题分叉：rogue_1/2 → `WAIT_MOVE` + `pending=[]` + `cursor{zone:1,position:null}` + `trace=[]`；rogue_3 → 停在 `PENDING` 并压入 `PREDICT e_6`（客户端先做预测再走图），同时非起点列下发 `type=256 + visibility(1/2)`（迷雾）。官方响应里还有 `record`、rogue_3 的 `module.totem.predictTotemId`/`vision`、`innerMission`、`population.cost`，本切片没写——这些依赖预测/迷雾/节点任务/结算切片，判定 WEAK 并在审计文档里逐条列清，而不是假装对齐。
>
> **第一百七十一切片（用户系统 wire 打磨：`/user/login` 独立 HGSDK 响应）**
>
> `/user/login` 原来复用 `/account/login` 的 `login_body`——那是 `Torappu.LoginResponse` 的账号形状（`secret/majorVersion`），而客户端该路由读 `HGSDK.LoginResponse` 的 `token`（必读）、`role`、`isAuthenticate`、`isMinor`、`needAuthenticate`、`isLatestUserAgreement`；登录成功后客户端拿不到 token，后续 `auth`/`syncData` 链断。根因是审计初期把两条路由的响应类当成同一个。
>
> 修法：单独生成 `user_sdk_login_body`（空账号 result4、空密码 result1、成功体给 token/role/isAuthenticate/isMinor/needAuthenticate/isLatestUserAgreement；`issuedAt/expiresIn` 是 DateTime 服务端字段，参考实现同样省略）。`guestLogin` 从固定 `{result:3}` 改为映射固定账号成功（官方游客入口可用；参考实现回 3 是桩），返回的 `token` 可直接过 `/user/auth`。短信/注册补 `role/issuedAt/expiresIn`（客户端类这两字段是 long 秒），改密改绑补 `errMsg` 与 `code`。契约侧 11 条路由请求体按客户端类改（`sendSmsCode` 的 `type` 内部名改 `sms_type` 规避 Rust 关键字），`type-map.json` 的 mappings 按 CS 类字段重写，`/user/checkIn` 响应改为 `CheckInResponse` 的真实基类字段。
>
> 取舍：没有账号库，登录只判「非空账号+非空密码」，不查旧密码/手机号占用/secret 轮换；canonical `/user/auth/v1/*` 与 `/auth` 前缀未实现（参考实现挂了，但客户端实际走哪条需抓包）。验证 38 断言（真实档 + AP_SUPPLY 合成档 + dev 模式），契约计数 310/348/309/348 不变。

> **第一百五十六切片（生息演算 V3 成就桥接勋章：从「无字段」到「只读桥接」）
>
> `Sbv3BattleTaskCount` / `Sbv3ElectricScore` 此前被判「只有当前局字段」跳过。调研重新翻客户端契约后发现可以用 V3 成就字段做**只读桥接**：`sandboxPerm.template.SANDBOX_V3.<主题>.collect.pending.achievement[id] = [cur, max]`、`complete.achievement = [id]`。口径是「complete 取内容表成就阈值（`achieve_3_26`=50 个关卡内任务 / `achieve_2_3`=4000 能源产能）作下界，pending 取 cur，无条目/0 进度不建档」；因为成就阈值 50/4000 都高于勋章目标 20/3000，桥接只能证明「已完成」，不能给完整进度条——自建进度仍需任务领奖事件，而本仓没有 sbv 玩法路由。
>
> 最大的坑是**成就 id 按版本解释**：同名 `achieve_3_26` 在 V2 是「参加 7 次庆典比赛」、`achieve_2_3` 是「部署 8 个种植箱集群」，拿 V2 抓包当 V3 oracle 会直接算错。验证 21 断言：真实档不新增两枚、半程更新既有条目、超阈值点亮、complete 取阈值、0 进度不建档、`fts>0` 冻结、二次同步幂等、kill -9 逐字节一致。

> **第一百六十七切片（`/building/getAssistReport` 自身基建 4 天副手报告日聚合）
>
> 第一百六十五切片只对齐了 4 个 `ts` 桶，三类统计恒空。这次先对官服做受控实验（授权账号、云端场景执行器、每 20 分钟采样）：结算 11 份 3003 + 交付 1 单后响应**逐字节不变** ⇒ 报告日内冻结、只在本地 04:00 日界结算；`time=77760=18×4320`（方案数×CostPoint）精确。据此把 `dnExt.building.assistReport` 做成两层：`cur`（当前游戏日累计，不下发）+ `days.<ts>`（已结算桶，`ts`=该游戏日结束的 04:00），跨日界才把 `cur` 结算进 `days[cur.dayStart+86400]` 并开新 `cur`；读端固定 4 桶、缺桶空对象（不伪造）。数据源是自身基建：制造产出/生产秒、贸易龙门币/订单数、tick 前后 `favorPoint` 快照（浮点叶子用 `get_f64`）。82 断言探针 + 回归全绿，无 WAL/契约改动。
> **第一百七十切片（非内容包配置与状态迁入 redb 三处库）**
>
> 用户口径：内容包 `data/pkg` 之外的 `data/` 都是配置/状态，不能继续留 JSON 文件。分层：① `data/config.redb`（reactor 独占打开，`config` 表；启动时从 shop/crisis/crisisV2/depot/gacha/mail seed 一次性导入 34-35 行，之后库是唯一来源，分片只接收解析后的静态表）；② 玩家订单按 uid 所在分片进 `state.redb` aux（`pay:orders`，durable）；③ 社交独立控制面库 `data/social.redb`（aux 行 `social:state`）。TOML 仍是 bootstrap（库路径/监听/密钥）。
>
> 加载层解耦：`dtnext-rules` 新增 `BlobSource` trait（`DirSource` 读目录、`MemorySource` 从库构建），shop/credit/templateShop/pay/crisis/gacha/mail 的 `from_source`/`load_with_detail`/`load_seed_bytes` 全部走它，旧 `from_dir` 只剩一行委托；`ShardOptions` 的 6 个路径字段换成 `config: Option<Arc<dtnext_store::Store>>`。配置/aux 写均 `Durability::Immediate`（没有 WAL 副本）。
>
> 验证：s170 28 断言（首次导入 34 行、重启 imported=0、删源目录后仍服务、mail seed 35 行）；s172 56 断言（旧订单文件导入、create→confirm、kill -9 不双发、无 log_dir 降级）；回归 8 个探针全绿。取舍：配置库与分区库分开（只读全局表无需与 WAL 同事务）；旧文件导入把内容复制进库，之后文件可删；pay 订单仍整表一行 JSON（O(n) 重写，订单低频）。

> **第一百六十九切片（邮件库迁入分片状态库 aux 行）**
>
> 邮件此前在 reactor 侧 `data/mails.json`（`MailStore` + Mutex + 原子 tmp+rename），不在玩家分片的快照/WAL 体系：领取要先改文件再投 WAL，崩溃窗口只能靠 `revert_claim` 兜。按设计 §8.3 的预留位把整库搬进**玩家所属分片**的 `state.redb` aux 表——`mail:<uid>` 存该账号邮件数组 JSON、`mail:seq` 存 mailId 计数器、`mail:imported` 记旧文件已导入；5 个 handler 改为发分片命令（`MailMeta/MailList/MailReceive/MailReceiveAll/MailRemoveAll`），响应仍由分片拼（`getMetaInfoList` 手拼 `{"result":[...]}`）。
>
> 关键点：redb 的 `Durability::None` 提交在下一次 Immediate 提交前不落盘，玩家分区行有 WAL 重放兜底、aux 行没有 ⇒ 新增 `Store::aux_set_durable`（`Durability::Immediate`）专供邮件写；首版用 None 时 kill -9 后邮件行整段丢失并重新播种重复发奖（探针 A/C 抓到）。
>
> 迁移：启动时若旧文件存在且未置 `mail:imported`，按 uid 一次性导入 aux 并重算 max mailId，之后 `mail_path` 只读不写。验证 `tmp/s169/probe.mjs` 37 断言（种子/领取入账/一键领取/删除后不重播种/旧档导入/kill -9 后 claim 与库存一致不双计/无 seed 不伪造）；多分片时 mailId 计数器各分片独立。

> **第一百六十八切片（重复 itemId 的十连成本先聚合再校验）**
>
> QA15 复核发现 S1：`resolve_cost` 的 `COMBINE_TEN|USE_ITEM` 分支对 itemList 逐项检查、逐项扣减，同一 id 出现两次时第一项已扣、第二项超量报 400，票却已扣走（如 `[{7003,6},{7003,6}]` 报 400 但票 10→4）。修法：逐项 `count>0` 前置校验 → 按 id 聚合（保留首现顺序、`saturating_add`）→ 对聚合量调 `ten_item_cost` 再统一 check/deduct；聚合后每 id 唯一，扣减不会中途失败。`tmp/s168/probe.mjs` 42 断言，红灯基线 29 PASS/12 FAIL 精确复现。

>> **第一百六十三切片（危机合约 V2 存档字段形状：`current` 键与 -1 初值）**
>
> 旧实现把当前赛季写在 `crisisV2.currentSeason`（客户端读 `current`）、`newRecordTs`/`nst` 初值写 0（官服 -1）⇒ 本仓写的赛季客户端看不到。修法：`ensure_crisis_v2_root` 只保证 `current` 并把旧档 `currentSeason` 一次性迁移后删除；`v2_get_info` 改写 `current`；两个时间戳初值改 -1。`tmp/s163/probe.mjs` 48 断言（全新档键集恰五个 wire 键、迁移、官服档 `shop.info`/`coin`/`progressInfo` 原样保留、`buyGood` 落档 + kill -9 重放不翻倍）。

> **第一百六十五切片（`/building/getAssistReport` 时间桶对齐官服 04:00 日界）**
>
> 旧实现恒返 4 条空报告、`ts = now + [0,-86400,-172800,-345600]`：既非本地 04:00 日界，又跳过 -3 天用了 -4 天（4 桶跨 4 天不连续）。官服抓包 4 桶 `ts` = 1794427200/1794340800/1794254400/1794168000，正是 UTC+8 04:00 日界的当天/-1/-2/-3 天。修法：新增 `local_day_boundary(now)`（与签到/开放平台/信用商店同口径）并改 `boundary + [0,-86400,-172800,-259200]`；`manufacture`/`trading`/`favor` 仍为空——后续调研纠正：这是**玩家自己基建最近 4 个游戏日的副手报告**（键是产出物品 id 而非槽位；favor 是本账号副手），数据全在本账号，只是日聚合未实现（成本 M–L），不需要跨玩家。`tmp/s165/probe.mjs` 48 断言（4 桶逐值一致、跨零点/04:00 稳定、二次请求逐字节相同、kill -9 不变）。
>
> **第一百六十四切片（商店列表载荷官服化：High/Classic/Low/EPGS/Rep/Social）**
>
> 六份手写夹具整体换成 2026-11-12 官服真实响应（同账号抓包），列表改「官方字段原样透传」：High/Classic 不再 fail-closed 裁剪窗口（官方把无期限 + 当前 + 未来窗口一起下发，客户端自按 `goodStartTime/goodEndTime` 过滤），Low 透传 `groups/groupsInfo/shopEndTime/type/newFlag` 并新增 `refresh_ls_shop` 期次轮转（`OP_SHOP_REFRESH_MONTHLY {"ls":true}` 重放幂等），EPGS/Rep/Social 同口径。购买侧仍 fail-closed 拒绝未来/过期窗口与未知 goodId。官服档首同步 `shop` 分区严格零差异；`tmp/s164/probe.mjs` 52 断言。残留 = 新批次需随 live-ops 刷新数据文件。
> **第一百六十二切片（`/rune/battleFinish` 数据源不存在，判定 DEV→MISSING）**
>
> 响应 `score/from/to` 恒 0；取证发现 2.7.71 内容包 63 表无 `rune_table`、`stage_table.RuneStageGroups` 无索引且 2.7.91 excel dump 为 `{}`、真实档/官服档无 `rune` 分区、客户端 `PlayerData` 无 Rune 字段，`/rune` 是退役旧模式（net 也丢弃 `req.rune`）。唯一可算分的 `stageRune.points` 在外置 `data/crisis`，`/crisis` V1 已实现。故不实现、只补证据（`tmp/s162/probe.mjs` 72 断言），把审计根因写清避免重复派活。

> **第一百六十一切片（`/shop/getGPGoodList` 官方载荷数据化）**
>
> 内容包 `ShopGPDataDict` 880 只存 goodId/展示名，价格/items/限购/等级/窗口全部来自服务端 live-ops ⇒ 用官方真实响应抓包做基座（36 件 + 并入夹具 1 件），列表与购买共用「目录 + 组窗口 + 商品窗口 + 等级门」判定；周/月组轮转写 WAL op213 并在重放时按同 ts 幂等；月卡只下发不售卖（官方走支付回调），顺带堵掉 `free_cash` 模式无限领月卡的洞。`tmp/s161/probe.mjs` 87 断言（真实档 GP 子树零差异、官服档整 shop 零差异、月卡/过期/未知/超限购拒绝、kill -9 不双发）。
> **第一百六十切片（`/gacha/tenAdvancedGacha` 限定十连券）**
>
> 内容包 `gacha_table.LimitTenGachaItem` 26 条，26/26 券唯一映射一个 LIMITED 池且 `EndTime` 与池逐值相等。旧实现固定扣 `TKT_GACHA_10`、接受任意 itemList（3003 材料也能当货币）。修法：按池 `LMTGSID` 后缀 + 有效期匹配限定券；`useTkt=9/4` 的 itemList 逐项白名单（只放行抽卡货币，限定券须表内+未过期+匹配当前池）并用整单价值校验 ≥10 抽。标定：官方客户端十连一律 `useTkt=9`。`tmp/s160/probe.mjs` 79 断言。

> **第一百五十八切片（危机合约 V1 四个领奖端点：数据侧阻塞，不实现）**
>
> `/crisis/buyGoods`、`/crisis/challengeRewardTask`、`/crisis/challengeRewardPoint`、`/crisis/challengeRewardAll` 只记购买/时间戳、`items` 恒空。取证结论：商品价格与任务/积分档奖励定义都由官服 live-ops 的 `/crisis/getInfo`（`stagePointLevelInfo`/`stageChallengeInfo`）与 `/crisis/getGoodList`（`permanent`/`season`）下发，客户端包从未携带——2.7.71 内容包 `crisis_table` 只有 `seasonInfo`/`mapRankInfo`、`activity.typeAct5d1Data={}`、`shop_client_table` 无 crisis 商品；4 个官方客户端历史版本 7 个 token 全 0 命中；4 份真实 `getInfo` 抓包无奖励字段；官服档 `crisis.shop` 26 条全 `count0`、四季 `taskList`/`pointList` 全 -1 且 `current=""`。故保持 MISSING、根因改写为「数据源不存在」，不硬编数值（唯一第三方目录 `shop.json` 无版本标注且缺任务/积分数据，不采用）。

> **第一百五十七切片（syncData 会话语义：`lastOnlineTs`/`lastRefreshTs`/`pushFlags.status` 只在登录时推进）**
>
> 用户先要求「在时间尺度上观察每次同步的变化」，本机 1s 间隔 476 次样本显示每次同步都改 3 个叶子（`status.lastRefreshTs`、`status.lastOnlineTs`、`pushFlags.status`，`kindCount{"every-sync":3}`，响应恒 1,312,399B）；随后要求「对比官服」，用 checkin 云端账号 10s 间隔抓 36 次 syncData，官服用户对象**零变化**（`avgChangedLeaves=0`、`avgBytes=971,918`、`avgMs=279.7`）。跨会话两份官服档给出语义：`lastOnlineTs == pushFlags.status == 登录时刻`（1794419570 → 1794444213），`lastRefreshTs` 只在跨天后首次登录推进（1794344437 → 1794430811）；参考实现 `DoctoratePy/server/account.py:142-143/194-195` 每请求都写，本仓此前跟参考实现、与官服不一致。
>
> 修法：`mission.rs::reset_periodic` 只在 `day_due` 推进 `lastRefreshTs`；`lastOnlineTs`/`pushFlags.status` 只在「新会话」写（`lastOnlineTs<=0 || now-lastOnlineTs>=60`，常量 `SESSION_GAP_SECONDS`）；shard live 路径不再每请求 `set_push_flags_status`、`OP_SYNC_DATA` 重放不再单独置位（重放走同一个 `reset_periodic`），并删掉 state 里已无调用方的 setter。效果：真实档连续同步响应逐字节相同；官服档冻结导入首同步全分区 diff 4→1、dirty 分区 3→1；`tmp/s157probe/probe.mjs` 38 断言（同会话幂等 / 10s-61s 阈值 / 跨天只推锚 / kill -9 不推进 / 官服档除 medal 外逐路径一致）。取舍：服务端无登录事件，用 60s 间隔近似「新会话」，崩溃后 60s 内重连会少写一次（只影响名片展示时刻）。
> **第一百五十一切片（官服存档对拍修正勋章口径：家具集齐主题数、标志物/自走车退出回算、Sbv3 base 不回退 summary）
>
> 这一轮换掉了 oracle：前几轮用「真实档零差异」验证，但真实档上相关勋章多为 `fts>0`，引擎直接跳过回算，错误口径完全被冻结掩盖；参考存档的数值又不具备 oracle 资格。用户授权的 checkin 云端账号抓到官服真实存档（971,634B、medal 1204 枚、48 枚已达成）后，验证方式变成「把官服档 seed 进来 → 删掉 `medal` 分区 → 让引擎重算 → 与官服逐枚对比」，5 枚「官服未达成而本仓点亮」的确定性误达成一次暴露。
>
> 三处口径都靠官服数值直接证伪：家具勋章数的是**集齐的主题数**（官服档拥有 142 件家具、覆盖 13 个主题，集齐只有 4 个，官服 val 恰为 `[[4,5]]`/`[[4,10]]`），不是去重主题数；`CharmUnlock` / `GainCarAccessories` 数的是**活动窗口内新获取事件**（官服档持满 48 个标志物 / 34 件装备，官服 val 却是 `[[1,48]]`/`[[0,20]]`/`[[0,30]]`），拥有量口径必然误达成，而存档没有获得时间、本仓也没有对应事件端点，只能退出回算；`Sbv3BaseUpgrade` 只认主题档 `base.level`（官服 `SANDBOX_V3.sandbox_2=null`、`summary.baseLv=1`，官服 val 却是 `[[0,5]]`），`summary` 回退是错的。
>
> 验证：`tmp/s151/probe.mjs` 28 断言（原样导入 1204 枚零差异、删分区重算恰少 5 枚误达成、半程条目逐字节保留、集齐主题数 = 4）+ `tmp/s151/probe-real.mjs` 5 断言（真实档 1190 枚只剩 JoinGameDays 时间推进）。教训：**验证 oracle 的强度决定结论的强度**——「真实档零差异」对已冻结的章是弱检查，必须用带真进度的官服档做「删档重算」；而参照实现的字段结构只能提示线索，不能替代官服数值。

> **第一百四十七切片（生息演算 Sbv3 静态勋章 6 模板 6 枚）
>
> 与 Sbv2 同源：数据源 `sandboxPerm.template.SANDBOX_V3` 由本仓未实现的 sbv 玩法端点写入，引擎侧只读现存分区纯回算，缺失时不建条目、不制造假进度。参考存档 `D:/develop/ref/LocalArknights/user.json` 的 `sandbox_2` 把字段钉死：`base.level=12`、`base.debris` 43 条、`inventory.cookbook` 21、`tech.unlock` 57、`dungeon.difficulty_0..5` 全 `state=2`、`quest.complete` 只有 questLine id（`mainline1..4`）。`Sbv3ClearDebris` 目标 43 与 `base.debris` 长度 43 精确相等，`Sbv3GainCookbook`（21/10）、`Sbv3PassDungeon`（6/3）、`Sbv3TechUnlock`（57/30）都是「远超目标」的组合，可同时验证不夹目标与不误点亮。
>
> 未实现的 3 个模板（`Sbv3BattleTaskCount` / `Sbv3ElectricScore` / `Sbv3DungeonKillEnemyType`）在存档里只有当前局字段（`current.save`），没有终身计数，按「不做 + 记录原因」处理。

> **第一百四十八切片（沙盒勋章语义按官方存档修正：Sbv2 四处 + Sbv3 两处）
>
> 第一百四十五切片用「参考存档字段结构」推出 Sbv2 口径，方向对但四处细节错，QA9 与沙盒语义调研用更强证据（官方客户端类、官方真实抓包 `1002.json`、内容表）逐条推翻：险途最佳成绩在 `challenge.best.day` 而不是 `main.game.day`；`difficultyLvMax` 的 `hunt_dungeon_*` 是狩猎陌域、不能与百变陌域混算；已捕获动物在 `node.animal`（兽栏）而库存 `build.animal` 在真实档全 0；`quest.complete` 是行 id 集合、`mainline3c_*` 前缀不存在。
>
> Sbv3 的主线判定也换了语义：`quest.complete` 存 questLine id（客户端默认档只有 `mainline1..4`），勋章参数却是任务 id（`mainline4_7`），必须映射到 line；同时补上 `Sbv3DeployBuilding`（装饰建筑计数）。这条修正线的价值不在新增覆盖，而在纠正「看起来能跑、真实档恰好冻结」的假对齐——真实档 `fts>0` 的章会跳过回算，错误口径只有在官方真实抓包上重算才暴露。
>
> 验证 54 断言：真实档零差异、官方真实抓包 `1002.json` 勋章分区逐字节不变（`medal_sandbox_1_09` 保持已达成）、险途/陌域/兽栏/任务/Sbv3 line/装饰建筑的逐项正反例。

>> **第一百三十六切片（vector-break changeBuffList 校验对象修正：关卡 id → 战备 rune id）
>
> 参与 P2 勋章调研时发现的真错：`change_buff` 用 `stage_table` 校验 `buffList` 的每个元素，而客户端的 `activatedBuff` 存的是战备 rune id——`VecBreakV2SquadBuffItemModel` 拿到列表后按 `activity_table.TypeActVecBreakV2Data[<season>].BattleBuffDict` 反查展示，`changeBuffList` 就是写这份列表的端点。也就是说旧实现会把客户端的所有合法请求 400 掉，端点实际不可用。
>
> 数据侧三个赛季的 `BattleBuffDict` 各有 16 个 rune（`actNbreak_rune01..16`），与活动勋章 `unlockParam` 里的 `act3break_rune01..08` 同一套 id；实现改为按赛季 rune 集合逐项校验（`season_buff_ids`），整表覆盖、WAL op207 与契约保持不变。旧口径「同时兼容关卡 id」不做——错的是旧的那一侧。
>
> 验证 22 项断言：合法 rune 落档与整表覆盖、空列表清空、未知 rune / 关卡 id / 未知活动 / 部分非法整体拒绝（400 且不改档）、旧赛季 rune 合法而跨赛季 rune 拒绝、kill -9 WAL 重放与快照模式均保持；延迟 p50 0.38ms。`defend_finish` 首通把 stage_id 写进 `activatedBuff` 的旧建模本轮未动（审计记 WEAK，待单独裁决）。
>> **第一百三十五切片（活动/沙盒勋章 P2 三模板：角色卡片 / 自走车装备 / 核心突破限时）
>
> 活动勋章余下的「可回算但口径要裁决」的三模板（6 枚）在本轮落地。共同特征是**官服 val 是事件时点冻结值**：`ActivityFinishCharCardTask` 官服两枚 `[[7,7]]`/`[[10,10]]`、`GainCarAccessories` 两枚 `[[20,20]]`/`[[30,30]]`，而当前存档里的静态计数分别是 10 与 34——说明官方是在「第 7/第 10 名角色完成」「收集到第 20/30 件」的瞬间写值并冻结。本仓只有当前快照，回算只能给出「现在的总数」，因此口径定为：**保证达成判定正确，不追求复刻事件时点数值**；真实档这两族全部 `fts>0`，引擎的「已达成不再改写 val」正好让真实档零差异。
>
> `ActivityFinishCharCardTask` 的计数口径是「所有 taskRing.state==3 的角色数」而不是「所有 task.state==2」：后者在真实档只得 7（Texas/Leontuzzo/Ben 有 ring 已完成但个别 task 仍是 2），与第二枚官服 `[[10,10]]` 矛盾；ring 口径正好 10，也与 GetMethod「完成 N 名角色的所有待办事项」相符。`ActVecBreakV2PassStageBeforeTime` 的目标位不在参数里——参数是 `[活动, 通关门槛, 12 关清单, 截止时间戳]`，语义是「开始一周内 3★ 完成全部核心突破关」，所以目标 = 清单关数；`now > deadline` 时直接返回 None（不建、不改、不改小），因为过期后该章永不可达。
>
> 验证 50 项断言覆盖三模板的「半程不建条目 → 达标点亮 → 二次同步稳定」全链路，并补了已有半程条目的更新路径与截止时间边界（`now==deadline` 生效、`+1` 不生效）。
>> **第一百三十四切片（活动/矢量突破勋章 10 模板：事件族 P1）
>
> 审计后剩余的 118 个未支持模板里，有 10 个（18 枚）不需要任何新路由：它们在内容包 `medal_table.medalList[].unlockParam` 里参数完整，统计源就在战斗结算拿到的 `battleData.stats`（`enemyStats` / `extraBattleInfo` / `totalHeal`）。本轮把这批「只需事件」的模板一次落完，勋章引擎支持的模板从 61 提到 71、覆盖枚数 1429 → 1447。
>
> 参数位是这一批最容易写错的地方：4 个单场 Flag 模板的 `param[0]` 是**活动 id**，不是既有单场族的「门槛」，所以 `battle_template_done` 必须先在函数头按模板分流到 `activity_flag_done`，不能复用通用 gate/stage 解析；两种布局分别是 `[活动,门槛,关卡,统计键,目标]`（`ActivityPassStageWithSimpleTokenCountMore`、`ActVecBreakV2LevelSimpleEventAtLeast`）与 `[关卡,统计键,目标]` / `[关卡,敌人,计数类型,目标]`（`ActVecBreakV2PassStageWithSkillUsed` / `...WithEnemyKilled`，`param[0]` 退回关卡 id）。6 个累计模板的 `counter_key` 统一是 `模板|活动[|统计键]`，`cumulative_battle_delta` 增加 `package` 与 `now` 两参，用 `activity_cumulative_gate` 做三重门控：关卡属于该活动（`stage_activity_id` 前缀，回退 `stage_table.ZoneId` → `activity_table.ZoneToActivity`）、活动窗口覆盖 `now`、`completeState>=2`。
>
> 统计口径按参考实现对齐：`ActivityKilledTotal` 只累计 `HP_ZERO`（`DoctoratePy/server/mission.py:877` 同口径，不混 `ENCOUNTER`/`FALLDOWN`），`ActivityBattleHeal` 用 `battleData.stats.totalHeal`（为此 `battle_stats_payload` 由二元组改三元组、`BattleMedalStats` 增 `total_heal` 字段），其余活动统计键走 `extraBattleInfo` 的复合键求和。
>
> 验证按「每个活动一个独立冻结时钟」组织（活动的 `StageValidInfo` 开放窗口常常窄于活动窗口）：A act35side/frozen 1756500000、B act3break/1791500000、C act1break/1748000000、D act48side/1768000000、E 窗口外 1770000000、F 真实档 1760000000 共 63 项断言全绿；D 同时是全切片的反例面——非活动关同数据不计数、20 杀不建半程条目、50 杀才补 `[[50,50]]`。已知偏差：`ActivityCutTree`/`ActivityConfinementTotal`/`Act25SideSimpleEventAtLeast` 的关卡已从现内容包移除，只能静态核对（记 WEAK）；`ActVecBreakV2SimpleEventAtLeast` 的 `param[1]` 含义未明已忽略；Flag 族不做活动窗口门控。
>
> **第一百三十三切片（misc 族 9 路由审计：reslock / admin / templateTrap / performanceStory / survey）
>
> 这是审计阶段最后一批未覆盖路由，判完未覆盖归零。其中 5 条（templateTrap/performanceStory/survey/admin×2）在 `battle.md` 第八节已有判定，本轮复核维持原判，只有 `reslock` 4 条是新面。
>
> reslock 的实质是「物品锁进容器」：可锁资格直接读内容包 `item_table.Items[].CanReslock`（578 件，与客户端 `ItemRepoUtil` 同源），锁/取是在 `inventory` 与 `reslock.inventory` 之间搬数量，消耗品还要搬 `ts`。真实存档里 inventory 296/400、consumable 36/45 都是 `count:0` 的残留条目——说明官服就是「归零保留条目、客户端按 num>0 过滤」，参考实现删零是简化，本仓跟随官服。
>
> 两处保留 WEAK 是因为没有 oracle：官方 reslock 容器在真实档里整块缺失，`ts` 复制还是取当前时间、解锁时实例缺失该不该按 reslock.ts 重建，都没有样本可对拍；契约元数据（`type-map.json`）里 reslock 的 envelope 也被误标 plain，运行时以 `endpoints.json` 的 delta 为准，本轮只记录不改契约。
>
> **第一百三十二切片（活动/沙盒可回算勋章：叙拉古 / 深海 / 多索雷斯 5 模板）
>
> 未支持的 118 个模板里，绝大多数要么挂在还没实现的玩法路由上（活动商店/剧情/多人/卫戍…），要么需要局内事件；真正「只读当前存档就能回算、且真实档能零差异对拍」的只有 6 个活动模板 + 2 个相邻模板。本轮先落 5 个：叙拉古的 `siracusaMap.area`/`opera.like`、深海的 `deepSea.techTrees`/`treasures`、多索雷斯的 `charm.charms`。
>
> 语义上一个容易踩的坑是参数与存档的命名不对称：`ActivityTreasureGain` 的 36 个参数全部带 `_rep` 后缀，而 `deepSea.treasures` 的键是去掉后缀的基名（另有 6 个 `_rep` 变体作为独立键存在，不能当重复项），所以必须先归一求交。其余四个都是「清单对键集求交 / 值 > 0 计数」，目标位取参数里的数量，缺省回退清单长度。
>
> 进度语义完全复用既有回算框架：已达成（`fts>0`）永不改写，存档已有但未达成的条目按「只增不减、不夹目标」更新 `val`，存档没有条目的只在进度到目标时才补建——所以真实档 5 枚零差异，且不会给新号凭空补半程条目。
>
> **第一百三十一切片（medalFinish 完成事件即时推送：Phase 1 公开招募）
>
> 第一百一十六切片只做了「syncData 回算补推」的通道，toast 总要等下一次同步；`docs/research/medal-finish-push-spec.md` 确认信封侧没有障碍（`pushMessage` 是 `PlayerDeltaResponse`/`PlayerInitResponse` 基类字段，客户端 `MedalToastTrigger` 对任意勋章 id 生效，生成器加一个 `compat` 字段即可），真正的阻塞是「官方到底在哪些事件推」没有一手证据。所以先做证据最硬的一族：内容包 1679 枚里同时满足「累计型 + 非空 `MedalRewardGroup`」的只有公开招募的 `medal_player_recruitcount_03/_05` 两枚，且它们的事件（`finishNormalGacha`）在服务端是确定性可达的。
>
> 实现是事件内定向结算而不是跑整轮 `refresh_medals`：`settle_event_counter_medals` 只碰指定模板族的候选，读 `dnExt` 里已冻结的基线 + 计数器，对 `fts<=0` 且进度达标的章写 `val=[[progress,target]]` 与 `fts=now`，并把 id 记进 `dnExt.medal.pendingFinished`——后者是集齐章的输入，事件侧点亮如果不落标记，集齐章就永远等不到「前置章首次点亮」这个事件。返回值只包含带奖励组的 id，shard 据此组装 push。
>
> 重放口径沿用既有先例：WAL op115 的 payload 一个字段都不加，重放时对同一状态确定性重算，`fts>0` 的章直接跳过，因此既不会重复点亮也不会推送（重放路径本身不发响应）。断连场景下 toast 会丢但 `fts` 已落档，与既有实现一致。
>
> **第一百三十切片（medalFinish 推送时机与信封可行性：只调研，不落代码）
>
> `pushMessage` 是 `PlayerDeltaResponse` / `PlayerInitResponse` 的基类字段（不是个别响应特有）：12 个 battleFinish 变体与 `FinishNormalGacha`、`BuildingSettle*`、`CheckIn`、`UpgradeChar|Skill`、`GetRewardMedal` 的真实响应类都继承它；客户端 `BattleFinishIndexState` 会显式消费 `pushMessage` 里的 medalFinish toast，`MedalToastTrigger` 对任意勋章 id 生效（不要求有奖励组）。契约侧 310 端点仅 `/medal/rewardMedal` 与 `/charBuild/addonStory/unlock` 声明了 push，`syncData` 是 shard 手工拼；生成器已支持 `{name:push_message,wire:pushMessage,kind:json,source:compat}`，补字段无需改生成器，`-Check` 与计数不变。
>
> 阻塞点不在信封而在**口径**：官方无一手抓包，Lua 移植按「rewardPending（仅 2 枚带 MedalRewardGroup 的招募章）」在 syncData 推，Express 额外推集齐章与 addonStory，两者相互冲突；本仓现状是混合口径（syncData 只推奖励组、addonStory 推 396 枚无奖励组）。因此本轮只固化调研与实现清单（`docs/research/medal-finish-push-spec.md` §11）：Phase1 在 `/gacha/finishNormalGacha` 完成事件即时推那 2 枚（契约 1 字段 + 1 调用点 + 定向结算 `RecruitCount`），Phase2 再评估给 5 个已有 `outcome.medals` 的 battleFinish 端点加推；live 推、WAL 重放不推（先例 `lib.rs:11442` 附近），带推送响应不进 body cache。
>
> **第一百二十九切片（charBuild 24 条路由审计 + 5 处条件链修复）
>
> `charBuild` 是审计未覆盖族里最大的一块（24 条）。逐条对拍后判定 **OK 14 / WEAK 5 / BUG 5 / DEV 0 / MISSING 0**，5 个 BUG 全部在 rules 层修掉：① `addonStage` 悖论模拟门控——`mem_` 关卡只允许经该入口开战，且必须持有干员、达 `HandbookStageData.UnlockParam[AWAKE]` 的精英化阶段/等级、已过 `StageGetTime`（修前任意玩家可直开 316 个 `mem_` 关白嫖首通奖励并写 `troop.addon`）；② `evolveChar` 强制逐阶（E0 直跳 E2 只付精二材料）；③ `completeUpgradeSpecialization` 要求训练室在训实例 `state==2` 且请求技能 == `targetSkill`（修前空训练位可零材料结算任意技能）；④ `changeCharTemplate` 补 `char_patch_table.UnlockConds`（数据实测仅阿米娅两条：`main_08-16` / `main_14-20` PASS）；⑤ `upgradeCharLevelMaxUseItem` 满级先拒绝、不扣券。
>
> 顺带确认一条「数据 > 参考实现」的边界：`battle_start` 的 `addon_stage` 标志与普通入口互斥（`addon_stage != paradox.is_some()` 即拒绝），所以普通 `/quest/battleStart` 打 `mem_` 关也一并被堵；`addonStage` 传非 `mem_` 关会退化成普通开战（仍走全量校验，记为 WEAK）。
>
> **第一百二十八切片（storyreview 播种与解锁链语义对齐）
>
> 真实官服档的 `storyreview` 是 58 组 / 906 条，而我们此前完全没有写入点：`readStory` 对未入档条目只回空、不落档，`UnlockStoryGroup` 类勋章（21 枚）因此没有进度源。关键证据是 `finishStoryStage` 的 `story_table.storyId` 与 `StoryReviews.InfoUnlockDatas[].StoryId` **零重叠**，所以「通关即写回顾」不成立；官服条目 `uts` 成对同秒的形状指向「通关时按关批量写入」，而 `USE_ITEM`（132 条）只能由碎片解锁。
>
> 实现选择事件驱动：`package_story_group` 用内容包 `InfoUnlockDatas` 反查组（不靠 storyId 前缀猜组），`read_story` 未命中且内容包有配置时补建最小组 `{rts:-1,stories:[]}` 并幂等追加 `{id,uts,rc:1}`，`USE_ITEM` 条目拒绝播种（防改包白嫖）；`unlock_story_by_coin` 在组缺失时按内容包补建（旧实现「组必须存在」使 `USE_ITEM` 组永远不可达）。WAL op 103 先写后处理、重放用 `record.ts` 作 `uts`，与首写逐字节一致。登录期不做回算、不按关反补——宁可少补，不补出没看过的剧情。
>
> **第一百二十七切片（模组 uniequip 任务引擎：从战报推进 MissionList 978 条）**
>
> `equip.rs` 的解锁链路一直缺「任务进度写入点」：`equipment.missions` 只读不写 ⇒ `uniequip_table.MissionList` 978 条任务永不完成、新模组永不解锁（audit MISSING）。新增 `equipment_mission.rs`（30/32 模板、962/978 条任务，98.4%）：按内容包 `MissionList[].Template/ParamList` 分三类——SUM（累计统计，超目标不夹取）、FIELD（满足条件的场次）、ONCE（指定关卡三星 + 非助战干员上场 + 统计阈值）；统计来自解密战报 `battleData.stats`（`totalDamage`、`charAdvancedStats`、`charStats`、`skillTrigStats`、`extraBattleInfo`），击杀类改读逐干员 `KILL_COUNT,<charId>`（比参考实现的「全队击杀代理」更贴 `Desc`）；缺统计 fail-closed 不推进，不写未命中/未拥有/已完成/**已解锁模组**（真实档 329 已解锁模组而 `equipment.missions={}`）条目。WAL 新增 op **211**（payload 本场 `{missionId,value,target}` 增量，5 个标准结算 route 与 op210 同款），live/replay 共用 `apply_advances`。跳过 `EquipmentDeployCharOrder`/`EquipmentDeployOneNoEvac` 16 条（依赖「第一位部署」顺序，战报无 wire 字段，不伪造）。
>
> **第一百二十六切片（crisisV2 战报验证计分；crisisV1 奖励保留）**
>
> `CrisisV2BattleFinishRequest` 继承 `CommonFinishBattleRequest`：`data` 是 AES 战报（含 `completeState`，与 quest/recalRune 同源），`battleLog` 只是 `BattleLogger.Journal`（base64+zip，仅 WIN/LOSE/击杀数，无星级）。原实现两字段都没用、非通关也按 runeSlots 计分（QA 实测垃圾 battleLog 仍写 scoreSingle、`runeCount` 恒 `[0,0]`）。修法：net 从原始 body 只读提取 `data`（契约零改动）→ shard 透传 → rules 先验后算：缺/坏 data 400 且不消费 `v2Pending`（可重试），只有 `completeState>=3` 才计分，合法非通关消费上下文不写分；`runeCount` 按非空 runeId 数；WAL op177 增 `cleared`（旧记录缺省按旧行为）。crisisV1 三兑奖端点：外置 `data/crisis` 无 reward、内容包 `crisis_table` 无 challenge 奖励定义、参考实现也只写时间戳 ⇒ 保留「只写时间戳」，不臆造。
>
> **第一百二十五切片（economy 剩余项：异常礼包/首充口径/商店窗口/凭证区轮转）**
>
> audit P0 列表部分已在更早切片修复，本轮先回归再补剩余：① 夹具 `CS_6`（diamondNum=doubleCount=99999 的测试礼包）在加载期从 `getCashGoodList` 剔除 + `buy_cash_good` 购买/发货前二次校验（`diamondNum∈1..=1000`、`doubleCount∈{0,2×diamondNum}` 或特例 `(1,3)`）⇒ `/shop/buyCashGood` 与 `/pay/confirmOrder` 同源拦截；pay 的免支付 `fake_mode` 原硬编码 `true`（默认配置可发 99999 源石）改为受 `shop_free_cash` 配置门控（默认 real，未 paid 订单拒发）。② 首充口径按 PRTS 源石交易所原文裁决：`doubleCount` = 首充到手总量（￥6=3、￥30=12、￥648=260），非首充 `diamondNum+plusNum`。③ `templateShop/buyGood` 补营业窗口（内容包 `activity_table.BasicInfo.TemplateShopId → [StartTime, RewardEndTime]` 权威，外置表兜底，复刻多期任一覆盖）与 `preGroup` 分组解锁。④ 凭证区轮转：LS（既有）+ HS.info/progressInfo、CLASSIC.progressInfo 每月 1 日 04:00 惰性轮转（dnExt 月键、幂等、WAL 一致）；采购 ES/情报 REP 缺批次数据保留；Extra 列表不再顺移过期窗口（`goodEndTime=-1`=无期限），购买侧按原始窗口拒绝。
>
> **第一百二十四切片（解锁/条件链门控：关卡开放窗口、剧情身份、回顾解锁、非法 state）**
>
> 条件链这一轮补的是「读侧数据门 + 写侧语义边界」：① `battleStart`/`finishStoryStage` 用 `stage_table.StageValidInfo[stageId].{StartTs,EndTs}` 拒绝「窗口整段仍在未来」的关卡（未上线活动/新章节/突击关；2701 关有窗口、957 关常驻），拒绝口径与 `UnlockCondition` 一致（result=1、不扣理智、不转凭证、不写档、不落 WAL），**有意不校验 EndTs**（产品定位「已结束活动仍可游玩」，Lead 裁决保留）；② `finishStoryStage` 要求 `StageData.IsStoryOnly==true`（208 关；不用 `st_` 前缀以免误杀活动剧情关），首通奖励从 `SixStarDisplayRewardList`（只属于六星展示流程）改回 `StageDropInfo.DisplayDetailRewards` DropType∈{1,8}——旧实现任何关都能置 state=3 白拿 4002×1；③ 解锁链新条目 `noCostCnt` 恒 0（真实档 276 个已解锁未打条目里 271 个为 0；旧实现按标记写 1 每关多一次免理智）；④ `battleFinish` 的 `completeState` 按 CS 枚举收敛（`PlayerBattleRank` 无 4、`PlayerStageState` 只有 0..3）：落档夹到 3、首通只看首次 3 星、completeTimes 只按 2/3 累加，旧实现会把 state 写成非法 4 且可用 3/4 星交替反复触发首通奖励；⑤ `storyreview/unlockStoryByCoin` 按 `StoryReviews[group].InfoUnlockDatas[].UnLockType` 只允许 `USE_ITEM` 并按数据 `CostItemId/Count` 扣（旧实现任意剧情 1 碎片可解锁，绕过 STAGE_CLEAR/BY_START_TIME），shard 的 live 与 WAL 重放必须同源传 `Package` 否则重放会跳过门控扣碎片。保留：模组任务引擎（`uniequip_table.MissionList` 978 条 + `equipment.missions` 无写入点，新模组永不解锁）与 storyreview 播种为有证据的 MISSING，建议单独切片。
>
> **第一百二十三切片（勋章事件驱动：活动章/时间驱动章/集齐章事件丢失）**
>
> 「回算式补算」在勋章上与官服有三类系统性差异，本轮逐族压到零差异：① `PassStageSome` 是**事件驱动**——官服只在活动期按通关事件累加，活动结束后在主线/别传复刻重打不再推进（真实档 `13d5_06` 3/8 而 8 关全 state=3），故回算退出、改由 `battleFinish` 在内容包 `activity_table.BasicInfo.{StartTime,EndTime}` 窗口内推进 `val`（半程进度进 WAL op210 `vals`）；② `CharPotential` 的「满潜」判据是 `potentialRank >= unlockParam[1]`（旧 `rank+1` 把 rank4 误计）；③ `JoinGameDays` 由 `syncData` 按 **1-based UTC+8 日历日差**推进（官服 `joingame_01..05` 的 fts 5/5 反推；只推进存档已有条目、fts>0 不改），真实档 1729/1825 是 2025-04 导入冻结值而非「官方不推进」反例。另修 QA4 M1：凡直写 `fts` 的事件路径（战斗结算、干员密录）把新达成 id 落 `dnExt.medal.pendingFinished`，`refresh_medals` 并入本轮首次点亮集合后清空，WAL 重放臂同样落 pending——否则「最后一张前置章由战斗点亮」的集齐章永久不结算；集齐章结算改为不动点并插入本轮点亮集合（嵌套前置）。保留：`CrisisUseAssist`/`CrisisV2UseAssist`（危机自有结算内核+外部赛季映射）、`FullPotentialOverflow`/`PermUpgrade`（无数据源）、`medalFinish` 事件时机（完成事件端点响应契约无 pushMessage，改时机需扩契约）。
>
> **第一百二十二切片（mission 引擎数据口径：目标位表与事件/周期语义）**
>
> 任务路由本身已对齐，这一轮把引擎口径按内容包 + 真实官服档重写：① `progress[0].target` 按「模板→参数位」表取值（1208 条参数 + 真实档 477 条节点全量对拍 **0 差异**；旧「最大正整数」把 `sub_163` 写成 5000/官方 2），播种、链式推进、回算共用同一 `target_of`；② `HasChar` 补 `Param[2]` 精英阶段门槛并返回真实计数，`Profession` 是 int 枚举（旧实现按字符串读恒空 ⇒ 带职业筛选的任务永不完成），`HasRoom`/`HasEquipment` 也改计数；③ 官方存在 `value>target` 的超额样本（`guide_66`=22795/500），事件累加不再夹 target、领取写 `max(value,target)`、回算只增不减；④ 跨天/跨周把 `missionRewards.rewards.DAILY/WEEKLY` **整表替换**为当期奖励组档位 id（旧期不保留，与真实档形状一致），手动兑换只接受当期档位；⑤ 内容包 `UnlockCondition` 只有 `StageCondition`（59 条），关卡通关后补扫链中 state 1→2 并补跑 SUB 组解锁（组头索引缓存，battleFinish +0.5ms）；⑥ 特勤干员两桶改为按「拥有对应特勤干员」播种（`NodeUnlockMissionData.Value.MissionGroup`=charId，周任务另需 main_03-08 通关）——真实档无 SO 干员也无这两桶，登录无条件播种 63 条是参考实现的私服便利。`ACTIVITY` 任务盲发按证据保留（`MissionData.CountEndTs` 3673/3701 为 -1、客户端不上报进度，收紧需与活动播种+新端点一起落地）。
>
> **第一百二十一 切片（集齐章事件驱动：`PreMedalIdList` 空 `Template` 80 枚）**
>
> 这 80 枚不是「活动纪念章」而是「集齐章」：内容包 `PreMedalIdList` 非空集合与空 `Template` 集合 1:1 重合。官服在「前置章全部达成的那个事件」结算（17 枚已达成章的 `fts` 与最后前置章 `fts` 逐秒相等），登录不回补（`stage_complete_02` 至今未达成可证）。实现上 `refresh_medals` 维护本轮首次点亮集合 `newly_finished`，第二轮逐枚门控「该章任一前置章在本轮首次点亮」才写 `fts=now`/`val=[]`；原实现的「每轮无条件重跑第二轮」会让真实档首次登录多出 `stage_complete_02`。
>
> **第一百二十切片（危机 V1 分数章 / 复刻轮换分数章 / 累计签到章 / 战役消费章 32 枚）**
>
> 四条判定与各自的数据源：`CrisisStageScoreBeforeTime` 读 `crisis.permanent.point`（赛季历史最高单场风险）并要求**同步时刻** ≤ `param[3]` deadline（参考实现在事件时刻比较；不用 `pointList` 领奖时间，实测它晚于勋章 `fts`）；`RecalRuneStageScoreSome` 参数 `[seasonId, stageId, threshold]` 读 `recalRune...record`；`TotalCheckinCount` 进度取 `max(showCount, 冻结基线 + 签到事件计数)`（签到成功与 WAL 重放各 bump 一次）；`CampaignsDiamondLimit` 要求分区存在 + 参战记录 + `campaignTotalFee>=1800`。跳过 `CrisisTempClearSome` 12 枚（依赖本仓不写的 dailyTask 事件）与 `FullPotentialOverflow`/`PermUpgrade` 各 1 枚（无数据源）。
>
> **第一百一十九切片（单场战斗统计勋章族 39 枚 / 14 模板 + WAL 重放顺序缺陷）**
>
> 勋章引擎新增 14 个模板分支，全部从战报 `BattleData` 回算：`completeState` 门槛（`gate=param[0].max(2)`）、`extraBattleInfo` 复合键（`"DETAILED,<key>,..."` 按参数子串聚合，与 DoctoratePy `mission.py:380-399` 同口径）、`enemyStats` 的 `{Key:{enemyId,counterType},Value:N}` 行匹配（EnemyActiveLess 精确匹配、KillSurvive 只看 enemyId）。`PassStageWithActiveTotal` 是跨关累计型，进度记入 `dnExt.medal.counters`。写档形状按真实档实测：多数模板 `val=[[1,1]]`，LessDeploy 与 DetailDiffCountMore 写 `val=[]`；`LessDeploy` 的判定是严格 `<`。
>
> 同时修掉一个跨切片缺陷：WAL op 210 重放顺序原为「先写 val 再补 fts」，`entry_done` 判真后 fts 永远补不回（kill -9 后「有进度没点亮」）；重放改为 counters→medals（补 fts）→vals，第一百一十七切片的两族同时受益。真实官服档 26 枚已达成样本 `val/fts/rts` 零差异。
>
> **第一百一十五切片（社交限额与助战校验：好友 115 / 每日申请 100 / 星标 5 / 助战 3 槽）**
>
> 社交族此前只校验冷却与干员实例存在，限额全在客户端：好友数无上限、每日申请无上限、助战可塞 9 个甚至重复高星。内容包 `gamedata_const` 给出 `BaseMaxFriendNum=115`、`FriendAddUidLimit=100`、`MaxStarFriendNum=5`、`RequestSameFriendCd=14400`、`FriendAssistRarityLimit=[4,-1,-1]`；其中**助战可设置槽位数 = `FriendAssistRarityLimit` 长度 = 3**，`MaxSquadAssistDisplayNum=9` 只是助战选择界面展示的提供者数（客户端 `FriendAssistState.cs:99-138` 按槽下标读该数组并本地拦截）。
>
> 限额落点：每日申请数按 `request_log` 当日 04:00 日界的不同目标计数（同目标当天重发不占额，历史每日表不需要新字段）；好友数在**接受**申请时校验双方（发送不拦对方满，与官方「接受时才发现」一致），超限 400 且申请保留；星标上限改为 net 层传入的参数；助战校验槽位数/逐槽稀有度/重复/归属，缺包回退实测 `[4,-1,-1]`。拒绝用 400 + 中文 msg，与该族端点契约没有 `result` 字段保持一致。
>
> 仍留在编译期的值是 115/100/5/14400 与回退稀有度数组（未接 `GameConstants`），信用上限 300 未实现；官方拒绝语义是否走业务 `result` 未能取证。
> **第一百一十六切片（勋章首次达成的 `medalFinish` 推送，口径收紧到有奖励组的勋章）**
>
> 客户端 `SyncDataResponse : PlayerInitResponse` 有 `pushMessage`，但服务端回算勋章时只写 `fts` 不推提示。初版把「所有首次点亮的勋章」都推，官服 Lua `server/rules/medal.lua` 的 `Medal.PushCompleted` 注释推翻了这一点：`medalFinish` 只写在 `rewardMedal` 里，而 `rewardMedal` 只在勋章**有 `medalRewardGroup`** 时被调用 ⇒ 无奖励组的勋章完成时不推，函数只推 `rewardPending`。
>
> 落点：`medal_progress` 的 `MedalDef` 增 `has_reward_group`（`MedalRewardGroup` 非空），首次写 `fts` 时只有带奖励组的章才进推送列表（达成判定与计数不受影响）；shard 在 syncData 响应的 `user` 之后、`playerDataDelta` 之前追加 `pushMessage:{medalFinish:{idList}}`，带推送的响应不写 body 缓存，WAL 重放只补状态不重推。内容包里 1679 枚仅 2 枚带奖励组（`medal_player_recruitcount_03/_05`），实际推送量极小。
>
> 余差：官服在完成事件当下推、本仓在下次 `syncData` 回算补推；战斗结算（battleFinish）路径不推；断连即丢提示；`type-map.json` 的 `SyncDataResponse` 未列基类字段 `pushMessage`。
> **第一百一十四切片（`status.lastOnlineTs` 同事务推进 + ACTIVITY 任务桶结论）**
>
> 审计遗留的「最后在线不更新」不是显示层问题：`social_profile.rs` 读的就是 `status.lastOnlineTs`，而服务端此前只在种子/客户端回写时改它。官服 Lua `user/status.lua` 的 `refreshTime` 在同一事务写 `lastRefreshTs` 与 `lastOnlineTs`，真实档两字段相等，参考实现也拿它做 60s 节流 ⇒ 每次刷新（`status.lastRefreshTs != now`）时两者一起推进，幂等且不额外开事务。
>
> 同时确认 ACTIVITY 任务桶**不需要播种**：真实存档里 `DAILY/WEEKLY/GUIDE/MAIN/SUB/OPENSERVER` 各有条目而 `ACTIVITY` 为 0，说明活动任务是活动路由按需写入；审计把它列为「MISSING」属于误判，第一百零九切片的播种逻辑不应扩展到 ACTIVITY。
> **第一百一十三切片（/user/buyAp 数据驱动：不限次数 + 999 理智上限；mailCollection 审计纠正）**
>
> 审计 session #4（`/user/buyAp` WEAK）与 #47（`/mailCollection/getList` DEV）在同轮并行修/复核：
> ① buyAp 原实现硬编码每日 10 次、完全不读上限阈值，而内容包 `gamedata_const` 有 `BuyApTimeNoLimitFlag=true`、`ApBuyThreshold=999`、`OneDiamondAp=135`（PascalCase，slot 68/70/90/134）。
> PRTS 理智页写明「使用至纯源石：消耗 1 颗至纯源石，立刻回复 135 点理智。最多恢复至 999 点理智，若有溢出 999 点理智的可能性则无法使用」，且没有每日次数限制 ⇒ 官方把「次数」与「上限」都做成了数据开关。
> `buy_ap` 改为先按阈值判溢出（`ap + OneDiamondAp > ApBuyThreshold` ⇒ `result:1` 空增量、不扣石），`BuyApTimeNoLimitFlag=true` 时跳过每日额度分支（旧包 false 仍保留 10 次 + 跨天惰性重置），源石不足仍 400。
> ② mailCollection 的「字段名错」经客户端 `MailCollectionGetListResponse` 的 `[JsonProperty]` 复核为**假阳性**：wire 键就是 `collections`/`extra`；真实缺口是 per-player 解锁状态（存档无字段、无写入端点、`MailArchiveItemData` 无解锁条件），保留 DEV 但改判因由，本轮 0 代码改动。
>
> 验证 70 项断言全绿（真实存档 853→988、二买 result:1、SIGKILL 后仍 result:1、ap=0 连买 7 次后阈值拦截、864+135=999 恰好允许、diamond=0 双 400）；buyAp p50 0.58 / p95 1.22ms。
> 计数：session #4 WEAK→OK、#47 DEV 保留（因由更新）；session `25/29/2/0/2` → **27/28/1/0/2**，总览合计仍 275（参 [summary.md](../route-audit-2026-11.md) 四之三十）。
> **第一百一十二切片（社交 wire：getFriendAndRequestSendList 响应契约 + getFriendList alias 对齐）**
>
> 审计 session #30（DEV）与 #31（WEAK）都来自同一类错误：手拼 JSON 而不是照客户端类。
> 客户端 `GetFriendAndRequestSendListRequest` 零字段；`GetFriendAndRequestSendListResponse` **不继承** `PlayerDeltaResponse`，只有 `friendsList:[{uid,friendAlias}]`（`FriendSimpleInfo` 仅两键）与 `requestSendIdList`；
> 而未改动的 `contracts/type-map.json` 本就如此声明，说明原实现（`friends/friendAlias/resultIdList` + 完整名片 + delta）是硬错。
> `server.rs` 改为 plain envelope、`friend_simple_json` 严格两键；`requestSendIdList` 取新增的 `SocialState::sent_request_targets`——申请冷却记录（`request_log`）不等于待处理申请，必须与目标收件箱交叉判定且排除已是好友，按 ts 升序去重。
> `getFriendList` 的 `friendAlias` 改为按请求 `idList` 顺序逐项 find（非好友位空串）、`resultIdList` 回显 `idList`，对齐 `CommonInviteDialog.cs:850` 的「按 friends 同下标取 alias」。
> 契约层清空该路由请求体、envelope 改 plain、`type_source` 改 client；`contract-gen` 相应放宽非 delta envelope 的 delta 个数上限（0..1，兼容现网 4 个本就声明 playerDataDelta 的 plain 端点），布局校验由 Rust 参数名改比 wire 名。
>
> 验证 39 + 69 项断言全绿（反序/子集/非好友/重复冷却/接受拒绝申请/坏 body 400/friendsList 恰两键）；getFriendList p50 0.80 / p95 1.39ms、另一条 0.54 / 0.92ms。
> 计数：session #30 DEV→OK、#31 WEAK 保留（alias 已修、`FriendData` 字段仍缺）（参 [summary.md](../route-audit-2026-11.md) 四之二十九）。
> **第一百零八切片（mission / medal 路由语义：confirmMultiGroup 双字段、活动任务兜底、勋章推送）**
>
> mission 6 条与 medal 2 条此前属「未覆盖路由」，本轮逐条核对（审计见 `docs/audit/mission.md`）。三条硬缺口：
> ① `/mission/confirmMultiGroupMissionList` 官服客户端传 `missionIds`（参考实现 `mission-batch.ts:46-58` 注释记录抓包 R-1786877191677-0085），
> 我们的契约只解析 `missionGroupIds` → 客户端每次批量领取都整批空转。契约 body 拆成 `mission_ids`(missionIds) 与 `mission_group_ids`(missionGroupIds, compat)，
> net 透传、shard 分发、WAL payload 与重放全部带上新字段（重放兼容只有 `missionGroupIds` 的旧 WAL）；规则层语义改为「先逐条确认 `missionIds`、再逐组确认 `missionGroupIds`」，
> 单条失败只 warn 不中断整批，响应 `items` 只含任务奖励（组奖励只进 delta，与官方 `ConfirmMissionGroupResponse` 无 items 一致）。
> ② `confirmMission` 对不在 `mission_table` 的活动任务与特勤干员任务直接空返回：`activity_table.MissionData` 3701 条（`55sideActivity_*`/`1arkhubActivity_*`，带 `Rewards`）、
> `special_operator_table.NodeUnlockMissionData` 60 条（dict，键即任务 id，无 rewards）都不在 mission_table。新增 `confirm_data_only_mission` 兜底：
> 特勤干员任务只置 `mission.missions.SPECIAL_OPERATOR.<id>.state=3`；活动任务发 `Rewards` 并置 `ACTIVITY` 桶 state=3，奖励含 `act1arkhub_token_seal` 时
> 同步累加 `activity.ARK_HUB.act1arkhub.coin` 与 `tshop.shop_act1arkhub.coin`（只在该子树已存在时写，不凭空造活动状态）。判重仍用 `state=3`（官方存档无 `confirmed` 字段）。
> ③ `/medal/rewardMedal` 领取生效后缺 `pushMessage("medalFinish",{idList:[medalId]})`（参考实现 `medal.ts:147`）：`reward_medal` 改为返回 `MedalRewardOutcome{items,finished}`，
> shard 在 `finished` 时把 `[{"path":"medalFinish","payload":{"idList":[medalId]}}]` 写进契约 response 新增的 `pushMessage` 字段（与 addonStory/unlock 同通道）。
>
> 验证 68 项断言：活动任务领 50 个 `act55side_token_record` 且 state=3、重复幂等；`confirmMultiGroupMissionList` 传 missionIds 真领、传 missionGroupIds 组奖励只进 delta、
> 混合请求 items 只含任务奖励；`confirmMissionList` 坏 id 不中断好 id；特勤任务 state=3 无奖励；枢纽任务两种币各 +50；勋章领取 items+medalFinish+rts=now、重复领无推送；
> `setCustomData` 写 currentIndex/customs；kill -9 纯 WAL 重放后奖励/状态/币/自定义布局不翻倍且两次 stderr 0 字节；未知 id/坏 secret 等协议边界按约定拒绝。
> confirmMission p50 0.52 / p95 0.75ms、setCustomData p50 0.40 / p95 0.49ms。审计新增 mission 面 8 条判定 8/0/0/0/0，
> 总览合计 137/82/24/10/14 = 267 → 145/82/24/10/14 = 275，未覆盖 43 → 35 条。
> 已知取舍：不播种任务（官方存档 ACTIVITY 桶为空、SPECIAL_OPERATOR 桶不存在，播种会往 syncData 增量加数据，留待抓包证据）；
> 活动任务不校验进度（与参考实现一致，只防重复）；勋章进度达成（fts 点亮）尚不推 medalFinish。
> **第六十九切片（商店只读 16 端点，shop 16/34）**：规则层新建 `dtnext-rules/src/shop.rs`（约 530 行）。
> 商品静态售卖表不在内容包内：内容包 `shop_client_table` 只有展示/解锁/礼包元数据（14 个容器），在售商品拆在外置
> `data/shop/*.json`（12 份表，共 392,061 B，随仓库提交；形状取自参考仓库夹具，数值不可信）。`ShopTables::from_dir`
> 启动期一次加载并由各分片 `Arc` 共享（配置 `shop_path`，缺省 `data/shop`，目录缺失时列表退化空并 warn）。
> 列表投影公式 = 静态表 + 存档已购合并 + 客户端响应类字段补齐（客户端对缺失字段会 null 解引用）：
> Low 补 `groupsInfo/shopEndTime/newFlag/type`；High/Classic/Extra 的静态 `goodEndTime` 停留在数据版本当时
> （实测 19/19、3/3、17/17 全过期），按参考实现 `_keepStaticGoodsOpen` 把 `goodStartTime/goodEndTime` 整体顺移为
> `now-60 / now+90 天`——只改 end 客户端仍显示负剩余，因为界面按 start+14 天算；REP 把 `availCount` 抬到
> 存档已购数（`good_REP_1` 460→600），避免客户端算出的剩余数为负；Skin 以 `skin_table.CharSkins` 过滤不存在的
> skinId、按过滤后顺序重排 `slotId`（注入伪 skinId 验证被丢弃），并补 `gachaGoodList`；GP 补
> `condtionTriggerGroup/conditionChooseGroup`（客户端原拼写）；Furni 给每个 group 补 `imageList`；Social 合并存档
> `charPurchase/costSocialPoint`（玩家数据优先）并给缺失 `creditGroup` 补 `creditGroup1`；VoucherSkin 只留
> `isRedeem` 且皮肤存在的条目（当前数据 0 条）。`getGoodPurchaseState` 按请求 `goodIdMap` 的 7 个桶
> （LS/HS/ES/CASH/GP/SOCIAL/CLASSIC）逐 goodId 判 `1`/`-1`（存档 shop 分区的 `info[{id,count}]` 命中即 -1，
> GP 嵌套分档取各档最大 count），未知桶与非法形状忽略。`getCashGoodPurchaseResult` 回 `{result:{info}}`；
> `checkForbidden` 按真实 CS 契约回 `{gacha:[],shop:[]}`（参考实现的 `{forbidden,reason}` 字段名错，不采用）。
> 13 个列表端点全部只读：不写存档、不写 WAL、必带空 `playerDataDelta`。契约 207 → **223** 端点、服务码覆盖
> 222/348（shop 服务码 16/34；余 18 个 buy/decompose/useVoucherSkin 留待写端点切片）。
> 已知取舍：不实现参考实现的动态自动商品（按卡池生成干员/皮肤商品、跨日/跨月刷新存档），读端点保持无副作用；
> `shop_client_table` 的礼包元数据暂未参与列表装配；`getSkinGoodList.charIdList` 与参考实现一样忽略。

> **第七十切片（商店写端点 18 个，shop 34/34）**：规则层新建 `dtnext-rules/src/shop_buy.rs`（约 1,050 行）。
> 写路径统一「先校验后写」：数量非正整数 → `RuleError::bad_request`（400）；未知商品 / 限购（`availCount>0 && 已购+count>avail`）/
> 余额不足 / 已拥有 / 票券不匹配 → `BuyOutcome::rejected()`（200 + `result:1` + 空 `items`，不写存档、不写 WAL）；
> 成功 → `RewardBundle` 经 `grant_rewards` 入账并发 `items`，只记一条 WAL。货币按静态表 `price` 扣：LS=lggShard、HS=hggShard、
> Classic=classicShard、Extra=inventory 4006、EPGS=`EPGS_COIN`、REP=`REP_COIN`、LMTGS=`price.id`、Social=`status.socialPoint`、
> Furni=3401（COIN_FURN）或 4002（DIAMOND）、Skin=androidDiamond；`buyFurniGroup` 逐件校验后一次扣总额、全成或全败。
> 购买记录：`shop.<store>.info=[{id,count}]`（累加）；HS/CLASSIC 进度商品 `progressGoodId` 走 `progressInfo{pgid:{order,count}}`，
> 一次只推进一档（最后一档才 +count）；Social 另记 `costSocialPoint` 与 `charPurchase`；`buySkinGood` 写 `skin.characterSkins/skinTs`；
> `decompose*` 按 `gacha_table.{Potential,ClassicPotential}MaterialConverter` 的稀有度下标转换潜能道具。
> CASH 商品（`buyCashGood` / `buyGPGood` / `buyGPGoodWithTicket`）是外部支付通道：私服无支付回调，配置
> `shop_free_cash_purchase`（缺省 **false**，安全默认）为 true 时才发货；`buyCashGood` 按首次 x2 规则发钻石、`buyGPGood` 直接发
> 礼包内容（不扣钻石）、`buyGPGoodWithTicket` 校验票券价格档等于礼包 `price` 后扣 1 张票券。`buyGachaSkinGood` 因内容包与静态表
> 都没有盲盒池数据，恒业务拒绝但回可解析的 `skinId:null`；`useVoucherSkin` 要求商品 `isRedeem`、`currencyUnit != DIAMOND`、
> 皮肤未拥有、凭证足额，否则纯空增量。WAL 新增 `OP_SHOP_BUY_LOW_GOOD=146` … `OP_SHOP_USE_VOUCHER_SKIN=163`，只记业务成功操作，
> 重放调用同一规则函数（`free_cash=true`，记录存在即当时已放行）。契约 223 → **241** 端点、服务码覆盖 240/348（shop 34/34）。
> 已知取舍：不实现参考实现的跨日/跨月刷新与卡池自动商品；`buyFurniGroup` 对已拥有家具仍可重复购买（与参考实现一致）；
> `decompose` 只处理请求列表内干员的潜能道具，不做全仓库扫描。
> **第七十一切片（危机合约 V1/V2 18 端点，crisis 11/11、crisisV2 7/7）**：规则层新建 `dtnext-rules/src/crisis.rs`（约 1,200 行）。
> 静态数据两层：内容包只有 crisis_table 的 SeasonInfo / crisis_v2_table 的 SeasonInfoDataMap，地图节点、符文计分、挑战/奖励/商店商品
> 定义只存在于参考仓库的外置 JSON；因此把 `data/crisis`（cc0-cc12，13 份）与 `data/crisisV2`（cc1-cc4，4 份）随仓库提交，
> 启动期一次 `CrisisTables::load`（配置 `crisis_v1_path`/`crisis_v2_path`/`crisis_v1_season`/`crisis_v2_season`，缺省
> `data/crisis`、`data/crisisV2`、`cc1`），各分片 `Arc` 共享。V1 语义：`getInfo` 刷新 `lst/nst/training.nst/current`；
> `battleStart` 只按 `stageRune[stageId][rune].points` 累加风险点并把凭证塞进 `crisis.pendingBattle{kind:"v1",stageId,rune,totalRisks,ts}`；
> `battleFinish` 消费凭证，`permanent.point`/`challenge.topPoint` 取历史最高（凭证缺失时按存档既有 point 回包，不臆造 0）；
> 三个 `challengeReward*` 只写领取时间戳（`taskList[id].rts`、`challenge.pointList[id]`、全部 -1 置 now），items 恒空；
> `buyGoods` 无价格/库存表，只按 goodId 累加 `shop.info[{id,count}]`；`unlockMapRank` 写 `map[id].confirmed=1`（rank 不动）、
> `unlockRune` 写 `permanent.rune[runeId]=3`；`getGoodList`/`getAllItems` 按客户端 CS 类形状返回（空 permanent/season/progressGoodList、
> 存档 shop+box）。V2 语义：`battleStart` 校验 map 属于当前赛季（否则 400）并存凭证；`battleFinish` 按 `runeSlots` 纯规则计分 ——
> 每个 bag（指标集）要求其所有互斥组都选中该组最高分槽位，满足则 `scoreCurrent[bag.dimension] += rewardScore`；
> 再逐槽累加 `runeDataMap[rune].score`（START/END 的 runeId 为 null 跳过，不塞进 runeIds）——写 `permanent.scoreSingle` 逐维 max、
> `permanent.runePack[pack]=1`、挑战节点（`PassWithDimScore` 任一维 ≥ 门槛 / `PassWithRunes` 携带清单节点数 ≥ 门槛）置 READY(1)、
> 奖励节点（`requestBagIdList` 命中数 ≥ `requestBagCnt`）置 `reward{state:1,progress}`；轮换图写 `temporary[mapId].{state,scoreTotal,rune,challenge}`；
> `confirmMissions` 三类节点 1→2 并按静态 `rewardList` 发奖（CHALLENGE 任意图、RUNEPACK/TREASURE 仅 PERMANENT；轮换图无记录不新建），
> `CRS_SHOP_COIN_V2` 特判直接写 `crisisV2.shop.coin` 并合成 `rewards` 条目（参考实现对该币种 no-op，会静默吞掉 300/500 币，这里修正）；
> `getSnapshot` 恒 `{simple:{},detail:{}}`、`getGoodList` 同 V1 空壳、`buyGood` 只记 `shop.info`。WAL 新增 `OP_CRISIS_GET_INFO=164` …
> `OP_CRISIS_V2_CONFIRM_MISSIONS=181`（只读端点不写 WAL），重放按状态重算。
> 真实存档（种子 `tmp/crisis-seed.json`，冻结 1760000000）86 项断言全绿：V1 5 符文 → totalRisks 8 → point/topPoint 8、无凭证回 8、
> buyGoods 30→32、pointList/unlockRune/confirmed 落盘；V2 4 槽（node_2..5）单维 110（bag pack_1 10 + 4×25）、全槽 54 节点
> 单维最高 290（dim1/dim2）、runePack 9 个指标集全 READY、reward_1/2/3 全 READY、confirmMissions 发 150 币 + 皮肤 `char_131_flameb@whirlwind#6`、
> 轮换图写 temporary、getSnapshot 空、4 组协议负例；kill -9 后同 WAL 重启 `pending_records=33`，`crisis`/`crisisV2` 分区与原状态
> 逐字节一致（sha256 同）。契约 241 → **259** 端点、服务码覆盖 258/348（crisis 11/11、crisisV2 7/7）。
> 已知取舍：cc1 的 keypoint 门槛是 300/400/540，而该图全槽位单维最高 290（数据本身不可达，按参考实现「任一维达标」不伪造），
> 挑战节点在本赛季保持空；不实现参考实现的 V2 勋章事件派发；V1 battleStart 凭证只存玩家存档（不跨进程，崩溃后 battleFinish 按既有分回包）。

> **第七十二切片（高级寻访 5 端点，gacha 12/12）**：规则层新建 `dtnext-rules/src/gacha.rs`（1,317 行）。
> 静态数据分两层：内容包 `gacha_table` 只有 `GachaPoolClient`（457 池，含 `OpenTime/EndTime/GachaRuleType`(int 枚举)/
> `LMTGSID`/价格档）与 `NewbeeGachaPoolClient`（3 个新手池）、`FreeGacha`（27 条免费次数窗口），真正决定抽到谁的
> `availCharInfo`/`upCharInfo`/`weightUpCharInfoList`/`limitedChar` 只存在于参考仓库的外置 `gacha_detail_table.json`
> （453 池详情，5,061,903 B）；该表随仓库提交到 `data/gacha/`，配置 `gacha_detail_path`（缺省 `data/gacha/gacha_detail_table.json`），
> 启动期 `GachaTables::load` 一次加载并按 `character_table` 过滤不存在的 charId（版本差），缺详情池回退「首个完整详情」并清空
> upCharInfo.perCharList / limitedChar / weightUpCharInfoList，保证客户端至少能渲染。
> 消耗与校验（`advancedGacha` / `tenAdvancedGacha`）：按请求 `GachaType` 选券种 —— Diamond 扣 `4003 DIAMOND_SHD` 600（BOOT 池 380），
> 十连 6000/3800；SingleTicket=`TKT_GACHA`、TenTicket=`TKT_GACHA_10`、TenSingleTkt=`TKT_GACHA`×10、ClassicSingleTicket=`CLASSIC_TKT_GACHA`、
> ClassicTenTicket=`CLASSIC_TKT_GACHA_10`、classicTenSingleTicket=`CLASSIC_TKT_GACHA`×10、LimitSingle=`LIMITED_FREE_GACHA`；
> UseItem/CombineTenTicket 用请求 `itemId`/`itemList`（缺失或空 → 400）。整批消耗先全量校验余额再扣费，非法券种/余额不足/空消耗一律 400。
> 概率：`per6 = 详情 rarityRank=5 的 totalPercent`（0.02，BOOT 池为 0.35 档）；`gacha.normal[poolId].nonHit` 记录连续未出六星数
> （官方把它放账号侧，DN 文档化扩展），`per6 += nonHit >= 49 ? (nonHit-49)×0.02 : 0`；未中六星则按各稀有度 totalPercent 加权抽 rank，
> 若 `cnt+1 == maxCnt` 且 `avail != false` 且抽到 rank<4 则抬到 4（一次性五星保底，抽后 avail 置 false 只降不升）。
> 选干员：玩家自选 UP（`gacha[子结构][poolId].upChar`，键为 **rarityRank**）中该稀有度非空时只从自选抽；否则 `upCharInfo.perCharList[rank]`
> 命中 `rand < percent×count` 走 UP 列表；否则从 `availCharInfo.perAvailList[rank]` 排除 UP 列表后抽，并把 `weightUpCharInfoList` 同 rank 的
> charId 各追加 4 份。出干员统一走 `grant_char`（新干员建档、重复干员潜能道具与凭证），并发放限定池 `LMTGS_COIN`。
> 三个池型特例：① 新手池 `gacha.newbee{openFlag,cnt,poolId}`，换池 cnt 清零，第 `GachaTimes`（21）抽强制 6★ 且 `openFlag=0`，超配额 400；
> ② SINGLE 定选 `gacha.single[poolId].{singleEnsureCnt,singleEnsureUse,singleEnsureChar}` 每抽 +1，≥150 强塞 up 六星首位、≥300 强塞次位，
> 抽到 UP 列表成员即清零；③ LIMITED 的 `leastFree` 按自然日刷新（`freeDay=now/86400` 扩展字段，窗口外按 0），
> `getFreeChar` 在 `poolCnt>=300` 且未领时发当期 UP 六星（不入保底计数）并置 `recruitedFreeChar=true`，否则 `result:1`。
> `getPoolDetail` 只读不写 WAL：把玩家自选 UP 合并进 `upCharInfo.perCharList`（同稀有度覆盖 charIdList、count=1、percent=0.35）、
> 缺 `gachaObjGroups` 补 null；`choosePoolUp` 校验池与干员存在后原值写回 `gacha[子结构][poolId].upChar`，两份校验失败均 `result:1`。
> 回放：规则函数接受 WAL 记录的 `charIds`，有值则跳过 RNG、按干员稀有度还原 rank，再走同一套账本推进与入队；
> WAL 新增 `OP_GACHA_ADVANCED=182` / `OP_GACHA_TEN_ADVANCED=183` / `OP_GACHA_CHOOSE_POOL_UP=184` / `OP_GACHA_FREE_CHAR=185`（getPoolDetail 不写 WAL）。
> 真实存档（种子带 460 池、冻结 1762000000）76 项断言全绿：各券种/钻石余额链逐笔核对、新手池第 21 抽强制六星、SINGLE 第 150 抽强塞 UP、
> LIMITED 免费次数与 300 抽赠送、自选 UP 与详情合并、缺详情池回退、全套协议负例；kill -9 后同 WAL 连续两轮重启，gacha 分区逐字节一致
> （sha `0854832a…`，15,761 B）。契约 259 → **264** 端点、服务码覆盖 263/348（gacha 12/12）。
> 教训：① `PlayerState::set_value` 写整对象会落成 Raw 叶子，之后按子路径写会报 `hits a non-object` —— `write_pity` 改为逐字段 set_i64 才补建中间对象；
> ② 响应增量在 `playerDataDelta.modified` 下；③ `chooseChar` 字典键是稀有度序号（六星 `"5"`）而不是 `"6"`；④ 失败请求不回滚已推进的账本（新手池配额）。

> **第七十三切片（重构符文 3 端点，recalRune 3/3）**：数据全在内容包 `crisis_v2_table`.`clz_Torappu_CrisisV2SharedData`.`RecalRuneData`
> （2 赛季 × 4 关，逐关符文分值 + 奖章门槛 + ItemBundle 奖励），无外置 JSON；规则层新建 `dtnext-rules/src/recal_rune.rs`。
> 语义：battleStart 校验赛季/关卡后把 `{seasonId,stageId,runes}` 写入 `recalRune.pendingBattle`（DN 文档化扩展键，客户端忽略）
> 并回固定 `battleId`；battleFinish 消费上下文，得分 = 所选符文在该关 `Runes[runeId].Score` 之和（表里缺项按 0），
> 可选 `data` 用 tower 的 AES 解密取 `completeState` 与 `battleData.stats.leftHp`（解密失败/无 data 按通关，对齐参考实现），
> 随后写 `stage[stageId]={state,record,runes}`：`state=1` 不可逆、`record` 单调不减、同分不算新纪录、
> runes 记录取得该 record 那次作战；未通关仍建条目（state/record=0）。
> gainSeasonReward 的奖章数 =「record ≥ 该档关卡奖章分」的关数，达到 `ConstData.Junior/SeniorRewardMedalCount` 才可领；
> 已领回空 `items` 且不写 WAL；领取写 `reward.{junior|senior}=1` 后走 `grant_rewards`，本切片补齐 `HOME_BACKGROUND` 入账
> （整条 `{unlock: now}` 写 `background.bgs[id]`，对齐参考 `background:get`）与既有 FURN 入账。
> WAL 新增 `OP_RECAL_RUNE_BATTLE_START=186` / `OP_RECAL_RUNE_BATTLE_FINISH=187` / `OP_RECAL_RUNE_SEASON_REWARD=188`；
> 重放不查静态表、不解密，直接按记录结论落档（finish 重算 newRecord 与 live 一致）。
> 验证：真实存档（种子无 recalRune 分区，冻结 1760000000）61 项断言全绿（四关 14/15/16/15、重复同分不刷新、junior/senior 门槛与
> 重复领取、家具与背景入账、无上下文 400、坏 JSON/坏档位 400、无 secret 401、坏 data 按通关）；kill -9 后同 WAL 重启
> `pending_records=23`，recalRune / background / 目标家具三处逐字节一致（sha `167749dd…`），重放后领取幂等 8 项全绿。
> 契约 264 → **267** 端点、服务码覆盖 266/348。
> 取舍：battleStart 额外做一次赛季/关卡校验（参考实现不校验，非法赛季要等 finish 才报错），fail-fast 便于定位。
> **第七十四切片（模板商店 2 端点，templateShop 2/2）**：数据是外置表 `data/shop/templateShop.json`（34 家活动商店，526,313 B，
> 形状取自参考仓库、数值为夹具不可信），沿用配置项 `shop_path`；规则层新建 `dtnext-rules/src/template_shop.rs`。
> 归一：顶层是 `{shopId: shop}` 字典；`shopGroup`/`shopGood` 是字典、`progressGoods` 是
> `{progressGoodId: [{order,price,item}]}`，数组形态同时兼容（每项包 `{progressGoodId,items}` 时取 items）。
> getGoodList：返回归一商店 + `allPriceDict[{startTime,maxPrice}]`（maxPrice = 全店一次买完的总价：NORMAL 累加 price、
> PROGRESS 累加全部档位价），`nextSyncTime=-1`；`tshop.{shopId}.coin` 不足 maxPrice 时**补足**（活动币镜像优先，
> 见下），只补差、不写库存物品——与参考实现同口径，客户端商店币显示取自 tshop.coin。
> buyGood：`count<=0`/未知店/未知商品/超 `availCount`/余额不足一律 `result:1` 且零副作用；
> PROGRESS 按 `tiers[bought+i]` 逐档计价与发物（任一档缺失整单拒绝，避免「单档价 ×count 却只推进一档」），
> 成功写 `tshop.{shopId}.{coin,info:[{id,count}],progressInfo}` 后 `grant_rewards`；`progressInfo.{pgid}={order,count}`
> 中 order 存「下一次将购的档位序号」（1 起），档位全部买完后 count 累计超出次数（对齐参考实现）。
> 活动币镜像：`shop_act1arkhub`→`activity.ARK_HUB.act1arkhub.coin`、`shop_act53side`→`activity.TYPE_ACT53SIDE.act53side.actCoin`，
> 只在活动分区已存在时读写；有效币取两者较大值。
> WAL：`OP_TEMPLATE_SHOP_GET=189`（只记补币 `{shopId,coin}`）、`OP_TEMPLATE_SHOP_BUY=190`
> （`{shopId,goodId,count,price,progress,items}`）；重放不查静态表，按 payload 结论落币/记购买/发物。
> 验证：真实存档种子（剔除 shop_act22sre 既有购买记录与相关 tkt/puzzle 余额，冻结 1760000000）63 项断言全绿
> （PROGRESS 跨档 200/240/280/320/360、限购 3 与档位耗尽的拒绝、未知店空列表、枢纽店补币 1780、4 类协议负例）；
> kill -9 后同 WAL 重启 `pending_records=19`，tshop/inventory/status/activity/furniture/background 六分区 sha 一致
> （`58fb4078…`，183,979 B），重放后幂等 4 项全绿。契约 267 → **269** 端点、服务码覆盖 **268/348**。
> 取舍：不做参考实现的跨日/跨月商店刷新与自动商品生成（静态表没有动态商品）；活动币镜像只做已知两家，
> 其余活动币商店按 tshop.coin 记账。
> 教训：真实存档里 `shop_act22sre` 已有购买记录（部分商品已到限购），验收种子必须先剔除；PROGRESS 5 档时第 5 次购买
> 仍是合法档位、第 6 次才拒绝（off-by-one 复查）；`TKT_GACHA` 入账字段是 `status.gachaTicket` 而非 `tkt`。

> **第七十五切片（支付订单 6 端点，pay 6/6）**：商品表是外置文件 `data/shop/AllProductList.json`（386 条商品位，
> price 单位为分），沿用 `shop_path`；订单持久化到玩家所属分片的 `state.redb` aux 行 `pay:orders`（`aux_set_durable`；旧 `data/pay/orders.json`
> 仅在首次启动一次性导入，`pay_orders_path` 之后只读）。
> 规则层新建 `dtnext-rules/src/pay.rs`：`PayTables` 按 store_id 查商品，下单要求 found + 在售 + goodId 非空且与商品位
> `product_id` 一致；订单号 = 14 位 UTC 时间（YYYYMMDDhhmmss）+ 18 位伪随机数字，跨进程按已有订单去重（冻结时钟下
> 仅靠「时间 + 进程内计数器」会与历史订单撞号）；extension 是 JSON 字符串（appCode/amount/productName/
> extension.appStoreProductId/uid/outOrderId/ts/platform/sign），字段形状对齐参考实现抓包。
> confirmOrder 状态机：订单不存在或归属不符回 result 1（goodId 空）、已 delivered 回 result 1（goodId 保留）、
> 非 fake 模式要求 paid；发货前复核商品表（防历史/伪造订单）；发货按 goodId 前缀：CS_ 走 `shop_buy::buy_cash_good`
> （钻石，首充双倍按存档购买记录判定）、GP_ 走 `buy_gp_good`（组合包），两者都用 free_cash；GP_ 且无发放项
> （月卡等）拒绝且订单保留可重试；成功才把订单置 delivered 并写 deliveredAt。
> getUnconfirmedOrderIdList 返回本 uid 且 status != delivered 的订单号；Appstore 三个端点（create/confirm/confirmNew）
> 客户端不走，照参考实现回固定 `{result:0,playerDataDelta}`。
> WAL：`OP_PAY_CONFIRM=191`（payload `{orderId,goodId,storeId,amount,productName}`），顺序是「规则改状态 →
> log_record → 写订单文件」，重放不查订单状态、不查商品表，按 payload 重新执行一次发货并标记 delivered，
> 以覆盖「订单已落盘但玩家状态未快照」的崩溃窗口；createOrder 只写外部订单文件，不产生玩家状态变化，不记 WAL。
> 验证：真实存档种子（剔除 `shop.CASH.info` 以便观察首充，冻结 1760000000）63 项断言全绿（CS_1 首充 +2 钻、
> CS_2 +13 钻、GP_Once_1 222 个干员礼包、GP_mCard_1 / GP_gW_10_W_1 商品缺失 result 1 且订单保留、重复确认、
> 未知订单、Appstore 固定体、4 类协议负例）；kill -9 后同 WAL 重启 `pending_records=8`，status/shop.CASH/chars
> 三处 sha 一致，订单文件仍 5 条（3 delivered / 2 created），重放后 12 项幂等全绿。契约 269 → **275** 端点、
> 服务码覆盖 **274/348**。
> 取舍：订单只落外部文件、不进玩家存档（与参考实现一致，跨分片共享同一文件，缺省单分片）；支付厂商渠道
> （支付宝/微信回调、real 模式验签）未实现，fake 模式直发；本仓 `GPGoodList.json` 是夹具，386 个商品位里只有
> 30 个能解析到可发货礼包，其余订单能创建但 confirm 按商品缺失拒绝。
> 教训：① 订单号必须在多进程/多次重启间唯一，冻结时间的验证环境下尤其要按已有订单去重；
> ② GP 礼包可能全是已拥有干员，状态无变化时只能靠订单状态与重放分区 sha 验证，别只断言角色入账；
> ③ 写订单文件与写 WAL 的先后顺序决定崩溃语义（本切片先 WAL 后落盘，重放无条件重放发货）；
> ④ `serde` 需要显式加进 dtnext-rules 的依赖清单（此前只有 serde_json）。

> **当前 `/user` 边界（2026-11-16）**：下述 SDK 宽松桩属于历史记录，已由严格对象体、本地凭据认证及外部能力明确拒绝替代；没有账号库、短信或实名后端时不得报告操作成功，见 [实现与验证](../../audit/user-2026-11-16.md)。SDK 仍不投递玩家分片、不写 WAL。11 条玩家业务在分片副本上完成规则和响应编码后，只把实际改变的分区写入 `op=265 {operation,partitions}` 再提交；拒绝和无变化不记此日志。旧 op 保留 legacy 规则，新 op 重放确定的结果分区，避免规则升级改变已接受日志。该域为低频资料／物品操作，接受隔离副本和分区载荷开销，不把此方式扩展到全部热路径。

> **第七十六切片（SDK 会话端点 13 个，user 23/23、captcha 1/1）**：`/user/login`、`/user/auth`、
> `/user/register`、`/user/sendSmsCode`、`/user/loginBySmsCode`、`/user/changePassword`、`/user/changePhone`、
> `/user/changePhoneCheck`、`/user/authenticateUserIdentity`、`/user/checkIdCard`、`/user/updateAgreement`、
> `/user/v1/guestLogin`、`/captcha/v1/register` 是客户端 SDK 登录链的会话端点，全部在 reactor（dtnext-net）里
> 无状态实现：不投递分片、不碰玩家存档、不写 WAL，契约里 `auth: false`（登录链早期还没有 secret header）。
> `/user/login` 与 `/account/login` 同语义——直接复用 `ServerState::login_body`（single 模式任意非空 token
> 落到固定 uid，dev 模式 token 即 uid），空/非法 token 回 results 表的 `{"result":3}`；`/user/auth` 用
> `ServerState::sdk_uid` 解析身份（single 固定账号、dev 按合法 token，否则退回固定账号），回
> `{uid,isMinor,isAuthenticate,isGuest,needAuthenticate,isLatestUserAgreement}`；其余端点按参考实现
> `app/core/auth/auth.ts` 的响应形状固定回包。
> 本仓没有账号库/密码库/短信通道（鉴权只有 single 固定账号与 dev token 两种模式），因此注册、改密、换绑都是
> **宽松空操作**：`/user/register` 校验口令格式（8-16 位、至少一个字母与一个数字、仅字母数字与 `!@#$%^&*`），
> 格式错误回 `{"result":5,"errMsg":"<color=red>密码格式错误</color>…"}`，格式正确回固定账号 + `isAuthenticate:false`
> `needAuthenticate:true`（不真正建号、不轮换 secret）；`/user/changePassword` 同样只校验新口令格式（result 1 +
> `PASSWORD_FORMAT_INVALID` / result 0 + 当前 secret）；`/user/changePhone` 要求纯数字 ≥6 位（否则 result 8 +
> `PHONE_FORMAT_INVALID`），成功回当前 secret、不落库。短信登录按「账号非空即成功」回固定账号，游客登录恒
> result 3（参考实现的未激活语义），实名/身份证/协议/验证码注册分别回固定成功体。
> 取舍与差异：① 参考实现有 account-port（多账号/口令哈希/secret 轮换/短信服务商），本仓 deliberately 不做账号体系，
> 这些端点只保证客户端登录链不被卡住、响应字段同形；② 参考实现 `/user/register` 对已存在账号回 result 5、
> `/user/changePassword` 需要会话 + 旧密码校验，本仓无账号状态可校验，全部降级为宽松路径；③ U8 渠道
> `/u8/user/v1/getToken`、OAuth2 grant 等不在本仓服务码清单内，不实现。
> 验证：真实存档 + 冻结 1760000000，13 端点 **48 项断言**全绿（含 13 端点成功体逐字段、弱口令/无数字口令 result 5 +
> errMsg、改密/换绑格式负例、空 token result 3、GET 与未知路径 404、account/login + syncData 回归、不带 secret
> 可调用、探针期间 log 目录不新增 WAL/快照）；kill -9 后同 WAL 重启 `pending_records=2`、stderr 空，syncData sha
> `d6212fff…` 前后一致，重放后 48 项复验全绿；release 延迟 p50 0.23–0.53ms / p95 0.31–2.06ms（13 端点 ×40）。
> 契约 275 → **288** 端点、服务码覆盖 274 → **287/348**（user 23/23、captcha 1/1）。
> 教训：① 这些路径的请求体形状多变（SDK 传 uid/token/networkVersion/设备字段），契约统一用 `lenient` 只取
> 自己需要的字段，畸形 JSON 也按缺省值继续（不能因为一个坏 body 卡住登录）；② 响应体里有中文 errMsg 时不能用
> Rust 的 byte string（`br#…"#` 只允许 ASCII），要写 `r#"…"#.as_bytes()`；③ SDK 端点的 result 语义与传输层 4xx 分离：
> 一律 HTTP 200 + result 码，401 只属于需要 secret 的端。

> **第七十七切片（训练场 2 端点，trainingGround 2/2，首个战斗内核族端点）**：`/trainingGround/battleStart` 与
> `/trainingGround/battleFinish` 是「活动战斗族」里第一个落地的端点对。关卡表不在 StageTable，而在
> `story_review_meta_table.TrainingCampData.StageData`（`ch_1..ch_7` 七关，无 unlockCondition、无理智消耗、
> 无掉落），首通奖励是 `TrainingCampData.Consts.RewardItem`（本仓数据 4003 合成玉 ×200，DIAMOND_SHD）。
> 规则层新建 `dtnext-rules/src/training_ground.rs`：`TrainingGroundTables::load(&Package)` 解析关卡与奖励；
> battleStart 只做「关卡是否收录」校验并写战斗凭证 `trainingGround.pendingBattle{stageId,battleId,ts}`，
> 未收录/缺 stageId 回被拒骨架（`result:1`、`battleId:""`），成功回规范骨架
> （`apFailReturn`/`isApProtect` 为 0、`inApProtectPeriod`/`notifyPowerScoreNotEnoughIfFailed` 为 false）
> 并带 `playerDataDelta`。战斗号是 UUID v4 形状（32 hex 分 8-4-4-4-12 加连字符），由 `(now, uid,
> 进程内递增序号)` 经 splitmix64 混洗生成——本仓没有 uuid crate，也不需要加密级随机，只需多场战斗不撞号。
> battleFinish 只认 `battleData.isCheat`（兼容旧版扁平 `isCheat`）：base64 解码后每字节 −7 还原 battleId，
> 与凭证比对（训练场结算请求与战报都没有 stageId，归属只能来自 battleStart 落库的凭证），命中后消费凭证，
> 首通写 `stages[stageId]={stageId,state:3,rts:now}` 并发奖，重复通关幂等（空 firstRewards、不重复发奖）；
> **不解密战报**——参考实现训练场属于 context-only 结算族（`battleData:false`），坏 data 不影响结算。
> 无凭证/凭证不匹配/缺奖励配置一律回空 `firstRewards` 的空增且不写状态（参考实现缺奖励配置时同样留凭证不结算）。
> WAL：`OP_TRAINING_GROUND_BATTLE_START=192`（payload `{stageId,battleId}`）、
> `OP_TRAINING_GROUND_BATTLE_FINISH=193`（payload `{stageId,first,items}`）；被拒的开战与空结算不记 WAL。
> 重放不查静态表：start 复原凭证、finish 按 payload 写 state 并发 items，保证快照丢失后重放结果确定。
> 验证：真实存档种子（把 trainingGround.stages 清空以便观察首通，冻结 1760000000）33 项断言全绿——ch_1..ch_4
> 首通各 +200 合成玉（status.diamondShard 1570→2170）、`state=3`/`rts=1760000000`、重复结算空增、
> 错 battleId/坏 base64/缺 isCheat 回空且保留凭证、GET 与未知路径 404、无 secret 401；kill -9 后同 WAL 重启
> `pending_records=16`、stderr 空，训练场 + 合成玉快照 sha 前后一致，重放后 8 项幂等全绿；release 延迟
> battleStart p50 0.92 / p95 2.00ms、battleFinish 0.77 / 0.96ms（×40）。契约 288 → **290** 端点、服务码覆盖
> 287 → **289/348**。
> 取舍：① 参考实现把 BattleInfo 落在账号库 `battle_infos` 表，本仓没有独立账号库，凭证写进玩家存档
> （客户端忽略未知附加键，WAL 可确定性重放），代价是 battleStart 的 delta 会把 `pendingBattle` 透给客户端；
> ② 凭证是「单槽」的：连续两次 battleStart 会覆盖旧凭证，旧战斗的 finish 按不匹配回空（参考实现允许多条
> BattleInfo 并存，本仓按单分片单玩家场景简化）；③ 战斗号不做持久去重（参考实现用 randomUUID），冻结时钟下
> 重启后可能与历史凭证号相同——但凭证已被消费，旧 finish 仍按「无凭证」回空，不影响结算。
> 教训：① 训练场表藏在 story_review_meta_table 里，按 StageTable 找关卡会得到空表；② 结算归属只能来自
> battleStart 的凭证，测试时必须先 start 再 finish（伪造 isCheat 只能验证负例）；③ 首通奖励用真实存档验证前
> 必须先清空 `trainingGround.stages`，否则七关全通、永远看不到 firstRewards。

> **第七十八切片（campaignV2 战斗 2 端点，campaignV2 5/5，标准战斗内核）**：`/campaignV2/battleStart` 与
> `/campaignV2/battleFinish` 是「通用标准战斗」的第一个落地实现（训练场是 context-only 族，不解密战报），
> 关卡静态配置来自内容包 `stage_table.Stages`（ApCost/ApFailReturn/ExpGain/GoldGain/PassFavor/CompleteFavor/
> PracticeTicketCost + `StageDropInfo.DisplayDetailRewards` 里 DropType∈{1,8} 的首通奖励，缺省回落到 ApCost）。
> 规则层新建 `dtnext-rules/src/battle.rs`（类型统一加 `Standard` 前缀，避免与 `tower::BattleFinishOutcome` 等
> 同名导出冲突）：battleStart 校验关卡收录、演习券与理智，`noCostCnt==1` / ApCost==0 / 演习都视为理智保护，
> 扣 AP（或练习券）后 startTimes+1，并把战斗凭证写进 `dungeon.pendingBattle`
> （`{stageId,battleId,isPractice,apCharged,apFailReturn,practiceCost,loginTime,squad,ts,settled:0}`）。
> 参考实现把 BattleInfo 放在账号库 `battle_infos`，本仓没有独立账号库，沿用 tower/crisis 的 pendingBattle 先例
> （客户端忽略未知附加键，WAL 可确定性重放）。battleFinish 用 AES-128-CBC 解密战报：
> key = md5("pM6Umv*^hVQuB6t&" + battleStart 时刻的 loginTime)，载荷 hex 末尾 32 hex 是 IV，解出
> battleId/completeState/`battleData.stats.checkKilledCnt`。无凭证或 battleId 不符回空壳（不发奖不写档）、
> settled==1 重复提交回 result 1、解密失败回 400。失败(completeState 1)：state 0→1、写
> `dexNav.enemy.stage[stageId]`（遭遇敌人键）、按 noCostCnt/ApFailReturn 返理智并封顶 apCharged；
> 演习只把 state 0→1（不发奖不返理智）；胜利(2/3/4)：exp/gold 倍率 3|4→1.2、2→1.0，首通
> （state!=3&&cs==3 或 state==3&&cs==4）发首通奖励，state 推进、completeTimes+1、出战干员 favorPoint
> （cs3 用 CompleteFavor、cs2 用 PassFavor），经验按 `gamedata_const.PlayerExpMap` 升级并回满 maxAp；
> 剿灭关（stage_id/zone_id 以 camp 开头，StageType 字段在此数据里为 null，不能依赖）把 kills 交给
> `campaign::accrue_kills`（instances[stageId].maxKills、周额度 1800 封顶、missions 0→1）并发 4003 合成玉。
> WAL：`OP_CAMPAIGN_V2_BATTLE_START=194`（payload 含凭证全字段）、`OP_CAMPAIGN_V2_BATTLE_FINISH=195`
> （payload 含结算结果 + `enemies`/`writeDex`，否则重放无法复原 dexNav）。重放不查静态表、不解密战报。
> 验证：真实存档种子（清空 main_00-01/main_01-01/camp_01 与 pendingBattle、ap 45、练习券 1，冻结 1760000000）
> 115 项断言全绿；kill -9 后同 WAL 重启 `pending_records=28`、stderr 空，status/dungeon/campaignsV2/dexNav/troop
> 五分区 sha `96a661fd…`（586,113 B）前后逐字节一致，重放后 9 项幂等全绿；release 延迟 battleStart
> p50 15.93 / p95 22.06ms、battleFinish 13.64 / 27.20ms（×40）。契约 290 → **292** 端点、服务码覆盖 289 → **291/348**。
> 取舍：① 概率掉落、unlockStages 解锁链、任务/勋章事件、悖论模拟（mem_ 密录）、apProtectZoneInfo 时段、
> 战斗记录（hasBattleReplay）均未实现，首通只发 `DisplayDetailRewards` 里的必掉项；② 经验只做
> PlayerExpMap 升级并回满理智，不推任务进度；③ 凭证单槽，连续两次 battleStart 覆盖旧凭证（旧 finish 回空）；
> ④ 参考实现对未知关卡回 result 0 最小骨架，本仓统一按被拒 result 1 + 空 battleId（文档化偏离）。
> 教训：① `dungeon` 是存档里最大的热分区（真实存档 1919 关），battleStart/Finish 整块读改写让延迟升到
> 13–16ms p50，是常规端点的 5–10 倍；② WAL payload 必须携带所有派生状态（dexNav 的 enemies 与 writeDex），
> 少一个字段重放就会丢数据；③ 解密 key 用的是 battleStart 落库的 loginTime 快照，不是进程当前 pushFlags.status，
> 重启后必须从凭证取。

> **第七十九切片（quest 战斗 4 端点，quest 13/13，标准战斗内核 + 回放存储）**：`/quest/battleStart` 与
> `/quest/battleFinish` 直接复用第七十八切片的 `dtnext-rules/src/battle.rs`（标准战斗内核），差异只在请求
> 字段与响应骨架：quest 的 battleStart 额外接受 assistFriend/isReplay/startTs/pry/battleType/isRetro，但本仓
> 只消费 stageId/usePracticeTicket/squad；battleFinish 只读 data，battleData/completeTime/isCheat 为兼容字段。
> 真正新增的是回放：参考实现把回放写进账号库 replays 表（`accountManager.saveBattleReplay(uid,stageId,replay)`），
> 本仓没有独立账号库，改为写玩家存档 `dungeon.battleReplays[stageId]`（客户端忽略未知分区，WAL 可重放）；
> battleId→stageId 的反查沿用 battleStart 凭证，但凭证在结算后仍以 `settled=1` 留在 `pendingBattle`，且新增
> `dungeon.lastBattle{stageId,battleId,ts}`（不随结算删除）覆盖"下一场已开战但客户端补存上一场回放"的次序；
> 未知 battleId 回 400「无法保存回放：未找到战斗 {battleId} 的关卡记录」，未知 stageId 的 getBattleReplay 回空串
> （对齐参考实现缺省 null/空）。WAL：`OP_QUEST_BATTLE_START=196` / `OP_QUEST_BATTLE_FINISH=197` 与
> campaignV2 的 194/195 共用同一段重放分支（payload 相同），`OP_QUEST_SAVE_REPLAY=198` 只记
> `{stageId,battleReplay}`。验证：真实存档种子（清空 main_02-01/main_02-02 与 pendingBattle/lastBattle/
> battleReplays、ap 45、练习券 1、exp 0，冻结 1760000000）62 项断言全绿；kill -9 后同 WAL 重启
> `pending_records=20`、stderr 空，status/dungeon/dexNav/troop 四分区 canonical sha `74a3046d…`（583,562 B）
> 前后逐字节一致，重放后 16 项幂等全绿；release 延迟 battleStart p50 15.10 / p95 20.74ms、battleFinish
> 12.88 / 16.53ms、getBattleReplay 8.15 / 10.19ms、saveBattleReplay 9.49 / 12.44ms（×40）。契约 292 → **296**
> 端点、服务码覆盖 291 → **295/348**。取舍：① `hasBattleReplay` 标记仍不写（参考实现也只有读与默认值，
> 没有任何路径写 1）；② 回放只保留每个关卡最近一次，不做账号库那套 uid+stageId 多槽位/清理；③ 解密用
> battleStart 快照的 loginTime，与 campaignV2 完全一致；④ unlockStages/概率掉落/任务事件等未实现项沿用第七十八切片。
> 教训：① 结算后凭证不能立刻删——参考实现靠账号库的 battleInfo 长期存在，本仓若在 finish 删 `pendingBattle`，
> 客户端随后的 saveBattleReplay 会直接 400，必须补一个"最近一次开战"记录；② 反查函数返回的应是 stageId 而不是
> battleId（首版写成 `value.get("battleId")` 再 map 成 string，结果把回放存到了 battleId 键下，getBattleReplay
> 恒空）；③ 探针用 AES 加密战报时，loginTime 必须从 `pendingBattle.loginTime` 读——server 的 syncData 会把
> `pushFlags.status` 抬到冻结当前时间，用真实存档里的旧值加密会一律 400；
> ④ 失败返理智要挑 noCostCnt==0 的关卡，真实存档里主线 1-1/1-2/1-3 都是首通免理智（noCostCnt=1），
> apCharged 为 0 时不会有返还。

> **第八十切片（活动小游戏战斗 4 端点 + 符文战斗 2 端点，activity 7/13、rune 2/2）**：这一族是第七十八切片标准战斗内核的
> 最小复用面，六端点分三类语义。① arcade：开战恒回参考实现的 `minimalBattleStartResponse`（result 0 + 随机 UUID
> 战斗号，其余 0/false），不落档、不记 WAL——参考实现在这里也不读 body、不建 BattleInfo；结算只把玩家增量
> （`playerDataDelta`）回给客户端，参考实现的 `emitArcadeCollectBadge` 是勋章事件，本仓无事件总线，等价空操作。
> ② football：开战按参考 `startFootballBattle` 语义做"关卡命中才走标准内核"——stageId 在 `stage_table.Stages` 里
> 命中就复用 `battle_start`（落 `dungeon.pendingBattle`、WAL op=199），否则回最小开战响应；结算按参考实现是
> **固定响应**（result 0 / apFailReturn 0 / expScale 0 / goldScale 0 / 空奖励数组 / suggestFriend false /
> enemyScore 0 / selfScore 99 / isNewRecord true / milestone 0），既不调 `battle_finish` 也不写档，因此不记 WAL
> ——这点容易写错：若按 campaignV2 的做法去结算，会把 football 关卡的 state/completeTimes 推进，与参考实现口径不符。
> ③ rune：开战是 `CommonStartBattleRequest` + `rune/isPractice` 透传，走同一个 `mini_battle_start`（命中才落凭证，
> WAL op=200）；结算走标准内核（AES 解密、AP/经验/金币/首通/信赖），WAL op=201，响应在标准骨架外补
> `score/from/to` 恒 0——真实存档没有符文分数字段，不虚构数值；缺 data 回 result 1 空壳（参考实现同）。
> 规则层新增 `battle::minimal_battle_start(battle_id)` 与 `battle::mini_battle_start(state, package, now, stage_id,
> use_practice_ticket, squad, battle_id) -> MiniBattleStart{outcome, wrote}`：`wrote` 决定是否记 WAL（最小响应不落档、
> 不能重放），是全切片唯一的新内核语义。
> 验证：真实存档种子（清空 main_00-01/main_01-01 与 pendingBattle、ap 45，冻结 1760000000，端口 8779）108 项断言
> 全绿；kill -9 后同 WAL 重启 `pending_records=18`、stderr 空，status/dungeon/dexNav/troop 四分区 sha `c1be1a3f…`
> （583,607 B）逐字节一致 + 18 项幂等；release 延迟 football battleStart 20.55/31.10ms（dungeon 大分区整块读改写，
> 与 campaignV2 同源），其余 0.44–1.13 / 0.69–2.54ms。契约 296 → **302** 端点、服务码覆盖 295 → **301/348**。
> 取舍：arcade 徽章/足球比分/里程碑/符文计分都按参考实现现状或空操作处理；football 关卡表命中但 ApCost/ExpGain/
> GoldGain 为 null（实测 act1football_01 全为 null，按 0 处理）时不会扣理智也不发奖，只推进关卡 state。
> 教训：① "复用战斗内核"不等于"全部走结算"——同一个 activity 家族里 arcade/football 结算都是无状态固定响应，
> 照抄 campaignV2 会写坏存档；② 最小开战响应必须显式标注不落档，否则 WAL 会记一条没有状态的 start 并在重放时
> 找不到凭证；③ football battleStart 即使 ApCost 0 也会创建 `state:0` 的关卡项（标准内核的 defaultStageState），
> 断言"没建关卡项"会误判；④ `mini_battle_start` 的 `wrote` 是 bool 字段，move 出 `outcome` 后仍可读（Copy 字段），
> 但别把整个结构体 move 掉。

> **第八十一切片（矢量突破 6 端点，activity 13/13）**：这一族把 activity 家族补满，`changeBuffList`/`setDefend` 是纯写入，`defendBattleStart`+`defendBattleFinish` 与 `battleStart`+`battleFinish` 是两套战斗（防守/进攻）但共用第七十八切片的标准战斗内核。注意 wire 路径必须挂在 `/activity/vecBreakV2/*` 下——`service-codes.json` 里这 6 条 code 的 path 就是它，而 `/vecBreakV2/getSeasonRecord`（第六十六切片）是独立路径的只读投影，两者不是同一族，契约里混用前缀会直接被 contract-gen 拒绝。静态表来自内容包 `activity_table`.`clz_Torappu_ActivityTable`.`Activity`.`TypeActVecBreakV2Data`：按 `BasicInfo.StartTime` 升序取当前赛季（最大者），`OffenseStageDict`/`HardStageDict`/`DefenseBasicDict` 是可打关卡，`StageRewardDict` 给每关首通/非首通里程碑与可选限时窗口（只有 sp01..sp06 有窗口，冻结时钟 1760000000 在所有窗口之外，所以首通只拿 Complete 分）。防守侧：`defendBattleStart` 复用 `battle::mini_battle_start`（`usePracticeTicket` 恒 false，stage 命中才落 `dungeon.pendingBattle`），成功后在赛季节点写 `pendingDefend{stageId,squad,ts}`；`defendBattleFinish` 只从标记取上下文（标记缺失就回 result 0 空响应，幂等），首通判定 = `defendStages` 里没有该 stage 条目（不能看 `recvNormal`，`setDefend` 预置条目会让它一直存在），加分按首通 `CompleteRewardCnt`/非首通 `NormalRewardCnt`（缺失按 0），限时窗口内再加一次 `RewardCnt` 并置 `recvTimeLimited=1`；首通时把该关卡追加进 `activatedBuff`（去重）、并把真实防守编队覆盖掉 `setDefend` 预置的槽位。进攻侧：`battleStart` 直接走标准内核（响应多 `msBefore/msAfter/finTs`），`battleFinish` 先跑标准结算（AES 解密、AP/经验/金币/首通/信赖），再用 `offense_context` 判里程碑：标记 `pendingOffense` 优先，否则只认**未结算**的 `dungeon.pendingBattle`（不用 `lastBattle`，否则重复提交会反复加分）；首通 = `dungeon.stages[stage].state < 2`，非首通取 Normal 分，`milestone.point += gain`、`bestShowTs=now`；结算被拒（result 1）时必须回退到当前点数而不是加分，否则客户端重试会翻倍。WAL：`OP_VEC_BREAK_CHANGE_BUFF=207`、`SET_DEFEND=206`、`DEFEND_START=202`、`OFFENSE_START=203`、`DEFEND_FINISH=204`、`OFFENSE_FINISH=205`；重放一律不查静态表——202/203 = `standard_battle_start_replay` + 标记重放，204 = `defend_finish_replay`，205 = 标准 finish 重放 + `offense_milestone_replay`。验证：真实存档种子（无 VEC_BREAK_V2、无 pendingBattle，ap 853，冻结 1760000000，端口 8781）**71 项断言全绿**——防守 sp01 首通 0→20、sp02 非首通不加分、进攻 act3break_01 三星首通 20→95、重复结算 result 1、同关二战非首通 95→120、错 battleId 不加分、坏战报 400；kill -9 后同 WAL 重启 `pending_records=2`、stderr 空，activity/dungeon/status/troop 四分区 sha `0f5d9fc3…`（517,098 B）逐字节一致 + 13 项幂等；release 延迟 changeBuffList 1.64/2.66ms、setDefend 1.01/2.23ms、defendBattleStart 14.09/35.27ms、defendBattleFinish 1.40/2.22ms、battleStart 13.46/17.95ms、battleFinish 11.98/27.99ms（p50/p95，战斗两侧仍被 dungeon 大分区整块读改写拖累）。契约 302→**308** 端点、覆盖 301→**307/348**。取舍：不做无限/限时外奖励、不做勋章事件、`stageInfo` 仍只投影 `dungeon.stages`；`setDefend` 预置编队只在首通结算时被覆盖，（非首通保留预置值）。教训：① 赛季 id 与关卡 id 分属两张字典，关卡的 activityId 不能反推赛季，必须用当前赛季 + 关卡表双校验；② 首通判定看「条目是否由结算创建」，不能看 `recvNormal`；③ 标记（pendingDefend/pendingOffense）与 `dungeon.pendingBattle` 是两套上下文，重放顺序决定是否双写；④ 里程碑在结算被拒/重复提交时必须回退到当前点数。

> **第八十二切片（悖论模拟 2 端点，charBuild 24/24）**：干员密录的 `mem_` 关卡不在 `stage_table.Stages`，而在
> `handbook_info_table.HandbookStageData`（vec<{Key,Value}>，Key=charId，316 条；带 `UnlockParam`/`RewardItem`）。
> 规则层 `battle.rs` 因此做了两处扩展：① `resolve_stage` 回退——StageTable 未收录时用 `paradox_meta` 造最小关卡
> （apCost/exp/gold/favor/practiceTicketCost 全 0），否则开战与结算都会因 `None` 静默空转；② `battle_finish` 胜利
> （completeState 2/3）时写 `troop.addon.<charId>.stage.<stageId> = {fts,rts,startTimes,completeTimes,state,startTime}`，
> 其中 `fts` 是首次通关时间（既有条目必须保留，实测 myrtle 存档里是 -1）、`startTimes` **在结算 +1 而不是开战 +1**、
> `startTime` 缺省 2；首通同步发 `RewardItem`（实测每关 4003 合成玉 ×200）。`battle_finish_replay` 增 `addon` 字段，
> 重放才能复原该进度条目（否则重放后会丢进度但 sha 仍可能一致，因为 compare 只比对现存键）。
> WAL：`OP_CHAR_BUILD_ADDON_START=208` 并入标准 start 重放臂（payload 同形），
> `OP_CHAR_BUILD_ADDON_FINISH=209` 并入标准 finish 重放臂并额外带 `addon:{charId,stageId,value}`。
> 验证：真实存档种子（无 mem_ 关卡、myrtle 已有进度、diamondShard 1570）45 项断言全绿，
> mem_rope_1 三星首通 diamondShard 1570→1770 且 addon 六字段逐值正确、myrtle 边界 fts=-1 保留且 startTimes 2→3、
> mem_yuki_1 失败不写 addon；kill -9 后同 WAL 重启 pending_records=17、stderr 空、三处 canonical sha 一致；
> 契约 308→310 端点 / 覆盖 309/348。
> 取舍：不做密录解锁门禁（参考实现同样不校验 `UnlockParam`，首通条件由客户端把关）；不改 token/皮肤，只记录进度；
> 教训：① mem_ 关卡必须走 handbook 回退；② startTimes 只在结算 +1；③ fts 是首次通关时间不可覆盖；④ 奖励在结算发、
> 重复结算必须挡在 `settled` 分支之前。

> **性能优化切片（战斗端点 delta 粒度）**：`dungeon` 分区 263KB，此前战斗类端点（campaignV2/quest/rune/football/
> vecBreak 进攻/悖论模拟）每个响应都整块下发它（264KB、p50 20–25ms）。现在规则层只按路径读写：
> `read_stage_entry`/`write_stage_entry` 只碰 `dungeon.stages.<id>` 一条，`pendingBattle`/`lastBattle`/`battleReplays`
> 各自单独 `set_value`，`settled` 也是子路径写；delta 投影因此只带变化的那几棵子树（736/632 B）。
> 状态层配套修正：`Val::from_json` 以前把 `Value::Object` 存成 `Val::Raw`，导致「整体写凭证后再写它的子字段」
> 报 `state path ... hits a non-object`；现在对象统一建槽树（`Obj::from_json_map`，编码字节不变）。
> 规则：**分区内嵌套路径写的前提是该对象以槽树存在**；写大分区优先走叶子/子对象路径，整分区替换只在
> 客户端确实需要全量时使用（`building/sync`、`syncData`）。详见 perf 文档「战斗端点 delta 粒度」章节。

> 第八十三切片（任务进度引擎，语义对齐 LocalArknights `MissionHelper` 与官方 `mission_table`）：任务不再只是「按存档 progress 领奖」，
> 而是有生命周期：state 1=未解锁 / 2=进行中 / 3=已领取；解锁由 `PreMissionIds`（全部 state=3）+ `UnlockCondition=StageCondition`
> （`dungeon.stages[UnlockParam[1]].state >= UnlockParam[0]`）共同决定。进度有两条来源：① 事件推进（`on_stage_cleared` /
> `add_progress`，战斗胜利后推 CompleteStageAnyType、StageWithEnemyKill、EnemyKillInAnyStage）；② 状态回算（refresh 时按模板从存档
> 重算 CompleteMainStage/CompleteStage/CompleteAnyStage/HasChar/HasRoom，其余模板保持原值）。`set_node` 统一写官方单条
> `progress[{target,value}]`，并把历史存档里「同一条 progress 复制 29 份」的脏数据归一。领取时：DAILY/WEEKLY 累加
> `PeriodicalPoint`，再按「当期奖励组（DailyMissionPeriodInfo 的星期窗 / WeeklyRewards 的时间窗）+ 点数够 + 未领」自动兑换里程碑；
> 非周期类型直接发任务 `Rewards`；领取后沿「同前缀后缀 +1」推进下一任务（只推进 state=1 的任务，避免重置已在进行中的任务）。
> 周期重置以本地 04:00 为日界、周一 04:00 为周界，比较序号记在 `dnExt.mission.dailyDay|weeklyWeek`（官方存档没有这两个字段），
> 重置时桶内 progress 归零、state 按解锁条件置 2/1、点数与档位/任务组标记清零。SUB 新手任务组首次同步按 `sub_g_1` 初始化，
> 带 unlock 条件的组在条件满足后逐组解锁；GUIDE 桶不参与日/周重置（GUIDE_V3 待办）。`/mission/exchangeMissionRewards` 响应补
> `items`（已领取时回显领取内容）。验证：真实存档 74 项断言全绿、纯 WAL 的 kill -9 重启五分区 sha 一致 + 12 项幂等全绿，
> syncData p50 7.0ms（任务刷新含在内）。已知取舍：GUIDE_V3、周期任务集切换、商店/基建/寻访/社交事件模板留待后续。

> 第八十四切片（任务自动兑换修正 + 勋章进度引擎，语义对齐内容包 `medal_table` / `mission_table` 与 prts）：语义审计发现两处
> 由参考实现简化继承来的偏差。① 自动兑换必须**按内容包当前奖励组**逐层消耗点数，不能遍历存档里已有的档位键——真实存档的键属于旧组
> （reward_daily_682..691），而当前时间命中 `DailyMissionPeriodInfo` period[9] 的工作日组 `reward_daily_g_66`（10 档、成本合计 22），
> 旧实现导致当前周期奖励永远不可领；新实现 `period_rewards_for_group` 按 GroupId 过滤 + SortIndex 升序，点数不足即 break（官方「逐层达成」，
> 不能跳过贵档）。周常在重叠时间窗里取 BeginTime 最大的一组；星期的判定按本地时区（+8h）而非 UTC。② 勋章进度改为从存档**回算**：
> 11 类模板族（等级/入职天数/干员数/获得干员/精英化/潜能/专精/信赖/任务完成数）每轮重算，无 Template 的集齐章按 `PreMedalIdList`
> 点亮 fts，其余模板保持存档原值不误判；进度**只增不减**并按目标位夹取（回算值低于存档时保留存档，避免客户端显示的历史进度倒扣）。
> 一轮刷新共享一份存档快照（干员列表/已完成任务集合/信赖百分比缓存），否则 1190 枚勋章 × 反复扫 552 条任务会把 syncData 从 7ms
> 拉到 94ms（优化后 10ms）。勋章不新增存档字段，只写官方 `medal.medals[id].val/fts`；日/周序号等扩展继续走 `dnExt`。
> 验证：真实存档 29 项断言全绿（含「旧键不写、当前组键被新建」与「已达成勋章进度不下降」），纯 WAL kill -9 重启快照 sha 一致 + 10 项幂等。
> 已知取舍：勋章只回算可从存档直接推导的模板；时间窗类模板（GotCharsBeforeTime 等）与战斗/活动/危机/肉鸽/沙盒模板留待事件总线。
> 第八十五切片（解锁链 / 回放标记 / 重建符文战报校验）：官方 `StageData.UnlockCondition` 是 `[{StageId, CompleteState}]` 列表，
> 语义是「该关 state 达到 CompleteState 才能开战」；本仓 `resolve_stage` 现在把它解析进 `StandardBattleStage.unlock_conditions`，
> `battle_start` 在扣理智/写凭证之前逐条校验（不满足回 result:1，无副作用）。主线普通关多数没有显式条件（顺序由 zone/客户端表达），
> 保持不拦截；活动关（如 `act3break_h01` 需 `act3break_12` COMPLETE）与章节首关（需上一章末关 + 剧情关）会被拦。
> 回放保存时补写官方字段 `dungeon.stages[id].hasBattleReplay=1`（之前只存 dnExt 回放体，客户端不会显示「查看回放」）。
> 重建符文结算把「战报缺失/解密失败默认通关」的参考简化去掉：缺 data 或解密失败一律 400 且不消费上下文，通关只看 completeState==3。
> 验证：17 项断言（解锁门按依赖关 state 动态判定）、纯 WAL kill -9 重启快照 sha 一致；battleStart p50 0.72ms。
> 已知取舍：unlockStages 回填（需要 3658 关的反向索引）与 crisisV2 battleLog 校验留待后续。
> 第八十六切片（经济 P0 三处）：`templateShop/getGoodList` 恢复为只读——返回归一配置与 `allPriceDict`，不再把商店币补到购全店总额
> （参考实现注明那是私服便利，会造成免费货币）。现金商店首充改发内容包 `doubleCount`：官方源石交易所首充/非首充为
> 6 元 1+2 / 30 元 6+6 / 98 元 20+20 / 198 元 40+40 / 328 元 66+66，即首充总量是 `doubleCount`、非首充是 `diamondNum+plusNum`；
> 记账键去 `_r<版本>` 后缀，换版本号不会重复触发首充。资质凭证区（`shop.LS`）按 PRTS 采购中心「每月 1 日 4:00 清空购买记录并重置库存」，
> 用 `dnExt.shop.lsResetMonth`（UTC+8、04:00 边界）做幂等月重置，在 syncData（含 WAL 重放）与 `buy_store_good(Low)` 入口执行；
> 其余凭证区无周期重置。验证 26 项断言 + 纯 WAL 重放逐值一致；getGoodList 0.96ms、buyLowGood 0.51ms。
> 取舍：商店币暂无获取途径，模板商店实际空架（先对齐语义，待活动货币来源）。
> 第八十七切片（寻访井参数）：`getFreeChar` 的井门槛与目标干员改读内容包卡池的 `LimitParam`——该字段是 `hg__internal__JObject`，
> 值是 Base64 包装的自定义二进制 JSON（u32 长度 + (tag,key,value)：0x08 bool / 0x12 int64 LE / 0x02 string / 0x03 map / 0x04 list）。
> 解出 27 个 LIMITED 池：LIMITED_14..47 为 `hasFreeChar=false/freeCount=0`（没有井），LIMITED_50 起 `freeCount=300` 且带 `limitedCharId`；
> 因此井只在「当期确有免费六星」的池触发，目标取 `limitedCharId` 而非 UP 列表第一个，门槛取 `freeCount` 而非硬编码 300。
> 验证 21 项断言（含 299→单抽→300 的边界）+ 纯 WAL kill -9 重放分区 sha 一致；getFreeChar 0.49ms、advancedGacha 0.56ms。
> 取舍：`LinkageParam`/`DynMeta` 已解析但联动 120 井与经典池选人规则未接，留待下一批。
> 第八十八切片（房间基础效率）：`room.buff.speed` 的基础系数改读内容包 `building_data.<Room>Data.BasicSpeedBuff`。
> 口径经真实存档对拍修正：制造/贸易按「在岗人数 × 0.01」，POWER/HIRE/TRAINING 是「有在岗时加一次 0.05」
> （训练室 2 人官方仍 0.65，若按人数乘会变 0.70）；MEETING 仍不投影（官方 buff.speed 为 0）。
> 验证 19 项断言 + 纯 WAL 重放 9 项；既有 11 个房间重算零变化，1/2 人制造站 0.01/0.02（旧实现固定 0.03）。
> **第八十九切片：建造数量上限与制造站容量投影**
> - `buildRoom` 增加 `building_data.Rooms[roomId].MaxCount` 校验（CONTROL 1 / POWER 3 / MANUFACTURE 5 / TRADING 5 /
>   DORMITORY 4 / PRIVATE 8 / 其余 1；电梯与走廊为 -1 不限）。计数按 roomId 扫 roomSlots（含建造中），
>   目标槽位原地重建同类型时排除自己，避免把「换建同类型」误判成第 N+1 间。
> - 制造站容量投影：`building.rooms.MANUFACTURE.<slot>.capacity = ManufactData.Phases[level-1].OutputCapacity`
>   （1/2/3 级 = 24/36/54）。写点在建造、完成升级、降级三处；升级中保持旧容量，完成时才按新等级刷新。
>   该字段是客户端显示仓库容量的官方字段，参考实现每个 tick 回写，这里只在等级变化时写一次以省 delta。
> - 加速单位数据化：`manufacture::manufact_reduce_time_unit` 读 `building_data.ManufactReduceTimeUnit`（180），
>   活路径与 WAL 重放同源，避免换包后静默偏差。
>
> **第九十切片：制造/加工配方解锁条件**
> - 内容包只有 `RequireRooms`（14 条制造配方全带、68 条加工配方全带）而无 `RequireStages`：RoomId 是 RoomType 位标志
>   （制造 4、加工 1024），RoomCount 全为 1，等级 1/2/3 分档；`Weight` 是客户端默认配方加权抽取用，服务端不消费。
> - 共用判定 `formula_unlock`：房间快照一次遍历 `building.roomSlots` 聚合 counts/max_levels，并把
>   `dnExt.building.maxLevelReached` 的曾达等级并入取较大者（该扩展字段只在服务端、永不进 syncData delta）。
> - 解锁校验放在「配方存在」之后、「accrue + settle」之前：被拒时既不结算已产出也不切换配方，
>   与参考实现「先判解锁再动房间」一致；加工站合成复用同一判定，拒绝时沿用既有 `results:null` + 空 delta 形态。
>
> **第九十一切片：会客室线索搜集速度与定时产出**
> - 会客室每份线索基础 20 小时：进度点 = 经过秒数 × 速度，阈值为 `CLUE_BASE_SECONDS(72000) × GatheringSpeed(100)`；
>   速度 = 100 × 效率，效率 = 等级基础 107/109/111% + 宿舍总氛围档（2000/3000/4000 → 5/10/15%）
>   + 每名在岗干员的稀有度/精英阶段/非涣散加成 + 会客室后勤技能百分数（同族取最高、按干员加算）。
> - 基建 tick 新增 `accrue_meeting`：满库时进度夹在阈值（第 11 份滞留、腾位后下一 tick 立即入库），产出每张 +20 信用；
>   产出 id 由 `(uid, now, 库存数)` 派生，WAL 重放逐字一致。
> - 每日线索边界：`dailyReward` 按 UTC+8 4:00 日界清空，日序号写 `dnExt.clue.day`；`getDailyClue` 先落边界再判已领/空会客室/满库，
>   修掉「dailyReward 一旦写入永不清」的旧问题（真实存档 `dailyReward=null` 即官方证据）。
> - 同时修正勋章稀有度读取：`character_table.Rarity` 是整数枚举（TIER_1=0…TIER_6=5），原按字符串解析恒失败。
> - 验证 49 项断言（三段含 3 次 kill -9 纯 WAL 重启）+ 延迟（syncData 16.66ms、building/sync 2.72ms、getDailyClue 0.96ms）。
>   取舍：FriendSlotInc 未接（缺好友图）；`hasClues` 仍是库存粗粒度推送位。
>
> > **第九十二切片：关卡解锁条件与解锁链。** `StageData.UnlockCondition[]` 的 `CompleteState` 是
> `PlayerBattleRank` 枚举（FAIL=1/PASS=2/COMPLETE=3），与 `dungeon.stages[].state` 同尺度，
> 因此前置下限就是枚举值本身（PRTS 1-2 的「2星通关 1-1」= PASS(2)）；参考实现的
> `requiredStateOf`（PASS→1/COMPLETE→2）是错的：它用官服满配存档「零违约」反推，但满配存档
> 前置 state 全是 3，任何 ≤3 的映射都零违约，验证没有区分度。`battle_finish` 胜利时按
> `UnlockIndex`（进程级缓存，首建约 18ms）从**本次结算关卡**出发扫描依赖它的关卡，把前置已满足
> 且未入档的关卡写入默认条目（`noCostCnt` 按 `#f#`/`hard_`/`tr_` 标记置 0），并回传 `unlockStages`；
> WAL 重放同一位置复算。与参考实现的差异：只从锚点出发（不把 203 个未开放活动玩法关卡一次性
> 灌进存档；官方在活动开放时播种，本仓无播种点）、条件判定用 OR 而非相加（参考实现双计会让
> passCondition 超过条件数而永不解锁）、`mainStageProgress` 不推进（内容包 `StageType` 全为 null）。
> 已知缺口：`unlockStagesObject`、`stageStartConds`（开局条件）、`apProtectZoneInfo` 时段。
> **第九十三切片（勋章模板扩展）**：`medal_progress.rs` 从「9 个计数型模板」扩到 13 个，新增 `PassStageSome`（205 枚，
> 关卡 `state` 达标计数）、`CampaignsComplete`（37 枚，`campaignsV2.instances[id].maxKills >= 400`）、
> `CharStoryUnlock`（396 枚，`troop.addon.<char>.story.<story>.fts > 0`）、`UnlockStoryGroup`（21 枚，
> `storyreview.groups[g].stories` 条数，目标沿用存档 `val[0][1]`）。引擎结构改为 `enum Derived { Progress, Flag }`——
> `Flag` 模板只点亮 `fts`、`val` 保持官方形态 `[]`；进度**只增不减、不夹到目标位**（官方保留超出目标的真实计数），
> 已达成（`fts>0`）的勋章整条跳过（官方达成后冻结）。`Ctx` 增加了四个惰性索引（关卡状态、剿灭击杀、干员密录、剧情组），
> 单次 syncData 的回算成本约 8ms。四个模板的语义全部用真实存档 1190 枚勋章对拍确定（112/143、37/37、310/310、17/17 一致），
> 已知偏差：11 枚活动 `PassStageSome` 勋章会在首次同步被按状态补发；`PassTower`/`Building*`/`RecruitCount`/`Activity*`/`Crisis*`
> 等模板缺数据源未实现。
> **第九十四切片（勋章 PassTower 模板）**：内容包 `climb_tower_table.towers[id]` 直接给出三枚勋章 id（`MedalId` /
> `HardModeMedalId` / `HiddenMedalId`），因此这 59 枚勋章按数据驱动实现，不依赖对参数的猜测：`UnlockParam = [塔 id, 类别, 困难]`，
> 普通通关章比较 `tower.outer.towers[id].best` 与 `Levels` 长度、应急章比较 `hardBest` 与 `HardLevels` 长度（`val` 目标恒 1）。
> 隐藏章的官方条件是「保全工作没有出现失误」，存档没有对应记录位——由塔结算路径把「整局零失败通关」写进
> `dnExt.tower.noMistake.<towerId>`（`createGame` 清零本局失败计数、`battleFinish` 失败 +1、通关最后一层且计数为 0 时置 1），
> 勋章引擎只读该标记；同时把 `settleGame` 的应急通关改成只写 `hardBest`、不抬高普通 `best`。运行时验证覆盖两条完整 6 层对局
> （干净 vs 先失败一层），确认隐藏章只在零失误局发放，kill -9 后同 WAL 复演一致。
> **第九十五切片（勋章模板二期 + 全量回算）**：新增 `GotCharsBeforeTime`（57 枚，干员 `gainTime` ≤ 参数截止时间）、
> `GotItemBeforeTime`（51 枚，物品获得时间取 `skin.skinTs` / `background.bgs[].unlock` / `avatar.avatar_icon[].ts`）、
> `CrisisStageScoreSome`（36 枚，常驻比 `crisis.season.<season>.permanent.point`、轮换比 `temporary.point`）三个模板族；
> 语义全部用真实存档逐枚对拍（57/57、21/21、24/24 一致）。引擎同时改为遍历内容包**全部** 1679 枚勋章（不再只看存档已写条目），
> 但只在「达成」时补建条目并按官方形状写 `{id,val:[],fts,rts:-1}`，半程进度不凭空创建；勋章表解析结果按内容包指针缓存，
> syncData 回算成本从 ~24ms 降到 ~14ms。已知缺口：`RecruitCount`/`Building*`/`ActivityCoinCost` 缺计数器或活动分区，
> 家具类 `GotItemBeforeTime` 无时间戳，轮换地点的当前分数本仓危机内核尚未维护。
> **第九十六切片：任务进度事件总线（经济/基建类日常任务）**——任务引擎原来只有「登录刷新」与「战斗胜利」两个推进来源，
> 日常任务里的购买商品、公开招募、制造产出、交付订单、加工站合成五类模板从不推进。本切片新增通用按模板分支推进的
> `add_progress_where` / `add_progress_branch`，并接线 5 个事件入口：
>
> - `BuyShopItem`：LS/HS/ES 购买计 1（分支 0）、信用商店计 1（分支 1）、信用商店按社交点累计（分支 3）；
> - `NormalGacha` / `BoostNormalGacha`：公开招募开始 +1（分支 0）；
> - `ManufactureItem`：任意产出按数量（分支 1）、指定物品/物品集合按数量（分支 0/2）；
> - `DeliveryOrder`：交付单数累加（分支 0/1）；
> - `WorkshopSynthesis`：指定产物按产出数量（分支 0）。
>
> 接线全部落在规则层（`recruit::normal_gacha`、`shop_buy::buy_store_good` 的普通与 PROGRESS 档位、
> `workshop_synth::workshop_synthesis`），基建两族在 shard 的 live/replay 两处调用；因为 live 与 WAL 重放共用同一规则函数，
> 进度增量天然可重放（kill -9 后同日志重启逐值一致）。验证用真实存档 + 冻结时钟跑通「购买→5816、招募→5817/5818、
> 交付→5822/5823、制造结算→5821」的链式解锁与封顶语义（27 项断言、WAL 重放 9 项）。
>
> 已知取舍：进度是事件累加而非状态回算，只对本切片之后发生的动作生效；`deliveryBatchOrder` 只能按「成功交付的房间数」
> 累计（响应按房间聚合）；`RecoverCharBaseAp` / `VisitBuilding` / `ReceiveSocialPoint` / `GainIntimacy` / `UpgradeChar`
> 等模板仍未接线。
> **第九十七切片：任务进度事件总线（干员养成 / 社交 / 信赖）**。第九十六切片把经商/招募/制造/交付/合成五族接到事件总线后，
> 日常任务里还有五族模板从不推进：干员升级（`UpgradeChar`）、精英化（`EvolveChar`）、技能升级（`UpgradeSkill`）、
> 领取社交点（`ReceiveSocialPoint`）、获得信赖（`GainIntimacy`）。本切片在规则层新增 5 个事件入口，
> 接线点都落在 live 与 WAL 重放共用的规则函数上（`char_growth::upgrade_char` / `evolve_char`、`char_ops::upgrade_skill`、
> `social_ops::receive_social_point`、`battle` 胜负结算与重放的出战干员信赖循环），因此进度增量随同一条 WAL 记录确定性复演。
> `UpgradeChar` 分支 1 需要「升级后的」精英阶段与等级，所以在写回等级后再按 `Param[2]/Param[3]` 复判；
> `GainIntimacy` 的进度是信赖点数（不是干员数），按 `favor_gain × 出战人数` 累加；`ReceiveSocialPoint` 分支 0 按点数、
> 分支 1 按次。验证用真实存档 + 冻结时钟：升级/精英化/技能/社交点/战斗信赖五条链路全部命中对应日常任务（A 段 30 项、
> B 段 13 项断言），kill -9 后同日志重放 `pending_records=13` 逐值一致。已知取舍：`UpgradeChar` 分支 2（按累计经验）、
> `BoostPotential`、`CharIntimacy`、`HasEquipment`、编队/名片/助战/改队名等模板仍未接事件；进度是事件累加、不追溯历史。
>> **第九十八切片：任务模板二期（CharIntimacy + 八个状态事件模板）**。第九十六/九十七切片把十族事件模板接到任务引擎后，任务表里
> 仍有「干员信赖人数」「升级潜能」「编队/改名/名片/助战/基建副手/送线索/访问基建/心情恢复」等模板从不推进：状态都满足但永远 0 进度。
> 本切片补两类来源：① **状态回算**（`CharIntimacy`）——`evaluate_value` 新增分支，按 `favor_table` 的 `FavorFrames` 把每名干员的
> `favorPoint` 换算成 0-200 的百分比，统计达到 `Param[2]` 的人数与 `Param[1]` 比较，因此首同步即可补出真实存档里的已完成状态；
> ② **状态事件**——mission.rs 新增 9 个入口（`on_boost_potential` / `on_squad_formation` / `on_change_squad_name` /
> `on_edit_business_card` / `on_set_assist_char_list` / `on_set_building_assist` / `on_send_clue` / `on_visit_building` /
> `on_recover_char_base_ap`），挂在规则层写点之后（`char_ops::boost_potential`、`quest::{squad_formation,change_squad_name}`、
> `business_card::edit_name_card`、`social_ops::set_assist_char_list`、`settings::set_building_assist`、`clue::send_clue`、
> `meeting_board::visit_building`、`building::tick` 的心情恢复量），WAL 重放走同一批规则函数因此天然确定。
>
> 口径细节：`sendClueAuto` 不计 `SendClue`（对齐参考实现的「自动发送不算」）；`editNameCard` 只在内容真的变化时计（参考实现每次成功都计，
> 我们避免刷同一份名片刷任务）；`visitBuilding` 在规则入口无条件计（参考实现不看是否计入访客信用，所以这天任务在信用上限后仍能完成）；
> `SetAssistCharList` 用分支 1。相关规则函数签名新增 `package: Option<&Package>`，shard 的 live 与 WAL 重放两处调用点同步传包。
>
> 验证（真实存档种子 + 冻结 1760000000 + 端口 8869，snapshot_interval_ms=0 纯 WAL）：A 段 36 项 + B 段 17 项全绿；
> 八次动作分别点亮 guide_3/10/11/12/15/22/30/42，daily_4829（访问基建）与 daily_4826（心情恢复）各 1/1；
> kill -9 后同日志重启 pending_records=19、stderr 0，全部进度与状态逐值一致。
>
> 已知缺口：`StageWithAssistChar`（25 条）需先把 `assistFriend` 接进 `battle_start` 的凭证；`DiyComfort`、`CompleteStage` 分支 2-4、
> `CostAp`、`StartInfoShare`、`TakeOverReplay`、`StageWithReplay`、`CompleteBreakReward`、`WorkshopExBonus`、`AccelerateOrder`、
> `GainTeamChar`、`HasEquipment`、`UpgradeSpecialization`、`Rlv2*` 仍未接；事件只对之后的动作生效，不追溯历史。
> **第九十九切片：战斗任务模板族**。任务事件总线补上战斗侧：新增 `BattleMissionCtx`（stageId/completeState/kills/
> isPractice/isReplay/assistFriend/autoReplayCancelled/campaign/completeTimes）与 `on_battle_finish`、`on_cost_ap`，
> 覆盖 `CompleteStage` 四个分支（指定关卡 / 状态阈值 / 演习 / 突袭 #f#）、`StageWithAssistChar`、`StageWithReplay`、
> `TakeOverReplay`、`CompleteCampaign`、`CostAp`、`StageWithEnemyKill` 两种数据形状（单场击杀取 max）。
> 战斗内核新增 `BattleStartOptions`（演习/助战/代理），凭证 `dnExt.battle.pendingBattle` 增 `assistFriend` 与 `isReplay`；
> net→shard→kernel 三层透传，WAL payload 同步落两字段（重放确定性）。演习分支同样派发任务事件（参考实现的
> `CompleteStage`/`CompleteStageAnyType` 不受 isPractice 门控）。
>
> 验证（真实存档种子 + 冻结 1760000000 + 端口 8873，snapshot_interval_ms=0 纯 WAL）：A 段 35 项 + B 段 21 项全绿，
> kill -9 后同日志重启 pending_records=26、stderr 0、11 条任务进度与 ap/practiceTicket/gold/exp/关卡条目逐值一致；
> syncData p50 17.50 / p95 22.45ms，battleStart 2.84 / 5.22、battleFinish 3.05 / 4.68ms。
>
> 已知缺口：`CompleteStage` 分支 2 只能按一次结算 +1（存档不可区分离散场次）；`#f#` 变体关与其它活动关依赖客户端入口；
> 其余未接模板（`DiyComfort`/`StartInfoShare`/`CompleteBreakReward`/`WorkshopExBonus`/`AccelerateOrder`/`GainTeamChar`/
> `HasEquipment`/`UpgradeSpecialization`/`Rlv2*`）仍待后续切片。
> **第一百切片（剩余任务模板族）**：mission_table 的 1500+ 条任务里，只剩 9 个模板从不推进：DiyComfort / HasEquipment /
> BattleWithEnemyKill / UpgradeSpecialization / UpgradePlayer / AccelerateOrder / StartInfoShare / WorkshopExBonus /
> CompleteBreakReward。分两类补齐：① 回算（登录/同步时按存档现状求值）：HasEquipment 统计「精二干员身上稀有度与装备等级
> 同时命中的装备件数」（内容包 `Rarity` 是 0 基枚举 TIER_1..6，任务参数是 1 基星级，故 +1），UpgradePlayer 取 `status.level`；
> ② 事件：changeDiySolution（分支 0 达阈值计数、分支 1 累加舒适度，参数以内容包为准 —— 参考实现把两分支写成同义是错的）、
> completeUpgradeSpecialization（分支 0 每次 +1、分支 1 结算等级 >= Param[1]）、accelerateOrder、startInfoShare、
> workshopSynthesis 的副产物（WorkshopExBonus）、getBreakReward 全档已领（CompleteBreakReward）、战斗结算的
> BattleWithEnemyKill（param[1] 关卡列表命中、param[2] 单场击杀上限，取 max 而不是累加）。
> 事件全部挂在 live/replay 共用的规则函数上；加工站实时与重放都直接走 plan/apply，绕过 rules 包装，导致切片九十六的
> WorkshopSynthesis 事件实际从未派发，本切片一并修正并补上副产物事件。已知取舍：GainTeamChar 需要势力全员收集数据、
> Rlv2* 依赖尚未实现的 rlv2，二者不做；HasEquipment 只验证链头（链激活后的目标语义属 mission 引擎既有行为）。
>
> ### 第一百零一切片：勋章事件计数器（第一百零一切片）
> 勋章侧最后三族模板需要「事件累计」，而官方 playerData 不保存累计量（只在勋章 val 里留最近一次进度），故服务端自建计数器：
> `dnExt.medal.counters.<key>` 存累计量、`dnExt.medal.baseline.<key>` 存**冻结基线**（首次见到该键时把存档里同族勋章的官方累计值写入，
> 之后一律用基线，避免回算写回的「基线+计数」在重启重放时被再次当成官方历史累加）。
>
> 键的形状：`RecruitCount`、`BuildingManufactureProductTimes`、`BuildingRecycleProductCount` 直接用模板名；
> `BuildingWorkshopSynthesisGroupByID` 追加 `|<UnlockParam[1]>`（配方族，如 F_EVOLVE）；`ActivityCoinCost` 追加 `|<UnlockParam[0]>`（活动 id）。
> 事件钩子全部挂在 live/replay 共用的规则函数上：settleManufacture（本轮产出方案数）、applyWorkshopSynthesis（首次把
> `ManufactFormula/WorkshopFormula` 的 `FormulaType` 读进结构，得到 F_EVOLVE/F_ASC 等族）、finishNormalGacha（公开招募领取 +1）、
> templateShop buyGood 与 buyGoodReplay（活动商店代币消耗，两条路径同口径）。家具主题数不走计数器，按「已拥有家具去重 ThemeId」回算
> （`furniture::FurnitureInfo` 新增 `theme_id`）。
>
> 已知取舍：`BuildingRecycleProductCount` 的计数器与回算已就绪，但本仓尚未实现回收站（RECYCLE）生产结算，真实进度无法推进；
> `ActivityCoinCost` 仅覆盖模板商店表里 13/45 个活动（其余活动的商店端点未实现）；家具主题按「拥有该主题任意一件」计数（与参考实现同口径，
> 官方「收集一套」更严格）；官方已达成勋章的 val 保持冻结值不改写。
>
### 12.1.1 现状对齐：任务模板 GainTeamChar（势力全员收集）

> 参考实现 `mission/templates/char.ts` 的 `GainTeamChar` + `kernel/util/team-power.ts`：势力归属由干员
> `mainPower` 的 nationId/groupId/teamId 命中 `handbook_team_table` 的 powerId 得出，一个干员可同属多个势力
> （国家 / 组织 / 小队）；**获得干员这件事**对「包含该干员、且成员全部已拥有」的势力各计 1，目标取 `Param[1]`。
> 内容包实测：47 个势力（45 个有成员）、1403 名干员中 441 名有归属、罗德岛 101 人、哥伦比亚 59 人、巴别塔 13 人。
>
> **一处与官方存档的偏差必须在写节点时特殊处理**：官方 `guide_43` = `value:1 / target:1`、`guide_48` = `value:3 / target:1`，
> 即该模板的 `progress.target` 恒为 1、真实门槛在 `Param[1]`；而通用的 `set_node` 会把 value 夹到 target，
> 直接复用会让 value 永远停在 1。因此新增 `set_team_char_node`（写回 target 原形状、value 夹到 `Param[1]`），
> 回算 `evaluate_value` 与事件 `on_gain_team_char` 都走这条路径。
>
> 事件挂在 `char_grant::grant_char`（全仓唯一发干员出口：邮件/抽卡/招募/仓库兑换都经过它），因此 WAL 重放时
> 「干员已存在 → is_new=false → 不再派发」天然幂等，不需要额外去重键。验证用真实存档裁剪 7 个已完成势力各一名成员
> 造出 completed=0 的初始态，25 项断言（17 live + 7 WAL 重启 + 3 oracle 回算）全绿；oracle 用未裁剪存档回算得
> `guide_43` 1/1、`guide_48` 3/1，与官服存档逐值一致。已知缺口：不追溯历史获得动作（回算只数当前已全员收集的势力）；
> 沙盒/联动等特例势力未单独处理。

### 12.1.2 现状对齐：信用商店每日轮换（信用交易所）

> 参考实现 `shop/logic/social.ts` 与 PRTS「采购中心 / 信用交易所」：信用商店不是静态商品表，而是**按天生成**的
> 10 件商品（1 件干员合同 + 9 件随机物资；合同换满 6 个信物后为 10 件物资），每日 04:00 重置购买记录并换一批。
> 商品数据不在内容包：`shop_client_table` 只有干员解锁组（`CreditUnlockGroup` 两组）与展示/礼包元数据；
> 常规物资池来自外置的 `data/shop/credit-shop-rows.json` 7 行「并列随机抽取项」。
>
> 生成规则（本仓实现，`crates/dtnext-rules/src/credit_shop.rs`）：以当天日期前缀 `SOCIAL<YYYYMMDD>` 为种子做字符串哈希 +
> 线性同余伪随机（同日稳定、跨日自然轮换）：逐次随机取一行、再取该行一个物资，共 10/9 件；Fisher-Yates 选 3..7 件打折，
> 折扣以 -50%/-75% 为主，仅允许特价的物资（龙门币×1800/3600、基础/初级作战记录）约 3%/6% 概率出 -95%/-99%，同日多个特价只留 1 个；
> 结果按折扣降序、goodId 为 `<prefix>_T2_goods_<i>_<i>`、每件当日限购 1 次。
>
> 干员合同：按 `CreditUnlockGroup` 组顺序取第一个未满 6 信物的干员，`goodId = <prefix>_T1_<charId>`、占第 1 栏位、
> `availCount = 6 - 已购信物`；价格按**累计信用消费**档位（PRTS 价格表：0/200/500/1000/…/10000 → 100/120/140/160/…/300）。
> 这一处与参考实现不同：参考实现用「已购信物数推导档位」（`_creditContractPrice(unlockNum)`），但官方价格依据是累计信用消费，
> 本仓以存档 `shop.SOCIAL.costSocialPoint` 为准，缺失时才退回档位推导。
>
> 每日重置：`dnExt.shop.socialDay` 记日序号（服务端专用、不下发），跨日清空 `shop.SOCIAL.info` 并把 `curShopId` 指向当天；
> 挂在 `syncData` 与 `buySocialGood` 入口（读端点不写档），WAL 重放按记录时间戳重算一致。干员合同的总量限购改由
> `charPurchase` 计数控制（`info` 只作当日展示），否则「剩余量」与「当日计数」叠加会把合法购买误判为超限。
>
> 验证 64 项断言：A 42（重置/10 件结构/同日两次列表逐字节一致/折扣价格自洽/合同购买与价格升档/普通商品当日限购/负例/
> 买满 6 后换下一位干员）、B 9（kill -9 同 WAL 重启 `pending_records=11`，余额/信物/累计消费/当日记录逐值保持、同日商品逐 id 相同）、
> C 13（次日重启：curShopId 换新、info 清空、信物与累计消费保留、10 件全部换新且零重复、跨日再买成功）。
> 取舍：信用交易所的界面态（满潜后合同取消、累计消费徽章）不单独投影；`getGoodPurchaseState` 仍按存档购买记录回答；
> 候选池文件缺失时退回静态 `SocialGoodList.json` 基座。
> **第一百零四切片（限定商店当期卡池生成，economy D2）**
>
> `/shop/getLMTGSGoodList` 原先下发 2021 年静态夹具（`LIMITED_23_0_1_*` + `LMTGS_COIN_2301`），内容包的限定商店排期（27 条池→`LMTGSId`）未使用，
> 导致当期限定池的寻访数据契约买不到东西。现在商品由当期 LIMITED 池在运行时生成：当期池 = 开放窗口覆盖 now 的一期，空档期回退最近已开放一期；
> 本池 UP 六星 300 契约、UP 五星 75 契约、历史限定六星最多 4 个各 300 契约；`goodId = <poolId>_<序号>`、不限购；静态表只保留当期池前缀并与自动商品按 goodId 去重。
> 列表与购买共用同一份清单（`crates/dtnext-rules/src/limited_shop.rs`），购买按商品 `price.id` 扣对应池契约、`CHAR` 走 `grant_rewards` 入队；
> 代币余额属 `consumable` 型（`LMTGS_COIN`），契约实例在存档里是 `consumable.<coin>.<inst>.count`。
>
> 已验证：真实存档 + 冻结 1762500000（`LIMITED_67` 窗口内）38 项断言全绿（25 + WAL 重放 4 + 空档回退 `LIMITED_64` 9），`pending_records=8`、stderr 0；
> 延迟 getLMTGSGoodList 0.83/1.88ms、buyLMTGSGood 0.87/3.05ms。已知取舍：空档期回退「最近已开放」一期是数据版本落后兜底，官方空窗期展示规则无法从离线包判定。

### 12.2 容量推算

    活跃玩家/节点 ≈ 分片数 × 每分片活跃
    每分片活跃 ≈ min(
      CPU: 1s / 每玩家每秒 CPU，
      内存: 分片预算 / 每玩家常驻，
      日志: 磁盘写带宽 / 每玩家每秒日志字节
    )

按 1 req/s/玩家、平均 CPU 50µs：单分片 CPU 维度可到 2 万玩家；实际由内存（1GB/600KB ≈ 1,700）与重请求突发决定，取 500-1,000 保守值。

building/sync 是例外：客户端为渲染房间倒计时会按 `event.building` 每秒级轮询，而每次 tick 都要跑完整被动结算
（312 干员 AP + 48 信赖）并重新编码 190KB building。第四十五切片消除 tick 深拷贝（2.9-5.6ms → 约 1.5ms）；
第四十八切片把信赖的三张 String HashSet 换成逐人查键、delta 改成单遍装配后约 1.2-1.6ms；第五十五切片再把
AP/信赖换成状态层批量遍历、浮点叶子类型化，实测约 **1.0-1.4ms/玩家/秒** ⇒
**单分片线程约 700-800 玩家 @1Hz 轮询**（4 分片 ≈ 2,800-3,200；实时 1000 req/s 混合 500 玩家实测 buildingSync
p50 1.35ms / p99 15.02ms，失败 0）。后续：事件驱动失效 + 按分区缓存编码（每秒 197KB 全量 building 编码仍是固有大头）。

### 12.3 基准设计

- **合成玩家**：N 个玩家按真实权重发请求（70% 轻 / 15% syncStatus / 3% building / 2% syncData），测分片吞吐/尾延迟；
- **抓包回放**：真实会话按 uid 分片回放，测字节级正确性 + 吞吐；
- **日志重放**：给定日志，测量重放时间与状态 hash；
- **故障注入**：kill -9、慢盘、fsync 抖动、单分片卡死、连接洪泛、时钟跳变；
- **资源**：Range/并发/大文件吞吐。

### 12.4 门禁

| 里程碑 | 门禁 |
| --- | --- |
| M0 | server_time 与客户端契约逐字节一致；单分片 20k rps 轻请求；启动 ≤300ms |
| M1 | 500 活跃合成负载；syncData 缓存命中 p99 ≤20ms；kill -9 后恢复 ≤1s 且状态 hash 一致 |
| M2 | 抓包回放：契约层响应差异 = 0（归一化）；规则差分抽样通过 |
| M3 | 全端点矩阵覆盖；实时会话服联调；资源吞吐 ≥1GB/s |

---

## 13. 实施路线（从零）

| 里程碑 | 内容 | 出口 |
| --- | --- | --- |
| M0（2-3 周） | 契约生成器 + data-package 工具 + 分片运行时 + reactor + server_time + bench | §12.4 的 M0 门禁 |
| M1（3-5 周） | login/syncData/syncStatus + 类型化状态 + dirty/delta + 日志/快照 + 导入导出 + replay | M1 门禁 |
| M2（2-4 月） | 规则：account/user/mission/shop/gacha/building + 活动骨架；差分验收 | 抓包回放差异收敛 |
| M3（3-6 月） | 战斗/验证、活动族、肉鸽、实时会话服、资源面、运维 | 全端点 + 资源 + 联调 |
| M4（可选） | 多节点、分片迁移、影子对比 | 规模扩展 |

实施原则：

- 每个里程碑先建**可复跑的基准**，再写功能；
- 未实现端点显式返回"未实现"，绝不以空成功掩盖；
- 契约生成器与 data-package 是长期资产，先做对再求全。

### 13.1 参考项目的正确用法

| 用途 | 用法 |
| --- | --- |
| 行为规格 | 旧实现/参考实现的响应语义、边界、错误码，作为**对拍 oracle**（真实存档/抓包 + 人工核验），不移植其代码与结构 |
| 协议字典 | 抓包 + 客户端反编译 + 已有文档，用于生成契约 |
| 数据规格 | 官方 bundle/FBO/FBS，直接使用 |
| 验收语料 | 抓包回放、客户端真机录像、旧实现行为记录（人工黑盒核验） |

---

## 14. 风险与开放问题

| # | 风险 | 缓解 |
| --- | --- | --- |
| 1 | 契约生成器覆盖不了所有客户端类（泛型/多态/字段名规则） | 先覆盖抓包 top-N 端点；生成器与手写类型可混合；每个端点有"契约来源"标记 |
| 2 | 官方 FBO 表结构/编码有例外（AES、BSON、私有容器） | data-package 工具按表类型分派；失败 fail-fast；保留原始字节兜底 |
| 3 | 规则复杂度（24 万行遗产） | 规则按"玩家操作闭环"验收；只写与客户端行为相关的部分；真实存档/抓包对拍驱动 |
| 4 | 分片间社交操作的延迟/一致性 | 副本索引 + 消息 + 幂等回执；v1 只实现最低限度社交 |
| 5 | 日志量/磁盘占用 | group commit + 日志压缩 + 快照保留策略；只对变更命令写日志 |
| 6 | 存档兼容 | 导入/导出工具单向；不承诺双向一致 |
| 7 | 客户端版本漂移 | 契约/数据包/二进制三版本绑定；不混用 |
| 8 | Rust 开发效率 | 生成代码承担机械部分；workspace 拆分；基准先于功能 |

### 14.1 需要确认的开放问题

1. **目标规模**：默认单机 500-1,000 活跃（分片数=核数），可横向；若只做本地单人，可固定 shards=1 并省去限流/迁移。
2. **存档兼容优先级**：是"必须能导入旧存档"还是"新服从零开始"？默认前者（工具），后者可省掉导入器。
3. **战斗校验档位**：默认"统计校验"，全量重放作为可选/异步。

---

## 附：与第一版的关键差异（速查）

| 维度 | 第一版（已归档） | 第二版（本版） |
| --- | --- | --- |
| 出发点 | 把现有实现换成 Rust | 从客户端契约与成本结构出发重新设计 |
| 并发模型 | 单进程共享状态 + per-player 锁/actor | share-nothing 分片，每分片独占状态，热路径无锁 |
| 协议 | 手写/移植 988 个端点 | 从客户端契约生成类型/校验/编码，手写只剩规则 |
| 数据 | 消费旧 excel JSON 管线 | 官方 FBO 直接 mmap 零拷贝 + 构建期索引 |
| 状态表示 | 结构体 + 通用补丁库 + 分区片段缓存 | 类型化状态 + PathId dirty 位 + 生成编码器 |
| 持久化 | SQLite/嵌入式 KV 的文档快照 | 追加日志即事实 + redb 按分区状态库 + 确定性重放 |
| 验收 | 复用旧 HTTP 套件/bench | 契约回放 + 规则差分 + 日志重放 + 合成负载 |
| 实施 | 按流量迁移旧模块 | 从 M0 起按"契约→数据→状态→规则"新建 |
