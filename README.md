# DoctorateNext

高性能明日方舟（Arknights）私服服务端。**设计 + M1 实现中**（从零设计，Rust）。

## 文档

- 设计（第二版，从零设计）：docs/design.md
- GUI 约束（管理面 / Web 控制台 / 桌面启动器）：docs/gui-design.md
- 数据与结构清单：docs/data/00-index.md
- 调研与行为规格：docs/research/（01-08）
- M0 性能基线：docs/perf/2026-11-03-m0-baseline.md
- 第一版设计（迁移视角，已归档）：docs/archive/design-v1.md

## 设计一句话

share-nothing 分片（每核独占玩家状态、热路径无锁）+ 客户端契约生成协议/校验/编码 + 官方 FlatBuffers 表 mmap 零拷贝 + 分区片段缓存让大响应接近 memcpy + 追加日志即事实（确定性重放）+ 独立资源面/实时会话服。

## 代码结构（M1 + M2 进行中）

    Cargo.toml                  # workspace
    .cargo/config.toml          # 本机链接器（mingw64 gcc）
    config/dtnext.toml          # 运行配置样例
    crates/
      dtnext-core/              # 配置、时钟、错误、server_time 响应构造
      dtnext-net/               # HTTP/1.1 reactor + 鉴权 + 路由（契约表驱动）
      dtnext-shard/             # 分片运行时（每分片线程、请求/回执、WAL/redb 状态快照、building tick/制造结算）
      dtnext-state/             # 分区原始字节 + 惰性类型化槽（slots）+ 脏路径 delta + 全量缓存（含持久化脏位）
      dtnext-store/             # redb 状态库（按顶层分区分行 + 快照边界 + 旧格式迁移）
      dtnext-data/              # mmap 内容包 + 索引 + FlatBuffers 记录解码（schema 驱动）
      dtnext-rules/             # 业务规则（纯函数：表 + 状态 → 变更/错误；useItem、制造配方累计/结算）
      dtnext-contract/          # 端点契约表（contract-gen 生成）
      dtnext-bin/               # 可执行 dtnext（启动/优雅关机）
      dtnext-bench/             # 压测器（GET/POST、body-file、请求数上限）
    tools/
      data-package/             # 官方 .dat → 内容包 + 主键索引 + schema.json
      contract-gen/             # contracts/endpoints.json → Rust 契约表
      type-map-gen/             # 客户端反编译树 → contracts/type-map.json（路径 → 请求/响应类）
      apk-build/                # 官服 APK 就地改包：包名/CA/NSC 注入 + v2/v3 签名 → build.json
    scripts/
      env.ps1 build.ps1 bench.ps1 bench-multi.ps1 contract.ps1 type-map.ps1 fix-integrity.ps1
    docs/                       # 设计与数据清单

## 构建与运行（Windows / 本机）

Rust 工具链安装在项目本地（不写用户目录）：

    tmp/rust/cargo        # CARGO_HOME
    tmp/rust/rustup       # RUSTUP_HOME
    tmp/temp              # TMP/TEMP（本机用户 Temp 不可写）

所有命令都用脚本包装（自动设置环境）：

    pwsh scripts/build.ps1          # cargo build --workspace
    pwsh scripts/build.ps1 -Release # release 构建
    pwsh scripts/bench.ps1          # 对已启动实例压测（默认 18443）
    pwsh scripts/bench-multi.ps1 -Mix config/bench-m2-mixed.json
                                    # M1/M2：500 玩家混合负载，冻结时钟 = 缓存命中门槛
    pwsh scripts/bench-multi.ps1 -Mix config/bench-m2-realtime.json -RealTime -Rate 1000
                                    # 实时时钟：被动结算每秒推进、缓存每秒失效（延迟只作 INFO）

本机没有 pwsh 且 PowerShell 执行策略锁脚本时，等价写法：

    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build.ps1

手工启动：

    . scripts/env.ps1
    cargo run -p dtnext-bin -- --listen 127.0.0.1:18443 --frozen-time 1700000000

## 故障排查：双击 dtnext.exe 弹“打开文件 - 安全警告”

现象：双击 `target\release\dtnext.exe`（或 debug 版）时 Windows 弹“打开文件 - 安全警告”，
发布者显示“未知发布者”，询问“是否运行”。文件没有 MOTW / `Zone.Identifier`，未签名，也不在网络盘上。

根因：**工作区被标成了低完整性级别（Low Mandatory Level，带 NW 标志）**。沙盒化的运行环境
会把工作目录打成 Low IL，此后在该目录里新建的每个文件（包括 cargo 产物）都继承 Low；
Explorer 用 ShellExecute 启动低完整性 exe 时就会弹这个“无法验证发布者”警告，与代码签名无关。

修复（把整棵树重置回 Medium；本仓库约 3.6 万文件、20 秒左右）：

    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/fix-integrity.ps1

脚本对根目录执行 `icacls <root> /setintegritylevel (OI)(CI)Medium /T`，打印修改前后的标签；
之后重新构建的产物会继承 Medium，不再复发。若某个沙盒化工具又把工作区标回 Low，再跑一遍即可。

验证：

    icacls target\release\dtnext.exe | findstr Mandatory   # 期望 Medium Mandatory Level

注意：只修仓库自身；`D:\develop` 父目录保留自己的标签（同级其它项目若也弹警告，对该目录再跑一次脚本），
且不要因此修改或删除 DSH 沙箱留下的 `S-1-4-*` 授权 / `Everyone` deny ACE。

## 数据包工具（data-package，M0）

    cargo build -p data-package --release

    # 列出某个 .dat 里的 TextAsset
    data-package list --input <*.dat>

    # 扫描官方 bundle，只报告命中官方表名的 TextAsset（含 6 位 hex 后缀归一化）
    data-package scan --input <downloads/dir> --hot-update <hot_update_list.json>

    # 生成内容包：按 hot_update cid 选每个表的最新 FBO，输出 pkg/<content_hash>/
    data-package build --input <downloads/dir> --hot-update <hot_update_list.json> --output <data/>

    # 生成主键索引 sidecar（schema 驱动，写 index/ 并更新 manifest）
    data-package index  --package data/pkg/<content_hash> --schemas <fbs-schemas-dir>

    # 校验内容包：manifest 完整、每个 FBO/JSON 可读、sha256 一致、索引结构有效
    data-package verify --package data/pkg/<content_hash>

当前结果（2026-11-03）：

- 352 个官方 .dat 全部可解（UnityFS v8 → SerializedFile v22 → TextAsset），0 失败；44,941 个 TextAsset。
- 生成内容包 **63/63 张表**：56 张 FBO（63.6MB）+ 7 张 AES-128-CBC JSON（1.09MB），
  manifest 记录 source dat / cid / decode / sha256 / payload；verify 63 ok / 0 bad，missing 0。
- AES 表解密采用 CRYPTIC_A 口径：Key = mask[0..16]，IV = script[128..144] XOR mask[16..32]，
  PKCS7；构建期解密后校验 JSON，再把明文 JSON 落盘（密钥不进运行期）。
- 口径修正：实测 **7 张** AES 表（原清点写 6 张）：handbook_table / player_avatar_table / range_table /
  roguelike_table / sandbox_table / tech_buff_table / uniequip_data。sandbox_table 在最新热更里走了 AES 分支，
  与旧管线按 FBS 解码的历史快照不同，后续按实测为准。
- 索引 sidecar：schema 驱动的容器抽取（vec:dict__ / vec:kvp__ / vec:clz_ 字符串键），
  54 张 FBO 表、258 个容器、**102,671 条主键**，索引合计约 2.7MB；verify 258 ok / 0 bad。
  剩余 2 张 FBO 表（favor_table / story_review_meta_table）没有字符串主键容器，暂不建索引。
- **dtnext-data**：mmap 内容包 + 索引二分查找。探针验证：
  character_table.Characters[char_002_amiya] → offset 1,991,204；item_table.Items[30011]；stage_table.Stages[main_01-07]；
  打开 63 张表 + 258 个索引约 65ms（含进程启动）。

## APK 改包工具（apk-build）

把官服 APK 就地改成「本地测试客户端」：换包名、注入自定义 CA 与 `network-security-config`、可选追加模块 dex/资产，再重新签 v2+v3——**不重编译游戏、不依赖 Android SDK**（无 aapt/d8/apksigner；dex/module 由调用方预先构建传入）。完整规格、改包规则与风险见 [docs/apk-workflow.md](docs/apk-workflow.md)。

    cargo build -p apk-build --release

    # 生成签名身份 + 注入 CA（只需要一次；换身份 = 换签名 = 要卸载重装）
    apk-build keygen --out-dir tmp/apk-build/identity

    # 改包：钉输入 SHA-256，输出 <out>.apk 与 <out>.apk.build.json
    apk-build build --input official.apk --output dist/local.apk `
      --expect-sha256 241ef60e...2498a6 --expect-version-code 210 --expect-version-name 2.7.91 `
      --module-apk tmp/module.apk --dex tmp/classes7.dex `
      --provider com.example.bootstrap.BootstrapProvider `
      --activity com.example.bootstrap.ExportActivity `
      --host 127.0.0.1 --host as.hypergryph.com

    # 离线复核：签名/对齐/manifest/build.json 哈希与签名身份
    apk-build verify --apk dist/local.apk --report dist/local.apk.build.json
    apk-build inspect --apk dist/local.apk

内部模块（`tools/apk-build/src/`）：`axml`（二进制 manifest 解析/改包名/label/组件/属性编辑）、`arsc`（resources.arsc 文件资源增改、包名重写）、`nsc`（手写 network-security-config AXML）、`zip`（流式重打包 + 4 字节对齐 + 逐成员 sha256）、`sign`（纯 Rust 自签 RSA-2048 + v2/v3 签名、可验可反验）、`build`（编排 + 报告）、`report`（`build.json`）。

当前结果（2026-11-06，fixture = KernelSU v3.4.0 11.3 MiB）：

- 端到端产出 550 成员：546 源成员中 544 个逐字节保留，替换 `AndroidManifest.xml` / `resources.arsc`，新增 `res/xml/arklocal_network.xml`、CA、`classes2.dex`、stored payload；`META-INF` 旧签名全部移除、存储成员 data 偏移全部 4 字节对齐。
- **Java apksig**（uber-apk-signer）独立验证：`signature verified [v2, v3]`，证书 SHA-256 与 `build.json` 一致；`keytool -printcert` 可解析自签证书；`apktool d` 能解出新包名、`@xml/arklocal_network`、注入的 provider/activity、Chinese label。
- 逐阶段 oracle：`axml`/`nsc`/`arsc` 与 LocalArk 参考 Python 实现**逐字节一致**（2 个真实 fixture、UTF-8/UTF-16 池、已有 NSC 覆盖分支、值引用 label 等）；`zip` 用独立 Python 解析器复核顺序/payload/method/偏移；`sign` 反向验证 apksig 产物（v2+v3 样本、官方 v2-only 样本）。
- 诚实性边界：`build.json.device_install_verified=false`（本机无 adb/模拟器）；官方 1.5 GiB 包与真机安装未验证；`network_config` 应用层 MD5-RSA 验签不因换 CA 而解决（见 docs §8）。

## 账号流（M0：login + syncData）

    # 启动（可导入旧存档作为初始玩家状态；缺省用内置最小状态）
    target/debug/dtnext.exe --listen 127.0.0.1:19100 --frozen-time 1700000000 \
        --seed-save D:/develop/DoctorateTs/data/user/databases/1.json

    # 登录（single 模式：任意非空 token -> 固定 uid/secret）
    curl -X POST -H 'Content-Type: application/json' --data '{"token":"dev-token"}' \
        http://127.0.0.1:19100/account/login
    # => {"result":0,"uid":"1","secret":"1","serviceLicenseVersion":0,"majorVersion":"446"}

    # 全量同步（需 uid/secret 头；seqnum 暂不校验）
    curl -X POST -H 'Content-Type: application/json' -H 'uid: 1' -H 'secret: 1' \
        --data '{"platform":2}' http://127.0.0.1:19100/account/syncData

- 响应体：{"result":0,"ts":N,"user":<52 分区>,"playerDataDelta":{"modified":{},"deleted":{}}}；
  ts 同源写入 user.pushFlags.status（与旧实现约束一致）。
- 真实存档实测：body 1,319,882B / 52 分区；release 连续 5 次 4.1-4.8ms（同机回环，无 gzip/缓存）。

## M1：多玩家分片（dev 模式）

分片从"每片一个玩家"升级为"每片多个玩家"：分片线程内是 `HashMap<uid, PlayerWorker>`，按 uid 哈希路由，
首次访问按需从种子模板加载（种子存档字节对每个玩家独立解析，状态互不共享），超过 `max_players_per_shard`
按 LRU 淘汰并打 `evict player state` 警告；淘汰前把脏分区 fsync 进 `state.redb`，下次访问原样回读（不丢改动）。
崩溃恢复由 WAL 重放 + 周期快照完成（见下节）。

    # config/dtnext.toml
    auth_mode = "dev"                # single（默认，旧行为）| dev（token 即 uid，便于多账号压测）
    max_players_per_shard = 512      # 每分片内存中玩家上限（淘汰状态进 state.redb，可恢复）
    snapshot_interval_ms = 60000     # 周期快照间隔；0 = 只在优雅关停时写快照
    dev_secret = "1"

    # dev 登录：token 就是 uid（非空、≤64、[A-Za-z0-9_.-]、字母数字开头）
    curl -X POST -H 'Content-Type: application/json' --data '{"token":"alice"}' \
        http://127.0.0.1:19120/account/login
    # => {"result":0,"uid":"alice","secret":"1",...}；非法 token => {"result":3}

alice/bob 状态隔离（useItem 只扣自己）、双人空 delta、401、40 个 uid 触发分片内 LRU 淘汰、
`shard-<id>/wal-*.log` 含 alice/bob 与 DTL2 magic、`state.redb` 含两个 uid 的分区行、server 输出含 eviction 警告。

### 持久化：WAL 重放 + redb 状态库（M3）

每分片一个目录：

    shard-<id>/
      wal-<first_seq>.log   # DTL2 追加帧，记录 seq >= 文件名里的 first_seq（意图日志）
      state.redb            # redb 4 嵌入式库：玩家状态按顶层分区分行

**DTL2（每请求先写 WAL 再改内存状态）**

    record = "DTL2"(4B) | seq:u64 | ts:i64 | uid_len:u16 | uid | op:u16 | payload_len:u32 | crc32:u32 | payload

- `op=1 syncData`：改状态前写空 payload（WAL 意图记录）；`op=2 useItem`：执行前写 `{"itemId","instId","count"}` JSON；
  `op=3 building/sync`：时间线 tick（payload 空，重放幂等）；`op=4 settleManufacture`：执行前写 `{"roomSlotIdList","supplement"}` JSON。
- 重放时把记录交给同一份规则代码执行；错误按"该请求原本未生效"告警跳过（规则先校验后扣减）。

**redb 状态库（state.redb）**

- 一个分片一个库；4 张表：`parts`（key = `uid + 0x1f + 分区名`，value = 分区紧凑 JSON 字节）、`player_meta`（uid → 8B LE base_seq）、
  `shard_meta`（`snapshot_seq`）、`aux`（非玩家数据的预留位）。`redb = "4"`（纯 Rust、单文件、无 C 工具链）。
- 快照/淘汰只写**被改过的分区**（dungeon 263KB 而非整玩家 1.32MB）；玩家第一次从种子构造时还没有基线，首写落全量分区镜像，
  之后退化为增量。实测：首写 52 分区 / 1,319,161B / 13ms，之后写 1 个 status 分区 / 53,577B / 6-13ms。
- 一致性：
  - `save_player` 用 `Durability::None`（只保证事务原子性、不 fsync，和旧 WAL 同一语义）；快照收尾用一次
    `flush_durable`（Immediate 提交 + 写 `snapshot_seq`）把整批提交真正落盘，然后才删旧 WAL——否则 kill -9 会
    同时丢掉未 fsync 的提交和已删除的 WAL。
  - **快照边界以库里的 `snapshot_seq` 为准**：启动时 `base = max(WAL 恢复出的旧快照序号, state.redb 的 snapshot_seq)`，
    只把 `seq >= base` 的记录放进 pending，并按 `base` 起新 WAL。否则重启后新记录序号会小于 base_seq 而被当成"已覆盖"丢掉。
  - 物化顺序：`state.redb 分区行 > 种子`，再按 seq 重放该玩家 `seq >= base_seq` 的尾部记录，最后清 delta 脏位（保留持久化脏位）。
  - 快照按请求/空闲轮询触发：`recv_timeout(snapshot_interval_ms/2)`，空闲分片也会按周期落库（否则静默分片永不快照）。
  - 优雅关停写最终快照后调用 `compact()` 回收空闲页；kill -9 后再打开时 redb 自己会做恢复/压缩（实测 4.2MB → 2.1MB）。
- 旧格式迁移：启动时若发现 `snapshot.bin` / `cold.log`，把每个玩家拆成顶层分区行导入 `state.redb`（快照玩家 base_seq = 快照 seq，
  cold 玩家保留自己的 base_seq），`flush_durable` 落盘后才删除旧文件。日志 `imported legacy snapshot/cold into state store`。
- 崩溃语义：通道关闭/进程被杀只 flush 并关 WAL、不写快照，靠 WAL 重放 + 上次快照恢复；优雅关停才写最终状态。
- `snapshot_interval_ms=0` 关闭周期快照（仍靠 WAL 重放，只在优雅关停时落库）。
- `snapshot.bin` 的旧解析器仍保留在 `persist.rs`（仅供迁移与兼容旧文件），新写入路径不再产生它。
- 服务端扩展字段集中在隐藏分区 `dnExt`：`mark_dirty`/`mark_partition_whole` 对它只置持久化脏位、不置 delta 脏位，
  `user_bytes()` 与 delta 投影都跳过它——所以它随 redb 落库/WAL 重放存在，但永不出现在 syncData 响应里
  （旧存档里的 `dungeon.pendingBattle` 等键在物化时一次性搬进来并删掉，见 M3 段）。
- 重放 = 用记录里的"请求意图"重新执行规则：当前规则无随机发放，所以可确定重放；将来若引入随机（掉落/抽卡），
  必须改成记录"结果 delta"或把随机源写进 payload，否则回放会分叉。

### 类型化状态：惰性分区 + 槽树（M1）

- 权威状态不再保存 serde_json::Value：每个分区保存"未修改时的紧凑 JSON 字节"；种子/快照恢复时这些字节与源缓冲共享（Arc + Range，零拷贝）。
- 分区第一次被修改或深读取时才解析成槽树（slots.rs：Obj 有序键表 + Val::Int/Raw/Obj）：整型叶子类型化，字符串/数组/浮点/null 以原始字节透传；键序、转义、未知字段天然保真。
- 编码直接写字节：未改分区是 memcpy，改过的分区按槽树编码；全量 user 响应按存档键序拼接；delta 用路径前缀树（DeltaNode）直写，不经过 Value。
- 与 docs/design.md §5 的差异：生成式 52 分区结构体 + PathId dirty bitset 尚未做；当前 dirty 粒度是"分区 + 字符串路径"，热写路径（useItem / AP / 货币）已经全部走整型槽。这样每个玩家只需为真正碰过的分区付内存（其余与共享种子缓冲共用），后续再上生成结构体冲 600KB/活跃玩家预算。
- 一致性：真实 1.32MB 存档（52 分区）在"未修改 / 单分区修改 / 共享导入"三条路径下都与 serde 整树输出逐字节一致（crates/dtnext-state/src/lib.rs 的 real_save_partition_and_byte_parity）。
- 实测（release，cargo run --release -p dtnext-state --example state_bench，明细见 docs/perf/2026-11-03-m1-typed-state.md）：
  共享导入 3.9ms（serde 整树导入 20.9ms，约 5.4×）；全量 user_bytes 重建 476µs（1.32MB，约 2.8GB/s）；
  1 脏路径 set+delta 0.8µs；已解析分区的读改写 0.2µs；52 个分区初始全部 raw/shared（parsed=0）。

### M1 三门槛实测（500 活跃玩家）

- 脚本：scripts/bench-multi.ps1（release 服务端 dev 模式 + 真实 1.32MB 种子 + dtnext-bench 混合负载，64 连接，500 个 uid 轮转，预热 5s 后计时 10s）。
- 混合比例 syncData 70% / syncStatus 20% / syncPushMessage 10%，请求带 Accept-Encoding: gzip（真实客户端行为）。
- 结果：总吞吐 50,662 rps、失败 0；syncData 35,464 rps，p50 1.20ms / **p99 3.47ms**（门槛 ≤20ms）；kill -9 恢复既有实测 353ms（门槛 ≤1s）。
- 对照：不带 gzip 时身份响应把本机回环打满（9,209 rps，syncData p99 21.02ms），所以门槛口径必须是"按客户端能力走 gzip 缓存"。
- 明细见 docs/perf/2026-11-04-m1-load-500.md。

### HTTP keep-alive 修复（M1 发现）

hyper 1.x 在请求体未被消费时会关闭连接；原先 syncData/syncStatus/syncPushMessage 不读 body，
复用连接的客户端会偶发 "connection closed"。现在所有 POST 先统一读完 body 再分发（401 分支也一样），
并有 `crates/dtnext-net/tests/keep_alive.rs` 回归（头体分两段发送 + 同一连接连续 6 个请求）。

## M3：状态库迁移（redb）

把玩家状态持久化从"snapshot.bin 全量快照 + cold.log 冷存"迁到 redb 嵌入式库（详见上面「持久化」小节）：

- 选型对比（Windows 本机、每事务 1 行、Durability::None / sqlite WAL+synchronous=OFF）：
  redb 2KB 写 17.8µs、64KB 512µs、1.3MB 4.7ms、读 1.3MB 0.75ms；sqlite 55.8µs / 479µs / 12.4ms、读 1.3MB 10ms。
  redb 纯 Rust、单文件、读快，代价是大值写有 ~2x 空间放大 → 设计成"按顶层分区分行、只写改过的分区"。
- 收益：一次快照从"每玩家 1.32MB 全量 blob"降到"每个脏分区一行"（dungeon 263KB；普通写只碰 status 53KB），
  且不再需要独立的 cold.log 文件（淘汰直接落库）。
- 关键修复（运行时验证中暴露）：
  1. `Durability::None` 提交在 redb 里**不会自己落盘**，必须靠后续 Immediate 提交触发 → 快照收尾加 `flush_durable`，
     且必须排在"删旧 WAL"之前；否则 kill -9 后库回到旧状态而 WAL 已被删 = 静默丢档。
  2. 首次落库要写**全量分区镜像**：种子玩家只写脏分区会把其余 51 个分区丢掉。
  3. 快照边界要从 `state.redb` 的 `snapshot_seq` 读，不能只看旧 snapshot.bin（迁移后已不存在）；
     否则新 WAL 从 0 编号，`seq < base_seq` 的记录在下次启动被当成已覆盖而丢弃。
  4. 空闲分片不会收到请求，`maybe_snapshot` 永不触发 → 分片循环改 `recv_timeout(interval/2)` 轮询。
- playerData 清理（第二刀）：我们为服务端逻辑加进客户端 user 对象的字段统一收进隐藏分区 `dnExt`（battle / crisis /
  recalRune / trainingGround / tower / vecBreak / openServer / gacha / building / meetingBoard 十组），
  `dtnext-rules/src/ext.rs::migrate` 在物化时把旧键搬到 `dnExt` 后删除（幂等）。实测注入 18 个旧扩展键 → 启动日志
  `migrated legacy extension keys into dnExt keys=18`，首个 syncData 深度扫描无任何旧键、无 `dnExt`；
  迁移后的 `getBattleReplay` 立即可读、覆盖写后再读一致；crisis/recalRune/vecBreak 的迁移凭证可被各自结算端点消费；
  kill -9 重启后 `getBattleReplay` 仍返回（证明 `dnExt` 已落 state.redb 并能回读）。嵌套在 building 里的 4 个扩展字段
  （`chars[].lastFavorAddTime`→`dnExt.building.favor.<inst>`、`rooms.HIRE[].refreshStock`→`hireRefresh.<slot>`、
  `rooms.TRAINING[].trainee.maxPoint`→`trainingMaxPoint.<slot>`、`rooms.MEETING[].clueReceiveCount`→`dnExt.clue.receiveCount.<slot>`）
  也一并迁走：信赖结算、招募刷新、训练时长门控、线索接收计次改读写 `dnExt`。实测注入 7 个旧键 → `keys=7`，
  25 项运行时断言（信赖 +60/2h、旧刷新次数兜底可用、训练进度钉在迁移的 maxPoint=3600 并转待领取、领取成功）
  + 重启后 building/troop 逐字节一致、幂等不重复迁移；building/sync p50 1.99ms（192KB），syncData 8.47ms。
- 验证（真实存档种子、冻结 1760000000、端口 8787、快照间隔 1500ms）：
  - 首写 52 分区 / 1,319,161B / 13ms；增量写 1 分区 / 53,577B / 6-13ms；库文件 2.1MB（1.32MB 状态，写入放大随快照次数升到 4.2MB，
    重新打开时 redb 自动压缩回 2.1MB，优雅关停也会 `compact()`）。
  - kill -9 后直接从 `state.redb` 重启：status.ap=843、secretary、317 干员、1922 关卡全部一致；
    再买一次理智并**立刻** kill -9（未到快照）→ 重启后 ap=833（走 WAL 重放）；再等一次增量快照后 kill -9 → 重启仍 ap=833。
  - 旧格式迁移：用旧持久化二进制生成 snapshot.bin(1,319,846B)+cold.log → 新二进制启动日志
    `imported legacy snapshot/cold into state store ... players=1`、旧文件被删、状态一致。
  - 延迟（release，回环 HTTP）：快照间隔 1500ms 时 syncData p50 12.84 / p95 42.87ms、buyLabor 2.09 / 6.95ms；
    关闭周期快照时 12.45 / 25.06ms、2.43 / 4.28ms（差异在噪声带内，单次快照 6-13ms 落在低频后台路径）。

## M2：building 模块（第一 … 第十三切片：sync + 生产累计 + 制造结算 + 被动结算 + 干员派驻 + 批量换班 + 换配方 + 建造房间 + 房间生命周期 + 批量休息 + 预设队列使用 + 预设队列增删改 + 基建设置）

- 契约：`contracts/endpoints.json` 的 building-sync 已标 implemented；`POST /building/sync` 请求为空对象，
  响应 `{"ts":N,"playerDataDelta":{"modified":{"building":<完整分区>,"event":{"building":T}},"deleted":{}}}`。
- 语义（对齐 DoctorateTs `building/routes.ts:148-167`）：每次响应都带**完整 building**（客户端据此渲染
  房间倒计时并调度下一次 sync），并强制带 `event.building`；只给增量会让客户端无限重试。
- 实现：`crates/dtnext-shard/src/building.rs` 推进"下一次 sync 的时刻"，并对制造站累计生产：
  - MANUFACTURE（第二切片）：`dtnext-rules::manufacture` 按 DoctorateTs `_accrueManufacture` 语义推进
    `processPoint += elapsed × (1 + buff.speed)`，每满配方 `costPoint` 产出一份方案
    （`remainSolutionCnt` 钳制、`outputSolutionCnt` 累计、`lastUpdateTime = ts`），再按实际进度重算
    `completeWorkTime = ts + ceil((costPoint - processPoint) / 有效速度)`；计划耗尽置 -1。配方表来自内容包
    `building_data.ManufactFormulas`（14 条，`load_manufact_formulas`）；**只累计不结算**（产物等客户端调结算端点时才入包）；
  - TRADING/MEETING/HIRE：过去/缺失的 `completeWorkTime` 前移到未来（TRADING 按速度算、MEETING/HIRE 置下一个
    04:00/16:00 UTC+8）；
  - `event.building = min(下一个 04:00/16:00, 最小未来 completeWorkTime)`；
  - 配方表缺失时 MANUFACTURE 退回旧行为（剩余时间保持不变），不推进 lastUpdateTime。
- 第三切片：制造站结算 `POST /building/settleManufacture`（`dtnext-rules::manufacture::settle_manufacture`，
  语义对齐 DoctorateTs `manufacture.ts:95-233`）：
  - 请求 `{roomSlotIdList?: string[], supplement?: number}`（客户端 CS 字段），空 body/null/`{}` 视为空列表与 0；
    响应 `{"supplement":N,"playerDataDelta":{...}}`，**无 ts**、固定 identity（不 gzip），N = 请求列表长度（非法 slot 也计入）；
  - 每个 slot：先 accrue（收获 = accrue 后的 `outputSolutionCnt`，含存档里未结算的旧产出）→ 按配方 `itemId × count × 份数`
    入包 → 扣 costs（GOLD 扣 status.gold，MATERIAL 扣 inventory；余额不足按可承担份数**部分结算**，不足则回退产出并退回 remain）
    → 收尾：`remainSolutionCnt > 0` 保留配方继续生产（清 output/processPoint、lastUpdateTime=ts）；
    计划耗尽且免费配方（costs 全 <=0）且 `supplement > 0` → 自动补货 `remain = min(99, max(0, 收获数))` 继续生产；
    否则停止房间（state=0、formulaId=""、cwt=-1、各计数归零）；
  - 真实存档 slot_25（formula 4 赤金、免材料）在 TS=1,760,000,000：收获 26+73=**99 份** → inventory 3003 2140→2239；
    `supplement:0` 停止房间，`supplement:1` 回填 remain=99/state 保持 1。
- 第四切片：被动结算（`dtnext-rules/src/accrue.rs`，语义对齐 DoctorateTs `building/logic/accrue.ts`）：
  - **充能**（`_recoverLabor`）：速率 = `LaborRecoverTime / (1 + max(0, labor.buffSpeed))` 秒/点，
    按 elapsed 取整加 `labor.value` 并封顶 `maxValue`；只有真的恢复时才写 `lastUpdateTime`；
  - **心情 AP**（`_accrueCharAp`）：遍历 `building.chars`（312 个干员），`ap += elapsed × changeScale`，
    clamp 到 [0, 8,640,000]；`lastApAddTime` 无论是否有增量都推进（参考实现同语义）；
  - **信赖 favor**（`_accrueFavor`）：目标 = `building.roomSlots[].charInstIds` + `building.assist`（去重 >0，本存档 48 人），
    每秒 `(BasicFavorPerDay/24)/3600`，写 `troop.chars[id].favorPoint` 与 `troop.charGroup[charId].favorPoint`（不封顶）；
  - 常数从内容包 `building_data` 根记录读（真实值 `LaborRecoverTime=360`、`BasicFavorPerDay=720`），缺表退回默认值；
  - 顺序 labor → AP → favor，在房间倒计时之前执行；刻意偏离参考：不重算 labor.buffSpeed（发电站加成留后续）、
    `lastApAddTime`/`lastFavorAddTime` 写整数秒而非浮点毫秒秒（确定性回放）；
  - 被动项的 delta 走普通脏路径（building / troop / event），building/sync 响应自动带上，无需额外 forced 路径。
- 状态层新增强制 delta：`PlayerState::take_delta_json_with_forced(forced)`（整分区或分区内路径，即使未变脏也下发）；
  响应缓存按 (ts, version)；WAL 记录 OP_BUILDING_SYNC（payload 空，重放幂等）与 OP_SETTLE_MANUFACTURE
  （payload `{roomSlotIdList,supplement}`，重放同样是"先 accrue 再结算"）。
- 第五切片：干员派驻 `POST /building/assignChar`（`dtnext-rules::room::assign_char`，语义对齐 DoctorateTs
  `building/logic/chars.ts:660-745`）：
  - 请求 `{roomSlotId: string, charInstIdList: number[]}`（列表长度按客户端语义原样写入，槽位剩余位置由客户端显式传 -1）；
    响应 `{"playerDataDelta":{...}}`：**无 ts**、固定 identity（不 gzip），delta 只带变化路径（通常是 building.roomSlots 下的几个槽）；
  - 语义：先把目标干员从其它房间清成 -1（**跳过目标槽位**，否则同值重派会 version 双增、不再幂等）→ 整体写目标列表；
    容量 = `building_data.Rooms[roomId].Phases[level-1].MaxStationedNum`（真实值 MANUFACTURE L3=3、DORMITORY L5=5、
    CONTROL L5=5），超编 / 未知槽位 / 训练锁（trainee.state==1 的干员派到非 TRAINING）都是 **200 + 空 delta** 且不写状态；
  - TRAINING 特殊：`trainer=list[0]`、`trainee=list[1]`，两者 `state=3`（取消时 trainee 2→0）、`targetSkill=-1`、`speed=1`；
  - 刻意偏离参考（记在 `room.rs` 顶部）：不实现宿舍"患难之交"心情互换 `_applyDormMoodExchange`、不重算
    `building.chars[].changeScale`（依赖 buff 系统），也不维护 `building.chars[].roomSlotId`（参考实现同样不维护，保持兼容）；
  - malformed body（缺字段 / 非数组 / 非数字）→ 400 `{"status":1,"msg":"请求体格式错误","code":"BAD_REQUEST"}`；
    无 uid/secret → 401；WAL 记录 `OP_ASSIGN_CHAR=5`（payload `{roomSlotId,charInstIdList}`，重放幂等）。
- 第六切片：批量换班 `POST /building/batchChangeWorkChar`（`dtnext-rules::room::batch_change_work_char`，
  语义对齐 DoctorateTs `building/logic/chars.ts:848`）：
  - **空体 `{}`/null = 全局自动换班**（官方客户端"换班"按钮的抓包行为）：遍历所有 roomSlots，对有
    `building.rooms[roomType][slot].presetQueue` 的房间应用"预设队列里心情比例最高的一组"；没有队列的房间跳过；
  - 心情比例 = 组内 `clamp(ap/8,640,000, 0, 1)` 的**平均值**（参考实现按平均比例而不是总和比较，避免人多组恒胜）；
    排除含训练位干员（TRAINING 的 trainer/trainee）的组与含涣散（ap<=0）干员的组，平手取队列序号靠前者；
  - **显式请求**（`roomSlotId|slotId` + `charInstIdList|charInstIds|list`）只改指定房间；只有 roomSlotId 时对该房间自动选组；
    每个目标房间都先把这些干员从其它房间清成 -1，再整体写入目标列表（与参考实现一致的顺序语义：先处理的房间可能被后处理的房间再清一次）；
  - 响应 **202 Accepted** + `{"playerDataDelta":{...}}`（无 ts、identity 不 gzip）；未知房间槽位 = 202 + 空 delta；
    malformed body → 400；无 uid/secret → 401；WAL 记录 `OP_BATCH_CHANGE_WORK_CHAR=6`
    （payload `{roomSlotId?,charInstIdList?}`，重放同样先选组再应用）；
  - 真实存档确定结果（新 uid）：`slot_15` 由 `[141,11,22]`（心情 1,713,960）换成第二组 `[284,140,289]`（满心情）、
    `slot_23` HIRE 换成 `[79]`、`slot_36` MEETING 的第二组含 TRAINING 的 253 被训练锁排除所以仍是 `[213,160]`、
    `slot_34` CONTROL 按队列顺序重排为 `[170,190,128,278,307]`、训练室 `slot_13` 保持 `[129,253]`；
  - 偏离参考（记在 `room.rs`）：房间遍历按键名排序（参考用对象插入顺序）、未实现 `pushMessage` 的 num 与
    `_recomputeCharScales`（依赖 buff 系统）、显式未知槽位按 no-op 处理（参考实现会 500）。
- 第七切片：更换制造方案 `POST /building/changeManufactureSolution`（`dtnext-rules::manufacture::change_manufacture_solution`，
  语义对齐 DoctorateTs `building/logic/manufacture.ts:242-276`）：
  - 请求 `{roomSlotId: string, targetFormulaId: string, solutionCount: number}`（客户端类
    `BuildingChangeManufactRequest`；strict-object，三个字段都必填）；响应 **HTTP 200** +
    `{"change":false,"playerDataDelta":{...}}`（对齐参考 `res.send({change, ...player.delta})`，抓包里 change 恒 false）、
    无 ts、identity 不 gzip；delta 只带变化路径（building.roomSlots 的房间 + inventory）；
  - 语义：未知房间 → 200 + 空 delta（no-op）；目标配方不在内容包配方表（本项目用它代替"未解锁"）→ 200 + 空 delta
    （**不结算、不切换**）；否则先把当前方案 accrue 到 now 并结算已产出（物品入包、扣材料/金币，复用 settle 内部逻辑），
    再把房间切到目标配方从头累计：`state=1`、`formulaId=target`、`lastUpdateTime=now`、`completeWorkTime=-1`、
    `remainSolutionCnt=min(99, max(0, solutionCount))`、`outputSolutionCnt=0`、`processPoint=0`；
  - 真实存档 slot_25（旧配方 4 号 → 3003，4320 点/份）在 TS=1,760,000,000 切到 1 号配方（→ 2001，2700 点/份）：
    先结算 99 份（inventory.3003 2140→2239），remain=40/state=1/倒计时 -1；
  - `solutionCount` 会被钳制到 [0, 99]（`MANUFACT_INPUT_CAPACITY`）；停机房间（state=0）不累计但照样结算已有产出再开产；
  - 偏离参考：不校验配方解锁状态（参考实现读玩家解锁数据，本项目暂用配方表存在性代替）；
  - WAL 记录 `OP_CHANGE_MANUFACTURE_SOLUTION=7`（payload `{roomSlotId,targetFormulaId,solutionCount}`，重放=重放同一结算+切换）。
- 第八切片：建造房间 `POST /building/buildRoom`（`dtnext-rules::construction::build_room`，
  语义对齐 DoctorateTs `building/logic/construction.ts:138-174` 的 buildRoom 与 :176-194/:245-272/:310-317/:402-417）：
  - 请求 `{roomSlotId: string, roomId: string}`（客户端类 `BuildingBuildRoomRequest`；strict-object，两字段必填）；
    响应 **HTTP 200** + `{"playerDataDelta":{...}}`（对齐参考 `res.send(player.delta)`），无 ts、identity 不 gzip；
  - 顺序与拒绝（全部 200 + 空 delta，不写状态）：未知槽位 → 未知房间类型（内容包无该 roomId）→ 解锁条件不满足
    （`building_data.Rooms[roomId].Phases[0].UnlockCondId` → `RoomUnlockConds[condId].Number[*]`，Type 是
    `RoomType` **位标志**而不是枚举序号：POWER=2 / MANUFACTURE=4 / CONTROL=1 / FUNCTIONAL=3710；FUNCTIONAL 时统计
    非电梯/走廊且 level≥要求的功能房间数）→ 成本不足（items：GOLD 比 status.gold、其余比 inventory；
    `BuildCost.Labor` 比 building.status.labor.value）→ 电力不足（当前余额 − 原房间耗电 + 新房间耗电 < 0，
    余额 = 所有已建房间的相位电量求和，POWER 正其余负）；
  - 通过后：扣材料/金币/劳动力（劳动力钳到 0）、`slot.state=1`（建造中，completeUpgradeRoom 才置 2）、
    `slot.roomId`/`slot.level=1`、维护 `building.maxLevelReached[roomId]`（曾达等级）、
    `slot.completeConstructTime = now + max(1, BuildCost.Time)`（官方数据 Time=0 ⇒ now+1），并在
    `building.rooms[roomId][slotId]` 缺失时补 `{state:1}`（客户端按房间类型查房间对象）；
  - 真实存档是满配布局（48/48 槽、电力余额恰为 0、材料 3131 = 0）⇒ 默认玩家任何建造都被成本校验拒绝（这正好是
    smoke 的断言口径）；补材料后「同槽位重建同类型房间」电力不变可以成功：slot_25 重建 MANUFACTURE →
    delta 带 `building.roomSlots.slot_25.state=1/completeConstructTime=TS+1`、`inventory.3131 5→4`、
    `building.status.labor.value 225→215`、`building.maxLevelReached.MANUFACTURE=1`；
  - 内容包数据实测（L1 相位）：POWER 电量 +60 / 其余 −10（CONTROL/ELEVATOR/CORRIDOR/PRIVATE/RECYCLE 为 0）、
    建造成本统一 `3131 × 1（TRAINING ×2）+ labor 10`、Time 全 0；
  - 偏离参考（记在 `construction.rs`）：HasRoom 任务事件只记日志（无任务系统）、旧房间类型在
    `rooms[oldRoomId]` 下的条目不清除（参考同样不清除）、`building.chars[].roomSlotId` 不维护（同参考）、
    不校验 `MaxCount`（参考也没有）；WAL 记录 `OP_BUILD_ROOM=8`（payload `{roomSlotId,roomId}`，重放=按同一状态
    重新过校验并扣成本，成本不会被扣两次）；
  - 实现备注：新房间对象逐字段写（`set_value` 传 Object 会按不透明 Raw 落盘，之后子树读不进来）。
- 第九切片：房间生命周期三端点 `POST /building/upgradeRoom` + `/building/completeUpgradeRoom` +
  `/building/degradeRoom`（`dtnext-rules::construction::{upgrade_room,complete_upgrade_room,degrade_room}`，
  语义对齐 DoctorateTs `building/logic/construction.ts:327-353/:362-372/:382-399` 与 `excel/building_excel.ts:139-141/:168-171`）：
  - 请求/响应：upgradeRoom `{roomSlotId: string, targetLevel: number}`（`BuildingUpgradeRoomRequest`，strict-object 两字段必填）
    → **200** + `{"playerDataDelta":{...}}`；completeUpgradeRoom 服务端**不读请求体**（客户端类
    `BuildingUpgradeCompleteRoomRequest` 有 roomSlotId/targetLevel 但参考实现用 `z.object({})`）→ **202** + delta；
    degradeRoom `{roomSlotId: string, targetLevel?: number}` → **200** + delta（客户端响应类型有 `payback`，
    参考实现不返回，本项目同样不返回）；三者都不带 ts、identity 不 gzip；
  - upgradeRoom 顺序与拒绝（200 + 空 delta、不写状态）：未知槽位 → 无房间（槽位未建）→ target 钳到
    `max(1, min(targetLevel, phases.length))` 后 ≤ 当前等级（`AlreadyMaxLevel`）→ 相位缺失 → 解锁条件不满足
    （目标等级的 `UnlockCondId`）→ 成本不足 → 电力不足；通过后扣材料/金币/劳动力、`level=target`、`state=1`（建造中）、
    维护 `maxLevelReached`；**不改写 `completeConstructTime`**（参考实现同样不改，所以紧接着 complete 会立即置 2——保 bug 兼容）；
  - completeUpgradeRoom：遍历 48 个槽位，`state==1 且 completeConstructTime<=now` → `state=2`，收集到点的槽位，
    并**无条件**把 `event.building` 刷新到下一个本地 04:00/16:00 边界（`dtnext-rules::reset::next_daily_boundary`，
    与 building tick 共用同一实现）；
  - degradeRoom：无房间或 level≤1 → `AtMinLevel`；`canLevelDown` 为否 → `NotDegradable`（FlatBuffers 省略默认值 ⇒
    CONTROL/WORKSHOP/MEETING/HIRE/TRAINING/ELEVATOR/CORRIDOR 不可降级）；仅当降级会**增加**耗电时校验电力余额；
    通过后 `level-=1`、`state=2`，不返还材料；
  - 解锁条件的实现修正：`RoomUnlockConds[condId].Number[*]` 的 `Type` 是 `RoomType` 位标志且**会出现多类组合**
    （实测 CONTROL#2 = 类型 11902 = 除中枢/电梯/走廊/私室/回收间之外的全体），所以判定改为计数语义
    `满足 (room_type_flag(roomId) & Type) != 0 且 level>=Level 的槽位数 >= Count`（`FUNCTIONAL=3710` 天然排除
    中枢/电梯/走廊/私室/回收间，不再特判）；
  - 真实存档（满配、电力余额恰为 0）：slot_25 已 MANUFACTURE 3 级 ⇒ upgrade 到 3 是 `AlreadyMaxLevel` 空 delta；
    CONTROL slot_34 不可降级；DORMITORY 5→4 反而**省电**所以成功；POWER 3→2 会少 140 供电 ⇒ 电力拒绝空 delta；
  - 偏离参考（记在 `construction.rs`）：不实现 `IAlertResponse` 的 alert 数组、degradeRoom 不返回 payback、
    upgrade 不写 completeConstructTime（同参考）；WAL 记录 `OP_UPGRADE_ROOM=9`（payload `{roomSlotId,targetLevel}`）、
    `OP_COMPLETE_UPGRADE_ROOM=10`（payload 空、ts=请求 now）、`OP_DEGRADE_ROOM=11`（payload `{roomSlotId}`）；
  - 单次延迟（debug、真实存档 + 一份把 slot_25 降到 2 级、宿舍降到 1 级腾电、labor 500,000 的临时存档、单连接）：
    GET server_time 基线 1.28ms；upgrade 2→3 成功 **p50 1.44ms**（首个样本 48ms 是玩家首次物化的分区解析）、
    max-level 拒绝 p50 1.11ms、complete 202 p50 1.20ms、degrade 3→2 p50 1.05ms；
  - 生命周期修复：`dtnext-shard/src/building.rs` 原本自带 `next_daily_boundary`，本轮抽到
    `dtnext-rules::reset` 作为单一来源（行为不变）。
- 第十切片：批量休息 `POST /building/batchRestChar`（`dtnext-rules::room::batch_rest_char`，语义对齐 DoctorateTs
  `building/logic/chars.ts:914-944`（显式清岗）与 `:956-1002`（`_fillDormEmptySlots` 自动补宿舍））：
  - 请求/响应：客户端类 `BuildingBatchChangeRestCharRequest` **没有任何字段**（官方空体），所以 body 是
    `optional-object` + 兼容字段 `charInstIdList|charInstIds|list`（i64-list）→ **200**（注意与 batchChangeWorkChar 的 202 不同）
    + `{"playerDataDelta":{...}}`，不带 ts、identity 不 gzip；
  - 显式清岗：列表里 >0 的 instId 从**所有**房间的 `charInstIds` 位置换成 -1（同一干员占多个位置会多次计数），
    有变化才写回整个数组；空床/未知 id 不报错；
  - 自动补宿舍：候选 = `building.chars` 里不在任何房间且 `ap<=0`（缺省按 0）的干员，按 instId 升序；宿舍按
    **(床位数降序, 槽位名升序)** 依次填（比参考的"JS 对象插入序"更确定）：空床（<=0）直接入住——**即使宿舍锁定**；
    占床且宿舍未锁（`building.presetQueues[slotId].locked != true`）且床主心情满（>=8,640,000）→ 让位替换；
  - 真实存档事实：312 个 `building.chars` 只有 43 个被房间占用，未占用干员几乎都满心情 ⇒ **空体请求恒为空 delta**；
    宿舍槽位 slot_28/slot_20/slot_9/slot_3；测试里改存档把某空闲干员 ap 清零才能触发补床/让位；
  - 偏离参考（记在 `room.rs`）：`_recomputeCharScales`（心情档位重算，依赖 buff 系统）与 `pushMessage('buildingBatchRestChar')`
    只记日志；WAL 记录 `OP_BATCH_REST_CHAR=12`（payload `{charInstIdList}`，重放=同一状态重跑，幂等）。
- 第十一切片：使用推荐预设队列 `POST /building/useOnePresetQueue`（`dtnext-rules::room::use_one_preset_queue`，
  语义对齐 DoctorateTs `building/logic/misc.ts:178` 与队列挑选 `logic/chars.ts:800` `_pickHighestApPreset`）：
  - 契约：客户端服务码 `BUILDING_USE_PRESET_QUEUE` 的路径是 `/building/useOnePresetQueue`，而 CS 类名是
    `BuildingUsePresetQueue*`（少了 One）→ 手工覆盖第 4 条；请求类字段 `slotId:string` / `index:int`（参考实现忽略 index），
    本项目 body 为 optional-object + `slot_id`（别名 `slotId|roomSlotId`）；响应 **202** + `{"playerDataDelta":{...}}`（identity、无 ts）；
  - 语义：在该房间 `presetQueue` 里挑「平均心情比例」最高的一组——排除含训练位干员（trainer/trainee）的组、
    排除含涣散（ap<=0）干员的组、平手取先出现组（与第六切片批量换班共用同一个 picker）；然后把这组干员从**其它**房间
    清位、整体写入目标房间；参考实现末尾的 `_recomputeCharScales` 仍未实现（buff 系统依赖）；
  - 真实存档：slot_34 CONTROL 当前 `[170,307,190,128,278]`、唯一队列组 `[170,190,128,278,307]` ⇒ 应用后重排；
    slot_36 MEETING 两组 `[[213,160],[197,253]]`，第二组含 TRAINING trainee 253 被排除、剩下那组与当前相同 ⇒ **空 delta**；
  - WAL 记录 `OP_USE_ONE_PRESET_QUEUE=13`（payload `{slotId}`，重放=同一状态重挑并应用，幂等）；
  - 单次延迟（debug、真实存档、冻结时钟、单连接）：GET server_time 基线 0.94ms；**首次** 43.8ms（玩家首次物化）、
    同组再应用（no-op delta）**p50 1.06ms / p99 1.65ms**、无 presetQueue 的槽位 p50 0.70ms。
- 第十二切片：预设队列增删改 `POST /building/addPresetQueue` + `/building/deletePresetQueue` + `/building/editPresetQueue`
  （`dtnext-rules::room::{add_preset_queue,delete_preset_queue,edit_preset_queue}`，语义对齐 DoctorateTs
  `building/logic/misc.ts:79/:103/:123`；三条路由 `routes.ts:553/561/569` 都是 `res.send` ⇒ **200** 不是 202）：
  - 契约：三条都是客户端 exact 匹配（`BuildingAddPresetQueueRequest{slotId}`、
    `BuildingDeletePresetQueueRequest{slotId,index}`、`BuildingEditPresetQueueRequest{slotId,index,queue:List<int>}`），
    无需手工覆盖；body 为 optional-object（`slot_id` 别名 `slotId|roomSlotId`、`index`、`queue` 别名 `queue|charInstIdList`），
    响应 `{"playerDataDelta":{...}}`、无 ts、identity 不 gzip；
  - 语义：槽位不存在 / 槽位的 `roomSlots[slot].roomId` 为空 / `rooms[roomType][slotId]` 对象缺失都 no-op
    （参考 `_roomPresetQueue` 返回 null 且不会顺手创建房间对象）；add 把**当前排班**整组追加（可用 `charInstIdList` 覆盖），
    delete/edit 默认 `index=0`、越界 no-op；edit 缺 `queue` 直接返回；
  - 同值写入不标脏（`changed=false`，delta 里不出现 building 分区），所以重复 edit 同一组是空 delta；
  - 官方线格式 `room.presetQueue` 只有干员组数组，**没有名称/锁定**；参考实现的 `building.presetQueues[slot].name/locked`
    是私服扩展（换名/锁定/预设队列 UI 增删），本切片不实现；`_recomputeCharScales` 同样未实现（同前几切片）；
  - 真实存档：slot_34 CONTROL `[[170,190,128,278,307]]`、排班 `[170,307,190,128,278]`；
    add（带显式列表 `[11,22,-1,-1,-1]`）→ 两组 → edit index 1 → `[5,6,-1,-1,-1]` → delete index 1 → 回到一组；
  - WAL 记录 `OP_ADD_PRESET_QUEUE=14`（payload `{slotId,charInstIdList?}`）、`OP_DELETE_PRESET_QUEUE=15`（`{slotId,index?}`）、
    `OP_EDIT_PRESET_QUEUE=16`（`{slotId,index?,queue}`），重放=同一状态重放同一操作（幂等）；
  - 单次延迟（debug、真实存档、冻结时钟、单连接、uid judy）：GET server_time 基线 0.97ms；**首次** 44.1ms（玩家首次物化）；
    editPresetQueue（真改状态）**p50 0.62ms / p99 1.05ms**、add+delete 一对 p50 1.25ms、越界 delete no-op p50 0.57ms。
- 第十三切片：基建设置 `POST /building/changeBGM` + `/building/setBuildingAssist`
  （`dtnext-rules/src/settings.rs`，语义对齐 DoctorateTs `building/logic/misc.ts:33` 与 `logic/chars.ts:99`；
  `routes.ts` 两条都是 `res.send(player.delta)` ⇒ **200** + delta，无 ts、identity 不 gzip）：
  - 契约：changeBGM 是客户端 exact 匹配（`BuildingChangeBGMRequest{musicId}`、响应
    `BuildingChangeBGMResponse : PlayerDeltaResponse`）；setBuildingAssist **手工覆盖第五条**
    （路径 3 词对类名 `BuildingSetAssistRequest{type,charInstId}` 2 词，suffix/prefix 启发式都不命中）；
    body 都是 strict-object、响应 `{"playerDataDelta":{...}}`；
  - changeBGM 语义：只有 id 在内容包 `building_data.MusicData.MusicDatas` 里才写
    `building.music.selected=id` 与 `building.music.inUse=true`；未知 id / **内容包缺失**都回 400
    `{"status":1,"msg":"未知背景音乐","code":"BGM_UNKNOWN"}`（fail-closed：宁可拒绝也不写客户端不认的 BGM）；
    同值重复 → 空 delta；
  - setBuildingAssist 语义：`charInstId != -1` 时必须真实存在于 `troop.chars`（-1 是"清空该位"的既有标记，
    放行）；同一干员已在 assist 其它位时先置 -1 再写目标位（同一干员只占一个位）；未知实例回 400
    `{"status":1,"msg":"未知干员实例","code":"CHAR_INST_NOT_FOUND"}`；`type` 越界（>= 数组长度或 < 0）no-op + warn
    （参考实现会把 JS 数组撑成稀疏数组，本端不做）；
  - 真实存档：`music.selected="bgm_building_default"`、`inUse=true`；`assist=[309,302,47,294,259]`，
    set `{type:0,charInstId:47}` → `[47,302,-1,294,259]`（47 原在 2 号位被清空）；
  - WAL：`OP_CHANGE_BGM=17`（payload `{musicId}`）、`OP_SET_BUILDING_ASSIST=18`（payload `{type,charInstId}`），
    重放=同一权威表校验后同一写入；业务拒绝不进 WAL（拒绝请求没有改状态）；
  - 业务错误码进契约：`contracts/errors.json` 新增 `BGM_UNKNOWN` / `CHAR_INST_NOT_FOUND`（400，
    body 逐字节稳定、不带具体 id），由 `dtnext_contract::errors` 生成、分片层 `business_error()` 直接回给 reactor。
- 契约类型：两条路径的类名与路径词序不一致，启发式类型映射匹配不到：`/building/changeManufactureSolution` 的客户端类名
  省略了 `Solution`（4 词路径对 3 词类名）、`/building/completeUpgradeRoom` 的类名是
  `BuildingUpgradeCompleteRoom*`（词序倒置）。第七切片给 type-map-gen 加 **手工覆盖通道**
  `contracts/type-overrides.json`（`{path,request?,response?,evidence}`，evidence 必填，覆盖后
  confidence=`manual-override`、stats 里 `manual_overrides` 计数），生成期 fail-closed 校验路径必须在服务码面、类必须在类清单里；
  第九切片用到第二处（completeUpgradeRoom）、第十切片用到第三处（`batchRestChar` 与类名 `BatchChangeRestChar` 中间多一个 Change）
     ——第十一切片用到第四处（`/building/useOnePresetQueue` 与 `BuildingUsePresetQueue*` 少一个 One），
  第十三切片用到第五处（`/building/setBuildingAssist` 与 `BuildingSetAssist*` 少一个 Building 前置词），
   现 5 条覆盖，`type-map.json` 的 `stats.manual_overrides=5`。
- 测试记录（历史，测试已按用户要求全量移除）：`crates/dtnext-shard/tests/building_sync.rs`（5 个：完整 building/未来倒计时/event、gzip==identity 且缓存一致、
  ts 变化、minimal 种子、多玩家一致）；`crates/dtnext-shard/tests/building_accrual.rs`（4 个：真实存档+内容包，
  TS=1,760,000,000 时 3 个制造站计划耗尽/倒计时 -1/余料、增量推进（100s 不产出、+1h 产 2 份）、无配方退回旧行为、
  同 ts 幂等）；`crates/dtnext-rules/tests/settle.rs`（7 个：合成配方——免费全结算后停止/补货/99 上限、付费部分结算、
  材料不足退回、未知 slot 跳过、先 accrue 再 settle）；`crates/dtnext-shard/tests/settle_flow.rs`（4 个：真实存档——
  stop 后 +99 入包、supplement 回填 99、多玩家隔离、drop 模拟崩溃后 WAL 重放恢复结算）；`crates/dtnext-net/tests/settle_http.rs`
  （4 个 HTTP：identity 无 gzip 头且无 ts、delta 只带变化路径、空 body/{}/未知 slot/非法 JSON 400、401 与 building/sync 同形状）；
  `crates/dtnext-net/tests/building_flow.rs`（HTTP：dev 登录、gzip、缓存字节一致、401）；
  `crates/dtnext-shard/tests/passive_accrual.rs`（4 个：首 sync 只写基线不发信赖 delta、二次 sync favorPoint/charGroup +30
  且 AP clamp、router 级 buildingSync 响应带被动 delta、两玩家独立累计）；`dtnext-rules/src/accrue.rs` 内置 11 个单测；
  第五切片：`dtnext-rules/src/room.rs` 内置 8 个单测（派驻清旧槽/幂等/未知槽/超编/训练锁/训练室 trainer+trainee/清空/容量读取）、
  `crates/dtnext-shard/tests/assign_char.rs`（5 个：真实存档——delta 路径、超编不动状态、训练室同步、未知槽空 delta、
  drop 模拟崩溃后 WAL 重放仍在）、`crates/dtnext-net/tests/assign_char_http.rs`（4 个：identity 无 gzip、超编空 delta、
  非法 body 400、401 + 未知槽）；第六切片：`dtnext-rules/src/room.rs` 内置 7 个批量换班单测（显式清人 + 逐位计数、
  按平均心情比例选组、训练锁/涣散组排除、空体按槽位顺序全局轮换、未知槽 no-op、重复显式请求幂等、无队列房间跳过）、
  `crates/dtnext-shard/tests/batch_change_work_char.rs`（5 个：真实存档——空体自动换班确定结果、显式跨房间移动、
  重复请求空 delta、未知槽空 delta、drop 模拟崩溃后 WAL 重放两次换班）、`crates/dtnext-net/tests/batch_change_http.rs`
  （4 个：空体 202 + delta、显式路径 delta、6 种畸形 body 400、401）；第七切片：`crates/dtnext-rules/tests/change_solution.rs`
  （6 个：合成配方——先结算再重置进度、未知房间 no-op、未知配方不结算不切换、solutionCount 钳制 [0,99]、停机房间切换、
  付费配方材料不足只结算可承担部分）、`crates/dtnext-shard/tests/change_solution.rs`（4 个：真实存档——切配方 + 99 份入包、
  同配方也先结算再重置、未知房间/未知配方空 delta、drop 模拟崩溃后 WAL 重放切换）、
  `crates/dtnext-net/tests/change_solution_http.rs`（4 个：200 + change/playerDataDelta、no-op 空 delta、6 种畸形 body 400、401）、
  第八切片：`dtnext-rules/src/construction.rs` 内置 8 个单测（位标志映射 / 真实内容包相位（电量 −10、3131×1、labor 10）/
  空槽建造扣成本+计时+maxLevelReached+delta 路径 / 未知槽位与未知房间 / 材料不足 / 电力不足 / 解锁条件不满足 /
  同槽位重建保持电力并重启计时），`crates/dtnext-shard/tests/build_room.rs`（5 个：真实存档——无材料空 delta 且槽位不变、
  补材料后重建 delta+syncData、电力不足空 delta 不扣材料、未知槽位空 delta、drop 模拟崩溃后 WAL 重放不重复扣费）、
  `crates/dtnext-net/tests/build_room_http.rs`（4 个：200 + 路径 delta/无 gzip、无材料空 delta、4 种畸形 body 400、401）；
  第九切片：`dtnext-rules/src/construction.rs` 内置 10 个生命周期单测（真实内容包 maxLevel/canLevelDown、升级扣成本+置 state=1+不改倒计时、
  target 钳制、无空间/无房间拒绝、解锁与材料拒绝、电力拒绝、到点槽位完成 + event 刷新、同 ts 幂等、降级减级且保护房间拒绝、
  电力不足拒绝降级），`crates/dtnext-shard/tests/room_lifecycle.rs`（5 个：真实存档——升级扣 3133×5 与 labor 120 + delta 路径、
  满级/超目标空 delta、complete 只推进到点槽位并刷新 event、CONTROL 拒绝降级 / DORMITORY 降级成功 / POWER 电力拒绝、
  drop 模拟崩溃后 WAL 重放升级+完成+降级）、`crates/dtnext-net/tests/room_lifecycle_http.rs`（5 个：200 + 路径 delta 无 gzip、
  complete 202 + event、degrade 200 无 payback、7 种畸形 body 400（complete 空体仍 202）、三端点 401）；
  第十切片：`dtnext-rules/src/room.rs` 内置 7 个批量休息单测（显式清岗 + 自动补床（含宿舍锁定只填空床）/ 空体只补床 /
  重复请求幂等 / 更大宿舍优先 / 无候选 no-op / 未知 id 忽略），`crates/dtnext-shard/tests/batch_rest_char.rs`（5 个：真实存档——
  显式清岗 delta + syncData、真实存档空体空 delta、锁宿舍只填空床、未锁宿舍满心情让位、drop 模拟崩溃后 WAL 重放）、
  `crates/dtnext-net/tests/batch_rest_http.rs`（4 个：200 + 路径 delta/无 gzip、空体 200 空 delta、5 种畸形 body 400、401）；
  第十一切片：`dtnext-rules/src/room.rs` 内置 4 个预设队列单测（挑平均心情比例最高组、训练位/涣散组排除、
  未知槽位/空队列 no-op、同组再应用幂等），`crates/dtnext-shard/tests/use_preset_queue.rs`（4 个：真实存档——
  slot_34 应用后重排 + delta、slot_36 训练位排除后空 delta、未知槽位/无队列空 delta、drop 模拟崩溃后 WAL 重放）、
  `crates/dtnext-net/tests/use_preset_queue_http.rs`（4 个：202 + 路径 delta 无 gzip、空 body 空 delta、4 种畸形 body 400、401）；
  第十二切片：`dtnext-rules/src/room.rs` 内置 7 个预设队列增删改单测（add 追加当前排班、add 显式列表给缺失队列建组、
  未建造/未知槽 no-op 且不标脏、delete 默认下标与指定下标、越界 delete 不变、edit 覆盖组/缺 queue 跳过/越界跳过、
  同值 edit 不标脏），`crates/dtnext-shard/tests/preset_queue_crud.rs`（5 个：真实存档——add 追加当前排班 + syncData、
  delete/edit 下标语义与越界空 delta、同值 edit 空 delta、drop 模拟崩溃后 WAL 重放、两玩家队列互不影响）、
  `crates/dtnext-net/tests/preset_queue_crud_http.rs`（4 个：200 + delta 无 gzip 且无 ts、空体/别名/缺 queue/同值 edit 空 delta、
  6 种畸形 body 400、三端点 401）；
  第十三切片：`crates/dtnext-rules/src/settings.rs` 内置 8 个单测（音乐表命中/未知/缺内容包 fail-closed、
  changeBGM 写入与同值不标脏、assist 跨位迁移/同值 no-op/-1 清位/未知实例拒绝/越界 no-op）、
  `crates/dtnext-shard/tests/building_settings.rs`（5 个：真实存档——切 BGM + delta + syncData、未知曲目 400 BGM_UNKNOWN、
  assist 迁移 309→0 号位为 [47,302,-1,294,259]、未知实例 400 CHAR_INST_NOT_FOUND、drop 模拟崩溃后 WAL 重放保持）、
  `crates/dtnext-net/tests/building_settings_http.rs`（6 个：200 + delta 无 gzip 且无 ts、同值空 delta、未知曲目 400、
  assist 路径 delta、未知实例 400、6 种畸形 body 400、两端口 401）；
  `dtnext-contract` 现共 **50** 个契约测试（新增手工覆盖标记 for setBuildingAssist + 两端点接线/空体拒绝 +
  业务错误码字节 for BGM_UNKNOWN/CHAR_INST_NOT_FOUND + 值域校验：cnt=0/负数拒绝、musicId 空/129 字符拒绝、
  128 字符通过、clamp 字段负数放行 + 动态错误模板字节 for RULE_*/INTERNAL_SERVER_ERROR/SHARD_ERROR（含引号转义）
  + 业务 result 字节 for LOGIN_INVALID_TOKEN）；`crates/dtnext-net/tests/body_checks_http.rs`（3 个：useItem cnt 越界 400、
  changeBGM 空/129 字符 400 且 128 字符落到业务错误、401 优先于解析）；
  `crates/dtnext-shard/tests/rule_error.rs`（2 个：RuleError→400/500 信封与 ShardError 动态 503/500 均由契约模板生成、
  引号/反斜杠经 JSON 转义后仍是合法 body）。
  全仓 **342 passed / 0 failed / 63 suites**。
- 冒烟记录（历史，脚本已移除）：`smoke-building.ps1` 实测 identity **193,017B**（第三切片 190,938B；被动结算把 labor/AP/信赖基线写进 building+event 分区，
  +2,079B）→ gzip **27,915B**（14.5%）、缓存后 0-1ms、chars=312、8 个 completeWorkTime 全部 -1 或未来、
  event.building=1,760,000,600；被动段断言 labor.lastUpdateTime==ts 且 value<=maxValue、工作干员 ap 归零、宿舍 ap=8,640,000、
  chars.11 lastApAddTime==ts、chars.193 lastFavorAddTime==ts、**首 sync 的 delta 不含 troop**（只写基线）、
  syncData user 的 troop.chars.193.favorPoint 仍 25570；settle 段：alice stop state=0/formula 空/inventory.3003 +99、
  carol supplement=1 回填 remain=99/output=0/process=0、契约 identity/无 ts/`{}`→supplement 0、非法 JSON 400、
  混合列表 supplement=2、401 通过；第五切片 assign 段（dave 新 uid）：slot_3 ← [11,-1,-1,-1,-1] 且 slot_15 →
  [141,-1,22]、syncData 持久化、重复提交空 modified（幂等）、超编 slot_25 与未知 slot_99 空 delta、训练 slot_13 [170,307]
  且 slot_34 → [-1,-1,190,128,278]、持久化 trainer/trainee state=3/targetSkill -1/speed 1、畸形 body 400、无 secret 401；
  第七切片 change 段（frank 新 uid）：200 + identity + `change:false`，delta 带 `inventory.3003=2239` 与 slot_25
  `formulaId=1/remain=40/output=0/processPoint=0.0/completeWorkTime=-1`，随后 syncData 持久化一致；未知房间 slot_99 /
  未知配方均 200 空 delta、3 种畸形 body 400、无 secret 401；第八切片 build 段（frank 新 uid）：满配存档无
  carbon ⇒ `{"roomSlotId":"slot_25","roomId":"MANUFACTURE"}` 被成本校验拒绝，200 + identity +
  `playerDataDelta.modified == {}`、无 ts，syncData 仍 `slot_25.state=2/roomId=MANUFACTURE/inventory.3131=0`、
  4 种畸形 body 400、无 secret 401；第九切片 lifecycle 段（grace 新 uid）：upgradeRoom slot_25（已满级）与 slot_99（未知槽位）
  均 200 + identity + 空 delta、无 ts，syncData 仍 slot_25.level=3/state=2；completeUpgradeRoom `{}` → **202** + identity，
  `playerDataDelta.modified.event.building=1,760,040,000`（frozen_time=1,760,000,000 的下一个本地 04:00 边界），空 body 同样 202；
  degradeRoom slot_34（CONTROL）空 delta、DORMITORY slot_28 5→4 成功（省电）、POWER slot_26 3→2 电力拒绝，syncData 逐项核对；
  7 种畸形 body 400 BAD_REQUEST、三端点无 secret 401；第十切片 rest 段（heidi 新 uid）：slot_15 [141,11,22] → [141,-1,22]
  in 117ms（**200** 不是 202）、syncData 一致、空体逐字节 no-op、5 种畸形 body 400 BAD_REQUEST、无 secret 401；
  第十一切片 preset 段（ivy 新 uid）：slot_34 `[170,307,190,128,278] → [170,190,128,278,307]` in 46-138ms（**202**）、
  syncData 一致、slot_36 与空体 202 空 modified、4 种畸形 body 400 BAD_REQUEST、无 secret 401；
  第十三切片 settings 段（kate 新 uid，section 16）：changeBGM `bgm_building_default → bgm_bg_default`（200、identity、
  无 ts、17-18ms）、重复空 modified、assist `[309,302,47,294,259] → [47,302,-1,294,259]`（25/15ms）、type 9 空 delta、
  syncData 逐项核对、400 `BGM_UNKNOWN`(48B)/`CHAR_INST_NOT_FOUND`(56B) 逐字节断言、5 种畸形 body 400 BAD_REQUEST、
  两路径无 secret 401（startup 551-1230ms，机器负载）。
- 负载（500 玩家，config/bench-m2-mixed.json，syncData 50% / buildingSync 30% / syncStatus 20%，冻结时钟 = 缓存命中口径）：
  总 **59,558 rps**、syncData 29,782 rps / **p99 2.88ms**、buildingSync 17,867 rps / **p99 2.51ms**、失败 0；
  明细见 docs/perf/2026-11-04-m2-building-sync.md。
- 实时时钟口径（`bench-multi.ps1 -RealTime`，不配 frozen_time）：被动结算每秒把玩家状态推进一次，按 (ts, version) 的响应缓存
  每秒必然失效，一次 building/sync miss 的完整成本 ≈ **3.5ms**（被动结算 1.5-2ms 含 312 干员 AP + 48 信赖、房间 0.3ms、
  delta 编码 0.8-1.4ms、gzip 0.3-0.5ms；building/troop 分区首次解析另需 3-4ms 一次性开销）。
  实测：500 玩家每秒各 1 次 building/sync（500 req/s）→ p50 3.28ms / p99 7.40ms；500 玩家每秒各 1 次 building/sync +
  1 次 syncStatus（1000 req/s，config/bench-m2-realtime.json + `-Rate 1000`）→ 4 分片 p99 38ms、8 分片 p99 21.5ms
  （分片数线性扩展）；该口径只作 INFO，不套缓存命中门槛。
- 第三十五切片：无人机购买 `POST /building/buyLabor`（`dtnext-rules::labor`，语义对齐 DoctorateTs
  `building/logic/trading.ts#buyLabor`）：
  - 请求 `{costAp?, buyCount?, ts?}`（客户端只发 costAp；buyCount 是私服旧调用兼容字段，contracts 里标 `source: compat`）；
    `buyCount = buyCount ?? costAp × ApToLaborRatio`（内容包 `building_data.ApToLaborRatio`，官方 2）；
  - 控制中枢等级 ≥ `ApToLaborUnlockLevel`（官方 4）→ 理智路径：`apCost = ceil(buyCount / ratio)`、
    `status.ap -= apCost`；未解锁 → 源石路径：`androidDiamond -= buyCount`、劳动力 +10×buyCount（参考实现的私服兼容口径）；
  - `building.status.labor.value` 封顶 `maxValue`（溢出丢弃、费用照扣）；手数非正 / 余额不足 / 缺 labor 对象一律
    **200 + 空 delta**（参考实现直接 `return`，不报业务错误码）；
  - 响应 `{"playerDataDelta":{...}}`（identity、无 ts），WAL 记 OP_BUY_LABOR=20；契约 `contracts/endpoints.json`
    新增条目（client-observed、delta、handler `buy-labor`），`contract-gen` 生成 `BuildingBuyLaborRequest/Response` 与
    `buy_labor_body`，客户端服务码覆盖 22 → 23 个（building 64 个里已实现 17 个）；
  - 验证：真实存档（labor 225/225、ap 853、中枢 5 级）`{"costAp":10}` → 200 identity 无 ts、delta 仅 `status.ap=843`
    （满仓不再写 labor），syncData 持久化；理智不足与 `{}` 空增量；4 种畸形 body 400 BAD_REQUEST、无 secret 401，
    单次 19ms。
- 第三十六切片：宿舍指派 `POST /building/setPrivateDormOwner` + 清空 `POST /building/cleanRoomSlot`
  （`dtnext-rules::housing`，语义对齐 DoctorateTs `building/logic/dorm.ts`）：
  - `setPrivateDormOwner {slotId, charInsId?, charInstId?}`（`charInstId` 是兼容拼写，两个名字都收，都缺 → 200 空 delta）；
    私有宿舍 `rooms.PRIVATE` 必须有该 slot，否则只 warn 回空 delta；成功时 `room.owners = [charInstId]`、该干员
    `chars[].privateRooms = [slotId]`，同时把旧主人从 privateRooms 摘掉、把新主人在**其它**私人宿舍的残留清掉
    （参考实现是 `filter(r!==slotId)+append`，会把已清空的旧宿舍继续挂在 privateRooms 上，按「一干员一私人宿舍」改进）；
  - `cleanRoomSlot {roomSlotId}`：`charInstIds` 全置 -1 并立即 `recompute_char_scales`（参考实现不重算，本项目
    changeScale 是服务端权威字段），槽位不存在 → 空 delta；
  - 响应 `{"playerDataDelta":{...}}`（identity、无 ts），WAL 记 OP_SET_PRIVATE_DORM_OWNER=21 / OP_CLEAN_ROOM_SLOT=22，
    重放幂等；契约新增两条（client-observed、delta），`contract-gen` 生成 `set_private_dorm_owner_body` /
    `clean_room_slot_body`，客户端服务码覆盖 23 → 25 个（building 64 个里已实现 19 个）；
  - 验证：真实存档 slot_47 主人 1→81（owners/privateRooms 三向同步）、slot_28 清空后 char27 changeScale 405→0、
    slot_999 与缺 charInstId 空 delta、syncData 持久化；单次 32ms / 35ms。
- 第三十七切片：贸易站订单链路 `POST /building/settleSale`、`/building/deliveryOrder`、`/building/deliveryBatchOrder`、
  `/building/accelerateOrder`（`dtnext-rules::trading`，语义对齐 DoctorateTs `building/logic/trading.ts`）：
  - 时间线推进（`accrue_trading`）：每间 state=1 的贸易站按 `elapsed × (1 + room.buff.speed)` 累加 `next.processPoint`，
    越过 `maxPoint` 就生成订单并 `processPoint -= maxPoint`、`order += 1`，直到订单数到站级上限
    （`tradingData.phases.orderLimit`，官方 Lv1/2/3 = 6/8/10）或 `processPoint < maxPoint`；
    `next.speed` 直接写 `1 + room.buff.speed`（官方存档实证），`stockLimit` 同步站级上限；
  - 订单形状：贵金属（默认 `O_GOLD`）按站级分布抽条数（Lv1 `{2:100}`、Lv2 `{2:60,3:40}`、Lv3 `{2:30,3:50,4:20}`，
    抽签由 `(uid, instId)` splitmix64 确定性推出，重放逐字一致），`delivery = 3003×count`、`gain = 4001×count×goldRate`
    （`building_data.goldItems["3003"]` = 500），`maxPoint` 按条数改写为 8640/12600/16560 秒；`O_DIAMOND` 策略 →
    `3141×2 → 4003×20` 且不改 `maxPoint`；特殊订单（`trade_ord_pepe` / `closure` / `law` / `against` / `long`）本切片不做；
  - `settleSale {roomSlotIdList}`（202）：结算该房全部订单（扣 delivery、发 gain，GOLD 进 `status.gold`、
    `DIAMOND_SHD` 进 `status.diamondShard`），`stock = []`、`lastUpdateTime = now`；空列表 = 空 delta；
  - `deliveryOrder {slotId, orderId?}`（200）：`orderId` 缺省取队首，结算并入队移除；找不到 = 空 delta；
  - `deliveryBatchOrder {slotList}`（200）：逐房结算全部订单，响应额外带 `delivered: {slotId: [gain...]}`；
  - `accelerateOrder {slotId, orderId, cost?}`（202）：`droneCost = cost>0 ? cost : ceil(maxPoint / tradingReduceTimeUnit)`
    （官方 180 秒/架），无人机不足 → 空 delta，否则扣 `labor.value` 并结算该单；响应 `{"result":0,...}`；
  - 四个端点都是 `playerDataDelta` delta（identity、无 ts；settleSale/accelerateOrder 为 202），
    WAL 记 OP_SETTLE_SALE=23 / OP_DELIVERY_ORDER=24 / OP_DELIVERY_BATCH_ORDER=25 / OP_ACCELERATE_ORDER=26
    （重放先按记录 ts 推进时间线再调规则层，与实时路径同序）；契约新增 4 条（client-observed、delta），
    `type-overrides.json` 新增 2 条手工映射（deliveryOrder / accelerateOrder 的请求类名与路径词序不一致），
    `contract-gen` 生成 4 个 `*_body`，客户端服务码覆盖 25 → 29 个（building 64 个里已实现 23 个）；
  - 验证：真实存档三间贸易站 9/9/8 单，`/building/sync` 推进到上限 10/10/10（slot_24 next.order 28233）；
    settleSale slot_24 清空并付金币、deliveryOrder 10→9、deliveryBatchOrder 交付 9 单、accelerateOrder cost 3 → labor 225→222；
    syncData 持久化与 WAL 崩溃重放逐字一致；单次 25-40ms。
- 第三十八切片：会客室/线索 11 个端点（`dtnext-rules::clue`，语义对齐 DoctorateTs
  `building/logic/meeting.ts`）：
  - 常数全部来自 `clue_data`（根类 `clz_Torappu_MeetingClueData`）：InventoryLimit=10、OutputBasicBonus=20、
    TransferBonus=20、RecycleBonus=5、ExpiredDays=10、ReceiveTimeBonus 第 1/2/3 张 15/10/5、ClueTypes 7 阵营；
    缺包/缺字段逐项回退官方缺省值；
  - 房间状态在 `building.rooms.MEETING` 首槽的 ownStock / receiveStock / board（`{[阵营]: clueId}`）/ dailyReward /
    socialReward / clueReceiveCount / infoShare；线索形状 `{id, type, number, uid, name, nickNum, chars, inUse, ts}`，
    `ts = now + expiredDays×86400`，id 的随机段由 `(uid, now, 库存)` 的 splitmix64 确定性推出（WAL 重放逐字一致）；
  - 所有写入都走「活页 delta」：只对变化的 MEETING 字段 `set_value` 到叶子路径（官方 slot_36 带 20 件 diySolution 家具，
    整对象下发会把几 KB 家具塞进每个响应）；
  - `getDailyClue`（202）：dailyReward 非空 / 会客室无进驻干员 / ownStock ≥ 库存上限 → 空 delta；否则生成一条线索入
    ownStock、写 dailyReward、`socialPoint += 20`、`pushFlags.hasClues = 1`；
  - `sendClue`（202）：ownStock → receiveStock，uid 改成 friendId、ts 重置；`sendClueAuto` 送库存第一张；
    `receiveClueToStock`（202）：receiveStock → ownStock，当日第 1/2/3 张发 15/10/5 信用并递增 clueReceiveCount；
  - `putClueToTheBoard`（202）：`board[阵营] = clueId` 且线索**保留在 ownStock**、`inUse = 1`（官方模型，不是移动）；
    `putClueToTheBoardAuto` 全部上板；`takeClueFromBoard`（200，body `{type}`）删 board 条目、`inUse = 0`；
  - `deleteOwnClue`（202）：从 ownStock 删除并 `socialPoint += 5`、清 board 指向它的条目；`deleteReceiveClue`（202）：
    只删 receiveStock + 清 board；
  - `getClueBox`（200，响应 `{box:[own..., receive...], playerDataDelta}`）：先清理过期——无 ts 的历史线索补
    `ts = now + expiry`、`ts ≤ now` 的删除（上板线索同步清 board）、最后清 board 孤儿；`getMeetingroomReward`（200，
    响应 `{rewards:[{id/type:"SOCIAL_PT", count}], playerDataDelta}`）：`socialReward.daily + search` 一次性发放并清零、
    `infoShare.reward = 0`，0 点回空 rewards；
  - 契约：11 条 client-observed delta 端点（getClueBox / getMeetingroomReward / putClueToTheBoardAuto / sendClueAuto
    的客户端类型在 type-map 里缺失，标 `type_source:"internal"`；sendClue 的请求类在客户端叫 AutoSendClue 系、字段全标
    `compat`；takeClueFromBoard 是 strict-object + required `type`）；`contract-gen` 新增响应字段 `wire`（`box` 是
    Rust 关键字：参数名 `clue_box`、JSON 键 `box`），生成 11 个 handler / 请求体 / `*_body`，客户端服务码覆盖
    29 → 40 个（building 64 个里已实现 23 → 35 个），`RESPONSE_COUNT` 27 → 38；
  - WAL：新 op `OP_CLUE=27`，11 个端点共用一个 `ShardRequest::Clue`（payload 带 op 与参数），重放按 op 调同一规则函数；
  - 验证：真实存档（own 8 / receive 23 / board `{}` / socialReward.search 40 / socialPoint 58）——getClueBox 补 ts 后
    31 张；getDailyClue own 9、socialPoint 78、hasClues 1；上板后 board `{BLACKSTEEL:id}` 且该线索 inUse=1；取回 board `{}`；
    自动上板 4 个阵营；sendClue receiveStock 24 且 uid=999、+20；sendClueAuto；receiveClueToStock +15、clueReceiveCount=1；
    deleteOwnClue +5；getMeetingroomReward 发 40 点 → socialPoint 178；未知 type 200 空 delta、二次 daily/reward 空 delta、
    畸形 body 400 BAD_REQUEST、无 secret 401；重启后 WAL 重放恢复 daily 线索（`1#2738#1700000000`）与 send 线索；
    `--frozen-time` 推后 20 天 → 23 张接收线索里过期 2 张（box 29）、ownStock 补 ts=1738864000；单次 1.2-3.2ms。
- 第三十九切片：基建编辑与干员互动 11 个端点（`dtnext-rules::intimacy` / `furniture` / `diy`，
  语义对齐 DoctorateTs `building/logic/*.ts`）：
  - 干员信赖：`gainIntimacy`（202，body `{charInstId}`）、`gainAllIntimacy`（202，遍历在岗 `roomSlots[].charInstIds`
    去重 + `building.assist`，响应 `{normal, assist, privateRelated}`）、`gainAssistIntimacy`（202，只处理助战）、
    `confirmPrivateDormIntimacy`（200，专人宿舍信赖直接抬到 `favor_table.MaxFavor` = 25570）；单次增量
    `max(round(BasicFavorPerDay / 60), 1)`（官方 720 → 12），同时写 `troop.chars[inst].favorPoint` 与
    `troop.charGroup[charId].favorPoint`，不封顶；
  - 助战报告 / 缩略图：`getAssistReport`（200，4 条 `{ts, manufacture:{}, trading:{}, favor:[]}`，ts 偏移
    0/-86400/-172800/-345600）、`getThumbnailUrl`（200，`{url:[]}`）；
  - 自定义方案等级：`upgradeDiyLevel`（202，只把 `event.building` 刷到下一个 04:00/16:00 边界；参考实现无扣费，
    随后的 `/building/sync` tick 会按「最近完成时刻」再收敛，属正常行为）；
  - 贸易站编辑：`changeStrategy`（200，直写 `rooms.TRADING[slot].strategy`）、`changeSaleSolution`（202，客户端类
    `BuildingChangeShopRequest{roomSlotId,stockIndex,targetFormulaId,solutionCount}` → `strategy = targetFormulaId`、
    `stockLimit = solutionCount`，`O_DIAMOND` 需站级 ≥ `TradingStrategyUnlockLevel`(3)）、`deleteOrder`（202，按
    `instId` 从 `stock` 过滤）；**语义变更**：`accrue_trading` 不再每 tick 用站级上限重写 `stockLimit`，改为
    `stored_limit.min(order_limit(level)).max(1)` 的上限保护——库存上限归 `changeSaleSolution` 所有；
  - 家具分解：`workshopDecomposition`（202，body `{furniId,times}`）——家具 `count -= times`（不足/缺失 no-op），
    产物按 `building_data.CustomData.Furnitures` 的 `ProcessedProductId ?? "30012"` × `ProcessedProductCount ?? 2`
    × times 入 `inventory`（索引一次性构建为 `FurnitureIndex`）；
  - 契约 42 → 53 端点：6 条 `type_source:"internal"`（gainIntimacy / gainAssistIntimacy / getAssistReport /
    getThumbnailUrl / upgradeDiyLevel、gainAllIntimacy 的 privateRelated 走 compat；changeSaleSolution 用客户端类名），
    生成 11 个 handler / 请求体 / `*_body`，客户端服务码覆盖 40 → **51** 个（building 64 个里已实现 35 → **46** 个），
    `RESPONSE_COUNT` 38 → 49；
  - WAL：新 op `OP_GAIN_INTIMACY=28` … `OP_WORKSHOP_DECOMPOSITION=36`（9 个写端点各一 op；gainAllIntimacy 重放时
    按 `basicFavorPerDay` 重算、confirm 的 `maxFavor` 记进 payload，保证跨包一致）；
  - 验证：真实存档（chars 317 / assist `[309,302,47,294,259]` / 三间贸易站 Lv3 / 家具 1424 条）——gainIntimacy
    charInstId 4 → 13778→**13790**（charGroup 同步）、gainAllIntimacy `{normal:43, assist:5}`、
    confirmPrivateDormIntimacy 6457→**25570**、upgradeDiyLevel `event.building=1700035200`、changeStrategy /
    changeSaleSolution → `{strategy:"O_GOLD", stockLimit:8}`、deleteOrder 9→8 单、workshopDecomposition
    `furni_warehouse_storageshelf_01` ×2 → count 7→5、inventory.3401 26→36；重启后 WAL 重放（op 28-36）逐字恢复
    （含 stockLimit 仍为 8）；畸形 body 400 BAD_REQUEST、无 secret 401；首请求 18-39ms、稳态 2-3ms。
- 第四十切片：自定义方案 / 预设队列 / 家具锁定 / 无人机加速 5 个端点（`dtnext-rules::diy` / `preset` / `manufacture`，
  语义对齐 DoctorateTs `building/logic/misc.ts` / `manufacture.ts` / `trading.ts`）：
  - `changePresetName`（202，body `{slotId,name}`）：写私服扩展元数据 `building.presetQueues[slotId].name`（slotId 缺失
    no-op，name 缺省空串）；`editLockQueue`（202）两种形态——CS 形态 `{lockPos:{slotId:int[]}}` 写
    `rooms.DORMITORY[slotId].lockQueue`（只对真实宿舍槽位，未知槽位跳过），旧形态 `{slotId,locked}` 写
    `presetQueues[slotId].locked`（同样 fail-closed）；`presetQueues` 缺失时整体读改写建表——不能先建空对象再写子路径，
    `PlayerState::set_value` 会把非整数 JSON 落成 Raw 字节叶子，子路径写入会命中 `hits a non-object`；
  - `saveDiyPresetSolution`（202，body `{solutionId,name,thumbnail,solution}`）：key = `name ?? String(solutionId)`，
    家具 id 必须命中 `building_data.CustomData.Furnitures`（空串/null 放行，未知家具 no-op 不落键），清洗后只保留
    `{wallPaper,floor,carpet?,other?}` 且摆放项 `coordinate` 只留 `{x,y}`（客户端会带 `dir`）；
  - `changeDiySolution`（**200**，body `{roomSlotId,solution}`）：slot_36 是会客室 → 只写 `rooms.MEETING[slot].diySolution`
    不重算 comfort；其它槽位按 `roomSlots[slot].roomId` 找房间，写 `diySolution` 并按 `FurnitureIndex::solution_comfort`
    （墙纸/地板/carpet[].id/other[].id）重算 `comfort`；同值重复空 delta；
  - `accelerateSolution`（202，body `{slotId,cost}`）：房间不存在/未开工/无配方/配方未知/无人机不足/计划耗尽一律空 delta；
    `cost>0` 时 1 架无人机 = 180 秒 → 进度 `cost × 180 × (1 + buff.speed)`，按 costPoint 折算产出（受 remainSolutionCnt
    限制）；cost 缺省 → 立即完成 1 个方案、无人机消耗 `max(1, ceil(costPoint / (180×(1+speed))))` 并写
    `completeWorkTime=now`。制造结算从 `accrue_manufacture` 拆出 `accrue_manufacture_with(&formula)`，加速路径直接复用；
  - 契约 53 → **58** 端点：`contract-gen` 新增字段类型 `json` / `bool`（`serde_json::Value` / `bool`，accessor
    `json`/`required_json`/`bool`/`required_bool`，其中 `bool` 接受 true/false 与 0/1），生成 5 个 handler / 请求体 /
    `*_body`，客户端服务码覆盖 51 → **56** 个（building 64 个里已实现 46 → **51** 个），`RESPONSE_COUNT` 49 → 54；
  - WAL：新 op `OP_CHANGE_PRESET_NAME=37` … `OP_ACCELERATE_SOLUTION=41`（5 个写端点各一 op，ts=请求 now）；
  - 验证：真实存档（labor 225 / slot_25 制造槽 processPoint 2838.7 / slot_28 宿舍 comfort 5000）——changePresetName
    `presetQueues.slot_25.name="测试一号"`、editLockQueue lockPos → `slot_28.lockQueue=[0,1,3]`、旧形态 `locked=true`、
    未知槽位 202 空 delta；saveDiyPresetSolution `diyPresetSolutions["我的宿舍"]` 清洗掉坐标 `dir`、未知家具空 delta 不落键；
    changeDiySolution slot_28 comfort 5000→**570**（临时探针对拍：壁纸 240 + 地板 240 + 地毯 90）、slot_36 只写方案无 comfort；
    accelerateSolution cost3 → labor 225→**222**、processPoint 2838.7→**3799.9**；无 cost → 14 架无人机、labor→**208**、
    remain 73→72、output 26→27、completeWorkTime=1700000000；cost 9999（不足）与未知房间 202 空 delta；畸形 body 400
    BAD_REQUEST、无 secret 401；kill -9 后用同一 WAL 重启（snapshot_interval_ms=0，只有 WAL）逐值恢复 presetQueues /
    lockQueue / diyPresetSolutions / comfort 570 / labor 208 / remain 72 / output 27 / processPoint 0；
    单次 1-3ms（冻结时钟、进程内分片往返）。

- 第四十一切片：干员特殊化 2 个端点（`dtnext-rules::specialization`，语义对齐 DoctorateTs
  `building/logic/construction.ts` 与 `building/mastery.ts`）：
  - `upgradeSpecialization`（202，body `{charInstId,skillIndex?}` 默认 1 级）：门控顺序为技能已解锁 → `specializeLevel<3`
    → `evolvePhase>=2` → `mainSkillLvl>=7` → 该档位存在 `SpecializeLevelUpData` → `phase>=UnlockCond.Phase`
    → 训练室定位 → 同室他人 `state=1` 拒绝 → 档位 ≤ 房间等级 → 材料足额（按 `LevelUpCost` 扣）→ 武道判定 →
    写 `skill.state=1/completeUpgradeTime=now+LvlUpTime` 与 `trainee{charInstId,state:1,targetSkill,processPoint:0,
    speed:1,maxPoint}`、`trainer.state=1`、`lastUpdateTime`；任何一个门控失败都是 202 + 空 delta（`SpecReject` 只进日志）；
  - `completeUpgradeSpecialization`（202，空 body）：先 `accrue_training` 结算到 now（等价客户端先 sync），再要求
    `trainee.state==2`（未完成/他人训练一律空 delta），结算 `specializeLevel+1;state=0;completeUpgradeTime=-1`，
    trainee/trainer 复位 WAITING(3)、`targetSkill=-1`；武道按本次档位加点（1/2/3 级 +1/+2/+3，上限 3）；
  - 训练进度：`accrue_training` 只推进 TRAINING 里 `state==1` 的槽位（`processPoint += elapsed × speed`），到顶写
    `state=2` 且把 `processPoint` **钉在 maxPoint**（避免 28801/28800 溢出值），已接入 `/building/sync` 的 tick；
  - 武道（`train_spd_bd&reduceTime`）：教官未涣散 + 累计 `buff.reduceTimeBd.cnt` 满 3 + 目标职业匹配
    `buff.targets[0]` + 目标 1 级 → 立即完成并清 `cnt=0/activated=false/reset=true`；默认按时长训练，
    配置 `specialization_time_zero=true` 可即时完成（仅供本地验证；WAL payload 显式记录 `instant`，重放与配置解耦）；
  - 契约 58 → **60** 端点：2 条 `type_source:"internal"`，生成 2 个 handler / 请求体 / `*_body`，客户端服务码覆盖
    56 → **58** 个（building 64 个里已实现 51 → **53** 个），`RESPONSE_COUNT` 54 → 56；
  - WAL：`OP_UPGRADE_SPECIALIZATION=42` / `OP_COMPLETE_UPGRADE_SPECIALIZATION=43`（upgrade 记
    `{charInstId,skillIndex,instant}`，complete 记 `{charInstId,targetSkill}`）；
  - 验证：真实存档（char 253 `char_4087_ines` 精二 7 级技能，训练室 slot_13 教官 129）——instant 路径
    `{"charInstId":253,"skillIndex":2}` 连发三次 → 专一/二/三，`3303` 9999→9991→9979→9964、第二次 `30064` 9995，
    第四次空 delta（MaxLevel），未知 charInstId 空 delta；按时长路径起训 → `state=1,completeUpgradeTime=1700028800`、
    `trainee{maxPoint:28800}`，训练中 complete 空 delta，kill -9 后同一 WAL 重启（snapshot_interval_ms=0）重放 1 条记录，
    `/building/sync`（时钟 +28801s）把 trainee 推到 `state=2` 且 `processPoint=28800`，complete → 专一、trainee/trainer
    复位、材料只在起训时扣一次；武道用构造种子（教官 `char_4121_zuole` 精二 + 近卫 `char_010_chen` inst160）验证
    `cnt 3→0/activated=false/reset=true` 且同请求 `instant=true`；畸形 body 400 BAD_REQUEST、无 secret 401。
- 第四十二切片：社交好友 9 个端点（`dtnext-social` 纯状态机 + `dtnext-rules::social_profile` 名片投影 + reactor
  `crates/dtnext-net/src/social.rs` 的 `SocialStore`）：
  - 跨玩家关系不放进玩家存档：`data/social.json`（`players[uid] = {friends[{uid,alias,create_ts,star}],
    requests[{from,ts}], request_log[{to,ts}]}`），配置项 `social_path` 可改；SocialStore 先改内存再整体落盘
    （`<path>.tmp` + rename），文件损坏 fail-fast 拒绝启动；
  - `sendFriendRequest`（200，body `{friendId}`）校验顺序 自己 → 已是好友 → 已有未处理申请 → 冷却
    （`requestSameFriendCd` = 14400s），成功后对方收件箱 +1、自己 requestLog upsert，并向目标分片发
    `SetPushFlag{hasFriendRequest:1}`（响应 delta 带目标红点）；
  - `processFriendRequest`（200，body `{friendId,action}`）：action=1 双向登记好友并清双方收件箱，返回 `friendNum`；
    本账号收件箱清空时给自己发 `SetPushFlag{hasFriendRequest:0}`（清红点）；
  - `deleteFriend`（200）双向删除并清星标；`setFriendAlias`（200）只改已有好友行（非好友静默忽略）；
  - `setStarFriendList`（200）覆盖式设置星标：仅好友、去重、上限 `maxStarFriendNum` = 5，返回 `newIdList` 实际生效列表；
  - 读端点 `getFriendList` / `getFriendAndRequestSendList` / `getFriendRequestList`（200）按请求 `idList` 逐个取名片
    （`social_profile`：nickName/nickNumber/level/avatar/assistCharList/teamV2/medalBoard/board/infoShare/nameCardStyle…，
    字段缺失给协议默认值），`friendAlias` 返回调用方全部好友备注、`resultIdList` 原样回显；`searchPlayer`（200，
    envelope **plain**）额外给 `friendStatusList`（0 陌生人 / 1 已发送 / 2 好友）；
  - 非驻留账号名片回退种子基线（不物化陌生 uid），模板按分片缓存一次（实测 65ms/次 → p50 0.53ms/次）；
  - 契约 60 → **69** 端点：9 条生成 9 个 handler / 请求体 / `*_body`，客户端服务码覆盖 58 → **67** 个，
    `RESPONSE_COUNT` 56 → 65；
  - WAL：`OP_SET_PUSH_FLAG=44`（payload `{key,value}`，重放逐字写 pushFlags）；好友图本身不写 WAL（SocialStore 自己落盘）；
  - 验证：真实存档 + 内容包 + 冻结时钟（4 个 uid 1001/1002/1003/1004）——申请红点、名片（nickName `1w6qn`、
    assistCharList 3 条）、重复申请 400「请勿重复发送」、接受后 `friendNum=1` 且红点清 0、备注与星标过滤
    （`newIdList` 只 `["1002"]`）、searchPlayer 状态 0/1/2、冷却 400「申请过于频繁」、自己申请 400「不能向自己」、
    畸形 body 400 BAD_REQUEST、无 secret 401、双向删好友；kill -9 后同一 WAL 重启（snapshot_interval_ms=0）→
    accept 1004 时红点 1→0（WAL 重放）+ 好友图跨重启保持；getFriendList 稳态 p50 0.53ms / p95 0.84ms。
- 第四十三切片：留言板 5 个端点（`crates/dtnext-rules/src/meeting_board.rs` + 复用 shard `OP_CLUE=27`）：
  - `getMessageBoardContent`（200，body `{uid?,friendId?}` 但只读自身）：会客室首槽（`MeetingSlotId`=slot_36）
    `messageLeave` 懒初始化为 `{inUse:false,lastVisitTs:0,lastShowTs:0,lastUpdateSpTs:0,sp:{lastWeek,lastWeekSum,thisWeek,thisWeekSum}}`，
    每次读把 `lastShowTs` 推进到 now（整字段读改写，避免 Raw 叶子）；返回 `weeklyVisit=sp.thisWeek`、
    `lastWeekVisit=sp.lastWeekSum`、`lastWeekSpReward=sp.lastWeek`；访客明细（`thisWeekVisitors`/`lastWeekVisitors`/`todayVisit`）
    按 v1 取空值与 0（参考实现存在好友访客渲染，本项目尚未记录访客时间线，已在模块头注释记录差异）；
  - `getOthersMessageBoardContent`（200）：`uid = body.uid ?? body.friendId ?? ""`，空或等于自己 → 空板（`lastShowTs=now`）；
    否则向目标账号分片发 `MessageBoardSnapshot`（驻留玩家直接读其状态，非驻留回退种子模板基线并缓存一次），只读对方
    `messageLeave` 拼同样形状、`lastShowTs` 取对方值，delta 恒空（不写对方状态）；
  - `confirmMessageBoardReward`（200，body 空）：`sp.lastWeek>0` → `status.socialPoint += lastWeek`、`sp.lastWeekSum += lastWeek`、
    `sp.lastWeek=0`、`lastUpdateSpTs=now`，返回 `[{id:"SOCIAL_PT",type:"SOCIAL_PT",count:N}]`；否则返回 `[]` + 空 delta；
  - `startInfoShare`（202，body 空）：`accrue_char_ap` 先结算会客室在岗干员 AP（`lastApAddTime` 必推进），再写首槽
    `infoShare{ts:now, reward:(socialReward.daily+socialReward.search>0 ? 1 : 0)}`；`sendEmoji`（202，body `{friendId,emoji}` 必填）
    纯透传不落状态（空 delta）；
  - 内容包常数：`clue_data.MessageLeaveBoardConstData.VisitorBonus`=30 / `VisitorBonusLimit`=300（本切片只读不改，留给访客累计），
    `building_data.CreditInitiativeLimit`=100 / `CreditGuaranteed`=10 已载入 `MeetingBoardConstants` 供 43b 使用；
  - 契约 69 → **74** 端点：5 条生成 5 个 handler / 请求体 / `*_body`，客户端服务码覆盖 67 → **72** 个（building 53 → 58），
    `RESPONSE_COUNT` 65 → 70；WAL 复用 `OP_CLUE=27`（payload 加 `messageBoardContent` / `confirmBoardReward` / `startInfoShare` 三个 op 名）；
  - 验证：构造种子（真实存档改 `messageLeave.sp={lastWeek:120,lastWeekSum:0,thisWeek:150,thisWeekSum:60}`、`lastShowTs=0`、
    `status.socialPoint=58`）——board 首次 `weeklyVisit=150/lastWeekSpReward=120/lastShowTs=1700000000` 且 delta 写 lastShowTs、
    重复调用空 delta；confirm → reward `count:120`、socialPoint 58→178、`lastWeek→0/lastWeekSum→120`，再 confirm → `[]` 空 delta；
    startInfoShare → 202 写 `infoShare{ts,reward:1}`；others 查 uid 1002 → `weeklyVisit=150/lastShowTs=0`（种子基线）、查空/自己 → 空板；
    sendEmoji → 202 空 delta；畸形 body 400 BAD_REQUEST、无 secret 401；kill -9 后同一 WAL 重启（snapshot_interval_ms=0，6 条记录）→
    `lastWeekVisit=120/lastWeekSpReward=0`、confirm 返回 `[]`、start 空 delta（无二次写入）。
- 第四十四切片：会客室社交读取/访客 5 个端点（building 服务码 **64/64 全部实现**）：
  - `getInfoShareVisitorsNum`（200）返回 `{num}` = 好友数（私服访客 = 好友列表，与 getInfoShareReward 同源）；
  - `getClueFriendList`（200）按好友图逐个取名片，返回 `{result:[{uid,nickName,nickNumber,level}]}`，取不到的好友跳过；
  - `getRecentVisitors`（200）返回 `{visitors:[{uid,nickName,nickNumber,secretary,secretarySkinId,level,ts}]}`
    （ts 用 `status.registerTs`——私服无真实访问时间线，对齐参考实现）；
  - `getInfoShareReward`（200，body 空）在返回 `{list:VisitorInfo[]}`（alias 恒 null、`avatar={type:"ASSISTANT",id:"<secretary>#1"}`）的同时
    推进状态：`accrue_char_ap` → `infoShare{ts:now, reward:(daily+search>0?1:0)}` → 主动信用
    `socialReward.search = min(search + 好友数 × friendSlotInc, creditInitiativeLimit)`（真实存档会客室 3 级
    `FriendSlotInc=35`、上限 100，40 → 75 → 100 封顶）；规则层 `get_info_share_reward` 在
    `crates/dtnext-rules/src/meeting_board.rs`，`meeting_credit_per_visit` 从 `building_data.MeetingData.Phases[level-1]`
    取 `FriendSlotInc`，缺省 `CreditGuaranteed`；
  - `visitBuilding`（202，body `{friendId}` 必填）：只对**真实好友**计次（自访/陌生 uid/空 → 空 delta），
    访问方 `status.socialPoint += visitorBonus`（内容包 `messageLeaveBoardConstData.visitorBonus=30`），
    `status.visitCreditDay/Count/Ids` 服务端扩展字段按自然日重置、每日上限 10 次、同一好友每日只计 1 次
    （`dayKey = floor(now/86400)`，重放用 WAL 记录 ts 保证跨日确定性）；WAL `OP_VISIT_BUILDING=45`
    （payload `{friendId}`），getInfoShareReward 复用 `OP_CLUE=27` 的新 op `infoShareReward{friendCount}`；
  - 契约 74 → **79** 端点（服务码覆盖 72 → **78**，building 58 → **64** 即全部实现；`RESPONSE_COUNT` 70 → 75），
    生成 `{get_clue_friend_list,get_info_share_reward,get_info_share_visitors_num,get_recent_visitors,visit_building}_body`；
  - 验证：真实存档 + 真实内容包 + dev 多 uid（1001 与 1002/1003/1004 建好友）——num=2、线索好友/最近访客/情报分享
    列表字段逐值（nickName `1w6qn`、nickNumber `5561`、level 112、secretary `char_1012_skadi2`、
    registerTs 1588414598、avatar id `char_1012_skadi2#1`）；两次 getInfoShareReward 把 search 推到封顶 100、
    infoShare `{ts:1700000000,reward:1}`，第三次空 delta；访问 1002/1003 → socialPoint 58→88→118、`visitCreditIds` 累积；
    同日重复/陌生 uid/自访 → 空 delta；kill -9 后同一 WAL 重启（9 条记录，无重放告警）→ 重复访问仍空 delta
    （计数与好友列表已重放）、再访问新好友 1004 → socialPoint **148**（证明重放起点正确）、count 3；
    次日（frozen_time +86400）→ `visitCreditDay=19676`、count 重置 1、socialPoint 178；畸形 body 400、无 secret 401。
- 第四十五切片（M2：性能，building/sync tick 深拷贝消除）：实时时钟口径每玩家每秒约 3.5ms 里最大的一块是
  tick 对大分区的整对象深拷贝——`accrue_char_ap` 克隆整个 `building.chars`（真实存档 312 人 / 76,769B，1.2-1.8ms）、
  `accrue_favor` 逐人克隆对象（0.5-1.5ms）、`building::tick` 克隆 `building.rooms`（32,412B，0.3-0.5ms）。
  改为「`object_keys` 取键 + 标量叶子读写」（`crates/dtnext-rules/src/accrue.rs`、`crates/dtnext-shard/src/building.rs`）后
  剖面 tick 2.9-5.6ms → **约 1.5ms**（被动结算 0.5-1.6ms、房间倒计时 0.02-0.115ms）；
  与旧二进制对拍（3 个冻结时刻 × 2 次调用 + 两次 tick 的 WAL 重放）响应逐字段一致；
  冻结门槛不变（46,573 rps、buildingSync p99 3.32ms ≤20ms），实时 1000 req/s 混合负载 buildingSync
  p50 4.59→**3.06ms**、p99 33.44→**22.30ms**（−33%）。
  **踩坑提醒**：`accrue_trading` 把 `next` 整体写回会塌成原始字节叶子，tick 里必须整体克隆这个小对象再读
  `maxPoint/processPoint/speed`，否则落 600s 兜底。
- 第四十六切片：社交剩余 4 个端点（social 服务码 **13/13 全部实现**）：
  - `getSortListInfo`（200）：`type=0` 搜索好友——在已登记账号里按 `nickName`+`nickNumber` 精确匹配，
    每项只回 `uid`+`level`；`type=1` 好友列表——按请求 `sortKeyList` 裁剪名片（`uid` 必带，缺键静默跳过）；
    `type=2` 收件箱待处理申请者的完整名片；空/未知 type → `result:[]`；同时返回调用方 `starFriendList`；
  - `receiveSocialPoint`（200，body 空）：`social.yesterdayReward.canReceive=0` → 空增量；否则
    `point=assistAmount+comfortAmount` 计入 `status.socialPoint` 并清零三项（`reward` 与参考实现一致回 `[]`）；
  - `setAssistCharList`（200）：逐个校验 `assistCharList[].charInstId` 在 `troop.chars` 中存在，否则
    400「未知干员实例: N」（非数组 400）；通过后整体写 `social.assistCharList`；
  - `setCardShowMedal`（200）：`type` 必须 `EMPTY`/`CUSTOM`/`TEMPLATE`（否则 400「未知名片勋章板类型: T」）；
    `TEMPLATE` 按 `templateGroup` 含 `Activity`/`Rogue` 选内容包 `medal_table.MedalTypeData` 的
    `activityMedal`/`rogueMedal`（否则空组），组内找不到 → 400「未知名片勋章模板组: G」；勋章列表取组内
    `MedalId` 并展开 `MedalList[].AdvancedMedal` 进阶章，只保留玩家 `medal.medals` 已拥有的，写
    `social.medalBoard` 整对象；`CUSTOM` 写 `custom` 清模板，`EMPTY` 全清；
  - 规则层新增 `crates/dtnext-rules/src/social_ops.rs`（`set_assist_char_list` / `set_card_show_medal` /
    `receive_social_point`）；WAL 新增 `OP_SET_ASSIST_CHAR_LIST=46` / `OP_SET_CARD_SHOW_MEDAL=47` /
    `OP_RECEIVE_SOCIAL_POINT=48`，重放走同一批 rules 函数；
  - 契约 79 → **83** 端点：4 条生成 4 个 handler / 请求体 / `*_body`，客户端服务码覆盖 78 → **82** 个
    （social 9 → **13/13**），`RESPONSE_COUNT` 75 → 79；
  - 验证：真实存档（种子 `yesterdayReward.canReceive=1`）+ 内容包 + dev 多 uid 1001/1002/1003/1004 ——
    领取 58 → **308** 且二次空增量、助战 2 条与未知干员 400、`TEMPLATE medalGroupRogue02` 13 枚（含进阶
    `medal_rogue_2_115`）逐字段、`CUSTOM`/`EMPTY` 逐字段、未知类型/未知模板组/缺字段 400、好友列表 2 条按
    `["nickName","level"]` 裁剪、待处理申请 1 条、搜索 4 条只回 `uid`+`level`、星标 `["1002"]`；kill -9 后同一
    WAL 重启：`/account/syncData` 复演 socialPoint 308 / yesterdayReward 清零 / assist `[81,138,79]` /
    medalBoard 13 枚，`receiveSocialPoint` 仍空增量，好友图与星标跨重启保持；1002 物化后助战 1 条（懒重放）；
  - 延迟（debug、冻结时钟、单分片、单连接 HttpClient，25 次）：`getSortListInfo` type1 p50 2.8ms / type0 p50 4.7ms、
    `getFriendList` p50 2.5ms、写端点 p50 0.5-1.3ms。
 - 第四十七切片：user 域 8 个端点（user 服务码 1 → **9/23**；只做不依赖 SDK 会话的）：
   - `changeSecretary`（200）：`troop.chars[charInstId]` 存在 → 写 `status.secretary=charId`、
     `status.secretarySkinId=skinId`；不存在静默 no-op（仍 200，空增量）；
   - `changeAvatar`（200）：`display_meta_table.PlayerAvatarData.AvatarList[].AvatarId` 不含 id →
     400「未知头像: <id>」；通过后整体写 `status.avatar={type,id}`（type 不校验）；
   - `changeResume`（200）：`result:0` + 写 `status.resume`；`bindNickName`（200）：`evaluateNickName`
     0 通过 / 1 空或长度 > 16 / 2 含特殊字符 / 3 敏感词（admin、ban、banned、forbidden、root），只有 0
     才写 `status.nickName`；
   - `useRenameCard`（200）：先消耗 1 张改名卡（`check_use_item`，不足 → 400「物品不足：ID信息更新卡」）
     再写昵称，`result:0`；不校验昵称内容（与参考实现一致）；
   - `buyAp`（200）：`(buyApRemainTimes ?? 10) <= 0` → `result:1` 不改状态；否则 -1、扣 `ApBuyCost`
     至纯源石（不足 → 400「至纯源石不足」）、发 `OneDiamondAp`（默认 135）AP；额度跨天重置只在
     本端点按 `lastRefreshTs` 日界惰性触发（每日刷新的其它部分仍留后续）；
   - `exchangeDiamondShard`（200）：count ≤ 0 → 400「非法参数」；`androidDiamond < count` →
     `{result:1,errMsg:…至纯源石不足…}`（不取 delta、不改状态）；否则扣源石、
     `diamondShard += count × DiamondToShdRate`（内容包实测 180）；
   - `useItems`（200）：body `items:[{itemId,instId?,cnt}]`，整批 `check_use_item` 通过后逐项 `use_item`，
     回 `{items:[…], playerDataDelta}`；非数组 / cnt 非整数 >0 → 400（reactor 与 rules 两处同口径校验）；
   - 规则层新增 `crates/dtnext-rules/src/user_profile.rs`；`item.rs` 新增 `check_use_item` / `item_meta` /
     `grant_ap`——物品发放 AP **不再按 maxAp 封顶**（先按 lastApAddTime 自然恢复封顶，再叠加物品量），
     修正真实存档 ap=853 > maxAp=178 时 AP 补给 0 发放的偏差；WAL `OP_CHANGE_SECRETARY=49` …
     `OP_USE_ITEMS=56`，重放走同一批 rules 函数；
   - 契约 83 → **91** 端点（服务码覆盖 82 → **90**，user 1 → 9/23，`RESPONSE_COUNT` 79 → 87）；
   - 验证：真实存档（种子只把 `status.lastRefreshTs` 改 1700000000）+ 内容包 + 单 uid、冻结时钟——
     秘书/皮肤写入、未知 inst 静默、未知头像 400、签名回写、`admin`→3 不写 / 中文昵称→0 写入 / 17 字符→1、
     改名卡 `renamingCard[89].count` 1→0 且二次 400、buyAp 两次 ap 853→988→**1123**（超过 maxAp）且
     钻石 4→3→2、remain 10→9→8、换碎片 count5 余额不足 result 1 / count2 shard 1570→**1930** / count0 400、
     useItems 3003 -2、3303 -1、空数组 200；kill -9 后同一 WAL 重启（`pending_records=31`）逐值复演
     （ap 1123 / 钻石 0 / 碎片 1930 / remain 8 / 昵称 / 头像 / 改名卡计数），重放日志只报原始请求本应失败的
     4 条告警；`buyApRemainTimes=0` 种子下 buyAp 回 `result:1` 且状态不变；
   - 延迟（release、curl 40 次、冻结时钟、单分片）：8 个端点 p50 **0.56-0.77ms**、p95 17-25ms（连接噪声）。
- 第四十八切片：building/sync 单遍装配 + 信赖查找收敛（性能；实时口径 buildingSync p50 **3.06 → 1.66ms**、p99 **22.30 → 17.49ms**）：
  - 剖析（临时 `eprintln!` + `DTNEXT_PROF`，release、实时时钟、1Hz）：tick 0.99-1.56ms（被动 0.8-1.2：AP ~0.3-0.55 + 信赖收集 0.1-0.23 +
    信赖循环 0.13-0.28；贸易 0.14-0.27；房间倒计时 0.02-0.05）、delta 0.63-1.18ms（forced 全量 building 197KB 的多次拷贝）、
    body <50µs、gzip 仅在客户端要求压缩时 0.3-0.5ms；
  - 信赖（`crates/dtnext-rules/src/accrue.rs`）不再为 `building.chars`/`troop.chars`/`troop.charGroup` 各建一个 String HashSet
    （约 930 次分配/哈希），改为新增的 `PlayerState::contains`（`slots::Obj::contains_at` 只查键、不克隆值）逐人做存在性判断；
  - building/sync 新增单遍装配 `PlayerWorker::building_sync_fast`：`PlayerState::append_partition_json` 把完整 building 分区 JSON
    直接写进响应缓冲（新增 `dirty_paths`/`partition_is_whole`/`append_other_dirty_entries` 与 `DeltaNode::encode_entries` 只写条目），
    再拼 `event.building` 与其它脏分区的小路径；其它分区整体替换（whole）或 event 有 building 之外的脏路径时退回通用 forced-delta；
  - 效果（同一 instrumented release、实时 1Hz、14 次）：delta 0.6-1.3ms → **0.28-0.56ms**（快路径全命中），信赖部分再降 0.1-0.2ms；
  - 等价性：`git stash` 构建基线二进制与优化版对拍（同真实存档种子 / 冻结 1700000000 / 9 步请求序列：building/sync×3、
    changeSecretary、useItems、syncData、changeAvatar），响应 JSON 深度相等（含 1,321,300B 的 syncData），0 差异；
  - 负载：实时 `-Mix config/bench-m2-realtime.json -RealTime -Rate 1000`（500 玩家 1Hz）buildingSync p50 3.06→**1.66ms**、
    p99 22.30→**17.49ms**、failed 0；冻结 `-Mix config/bench-m2-mixed.json` **49,843 rps**、buildingSync p99 **2.96ms**、
    syncData p99 **3.26ms**、failed 0。
- 第四十九切片：任务域 6 个端点（mission **6/6**，服务码覆盖 90 → **96/348**）：
  - `confirmMission`/`confirmMissionList`/`autoConfirmMissions`/`confirmMissionGroup`/`confirmMultiGroupMissionList`/
    `exchangeMissionRewards`（契约 91 → **97** 端点，`RESPONSE_COUNT` 87 → 93）；
  - 参考实现 `app/game/modules/mission/logic.ts` 的语义按存档重写：只有「存档里有该 mission + `progress[]` 全部
    `value>=target` + `confirmed` 未置位」才结算（写 `state=3`/`confirmed=1`）；DAILY/WEEKLY 先加 `periodicalPoint`，
    再遍历存档里该类型的周期奖励，只兑换「未领 + 属当前生效奖励组 + 点数够」的项；其它类型直接发任务 `Rewards`；
    任务组要求组内 mission 全部 `state>=3` 才发组奖励并置 `missionGroups[gid]=1`；兑换同理（已领/点数不足/未知 id 空增量）；
  - 新增 `crates/dtnext-rules/src/grant.rs`（奖励发放分派：status 货币、AP_GAMEPLAY 走 `grant_ap`、FURN 写
    `building.furniture[].count`+`solution.furnitureTs`、CHAR_SKIN 写 `skin`、consumable 写 `consumable[id][""].count`、
    其它写 `inventory`；CHAR 需要角色域，本切片 fail-closed 跳过并 warn）与 `crates/dtnext-rules/src/mission.rs`
    （任务表读取 + 结算）；WAL `OP_CONFIRM_MISSION=57` … `OP_EXCHANGE_MISSION_REWARDS=62`（重放用记录 ts 重算奖励组）；
  - 验证（真实存档 + 内容包 + 冻结 1799971200 即 `reward_daily_g_70` 周期内工作日，种子把 `dailyPoint` 置 3、
    `guide_g_1`/`guide_g_3` 置未领）：兑换 `reward_daily_682`（cost 1）→ gold +500、档位 2 / 682=1；重复/未知 id 空增量；
    `daily_5801` 领取 CARD_EXP 2001×3、自动兑换 683（cost 2）→ 档位 1 / 683=1；重复空增量；`confirmMissionList`
    [guide_1,guide_2] → 2001×10 合并、两条 `confirmed=1`；`autoConfirmMissions GUIDE` → 39 类奖励（CARD_EXP ×39、
    GOLD 76000、MATERIAL…），再调空增量；`WEEKLY` → weeklyPoint 19 → **64**（28 条 weekly 任务；401-413 已全领故无发放）；
    `confirmMissionGroup guide_g_1` → `status.gachaTicket` 0→1 + `missionGroups=1`，已领组空增量；
    `confirmMultiGroupMissionList [guide_g_1,guide_g_3]` → 只发 g_3（g_1 已领）gachaTicket 1→2；畸形体 5 种 400、
    无 secret 401；kill -9 后同一 WAL 重启，`/account/syncData` 与重启前**逐字节一致**（gold 5,806,006 / dailyPoint 1 /
    weeklyPoint 64 / confirmed GUIDE 70 + WEEKLY 28 / inventory 2001 2075），重启后重复领取仍空增量；
  - 延迟（release、curl 25 次、冻结时钟、单分片）：confirmMission 1.89ms、confirmMissionList 2.02ms、
    autoConfirmMissions 1.80ms、confirmMissionGroup 1.94ms、confirmMultiGroupMissionList 2.01ms、
    exchangeMissionRewards 1.06ms（p50，含 curl 进程开销 ~1ms；p95 15-20ms 为连接噪声）。
- 第五十切片：charBuild 基础养成 10 端点 + char/changeMarkStar（charBuild **10/24**、char **1/1**，服务码覆盖 96 → **107/348**）：
  - 端点：`setDefaultSkill`（-1 或已解锁技能下标）/`upgradeSkill`（按 `AllSkillLvlup` 从当前档累计材料升主技能等级）/
    `changeCharSkin`（默认皮 `<charId>#1`、精英皮 `<charId>#2` 需 evolvePhase≥2、其余需在 `skin.characterSkins`）/
    `changeCharTemplate`（`CharPatchTable.TmplIds` 校验；首次切模板按基础形态复制 skinId/defaultSkillIndex/skills/
    currentEquip/equip；空串或自身 charId 切回基础形态，本实现写 `currentTmpl=null`，状态层无删键 API）/
    `changeSkinSpState`（皮肤在表即写 `skin.skinSp[skinId]`）/`boostPotential`（潜能道具白名单 + `targetRank.clamp(current+1,
    MaxPotentialLevel)`，扣 1 件）/`setCharVoiceLan`（跳过不存在的实例）/`batchSetCharVoiceLan`（全体 `troop.chars` +
    `status.globalVoiceLan` + `npcAudio.*.npcShowAudioInfoFlag`）/`lockChar`/`sellChar`（2.7 客户端已无 locked 字段、官方已下架
    出售 → 校验实例后空操作）与 `/char/changeMarkStar`（请求键 `set`，兼容别名 `chrIdDict`，按 charId 匹配实例写 starMark）；
  - 新增 `crates/dtnext-rules/src/char_ops.rs`（内容包表读取 + 状态写入；潜能/技能费用累计、皮肤归属、模板白名单校验都在这里）；
    WAL `OP_SET_DEFAULT_SKILL=63` … `OP_CHANGE_MARK_STAR=71`（lock/sell 无写入不记 WAL）；契约 97 → **108** 端点
    （`RESPONSE_COUNT` 93 → 104）；
  - 验证（真实存档种子：inventory 全改 9999 且 `p_char_113_cqbw`×3、删 `tmpl.char_1037_amiya3`；冻结 1700000000、单分片、
    snapshot=0）：默认技能 1（越界 99／未知实例空增量）、主技能 4→5（扣 3302×3 + 30012×5；降级/超上限空增量）、换装
    owned／未持有（`char_002_amiya@test#1`）／跨干员／精英皮 `#2`／未知皮肤、模板创建 `tmpl.char_1037_amiya3` 并切回 null、
    skinSp true、潜能 0→1→5（道具 3→1，满潜空增量）、语音 JP→全体 EN（globalVoiceLan + 5 个 npcAudio）、starMark 3→4
    （set/chrIdDict 两种键名）、lock/sell 空操作、6 种畸形体 400、无 secret 401；kill -9 后同一 WAL 重启
    （`pending_records=27`）逐值复演，且重放后的首个空操作不带旧脏路径；
  - 延迟：纯状态写入，release 口径与第四十七切片同量级（p50 0.56-0.77ms；本切片未单独测 release）。
- 第五十一切片：charBuild 养成进阶 5 端点（charBuild **15/24**，服务码覆盖 107 → **112/348**）：
  - 端点：`upgradeChar`（expMats 按 `item_table.ExpItems[].GainExp` 折算经验；先校验经验卡库存与金币再一次性扣；
    满级也消耗经验卡并清 exp；升级循环用 `gamedata_const.CharacterExpMap[phase][level-1]` 与
    `CharacterUpgradeCostMap[phase][level-1]`，到 `Phases[phase].MaxLevel` clamp）/ `evolveChar`（dest 必须大于当前且
    `Phases[dest]` 存在、当前阶段必须满级、`EvolveCost` + `EvolveGoldCost[rarity][dest-1]` 足额；成功后
    phase=dest、level=1、exp=0、dest≥2 写 `skin=<charId>#2`）/ `evolveCharUseItem`（精英化直升券，要求 phase<2，
    券家族 `VOUCHER_ELITE_II_*` + 尾位稀有度匹配）/ `upgradeCharLevelMaxUseItem`（等级直升券 → 当前阶段满级）
    / `upgradeSpecializedSkillUseItem`（专精直升券 → `specializeLevel=3`、`state=0`、`completeUpgradeTime=-1`，
    要求该技能 `unlock==1`）；升级/精英化后按官方表重建技能解锁状态与模组槽
    （`char-skills.ts` 的 reconcileCharSkills/reconcileCharEquips 语义：技能按 `Skills[].phase` 校正 unlock 并重排、
    校正 defaultSkillIndex；模组补 `{hide,locked,level}`、精二后按 `ShowEvolvePhase` 解锁并把 currentEquip 指向首个已解锁；
    阿米娅整条跳过模组校正）；
  - 新增 `crates/dtnext-rules/src/char_growth.rs`；内容包读取需要嵌套 `List<int>` 支持——`crates/dtnext-data/src/record.rs`
    新增 `int_lists()`（官方 FBO 把 `List<int>` 展开成「只含一个向量字段的子表」，内层表 soffset 为负，vtable 在子表之后）；
    WAL `OP_UPGRADE_CHAR=72` … `OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM=76`；契约 108 → **113** 端点（`RESPONSE_COUNT` 104 → 109）；
  - 验证（真实存档种子：4★ `char_185_frncat` inst 5 与 6★ inst 13，经验卡/材料/三种直升券各 200，gold 5,000,000；
    冻结 1700000000、单分片、snapshot=0）：inst 5 吃 100 张 2003 → level 45（扣金币 19,613、卡剩 100）、满级再喂 1 张
    （卡剩 99、金币不变）、精英化 1（扣 3221×3 + 30052×4 + 30062×4 与金币 15,000，技能 2 解锁）、未满级精英化 2 /
    dest 0 / dest 3 空增量、4★ 精英化券 → 精二 level 1 + `#2` 皮 + 模组槽写入、错稀有度券与已精二空增量、
    6★ 等级直升券 → level 90、错稀有度空增量、专精直升券 skillIndex 2 → spec 3、重复/越界下标空增量、未知实例与非经验卡
    空增量、缺 charInstId / expMats 非数组 / 专精券缺 skillIndex → 400、无 secret → 401；kill -9 后同一 WAL 重启
    （`pending_records=26`、无 replay 告警）`/account/syncData` 与重启前逐字段一致（gold 4,965,387、inst 5 精二 level 1
    皮肤 #2、inst 13 level 90 + 专精 3、卡 99、三张券各 199、精英化材料 197/199/199）；
  - 延迟：纯状态写入，与第四十七/五十切片同量级（release p50 0.5-0.8ms；本切片未单独测 release）。
- 第五十二切片：模组 3 端点（charBuild **18/24**，服务码覆盖 112 → **115/348**）：
  - 端点：`setEquipment`（校验模块 `CharId` 属于该干员/该模板；`templateId` 非空时按基础形态创建模板补丁，
    条目默认 `{hide:1,locked:1,level:1}`，未解锁拒绝；只写 `currentEquip`）/ `unlockEquipment`（条件 =
    `unlockEvolvePhase`/`unlockLevel`/`unlockFavors["1"]` 信赖，`missionList` 非空时要求 `equipment.missions`
    中各任务 `value>=target`；扣 `itemCost[1]` 后 `hide=0,locked=0`，响应带 `result`）/ `upgradeEquipment`（已解锁、
    `targetLevel>当前` 且 `<=maxLevel`、按等级校验 `unlockFavors[targetLevel]`，材料为 `itemCost[old+1..=target]` 逐档累加）；
  - 新增 `crates/dtnext-rules/src/equip.rs`；**模组数据无需扩展 reader**：`ItemCost`（`vec:dict__int__list_clz_Torappu_ItemBundle`）
    与 `UnlockFavors` 被 schema 解析为 `Kind::VecTable`（Key/Value 子表），用 `record.list()` + `.i64("Key")`/`.list("Value")` 即可；
    WAL `OP_SET_EQUIPMENT=77` / `OP_UNLOCK_EQUIPMENT=78` / `OP_UPGRADE_EQUIPMENT=79`；契约 113 → **116** 端点（`RESPONSE_COUNT` 109 → 112）；
  - 验证（真实存档种子：inst 5 `char_185_frncat` 精二 level 60 信赖 5000、inst 7 `char_190_clour` 精二 level 60 信赖 20000；
    模组材料 mod_unlock_token 3 / mod_update_token_1 15 / 31053 4 / 30063 5；frncat 两条模组任务已完成、clour 两条未完成；
    冻结 1700000000、单分片、snapshot=0）：未解锁模块 set/upgrade 空增量、`currentEquip` 001 ⇄ 002 切换各回精确 delta、
    解锁 002（扣 mod_unlock_token 1 + 31053×4 + gold 20,000，`hide=0,locked=0`）、重复解锁空增量、升到 level 2
    （扣 mod_update_token_1 15 + 30063×5 + gold 25,000）、level 3 因信赖 5000 < 10070 空增量、target≤当前 / >max 空增量、
    任务未完成的 clour 模块解锁空增量且材料不动、已解锁免费模块重复解锁空增量、跨干员与未知 equipId 空增量、
    缺 charInstId / 缺 equipId / 缺 targetLevel / targetLevel 非数字 → 400、无 secret → 401；
    kill -9 后同一 WAL 重启（`pending_records=28`、无 replay 告警）gold 5,684,506、mod_unlock_token 1、
    level 2 模块槽与 currentEquip 逐字段一致；
  - 延迟：纯状态写入，与相邻切片同量级（本切片未单独测 release）。
- 第五十三切片：主页/背景/低电量/音效语言/界面配置/在线心跳 10 端点（服务码覆盖 115 → **125/348**）：
  - 端点：`/homeTheme/change`、`/background/setBackground`、`/setting/perf/setLowPower`、`/npcAudio/changeLan`、
    `/charRotation/setCurrent`、`/charRotation/createPreset`、`/charRotation/deletePreset`、`/charRotation/updatePreset`、
    `/online/v1/ping`、`/online/v1/loginout`；
  - 语义按参考实现 `home/home-manager.ts` 与 `character/char-rotation-manager.ts`：背景/主题 id 必须在
    `display_meta_table.homeBackgroundData.homeBgDataList[].bgId` / `themeList[].id`（未知 → 400）；低电量只收 0/1
    （契约 `check{min,max}` 生成 400）；`npcAudio` 未知干员 → 200 `{result:1}` 空增量、语种白名单
    （NONE/JP/CN_MANDARIN/EN/KR/CN_TOPOLECT/LINKAGE/ITA/GER/RUS/FRE/SPA）以外 → 400；`setCurrent` 同步
    `charRotation.current` + `background.selected` + `homeTheme.selected` + `status.secretarySkinId` + `status.secretary`
    （秘书优先 `troop.chars[profileInst].charId`，取不到按 profile 的 `#` 前缀回退）；`createPreset` 取数值最大预设 id +1、
    写默认预设且不动 current、响应回 `instId`（JSON 字符串）；`deletePreset` 不存在也成功；`updatePreset` 未知预设 → 400，
    data 里出现的字段逐个覆盖并同步全局选中项（兼容旧名 `secretarySkinId`/`secretaryCharInstId`）；
    `ping`/`loginout` 是固定 body 的 stub（plain envelope，无 delta）；
  - 状态层：charRotation 没有 remove API，且整对象写回会把分区落成 Raw，因此预设的增删改统一「整分区读 → 改 Map → 整分区写回」；
    其余 selected/secretary 仍写标量叶子；新增规则层 `crates/dtnext-rules/src/home.rs`、`char_rotation.rs`，
    WAL `OP_SET_HOME_THEME=80` … `OP_CHAR_ROTATION_UPDATE_PRESET=87`；契约 116 → **126** 端点（`RESPONSE_COUNT` 112 → 120，
    plain 端点无 layout、响应由 net 手拼）；
  - 验证（真实存档 + 内容包 + 冻结 1700000000 + 单分片 + snapshot=0，51 项断言全绿）：未知主题/背景 400、同值空增量、
    低电量 -1/2 → 400、npcAudio 未知干员 `{result:1}` + 非法语种 400 + 成功写 flag、createPreset 依次回 `"4"`/`"5"` 且默认字段逐值、
    `setCurrent "3"` 五个字段同步、未知预设空增量、updatePreset 未知 400 且局部字段 + background.selected 同步、
    `profileInst:"253"` → `status.secretary=char_4087_ines`、deletePreset 删键/重复删空/删后 setCurrent 空增量、
    ping/loginout 固定 body 逐字节、6 种畸形 400、无 secret 401；kill -9 后同一 WAL 重启
    （`pending_records=28`、仅 4 条原始请求本应失败的 replay 告警）`/account/syncData` 与重启前逐字段一致
    （homeTheme tm_rogue_4、background bg_rhodes_night、lowPower 0、npcFlag EN、current "3"、预设 1/3/4、秘书 char_4087_ines）；
  - 延迟：纯状态写入（release 未单独测；debug + Node fetch p50 0.39-1.21ms，含客户端开销）。
- 第五十四切片：邮件 5 端点（服务码覆盖 125 → **130/348**，mail **5/5**）：
  - 端点：`/mail/getMetaInfoList`、`/mail/listMailBox`、`/mail/receiveMail`、`/mail/receiveAllMail`、
    `/mail/removeAllReceivedMail`；
  - 语义：邮件不走玩家存档，新增独立 crate `crates/dtnext-mail`（`MailState{user[uid]:Vec<MailItem>}`，字段形状对齐
    客户端 `ListMailBoxResponse.MailItem` / `MailMetaInfo`——元信息用 `createTime`、邮件本体用 `createAt`，两边都输出）
    与 reactor 侧 `crates/dtnext-net/src/mail.rs::MailStore`（整份状态 + Mutex，原子 tmp+rename 落盘，路径配置
    `mail_path`，缺省 `data/mails.json`）；配置 `mail_seed_file` 指向种子模板（`{"mails":[...]}`），某账号**首次访问**时
    按模板发种子邮件（createAt=now、receiveAt=-1、expireAt 由 `expireDays` 或绝对 `expireAt` 决定），已存在账号不重复发；
    领取是两阶段：reactor 先标记 receiveAt/state，再向分片发 `MailGrantItems`（新 WAL `OP_GRANT_MAIL_ITEMS=88`，
    payload `{items:[{type,id,count}]}`），由既有 `rules::grant_rewards` 入账（GOLD/DIAMOND/MATERIAL/FURN/CHAR_SKIN/AP 等），
    分片失败或不可达时用 `revert_claim` 把标记复位；过期邮件（`0 < expireAt <= now`）不发放；
    `removeAllReceivedMail` 只删命中邮件且**未领取但仍有附件**的保留；`receiveMail` 的 `type` 同时接受枚举名与序号；
  - 契约 126 → **131** 端点（`RESPONSE_COUNT` 120 → **125**）：`getMetaInfoList` 是 plain 端点（客户端响应类没有
    PlayerDeltaResponse 基类，响应手拼 `{"result":[...]}`），其余 4 个 delta 端点带 `mailList`/`items` JSON 部件；
  - 验证（真实存档 + 内容包 + 冻结 1700000000 + 单分片 + snapshot=0，4 封种子邮件：带附件欢迎信、未领取附件信、
    已过期信、无附件公告，31 项断言全绿）：元信息/邮件列表字段逐值（含 hasItem/state/receiveAt/style）、字符串 type
    领取发 GOLD 1000 + MATERIAL 3003×5 且 delta 精确到 `status.gold`/`inventory["3003"]`、重复领取空增量、数字 type(1)
    领取发 DIAMOND 3、一键领取跳过过期邮件、无附件邮件空增量、一键删除后仅保留「未领取且有附件」的过期邮件、
    syncData 状态核对、缺 mailId / 类型不符 / 无 secret → 400/401；kill -9 后同一 WAL 重启（`pending_records=7`）
    金币/物质/钻石与邮件库状态逐值不变（重放不重复发奖）；
  - 延迟：debug + Node fetch p50 `getMetaInfoList` 1.33ms、`listMailBox` 1.29ms（含客户端开销）。
  - 后续（第一百六十九切片）：邮件库已从 reactor 侧 `data/mails.json` 迁入**玩家所属分片**的 `state.redb` aux 行（`mail:<uid>`，durable 写），上面的 `MailStore`/`mail_path` 只保留为旧文件一次性导入来源。第一百七十切片起种子模板也不再读文件：启动时 `mail_seed_file` 一次性导入配置库 `mail/seed.json`，分片从 `config` 库读。
- 第五十五切片：building/sync tick 常数因子（状态层类型化浮点叶子 + AP/信赖批量遍历；实时口径 buildingSync
  p50 **1.66 → 1.35ms**、p99 **17.49 → 15.02ms**）：
  - 剖析（临时 `eprintln!` + `DTNEXT_PROF`，release、实时时钟、1Hz）：tick 0.6-1.2ms（AP 240-300µs、信赖收集 40µs +
    循环 95µs、labor 8µs）、building 整分区编码 218-430µs、tail（troop 脏路径 delta 约 4KB）70-200µs、
    gzip 370-620µs（客户端要求压缩时，`Compression::fast()` 已是 level 1）；tick 仍是最大项，先做低风险常数因子，
    编码子树缓存留后续；
  - 浮点类型化（`crates/dtnext-state/src/slots.rs`/`lib.rs`）：`Val` 新增 `Float(f64)` 变体——`from_json` 的 `Number`
    分支先试 `as_i64`+规范化，否则 `is_f64()` 落 Float，其余维持 Raw 字节叶子；编码走 `write_f64`
    （`serde_json::to_writer`，与旧 `to_vec(Value::Number)` 逐字节一致）；`get_f64` 改为 `f64_at` 直接取值
    （不再每次构造 `Value` 再解析 JSON），新增 `set_f64`、`Obj::{f64_at,leaf_f64,set_leaf_f64,leaf_str,entries_mut}`，
    `encoded_eq` 增加 Int/Int、Raw/Raw、Float/Float 零分配快路径（Int↔Float 才写临时缓冲）；
  - 批量遍历（`crates/dtnext-state/src/lib.rs`）：`advance_char_ap(ts,max_ap)` 一次遍历 `building.chars` 完成 312 人
    AP 结算（返回值与旧语义一致），`favor_stamp`/`add_favor_point` 取代「逐人克隆对象 → 读改写」；
    `set_value` 抽出 `set_leaf(Val)`、`mark_dirty` 收 `&[&str]` 且整分区脏时零分配；
    `crates/dtnext-shard/src/building.rs` 的 `tick` 把 `mark_partition_whole("building")` 从结尾提到开头，
    tick 内约 800 次逐标量写入不再记录脏路径；
  - 效果：AP 阶段 **240-300 → 71-90µs（约 3.5×）**，tick 里最大的一块削掉约 0.17ms；信赖循环（~95µs）、
    building 编码、tail 与 gzip 未变；
  - 等价性：`git stash` 构建基线二进制与优化版对拍（同真实存档种子 / snapshot=0 / 3 个冻结时刻
    1700000000、1700000007、1700003600 × 8 个响应：building/sync×3、syncData、setDefaultSkill、changeSecretary、
    kill -9 后同一 WAL 重放的 syncData + building/sync），**24/24 逐字节一致**
    （192,499B building/sync、1,321,432B syncData、重放 1,321,413B）；首轮差异是残留 WAL 目录被启动重放污染，
    清理 log 目录后全绿；
  - 负载：实时 `-Mix config/bench-m2-realtime.json -RealTime -Rate 1000`（500 玩家 1Hz）buildingSync
    p50 1.66→**1.35ms**、p99 17.49→**15.02ms**、syncData p99 19.65ms、syncStatus p99 11.91ms、failed 0；
    冻结 `-Mix config/bench-m2-mixed.json` **49,843 → 52,765 rps**、buildingSync p99 **2.69ms**、
    syncData p99 **3.05ms**、failed 0。
- 第五十六切片：gzip 后端换成 zlib-rs（压缩耗时约 −37%，压缩后字节 +5.7%）：
  - gzip 由 `flate2` 默认的 miniz_oxide 后端换成纯 Rust 的 **zlib-rs**
    （`flate2 = { version = "1", features = ["zlib-rs"] }`），压缩级别仍是 `Compression::fast()`（level 1）；
  - `crates/dtnext-shard/src/lib.rs::gzip_compress` 的输出缓冲容量从 `input/8 + 32` 改成 `input/6 + 64`
    （实测压缩比约 1:6.4，原容量会触发一次输出扩容拷贝）；
  - 隔离探针（190,949B 的 building/sync body，release）：miniz_oxide L1 **314.7µs / 27,891B** →
    zlib-rs L1 **166.3µs / 29,496B**（≈1.9×，字节 +5.7%）；zlib-rs 级别扫描 L2 278.2µs/24,587B、
    L3 406.9µs/22,908B（要更小体积可切 L2，代价约 +110µs）；
  - 服务内实测（instrumented release、17 次采样含 1.3MB syncData）：gzip 阶段
    **p50 408.6 → 260.4µs、min 298.6 → 202.0µs**（约 1.5×）；
  - 兼容性验证（真实存档 + 内容包 + 冻结 1700000000，raw HTTP 关闭客户端自动解压）：`/building/sync`
    identity 192,499B vs gzip 29,652B、`/account/syncData` 1,321,432B vs 231,925B，Node zlib `gunzip` 解压后
    与 identity **逐字节一致**、body 合法 JSON、`Content-Encoding: gzip` 正确；
    本机 p50 buildingSync identity 0.41ms vs gzip 0.24ms、syncData 2.36 vs 0.71ms；
  - 负载（bench 客户端本身带 `Accept-Encoding: gzip`）：实时 500 玩家 1Hz buildingSync p50 1.35→**1.217ms**、
    p99 15.02→**14.94ms**、failed 0；冻结混合 **52,765 → 56,641 rps**、buildingSync p99 **2.65ms**、
    syncData p99 **3.03ms**、failed 0。
- 第五十七切片：任务域 9 个端点（quest **9/13**，服务码覆盖 130 → **139/348**）：
  - 端点：`/quest/squadFormation`、`/quest/changeSquadName`（编队槽位归一化/改名）、`/quest/getAssistList`（好友助战干员按职业过滤）、
    `/quest/unlockStageFog`（参考实现即 no-op，回空增量）、`/quest/unlockHideStage`（StageTable 存在性校验 + `dungeon.hideStages[id].unlock=1`）、
    `/quest/finishStoryStage`（首通置 state=3 + `SixStarDisplayRewardList` 发奖，缺字段回退 DIAMOND 4002×1）、
    `/quest/getCowLevelReward`（`S_extraInfo[0].Rewards`，物品类型按 ItemTable 权威、任一缺定义整批拒发）、
    `/quest/getMainlineRecordRewards`（zone_table 节点：bind 关卡全部 state≥1 且至少一条在请求集合才发 `RecordReward` 并写 `mainline.record`）、
    `/quest/getMainlineCache`（发 `mainline.cache` 后清空）；
  - 规则层新增 `crates/dtnext-rules/src/quest.rs`（编队/关卡存在性/剧情首通/牛关/主线节点/缓存 6 组语义，全部读内容包表：
    `stage_table.Stages`、`zone_table.ZoneRecordGroupedData`、`item_table.Items`、`character_table.Characters` 职业）；
  - shard 新增只读 `ShardRequest::QuestCharProfessions`（getAssistList 按 charId 查职业）与 WAL `OP_SQUAD_FORMATION=89` …
    `OP_GET_MAINLINE_RECORD_REWARDS=95` 七个可重放 op；reactor 侧 `getAssistList` 先好友、再其它已登记账号、最后自己，
    候选上限 20、charId 去重、最多 6 条，条目含 `assistSlotIndex/powerScore=200/aliasName/isFriend`；
  - 契约 131 → **140** 端点（9 条 `type_source:"internal"`），生成 9 个 handler / 请求体 / `*_body`，
    `RESPONSE_COUNT` 124 → **133**；`contract-gen --check` 一致；
  - 真实存档验证 56 项全绿（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000 + dev 多 uid 1/1002/1003）：
    编队归一化与两类 400、隐藏关解锁/重复空增量/未知关卡 400、剧情首通钻石入账与幂等、牛关 rewardTs=1700000000、
    主线节点 `main_10_note_6=1` 与幂等、缓存两条（2003 CARD_EXP×3 + 30011 类型回退）并清空、助战列表
    SUPPORT 2 条 / CASTER 1 条 / 未知职业 0 条（含备注名与槽位）、8 个畸形体 400、无 secret 401；
  - kill -9 后同 WAL 重启（`pending_records=28`，仅 5 条原始请求本应失败的 replay 告警）：
    `/account/syncData` **1,319,308B 逐字节一致**，重复调用全部空增量；
  - 端点延迟（release + Node fetch，25 次 p50/p95）：编队 0.94/1.55、改名 0.76/0.97、助战 3.96/4.71（3 张名片 + 职业查询）、
    迷雾 0.39/0.58、隐藏关 0.63/0.92、剧情 0.63/0.85、牛关 0.64/0.98、主线节点 0.82/1.06、缓存 0.57/0.76 ms；
  - **踩坑**：新关卡用 `set_value(Value::Object)` 写入会落成 Raw 字节叶子（状态层只对整数保留类型化槽），
    第二次首通读取 `dungeon.stages[id].state` 报 `hits a non-object`；改为逐叶子 `set_i64` 后修复。
- 第五十八切片：保险库 / 勋章 / 名片 / 签到 / 团队收集 10 个端点（reslock **4/4**、medal **2/2**、businessCard **2/2**、user **11/23**，服务码覆盖 139 → **149/348**）：
  - 端点：`/reslock/lockInventory`、`/reslock/unlockInventory`、`/reslock/lockConsumable`、`/reslock/unlockConsumable`；
    `/medal/rewardMedal`、`/medal/setCustomData`；`/businessCard/editNameCard`、`/businessCard/getOtherPlayerNameCard`；
    `/user/checkIn`、`/user/receiveTeamCollectionReward`；
  - 规则层新增 4 个模块：`crates/dtnext-rules/src/reslock.rs`（`item_table.Items.CanReslock` 资格校验、inventory 与
    `consumable[item][inst].count` 双侧移入/移出，计数归零保留条目）、`medal.rs`（获得/已领/完成（`fts>0` 或
    `val[0][0]>=val[0][1]`）/奖励组四重判定，领取写 `rts=now`；自定义布局归一化为 `{layout:[{id,pos:[number...]}]}`，
    index 1..999）、`business_card.rs`（`display_meta_table.NameCardV2Data` 的 SkinData / RemovableModuleData ∪
    FixedModuleData 白名单，flag 1/2/4 分别写 componentOrder / skin.selected / misc，非对应模式显式 null 不写）、
    `checkin.rs`（签到组按 `SignStartTime/SignEndTime` 命中、惰性日/月重置 + 月卡窗口追发；团队收集按
    `handbook_info_table.TeamMissionList` 的势力与门槛检查 `troop.chars` 按 charId 去重的最大信赖合计）；
  - **惰性刷新设计**：参考实现靠 `refresh:daily` 事件总线重置签到，本项目无事件系统，改为请求时按
    `checkInRefreshDay`（day key = `(now+4*3600)/86400`，即官方 UTC+8 04:00 日界）触发：首次只记日期，
    换日且 `canCheckIn != 1` 时置 1 且 `checkInRewardIndex += 1`（客户端对多出的字段忽略）；
  - shard 新增 WAL `OP_RESLOCK=96`、`OP_MEDAL_REWARD=97`、`OP_MEDAL_SET_CUSTOM=98`、`OP_EDIT_NAME_CARD=99`、
    `OP_CHECK_IN=100`、`OP_TEAM_COLLECTION_REWARD=101`；`net` 层不依赖 `dtnext-rules`，`ReslockKind` 由
    `dtnext-shard` re-export；`getOtherPlayerNameCard` 复用社交名片缓存（uid 1002 走分片模板）；
  - 契约 140 → **150** 端点（10 条 `type_source:"internal"`），生成 10 个 handler / 请求体 / `*_body`，
    `RESPONSE_COUNT` 133 → **143**；`contract-gen --check` 一致；
  - 真实存档验证 57 项全绿（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000）：保险库两侧移入/移出、余额不足与
    不可存入/未知物品 400；勋章可领发 `voucher_recruitR5_pick2`（type 28 = VOUCHER_PICK 落 `consumable`）并写
    `rts=1700000000`、重复/未完成/未知勋章/未知组空增量；`setCustomData` 缺省 index=1、字符串布局解析、`index 0` 400；
    名片皮肤/组件/杂项写入与未知 id 400、flag 0 与非对应模式空增量；签到首档 `4001`（GOLD）×2000 入账、
    `canCheckIn 0`、历史长度 1、重复空增量；团队收集发 `furni_team001_odaA4_boardGameTable_01` 并标记、重复/未知空增量；
    畸形体 400、无 secret 401；
  - kill -9 后同 WAL 重启（`pending_records=47`，仅 4 条原始请求本应失败的 replay 告警）：14 项重放断言全绿，
    重复调用仍空增量；再把 `frozen_time` 推到次日重启（复用同一 WAL），惰性日重置让签到可领第 2 档
    （`2001` CARD_EXP ×10、index 1、历史 2、`checkInRefreshDay` 19676 → 19677）10 项全绿；
  - 团队收集「信赖不足」边界用临时规则层探针验证：单一 action4 干员信赖 399 → 空增量且不落标记，400 → 发家具并标记；
  - 端点延迟（release + Node fetch，30 次 p50/p95）：保险库 0.72/1.25 与 0.60/0.77、勋章领取 0.50/0.86、
    自定义布局 0.54/1.04、名片编辑 0.46/0.70、看他人名片 0.37/0.52、签到 0.53/1.15、团队收集 0.47/0.75 ms。
- 第五十九切片：剧情回顾 5 端点 + 剧情推进 1 端点（storyreview **5/5**、story **1/1**，服务码覆盖 149 → **155/348**）：
  - 端点：`/storyreview/markStoryAcceKnown`、`/storyreview/readStory`、`/storyreview/unlockStoryByCoin`、
    `/storyreview/rewardGroup`、`/storyreview/trailReward`、`/story/finishStory`；
  - 规则层新增 `crates/dtnext-rules/src/story_review.rs`：组 key 推导与参考实现 `_groupKeyOf` 同口径（storyId 本身是组 key →
    最长 `groupKey_` 前缀 → 首段兜底，`min` 补成 `mini`）；`readStory` 命中组内 story 后 `rc += 1` 并回 readCount；
    `unlockStoryByCoin` 推入 `{id,uts,rc:0}` 并扣 1 个 `STORY_REVIEW_COIN`（余额不足 400「事相碎片不足」）；
    `rewardGroup` 以 `rts > 0` 判已领（参考实现 JS 的 `if (group.rts)` 把 `-1` 当真值当已领，属真值判断 bug，
    这里按「时间戳为正 = 已领取」的意图实现），领取写 `rts=now` 并发放 `story_review_table.StoryReviews[groupId].Rewards`；
    `trailReward` 从 `story_review_meta_table` 的 `MiniActTrialData.MiniActTrialDataMap[groupId].RewardList` 按请求 id
    过滤未领项、发放并登记 `trailRewards`；`finishStory` 校验 `story_table.Stories` 后写 `status.flags[storyId]=1`；
  - shard 新增 6 个可重放 WAL op：`OP_STORY_REVIEW_MARK_ACCE_KNOWN=102`、`OP_STORY_REVIEW_READ=103`、
    `OP_STORY_REVIEW_UNLOCK_BY_COIN=104`、`OP_STORY_REVIEW_REWARD_GROUP=105`、`OP_STORY_REVIEW_TRAIL_REWARD=106`、
    `OP_FINISH_STORY=107`；net 6 个 handler 直连分片；响应体带 `readCount` / `unlockTs` / `items` 三形状；
  - 契约 150 → **156** 端点（6 条 `type_source:"internal"`），生成 6 个 handler / 请求体 / `*_body`，
    `RESPONSE_COUNT` 143 → **149**；`contract-gen --check` 一致；
  - 真实存档验证 59 项全绿（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000；种子把 `STORY_REVIEW_COIN` 设为 3、
    `knownStoryAcceleration` 清 0）：加速标记写入与幂等；readStory rc 0→1→2 与未知 story 空增量；
    用 `act13mini_level_act13mini_st01` 解锁 → `unlockTs=1700000000` + 碎片 3→2，重复解锁不扣费、未知组不写；
    `rewardGroup act13mini`（rts=-1）发 GOLD×5000 + CARD_EXP×5 + MATERIAL×2 且 `rts=1700000000`，重复空增量、未知组空；
    `trailReward act16mini` 发 CHAR_SKIN + FURN 并登记 2 个 trialRewardId，重复空增量、未知组空；
    `finishStory` 未读剧情写 flags=1、重复空增量、未知剧情 400；10 种畸形体 400、无 secret 401；
  - kill -9 后同 WAL 重启（`pending_records=22`，仅 1 条原始请求本应失败的 replay 告警）：17 项重放断言全绿
    （碎片 2、rc 2、act13mini rts/story、act16mini trailRewards、flags、gold +5000 / CARD_EXP +5 / MATERIAL +2、
    家具 count 1），重复调用全部空增量；
  - 端点延迟（release + Node fetch，40 次 p50/p95）：加速标记 1.15/2.79、阅读 1.41/1.78、碎片解锁 1.00/1.35、
    组奖励 0.95/1.18、试玩奖励 0.95/1.31、完成剧情 0.63/0.93 ms；
  - **踩坑**：① 状态层把非整数 JSON 落成 Raw 叶子，回顾组对象与 `status.flags` 都必须「整对象读 → 改 → 整路径写回」，
    子路径写会 `hits a non-object`；② 生成物里的响应体函数带端点前缀（`storyreview_read_story_body` /
    `story_finish_story_body`），按 `read_story_body` 直写会 E0425。
- 第六十切片：charBuild 收尾 4 端点（异格干员任务奖励、干员密录解锁、charBuild 侧专精别名），charBuild **22/24**、服务码覆盖 155 → **159/348**：
  - 端点：`/charBuild/getSpCharMissionReward`、`/charBuild/addonStory/unlock`、`/charBuild/upgradeSpecialization`、
    `/charBuild/completeUpgradeSpecialization`（后两个是 `/building/upgradeSpecialization|completeUpgradeSpecialization` 的同语义别名，
    只是服务码不同：`UPGRADE_SPECIALIZATION` / `CONFIRM_SPECIALIZATION`；net 直接复用既有 `ShardRequest::UpgradeSpecialization` /
    `CompleteUpgradeSpecialization`，不新增 WAL）；
  - 规则层新增 `crates/dtnext-rules/src/sp_char.rs`：`get_sp_char_mission_reward` 从 `char_meta_table.SpCharMissions`（两层 `vec<{Key,Value}>`）
    定位任务，校验「不存在 / 已领（`troop.charMission[...]=2`）/ `EVOLVE_PHASE` 条件的精英化与等级」后写标记并走 `grant_rewards`；
    `addon_story_unlock` 以 `handbook_info_table.HandbookDict[charId].HandbookAvgList` 校验密录归属，再校验持有、`AWAKE`（精英化 + 等级）、
    `FAVOR`（显示信赖经 `favor_table.FavorFrames` 换算成内部 `favorPoint`，缺表按 `ceil(favor/200*MaxFavor)`），通过后写
    `troop.addon[charId].story[storyId] = {fts,rts}` 并把 `medal_table.MedalList` 里 `Template=CharStoryUnlock` 且 `UnlockParam` 命中
    char/story 的勋章写进 `medal.medals`（`rts=-1`），响应回 `pushMessage[{path:"medalFinish",payload:{idList}}]`；
  - WAL 新增 `OP_SP_CHAR_MISSION_REWARD=108`、`OP_ADDON_STORY_UNLOCK=109`（payload `{charId,missionId}` / `{charId,storyId}`）；
    shard 各 1 个 `ShardRequest` 变体 + worker + 响应方法 + `apply_record` 重放分支；
  - 契约 156 → **160** 端点（4 条 `type_source:"internal"`），`RESPONSE_COUNT` 149 → **153**；`contract-gen --check` 一致；
  - 真实存档验证 37 项全绿（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000；种子把 `char_1011_lava2` 的 `evolvePhase` 置 2、
    `char_211_adnach` 的 `favorPoint` 置 0 以覆盖条件边）：`char_121_lava/mission_1` 发 CARD_EXP×60 + GOLD×25000、
    `char_1011_lava2/mission_1` 发 4 件材料 + CARD_EXP×80 + GOLD×80000、`char_1027_greyy2/mission_0` 精英化条件通过；
    重复领 / 已领 / 未知任务 / 精英化不足 400；`char_122_beagle/story_beagle_set_1` 解锁写 addon + 勋章 + pushMessage，
    重复解锁空增量；未知密录 / 未持有干员 / 精英化不足 / 信赖不足 400；charBuild 专精别名即时专一 + 无训练完成空增量 + 已满级空增量；
    畸形体 400、无 secret 401；
  - kill -9 后同 WAL 重启（`pending_records=17`，7 条原始请求本应失败的 replay 告警）：18 项重放断言全绿（三处 `troop.charMission` 标记、
    `troop.addon` 密录、勋章、`troop.chars.253.skills[2].specializeLevel=1`、gold 5,864,506、inventory 2002/2003/30093），重复调用仍空增量；
  - 端点延迟（release + Node fetch，40 次 p50/p95）：异格任务 0.64/1.33、密录解锁 0.97/1.47、专精升级 0.69/0.94、专精完成 0.62/0.86 ms；
  - **踩坑**：① `troop.charMission` 与 `troop.addon` 都是 **troop 下的全局 map（按 charId 键）**，不是干员实例对象里的字段，
    重放断言按实例路径读会全空；② 密录 `UnlockParam` 是 `vec<clz_Torappu_HandbookUnlockParam>`，字段是字符串
    `UnlockType/UnlockParam1/UnlockParam2/UnlockParam3`（`enum__Torappu_DataUnlockType`：AWAKE=1、FAVOR=2）；
    ③ `SpCharMissionData.Param` 是 `vec<string>`（`List::str(i)` 逐项读，按 `i64("Value")` 读会全空）。
- 第六十一切片：公开招募 7 端点 + 干员获取核心，gacha **7/12**、服务码覆盖 159 → **166/348**：
  - 端点：`/gacha/syncNormalGacha`、`/gacha/finishNormalGacha`、`/gacha/normalGacha`、`/gacha/boostNormalGacha`、
    `/gacha/cancelNormalGacha`、`/gacha/buyRecruitSlot`、`/gacha/refreshTags`；
  - 新 `crates/dtnext-rules/src/char_grant.rs`：`grant_char` 复用 `char_growth.rs` 的 `reconcile_skills`/`reconcile_equips`（改为 `pub(crate)`），
    新干员逐标量建 `troop.chars[instId]` 骨架 → 技能/模组归一化 → `curCharInstId+=1`，发 4004 高级凭证；重复干员累加 `dexNav` 计数、
    发潜能道具、未满潜写 `potentialRank+1` 并回 `potent{delta,now}`，按稀有度发高级/资质凭证（重复 7 次以上 ×1.5）；
  - 新 `crates/dtnext-rules/src/recruit.rs`：`RecruitData`（`OnceLock` 缓存 tag 表、可招募干员与稀有度池）+ splitmix64 `Rng`；
    `refresh_tags` 按官方稀有度权重抽 10 组取并集再采样 5 个，`generate_valid_tags` 按 `RecruitRarityTable`（540 分钟保底 2-4 星、
    `SpecialTagRarityTable` 11/14 覆盖 6/5 星）筛候选、按命中词条数降序，无匹配时放宽一档按 `[5,15,77,2,1]` 加权；
    `selectTags.pick` 回写「结果干员不具备的词条」，`finish` 复用 `cancel` 重置槽位；
  - **随机性与重放**：所有随机结果（标签列表 / 出干员 charId + filterTags / 人脉剩余次数）都写进 WAL payload，重放直接套用记录值，
    因此 kill -9 重放不会重新抽卡；
  - WAL 新增 `OP_RECRUIT_SYNC=110` … `OP_RECRUIT_REFRESH_TAGS=116`（7 个），shard 7 个 `ShardRequest` 变体 + worker + 响应方法 + 重放分支；
    `finishNormalGacha` 的响应在 shard 内用 `granted_items_json` 拼 `charGet{charInstId,charId,isNew,itemGet,potent?}`；
  - 契约 160 → **167** 端点（7 条 `type_source:"internal"`），`RESPONSE_COUNT` 153 → **160**；`contract-gen --check` 一致；
  - 真实存档验证（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000）：主套件 44 项全绿（sync 把 4 槽从进行中推到可领取、cancel 刷新标签、
    buyRecruitSlot 建第 5 槽与「未知招募位」400、normalGacha 扣招聘许可 112→111、boost 扣加急许可 639→638、finish 出重复干员并累加 dex/潜能、
    未开始与未完成 finish 400、refreshTags 把 HIRE 房间人脉 2→1→0 后不再扣）；新干员路径 12 项全绿（删掉 111 个 2-4 星干员的 dexNav 后
    finish 出 `isNew:true`、instId 318、`curCharInstId` 318→319、高级凭证 161→162、新干员全部默认字段与技能/模组归一化）；
  - kill -9 后同 WAL 重启：主场景 `pending_records=19`、重放 11 项全绿；新干员场景 `pending_records=5`、重放 5 项全绿（槽位状态、券数量、
    `curCharInstId`、roster、dex 与两处 `dexNav` 条目逐值一致）；
  - 端点延迟（release + Node fetch，30 次 p50/p95）：sync 0.69/1.90、cancel 0.59/1.05、buy 0.60/0.75、refresh 0.58/0.89、
    normal 0.58/0.86、boost 0.59/1.09、finish 0.40/0.71 ms；
  - **踩坑**：① `GachaTable.RecruitDetail` 里是**客户端本地化名**（中文），机器人/联动干员才是英文名，只按 `Appellation` 匹配会让
    可招募池只剩 7 人、稀有度池几乎为空（表现为 `refreshTags`/`cancel` 的标签偶发空数组），必须同时接受 `Name` 与 `Appellation`；
    ② 新干员的 `dexNav.character[charId].count` 参考实现是「先写 0 再自增」，落库是 1，写 0 会让首次新干员计数错误；
    ③ 招募槽位必须逐字段写（`state=2` 等），整槽写对象会变成 Raw 叶子、后续路径写报 `hits a non-object`；
    ④ `RecruitDetail` 里段内换行是字面反斜杠加 n 两个字符，解析前要还原成真换行。
- 第六十二切片：回溯域 3 端点，retro **3/3**、服务码覆盖 166 → **169/348**：
  - 端点：`/retro/unlockRetroBlock`、`/retro/getRetroTrailReward`、`/retro/getRetroPassReward`；
  - 新 `crates/dtnext-rules/src/retro.rs`：`unlock_retro_block` 读 `retro_table` 根记录 `RetroUnlockCost`（缺表回退 1），
    校验「块存在 / 未开放 / 结晶足够」后扣 `retro.coin` 并置 `block.locked=0/open=1`，失败回 `result:1` 且不写档；
    `retro_trail_reward` 从 `RetroTrailList[retroId].TrailRewardList` 找 `TrailRewardId`，用 `StageList` 各关
    `dungeon.stages[stageId].state` 求和（单关封顶 3）校验 `StarCount` 门槛，`retro.trail[retroId][rewardId]` 记已领，
    奖励走 `grant_reward`；`retro_pass_reward` 是占位（官方内容包没有 `retroData.rewards` 数据源，恒回空列表）；
  - WAL 新增 `OP_RETRO_UNLOCK_BLOCK=117`、`OP_RETRO_TRAIL_REWARD=118`（payload `{retroId}` / `{retroId,rewardId}`），
    shard 2 个 `ShardRequest` 变体 + worker + 响应方法 + 重放分支；`items` 用 `ShardWorker::granted_items_json` 拼；
  - 契约 167 → **170** 端点（3 条 `type_source:"internal"`），`RESPONSE_COUNT` 160 → **163**；`contract-gen --check` 一致；
  - 真实存档验证（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000；种子把 3 个不在存档里的回溯块置 `locked=1/open=0`）：
    24 项全绿——解锁两个块把 `retro.coin` 2→1→0 且块 `open=1`、第三块结晶不足 `result:1` 空增量、已解锁/未知块 `result:1`；
    轨迹奖励`trailReward_sidestory_14_4` 发家具（`building.furniture.count` +1）、`trailReward_sidestory_2_7` 发皮肤
    （`skin.skinTs=1700000000`）、重复领取空增量、星级不足（48 > 45）与未知奖励空增量；通行证奖励回空 `items`；畸形体 400、无 secret 401；
  - kill -9 后同 WAL 重启（`pending_records=12`）：11 项重放断言全绿（coin 0、两个块已开、第三块仍锁、两条 trail 标记、家具计数、skinTs），
    重复解锁/领取仍 `result:1`/空增量；
  - 端点延迟（release + Node fetch，40 次 p50/p95，热进程）：解锁 1.00/3.94、轨迹奖励 0.70/0.97、通行证奖励 0.38/0.91 ms
    （冷进程首个解锁请求含玩家物化，偶发 ~120ms，属既有首请求成本）；
  - **已知缺口**：① 每周事相结晶补充（`supplement` 的周重置与登录补发）属状态刷新/签到链路，本切片未接；
    ② 通行证奖励的数据源是参考仓库手工维护的 `retroData.rewards`，官方内容包没有，故恒空；
    ③ `CHAR` 类型奖励当时仍被 `grant.rs` 跳过（**第六十三切片已补齐**：接入 `grant_char` 后能入队并记已领）。
- 第六十三切片：CHAR 奖励接入发放管道（任务 / 邮件 / 回溯轨迹发干员），契约保持 **170** 端点、服务码覆盖保持 **169/348**：
  - 动机：`grant.rs` 之前对 `CHAR` fail-closed 跳过（记 warn、客户端不回条目），使回溯轨迹里 30 个干员奖励、任务与邮件中的干员奖励永远发不出去；
  - 实现：`grant_reward` / `grant_rewards` 增加 `package: Option<&Package>` 参数（规则层 17 处调用点逐一透传；`char_grant::push_grant` 同步透传），
    `CHAR` 分支改为调用 `char_grant::grant_char(state, package, now, id, "NORMAL")`——新干员建档 + 高级凭证，重复干员发潜能道具并累加
    `dexNav.character[charId].count`；数量按 `count.clamp(1, 8)` 循环；缺内容包时仍 fail-closed 返回 false（不写已领标记）；
  - 连锁修复：`retro_trail_reward` 现在能把干员奖励记为已领并真正入队；任务领取、邮件附件、剧情回顾 / 勋章 / 签到 / 主线奖励里的 `CHAR` 全部走同一管道；
  - shard：既有重放分支改传包引用（`OP_GRANT_MAIL_ITEMS` 用 `package.map(|value| &**value)`、`mail_grant_items_response` 用 `self.package.as_deref()`）；
  - 真实存档验证（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000，4 个场景 35 项断言全绿）：
    ① 回溯轨迹领重复干员（`char_220_grani` 已满潜）→ `items` 回 `CHAR`、`dexNav.character.count` 1→2、潜能道具 `p_char_220_grani` +1、
    `status.hggShard` +5（Rarity 4 档）、`potentialRank` 保持 5、`retro.trail` 已领标记写入，重复领取空 `items`；
    ② 种子删掉 `dexNav.character.char_220_grani` 与 `troop.chars["96"]` 后领同一奖励 → 走新干员路径：建档 `{charInstId:318,count:1}`、
    `troop.chars[318]` 为 1 级 / 精 0 / 潜 0 / 默认皮 / 仅首技能解锁、`troop.curCharInstId` 318→319、`status.hggShard` +1；
    ③ 任务 `act4mainssPermanent_5`（奖励 CHAR `char_4226_veen`，任务表层是唯一带干员奖励的任务）→ `confirmMission` 入队并置 `confirmed=1`；
    ④ 邮件种子模板带 `CHAR` 附件 → `receiveMail` 入队、重复领取空 `items`；
  - kill -9 后同 WAL 重启：场景① `pending_records=5`、场景③ `pending_records=4`，重放不重复发干员（计数 / 凭证 / 已领标记不变），
    重复领取与重复确认均空增量；`cargo build --workspace --all-targets` 0 warning。
- 第六十四切片：剿灭作战 campaignV2 3 端点（battleSweep / getBreakReward / getExMissionReward，campaignV2 **3/5**），契约 170 → **173** 端点、服务码覆盖 169 → **172/348**：
  - 选型：campaignV2 5 个服务码里做 3 个非战斗端点，battleStart/battleFinish 依赖战斗内核仍留后；官方 `campaign_table` 齐备
    （Campaigns 37 / CampaignMissions 4 / CampaignGroups 21 / CampaignRegions 37 / CampaignZones 16 / StageIndexInZoneMap 23），
    没有手工数据依赖——这与 crisis 符文点位、gacha 抽卡详情（`gacha_detail_table.json`，第七十二切片已接入）、depot（voucher.json）不同；
  - 每周合成玉：上限取存档 `campaignsV2.campaignTotalFee`（缺省 1800），每击杀 1 或每档 `BreakFeeAdd` 计 1 颗合成玉
    （`4003` `DIAMOND_SHD`）；周界按「UTC+8 每周一 04:00」用 `(days+3).div_euclid(7)`（`days=(ts+14400).div_euclid(86400)`）比较，
    跨周读取按 0 计，首次写入时把 `campaignCurrentFee` 清零并刷新 `lastRefreshTs`；
  - `/campaignV2/getBreakReward`：`campaign_table.Campaigns[stageId].BreakLadders`（camp_01/02/03 各 8 档，killCnt 100/200/250/300/325/350/375/400；
    camp_02 每档 `BreakFeeAdd=50`、camp_03 交替 25）逐档判定 `maxKills >= killCnt`，`rewardStatus[index]=1` 幂等，
    `indexList` 为空表示一键领取全部达标档，回 `{feeAdd, items}`，累计 fee 按本周剩余额度封顶；
  - `/campaignV2/getExMissionReward`：4 条 `exterminateActivity_1..4`（`Param[0]`=200/300/350/400、`BreakFeeAdd=25`），
    `missions[id]` 0→1→2 状态机；因未接 battleFinish，领取前按「所有委托里的最大 `maxKills`」惰性刷新 0→1，回 `{feeAdd}`；
  - `/campaignV2/battleSweep`：代理指挥卡（`EXTERMINATION_AGENT` 消耗品实例）+ 理智（camp_01 20 AP、camp_02/03 25 AP）+ `maxKills>0`
    三重前提，全部通过才扣 1 张卡与理智，并按 `min(maxKills, 本周剩余额度)` 发合成玉，回 `result / currentFeeBefore / currentFeeAfter /
    diamondMaterialRewards` 等字段；任一前提不满足回 `result:1` 且不消耗；
  - 实现：新 `crates/dtnext-rules/src/campaign.rs`（`campaignsV2` 必须整对象读改写——`rewardStatus` 是数组，状态层会落成 Raw 叶子）；
    WAL 新增 `OP_CAMPAIGN_BREAK_REWARD=119`、`OP_CAMPAIGN_EX_MISSION_REWARD=120`、`OP_CAMPAIGN_BATTLE_SWEEP=121`；
  - 真实存档验证（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000，39 项断言全绿）：camp_01 一键领 8 档 → 5 条奖励合并入账
    （`4005`×24、`4004`×24、`2002`×28、`2003`×45、`4001`×118000）、gold 5,729,506→5,847,506；camp_02 指定 `[0,3]` → `feeAdd=100`、
    `diamondShard` 1,570→1,670；`getExMissionReward` 惰性刷新 4 条委托、两次领取各 `feeAdd=25`；`battleSweep` camp_01 → `result:0`、
    `currentFee` 150→550、合成玉 +400、ap 22→2、卡 5→4；理智不足 / 缺卡 / 错卡 / 未知关卡 / 不存在实例均 `result:1` 空增量；
  - kill -9 后同 WAL 重启（`pending_records=18`）：`/account/syncData` 与崩溃前逐字段一致，重复领取 / 重复委托 / 重复扫荡仍是空增量或 `result:1`；
    周重置验证（`frozen_time=1700604800` 同 WAL 重启）camp_02 一键 → `feeAdd=300`、`campaignCurrentFee` 从 550 归零后重新累计到 300、
    `lastRefreshTs` 刷新，`missions` 不重置；
  - release 延迟 p50/p95（40 次）：getBreakReward 0.85/1.45ms、getExMissionReward 0.72/1.06ms、battleSweep 成功路径 0.91/1.61ms
    （首个成功请求 28ms 含玩家物化）。
- 第六十五切片（M2：开服签到 3 端点 + 邀请 4 端点 + 邮件收藏列表，activity 3/13、invite 4/4、mailCollection 1/1）：
  开服签到数据来自官方 `open_server_table`（`Schedule` 两段：`openseverTaskGroup1` 1533844800-1722484799、
  `openseverTaskGroup2` 1722484800-1793487599；`DataMap[id].ChainLoginData` 7 档、`CheckInData` 14 档），
  连签/累计签到按「history[i]==1 表示已达成未领取」推进：参考实现靠 `refresh:daily` 事件，本实现改成**请求时惰性刷新**
  （在 `openServer` 分区里新增 `openServerRefreshDay` 日键；首次访问推进一天、跨天推进一天且连签断签（gap>1）重置）；
  `getChainLogInReward`/`getOpenServerCheckInReward` 回单条 `ActivityItemModel`（不可领取回 null，对齐客户端契约，
  参考实现回数组属其自身偏差）、`getChainLogInFinalRewards` 回数组且需第 7 档 `history[6]==1`。
  邀请 4 端点写存档 `invite[type][id]`（`switchInviteAccept` 写 `closeAccept = (operate==0)`、`processInvite` 按 `(fromUid,fromIdx)` 删收件箱条目；
  `refreshInviteList` 客户端响应类型只有增量、`sendInvite` 恒 `result:0`，两者不臆造存档字段）；`mailCollection/getList`
  从 `display_meta_table.MailArchiveData.MailArchiveInfoDict[].Key` 取 92 个收藏 id，`extra` 恒空（plain envelope）。
  真实存档验证 **57 项断言全绿**：A 轮 34 项（首访推进 + 连签 4003×600 / `diamondShard` 1,570→2,170 + 累计签到 4001×5,000 /
  gold 5,729,506→5,734,506 + 重复领取 null + 越界 null + 终奖空 + 邀请开关/删条 + 4 种畸形 400 + 无 secret 401）、
  B 轮 11 项（第 7 档领 `char_173_slchan`、累计签到第 2 档 2002×15、邀请 act_2 开关）、
  C 轮 6 项（`frozen_time=1800000000` 在活动窗口外 → 不推进、history 保持空、无刷新日键）；
  kill -9 后同 WAL 重启（`pending_records=12`、stderr 空）重放 6 项全绿（openServer/邀请分区/货币逐字段一致、重复领取仍空增量）。
  release 延迟 p50/p95（40 次）：mailCollection 0.71/1.24ms、连签 0.59/0.86、终奖 0.56/0.81、累计签到 0.52/0.86、
  refreshInviteList 0.31/0.83、sendInvite 0.23/0.38、switchInviteAccept 0.51/0.75、processInvite 0.49/0.72；
  WAL 新增 `OP_CHAIN_LOGIN_REWARD=122` … `OP_INVITE_PROCESS=126`；契约 173→**181** 端点、服务码覆盖 172→**180/348**。
  已知取舍：开服签到 V3（长签/里程碑/礼包）不属于这 3 个端点未实现；`fullOpen` 只做结构占位；
  连签终奖与累计签到共用同一 day 键，跨多日登录只补一天（与参考实现「每个登录日一次刷新」一致）。
- 第六十六切片（M2：陷阱队 / 演出剧情 / 遥测与管理 stub / 矢量突破赛季记录，6 端点；templateTrap 1/1、performanceStory 1/1、
  survey 1/1、admin 2/2、vecBreakV2 1/1）：
  `templateTrap/setTrapSquad` 对齐参考实现 `templateTrap/template-trap-actions.ts`——缺参或存档已建模 `templateTrap.domains`
  但缺该领域时回 `{result:1, ...player.delta}`（不建脏键），成功写 `domains[id].squad` 并回显 `trapDomainId/trapSquad`；
  `performanceStory/startStory` 的合法 id 集合 = `display_meta_table.StoryVariantData` 里 `Template` 以 `PerformanceStory`
  开头的变体键及其 `StoryId`（本数据 2 条变体、同一 `StoryId=obt/main/level_main_15-15_end`），未登记 fail-closed 400，
  成功写 `performanceStory.unlock[id]=1`；`survey/startSurvey`、`admin/cheat`、`admin/getVersion` 按参考实现的遥测/管理
  stub 恒回 `{}` 与 `{status:0,result:0}`（plain envelope）；`vecBreakV2/getSeasonRecord` 只读投影——当前赛季取
  `activity_table` 的 `TypeActVecBreakV2Data` 里 `BasicInfo.StartTime` 最大者（实测 **act3break**，回退 act2break），
  `stageInfo` 覆盖核心突破 12 + 全力以赴 4 + 特别战线 16 关（state 取 `dungeon.stages[id].state`），
  `bestRecord` 取已通关的最高核心突破层（无通关回退首层），`buff/showTs/squad` 取 `activity.VEC_BREAK_V2[赛季]`、`assistChar` 恒 `{}`；
  两个写端点各新增 WAL op（`OP_TEMPLATE_TRAP_SET_SQUAD=127`、`OP_PERFORMANCE_STORY_START=128`），陷阱队与演出剧情
  均整分区读改写（嵌套对象在状态层是 Raw 叶子）；同值写入不产生 delta 也不写 WAL；
  真实存档验证 **32 项断言全绿**（陷阱队写入/同值空增量/未知领域 result:1/缺参 result:1/空体 result:1/畸形 400/无 secret 401；
  演出剧情两个 id 形态写入 + 重复空 + 未知 400；survey/admin 响应逐字节；赛季记录 32 关状态、最佳层 act3break_07、
  buff/showTs/squad/assistChar 逐值 + 两次调用一致 + 畸形 400 + 401）；
  kill -9 后同 WAL 重启（`pending_records=4`、stderr 空）重放 6 项全绿（陷阱队、演出剧情两个 unlock 键、重复调用仍空增量），
  并确认同值写入不再产生 WAL 记录；
  release 延迟 p50/p95（40 次）：setTrapSquad 0.68/1.57ms、startStory 0.66/0.93ms、survey/getVersion/cheat 0.22/0.40-0.78ms、
  getSeasonRecord 1.80/2.74ms（每次请求遍历内容包嵌套赛季 dict，未缓存）；
  契约 181→**187** 端点、服务码覆盖 180→**186/348**。
  已知取舍：admin/cheat 是 ODPY 管理端别名，只保证路径可达不执行任何作弊；survey 只回空（参考实现同为遥测 stub）；
  赛季记录未做「无当前赛季」的兜底赛季投影（缺包回空 seasons）。
- 第六十七切片（M2：仓库/凭证 8 端点，depot **8/8**）：
  `/depot/getVoucherDetail`（凭证详情：voucherType/pickNum/voucherBgDec/extraDataDic/itemList/validTimeInfo，
  材料/芯片凭证按 `item_table.Items[*].VoucherRelateList` 反查合成池，干员凭证读 `voucher.json`）、
  `/depot/getCharGachaVoucherDetail`（`{info}`：pool 为凭证 itemList 的 `{charId}`，
  材料凭证也返回 info 且 voucherType 为 MATERIAL_VOUCHER——与参考实现同口径）、
  `/depot/getMaterialVoucherDetail`（`{info}`：pool 逐项 `{itemId,itemType,itemNum:1,groupId:"1",sortId:i+1}`）、
  `/depot/voucherGacha`（指定池内 charId 消耗 1 张并发放该干员/物品）、`/depot/useCharGachaVoucher`（从干员池随机抽 1，
  抽中结果写 WAL）、`/depot/useMaterialVoucher`（count 张有放回随机抽材料，返回 itemGet）、
  `/depot/useFullPotentialItem`（把目标干员潜能提到 `MaxPotentialLevel-1`，消耗 1 件逐干员满潜凭证）、
  `/depot/useOptionVoucher`（白名单 + 条数 ≤ pickNum×voucherCount + 单项 count ≤ 池内 count 四重校验后扣证并发所选）。
  凭证余额按物品类型三选一（status / consumable[itemId][instId].count / inventory[itemId]）；材料类凭证池来自内容包
  （`advanced_material_issue_voucher` 等 9 个池，实测 21 项材料 / 8 项芯片材料），干员凭证池来自可选数据文件
  `data/depot/voucher.json`（155,760B、28 条 CHAR_VOUCHER，参考仓库 `data/depot/voucher.json` 复制），
  配置项 `voucher_path`（缺省该路径；文件缺失时仅干员池不可用并 warn，其余凭证仍工作）；
  `item_table.FullPotentialCharacters`（38 条）提供干员 → 满潜道具反查。
  写端点新增 WAL `OP_DEPOT_VOUCHER_GACHA=129`、`OP_DEPOT_USE_CHAR_VOUCHER=130`、`OP_DEPOT_USE_MATERIAL_VOUCHER=131`、
  `OP_DEPOT_USE_FULL_POTENTIAL=132`、`OP_DEPOT_USE_OPTION_VOUCHER=133`；随机抽中结果（charId / picks 列表）写进 WAL payload，
  重放不重抽；3 个只读端点不写 WAL。
  真实存档验证 **55 项断言全绿**（材料/干员详情池 21/4、未登记凭证空体、getCharGacha 对未知 id 回 null；
  voucherGacha 消耗 1（2→1）且越池 charId 不扣、useCharGachaVoucher 消耗最后一张后空回执、useMaterialVoucher count=2 扣 2 发 2、
  count 99/0 不扣、useOptionVoucher 合法选项回显 + 越池/超量/voucherCount=0/choices 非数组四类拒绝均不扣、潜能 5★ 干员
  `potentialRank 0→4`（= MaxPotentialLevel−1）并消耗库存、负例 400/401）；kill -9 后同一 WAL 重启
  （`pending_records=25`、stderr 空）后 syncData 与重启前逐字段一致（凭证余额 3/0/1、满潜库存 0、干员潜能 4、干员数 317、库存键 401）；
  release 延迟 p50/p95（20 次）：getVoucherDetail 1.22/2.79ms（预热后）、getCharGachaVoucherDetail 0.58/1.50、
  getMaterialVoucherDetail 0.97/1.89、voucherGacha 0.40/0.76、useCharGachaVoucher 0.39/0.62、useMaterialVoucher 1.18/2.11、
  useFullPotentialItem 0.50/0.79、useOptionVoucher 1.20/1.66。
  契约 187→**195** 端点、服务码覆盖 186→**194/348**（`RESPONSE_COUNT` 175→**183**）。
  已知取舍：`useOptionVoucher` 拒绝路径仍会先写一条 WAL 记录（重放为无副作用的 no-op，因为规则层校验不通过就不改状态）；
  材料凭证池按物品 `SortId` 升序、干员池按 voucher.json 原顺序；`voucherBgDec`/validTimeInfo 原样透传（-1 表示无期限）。
- 第六十八切片（M2：保全派驻 / 爬塔 12 端点，tower **12/12**）：
  `/tower/createGame`（按 `climb_tower_table.Towers[tower].Levels|HardLevels` 建 6 层 layer，整替 `current` 为 INIT_GOD_CARD；
  已有进行中的对局回 400、未知塔 200 `{result:1}`）、`/tower/initGodCard`（校验 MainCards、写 godCard.id 与 INIT_BUFF）、
  `/tower/initGame`（八职业 tacticalBuffs 校验，整替 current.status.tactical 与 outer.tactical/strategy）、
  `/tower/initCard`（校验 troop.chars 的 instId 与 EquipDict，写 outer.squad 与 cards[1..N]；空 slots 回 `{result:1}`）、
  `/tower/battleStart`（stageId 必须在 layer 内，写 coord、layer[coord].try+1 与 current.pendingBattle 凭证）、
  `/tower/battleFinish`（hex → 末 16B IV + AES-128-CBC/PKCS7 解密，key = md5("pM6Umv*^hVQuB6t&"+loginTime)、
  loginTime 取存档 `pushFlags.status`；只有 completeState 2/3 算通关，失败/坏包 200 空增量但消费 pendingBattle；
  通关后 layer.pass=1、coord+1、halftime.count=charRecruitTimes、刷新候选，状态按 coord==2&&layerCount>=3 → SUB_GOD_CARD_RECRUIT、
  最后一层 → END、否则 RECRUIT；trap 从 `battleData.stats.extraBattleInfo` 的 `DETAILED,<id>,<alias>,legion_gain_reward_trap` 解析）、
  `/tower/recruit`（count>1 递减保持 RECRUIT、否则清零 STANDBY；!giveUp 把该 charId 的首个实例塞进 cards[len+2] 并推进 TowerRecruit 任务）、
  `/tower/chooseSubGodCard`（校验 SubCards，写 subGodCardId、STANDBY、outer.pickedGodCard 去重追加）、
  `/tower/settleGame`（按已 pass 层领取 8 档首通奖、best/hardBest、全通 → unlockHard、训练塔 → outer.training、
  当期赛季塔全通 → canSweep/canSweepHard、全通 → hasTowerPass 与 season.passWithGodCard、now>=SquadMemStartTime 时写 season.slots，
  推进 7 种赛季任务模板，最后清空 current；无状态守卫以便客户端放弃局也能结算）、
  `/tower/layerReward`（layers 缺省 = 本局已 pass 层；只允许 ≤ best 或本局已 pass 层，幂等写 outer.towers[tower].reward，
  持有上限 60/24 封顶）、`/tower/seasonMissonsAward`（客户端拼写；missionIds 缺省 = 当期全部任务，
  value≥target 且 !hasRecv 才发 missionData.rewards）、`/tower/sweepGame`（需 canSweep/canSweepHard；itemId 存在才扣 sweepCostCount=2，
  一次性领 1..towerLevels 全层奖，返回 reward 的持有数区间 from/to、ts、tower、isHard、best）。
  规则层新建 `crates/dtnext-rules/src/tower.rs`（约 1800 行，含自带 RFC1321 MD5 + AES/CBC 解密、splitmix64 候选/种子）；
  WAL 新增 `OP_TOWER_CREATE_GAME=134` … `OP_TOWER_SWEEP_GAME=145`（battleFinish 只记 completeState/trap/seed，重放不再解密）。
  真实存档验证 **85 项断言全绿**（主流程 58 项：6 层通关状态机 + 招募/副神卡 + 结算级联 + 层奖 + 赛季任务 + 扫荡 + 失败路径；
  边界 27 项：completeState=1 不推进、无 pendingBattle 400、completeState=2 通关、!giveUp 入卡、错状态 400、部分结算、
  困难模式 `_ex` 层与无 canSweepHard 拒绝、0 层结算清空）；验证中发现并修复「settle/layerReward/sweep 只返回 GrantedItem 而未入账」，
  现三者统一走 `item::grant` 并出现在增量里。kill -9 后同一 WAL 重启 `pending_records=51`、stderr 空，
  tower/season/inventory/pushFlags 与重启前逐字段一致；release 延迟 p50/p95：createGame 0.86/2.65ms、initGodCard 0.65/1.59、
  initGame 0.73/1.16、initCard 3.43/7.17、battleStart 1.80/2.58、battleFinish 3.93/5.26、recruit 4.99/5.85、
  chooseSubGodCard 1.85/2.14、settleGame 3.97/4.40、layerReward 0.76/0.79、seasonMissonsAward 0.65/1.10、sweepGame 0.64/0.76。
  契约 195→**207** 端点、服务码覆盖 194→**206/348**（`RESPONSE_COUNT` 183→**185**）。
  已知取舍：结算不做状态守卫、battleFinish 的 completeState 完全信任客户端加密载荷（与参考实现同口径，无战斗凭证/去重）；
  layerReward 比参考实现严（拒绝白领未通关层）；当存档 `tower.season.id` 与当期赛季不一致时不换代、也不写 passWithGodCard/slots（R9，与参考实现一致）；
  候选随机与 sweep 奖励顺序由显式种子/层号决定，重放不重抽。
- 第六十九切片（M2：商店只读 16 端点，shop **16/34**）：
  `/shop/getLowGoodList`、`/shop/getHighGoodList`、`/shop/getClassicGoodList`、`/shop/getExtraGoodList`、
  `/shop/getLMTGSGoodList`、`/shop/getEPGSGoodList`、`/shop/getRepGoodList`、`/shop/getSkinGoodList`、
  `/shop/getCashGoodList`、`/shop/getGPGoodList`、`/shop/getFurniGoodList`、`/shop/getSocialGoodList`、
  `/shop/getVoucherSkinGoodList`、`/shop/getGoodPurchaseState`、`/shop/getCashGoodPurchaseResult`、`/shop/checkForbidden`。
  商品静态售卖表在内容包外置目录 `data/shop/*.json`（15 份表共 1,067,236 B——商店表 392,061 B + 第七十四切片接入的 `templateShop.json` 526,313 B + 第七十五切片接入的 `AllProductList.json` 148,862 B，形状取自参考仓库、数值为夹具不可信）；
  `shop_client_table` 只有展示/解锁/礼包元数据，不含在售商品。列表响应 = 静态表 + 存档已购合并 + 客户端响应类字段补齐：
  Low 补 `groupsInfo/shopEndTime/newFlag/type`；High/Classic/Extra 的静态窗口过期时按参考实现 `_keepStaticGoodsOpen`
  把 `goodStartTime/goodEndTime` 整体顺移到 `now-60 / now+90 天`（实测 High 19/19、Classic 3/3、Extra 17/17 全过期，
  否则客户端按 start+14 天算出负剩余并禁买）；REP 把 `availCount` 抬到已购数（`good_REP_1` 460→600）避免剩余为负；
  Skin 按 `skin_table.CharSkins`（2,442 条）过滤不存在的 skinId 并重排 slotId、补 `gachaGoodList`；GP 补
  `condtionTriggerGroup/conditionChooseGroup`（客户端拼写）；Furni 的 `groups[*]` 补 `imageList`；Social 合并存档
  `charPurchase/costSocialPoint`（玩家优先）、缺失 `creditGroup` 缺省 `creditGroup1`、缺失 costSocialPoint 补 0；
  VoucherSkin 只保留 `isRedeem` 且皮肤存在的条目（当前数据 0 条）；`getGoodPurchaseState` 按请求 `goodIdMap` 的
  7 个桶逐 goodId 判 `1`（可买）/`-1`（已购），未知桶忽略；`checkForbidden` 回 CS `PlayerCheckForbiddenResult`
  `{gacha:[],shop:[]}`（参考实现字段名错，未采用）；`getCashGoodPurchaseResult` 回 `{result:{info}}`。
  新增 `crates/dtnext-rules/src/shop.rs`（静态表加载 + 13 类列表投影）与配置项 `shop_path`（缺省 `data/shop`，
  目录缺失时列表退化空并 warn）；16 个端点全部只读、写空增量、不写 WAL。
  真实存档验证 **78 项断言全绿**（16 端点 200 + 空增量；Low/REP/Social/GP/Furni/Skin 字段逐项；Extra
  lastClick=1737533025 与 17/17 窗口顺移；High/Classic 窗口顺移；REP 三档 availCount；Skin 槽位 1..159 连续；
  注入伪 skinId 的 fixture 被过滤且槽位重排 1..160；purchaseState 4 桶 3 个 -1 + 伪造 id 1；
  checkForbidden 两空数组；16 端点畸形体 400 / 无 secret 401；只读端点前后 WAL 66→66 字节无写入）；
  kill -9 后同 WAL 重启 `pending_records=6`、stderr 空、`shop` 分区逐字节一致；
  release 延迟 p50/p95（40 次）：getLowGoodList 1.11/2.75ms、getHighGoodList 1.91/3.16、getClassicGoodList 1.02/2.35、
  getExtraGoodList 0.94/1.24、getLMTGSGoodList 0.70/1.01、getEPGSGoodList 1.08/1.49、getRepGoodList 1.87/2.88、
  getSkinGoodList 2.58/3.60、getCashGoodList 0.80/1.02、getGPGoodList 1.34/1.57、getFurniGoodList 3.15/4.29、
  getSocialGoodList 1.25/1.97、getVoucherSkinGoodList 2.13/4.62、getGoodPurchaseState 1.03/3.00、
  getCashGoodPurchaseResult 0.46/0.79、checkForbidden 0.39/0.71。
  契约 207→**223** 端点、服务码覆盖 206→**222/348**（shop 服务码 **16/34**，余 18 个 buy/decompose/useVoucherSkin 留待下一片）。
  已知取舍：静态表数值来自参考仓库夹具，只保证形状；未做参考实现的动态自动商品（按卡池生成干员/皮肤商品、跨日/跨月刷新），
  读端点保持无副作用；`shop_client_table` 的礼包元数据暂未参与列表装配。
- 第七十切片（M2：商店写端点 18 个，shop **34/34**）：
  `/shop/buyLowGood`、`/shop/buyHighGood`、`/shop/buyClassicGood`、`/shop/buyExtraGood`、`/shop/buyLMTGSGood`、
  `/shop/buyEPGSGood`、`/shop/buyRepGood`、`/shop/buySocialGood`、`/shop/buyCashGood`、`/shop/buyFurniGood`、
  `/shop/buyFurniGroup`、`/shop/buySkinGood`、`/shop/buyGachaSkinGood`、`/shop/buyGPGood`、`/shop/buyGPGoodWithTicket`、
  `/shop/decomposePotentialItem`、`/shop/decomposeClassicPotentialItem`、`/shop/useVoucherSkin`。
  规则层新建 `crates/dtnext-rules/src/shop_buy.rs`：先校验后写的单事务语义（数量非正整数 → 400；未知商品/限购/余额不足/
  已拥有/票券不符 → 200 + `result:1` + 空 `items`，不写存档也不写 WAL）；进度商品（HS/CLASSIC `progressGoodId`）一次推进一档，
  `buyFurniGroup` 全成或全败。货币按静态表 price 扣：LS=lggShard、HS=hggShard、Classic=classicShard、Extra=inventory 4006、
  EPGS/REP/LMTGS=对应货币物品、Social=status.socialPoint、Furni=3401/4002、Skin=androidDiamond；购买记录写 `shop.<store>.info`，
  Social 另记 `costSocialPoint`/`charPurchase`，HS/CLASSIC 进度写 `progressInfo{pgid:{order,count}}`。18 个端点各配一个 WAL OP
  （146-163），只记业务成功操作，重放走同一规则函数。CASH 商品（buyCashGood/buyGPGood/buyGPGoodWithTicket）是外部支付通道：
  私服无支付回调，配置 `shop_free_cash_purchase`（缺省 false，安全默认）为 true 时才「不扣支付款、直接发货」；
  buyGachaSkinGood 因内容包与静态表都没有盲盒池数据恒业务拒绝但回可解析的 `skinId:null`；useVoucherSkin 要求商品 `isRedeem`、
  非 DIAMOND 计价、皮肤未拥有、凭证足额。真实存档验证 **57 项断言全绿**（8 商店成功扣费/发货、HS 限购二次拒绝、进度商品两档
  推进 order 1→3、GP 限购与票券、Furni 单件/整组 3401 精确扣费、皮肤写入 + 重复空增量、两类潜能分解 p_skadi 3→0 与
  class_p 2→0、协议负例）；kill -9 后同 WAL 重启 `pending_records=41`（16 次成功写 + 25 次 syncData 记录）、stderr 空，
  shop/skin/inventory/status/troop 五分区逐字节一致；release 延迟 p50/p95：buyFurniGroup 6.98/7.29ms（16 件家具）、其余
  0.39–1.01 / 0.46–2.26ms。契约 223→**241** 端点、服务码覆盖 222→**240/348**（shop **34/34**）。
  已知取舍：静态表没有卡池动态商品，未实现参考实现的跨日/跨月刷新与自动商品生成；free-cash 语义下不校验支付凭证；
  decompose 只处理请求 `charInstIdList` 内干员的潜能道具。
- 第八十三切片：任务进度引擎（mission 语义对齐，契约保持 310 端点 / 309 覆盖）：
  - 动机：第四十九切片只做了「按存档 progress 领奖」，进度不会自己推进、每日/每周不重置、领取后不推进同链下一任务、
    与参考实现（LocalArknights `MissionHelper` + 官方 `mission_table`）差距最大，是「把现有部分做到完美」的第一个补齐点。
  - 规则层 `crates/dtnext-rules/src/mission.rs` 重写为完整引擎：`MissionDef` 读全字段（Type/Template/TemplateType/Param/
    PreMissionIds/UnlockCondition+UnlockParam/MissionGroup/PeriodicalPoint/HaveSubMissionToUnlock/CountEndTs/Rewards）；
    `is_unlocked`（前置任务全部领取 + `StageCondition` 要求 `dungeon.stages[param[1]].state >= param[0]`）、`set_node`
    （统一写官方单条 `progress[{target,value}]`，顺带把历史存档里「同一条 progress 复制 N 份」的脏数据归一）、
    `evaluate_value`（CompleteMainStage/CompleteStage/CompleteAnyStage/HasChar/HasRoom 从存档回算）、`refresh_mission`、
    `on_stage_cleared`、`add_progress`、`sync_sub_missions`（SUB 新手组 sub_g_1 初始化 + 带 unlock 条件的组按条件解锁）、
    `reset_periodic`（本地 04:00 日界 / 周一 04:00 周界，比较记在 `dnExt.mission.dailyDay|weeklyWeek` 的序号；桶内 progress 归零、
    state 按解锁条件置 2/1、点数清零、档位领取标记清零、任务组标记清零）、`repair_progress`、`refresh_active`、
    `on_battle_win`（关卡通关 + CompleteStageAnyType / StageWithEnemyKill / EnemyKillInAnyStage）、`next_mission_id`（后缀 +1、
    同类型、未领取、未开始才推进）与 `confirm_one`（领取后同链下一任务置进行中并立即回算一次）。
  - 接线：战斗内核 `battle_finish` 胜利分支与 `battle_finish_replay` 都调 `on_battle_win`（WAL 重放同参、结果确定）；
    shard 的 `syncData` 与 `OP_SYNC_DATA` 重放都调 `refresh_missions`（周期重置/修复/回算在登录与每次同步时生效）；
    `exchangeMissionRewards` 响应按参考实现补 `items`（已领取时原样回显领取内容，避免客户端重试）。
  - 语义对齐点：state 1/2/3；DAILY/WEEKLY 领取累加 `PeriodicalPoint` 并按「当期奖励组 + 点数够 + 未领」自动兑换里程碑；
    非周期类型直接发任务 `Rewards`；任务组要求组内任务全部 `state>=3` 才发组奖励（组标记 = 组奖励领取标记，
    领取单条任务不再置 1，周期重置清零）；GUIDE 桶不参与日/周重置（GUIDE_V3 见待办）。
  - 验证：真实存档种子（注入旧 `dnExt` 日/周序号触发重置、`main_2` 置可领、`guide_g_1`/`guide_g_3` 组标记清 0、
    `main_02-03` 清空）+ 内容包 + 冻结 1760000000、端口 8797：**74 项断言全绿**（重置/归一 13、战斗推进 14、领取/幂等 22、
    兑换 11、任务组 9、负例 5）；`snapshot_interval_ms=0` 纯 WAL 场景 kill -9 后同日志重启 `pending_records=27`、stderr 0，
    mission/dungeon/status/troop/inventory 五分区 sha 一致（68d45e2ce1088c8b / 9320df0e0984aa8e / 758dbae128be16f8 /
    0442a3243e74fa0a / 937576fa82f1ad14），重放后 12 项幂等断言全绿；release 延迟（40 次 p50/p95）syncData 7.00/11.10、
    autoConfirmMissions 0.82/2.58、exchangeMissionRewards 0.72/2.43、confirmMission 0.59/0.91、confirmMissionGroup 0.55/0.96 ms。
  - 已知取舍：GUIDE_V3（`open_server_table.OpenServerV3Data` 的 mission/milestone/checkIn）尚未接；周期性任务组不随时间窗切换
    （沿用存档里的任务集，只重置进度）；事件推进目前只接战斗/击杀三类模板，商店/基建/寻访/社交等触发器下一轮接；
    `HasEquipment`/`DiyComfort`/`SquadFormation` 等模板仍不回算（保持存档原值）。
- 第八十四切片：任务自动兑换修正 + 勋章进度引擎（medal 语义对齐，契约保持 310 端点 / 309 覆盖）：
  - 动机：语义审计（docs/audit/）发现两处由「参考实现简化」继承来的偏差：① DAILY/WEEKLY 自动兑换按**存档里已有的档位键**遍历，
    而真实存档的键属于旧奖励组（g_70/…），当前奖励组（g_66，内容包 DailyMissionPeriodInfo 命中当前时间的窗口）的档位永远不会被领取；
    ② 勋章端点只做「领取」，进度从不推进（内容包 1679 枚勋章、11 种可由存档回算的模板族全部停在存档旧值）。
  - 任务兑换修正（`crates/dtnext-rules/src/mission.rs`）：新增 `period_rewards_for_group`（按内容包 PeriodicalRewards/WeeklyRewards
    过滤出当前组全部档位、SortIndex 升序；周常空组时按时间窗过滤），`confirm_one` 改为**表驱动逐层兑换**（已领跳过、点数不足 break）；
    `weekly_reward_group` 在重叠时间窗里取 BeginTime 最大的一组（原按字典序取最小会选错）；`daily_reward_group` 的星期几按本地时区
    （+8h）计算（原按 UTC，本地 00:00–08:00 会用到前一天奖励组）；`PeriodRewardDef` 增加 `id` 保留档位键。
  - 勋章引擎（新建 `crates/dtnext-rules/src/medal_progress.rs`，约 490 行）：登录/同步时按存档回算 11 类模板族——
    PlayerLevel、JoinGameDays、CharNum、GotChars（列表/星级两形态）、CharEvolveCount、CharPotential（潜能 rank+1 折算）、
    CharSkillSpecCount、CharFavorCount（favor_table FavorFrames 折算 0–200 百分比）、MissionCompleteSome（目标取 UnlockParam[1]，
    列表长度只是可选任务总数）；无 Template 的集齐章按 `PreMedalIdList` 全部达成点亮 fts；进度**只增不减**（回算值低于存档值时保留存档，
    并按 val[0][1] 目标位夹取，避免把客户端显示的历史进度改小）；达标且 fts<=0 时写 fts=now。一轮内共享一份存档快照
    （干员列表 / 已完成任务集合 / 信赖百分比缓存），避免每枚勋章都重扫 troop.chars 与 552 条任务。
  - 接线：`crates/dtnext-shard/src/lib.rs` 的 `syncData` 与 `OP_SYNC_DATA` 重放都在 mission 刷新之后调 `refresh_medals`
    （WAL 重放同参、结果确定；失败只 warn，不影响同步）。
  - 验证：真实存档种子（daily_5801/5803 置可领、清空 rewards.DAILY、写 dnExt 日/周序号避免触发重置）+ 内容包 + 冻结 1760000000、端口 8801：
    **29 项断言全绿**；关键口径：confirm 5801 → 发 g_66 第一档 `reward_daily_636`（4001×500）、写 `rewards.DAILY.reward_daily_636=1`
    （不是存档旧键 682）、点数归 0；confirm 5803（2 点）→ 逐层跳过已领 636、领 637（2001×3）；重复领取空增量；
    1190 枚勋章中仅 11 枚变化（medal_player_joingame_06 新达成 fts=NOW、charnum_01/02 夹到 30/60、activity 族进度原样保留、
    已达成勋章进度不下降）。`snapshot_interval_ms=0` 纯 WAL 场景 kill -9 后同日志重启 `pending_records=10`、stderr 0，
    medal/mission/status 快照 sha `f3b26402500015cb`（142,559B）逐字节一致 + 重放后 10 项幂等断言全绿。
    release 延迟（40 次 p50/p95/max）syncData 10.07/13.78/40.01ms（含 1190 枚勋章回算；优化前共享快照缺失时 93.88/111.74ms）、
    confirmMission 0.58/1.50/2.48ms。
  - 语义审计同时落地：`docs/audit/README.md`（审计方法/判据优先级：内容包 > prts.wiki > 参考实现）、`docs/audit/roster.md`（310 条
    implemented 路由按 44 个家族分组）、`docs/audit/battle.md`（76 条：OK 33/WEAK 25/DEV 9/BUG 1/MISSING 8）与
    `docs/audit/economy.md`（66 条：OK 25/WEAK 16/DEV 13/BUG 9/MISSING 3）；building/session 两族由队友并行审计中。
  - 已知取舍：勋章模板只回算能从存档直接推导的 11 类（战斗细节/活动/危机/肉鸽/沙盒等模板保持存档原值，不误判）；
    `GetItemBeforeTime`/`GotCharsBeforeTime` 等带时间窗模板与 `GatherCount` 类未接；勋章奖励领取沿用既有 rewardMedal 语义；
    任务事件仍只接战斗/击杀三类模板。
- 第八十五切片：解禁链条 / 回放标记 / 重建符文战报校验（审计 P0 修复，契约保持 310 端点 / 309 覆盖）：
  - 动机：`docs/audit/` 的 battle 审计判定「battleStart 不校验 StageTable.unlockCondition」「saveBattleReplay 不置 hasBattleReplay」
    「recalRune/battleFinish 空战报即通关」三条可直接被利用/可见错误，属于目标里「各类解锁/条件链逻辑」的核心。
  - 解锁链：`crates/dtnext-rules/src/battle.rs` 的 `StandardBattleStage` 新增 `unlock_conditions`（内容包 `StageData.UnlockCondition` 的
    `{StageId, CompleteState}` 列表），`resolve_stage` 解析、`battle_start` 开战前逐条校验
    `dungeon.stages[StageId].state >= CompleteState`，不满足直接回 `result:1`（不扣理智、不写凭证）。
    实测内容包：`camp_01` 需要 `main_01-05`、`main_0x-01` 需要上一章末关 + 剧情关 COMPLETE、`act3break_h01` 需要 `act3break_12`；
    主线普通关多数 `UnlockCondition` 为空（顺序由客户端/zone 数据表达），保持不拦截。
  - 回放标记：`write_replay` 在写回放的同时把官方字段 `dungeon.stages[id].hasBattleReplay` 置 1（关卡条目存在时；WAL 重放同路径）。
  - 重建符文：`recal_rune::battle_finish` 改为**必须带可解密战报**——缺 data / 解密失败一律 400，且不消费战斗上下文；
    通关判定只看 `completeState==PASSED(3)`（原实现解密失败默认按通关，是参考实现的简化）。
  - 验证：真实存档 + 内容包 + 冻结 1760000000、端口 8803：**17 项断言全绿**（三条解锁门按依赖关当前 state 动态判定 0/1、
    回放保存后 `hasBattleReplay=1` 且 `getBattleReplay` 原样取回、recalRune 空 data/坏 hex 400、合法战报 state=1/score=5、
    缺 stageId 的 battleStart 仍回 result 1）；`snapshot_interval_ms=0` 纯 WAL kill -9 后同日志重启 `pending_records=13`、stderr 0，
    dungeon/recalRune/status/mission 快照 sha `ca203d1c53f8e8c1`（296,194B）逐字节一致。
    release 延迟（40 次）quest/battleStart p50 0.72 / p95 1.28ms（解锁校验可忽略），syncData 10.59/16.36ms。
  - 已知取舍：`unlockStages`（通关后回填新解锁列表）当时为空——需要反向索引 3658 关的 UnlockCondition，**第九十二切片已实现**；
    `apProtectZoneInfo` 时段与 `stageStartConds` 仍未接；crisisV2/battleFinish 的 battleLog 通关校验留待危机族单独处理。
- 第八十六切片：经济三处 P0 语义修复（模板商店免费补币 / 首充倍率 / 资质凭证区月重置）：
  - 动机：`docs/audit/economy.md` 的三条 P0——模板商店读端点凭空补币写档、首充按 `diamondNum×2` 而非内容包 `doubleCount`、
    凭证区限购永不重置。判据是内容包 + PRTS：`采购中心/凭证交易所`（"资质凭证区每月 1 日 4:00 清空一次购买记录，并重置所有物品的库存"）
    与 `源石交易所` 首充/非首充价格表（6 元 1+2、30 元 6+6、98 元 20+20、198 元 40+40、328 元 66+66）。
  - 模板商店：`template_shop::get_good_list` 不再「货币不足购全店时补到 `maxPrice`」——参考实现自己注明这是私服便利；
    现在只返回归一配置 + `allPriceDict`，`changed` 恒 false、不写档、不发增量（商店币只来自活动（`tshop.coin` 或活动币）。
  - 首充：`buy_cash_good` 首次购买改发内容包 `doubleCount`（6 元档 3 颗、30 元档 12 颗……），非首充才是 `diamondNum + plusNum`；
    记账键仍用去掉 `_r<版本>` 的规范 id，避免同一产品换版本号重复触发首充。
  - 资质凭证区：新增 `shop_buy::refresh_monthly_shop`，按本地时区（UTC+8）04:00 边界算月序号，跨月时清空 `shop.LS.info` 并把月份写 `dnExt.shop.lsResetMonth`；
    在 `/account/syncData`（活路径与 WAL 重放）和 `buy_store_good(Low)` 入口调用，幂等且重放一致。其余凭证区官方没有周期重置，保持不动。
  - 验证：真实存档 + 冻结 1760000000、端口 8805：**26 项断言全绿**（列表不写 `tshop`、`coin` 保持 100、`allPriceDict.maxPrice=2141`；
    CS_1 首充 4→7（+3）、再买 +1→8；`shop.LS.info` 开局被清空、买 1+2 次后 count=3、`lggShard 1733→1709`、重复 sync 不再重置；
    未知商店/畸形体/无 secret 负例）。`snapshot_interval_ms=0` 纯 WAL kill -9 后同日志重启 `pending_records=3`、stderr 0，
    重启后 `androidDiamond=7 / lggShard=1725 / LS.info count=1 / tshop coin=100` 逐值重现（月重置没有二次触发）。
    release 延迟：syncData 15.59/22.54ms、getGoodList 0.96/1.84ms、buyLowGood 0.51/0.67ms、confirmOrder 0.90/1.05ms。
  - 已知取舍：模板商店的商店币目前没有获取途径（活动代币经济未接），修完后商店实际是空架；这是「先对齐官服语义」的代价，
    待活动/货币来源对齐后再放开。抽卡井参数（`getFreeChar` 硬编码 300）与联动 120 井是下一批 P0。
- 第八十七切片：寻访井参数对齐（`getFreeChar` 读内容包 LimitParam，契约保持 310 端点 / 309 覆盖）：
  - 动机：`docs/audit/economy.md` P0 第 4 条——`claim_free_char` 把井门槛硬编码 300、目标取 UP 列表第一个，
    导致内容包里 `hasFreeChar=false` 的老限定池（LIMITED_14..47）也能领限定六星（多送），而目标干员也可能不是当期限定。
  - 数据：卡池客户端的 `LimitParam`/`LinkageParam`/`DynMeta` 是 `hg__internal__JObject`（schema 里只有一个 `Base64` 字符串），
    其值不是文本 JSON 而是自定义二进制：u32 总长 + 若干 `(tag, key\0, value)`，tag `0x08`=bool、`0x12`=int64(LE)、`0x02`=string、
    `0x03`=map、`0x04`=list。解码后实测 27 个 LIMITED 池：`LIMITED_14..47` 全部 `hasFreeChar=false / freeCount=0`；
    **`LIMITED_50_0_1` 起 `hasFreeChar=true / freeCount=300`**，`limitedCharId` 为当期限定六星（LIMITED_53→char_4058_pepe、LIMITED_58→char_2026_yu）。
  - 规则层（`gacha.rs`）：新增 `base64_decode` / `decode_dynamic_json` / `dynamic_map` 与 `map_i64/map_bool/map_str`；
    `PoolInfo` 增 `has_free_char/free_count/limited_char_id/linkage_rule_id/guarantee_target_6_count/loop_target_6_count/guarantee_target_6_char/main_6_rarity_char_id/sub_6_rarity_char_id/attain_rare_6_num`；
    `claim_free_char` 改为「`rule_type==LIMITED` 且 `hasFreeChar` 且 `freeCount>0`」才发井，门槛用 `freeCount`，目标优先 `limitedCharId`（校验干员存在），
    缺省才回退 UP 第一个六星；`recruitedFreeChar` 幂等与 `LMTGS_COIN_*` 额外奖励不变。
  - 验证：真实存档 + 冻结 1760000000、端口 8807（种子预置 53=300/pepe 未拥有、47=300 但 `hasFreeChar=false`、58=299）：
    **21 项断言全绿**（老池 result 1；53 领井 result 0 → pepe 入队 + items 含 1×4004 高级凭证与 LMTGS_COIN_5301；重复领 result 1；
    58 在 299 时 result 1 → `advancedGacha{poolId,useTkt:0}` 单抽 → `poolCnt=300` → 边界领井成功发 char_2026_yu；未知池/畸形体 400、无 secret 401）。
    `snapshot_interval_ms=0` 纯 WAL kill -9 后同日志重启：`pending_records=8`、stderr 0，`gacha`/`char`/`inventory` 分区 sha
    `e1930b8bae6459d7` / `d22386c15064d3e5` / `9baa4b19cafb6d27` 逐字节一致，两个新干员各 1 实例、`recruitedFreeChar` 保持、重复领仍 result 1（11 项）。
    release 延迟（40 次）：syncData 10.44/13.39ms、getFreeChar 0.49/2.47ms、advancedGacha 0.56/1.06ms。
  - 已知取舍：`LinkageParam`（联动 120 井 / `loopTarget6Count` / `guaranteeTarget6Char`）与 `DynMeta`（CLASSIC/ATTAIN/FESCLASSIC 选人规则）
    已解析进 `PoolInfo` 但十连/联动保底逻辑尚未接，留待下一批 P0。
- 第八十八切片：房间基础效率读内容包 BasicSpeedBuff（building 语义对齐，契约保持 310 端点 / 309 覆盖）：
  - 动机：`docs/audit/building.md` DEV-1——`room_speed.rs` 把房间基础效率硬编码成 MANUFACTURE/TRADING `+0.03`、POWER/HIRE/TRAINING `+0.05`，
    而官方该系数来自 `building_data.<Room>Data.BasicSpeedBuff`（Manufact/Trading 0.01、Power/Hire/Training 0.05）。
  - 语义修正（含审计误读的纠正）：把基础系数置 0 后实测真实存档技能和——贸易 `slot_14` 0.90 / 官方 0.93（3 人×0.01）、
    训练 `slot_13` 0.60 / 官方 0.65（**一次** 0.05）——所以只有**制造/贸易**按「在岗人数 × BasicSpeedBuff」，
    POWER/HIRE/TRAINING 是「每间房有在岗时加一次 0.05」；审计原文「所有房间都乘在岗人数」会让训练室 2 人算成 0.70。
  - 实现：`ROOM_SPEEDS` 改为 `(房间, 字段, 技能族, 缺省基础, 是否按人数乘)` 五元组；新增 `room_bean`/`basic_speed_buff`
    从内容包 `building_data` 根记录读对应房间 bean 的 `BasicSpeedBuff`（缺表回退 0.01/0.05）；`speed = 技能和 + base`，
    其中制造/贸易 `base = 在岗人数 × BasicSpeedBuff`、其余房间 `base = BasicSpeedBuff`（无在岗不加）。MEETING 仍 fail-safe 不投影（会客室 buff.speed 官方为 0，线索速度走另一套公式）。
  - 验证：真实存档 + 冻结 1760000000、端口 8811：**19 项断言全绿**——既有 11 个产出房间重算零变化（0.78/0.93/0.48/0.25/0.20/0.15/0.45/0.65 全保留）；
    `assignChar` 1 人制造站 → `buff.speed=0.01`（旧实现 0.03）、2 人 → 0.02、1 人贸易站 → 0.01；1 人发电站 `laborSpeed=0.05`、1 人会客/招聘 0.05、2 人训练室仍是 0.05；
    复原 3 人排班回到 0.78；畸形体 400、无 secret 401。`snapshot_interval_ms=0` 纯 WAL kill -9 后同日志重启 `pending_records=13`、stderr 0，
    9 项重放断言全绿（排班与速度逐值保留、重放后公式仍生效）。release 延迟：building/sync p50 1.56ms（192KB）、assignChar 0.87ms。
  - 剩余：MEETING 线索产出速率的**搜集速率部分**已在第九十一切片接入（好友位 FriendSlotInc 仍缺社交图，见审计）。
- 第八十九切片：建造数量上限与制造站容量投影（building 语义对齐，契约保持 310 端点 / 309 覆盖）：
  - 动机：`docs/audit/building.md` DEV-2——`buildRoom` 不校验 `building_data.Rooms[roomId].MaxCount`（可以建出 6 个制造站），
    也不把 `ManufactData.Phases[level-1].OutputCapacity`（24/36/54）投影到官方字段 `building.rooms.MANUFACTURE.<slot>.capacity`；
    DEV-4——制造业加速单位 180 秒写死在 `manufacture.rs`（官方 `building_data.ManufactReduceTimeUnit`，贸易侧早已读包）。
  - 实现：`build_room` 新增 `RoomLimit{max}` 拒绝（按 roomId 统计已占槽位，原地重建同类型不重复计；MaxCount<0 的电梯/走廊视为不限）；
    新增 `write_manufacture_capacity` 在建造（L1=24）、升级完成（按新等级）、降级（按目标等级）三处投影 `capacity`，
    容器不存在时不凭空创建；`manufacture::manufact_reduce_time_unit` 读 `ManufactReduceTimeUnit`（缺省 180），
    `accelerate_solution`/`accelerate_solution_with` 新增 `reduce_time_unit` 参数，活路径与 WAL 重放都从内容包取（贸易侧原有语义不变）。
  - 验证：真实存档（两台宿舍降级腾电力、补 1 个 3131 建材）+ 冻结 1760000000、端口 8815、快照 0：**47 项断言全绿**——
    控制中枢 1/1、宿舍 4/4、制造站 5/5 均被空 delta 拒绝且不扣资源；第 5 个制造站建造成功 `capacity=24`、扣 3131×1 与劳动力 10；
    第 6 个被拒；完成建造后 `slot_2` 容量 24，升级 L2 完成后 36、降级回 24、再升 L3 完成后 54；
    无人机加速 cost=1 消耗 1 架、`processPoint` 前进 **320.4**（=180×1.78，内容包单位 × 速度加成）；未知房型空 delta、缺参 400、无 secret 401。
    `snapshot_interval_ms=0` kill -9 后同 WAL 重启 `pending_records=22`、stderr 0，`building` 分区 sha `9ca45945d7c22b97` 逐字节一致，
    11 项重放断言全绿（容量/排班/劳动力/进度逐值保留、上限拒绝与满级升级仍幂等）。
    release 延迟（40 次）：building/sync p50 1.54 / p95 3.13ms（192KB）、buildRoom 0.70/1.39、completeUpgradeRoom 0.67/1.04、accelerateSolution 0.54/0.89ms。
- 第九十切片：制造/加工配方解锁条件（building 语义对齐，契约保持 310 端点 / 309 覆盖）：
  - 动机：`docs/audit/building.md` DEV-3——`changeManufactureSolution` 只按「配方表里存在」放行，丢失内容包的
    `RequireRooms`/`RequireStages`；参考实现 `building/unlocks.ts#isFormulaUnlocked` 的真实语义是
    「房间类型的**曾达最高等级** ≥ RoomLevel 且当前该类型房间数 ≥ RoomCount」「关卡通关星数 ≥ Rank」（降级不回退）。
  - 实现：新增 `crates/dtnext-rules/src/formula_unlock.rs`（`RoomRequirement`/`StageRequirement`、`room_unlock_snapshot`、
    `requirements_satisfied`、两个解析函数），制造站与加工站共用；曾达等级 = max(当前槽位等级, `dnExt.building.maxLevelReached`)。
    `ManufactFormula` 增加两张要求表，`change_manufacture_solution` 解锁不满足时 no-op（不结算已产出、不切换）；
    `workshop_synth::formula_unlocked` 改走共享实现，合成行为不变。`Weight` 只影响客户端默认配方的加权抽取，服务端不消费。
  - 验证：真实存档（3 台制造站 + 加工站降到 L1、无 dnExt）+ 冻结 1760000000、端口 8819、快照 0：**44 项断言全绿**——
    全体 L1 时 L3 配方被拒（空 delta、`outputSolutionCnt=1` 不结算、`3263` 不入账）；切到 L1 配方成功并**先结算**产出（`3003` 2140→2141）；
    升 L2 完成后 L3 配方仍被拒；升 L3 完成后接受；**再降回 L1 后仍接受**（dnExt 曾达等级 = 3）；
    加工站 L1 时 L3 配方 `results:null` + 空 delta，L1 配方成功（`3131` +1、`3112` 1948→1946、龙门币 -800）；缺参 400、未知槽位/未知配方空 delta、无 secret 401。
    `snapshot_interval_ms=0` kill -9 后同 WAL 重启 `pending_records=148`、stderr 0，building/inventory/status sha `f9f5ed6f2fc00b3d` 逐字节一致，
    重放后 L1 仍是「曾达 L3」→ L3 配方继续接受。
    release 延迟（40 次）：changeManufactureSolution 成功 1.30 / 3.46ms、拒绝 0.91 / 1.18ms、workshopSynthesis 1.07 / 1.42ms。
- 第九十一切片：会客室线索搜集速度与定时产出（building 语义对齐，契约保持 310 端点 / 309 覆盖）：
  - 动机：`docs/audit/building.md` DEV-7——`/building/getDailyClue` 固定每日 1 条，会客室等级、在岗干员、宿舍氛围与后勤技能完全不参与；
    且 `room.dailyReward` 一旦写入永不清（真实存档 `dailyReward=null` 且自有库存 8 张，说明官方每日边界会重置）。
  - 口径（PRTS《罗德岛基建/会客室》+ 参考实现 `clue-speed.ts` + 内容包实测）：每份线索基础 20 小时（`CLUE_BASE_SECONDS=72000` 秒）；
    进度点 = 经过秒数 × 速度，速度为 `GatheringSpeed(100) × 效率`；效率 = 会客室等级基础 **107/109/111%**（`MeetingData.Phases` 只有 100 的刻度，
    三档效率来自 `MEETING_PHASE_EFFICIENCY`）＋ 宿舍总氛围 ≥2000/3000/4000 的 +5/10/15% ＋ 每名在岗干员（4/5/6★ +2/4/5%，
    精一/精二 +8/16%，非涣散 +5%）＋ 会客室后勤技能百分数（同技能族取最高、按干员加算；`meet_spd&exchange` 仅线索交流中生效，
    「只有自身处于工作状态」「与其他干员一起工作」按在岗人数门控）。
  - 实现：`clue.rs` 新增 `meeting_speed`/`accrue_meeting`/`MeetingSpeed`/`MeetingAccrual` 与 `CLUE_BASE_SECONDS`/`MEETING_PHASE_EFFICIENCY`；
    基建 tick 对每个会客室槽位先落每日边界，再按 `processPoint += elapsed × speed` 推进，满库时进度夹在阈值（第 11 份滞留、腾位后自动入库），
    每产 1 张 +20 信用并刷新 `pushFlags.hasClues`；产出用 `(uid, now, 库存数)` 派生的确定性伪随机，WAL 重放逐字一致。
    `dailyReward` 按 UTC+8 的 4:00 日界清理（日序号放 `dnExt.clue.day`），`getDailyClue` 先落边界再判「已领/空会客室/满库」。
  - 勋章稀有度修正：`character_table.Rarity` 是整数枚举（TIER_1=0 … TIER_6=5），`medal_progress` 原先按 `"TIER_N"` 解析恒失败；
    改为 `rec.i64("Rarity")` 0 基读取（与 `UnlockParam` 阈值同口径）。本包 `GotChars` 全是分号列表形态，该数值分支暂无勋章命中，
    但修正后换包/新数值形态不会静默失效。
  - 验证：真实存档（MEETING `slot_36` 补到 10 张、`speed=0`、`processPoint=6,408,000`、`lastUpdateTime=NOW-3600`、`dailyReward` 赃对象、
    `dnExt.clue.day` 为前一日；角色 213/160 各带 25% 会客室技能、宿舍总氛围 20000）+ 冻结 1760000000、端口 8821、`snapshot_interval_ms=0`：
    **49 项断言全绿**（A 15 / B 23 / C 11）。speed 由陈旧 0 重算为 **220**（=1.11+0.15+0.18+0.26+0.50）；满库时进度夹到阈值 **7,200,000**、
    不产第 11 份、信用不变、赃 `dailyReward` 被清空；删 1 张后下一次 tick 立即产出、进度归零、+20 信用、`hasClues=1`；
    满库时 `getDailyClue` 空增量，腾位后领取成功（`dailyReward` 变对象、+20 信用），重复领取空增量；`dnExt` 从不出现在 syncData。
    kill -9 三次同日志重启（纯 WAL）：`pending_records` 3 → 15，重建后 `speed`/`processPoint`/库存/social/每日线索逐值一致，两轮领取仍幂等。
    release 延迟（40 次）：syncData p50 16.66 / p95 24.10ms、`/building/sync` 2.72/5.21ms（191,838B）、`getDailyClue` 0.96/1.73ms（48B）。
  - 已知取舍：`FriendSlotInc`（好友位 10/20/35）未接（好友/社交图缺失，先记录）；`hasClues` 仍是「库存里有未使用线索」的粗粒度推送位，
    官方在 8 张线索时为 0（真实存档），偏差仅影响红点；「每个招募位」类技能依赖人力办公室招募位数，当前不计。
- 第九十二切片：关卡解锁条件与解锁链（battle 语义对齐，契约保持 310 端点 / 309 覆盖）：
  - 动机：`docs/audit/battle.md` DEV-1（第 2 条）——`battleStart` 的解锁前置校验用「枚举原值」当 state 下限、
    `battleFinish` 的 `unlockStages` 恒空（`/quest/finishStoryStage` 也一样，虽然响应字段已存在）。
  - 口径（PRTS + 内容包 + 参考实现三方辨别）：`StageData.UnlockCondition[]` 是 `{StageId, CompleteState}`，
    `CompleteState` 取 `enum__Torappu_PlayerBattleRank`（FAIL=1 / PASS=2 / COMPLETE=3），与 `dungeon.stages[].state`
    同尺度（1 = 失败过、2 = 二星通关、3 = 三星通关）⇒ 下限就是枚举值本身。PRTS 佐证：1-2 的解锁条件写作
    「**2星通关 1-1**」，数据里对应 PASS(2)。参考实现 `requiredStateOf` 把 PASS→1、COMPLETE→2 **是错的**
    （它用官服满配存档「1662/1662 零违约」反推，但满配存档的前置关卡 state 全是 3，任何 ≤3 的映射都零违约，
    验证没有区分度）；本仓按枚举值判定，FAIL/ERR_ZERO 不参与判定（宁放过不误伤）。
  - 实现：`battle.rs` 新增 `UNLOCK_RANK_ENUM` 与 `required_state`（枚举名→下限，`resolve_stage` 解析
    `UnlockCondition` 时用它换算）；新增进程级 `UnlockIndex`（`ids` / `conditions` / `dependents`，首次使用约 18ms
    建一次，按内容包指针缓存）与 `scan_unlock_chain(state, package, anchor_stage, anchor_state)`：把「前置条件已满足
    且尚未入档」的关卡按表序写入默认条目（`noCostCnt`：id 含 `#f#`/`hard_`/`tr_` 为 0，否则 1），返回新解锁 id 列表。
    `StandardBattleFinishOutcome` 增加 `unlock_stages`；`battle_finish` 胜利分支（completeState 2/3）与
    `battle_finish_replay` 同一位置调用（WAL 重放确定性）；`/quest/finishStoryStage` 以锚点 state=3 调用。
    shard 把 `unlockStages` 接进 5 条标准战斗结算响应（campaignV2 / quest / charBuild addon / rune / vecBreak 进攻）。
  - 与参考实现的有意差异（写进 design/perf）：
    ① 只从**本次结算关卡的锚点**出发，而不是「全部无条件关卡 ∪ 整份存档的反向依赖」——后者会把内容包里 203 个
    尚未开放的活动玩法关卡（act1multi/act1arkhub/lt/st 等）一次性灌进存档；官方在活动开放时播种，本仓没有活动播种点；
    ② 条件判定用「存档命中 OR 锚点命中」，参考实现是两项**相加**（同一条件双计会让 `passCondition` 超过条件数、
    永不解锁，是其遗留 bug）；
    ③ `mainStageProgress` 不推进：内容包 `StageData.StageType` 全为 null（main_* 亦然），无法区分 MAIN/SUB。
  - 验证：真实存档种子（删 `main_01-02`/`tr_12`、`main_01-01.state=1`；冻结 1760000000、端口 8825、
    `snapshot_interval_ms=0`）：**44 + 6 项断言全绿**——未解锁的 `act10d5_02`（需 `act10d5_01` PASS）开战 result 1 /
    空 battleId / 不扣理智 / 不写 startTimes；`main_01-02`（需 `main_01-01` PASS=2）在 state=1 时被拒（参考实现会放行）；
    打 `main_01-01` 三星后响应 `unlockStages=["main_01-02"]`、sync 出现默认条目（state 0 / noCostCnt 1 / startTimes 0）、
    关卡数 1920→1921（只 +1，不灌活动关）；campaignV2 通道二星 `main_02-03` → `unlockStages=["tr_12"]`、关卡数 1922；
    重复结算 result 1、坏 data 400、无 secret 401。kill -9 后同 WAL 重启 `pending_records=8`、stderr 0，
    `dungeon` 分区 sha `3885a090cc47a5c9` 逐字节一致（含两条新解锁关卡），重放后 6 项断言全绿。
    release 延迟（40 次）：`/quest/battleStart` p50 0.82 / p95 1.87ms、`/quest/battleFinish` 4.11 / 6.08ms（含解锁链扫描）。
  - 已知取舍：`unlockStagesObject`（有前置分支的状态对象）仍为空（客户端只用于提示动画）；`stageStartConds`（开局条件，
    如 8-16 需阿米娅精二）与 `apProtectZoneInfo` 时段仍未接；不播种「无条件关卡」是有意为之（见上）。
- 第九十三切片：勋章模板扩展（关卡通关 / 剿灭 / 干员密录 / 剧情组）：
  - 动机：`medal_progress.rs` 原先只覆盖 9 个「计数型」模板（等级、天数、干员数、潜能、技能专精、信赖、任务、集齐章），
    勋章表实际约 150 种模板、1679 枚勋章，其中最大的四族 `CharStoryUnlock` 396 / `PassStageSome` 205 /
    `CampaignsComplete` 37 / `UnlockStoryGroup` 21 完全没有推进逻辑。
  - 方法：把内容包勋章表整表导出，与真实存档 1190 枚勋章（694 枚已达成）逐枚对拍，先定语义再写代码；
    四个模板的字段来源与目标位都以「对拍零违约」为准（`docs/audit/summary.md` 四之十）。
  - 语义：`PassStageSome` 参数 [要求 state, 分号分隔关卡列表, 目标数]，进度 = 列表内 `dungeon.stages[id].state >= state` 的关卡数，
    `#f#` 后缀是**独立关卡 id**（stage_table 里真有 `main_00-01#f#`）；
    `CampaignsComplete` 参数 [剿灭图 id]，条件 `campaignsV2.instances[id].maxKills >= 400`（PRTS 剿灭满击杀 400），官方 `val=[]` 只点 `fts`；
    `CharStoryUnlock` 参数 [干员 id, 密录组 id]，数据在 `troop.addon.<charId>.story.<storyId>.fts > 0`（不是 storyreview）；
    `UnlockStoryGroup` 参数 [剧情组 id]，进度 = `storyreview.groups[g].stories` 条数，目标沿用存档 `val[0][1]`（组内只存已解锁条目，导不出目标就不回算）。
  - 同时修掉第八十四切片的两处遗留：进度不再被夹到目标位（官方会保留超出目标的真实计数，如 `66/30`）、
    已达成（`fts>0`）的勋章不再改写 `val`（官方达成后冻结该值）。
  - 验证：真实存档 + 冻结 1760000000、`snapshot_interval_ms=0`，端口 8831/8833：**种子 A 15 处变化**（12 枚新达成 =
    11 枚活动 `PassStageSome` 补发 + `joingame_06`，3 枚推进），断言「已达成勋章零改动、进度不下降、二次同步无 medal 增量」全绿；
    **种子 B（回退 5 枚勋章）19 处变化**逐项命中：`camp_permanent_01`/`story_kroos_1` 只点 `fts` 且 `val` 保持 `[]`、
    `activity_7mini_01` `[[6,6]]`、`stage_normal_12` `[[1,1]]`、`hidden_13mini_01`（组内 0/6）不误判。
    kill -9 后同 WAL 重启 `pending_records=3`、stderr 0，`medal` 分区 canonical sha `298e5567111153d5…`（110,124B）逐字节一致，
    重放后二次同步仍无 medal 增量。release 延迟（40 次）：syncData p50 24.25 / p95 32.70ms（比第八十一切片 16.66/24.10 多约 8ms，是勋章回算的固定成本）。
  - 已知取舍：11 枚活动 `PassStageSome` 勋章会在首次同步被「按状态补发」（我们从事件驱动改为状态回算，活动重开窗口的进度会被一次性补齐）；
    20 枚官方已达成但存档没有活动关卡记录（39side/38side/act3break 等）无法回算、保持存档原值；
    `PassTower`/`Building*`/`RecruitCount`/`Activity*`/`Crisis*` 等模板仍缺数据源，留待后续。
- 第九十四切片：勋章 PassTower 模板（保全派驻通关 / 应急 / 隐藏章）：
  - 动机：`medal_progress.rs` 第九十三切片后仍有 59 枚 `PassTower` 勋章不推进，而内容包的塔表直接给出了三枚勋章 id
    （`climb_tower_table.towers[id]` 的 `MedalId` / `HardModeMedalId` / `HiddenMedalId`），可以完全按数据驱动，不必猜参数。
  - 语义：`UnlockParam = [塔 id, 勋章类别, 困难标记]`——类别 0 + 困难 0 = 普通通关章（`tower.outer.towers[id].best >= 普通层数`），
    类别 0 + 困难 1 = 应急通关章（`hardBest >= 困难层数`），类别 1 = 隐藏章（「如果保全工作没有出现失误」）。
    真实存档 15 座塔逐一核对：`best=6` 的 8 座全部有普通通关章、`best<6` 的三座都没有，隐藏章与普通章独立（塔 05/08/11/13/14/16 有、15/17 没有）。
  - 隐藏章的「没有出现失误」在官方存档里没有记录位：本仓由塔的结算路径把「整局零失败通关」写进服务端专用分区
    `dnExt.tower.noMistake.<towerId>`（`createGame` 清零本局失败计数、`battleFinish` 失败时 +1、通关最后一层且计数为 0 时置 1），
    勋章引擎只读该标记。这样既不下发客户端，也能随 WAL 重放确定性复演。
  - 验证：真实存档种子（把 `tower_n_06`/`tower_n_07` 进度与三枚勋章清零）、冻结 1760000000、`snapshot_interval_ms=0`、端口 8841：
    **干净通关 `tower_n_06` 全 6 层**（含副神卡轮次与结算）→ `best=6`、通关章与隐藏章 `fts` 都变正、`val=[[1,1]]`；
    **`tower_n_07` 先失败一层再通关** → `best=6`、通关章发放、**隐藏章保持 `fts=-1`/`val=[[0,1]]`**；
    `dnExt` 全程不出现在 `syncData` 响应里。kill -9 后同 WAL 重启 `pending_records=57`、stderr 0，隐藏章 `fts` 逐值保持、
    通关章/进度一致，第二次同步无 `medal` 增量。release 延迟（40 次）syncData p50 24.37 / p95 34.98ms（与第九十三切片的 24.25/32.70 持平）。
  - 顺手修正：`settleGame` 的应急模式通关不再同时抬高普通 `best`（普通/应急进度分开记，与官服一致）。
  - 已知取舍：塔已从内容包下架（`tower_n_01..04`）时无法回算层数，保持存档原值；隐藏章只从本切片之后的对局开始记录（历史对局无法追溯）。
- 第九十五切片：勋章模板扩展二期（限时获得 / 危机合约评价）+ 勋章表全量回算：
  - 动机：`medal_progress.rs` 覆盖 14 个模板后，`GotCharsBeforeTime`（57 枚）、`GotItemBeforeTime`（51 枚）、
    `CrisisStageScoreSome`（36 枚）三个大族仍不动；同时引擎只遍历存档里**已有**的勋章条目，导致官方还没写过条目的勋章永远无法补发。
  - 语义（先用内容包参数 + 真实存档 1190 枚逐枚对拍确定）：`GotCharsBeforeTime` 参数 [干员 id, 截止时间]，
    进度 = 「该干员最早 `troop.chars[].gainTime` ≤ 截止时间」（57/57 一致）；`GotItemBeforeTime` 参数 [数量, 物品 id, 截止时间]，
    物品获得时间取 `skin.skinTs` / `background.bgs[].unlock` / `avatar.avatar_icon[].ts`（21/21 一致，家具类无时间戳不回算）；
    `CrisisStageScoreSome` 参数 [赛季, 关卡（轮换地点是分号列表）, 评价类型, 门槛]，常驻地点比 `crisis.season.<season>.permanent.point`、
    轮换地点比 `temporary.point`（常驻 24/24 一致；轮换 12 枚里 8 枚的历史分数已被存档清空，无法回算）。
  - 引擎改造：改为遍历**内容包里的全部 1679 枚勋章**（不再只看存档已写条目），但只在「达成」时补建条目（半程进度不凭空创建，
    避免首次同步给真实存档补出几十个 0 进度条目）；补建条目按官方形状 `{id,val:[],fts,rts:-1}`；
    勋章表解析结果按内容包指针缓存（`MEDAL_DEFS`），把每次 syncData 的解析开销从逐枚查表降到一次。
  - 验证：真实存档种子 A（端口 8851）—— 首次同步 16 处变化（15 处既有补发 + 集齐章 `medal_stage_complete_02` 补建），
    断言「补建条目全部是已达成」「二次/三次同步无 medal 增量」；种子 B（构造触发条件，端口 8853）—— 限定干员章、时装章、
    常驻 S 评价章、轮换 S 评价章全部发放，`[[1,1]]` 逐值正确；未达成的干员章（未拥有干员）与 SS 评价章（门槛 16）保持未达成。
  - WAL：kill -9 后同日志重启 `pending_records=49`、stderr 0，`medal` 分区 canonical sha `2713515cb19d3dbf…`（1193 枚）逐字节一致，
    重放后二次同步仍无 medal 增量。
  - 延迟（release ×40）：syncData p50 13.97 / p95 18.87ms（上一片 24.37/34.98 —— 勋章表缓存把回算成本压回去了）。
  - 已知取舍：`RecruitCount`（12 枚）缺累计招募计数、`Building*`（18 枚）缺生产计数器、`ActivityCoinCost`（45 枚）缺活动代币消耗记录，
    继续保持存档原值；`GotItemBeforeTime` 里家具（4 枚）没有获得时间戳、数量 >1 的条目语义不明，均不回算；
    轮换地点的「当前轮换分数」本仓危机内核尚未维护（`temporary.point` 由客户端/存档带入）。
- 第九十六切片：任务进度事件总线（经济/基建类日常任务接线）：
  - 动机：任务引擎此前只在登录刷新与战斗胜利时推进进度，日常任务里「购买商品 / 公开招募 / 制造产出 / 交付订单 / 加工站合成」
    五类模板从不推进 —— 真实存档里 `daily_5816..5825` 这些日常任务因此永远停在 0 进度。
  - 语义（参考实现 `mission/templates/{economy,building,char}.ts` 分支口径 + 内容包参数）：
    `BuyShopItem` 分支 0 = LS/HS/ES 购买各计 1、分支 1 = 信用商店（SOCIAL）计 1、分支 3 = 信用商店按花费社交点累计；
    `NormalGacha`/`BoostNormalGacha` 分支 0 = 公开招募开始 +1；`ManufactureItem` 分支 1 = 任意产出按数量累加、
    分支 0/2 = 指定物品（`#` 分隔集合）按产出数量累加；`DeliveryOrder` 分支 0/1 = 交付单数累加；
    `WorkshopSynthesis` 分支 0 = 指定产物按产出数量累加。
  - 实现：`crates/dtnext-rules/src/mission.rs` 新增通用 `add_progress_where`（模板 + 谓词过滤，其余条件与 `add_progress` 一致：
    只推进进行中/已解锁/未满的任务）与 `add_progress_branch`；对外 5 个事件入口 `on_recruit_start` / `on_shop_purchase` /
    `on_manufacture_settle` / `on_delivery_order` / `on_workshop_synthesis`。接线点全部落在规则层（live 与 WAL 重放共用同一函数，
    所以进度增量天然可重放）：`recruit::normal_gacha`、`shop_buy::buy_store_good`（普通档位与 PROGRESS 档位两处）、
    `workshop_synth::workshop_synthesis`；基建两族在 shard 层 live/replay 两处调用（`settle_manufacture` / `delivery_order` / `delivery_batch`）。
  - 验证（真实存档种子 + 冻结 1760000000 + 端口 8861，`snapshot_interval_ms=0` 纯 WAL，27 项断言全绿）：
    首同步触发 DAILY 重置后 `daily_5816`（BuyShopItem）/5817/5821/5822 为进行中、5818/5823 因前置任务未领而处于锁定（链式解锁正确）；
    买信用商店商品 → 5816 = 1/1、社交点 58→8；公开招募 → 5817 = 1/1、招聘许可 112→111；
    领取 5817 后 5818 解锁（state 2），再抽一次 → 5818 = 1/3；交付订单 → 5822 = 1/1，领取后 5823 解锁；
    制造站结算 → 5821 = 1/1；连续交付 5 单 → 5823 = 5/5（目标封顶，不再增长）。
  - WAL：kill -9 后同日志重启 `pending_records=23`、stderr 0，6 条任务进度 + 社交点/招聘许可逐值一致；
    重放后再交付不再增长（封顶语义幂等）。
  - 延迟（release，回环 HTTP）：normalGacha p50 2.70 / p95 3.84ms、deliveryOrder 2.76 / 3.57ms、
    settleManufacture（无产出早退）0.46 / 0.70ms、syncData 22.46 / 56.50ms（与上一片同量级）。
  - 已知取舍：进度增量是「事件驱动」而非状态回算，所以只对本切片之后发生的动作生效（历史日常任务不追溯）；
    `RecoverCharBaseAp`、`VisitBuilding`、`ReceiveSocialPoint`、`GainIntimacy`、`UpgradeChar` 等模板仍未接线（下一刀）；
    `deliveryBatchOrder` 按「成功交付的房间数」累计（响应按房间聚合，拿不到逐单数量），批量交付的日常进度会略低于按单计。
- 第九十七切片：任务进度事件总线（干员养成 / 社交 / 信赖类日常任务）：
  - 动机：第九十六切片接了经建类五族模板后，日常任务里「升级干员 / 精英化 / 技能升级 / 领取社交点 / 获得信赖」
    这五族仍然从不推进（真实存档里对应的 daily_58xx 在参考实现中已完成、本仓永远停在 0）。
  - 语义（参考实现 mission/templates/char.ts 分支口径 + 内容包参数）：
    UpgradeChar 分支 0 = 任意干员升级事件 +1；分支 1 = 升级后 evolvePhase >= Param[2] 且 level >= Param[3] 各计 1；
    EvolveChar 分支 1 = 目标 evolvePhase >= Param[2] 计 1（Param[0] 恒为 1）；
    UpgradeSkill 分支 0 = 每次技能升级 +1、分支 1 = 按目标等级累加；
    ReceiveSocialPoint 分支 0 = 按领取点数累加、分支 1 = 每次领取 +1；
    GainIntimacy 分支 0 = 按获得信赖点数累加（Param[1] 是目标总量，如 daily_4819 = [0,5]）。
  - 实现：mission.rs 新增 5 个事件入口 on_char_upgrade / on_evolve_char / on_upgrade_skill /
    on_receive_social_point / on_gain_intimacy（复用第九十六切片的 add_progress_where / add_progress_branch，
    只推进进行中 + 已解锁 + 未满的任务）。接线点：char_growth::upgrade_char（升级成功后按新等级/阶段复判分支 1）、
    char_growth::evolve_char、char_ops::upgrade_skill、social_ops::receive_social_point（签名加
    package: Option<&Package>，shard 的 live 与 WAL 重放两处调用点同步传包）、
    battle.rs 战斗胜利与重放的出战干员信赖循环（按 favor_gain × 出战人数 累加）。
  - 验证（真实存档种子 + 冻结 1760000000 + 端口 8865，snapshot_interval_ms=0 纯 WAL，**A 段 30 项 + B 段 13 项全绿**）：
    首次同步触发 DAILY 重置后 5814（UpgradeChar 目标 1）/5815（ReceiveSocialPoint）/5819（GainIntimacy 目标 5）为进行中；
    对 1 级干员用经验卡升级 → 5814 = 1/1、干员 level 2；对满级 3★ 干员精英化 → guide_28（EvolveChar）= 1/1、phase 1；
    技能 1→2 → guide_2（UpgradeSkill）= 1/1；领取昨日社交点（2+3=5）→ 社交点 58→63、5815 = 1/1；
    main_00-01 出战 1 人三星 → 5819 = 5/5（信赖 6 点封顶目标）、关卡 state 3、干员信赖上升；坏 JSON 400、无 secret 401。
  - WAL：kill -9 后同日志重启 pending_records=13、stderr 0，五条任务进度 + 干员等级/阶段 + 社交点 + 理智 +
    关卡状态 + 信赖逐值一致；重复领取社交点空增量（幂等）。
  - 延迟（release，回环 HTTP ×40）：syncData p50 15.05 / p95 19.82ms、upgradeChar 2.56 / 4.64ms、
    upgradeSkill 0.56 / 1.06ms、evolveChar 0.53 / 0.73ms、receiveSocialPoint 0.54 / 0.79ms。
  - 已知取舍：UpgradeChar 分支 2（按累计经验累加）未实现；BoostPotential / CharIntimacy / HasEquipment /
    SquadFormation / EditBusinessCard / SetAssistCharList / ChangeSquadName 等模板仍未接事件；
    进度是事件累加，不追溯历史动作。
- 第九十八切片：任务模板二期（CharIntimacy 状态回算 + 八个状态事件模板）：
  - 动机：第九十六/九十七切片把事件类模板接到十族后，任务表里仍有「干员信赖人数」「升级潜能」「编队/改名/名片/助战/
    基建副手/送线索/访问基建/心情恢复」这些模板从不推进（真实存档对应 guide_3/10/11/12/15/22/30/42、daily_4826/4829
    在参考实现中已完成，本仓永远停在 0）。
  - 语义（参考实现 mission/templates/{char,social,building}.ts + 内容包参数）：
    CharIntimacy = 信赖百分比 ≥ Param[2] 的干员数 ≥ Param[1]（百分比由 favor_table 的 FavorFrames 换算 0-200，MaxFavor 缺省 25570）；
    BoostPotential 分支 1 = 目标潜能等级 ≥ Param[2]；SquadFormation / ChangeSquadName / EditBusinessCard /
    SetBuildingAssist / SendClue / VisitBuilding 各计 1 次；SetAssistCharList 用分支 1；RecoverCharBaseAp 按恢复的心情点数累加。
  - 实现：mission.rs 新增 favor_percent_of（读 favor_table）+ char_intimacy_value 挂到 evaluate_value；新增 9 个事件入口
    （on_boost_potential / on_squad_formation / on_change_squad_name / on_edit_business_card / on_set_assist_char_list /
    on_set_building_assist / on_send_clue / on_visit_building / on_recover_char_base_ap）。接线点：char_ops::boost_potential、
    quest::{squad_formation,change_squad_name}、business_card::edit_name_card（仅内容真变化时）、social_ops::set_assist_char_list、
    settings::set_building_assist、clue::send_clue（sendClueAuto 不计，对齐参考）、meeting_board::visit_building（入口无条件计）、
    building::tick 的 accrue_passive 心情恢复量；相关规则函数签名加 package，shard 的 live 与 WAL 重放两处同步传包。
  - 验证（真实存档种子 + 冻结 1760000000 + 端口 8869，snapshot_interval_ms=0 纯 WAL，**A 段 36 项 + B 段 17 项全绿**）：
    CharIntimacy 由首同步状态回算直接 1/1；八次动作分别点亮 guide_3（编队）/guide_10（名片）/guide_11（助战）/
    guide_12（信赖人数）/guide_15（改名）/guide_22（基建副手）/guide_30（潜能 1→2）/guide_42（送线索）；
    daily_4829（访问基建）= 1/1、daily_4826（char 1 心情 3600s 恢复）= 1/1；坏 JSON 400、无 secret 401。
  - WAL：kill -9 后同日志重启 pending_records=19、stderr 0，八条 GUIDE 进度 + 两条 DAILY 进度 + 潜能等级 + 编队名 +
    助战/基建副手 + 线索转收 + 心情值全部逐值一致（重复调用不再推进，幂等）。
  - 延迟（release，回环 HTTP ×40，p50/p95 ms）：syncData 14.01 / 15.40、squadFormation 1.61 / 3.46、
    changeSquadName 1.53 / 2.39、setAssistCharList 1.45 / 2.25、visitBuilding 1.47 / 1.83、sendClue 0.77 / 1.25、
    boostPotential 0.54 / 0.80、setBuildingAssist 0.51 / 0.85、editNameCard 0.53 / 0.79、building/sync 0.45 / 1.58。
  - 已知取舍：StageWithAssistChar（25 条）未做（battle_start 目前不接收 assistFriend、pendingBattle 也不存，需先扩战斗内核）；
    DiyComfort / CompleteStage 分支 2-4 / CostAp / StartInfoShare / TakeOverReplay / StageWithReplay / CompleteBreakReward /
    WorkshopExBonus / AccelerateOrder / HasEquipment / UpgradeSpecialization / Rlv2* 仍未接（`GainTeamChar` 已在第一百零二切片接入）；进度事件不追溯历史动作。
- 第九十九切片：战斗任务模板族（通关/助战/代理/接管/剿灭/理智消耗/击杀）：
  - 动机：前两轮把任务事件接到经济/基建/干员/社交/状态十三个模板族后，战斗类模板仍只支持「单关 ID 比较」
    （CompleteStage 113 条、StageWithAssistChar 25、StageWithReplay 1、TakeOverReplay 1、CompleteCampaign 1、CostAp 4、
    StageWithEnemyKill 49），真实存档里对应的 SUB/GUIDE/DAILY/SPECIAL_OPERATOR_WEEKLY 任务永远停在 0。
  - 语义（参考实现 mission/templates/stage.ts + 内容包参数）：
    CompleteStage 分支 0 = Param[1]（^ 分隔关卡列表）内 completeState≥2 各计 1、分支 2 = completeState≥Param[1]、
    分支 3 = 演习（isPractice）且 completeState≥2、分支 4 = 突袭关（stageId 含 #f#）且 completeState≥3；
    StageWithAssistChar = completeState≥2 且助战非空；StageWithReplay = isReplay；TakeOverReplay = 战报
    battleData.stats.autoReplayCancelled；CompleteCampaign = 剿灭关且 completeState≥2；CostAp = 开战按实际扣减的理智累加；
    StageWithEnemyKill 两种数据形状（[0,目标] 任意关单场击杀 / [0,关卡列表,目标] 指定关）按「单场最大击杀」取 max。
  - 实现：mission.rs 新增 `BattleMissionCtx`（stageId/completeState/kills/isPractice/isReplay/assistFriend/
    autoReplayCancelled/campaign/completeTimes）与 `on_battle_finish`、`on_cost_ap`（删除旧的 on_battle_win）；
    battle.rs 新增 `BattleStartOptions`（usePracticeTicket/assistFriend/isReplay），battle_start / mini_battle_start /
    battle_start_replay 改签名，凭证 pendingBattle 增 assistFriend 与 isReplay；结算在 complete_state≥2 时统一派发事件
    （演习分支同样派发——参考实现的 CompleteStage/CompleteStageAnyType 不受 isPractice 门控）；net→shard→kernel 三层透传
    assistFriend 与 isReplay，WAL payload 同步落这两个字段（重放可确定性复演）。
  - 验证（真实存档种子 + 冻结 1760000000 + 端口 8873，snapshot_interval_ms=0 纯 WAL，**A 段 35 项 + B 段 21 项全绿**）：
    wk_melee_1 二星 → sub_41（分支 0）+ daily_4801（任意关通关）+ daily_4806（单场击杀）+ soWeekTask_1（CostAp 10/500）；
    main_00-01 三星 → guide_4（分支 2）+ CostAp 16；演习 → guide_8（分支 3）；isReplay → guide_16；接管代理 → guide_19；
    camp_01 二星 → guide_21（剿灭）；助战 → daily_4813；main_00-01#f# → guide_40（分支 4）；坏 JSON / 坏战报 400、无 secret 401。
  - WAL：kill -9 后同日志重启 pending_records=26、stderr 0，11 条任务进度 + ap/practiceTicket/gold/exp + 4 关条目逐值一致，
    二次同步幂等、坏战报仍 400。
  - 延迟（release，回环 HTTP ×40，p50/p95/max ms）：syncData 17.50/22.45/66.96（1,312,416B）、quest/battleStart
    2.84/5.22/5.37、quest/battleFinish 3.05/4.68/7.26。
  - 已知取舍：CompleteStage 分支 2 的「累计次数」只能按一次结算 +1（存档无法区分离散场次）；#f# 变体关在本仓不可开战
    （测试种子直接给 main_00-01#f# 开战成功，但常规入口需客户端提供）；演习会同时推进 CompleteStageAnyType 等通用模板
    （对齐参考实现的事件派发顺序）；任务进度不追溯历史动作。
- 第一百切片：剩余任务模板族（DIY / 专精 / 加速 / 情报分享 / 加工副产物 / 击杀 / 回算）
  - 动机：审计后 mission_table 仍有 9 个模板从不推进：DiyComfort 14、HasEquipment 14、BattleWithEnemyKill 10、
    UpgradeSpecialization 5、UpgradePlayer 2、AccelerateOrder / StartInfoShare / WorkshopExBonus / CompleteBreakReward 各 1。
  - 回算模板（第一条来源）：HasEquipment = 精二干员身上「稀有度命中（内容包 Rarity 0 基枚举 → 任务参数 1 基星级）
    且装备等级命中」的件数；UpgradePlayer = status.level。
  - 事件模板（第二条来源，全部挂在 live/replay 共用的规则函数上）：changeDiySolution 成功后按舒适度派发
    （分支 0 达阈值 +1、分支 1 累加舒适度，按内容包参数而不是参考实现的两分支同义写法）；completeUpgradeSpecialization
    结算后分支 0 +1、分支 1 结算等级 >= Param[1]；/building/accelerateOrder 成功 +1；startInfoShare 写档后 +1；
    workshopSynthesis 有副产物时 +1（WorkshopExBonus，产物计数沿用既有的 WorkshopSynthesis）；campaignV2/getBreakReward
    全档已领时 +1（CompleteBreakReward）；战斗结算上下文新增 BattleWithEnemyKill（param 关卡列表命中 + 单场击杀取最大）。
  - 顺带修 bug：加工站实时路径与 replay_workshop_synthesis 都直接调 plan/apply，绕过了 rules 的 workshop_synthesis 包装，
    切片九十六的 WorkshopSynthesis 事件此前在实时与重放下都没有派发；本切片在 shard 两处补齐，并把副产物事件一并接上。
  - 验证：真实存档种子（GUIDE/SUB 全置已领取后点开目标任务；训练室待领取专精、加工站派驻高心情干员、复制家具抬高 DIY 舒适度、
    补专精材料）A 段 20 项断言 + kill -9 后同 WAL 重启 B 段 6 项 + 专精二次结算 C 段 3 项全绿；重启 pending_records=64、stderr 0。
  - 延迟（release ×40，p50/p95/max ms）：syncData 11.06/12.59/17.21、changeDiySolution 2.27/4.21/9.12、
    startInfoShare 1.97/2.65/2.76、accelerateOrder 0.70/1.05/2.09、workshopSynthesis 0.88/2.10/2.23、
    completeUpgradeSpecialization 0.55/0.89/3.64。
  - 取舍：GainTeamChar（需要势力全员收集判定与 team power 表；第一百零二切片已补）与 Rlv2*（rlv2 尚未实现）不做；HasEquipment 的
    任务链只验证链头（目标 1），2..5 目标由客户端任务链接管，链激活后的目标语义不在本切片范围。
- 第一百零一切片：勋章事件计数器（公开招募 / 制造产出 / 加工配方族 / 家具主题 / 活动代币）
  - 动机：勋章侧最后三族模板从不推进 —— `RecruitCount` 12 枚（公开招募奖章）、基建 `BuildingGotFurnitureThemeCount` 5 枚 /
    `BuildingManufactureProductTimes` 5 枚 / `BuildingWorkshopSynthesisGroupByID` 4 枚 / `BuildingRecycleProductCount` 4 枚、
    以及 `ActivityCoinCost` 45 枚。它们都需要「事件累计」，而存档里没有累计字段（真实官服存档只在勋章 val 里留下最近一次写入的进度，
    例如 `medal_player_recruitcount_09` = `[[4752,3000]]`、`medal_build_manunum_04` = `[[517,500]]`）。
  - 实现（服务端专用分区记录累计量，随 redb/WAL 持久化且不下发客户端）：
    - `dnExt.medal.counters.<key>`：事件计数器。钩子全部放在实时与 WAL 重放共用的规则函数里 ——
      `manufacture::settle_manufacture`（按本轮产出方案数）、`workshop_synth::apply_workshop_synthesis`（按 Excel `FormulaType` 族，
      首次把 `ManufactFormula/WorkshopFormula.formula_type` 读进结构）、`recruit::finish_normal_gacha`（公开招募领取 +1）、
      `template_shop::buy_good` 与 `buy_good_replay`（活动商店代币消耗，两条路径同口径）；
    - `dnExt.medal.baseline.<key>`：**冻结基线**。首次见到某计数器键时把存档里的官方累计进度（同族勋章 val 的最高值）写进 dnExt，
      之后一律用该值 —— 否则本引擎回算写回的「基线+计数」会在重启重放时再被当成官方历史加一次（实测活动代币 150 变 300）；
    - 家具主题数按「已拥有家具去重 `ThemeId` 数」回算（`furniture::FurnitureIndex` 新增 `theme_id`，2918 件家具中 2529 件有主题，
      真实存档 1424 件家具去重后 74 个主题）。
  - 验证（真实存档改造种子 + 冻结 1760000000 + 端口 8901，snapshot_interval_ms=0 纯 WAL，**42 项断言全绿**：A 25 / B 9 / C 5 / D 3）：
    A 段 —— 首批同步：招募章基线回算 4752/30（并冻结 fts）、家具主题 74/1、制造/加工/代币保持 0 不动、无回收章；公开招募领取后基线保持冻结（已达成章不改写）；
    制造 `slot_25` 结算产出 **99** 份方案 → `manunum_01` 99/1 达成并新补 `manunum_02` 99/25；加工 `formulaId=22`（F_EVOLVE）→ `workevolve_01` 1/1 达成；
    模板商店买 `act22sre_2`（150 币）→ `activity_22side_03` 150/2400、tshop 币 500→350；负例：重复领取 400、无 secret 401。
    B 段 —— kill -9 后同 WAL 重启（pending_records=9、stderr 0 字节）：招募/制造/加工/代币/家具主题逐值保持，二次同步幂等（基线冻结修复后不再翻倍）。
    C 段 —— 换种子（招募章清零、删除 02..12）验证计数器从 0 起：领取一次公开招募 → `recruitcount_01` 1/30、fts 仍 -1、重复同步不重复计数。
    D 段 —— 再 kill -9 重放：仍为 1/30（不会因重放翻倍）、无 dnExt 泄漏。
  - 延迟（release，回环 HTTP）：syncData 17.16/22.45ms（1,263,022B）、settleManufacture 0.56/3.01、workshopSynthesis 2.06/3.12、
    templateShop/buyGood 0.87/2.07（p50/p95；勋章回算含 74 主题遍历与计数器读取，落在历史噪声带内）。
  - 已知取舍：`BuildingRecycleProductCount` 的计数器与回算已就绪，但本仓尚未实现回收站（RECYCLE 房间）的生产结算，故真实进度无法推进；
    `ActivityCoinCost` 仅覆盖 `data/shop/templateShop.json` 里 13/45 个活动（其余活动的商店端点未实现）；
    家具主题按「拥有该主题任意一件」计数（官方「收集一套」更严格，参考实现同本口径）；已达成勋章的 val 保持官方冻结值不改写。
- 第一百零二切片：任务模板 GainTeamChar（势力全员收集，guide_43 / guide_48）
  - 动机：任务侧最后一个仍有数据可依的模板 —— `GainTeamChar` 共 2 条（`guide_43` param `["0","1"]`、`guide_48` param `["0","3"]`），
    此前完全不推进。真实存档里 `guide_43` = `state:3 / value:1 / target:1`、`guide_48` = `state:3 / value:3 / target:1`，
    说明**官方 `progress.target` 恒为 1，真实门槛在 `Param[1]`，value 会累计到门槛**（不能直接复用按 target 夹取的写节点逻辑）。
    参考实现（`mission/templates/char.ts` + `kernel/util/team-power.ts`）的语义是：干员属于哪些势力由 `mainPower` 的
    nationId/groupId/teamId 决定（一个干员可同属国家/组织/小队），**获得干员时**对「全部成员都已拥有」的势力各计 1。
  - 实现：`handbook_team_table.HandbookTeams` 47 个势力、`character_table.Characters` 1403 名干员中 441 名有归属、非空势力 45 个，
    做成按内容包指针缓存的势力成员索引（`MainPower` 子表 + `SubPower` 列表 + 兼容直接 `NationId/GroupId/TeamId` 字段）；
    回算 `evaluate_value(GainTeamChar)` = 全员收集达成的势力数（按 `Param[1]` 封顶），事件入口 `on_gain_team_char` 挂在
    `char_grant::grant_char`（全仓唯一的「发干员」出口，覆盖邮件/抽卡/招募/仓库兑换）；写节点改用 `set_team_char_node`，
    保留官方 `target:1` 形状、value 允许涨到 `Param[1]`（顺带修掉 `set_node` 把 value 夹到 target 导致 value 永远只到 1 的问题）。
  - 验证（真实存档种子：7 个「已全员收集」势力各删一名成员使 completed=0；邮件种子两封 CHAR 附件；冻结 1760000000；纯 WAL）：
    **25 项断言全绿** —— 首同步 `guide_43`/`guide_48` 均 0/1；领邮件 `char_346_aosta`（补齐 chiave）→ `guide_43` 1/1、`guide_48` 1/1（target 仍 1）；
    重复领取不涨；再领 `char_179_cgbird`（补齐 followers）→ `guide_48` 2/1、`guide_43` 封顶 1；畸形 body 400、无 secret 401。
    kill -9 后同 WAL 重启 `pending_records=6`、stderr 0，2 名新干员与任务进度逐值保持、重复领取幂等。
    **oracle 对拍**：不做裁剪的真实存档（317 干员、7 个势力已全员收集）把两条任务重置为进行中后回算得 `guide_43` 1/1、`guide_48` 3/1，
    与官服存档的 value 1 / 3 完全一致。
  - 延迟（release ×40，p50/p95 ms）：syncData 24.66/32.23（裁剪种子）、40.11/45.59（未裁剪种子，1.31MB 全量下发）、
    getMetaInfoList 2.51/4.58、listMailBox 2.61/3.13、receiveMail 4.70/5.49。
  - 取舍：势力归属只按 `mainPower/nation/group/team` 判定（沙盒/联动等特例势力不单独处理）；进度不追溯历史获得动作
    （回算只统计「当前已全员收集」的势力数）；`GainTeamChar` 的 value 允许超过官方 target 是本模板的既有形状，不视为异常。
- 第一百零三切片：信用商店每日轮换（信用交易所动态商品）
  - 动机：审计 economy D1 —— `/shop/getSocialGoodList` 直接下发 2021-11-06 的静态 10 件（goodId 前缀 `SOCIAL20211106_`），
    当日买完不再补、跨日也不换；官方信用交易所每日 04:00 刷新 10 件（1 件干员合同 + 9 件随机物资，合同换满 6 信物后为 10 件物资）。
  - 数据与语义：商品不在内容包里（`shop_client_table` 只有干员解锁组与展示元数据），常规物资池取 `data/shop/credit-shop-rows.json`
    的 7 行「并列随机抽取项」；按当天日期种子（`SOCIAL<YYYYMMDD>` 字符串哈希 → 线性同余）抽 10/9 件，Fisher-Yates 选 3..7 件打折，
    折扣以 -50%/-75% 为主，仅「允许特价」的物资（龙门币×1800/3600、基础/初级作战记录）约 3%/6% 概率出 -95%/-99%，多特价只留 1 个，
    折扣高者排前；每件当日限购 1 次。干员合同取 `shop_client_table.CreditUnlockGroup` 两组按序第一个未满 6 信物的干员，
    价格按**累计信用消费**档位（PRTS 价格表 100/120/140/160/…/300），占第 1 栏位、剩余数 = 6 - 已购信物。
  - 实现：新增 `crates/dtnext-rules/src/credit_shop.rs`（候选池加载 + 日期种子 RNG + 合同/物资生成 + 每日重置）；
    `ShopTables` 加载 `credit-shop-rows.json`，社交列表改走动态生成（候选池缺失时退回静态基座）；
    `buySocialGood` 先做每日重置再按当天商品校验，干员合同总量由 `shop.SOCIAL.charPurchase` 控制（`info` 只作当日展示，
    避免「剩余量」与「当日计数」叠加误拒）；`syncData` 与其 WAL 重放都跑 `refresh_daily`，日序号记 `dnExt.shop.socialDay`。
  - 验证（真实存档种子：socialPoint 5000、清空 charPurchase、保留陈旧 curShopId/info；冻结 1760000000；纯 WAL）：**64 项断言全绿**。
    A 42：curShopId/info 重置；首屏 10 件 = 1 合同 + 9 物资且两次列表逐字节一致；折扣与价格自洽且降序；合同 100 信用 → charPurchase/累计消费/当日记录；
    重复购买价格随累计消费升档；普通商品当日限购 1 次；未知商品 result 1、count 0 → 400、无 secret 401；买满 6 个后合同换成下一位干员（char_187_ccheal）。
    B 9：kill -9 后同 WAL 重启 `pending_records=11`、stderr 0，余额/信物/累计消费/当日记录逐值保持，同一天商品与重启前逐 id 相同、合同剩余 5、当日已买再买 result 1。
    C 13：换到次日配置重启，curShopId 换新、info 清空、信物与累计消费保留、10 件 goodId 全部换新且与前一天零重复、跨日再买成功并累加。
  - 延迟（release，回环 HTTP）：syncData p50 33.76 / p95 45.30ms（1.31MB）、getSocialGoodList 1.05 / 2.26ms（2,196B）、buySocialGood 1.19 / 6.58ms。
  - 取舍：合同价格用「存档累计信用消费」（官方口径），参考实现按「已购信物档位推导」只作缺字段兜底；每日重置挂在 syncData 与购买入口（读端点不写档）。
- 第一百零四切片：限定商店当期卡池生成（economy D2）
  - 动机：审计 economy D2 —— `/shop/getLMTGSGoodList` 直接下发 2021 年静态夹具 5 件（`LIMITED_23_0_1_*`，代币 `LMTGS_COIN_2301`），
    内容包 `shop_client_table.LimitedShopSchedule`（27 条池→`LMTGSId`/`StartTime`/`EndTime`）0 引用 → 当期池代币对不上，非当期池商品用旧代币无法购买。
  - 数据与语义：内容包只给「池 → 寻访数据契约」映射，商品清单由服务端按当期 LIMITED 池生成（参考 `fes.ts` 的 `buildLMTGSGoodList`）：
    当期池 = 开放窗口覆盖 now 的一期，窗口空档期回退「最近已开放」的一期（数据版本落后的兜底）；本池 UP 六星 300 契约、UP 五星 75 契约、
    历史限定六星（全部 LIMITED 池按开放时间升序去重）最多 4 个各 300 契约；`goodId = <poolId>_<序号>`、`availCount = -1` 不限购；
    静态表只保留当期池前缀的商品、与自动生成按 goodId 去重（自动在前）。
  - 实现：新增 `crates/dtnext-rules/src/limited_shop.rs`（当期池选择、UP/历史清单、商品生成、静态合并、`find_good`）；
    `GachaTables` 加 `limited_pools` / `current_limited_pool`（按 `open_time` 排序）；`/shop/getLMTGSGoodList` 与 `buyLMTGSGood` 共用同一份清单
    （列表与购买口径一致，购买按 `good.price.id` 扣对应池寻访数据契约，`CHAR` 走 `grant_rewards` 入队）。
  - 验证（真实存档种子 + 冻结 1762500000 落在 `LIMITED_67` 窗口 1761951600..1763150399，端口 8911；回退路径端口 8913 冻结 1760000000）：**38 项断言全绿**。
    A 25：7 件商品 `goodId = LIMITED_67_0_1_1..7`、UP 六星 `char_1045_svash2`/`char_1046_sbell2` 各 300、UP 五星 `char_4211_snhunt` 75、
    历史 `char_113_cqbw`/`char_400_weedy`/`char_391_rosmon`/`char_311_mudrok` 各 300，代币全为 `LMTGS_COIN_6701`、窗口与池配置一致、两次列表逐字节一致、
    旧池静态商品不再下发；买 1 件契约 1000→700 + `shop.LMTGS.info` 记录 + 干员入队；不限购连续买到 400→100；余额不足 `result 1`；未知商品/旧池商品 `result 1`；
    `count 0` → 400、畸形 JSON → 400、无 secret → 401。
    B 4：kill -9 后同 WAL 重启 `pending_records=8`、stderr 0 字节，契约余额 100、`info` count 3、列表稳定、余额不足仍拒绝。
    C 9：无活跃池时回退 `LIMITED_64_0_1` → 7 件、代币 `LMTGS_COIN_6401`、UP 六星 `char_1044_hsgma2`/`char_4202_haruka`、UP 五星 `char_4203_kichi` 75，购买成功 1000→700。
  - 延迟（release，回环 HTTP，40 次）：getLMTGSGoodList p50 0.83 / p95 1.88ms（1,767B）、buyLMTGSGood 0.87 / 3.05ms（1,039B）。
  - 取舍：静态表只按当期池前缀过滤（官方也不展示非当期池商品）；空档期回退「最近已开放」一期是数据版本落后的兜底，官方空窗期是否展示无法从离线包判定；
    寻访数据契约余额在 `consumable`（`LMTGS_COIN` 属 consumable 型），真实存档里的历史契约实例均为空。
- 第一百零五切片：签到月卡订阅奖励 + 改名卡昵称校验（session DEV #4/#5）
  - 动机：审计 session TOP10 第 4/5 条——签到响应里的 `subscriptionRewards` 恒为空（月卡玩家每天少 200 合成玉 + 1 瓶理智顶液），
    改名卡 `result` 恒 0（昵称非法也回成功且卡已扣）。两处都只差「读对数据 + 校验顺序」，与参考实现可对拍，遂一并修掉；
    economy D8（GP 礼包目录）/D9（限定十连券）在参考实现里都没有实现，缺权威语义，本轮不做。
  - 数据与语义：内容包 `checkin_table.MonthlySubItem` 是 `dict<string, list<MonthlyDailyBonusGroup>>`（容器类
    `clz_Torappu_MonthlyDailyBonusGroup`、值类型 `dict__string__list_...`，主键索引 offset 指向**值向量起点**）；`CurrentMonthlySubId="mCard_1"` 有 2 档：
    `mCard_1_1`（start 631137600 / end 1651348799，4003×200 + `ap_supply_lt_60`×1）与 `mCard_1_2`（start 1651348800 / end 4081262400，
    4003×200 + `ap_supply_lt_80`×1），签到按当前档位发奖；改名卡语义按客户端 wire + 参考实现 `CheckNickName`：昵称结果码非 0 时直接回
    `{result}`、**任何状态都不写**（不扣卡、不改名），通过后才消耗 `RENAMING_CARD`/`_2` 实例 1 张并写 `status.nickName`。
  - 实现：`crates/dtnext-data` 新增按字段索引读「list 值」的能力——`record.rs` 的 `List::from_vector(buf, vec_pos, class, schema)`
    （索引 offset 是值向量长度字段位置，不是记录表/字段 soffset）+ `lib.rs` 的 `Package::record_list(table, field, key)`；
    `checkin.rs` 的 `subscription_rewards` 改用它读 `MonthlySubItem[CurrentMonthlySubId]`，遍历档位取 `StartTime<=now<=EndTime` 的一档
    （都不覆盖回退最后一档），再 `list("Items")` 转 `RewardBundle`；`user_profile.rs` 的 `use_rename_card` 先查物品类型白名单
    （`RENAMING_CARD`/`RENAMING_CARD_2`，复用 `item::item_meta`）、再 `evaluate_nick_name`，非 0 直接返回 `RenameOutcome{result}`，
    通过后才 `use_item` 扣卡 + 写昵称；shard 侧注释同步为「昵称被拒时 result 非 0 且不消耗改名卡」。
  - 验证（真实存档种子 + 冻结 1762500000，端口 18643/18644）：**40 项断言全绿**。
    A 9：首次签到 `subscriptionRewards` 恰 2 条（`4003`×200 + `ap_supply_lt_80`×1，证明按 `mCard_1_2` 档位而非硬编码下标）、
    delta 写 `status.diamondShard` = 初始 1570 + 200 与 `consumable.ap_supply_lt_80[""].count=1`、`checkIn.canCheckIn=0`、`signInRewards` 非空；
    同日二次签到两数组皆空。
    B 10：非法昵称（特殊字符→2 / 超长→1 / 敏感词 `admin`→3）均 200 且 `result` 正确、delta 无 `nickName`、卡仍 1 张；非改名卡物品 → 400；
    合法昵称 `result 0` + delta `status.nickName` + 卡 0；无卡再用 → 400。
    C 6：kill -9 后同 WAL 重启 `stderr` 0，昵称保持、卡仍 0（未重复消耗）、合成玉与 `ap_supply_lt_80` 未翻倍。
    D 3：月卡窗口过期（2020 年档）对照组 `subscriptionRewards` 空、`signInRewards` 仍非空。
  - 延迟（release，回环 HTTP，40 次）：checkIn p50 0.54 / p95 2.61ms（92B，同日重复路径）、useRenameCard(非法昵称) 0.46 / 0.61ms（59B）。
  - 取舍：`MonthlySubItem` 取覆盖 now 的单档（官方同一时刻只有一档生效；参考实现硬编码下标 1 只是碰巧命中当前档）；改名卡只认
    `RENAMING_CARD`/`_2`，其他物品走 useItem 语义；昵称结果码判定顺序与参考实现一致（后者覆盖前者：超长且含特殊字符 → 2）。
- 第一百零六切片：保全派驻报酬周期 / 报酬 tally / 扫荡入库（battle DEV #7/#8）
  - 动机：审计 battle DEV #7（`/tower/battleFinish` 的 `drop` 恒空、`isNewRecord` 恒 false、`reward` 未回）与 DEV #8
    （`/tower/sweepGame` 不把扫荡报酬入库、`itemId` 缺省免费扫）；两者共同缺口是 `climb_tower_table.DetailConst` 的
    「派驻周期 + 报酬存放上限」语义——参考实现完全没实现（tower-spec R9/R14/R17），只能按内容包 + 客户端契约重建。
  - 数据与语义：赛季表的 `period` 是「本月 16 日 04:00（+8）起、共 4 个周期」的窗口，`DetailConst` 给每期 `LowerItemId`/`HigherItemId`
    （`mod_update_token_1`/`_2`）与上限 60/24、`SweepCostCount=2`；层表 `levels[layerId].DropInfo.DisplayDropInfo` 是每层代理卡
    报酬（`tower_n_07` 六层累计 20/10），战斗时累加进 `current.reward`、结算时按本期剩余额度入库；跨周期换期时
    `season.period.termTs/cur/items` 重置，`cur` 回绕（4→1）才清 `outer.towers[*].reward[]`（已领层记录按周期作废）。
    `battleFinish` 按 `completeState` 通关回 `drop[{itemId,before,after,max}]`（before/after 是层内累计，不是库存）、
    `isNewRecord=(coord+1)>best/hardBest`、`reward{low,high}.{from,to}`；`sweepGame` 逐层累加同一份 drops 后按额度入库。
  - 实现：`crates/dtnext-rules/src/tower.rs` 新增周期函数（`period_start/period_end/cycles_since`，Hinnant `civil_from_days`/`days_from_civil`，
    常量 `PERIOD_CYCLE_LEN=4/PERIOD_REFRESH_DAY=16/PERIOD_REFRESH_HOUR=4/LOCAL_TZ_OFFSET=8h`）与 `ensure_period`（读档补齐 termTs/items/cur/len，
    回绕时清层领奖记录）、`level_drops`/`accumulate_level_drops`（读 `DropInfo.DisplayDropInfo` 的 ItemId/MinCount/MaxCount，min>0 取 min）、
    `settle_tally`（结算时按本期剩余额度截断后 `grant`）与 `sweep_tally`（**纯计算**返回实发条目，由 `sweep_game` 与周期清理记录一起 grant，
    避免双发）；`claim_layer_rewards` 去掉按 60/24 库存封顶（周期清理记录不占本期额度）并改为读 `RewardInfoList` 首通档；
    `create_game/settle_game/layer_reward/season_mission_award/sweep_game` 都先 `ensure_period`，新增 `pub fn refresh_period`
    挂到 `syncData` 与 WAL 重放（与 `refresh_monthly_shop` 同为读档补齐）；`battleFinish` 响应补 `reward/offer/show` 字段
    （`contracts/endpoints.json` 重新生成），WAL payload 的 `trap` 改存 `[[id,alias],...]`（原先存对象、重放解析恒空）。
  - 验证（真实存档种子 + 冻结 1760000000 落在 `tower_season_9` 第 2 周期，端口 18701 起每用例独立 `log_dir`）：**125 项断言全绿**。
    A（新档全流程）：`syncData` 周期 `termTs=1760558399`、`items 60/24`、`cur=2/len=4`；`tower_n_07` 六层逐层 `battleFinish` 断言
    drop 累计 `(2,0)→(5,1)→(8,3)→(12,5)→(16,7)→(20,10)` 与 `isNewRecord` 全 true（L1 数据只有 token1，drop 仅 1 条但 reward 恒两段），
    中途 RECRUIT/SUB_GOD_CARD_RECRUIT 状态按 `charRecruitTimes` 走完；`settleGame` 后库存 389/182→429/202（首通 20/10 + tally 20/10）、
    `period.items` 40/14、`current.reward` 清零、`outer.towers.tower_n_07={best:6,reward:[1..6],canSweep:true}`、`hasTowerPass=1`；
    随后三次 `sweepGame` 依次 +20/+10、+20/+4、+0/+0（额度耗尽）。
    B（额度截断）：种子 `policy items 5/3 + current.reward 20/10` → settle 只发 5/3、items 归零、二次 settle 无变化。
    C（周期刷新）：旧 `termTs 1700000000/cur 4` 种子在 frozen 1760000000 下重置为 `1760558399/cur 2`，`cur` 不再增大（4→2 跨了派驻周期边界）→ `reward[]` 清空（`best` 保留）；
    另一份 frozen 1755291600（season_9 首周期）→ `cur=1`、`termTs=1757966399`、`reward[]` 清空、`best` 保留。
    D 3：kill -9 后同 WAL 重启 `stderr` 0 字节，库存/周期/`reward[]`/`canSweep` 全部保持。
  - 延迟（release，回环 HTTP，40 次）：syncData p50 22.69 / p95 25.85ms（含周期刷新）、sweepGame 0.54 / 1.14ms。
  - 取舍：`DisplayDropInfo` 的 MinCount==MaxCount（数据里报酬是定值），实现取 `min>0?min:max`；`RewardInfoList` 首通奖仍按层发放
    （与 tally 分开），周期清理记录不占当期 60/24 额度；`sweepGame` 的 `itemId` 缺省不扣扫荡费保留「代理卡」语义（与官方商品体系
    无对应卡池，审计原判定即如此）；`current.reward` 是官服没有的键但客户端 battleFinish 的 `reward` 语义需要它，继续保留在 dnExt 之外的 tower 分区。
- 第一百零七切片：battleStart 开局条件 / 理智保护期 / 战力提示（battle DEF #1 收尾 + unlockStageFog 改判）
  - 动机：审计 battle DEF #1 记「`battleStart` 只校验解锁链，未用 `stageStartConds`/`apProtectZoneInfo`」，MISSING-2 记「`unlockStageFog` 空操作」；
    前者决定 8-16/14-19 的开局门槛与主线开放期的理智消耗，后者要先确认客户端是否有字段可落档。
  - 数据：`stage_table` 索引 `Stages` 3658 / `StageStartConds` 4 / `ApProtectZoneInfo` 6 / `StageFogInfo` 24；`StageStartConds` 4 条
    （`main_08-16`/`main_14-19`/`easy_14-19`/`tough_14-19`）值全为 `requireChars=[阿米娅 EvolvePhase=2]`、`excludeAssists=[阿米娅]`、`isNotPass=true`；
    `ApProtectZoneInfo` 6 条窗口（`main_10`~`main_14`、`act2mainss_zone1`），冻结 1760000000 全在窗口外，保护期用 frozen=1715000000 验证。
  - 语义（内容包 + 参考实现 `battle.ts:388-419/498-571/598-624/1100-1116`）：开局条件要求编队槽位（`squad.slots[].charInstId` → `troop.chars`）有指定 charId 且
    `evolvePhase>=need`，`isNotPass` 只在未通关（`dungeon.stages[stage].state<2`）时校验；保护期 zone 的 `TimeRanges` 覆盖 now 则不扣理智
    （`isApProtect=1`/`inApProtectPeriod=true`，`apFailReturn` 仍回 21 但实退 0）；战力提示按 `DangerLevel`「精英1/精英2 LV.n」与编队干员
    `evolvePhase/level` 比较，只置 `notifyPowerScoreNotEnoughIfFailed=true` 不拒绝。
  - 实现：`battle.rs` 新增 `STAGE_START_CONDS_CONTAINER`/`AP_PROTECT_ZONE_CONTAINER`、`StandardBattleStage.danger_level`，以及 `stage_start_cond`/
    `squad_char_stats`/`ap_protect_period`/`danger_level_number`/`power_score_not_enough`；`battle_start` 在解锁链校验后插入开局条件（被拒直接
    `rejected`、零副作用：不扣理智不写凭证），`ap_protected` 计算并入 `in_ap_protect_period`，响应回 `isApProtect`/`inApProtectPeriod`/
    `powerScoreNotEnoughIfFailed` 三字段（shard 侧 quest/campaignV2 已透传；WAL payload 已含 `apCharged`，保护期 0 重放一致，无需加字段）。
  - 验证（真实存档种子 + 冻结，66 项断言全绿）：A 开局条件——`main_08-16` 未通关 `state=1` 时无阿米娅/阿米娅 E1 → `result 1` 且 `ap` 仍 100、
    `startTimes 0`，E2 → `result 0` 扣 21；`main_14-19` E1→1、E2→0 扣 24；已通关 `state=3` + E1 → `result 0`（`isNotPass` 短路）扣 21；
    拒绝后换合格编队仍可开战且只扣一次；kill -9 重启后 `ap/startTimes/stderr=0`。B `main_01-07` 无开局条件 → `result 0`、`notify false`、扣 6。
    C 保护期 frozen=1715000000 + `main_14-01` → `isApProtect=1`、`inApProtectPeriod=true`、`apFailReturn=21`、`ap` 仍 100、`startTimes 1`，kill -9 后保持；
    窗口外 frozen=1760000000 同关 → `isApProtect 0`、`inApProtectPeriod false`、扣 21。D `main_07-16` + 低配 `nblade(30,E0)` → `notify true` 且 `result 0`，
    换 `Amiya(E2 L60)` → false。
  - 延迟（release，回环 HTTP，40 次）：battleStart p50 0.50 / p95 1.04–1.22ms。
  - 取舍：`isNotPass` 按「仅未通关校验」实现（数据 4 条全 true；要求的是精英化不可逆的阿米娅，已通关存档必然仍满足，对官服行为零差异）；
    `excludeAssists` 由「编队槽位只引用本玩家 troop.chars、助战走 `assistFriend` 独立字段」天然满足，不额外实现；`unlockStageFog` 依 CS 证据
    （`UnlockStageFogResponse` 只继承 `PlayerDeltaResponse` 无字段、`PlayerDungeon` 无迷雾字段）改判「协议边界」，保持空 delta、不伪造字段。
- 第一百零八切片：mission / medal 路由语义审计与修复（confirmMultiGroup 双字段 + 活动/特勤干员任务兜底 + 勋章推送）
  - 动机：mission 6 条与 medal 2 条此前在审计里属「未覆盖」；核对参考实现后发现两条硬缺口——`/mission/confirmMultiGroupMissionList`
    官服抓包传的是 `missionIds`（参考实现 `mission-batch.ts:46-58` 注释记录 R-1786877191677-0085），而我们只读 `missionGroupIds`；
    `confirmMission` 对不在 `mission_table` 的活动任务（`ActivityTable.MissionData`）与特勤干员任务（`SpecialOperatorTable.NodeUnlockMissionData`）直接空返回。
  - 数据：`activity_table.MissionData` 3701 条（`55sideActivity_*` / `1arkhubActivity_*`，含 `Rewards`；均不在 mission_table）；
    `special_operator_table.NodeUnlockMissionData` 60 条（dict，键即任务 id，如 `t_evolve_1`，无 rewards）；`medal_table.MedalList` 1679 枚、
    有奖励组的极少（如 `medal_player_recruitcount_03` 的 `default` 组发 `voucher_recruitR5_pick2`）；枢纽活动任务奖励含 `act1arkhub_token_seal`
    （`1arkhubActivity_1` 50 个）。
  - 语义（参考实现 `logic.ts:562-675/714-758`、`mission-batch.ts:46-58`、`medal.ts:102-149`）：批量端点先逐条确认 `missionIds`、
    再逐组确认 `missionGroupIds`，单条失败不中断，响应 items 只含任务奖励（组奖励靠 delta 刷新）；活动任务发 `MissionData.Rewards` 并置
    `state=3`，奖励含枢纽币时同步 `activity.ARK_HUB.act1arkhub.coin` 与 `tshop.shop_act1arkhub.coin`；特勤干员任务只置 `state=3` 不发奖；
    勋章领取生效后随响应下发 `pushMessage: [{path:"medalFinish",payload:{idList:[medalId]}}]`。
  - 实现：契约把 `confirmMultiGroupMissionList` 请求体拆成 `mission_ids`(missionIds) + `mission_group_ids`(missionGroupIds, compat) 并重新生成；
    net/shard/WAL 三处透传与重放同步；`mission.rs` 新增 `activity_mission_rewards`/`is_special_operator_mission`/`sync_arkhub_mission_coin`/
    `confirm_data_only_mission`，`confirm_one` 查不到 mission_table 时走兜底，`confirm_mission_list`/`confirm_multi_group_missions` 改逐条容错；
    `medal.rs` 的 `reward_medal` 返回 `MedalRewardOutcome{items,finished}`，shard 在 `finished` 时组 `medalFinish` 推送（契约 response 新增 `pushMessage`）。
  - 验证（真实存档种子 + 冻结 1760000000，68 项断言全绿）：A 活动任务领 50 个 `act55side_token_record` 且 `state=3`、重复领幂等；
    `confirmMultiGroupMissionList` 传 `missionIds` 真领、传 `missionGroupIds` 组奖励只进 delta 不进 items、混合请求 items 只含任务奖励；
    `confirmMissionList` 坏 id 不中断好 id；特勤干员任务 `state=3` 无奖励；枢纽任务同步两种币各 +50；勋章领取 items + `medalFinish` 推送 + `rts=now`、
    重复领无推送；`setCustomData` 写 `currentIndex/customs`；kill -9 重启（纯 WAL 重放）后奖励/状态/币/自定义布局不翻倍，两次 stderr 均 0 字节；
    B 边界：未知任务/未知组/空批量/未知勋章/非数组体/坏 secret 全部按协议拒绝。
  - 延迟（release，回环 HTTP）：confirmMission p50 0.52 / p95 0.75ms；setCustomData p50 0.40 / p95 0.49ms。
  - 取舍：领取判重继续用 `state=3`（官方存档无 `confirmed` 字段，真实存档 1190 枚勋章/数千任务全用 state/rts 表达，行为等价）；
    活动任务与特勤干员任务的 `state` 条目按需创建（官方初始桶可能为空，参考实现在 init 播种，我们只在确认时落，未播种已在审计记为遗留）。
- 第一百零九切片：任务播种与周期刷新语义（SPECIAL_OPERATOR / 特勤周任务 / DAILY 换组 / WEEKLY 全量 + `status.lastRefreshTs` 锚）
  - 动机：切片108 遗留「任务不做登录播种」。参考实现里 `MissionManager.init` 与 `status.refreshTime` 的播种/刷新是登录必做项；旧实现 `reset_periodic`
    只重置桶内**已有**条目（不换组、不播种），新号（桶为空）或跨天换任务组后客户端任务列表为空/停留在旧组，`SPECIAL_OPERATOR` 与 `SPECIAL_OPERATOR_WEEKLY` 桶永不出现。
  - 参考语义（DoctorateTs `app/game/modules/mission/logic.ts`、`user/status.ts`）：init 幂等补 `SPECIAL_OPERATOR`（`NodeUnlockMissionData` 全部键，`state=1`、`progress=[]`）
    与 `SPECIAL_OPERATOR_WEEKLY`（`SoCharMissionGroupInfo` 当期组，gate 是 `ConstData.WeeklyTaskBoardUnlock` 关卡已通关 `completeTimes>0||state>=2`）；
    `dailyRefresh` 删旧组条目、按当期组整桶重建（链头 `state=2`、链中 1）；`weeklyRefresh` 播种**全部** `type=WEEKLY` 任务、整体重建特勤周任务桶，并清零点数与里程碑标记；
    唯一驱动是 `refreshTime()` 读 `status.lastRefreshTs` 判 day/week（04:00 边界）后把该字段推进到 now。
  - 数据实测：`DailyMissionPeriodInfo` 12 期（冻结 1760000000 周四落在 1754337600..1769284799 → `daily_g_66`/`reward_daily_g_66`，周末 `daily_g_67`，共 29 条 `daily_6601..6629`）；
    `WEEKLY` 32 条 `weekly_701..732`（13 条链：701→706、707、708→712、713、714、715、716→717、718→719、720→722、723→724、725→728、729→731、732）；
    `SoCharMissionGroupInfo` 2 组（当期 `soWeekTask_g_1`：`soWeekTask_1/2/3`，目标 500/1000/1，全链头）；`special_operator_table.NodeUnlockMissionData` 60 条；
    `Missions` 1208 条（MAIN 94 / DAILY 696 / WEEKLY 32 / GUIDE 72 / SUB 274 / RETRO 34 / SPECIAL_OPERATOR_WEEKLY 6）。
  - 目标推导：链头 = `PreMissionIds` 空；目标值取模板 `Param[1]`（`CompleteStageAnyType` 的 `Param[2]` 是**星数**，取最大数字会把 1 次通关写成 2 星要求），
    `NormalGacha`/`StageWithAssistChar` 取 `Param[2]`；未知模板兜底取 `Param` 最大正整数。
  - 实现：`mission.rs` 删掉 dnExt 的 `dailyDay/weeklyWeek` 键，新增 `daily_period_groups`（同时返回任务组与奖励组，星期几按 UTC+8）、`seed_target`/`seed_node`/
    `reseed_group_bucket`/`reseed_daily`/`reseed_weekly`/`special_operator_board_unlocked`/`active_special_operator_weekly_ids`/`seed_special_operator_weekly`/
    `seed_special_operator`/`last_refresh_ts`；`reset_periodic` 改为以 `status.lastRefreshTs` 判跨天/跨周并写回 now（该字段客户端可见，与买理智额度等日界判定同源）。
  - 验证（真实存档种子 + 冻结 1760000000，58 项断言全绿）：A 首同步（清空任务桶 + `lastRefreshTs=0`）→ DAILY 29 / WEEKLY 32 / SPECIAL_OPERATOR 60 / SO_WEEKLY 3 条，
    链头 `state=2`、DAILY 与 WEEKLY 目标多重集精确匹配（29 与 32 个）、`lastRefreshTs=now`、点数与里程碑标记清零；B 未通关 `main_03-08` → SO_WEEKLY 空桶；
    C 同日二次同步不重建、SO_WEEKLY 只补缺失不覆盖已有进度；D 跨天重启（+1 天，纯 WAL 重放）DAILY 归零换组重建、WEEKLY 逐字节不变；E 跨周（+7 天）WEEKLY 32 条归零重建、
    `weeklyPoint` 与里程碑标记清零；F `confirmMission` 链头后 `state=3` 且下一任务解锁 `state=2`；G 再 kill -9 重启不重复播种；四次运行 stderr 均 0 字节。
  - 延迟（release，回环 HTTP，40 次）：syncData p50 21.27 / p95 32.00ms。
  - 取舍：不实现参考实现每请求 60s 的刷新节流（我们本来就每次请求现算，成本已含在 syncData 里）；`status.lastOnlineTs` 未随刷新更新（社交面是否依赖未验证，先不动）；
    ACTIVITY 桶仍按需创建（官方初始为空，见切片108）。
- 第一百一十切片：勋章模板回算扩展——危机合约族 5 个模板 81 枚（引擎模板覆盖 23 → 28）
  - 动机：mission 面清完后，`medal_progress` 仍只覆盖 23 个模板，内容包 1679 枚勋章共 175 个 `template` 标签，未覆盖里数量最多的整族就是危机合约：
    `CrisisV2NodeSome` 25、`CrisisTaskSome` 24、`CrisisV2DimScoreTotal` 15、`CrisisUnlockPermRuneSome` 12、`CrisisV2DimScoreSome` 5，合计 81 枚进度恒 0。
  - 语义（参考 DoctorateTs `medal/handlers/crisis.ts`、`crisis/crisis-v2.ts collectCompletedV2NodeIds`、`crisis/crisis-v2-score.ts computeV2BattleScore`、`crisis/crisis-v1-claims.ts:136-160`）：
    节点族以存档 `state ≥ 1` 为达成（`ACTIVED` 待领也算），主测试地节点在 `crisisV2.seasons.<season>.permanent.{challenge,runePack,reward.<id>.state}`、轮换图在 `.temporary.<mapId>.challenge`；
    主测试地 mapId 不读外置 `data/crisisV2` 目录，而由勋章表里只可能出现在主测试地的 `pack_*/reward_*` 前缀节点反推（实测 1_1→`crisis_v2_01-01` … 5_1→`crisis_v2_05-01`）。
    分数族比「单局六维之和」与「单维历史最高」：`CrisisV2DimScoreTotal` 门槛 300/600/620（目标恒 1），`CrisisV2DimScoreSome` 门槛 100，取 `permanent.scoreSingle`（轮换图取 `temporary.<map>.scoreTotal`）。
    `CrisisTaskSome` 看 `permanent.challenge.taskList.<id>.fts > 0`；`CrisisUnlockPermRuneSome` 数的是**清单内已解锁（等级 ≥ 1）的词条条数**，不是升到 3 级——官服存档实证：已达成样本 6/5/4/6/4 全 ≥ 4、未达成样本 0。
  - 实现：`Ctx` 增 `crisis_v2/crisis_v1/crisis_perm_maps`，新增 `load_crisis_v2`/`load_crisis_v1`/`crisis_v2_permanent_maps` 与五个 `evaluate_progress` 分支；
    新条目仍只在 `progress >= target` 时创建（不给真实存档凭空补半程条目），`fts>0` 的已达成勋章不改 `val`，超额进度保留（如节点 3 个/目标 1 → `val=[[3,1]]`）。
  - 验证（真实官服存档 + 冻结 1760000000，39 项断言全绿）：A 官服档 81 枚 done 全部对拍（0 差异 / 0 缺失 / 0 虚构 / 0 回退，已达成 `val` 逐字节不变、二次同步稳定）；
    B 合成档（`medal.medals` 清空 + 构造两赛季危机状态）present 12 / absent 10 全部符合（含 610 ≥ 600 通过、620 未达、目标 4/7 条词条通过、`pack` 2/8 部分不算），超额进度 3/1、7/1 保留，kill -9 重启后逐字节稳定；
    C 删掉 `crisis` 与 `crisisV2` 分区 → 81 枚一枚都不建条目（不凭空造进度）；四组运行 stderr 均 0 字节。
  - 延迟（release，回环 HTTP，40 次）：syncData p50 23.31 / p95 26.48ms。
  - 取舍：只回算**可从存档回算**的模板；`TotalSimpleTokenCount` / `PassStageWithSimpleToken*` / `PassStageKilled` 等依赖战斗过程累积（存档无记录、需在战斗结算时记账）的族不在本轮；
    剩下的大头是 `Rlv2*/Sbv2*/Sbv3*` 肉鸽/沙盒族（多为每模板 1-3 枚），需要各自的分区状态语义。
- 第一百一十一切片：勋章单场战斗统计族 7 个模板 89 枚（结算时记账，引擎覆盖 28 → 35 个模板）
  - 动机：第一百一十切片清完「能从存档回算」的模板后，剩下数量最多的整族是**单场战斗统计**——`PassStageKilled` 14、`PassStageKilledLess` 4、
    `PassStageWithSimpleCountMore` 17、`PassStageWithSimpleCountLess` 15、`PassStageWithSimpleTokenCountMore` 16、`PassStageWithSimpleTokenCountLess` 21、
    `PassStageWithSimpleTokenCountMax` 2（合计 89 枚，官服存档里已达成 51 枚）。这族的条件只出现在**解密战报**里，存档回算不出来，必须在战斗结算时记账。
  - 判据（官服描述 + 存档形状优先）：89 枚已达成样本全是 `val=[]` 只有 `fts`（无进度条的即时章）→ 达成型：本场 `completeState >= param[0]` 且 `stageId == param[1]`；
    `PassStageKilled` 再要求 `enemyStats` 里 `param[2]`（分号分隔多个 enemyId，求和）≥ `param[3]`，`PassStageKilledLess` 同构但 ≤；
    `PassStageWithSimpleCountMore/Less` 按 `(enemyId, counterType)` 求和 ≥/≤ `param[4]`；`TokenCountMore/Less` 与 `TokenCountMax` 按 `extraBattleInfo` 的 token 名求和比阈值。
  - 载荷形状：`battleData.stats.enemyStats` 是数组，行 `{"Key":{"enemyId","counterType"},"Value":N}`；`battleData.stats.extraBattleInfo` 是对象 map（非数值 token 按出现 1 次计，与 `tower.rs` 的 `parse_trap` 同源解析）。
  - 实现：`medal_progress.rs` 新增 `BATTLE_MEDAL_TEMPLATES`、`BattleMedalStats`、`enemy_stat_value`/`token_stat_value`/`stage_in_spec`/`battle_template_done`、
    `record_battle_stats`（遍历勋章表，未达成且达标才写 `{id,val:[],fts:now,rts:-1}`，返回本次点亮的 id）与 `apply_battle_medals`（重放幂等补 `fts`）；
    `battle.rs` 的 `StandardBattleFinishOutcome` 增 `medals` 字段，胜利分支取 `battle_stats_payload` 后调 `record_battle_stats`（演习/失败分支不记账）；
    shard 侧新增 WAL op **210 `OP_MEDAL_BATTLE_ACHIEVE`**，5 个战斗结算 route 在 `applied` 时各记一条、重放臂调 `apply_battle_medals`——
    勋章单列 op 而不是塞进既有 finish payload，省掉 5 个 handler × 2 个重放解析器的字段扩散，且先记 finish 再记 medal，崩溃最多丢勋章不丢战斗奖励。
  - 验证（真实存档种子 + 冻结 1760000000，435 项断言全绿）：A 击杀 1 次即点亮且 `val=[]`、0 击杀不点亮、同 `battleId` 重复结算被拒；B 门槛不足/换关不点亮；
    C-H 六族阈值两侧边界（Value 3/2、4/5、token 4/5、KilledLess 0/1、counterType 写错不达成）；I 已达成章 `fts` 不被覆盖；J kill -9 重启后三枚章 `fts` 逐值不变（只可能来自 op 210 重放）；
    L 官服存档怪跑一场无关战斗，51 枚已达成与全部已有条目逐字节不变、不漏造；四次运行 stderr 均 0 字节。
  - 延迟（release，回环 HTTP，40 次）：battleStart p50 2.03 / p95 2.47ms；battleFinish p50 3.97 / p95 6.29ms。
  - 取舍：参考实现把 `Less` 族写成「累计场次、目标=最后一位参数」、`CountMore` 也按场次累加——与官服 `val=[]` 形状和「至多 N」描述都不符，未照抄；
    `TotalSimpleTokenCount`/`PassStageKilledTotal` 等**活动累计型**族的目标值不等于 `unlockParam`（如 param 48 → `val [[80,80]]`），目标推导不明，本轮不做；
    `Rlv2`/`Sbv2`/`Sbv3` 族需要各自的分区与局内事件语义，也不在本轮。
- 第一百一十二切片：社交 wire 两处按客户端类修正（getFriendAndRequestSendList / getFriendList alias）
  - 动机：审计 session #30 判 DEV（响应塞 `friends/friendAlias/resultIdList` + 完整名片 + delta）、#31 判 WEAK（`friendAlias` 恒为全部好友）；客户端 `CommonInviteDialog.cs:850` 按 `friends` 同下标取 alias，分页/子集请求必然错位。
  - 判据（客户端 wire 优先）：`GetFriendAndRequestSendListRequest` 零字段；`GetFriendAndRequestSendListResponse` **不继承** `PlayerDeltaResponse`，只有 `friendsList:[{uid,friendAlias}]`（`FriendSimpleInfo` 仅 uid/friendAlias 两键）与 `requestSendIdList`；未改动的 `contracts/type-map.json` 本就如此声明，说明这是硬错而非取舍。
  - 实现：`server.rs` 该路由改用 `friend_simple_json` 严格输出两键、plain envelope 无 delta；`requestSendIdList` = 新增 `SocialState::sent_request_targets`（我发出但未处理：目标收件箱仍有我且非好友，按 ts 升序去重，冷却记录不能单独判定）；`getFriendList` 的 `friendAlias` 按请求 `idList` 顺序逐项 find（非好友位空串）、`resultIdList` 回显 `idList`。契约清空请求体、envelope 改 plain、`type_source` 改 client；`contract-gen` 放宽非 delta envelope 的 delta 个数上限（0..1，兼容现网 4 个本就声明 playerDataDelta 的 plain 端点）并把布局校验改比 wire 名。
  - 验证（真实/合成社交种子 + 冻结 1760000000，39 项 + QA 独立 69 项断言全绿）：A 空社交、两好友 `idList=[3,2]` 反序仍逐项对齐、子集 `[2]` 只回一项；B 申请场景 `requestSendIdList=["5","4"]`（排除已是好友与重复冷却记录），接受/拒绝后立即消失；坏 body 400；friendsList 元素恰两键（无完整名片）。
  - 延迟（release，回环 HTTP，40 次）：getFriendList p50 0.80 / p95 1.39ms；getFriendAndRequestSendList p50 0.54 / p95 0.92ms。
- 第一百一十三切片：`/user/buyAp` 数据驱动（不限次数 + 999 理智上限）+ `/mailCollection/getList` 审计纠正
  - 动机：`user_profile.rs` 硬编码每日 10 次且完全不看 `ApBuyThreshold`，而内容包 `gamedata_const` 有 `BuyApTimeNoLimitFlag=true` / `ApBuyThreshold=999` / `OneDiamondAp=135` 未被消费；同时审计 TOP10 #3 的 mailCollection「字段名错」需要对着客户端类复核。
  - 判据：PRTS 理智页「最多恢复至 999 点理智，若有溢出 999 点理智的可能性则无法使用」且无每日次数限制；包 schema slot 68/70/90/134 为 PascalCase 字段；客户端 `MailCollectionGetListResponse` 用 `[JsonProperty]` 注明 wire 键就是 `collections` / `extra` ⇒ 原判「字段名错」是假阳性。
  - 实现：`buy_ap` 先按阈值判溢出（`ap + OneDiamondAp > ApBuyThreshold` ⇒ result:1 空增量、不扣石），`BuyApTimeNoLimitFlag=true` 时不读写每日额度（旧包 false 才保留 10 次 + 跨天惰性重置），源石不足仍 400；mailCollection 0 代码改动（per-player 解锁在存档无字段、无写入端点、内容包 `MailArchiveItemData` 无解锁条件，DEV 判定保留但改判因由）。
  - 验证（真实存档 + 冻结 1760000000，70 项断言全绿）：真实档 ap 853→988、二买 result:1；SIGKILL 重启后仍 result:1（证明落库而非回种）；ap=0 连买 7 次、第 8 次 1080 > 999 被拦；ap=864 时 864+135=999 恰好允许、865 拒绝；diamond=0 双 400 无副作用。
  - 延迟（release，回环 HTTP，40 次）：buyAp p50 0.58 / p95 1.22ms。
  - 取舍/遗留：溢出时的官方错误码属推断（客户端按钮按阈值禁用，线上难触发）；`BuyApTimeNoLimitFlag=true` 下不再更新 `status.buyApRemainTimes`（响应 delta 也不再带该字段）；`/user/buyAp` 不解析请求体是既有行为。
- 第一百一十四切片：`status.lastOnlineTs` 随刷新同事务推进 + ACTIVITY 任务桶「无需播种」结论
  - 动机：审计 `docs/audit/mission.md` 遗留 3「`status.lastOnlineTs` 不更新」——`social_profile.rs` 读该字段给好友列表显示「最后在线」，服务端只在种子/客户端改动时变，导致最后在线恒为旧值；同轮复核遗留 1「ACTIVITY 桶不播种」是否真是缺口。
  - 判据（官服 Lua + 存档）：`D:/develop/dts-perf-base-r2/lua/server/rules/user/status.lua` 的 `refreshTime` 在**同一事务**里写 `lastRefreshTs` 与 `lastOnlineTs`；参考实现 `timerefresh.lua:155-205` 也用存档内 `lastOnlineTs` 做 60s 节流；真实官服档两字段相等（`1786248546`）⇒ 每次刷新一起推进，不是两个独立时钟。
  - 实现：`mission.rs` 新增 `LAST_ONLINE_PATH`（`["status","lastOnlineTs"]`），在 `reset_periodic` 的 `last != now` 分支里与 `LAST_REFRESH_PATH` 同事务 `set_i64`；模块头与函数注释同步说明。
  - 顺带结论（ACTIVITY 不播种）：真实存档 `mission.missions` 桶为 `OPENSERVER:4 / DAILY:29 / WEEKLY:32 / GUIDE:72 / MAIN:82 / ACTIVITY:0 / SUB:262` ⇒ 官方初始状态 ACTIVITY 就是空的，由活动路由按需写入，不需要播种；审计把它记成「MISSING」是误判。
  - 验证（真实存档种子 + 冻结 1760000000，18 项断言全绿）：A 首同步两字段同写 `1760000000`、任务播种不变；B 同 ts 二次同步两字段稳定；C 换冻结时间（+86400）重启推进到新值且纯 WAL 重放路径一致；D kill -9 后持久、两次 stderr 0 字节。
  - 延迟（release，回环 HTTP，40 次）：syncData p50 21.9–25.3 / p95 25.4–30.4ms（与切片 109 同量级）。
- 第一百一十五切片：社交限额与助战校验（好友 115 / 每日申请 100 / 星标 5 / 助战 3 槽稀有度）
  - 动机：审计 session TOP10 第 9 条与 #37/#38 指「好友上限 115、每日申请 100、助战槽位与稀有度」三项未实现——`social` 族只校验冷却与干员实例存在，任何人都能靠连点把好友列表刷到任意长度，助战也能塞 9 个乃至重复的高星干员。
  - 判据（内容包数据 > 客户端 wire > 参考实现）：`gamedata_const` 实测 `BaseMaxFriendNum=115`、`FriendAddUidLimit=100`、`MaxStarFriendNum=5`、`RequestSameFriendCd=14400`、`FriendAssistRarityLimit=[4,-1,-1]`、`MaxSquadAssistDisplayNum=9`；**助战可设置槽位是 3 不是 9**——官服存档 `social.assistCharList` 恰 3 项且槽 0 = TIER_5、槽 1/2 = TIER_6，与 `[4,-1,-1]` 逐槽吻合；9 是客户端助战选择界面最多展示的提供者数（`FriendAssistState.cs:99-138` 按槽下标读该数组并在本地拦截超稀有度）。
  - 实现：`dtnext-social` 的 `send_request` 在冷却之后加「每日不同目标数 < 100」（`request_log` 每目标只留一行，按 04:00 日界计今天，同目标当天重发不占额）、`process_request` 在双向加好友前校验**双方**好友数 < 115（超限 400 且申请保留，删好友后可再接受）、`set_star` 上限参数化（net 层传 `MAX_STAR_FRIENDS`）；`social_ops::set_assist_char_list` 校验槽位数（= `FriendAssistRarityLimit` 长度）、逐槽稀有度上限（运行期读包，缺包回退实测值）、重复实例、实例归属；拒绝统一 400 + 中文 msg（该族端点契约无 `result` 字段，与该端点现有错误风格一致）。
  - 验证（真实存档种子 + 冻结 1760000000，实现者 40 项 + QA2 独立 148 项断言全绿）：A 好友数 114 → 接受第 115 个 200、第 116 个 400 且申请仍在；B 每日第 100 个目标 200、第 101 个 400、04:00 日界两侧、同目标当天重发不占额、冷却 14399 拒 / 14400 放行；C 星标 6 个截断为 5；D 助战槽 0 六星 400、槽 1/2 六星放行、4 槽/10 槽 400、重复/未知实例 400、被拒后 mission 不推进；E SIGKILL 重启后限额与状态保持、被拒助战留 WAL 但重放 warn+skip 不崩、stderr 0 字节。
  - 延迟（release，回环 HTTP，40 次）：setStarFriendList p50 1.4–1.9 / p95 1.7–2.3ms。
  - 取舍/遗留：官方拒绝语义是否用业务 `result` 而非 HTTP 400 未能取证（契约无 result 字段）；`friendAddUidLimit` 是「不同目标数」还是「申请次数」按前者实现；发送申请时不拦「对方好友已满」（接受时才拒）；这几个常量仍是编译期硬编码 + 缺包回退，后续可统一收到 `GameConstants`（审计启示第 4 条）。
- 第一百一十六切片：勋章首次达成的 `medalFinish` 推送（口径收紧到「有奖励组」的勋章）
  - 动机：审计 mission/medal 遗留项里「勋章达成不推 `medalFinish`」——客户端 `SyncDataResponse : PlayerInitResponse` 确有 `pushMessage` 字段，而服务端 syncData 回算勋章时只写 `fts` 不发提示，勋章点亮在客户端没有即时反馈。
  - 判据（官服 Lua 推翻「全部首次点亮都推」）：`D:/develop/dts-perf-base-r2/lua/server/rules/medal.lua` 的 `Medal.PushCompleted` 注释写明 `medalFinish` 只写在 `rewardMedal` 里、`rewardMedal` 只被 `onMedalComplete` 在勋章**有 `medalRewardGroup`** 时调用 ⇒ 无奖励组的勋章完成时**不推送**，该函数只推 `rewardPending`；金本三条 syncData 的 `pushMessage` 只有 `serverNotice` 可对照。内容包 `medal_table.MedalList` 1679 枚中 `MedalRewardGroup` 非空仅 **2 枚**（`medal_player_recruitcount_03/_05`），过滤后「推洪水」风险消除。
  - 实现：`medal_progress.rs` 的 `MedalDef` 加 `has_reward_group`（读 `record.list("MedalRewardGroup").len()>0`），三处「首次写 `fts`」只在带奖励组时把 id 收进 `finished_ids`（是否首次达成不受影响，`finished` 计数仍为全部新达成）；`dtnext-shard` 的 syncData 响应在 `user` 之后、`playerDataDelta` 之前追加 `pushMessage:{medalFinish:{idList}}`，带推送的响应**不写** body 缓存，WAL 重放的 `OP_SYNC_DATA`/`OP_MEDAL_BATTLE_ACHIEVE` 只补状态不重推。
  - 验证（合成种子 + 冻结 1760000000，实现者 16 项 + QA2 独立 45 项断言全绿）：A 本轮 5 枚达成、`pushMessage` 恰为 `["medal_player_recruitcount_03"]`（无奖励组的 joingame/rc01/rc02 `fts` 已写但不在 idList、未达成的 rc05 不推）；B 同 ts 二次同步静默、响应逐字节稳定；C gzip 与 identity 的 JSON 一致、最小存档无 `pushMessage` 键且缓存命中；D SIGKILL 后 WAL 重放补 5 枚 `fts` 但不重推；E 真实存档不误推、存档文件未被改写。
  - 取舍/遗留：官服在「完成事件当下」推、本仓在下次 `syncData` 回算时补推（时机差，未真机对照）；战斗结算路径（battleFinish）不推弹窗；带推送的响应不写缓存，断连即丢提示；段位模板章将来若配奖励组会漏推（当前数据无此情况）；`contracts/type-map.json` 的 `SyncDataResponse` 未列基类字段 `pushMessage`（文档缺口，未改契约）。
- 第一百一十七切片：累计型战斗统计勋章 2 族 32 枚（`TotalSimpleTokenCount` 27 + `PassStageKilledTotal` 5，目标位冻结语义）
  - 动机：第一百一十一/一百一十四切片把「单场统计」与「存档回算」两族清完后，剩下数量最大的**可回算**族是累计型——`TotalSimpleTokenCount` 27 枚、`PassStageKilledTotal` 5 枚此前进度恒 0；审计曾判「目标推导不明」暂缓（存档 `val` 非空且目标值不等于 `unlockParam`，如 param 48 → `[[80,80]]`）。
  - 判据（内容包文案 + 客户端数据 > 参考实现）：`medal_table.MedalPerData.GetMethod` 官方文案说明 `TotalSimpleTokenCount` 是「活动期间**累计触发**某战场统计 N 次」（param `[活动 id, 统计键, 目标, 排除关卡清单]`），`PassStageKilledTotal` 是「累计击杀清单内敌人 N 个」（param `[通关门槛, 关卡清单, 敌人清单, 目标]`）；客户端 `data_buff_templates.json` 的 `LogExtraBattleInfo._key` 证实 param[1] 是战报 `extraBattleInfo` 的键而非物品事件；`param[3]` 是**排除**关卡清单（官方文案「不包含教学关」）。目标位推导的关键实证：真实官服档里 `37side_10` 的 `val[0][1]=100` 而当前包 param 是 75、`40side_10/105` 是 15/30 而现包 10/20、`38side_07` 是 200 而现包 150 ⇒ 官服首次写条目时**冻结**当时内容包的 target，之后不再回写。
  - 实现：`medal_progress.rs` 新增累计族分支与 `BattleMedalOutcome{achieved,counters,vals}`——结算时把本场增量写进 `dnExt.medal.counters.<key>`（key = 模板|活动|统计键，同活动同统计键共享累计量），刷新时按「存档基线 + 计数器」判 crosses 目标（目标位优先沿用存档冻结 `val[0][1]`，新条目才用当前包 param），达成时 `val=[[progress,target]]`、`fts=now`（不夹到目标位，与官服 `66/30` 同形）；`battle.rs` 的 outcome 带 `medal_counters`/`medal_vals`；shard 的 WAL op **210** payload 从 `{medalIds}` 扩为 `{medalIds,counters,vals}`，重放顺序 counters→vals→fts（旧 WAL 缺新字段按空处理，兼容）。
  - 验证（真实存档种子 + 冻结 1760000000，46 项断言全绿）：A 真实档 32 枚首次 sync 与官服档 `val/fts/rts` **零差异**、二次同步幂等、冻结目标不回写；B 累计计数 19→20 跨目标点亮、kill -9 后由 WAL 重放恢复计数器且不翻倍；C 失败（completeState<门槛）不计数；D 排除关（param[3]）里完成不计数；E 演习不累计；每组 SIGKILL 后 exitCode=null/signalCode=SIGKILL、stderr 0 字节。
  - 取舍/风险：累计章达成无独立 `pushMessage`（只走 delta）；刷新半程的 `val` 不落 WAL（靠 counters 重算恢复）；`act30sre_tr01` 在当前包 `stage_table` 未核验（只影响 `30side_09` 的排除判定）。
- 第一百一十八切片：`/charBuild/upgradeSkill` 补精英化前置 + 解锁/条件链全量对拍（49 项断言）
  - 动机：解锁/条件链审计一直缺少「写入侧条件」的覆盖——此前只对 `battleStart` 的关卡解锁、`finishStoryStage` 的锚点链做过核对，技能升级这类「按干员状态设闸」的写路由从未对拍。
  - 判据（内容包数据优先）：`character_table` 的 `AllSkillLvlup` 实测 `UnlockCond`——技能 2/3/4 级无 `UnlockCond`（视作 PHASE_0），5/6/7 级各 506 条要求 `PHASE_1`（精英化一），**没有任何档位要求 PHASE_2**；参考实现 `char.ts:573-581` 同语义（其注释写「7 级需精二」与数据不符，以数据为准）。
  - 实现：`char_ops.rs` 的 `upgrade_skill` 在扣材料前按目标档位校验 `evolvePhase >= 所需 PHASE`，不满足返回 `RuleError::bad_request`（受影响的是所有干员的 5/6/7 级升级请求——此前 E0 干员可以一路升到 7 级）。
  - 条件链对拍（49 项断言 / 11 个冷启动实例 / 11 份构造种子，修前 45/47 → 修后 49/49）：A-E 技能档位（E0 封顶 4 级、E1 全放行、E0 答 4→5 与 4→7 均拒、非法/未知技能拒绝）；F `battleStart` 的 `UnlockCondition` PASS=2 / COMPLETE=3 边界（`main_01-02`、`main_00-01#f#`、`main_08-05`、`act10d5_02` 的 k=0..3）；G `finishStoryStage` 锚点链（`st_08-03`→`main_08-05`、`state`/`noCostCnt` 幂等、未知关 result 1、无条件关不播种）；H `#f#` 关 `noCostCnt=0`；I `campaignV2` 关卡闸门（`camp_01`←`main_01-05`）。
  - 已排查未改（NOTES 记录理由）：无条件关卡不播种、`battleStart` 不校验「已入档」presence（与参考一致，但会创建默认条目）、`mainStageProgress` 不推进（`main_*` 的 `StageType` 为 None）、`finishStoryStage` 不校验 `st_` 前缀、`storyreview` 无播种/无 `UnlockStoryGroup` 事件；数据侧 `CLIMB_TOWER` 关卡 0 条 `UnlockCondition`（塔解锁不由条件链决定）、`ExtraCondition` 全表为空。
  - 风险：技能档位拒绝口径是 200 + 空 delta（参考实现抛 400），未接真实客户端验证 UI 提示；WAL 重放路径未覆盖该拒绝；内容包里有 2/1/1 个技能档位缺 `UnlockCond`（按 0 放行）。
- 第一百一十九切片：单场战斗统计勋章族 39 枚 / 14 模板 + WAL 重放顺序缺陷（medal）。
  - 动机：勋章引擎已支持 37 模板（累计型两族在第一百一十七切片补齐），但「单场战斗统计」45 枚仍无分支——这批模板要求「在某关打出某战报统计」，全部可从战报 `BattleData` 的 `completeState` / `extraBattleInfo` / `enemyStats` 回算，且真实官服档已有 26 枚达成样本可逐值对拍。
  - 判据：14 个模板的 `unlockParam` 形状与判定全部对齐参考实现 `stage.ts` 的 handler 行号——BossRush（`completeState>=gate` 且命中 BossRush 关）、TrapSurvived/TrapSurvivedLess、CutTree（方向位）、ActiveLess、ActiveTotal（累计型，跨关累加）、AtLeast、TechTree（命中清单计数）、Tower、DetailDiffCountMore、LessDeploy（**严格 `<` 上限**）、EnemyActiveLess（`enemyStats` 精确匹配 (enemyId,counterType) 的行，缺行按 0）、KillSurvive（只看 enemyId）、StoryStageSome（清单内 `state>=3` 关数）。`extraBattleInfo` 的键是复合键（如 `"DETAILED,<key>,..."`），按「键名含参数子串」聚合，与 DoctoratePy `mission.py:380-399` 同口径。
  - 写档形状按真实档实测分两类：多数模板写 `val=[[1,1]]`；LessDeploy（3 枚）与 DetailDiffCountMore（1 枚）写 `val=[]`，与官服存档一致。跳过 3 模板 6 枚（ReedResidue 3、DeadInLess 2、WithoutBossShield 1）——参考实现本身是占位、无战报统计键证据，跳过不产生对拍差异（DeadInLess 真实档已达成的 2 枚保持原状）。
  - 顺带修掉一个跨切片的真缺陷：WAL op 210 重放顺序原为「先写 val 再补 fts」，`entry_done` 判真后 fts 永远补不回，kill -9 后累计型勋章「有进度没点亮」；改为 counters→medals（补 fts）→vals 后恢复正确，第一百一十七切片的两族同样受益。
  - 验证：`tmp/slice-medal4/probe.mjs` 49 项断言全绿——真实档 26 枚 `val/fts/rts` 零差异、隐藏蛋章 3/5 未达成、12 个模板各「反例不达成 + 正例达成 + 写档形状」、ActiveTotal 49→50 累计、SIGKILL 重启后 fts/val 恢复且不重复、stderr 为空。battleFinish 延迟（release，含 WAL 落盘）p50 2.88ms / p95 4.43ms（n=24）。
  - 覆盖变化：勋章引擎模板 37 → **51**，覆盖 1281 → **1320** 枚（1679 的 78.6%）；剩余最大两块是活动族 120 枚、rlv2/sbv 89 枚（阻塞在未实现端点）。
- 第一百二十切片：危机 V1 分数章、复刻轮换分数章、累计签到章与战役消费章 32 枚（medal）。
  - 动机：勋章路线图里「危机 V1 残余」「复刻轮换」「角色杂项」三组共 46 枚，其中 32 枚有可用存档数据源；这批的共同点是「可回算」，但每条判定都要先解出参数语义与时间口径。
  - 判据：`CrisisStageScoreBeforeTime`（12 枚）读 `crisis.permanent.point`（赛季历史最高单场风险）且要求**同步时刻** ≤ `param[3]` deadline——参考实现是在事件发生时刻 `now()` 与 deadline 比，回算用「point≥18 且 now≤deadline」等价，明确不用 `pointList` 领奖时间（实测它比勋章 `fts` 晚 26~53 秒）；`RecalRuneStageScoreSome`（16 枚）参数是 `[seasonId, stageId, threshold]`，读 `recalRune.seasons.<season>.stage.<stage>.record`；`TotalCheckinCount`（3 枚）进度 = `max(checkIn.showCount, 冻结基线 + 签到事件计数)`，签到成功与 WAL 重放各 bump 一次；`CampaignsDiamondLimit`（1 枚）要求 `campaignsV2` 分区存在 + 有参战记录（`instances` 任一 `maxKills>0` 或 `campaignCurrentFee>0`）+ `campaignTotalFee>=1800`（新号只调 getInfo 不发）。
  - 跳过 14 枚：`CrisisTempClearSome` 12 枚无数据源——参数里的 `rg1..rg13` 是任务组列表且参考实现 handler 不使用它，进度实际来自「当日 `challenge.taskList` 全部领取」事件，而本仓不写 dailyTask、`v1_challenge_reward_task` 从不写 fts ⇒ 事件永不可触发；`FullPotentialOverflow`、`PermUpgrade` 各 1 枚无字段/无数据源。
  - 验证：`tmp/slice-medal5/probe.mjs` 30 项断言全绿——真实档 32 枚 `{val,fts,rts}` 逐枚零差异且首同步 delta 无 medal；危机窗口内/过期/分数不足三态、复刻 record 8 → 8 分章与 15 → 两枚、战役无分区/空分区/达标三态、签到 359→360 点亮且二次签到不重复、SIGKILL 重放不双计且 medal 子树逐字节一致。
  - 覆盖变化：勋章引擎模板 51 → **55**，覆盖 1320 → **1352** 枚（80.5%）；剩余 118 模板 247 枚。
  - 顺带实测结论：当前 HEAD 回算真实档会补亮 16 枚官服未点亮的章（`PassStageSome` 14 + `CharPotential` 1 + `JoinGameDays` 1 + 集齐章 `stage_complete_02`）——这是「回算式 vs 事件驱动」的系统性偏差，本切片只把 32 枚压到零差异，其余留给后续切片。
- 第一百二十一 切片：集齐章（`PreMedalIdList` 空 `Template` 80 枚）改为事件驱动结算（medal）。
  - 动机：勋章表里 80 枚 `Template` 为空的「活动纪念章」一直没有通路；调研（`docs/research/activity-medal-spec.md`）证实它们与内容包 `PreMedalIdList` 非空集合 **1:1 重合**（80/80，无第三类）——不是活动表映射，而是「集齐前置章」章。
  - 官方行为（证据）：真实档 17 枚已达成章的 `fts` 与「最后一张前置章 fts」**逐秒相等**（17/17）；77 个成套组中 16 组全达成 → 集齐章 16/16，61 组未全 → 0/61；唯一反例 `stage_complete_02`（前置 2024-05 全达成、该章 2025-04 才进表）存档至今 `fts=-1` ⇒ 官方只在「前置章达成事件」结算，登录不回溯补发。客户端也没有任何发章入口（只有 rewardMedal/setCustomData/setCardShowMedal），发章是服务端权威副作用。
  - 修法：`refresh_medals` 记录「本轮首次点亮集合」，第二轮集齐章逐枚门控——**只有该章的任一前置章在本轮首次点亮**时才结算（写 `fts=now`、`val=[]`）；已达成条目一律不动。原实现每次 `syncData` 都跑第二轮，导致真实档首次登录补建官服没有的 `stage_complete_02`（与官服差 1 枚）。
  - 验证：真实档 80 枚集齐章逐键与官服档一致（17 达成、`stage_complete_02` 保持 null、63 未达成）；删一张前置章 `fts` 后同轮点亮集齐章且 `fts==now`；后续 syncData 逐字节稳定；SIGKILL 重启一致、全程 stderr 为空（26 项断言全绿）。
  - 覆盖变化：集齐章 80 枚进入可达成通路，覆盖 1352 → **1432** 枚（1679 的 85.3%）。
- 第一百二十二切片：mission 引擎数据口径对齐（目标位表 / 回算计数 / 周期档位表 / SO 播种门控 / 解锁 sweep）。
  - 动机：mission 路由判定已 OK（108/109），但引擎口径仍与官服存档多处偏差——目标位靠猜、HasChar 漏判精英阶段/职业筛选恒失败、超额进度被夹回、周期档位表不随期替换、SUB 关卡条件解锁链不常驻、特勤干员两桶无条件播种。
  - 目标位 `target_of`：官方 `progress[0].target` 按模板参数位取值，用内容包 1208 条参数 + 真实官服档 477 条节点全量对拍重写后 **0 差异**（HasChar/HasRoom=Param[1]、HasEquipment=Param[3]、CompleteStage 分 0/2=Param[2] 分 3/4=Param[1]、StageWithAssistChar/NormalGacha=Param[2]…）；播种/链式推进/回算共用。旧「最大正整数」会把 `sub_163` 写成 5000（官方 2）。
  - 回算模板：HasChar 补 Param[2] 精英阶段门槛并返回真实计数；**`Profession` 是 int 枚举**（旧实现按字符串读恒空 ⇒ 带职业筛选任务永不完成）；HasRoom/HasEquipment 计数口径（`guide_54`=2/2、`sub_20004`=4）。
  - 事件/领取不夹取：真实档已领取条目存在 `value>target`（`sub_11`=2/1、`guide_34`=12/1、`guide_64`=13000/5000、`guide_66`=22795/500）；周期奖励档位表**整表替换**为当期组（旧期 id 不保留）、跨期兑换防刷。
  - 解锁链：内容包 `UnlockCondition` 只有 `StageCondition`（59 条），关卡通关后补扫 state1→2 并补跑 SUB 组解锁（组头索引缓存）。
  - 特勤干员播种（裁决）：两桶改为「拥有对应特勤干员（`NodeUnlockMissionData.Value.MissionGroup`=charId）才播种」，周任务另需 main_03-08 通关；真实档无 SO 干员也无这两桶；旧桶不删。Q6（29 项重复 progress）按 DoctorateTs 自认 bug 产物保留归一化。ACTIVITY 盲发按证据保留（无进度源，收紧需新端点）。
  - 验证：`tmp/slice-mission/probe.mjs` **87 断言全绿**（真实档首同步零差异、领取/链式/兑档/超额/幂等/SIGKILL WAL、跨天跨周换组、SO 门控、解锁 sweep、批量/活动）；syncData p50 无回退、battleFinish +0.5ms；build 0 warning、contract 310/348/309/348。
- 第一百二十三切片：勋章事件驱动与回算误点亮逐族修正（medal）。
  - 动机：第一百二十切片遗留的「回算真实档会补亮官服未点亮章」修前实测 **15 枚**（PassStageSome 13 + CharPotential 1 + JoinGameDays 1；12 枚点亮 fts、3 枚仅改写 val；`stage_complete_02` 已由 121 门控）。
  - `PassStageSome`：官服只在**活动期按通关事件**累加、活动外复刻/重打不推进（`13d5_06` 官服 3/8 而 8 关全 state=3）。改为事件驱动：窗口取 `activity_table.BasicInfo.StartTime/EndTime`，battleFinish 在窗口内把「清单内达标关卡数」写进 val（半程进度经 WAL op210 `vals` 恢复），登录回算退出。
  - `CharPotential`：「满潜」= `potentialRank>=param[1]`（旧 `rank+1` 误计 rank4；`_01/_02/_03` 三枚官服 val 交叉验证）。`JoinGameDays`：官方 syncData 按 **1-based UTC+8 日历日差**推进（官服 `joingame_01..05` fts 5/5 证据）、只推进已有条目；真实档 1729/1825 是 2025-04 导入冻结值（冻结 1760000000 下点亮属时间驱动，dual-clock 1744900000 下 1812/1825 不点亮）。
  - 集齐章事件丢失（QA4 M1）：battleFinish/干员密录直写 fts 落 `dnExt.medal.pendingFinished`，refresh 并入 `newly_finished` 后清空（WAL 重放臂同样落 pending）；补嵌套前置不动点。
  - 覆盖：`SimpleTokenCountMoreInManyStages` 1 枚落地；引擎模板 55→**56**、覆盖 1432→**1433** 枚（85.4%）。保留：`CrisisUseAssist`/`CrisisV2UseAssist` 17（危机自有结算内核+外部赛季映射）、`FullPotentialOverflow`/`PermUpgrade` 2（无数据源）、medalFinish 事件时机（端点契约无 pushMessage）。
  - 验证：`tmp/medal-align/probe.mjs` **54 断言全绿**（真实档 PassStageSome 13+CharPotential 1 零差异、694 枚已达成逐字节不变、dual-clock、M1 live/WAL/SIGKILL、活动窗口内外、rewardMedal 推送）；qa4 反向探针 B4 转 PASS。
- 第一百二十四切片：解锁/条件链门控（battle/quest/storyreview）。
  - 动机：条件链此前只对拍过读侧枚举与技能档位，本轮对已实现路由的解锁/条件字段做系统盘点（26 行证据表）并修 4 处 DEV/BUG。
  - **BUG 免费源石**：finishStoryStage 只查关卡存在 → 任意关可置 state=3 白拿 4002×1。改为要求 `StageData.IsStoryOnly==true`（208 关，不用 `st_` 前缀以免误杀活动剧情关），奖励改读 `StageDropInfo.DisplayDetailRewards` DropType∈{1,8}（197/208 剧情关恰为 4002×1，`spst_*` 走 getCowLevelReward 不重复发）。
  - **DEV 未开放关卡可玩**：battleStart/finishStoryStage 增 `stage_table.StageValidInfo` 开放窗口门，只拒绝「窗口整段仍在未来」的关（未上线活动/新章节/突袭关），拒绝口径与 UnlockCondition 一致（result=1、不扣理智、不落凭证、不写档、不落 WAL）；有意不校验 EndTs（私服「已结束活动仍可游玩」定位，Lead 裁决保留）。
  - **DEV 解锁链免理智次数**：新解锁条目 `noCostCnt` 恒 0（真实档 276 个已解锁未打关卡里 271 个为 0；旧实现按标记写 1 每关多一次免理智）。
  - **DEV 非法 state/重复首通**：`completeState` 按 CS 枚举收敛（`PlayerBattleRank` 无 4、`PlayerStageState` 0..3），落档夹到 3、首通只看首次 3 星、completeTimes 只按 2/3 累加（旧实现可写 state=4 并用 3/4 星交替反复领首通奖）。
  - **DEV 剧情回顾绕过**：unlockStoryByCoin 按 `StoryReviews[group].InfoUnlockDatas[].UnLockType` 只允许 USE_ITEM（132 条）并按数据 CostItemId/Count 扣（恒事相碎片×1）；shard live/WAL 重放同源传 package。
  - 保留：模组任务引擎 MISSING（`uniequip_table.MissionList` 978 条无写入点，建议单独切片）、storyreview 播种 MISSING、tower 困难解锁无数据字段。
  - 验证：`tmp/slice-unlock/probe.mjs` **47 断言全绿**（真实档 dungeon/storyreview/diamond 逐字节不变、身份/奖励/幂等/WAL、窗口放行拒绝、noCostCnt、cs=4 边界、storyreview 门控、UnlockCondition 口径不回退）；build 0 warning、contract 310/348/309/348。
- 第一百二十五切片：economy 剩余项（异常礼包双入口防护 / pay 免支付配置门控 / templateShop 窗口与分组解锁 / 凭证区月度轮转 / Extra 过期窗口）。
  - 动机：audit 的 P0 列表部分已在更早切片修复（templateShop 只读、首充 doubleCount、LS 月度重置、saveBattleReplay、recalRune），本轮先回归验证再修**剩余**：异常礼包超发、pay 绕过、templateShop 无窗口/解锁校验、HS/CLASSIC 不轮转、Extra 过期窗口顺移。
  - 异常礼包 fail-closed：夹具 `CS_6`（diamondNum=doubleCount=99999）为测试礼包，加载期从 `getCashGoodList` 剔除 + `buy_cash_good` 购买/发货前复核（`diamondNum∈1..=1000`、`doubleCount∈{0,2×diamondNum}` 或特例 `(1,3)`）；`/shop/buyCashGood` 与 `/pay/confirmOrder` 同源拦截。**pay 免支付 fake 模式**原硬编码 `true`（默认配置可发 99999 源石）→ 改为受 `shop_free_cash` 配置门控（默认 real，未支付订单拒发；开启保留私服便利但仍受礼包拦截）。
  - 首充口径（PRTS 源石交易所原文）：`doubleCount` = 首充到手总量（￥6=3、￥30=12、￥648=260），非首充 `diamondNum+plusNum`；audit 初稿「doubleCount+plusNum」被否。
  - templateShop/buyGood 补营业窗口（内容包 `activity_table.BasicInfo.TemplateShopId → [StartTime, RewardEndTime]` 权威，外置表兜底，同商店复刻多期任一覆盖）与 `preGroup` 分组解锁（前一组买完才解锁）；窗口外/未解锁 `result:1` 零副作用。
  - 凭证区轮转（PRTS 原文）：LS（既有）+ **HS.info/HS.progressInfo**、**CLASSIC.progressInfo** 每月 1 日 04:00 惰性轮转（dnExt 月键、幂等、WAL 重放一致、节点不存在不建空节点）；采购 ES/情报 REP 批次缺数据保留。**Extra** 列表不再把过期窗口顺移到 now±90 天（`goodEndTime=-1` 无期限），购买侧按原始窗口拒绝。
  - 验证：`tmp/slice-economy-p0/probe.mjs` **55 断言全绿**；真实档首同步差异仅 `shop.LS/HS/CLASSIC` 跨月轮转 + SOCIAL 日刷新（`tshop` 逐字节不变）；build 0 warning、contract 310/348/309/348。
- 第一百二十六切片：crisisV2 战报验证计分（battle 剩余项；crisisV1 奖励保留）。
  - 证据：客户端 `CrisisV2BattleFinishRequest : CommonFinishBattleRequest, IFinishBattleWithLog`——`data` 是 AES 战报（含 `completeState`，与 quest/recalRune 同源），`battleLog` 只是 `BattleLogger.Journal` 的 base64+zip（只有 WIN/LOSE/击杀数，**无星级**，不能计分）。
  - 改前：`v2_battle_finish(state,tables,now)` 不接收战报，非通关也计分；QA6 基线实测「垃圾 battleLog → 200 且 scoreSingle 被写」、`runeCount` 恒 `[0,0]`。
  - 修法：net 从原始 body 只读提取 `data`（契约零改动）→ shard 透传 → rules **先验后算**：缺/坏 data 400 且**不消费 `v2Pending`**（可重试）；只有 `completeState>=3` 才计分；合法非通关消费上下文不写分；`runeCount=[n,n]`（非空 runeId 数）；WAL op177 增 `cleared`（旧记录缺省=旧行为）。
  - crisisV1 三兑奖：外置 `data/crisis` 无 reward/items、内容包 `crisis_table` 无 challenge 奖励定义、参考实现也只写时间戳 ⇒ **保留只写时间戳**（数据源缺失，不臆造）。
  - 验证：`tmp/slice-battle-p0/probe.mjs` **43 断言全绿**（cs=3 计分与独立复算、cs=2 不计分、坏/缺 data 400+pending 保留、SIGKILL 重放、saveReplay/recalRune 回归）；build 0 warning、contract 不变。
- 第一百二十七切片：模组（uniequip）任务引擎——MissionList 978 条可推进、模组解锁链路打通。
  - 动机：`equip.rs` 只读 `equipment.missions`，全仓无写入点 ⇒ `uniequip_table.MissionList` 978 条任务永远不完成、新模组永远解锁不了（audit MISSING）。
  - 实现：新增 `equipment_mission.rs`——内容包 978 条 / 32 模板 → **30 模板 / 962 条（98.4%）**（SUM 8 族累计、FIELD 8 族场次、ONCE 14 族指定关三星+干员上场+统计阈值）；战报统计 `totalDamage/charAdvancedStats/charStats/skillTrigStats/extraBattleInfo`（逐干员 `KILL_COUNT` 归因）；SUM 超目标不夹取、缺统计 fail-closed、不写未命中/未拥有/已完成/**已解锁模组**条目（真实档 329 已解锁模组而 `equipment.missions={}` 的实证）。
  - WAL：新增 op **211** `OP_EQUIP_MISSION_PROGRESS`（payload `{missions:[[id,value,target]]}`，5 个标准结算 route 与 op210 同款），live/replay 共用 `apply_advances`、旧 WAL 兼容。
  - 跳过 2 模板 16 条（`EquipmentDeployCharOrder`/`EquipmentDeployOneNoEvac`，依赖「第一位部署」顺序，战报无 wire 字段，不伪造）。
  - 验证：`tmp/slice-equip-mission/probe.mjs` **37 断言全绿**（真实档 equipment 仍 `{}`、SUM/FIELD/ONCE/击杀正反例、演习/失败/缺统计不推进、op211 SIGKILL 重放不丢不重、两任务完成→`unlockEquipment` 成功扣 ItemCost）；build 0 warning、contract 不变。
- 第一百二十八切片：剧情回顾（storyreview）播种与解锁链语义对齐。
  - 背景：审计把 storyreview「无播种」记为 MISSING——真实官服档 `storyreview` 是 58 组 / 906 条，首同步后我们的档里缺组缺条目，`readStory` 对未入档条目只回空、不落档，`UnlockStoryGroup` 类勋章（21 枚）因此永远没有进度源。
  - 证据：`finishStoryStage` 的 `story_table.storyId` 与 `StoryReviews.InfoUnlockDatas[].StoryId` **零重叠**（不能拿通关当播种入口）；官服条目 `uts` 成对同秒=通关时按关批量写入；`USE_ITEM`（132 条）只能由碎片解锁、不能靠阅读白嫖；`CharStoryUnlock` 的源是 `troop.addon.story.fts`（干员密录），与 storyreview 无关。
  - 修法（`story_review.rs`）：`package_story_group` 用内容包 `StoryReviews.InfoUnlockDatas` 反查组（不靠 storyId 前缀猜组）；`read_story` 未命中且内容包有配置时补建最小组 `{rts:-1,stories:[]}` 并幂等追加 `{id,uts,rc:1}`，**`USE_ITEM` 条目拒绝播种**（`:290`）；`unlock_story_by_coin` 组缺失时按内容包补建（旧实现组不存在直接不可达）。不做登录期回算/按关反补（避免补出未看剧情）。
  - WAL：op 103 先写后处理，重放用 `record.ts` 作 `uts`（与首写逐字节一致、不双写），payload 未变向后兼容。
  - 验证：`tmp/slice-storyreview/probe.mjs` **22 断言全绿**（真实档 58 组 906 条逐字节不变、播种幂等/未知 id fail-closed/`USE_ITEM` 门控/已存在条目 rc+1、碎片补组后 `medal_hidden_13mini_01` 0/6→1/6、`STAGE_CLEAR` 反例、SIGKILL 重放不双写）；readStory 未命中时全表遍历（491 组 / 2061 条）单次 <1ms；build 0 warning、contract 310/348/309/348。
  - 取舍：BY_START_TIME 活动组仍靠首次 readStory 入档（不在活动开启时批量播种）；官服 uts 形状指向「通关时按关写入」，本实现是事件代理口径（WEAK 折中，已记 `docs/audit/storyreview.md`）。
- 第一百二十九切片：charBuild 24 条路由审计 + 5 处条件链修复。
  - 审计产量：新增 `docs/audit/charbuild.md`（24 行逐路由表：**OK 14 / WEAK 5 / BUG 5（全修） / DEV 0 / MISSING 0**），审计未覆盖族由 38 条降到净 6 条（原始 9、其中 3 条重复；charBuild 24 + storyreview 5 转已审计）。
  - 修复（都在 rules 层，未改 shard/net/契约）：① `/charBuild/addonStage` 悖论模拟门控——`mem_` 关卡只能经 addon 入口开战，且必须持有干员、达 `HandbookStageData.UnlockParam[AWAKE]` 的精英化阶段/等级、已过 `StageGetTime`，堵住任意玩家直开 316 个 `mem_` 关卡白嫖首通奖励；② `evolveChar` 强制逐阶（E0 直跳 E2 会跳过精一材料）；③ `completeUpgradeSpecialization` 校验训练室在训实例 `state==2` 且请求技能与 `targetSkill` 一致（原实现空训练位也能零材料结算任意技能）；④ `changeCharTemplate` 补 `char_patch_table.UnlockConds` 校验（数据实测仅阿米娅两条：`main_08-16` / `main_14-20` PASS）；⑤ `upgradeCharLevelMaxUseItem` 满级先拒绝、不扣券。
  - 验证：`tmp/slice-charbuild/probe.mjs` **34 断言全绿**（真实档 `troop.chars`/`building.rooms` 逐字节不变、跳阶拒绝、模板解锁正反例、专精状态机正反例、持有/AWAKE/直开门控、SIGKILL WAL 重放）；build 0 warning、contract 不变。
  - WEAK 未修：`addonStage` 传非 `mem_` 关会退化为普通开战（仍全量校验，无害）；`setCharVoiceLan`/skin 的越权校验需改 shard 签名（P2）。
- 第一百三十切片：medalFinish 事件时机与推送信封可行性（只做调研，不落代码）。
  - 结论：`pushMessage` 是 `PlayerDeltaResponse`/`PlayerInitResponse` 基类字段，12 个 battleFinish 与 `FinishNormalGacha`/`BuildingSettle*`/`CheckIn`/`UpgradeChar|Skill`/`GetRewardMedal` 的真实响应类都支持；生成器加 `{name:push_message,wire:pushMessage,kind:json,source:compat}` 即可，无需改生成器；当前 310 端点里只有 `/medal/rewardMedal`、`/charBuild/addonStory/unlock` 声明 push，`syncData` 是手工拼。
  - 官方口径无一手抓包、来源互相冲突（Lua 只对 rewardPending 推，Express 额外推集齐章），因此本轮不实现；`docs/research/medal-finish-push-spec.md` §11 已固化 Phase1 实现清单（2 枚招募奖励组章在 `/gacha/finishNormalGacha` 即时推，契约 1 字段 + 1 调用点 + 定向结算 RecruitCount），下一轮按清单执行。
- 第一百三十一切片：medalFinish 完成事件即时推送（Phase 1：公开招募 2 枚奖励组章）。
  - 动机：第一百一十六切片把「首次达成推 medalFinish」的通道做出来了，但只在下次 `syncData` 回算时补推（toast 迟一拍），遗留清单要求按事件时机推送。`docs/research/medal-finish-push-spec.md` 已确认信封可行（`pushMessage` 是响应基类字段、生成器零改动），本轮落 Phase 1。
  - 对象：内容包 1679 枚里只有 2 枚同时是累计型且带非空 `MedalRewardGroup`——`medal_player_recruitcount_03`（300 次）/`_05`（1000 次），事件端点 `/gacha/finishNormalGacha`。
  - 实现：`medal_progress::settle_event_counter_medals(state,pkg,now,"RecruitCount")` 事件内定向结算（读冻结基线 + 计数器，只对 `fts<=0` 且达标的章写 `val=[[progress,target]]`/`fts=now`，新达成 id 落 `pendingFinished` 保证集齐章事件不丢，返回带奖励组的 id）；`recruit::FinishOutcome` 增 `finished_medals`；shard 组装 `[{"path":"medalFinish","payload":{"idList":[...]}}]`；契约 `/gacha/finishNormalGacha` 增 `pushMessage`（计数不变 310/348/309/348）。WAL op115 payload 不变——重放确定性重算且 `fts>0` 自动跳过，不推。
  - 验证：`tmp/slice-medal-push/probe.mjs` **23 断言全绿**（基线 299 的 `_03` 一次招募后 `[[300,300]]`/`fts=冻结时间`/`rts=-1` 且同响应 push 恰一条；`_05` 基线 999 同理；已达成/二次招募/syncData 补推均为空；未同步直接 finish 也能事件内冻结基线；无奖励组章只写状态不推；真实档招募不改变勋章；kill -9 重启保持、stderr 空；build 0 warning、contract -Check 通过）。
  - 遗留：Phase 2（5 个已有 `outcome.medals` 的 battleFinish 加推）以真机抓包为门槛；Phase 3 计数器模板通用结算暂缓；断连丢 toast 不重放。
- 第一百三十二切片：活动/沙盒可回算勋章 5 模板（叙拉古 / 深海 / 多索雷斯）。
  - 动机：`docs/research/activity-medal-implementation.md` 把剩余 118 个未支持模板逐个判定为「可回算 / 需事件 / 无数据源」，其中 6 个活动模板 + 2 个相邻模板能只读存档回算；本轮先做真实档可零差异对拍的 5 个（5 枚勋章），事件族与 rlv2/sbv 留后续切片。
  - 语义与数据：`ActivityUnlockSiracusaArea` 数 `siracusaMap.area` 里值 > 0 的区域（9/9）；`ActivityLikeOperaComment` 数 `siracusaMap.opera.like` 键数（10/10）；`ActivityTechTreeActive` 求交 `deepSea.techTrees`（5/5）；`ActivityTreasureGain` 把参数里的 `_rep` 后缀归一成基名后求交 `deepSea.treasures`（36/36；存档 42 键 = 36 基名 + 6 个 `_rep` 变体）；`CharmUnlock` 求交 `charm.charms`（48/48）。实现全部落在 `medal_progress.rs` 的 `evaluate_progress` 分支，约 120 行，无事件、无 WAL、无契约改动。
  - 验证：`tmp/slice-medal-area/probe.mjs` **55 断言全绿**——真实档 5 枚逐字节不变、勋章键集不增不减；半程档只增不减（5/9、3/10、3/5、30/36、40/48）且不提前点亮；条目缺失但分区已满时按达成补建 `val=[[目标,目标]]`/`fts=冻结时间`；kill -9 重放保持；两次启动 stderr 空；build 0 warning、contract 不变。
  - 取舍：`ActivityFinishCharCardTask`（两种口径 7/10 对应两枚官服 val）与 `GainCarAccessories`（回算 34 会超官服 20/30 的事件时点）暂不做，等口径裁决；`ActVecBreakV2PassStageBeforeTime` 缺首通时间戳只能近似，也不做。
- 第一百三十三切片：misc 族 9 路由审计（reslock / admin / templateTrap / performanceStory / survey），未覆盖归零。
  - 动机：`docs/audit/roster.md` 最后剩余的 9 条未覆盖路由；其中 5 条在 `battle.md` 已有逐行判定（复核维持原判），`reslock` 4 条是唯一还没审过的游戏语义面。
  - 结论：**OK 4 / WEAK 5 / DEV 0 / BUG 0 / MISSING 0**，0 代码改动。`reslock/lockInventory`、`unlockInventory` OK——存入资格 578 件与客户端 `canReslock` 同源、归零保留与官服库存惯例一致（真实档 inventory 296/400、consumable 36/45 为 count:0）、SIGKILL WAL 重放全绿；`lockConsumable`/`unlockConsumable` WEAK（官方 reslock 容器无样本，ts 复制与缺失实例重建语义未取证）。
  - 发现（未改代码）：契约元数据缺口——`contracts/type-map.json` 的 reslock lockInventory/lockConsumable、templateTrap、performanceStory 条目与 `endpoints.json` 不一致（envelope 误 plain / 类型 null），运行时以 endpoints.json 为准；被拒 reslock 请求先写 WAL 后校验（4×400 → wal 33→449B，重启 warn skip，与助战同模式，记 R1）。
  - 验证：`tmp/slice-misc/probe.mjs` **87 断言全绿**（真实档种子 + frozen 1760000000；A 22/B 17/C 15/D 12/E 9/F 8/G 4），文档 `docs/audit/misc.md`（162 行）。
- 第一百三十四切片：活动/矢量突破勋章 10 模板（事件族 P1 落地，18 枚）。
  - 动机：`docs/research/activity-medal-implementation.md` 把剩余 118 个未支持模板分成「可回算 / 需事件 / 无数据源」，其中 10 个活动模板（18 枚）在内容包里参数完整、且战报里已有可用的统计源（`enemyStats` / `extraBattleInfo` / `totalHeal`），属于「只需事件、不需新路由」的一批。
  - 语义与参数位：4 个单场 Flag 模板的 `param[0]` 是**活动 id 而非门槛**，必须在 `battle_template_done` 头部先分流（否则会把 `act35sre` 当门槛数字解析失败）：`ActivityPassStageWithSimpleTokenCountMore`=[活动,门槛,关卡,统计键,目标]、`ActVecBreakV2LevelSimpleEventAtLeast` 同形、`ActVecBreakV2PassStageWithEnemyKilled`=[关卡,敌人,计数类型,目标]、`ActVecBreakV2PassStageWithSkillUsed`=[关卡,统计键,目标]；6 个累计模板的 `counter_key` 是 `模板|活动[|统计键]`，`cumulative_battle_delta` 增 `pkg/now` 两参做「关卡属于该活动 + 活动窗口覆盖 now + `completeState>=2`」门控，`ActivityKilledTotal` 只数 `HP_ZERO`（参考实现 `DoctoratePy/server/mission.py:877` 同口径）、`ActivityBattleHeal` 读 `battleData.stats.totalHeal`。活动归属判定两级：先 `stage_activity_id` 前缀，再 `stage_table.Stages[stage].ZoneId` 查 `activity_table.ZoneToActivity`（补旧式 stage id）。
  - 实现：全部落在 `crates/dtnext-rules/src/medal_progress.rs`（`activity_flag_done`、`stage_belongs_to_activity`、`activity_cumulative_gate`、6 条 `cumulative_target`/`counter_key`/`cumulative_battle_delta`/`evaluate_progress` 分支）；`battle.rs` 的 `battle_stats_payload` 改为三元组并带出 `total_heal`，`BattleMedalStats` 增该字段。无 WAL、无契约改动（op210 payload 仍只带 medalIds/counters/vals）。
  - 验证：`tmp/s134/probe.mjs` **63 断言全绿**——A(act35side / frozen 1756500000) 两枚分别点亮且重复通关幂等；B(act3break 1791500000) 单场 Flag `[[1,1]]` + `ActVecBreakV2SimpleEventAtLeast` 累计 `[[5,5]]`、kill -9 重放不变；C(act1break 1748000000) 敌人计数 `FALLDOWN=3` 与技能统计 `sktok_trbox_1=3` 各自点亮；D(act48side 1768000000) 非活动关同数据不计数、20 杀不建半程条目、50 杀补 `[[50,50]]`、治疗 500000 补 `[[500000,500000]]`；E 活动窗口外不创建；F 真实档两次 sync 旧活动半程条目逐字节不变；各 case stderr 空。PERF syncData p50 20.13 / p95 25.30ms。
  - 取舍/未验证：`ActivityCutTree`、`ActivityConfinementTotal`、`Act25SideSimpleEventAtLeast` 三枚的活动关卡已从现内容包 `stage_table` 移除（无法开战），只做静态核对，与已测 `ActivityKilledTotal` 共用 `battle_info_stat` 分支，记 WEAK；`ActVecBreakV2SimpleEventAtLeast` 的 `param[1]`（1/3）含义未明已忽略；Flag 族不做活动窗口门控（与既有单场族一致）。
- 第一百三十五切片：勋章「活动/沙盒」P2 三模板（6 枚：角色卡片 / 自走车装备 / 核心突破限时）。
  - 动机：第一百三十二/一百三十四切片把活动勋章分成「可回算 / 需事件 / 无数据源」并落完前两批后，P2 还剩三个**只读存档、但口径或目标位需要裁决**的模板；本轮按「官服 val 是事件时点冻结值、回算只保证达成正确」的口径把这三模板落地。
  - 语义与数据：`ActivityFinishCharCardTask` 参数 `[目标角色数]`，进度 = `siracusaMap.card` 里「所有 taskRing.state==3」的角色数（真实档 10/10，与第二枚官服 `[[10,10]]` 零差异；第一枚官服 `[[7,7]]` 是事件时点冻结值，回算会写 `[[10,7]]`）；`GainCarAccessories` 参数 `[分号分隔的 34 件自走车装备, 目标数量]`，进度 = 清单与 `car.accessories` 求交（真实档 34 件，官服 `[[20,20]]`/`[[30,30]]` 同为冻结值）；`ActVecBreakV2PassStageBeforeTime` 参数 `[活动, 通关门槛, 12 关清单, 截止时间戳]`，进度 = 清单内 `dungeon.stages[id].state >= 3` 的关数、**目标 = 清单关数**（数据没有单独目标位），且 `now > deadline` 直接不处理（既不可能再达成，也不把已有 val 改小）。
  - 实现：全部落在 `crates/dtnext-rules/src/medal_progress.rs::evaluate_progress` 三个分支（约 100 行），复用既有「进度只增不减 / 不夹目标 / 半程不建条目 / `fts>0` 冻结」框架；无事件、无 WAL、无契约改动。
  - 验证：`tmp/s135/probe.mjs` **50 断言全绿**——A 真实档 6 枚（含两枚未达成的 `act*break_055`）逐字节不变、勋章总数不变、二次同步稳定；B 自走车 18 件半程不建条目 → 21 件点亮 `[[21,20]]` → 34 件一次点亮两枚；C 角色卡片 7 人点亮第一枚 `[[7,7]]`、10 人第二枚 `[[10,10]]`、缺 `card` 分区不 panic；D 核心突破 5/12 半程不建条目、12/12 截止前点亮 `[[12,12]]`、截止后不再建；E kill -9 重启结果保持、stderr 空；G 已有半程条目按新进度更新且未达标不补 `fts`；H 截止时间边界（`now==deadline` 生效、`+1` 不生效）。PERF syncData p50 39.18 / p95 66.11ms（机器负载波动，功能无额外全表扫描）。
  - 取舍/未验证：`ActivityFinishCharCardTask` 与 `GainCarAccessories` 的官服 val 是事件时点冻结值，回算在新档上会写入「当前总数」（超过目标），与官服 val 形状有差异但达成状态一致（真实档因 `fts>0` 冻结而零差异）；`ActVecBreakV2PassStageBeforeTime` 的截止时间不可验真（存档无首通时间戳），截止后一律不点亮属保守口径。
- 第一百三十六切片：/activity/vecBreakV2/changeBuffList 校验对象修正（关卡 id → 战备 rune id）。
  - 动机：参与 P2 勋章调研时发现一处**真错**——`change_buff` 把 `buffList` 的每个元素当关卡 id 用 `stage_table` 校验（`vec_break.rs` 旧实现），而客户端 `activatedBuff` 的元素是 `activity_table.TypeActVecBreakV2Data[<season>].BattleBuffDict` 的 **rune id**（`VecBreakV2SquadBuffItemModel` 按 `battleBuffDict` 反查展示），`changeBuffList` 正是写这份列表的端点 ⇒ 客户端发合法 rune id 会被我们 400，端点实际不可用。
  - 数据：三个赛季的 `BattleBuffDict` 各有 16 个 rune（`act3break_rune01..16`、`act2break_rune01..16`、`act1break_rune01..16`），与 `unlockParam` 里 `act3break_rune01..08` 是同一套 id。
  - 实现：`crates/dtnext-rules/src/vec_break.rs` 新增 `season_buff_ids`（`season_detail` → `BattleBuffDict` 键）与常量 `BATTLE_BUFF_FIELD`；`change_buff` 改为按赛季 rune 集合逐项校验（错误文案「未知战备补给: …」），整表覆盖语义、WAL op207、契约均不变。
  - 验证：`tmp/s136/probe.mjs` **22 断言全绿**——A rune01/02 落档、整表覆盖、空列表清空；B 未知 rune/关卡 id/未知活动/部分非法整体拒绝均 400 且不改档；C 旧赛季 rune 合法、跨赛季 rune 拒绝；D kill -9 后 WAL 重放保持、两次启动 stderr 空；E snapshot>0 快照模式也保持；PERF changeBuffList p50 0.38 / p95 0.77ms。
  - 取舍：不做法「同时接受关卡 id」的兼容分支——旧行为是错的那一侧；`defend_finish` 首通把 stage_id push 进 `activatedBuff` 的旧建模（参考实现同错）本轮未动，已记入审计 WEAK 待单独裁决。
- 第一百三十七切片：危机合约助战勋章 `CrisisUseAssist` 12 + `CrisisV2UseAssist` 5（17 枚）。
  - 动机：勋章盘点里危机族还剩 17 枚 `*UseAssist` 未支持，卡在「危机战斗不记录是否用助战」。查客户端 `CrisisV1/V2BattleStartRequest` 继承 `CrisisStartBattleBaseRequest`（含 `squad` / `assistFriend`），但契约只声明 `stageId`/`rune`（V2 为 `mapId`/`runeSlots`）——于是按 V2 battleFinish 的 raw body 先例，从原始 JSON 里只读该继承字段，不动契约。
  - 实现：`crates/dtnext-net/src/server.rs` 新增 `battle_assist_used`（`assistFriend` 非 null / 非空串）并在两条 crisis battleStart 传参；`crisis.rs` 把它写进 v1Pending/v2Pending（WAL start payload 同步带 `usedAssist`，重放可复现）；V1 finish 只要有 pending 就计数（V1 无战报可判通关，与参考实现一致），V2 只在 `completeState>=3` 通关时计数；`medal_progress.rs` 新增 `record_crisis_assist`（`dnExt.medal.counters`，键 `模板|赛季`）与两个 evaluate 分支（目标取 `param[1]`），沿用「基线 + 计数器、只增不减、fts>0 冻结」。
  - 验证：`tmp/s137/probe.mjs` **171 断言全绿**——真实官服档 17 枚 `{val,fts,rts}` 逐枚零差异（4 枚不存在保持 null）；构造种子当前赛季 4 次不亮 / 5 次点亮 `[[5,5]]` fts=frozen / 6 次冻结；未用助战不亮；V2 失败战不计数；kill -9 重启不翻倍；两次 sync 稳定；stderr 空。PERF syncData avg 16.9ms。
  - 取舍：V1「带助战但失败」也 +1（官方条件含通关，但 V1 无战报，属已知偏差）；V2 `completeState=2` 不计（严格按 3 星）。
- 第一百三十八切片：活动勋章 `ActVecBreakV2PassStageWithBuff`（`act3break_055`，1 枚）+ 开战战备快照。
  - 语义：12 个核心突破关（`act3break_01..12`）全部首通、且**首通那一场**携带的战备补给都在允许的 8 个 rune（`act3break_rune01..08`）内。客户端 `activatedBuff` 元素是 `activity_table.TypeActVecBreakV2Data[赛季].BattleBuffDict` 的 rune id，且只保留最新一份；battleStart/finish 请求都不带 buff 列表 ⇒ 只能在开战时快照。
  - 实现：`vec_break.rs` 在 `offense_start` 把 `activatedBuff ∩ BattleBuffDict` 写进 dnExt marker（过滤 `defend_finish` 注入的 stageId 脏元素），首通（首次 3 星）时落逐关快照 `dnExt.vecBreak.medalClear.<stageId>`（永不下发）；`medal_progress.rs` 新增分支按参数 `[门槛, 12 关清单, 目标数, 允许 rune 清单]` 逐关判定 subset；`shard/lib.rs` 的 start/finish WAL payload 带 `buffSnapshot`/`firstClear`/`medal_clear_snapshot`，重放走同一逻辑（旧 WAL 无快照则跳过不回填）。
  - 验证：`tmp/s138/probe.mjs` **54 断言全绿**——真实档首同步目标章不存在且 storyreview 逐字节不变、二次同步稳定、dnExt 不泄漏；12 关全首通 `val=[[12,12]]`、重复通关不重复计数；第 12 关带 `act3break_rune09` 不点亮且重打不可补救；仅 5 关不建半程条目；坏/缺快照不 panic；kill -9 后 WAL 重放补回首通记录且不翻倍；存档 `activatedBuff` 脏元素保留（证明过滤在快照侧）。PERF 12 关首通 57ms。
  - 取舍：只信开战快照（战报内 buff 口径未证实）；「完成」按首次 3 星；旧档/活动前首通不回算；模板不校验活动窗口（内容包参数无活动 id）。
- 第一百三十九切片：`/gacha/buyRecruitSlot` 按内容包解锁文案补招募位条件（0-2 通关 + 办公室 2/3 级，上限 4）。
  - 动机：economy 审计 D6 记「招募位不受办公室等级约束、可无限扩建」。查内容包找到硬证据：`gamedata_const.normalRecruitLockedString` 恰好 4 条——`["通关0-2后解锁","通关0-2后解锁","人力办公室2级后解锁","人力办公室3级后解锁"]`，与 4 个招募位一一对应，说明上限 4、前两槽靠通关 0-2、后两槽靠办公室等级；同时也说明**扩展招募位不收费**（原判「不扣费」不是缺陷）。
  - 实现：`crates/dtnext-rules/src/recruit.rs` 新增 `MAX_RECRUIT_SLOTS=4` / `RECRUIT_UNLOCK_STAGE="main_00-02"` / `RECRUIT_SLOT_HIRE_LEVEL=[2,3]` 与 `hire_room_level`（取 `building.roomSlots[*].roomId=="HIRE"` 的最高 `level`）；`buy_recruit_slot` 在 live 路径校验越界、关卡 `state>=2`、办公室等级，原有「槽位必须连续」校验保留，WAL 重放（`tags` 有记录值）跳过新校验避免重放受后续建筑变化影响。
  - 验证：`tmp/s139/probe.mjs` **78 断言全绿**——真实档 4 槽全可买；0-2 未通关拒前两槽且不建槽；无办公室拒后两槽、办公室 2 级放开第 3 槽、3 级放开第 4 槽；乱序买槽 2 与越界槽 4 拒；缺 `slotId`/负数 400；kill -9 WAL 重放与 200ms 快照模式均保持；stderr 空。PERF buyRecruitSlot p50 0.72 / p95 4.07ms。
  - 取舍：改编号卡同级「顺序」语义——官服客户端只会按顺序点亮，服务端保留 `slotId<=existing` 的连续性校验，不做跳号。
- 第一百四十切片：抽卡井参数复核改判（D4）+ 联动 120 井账本（D5）。
  - 动机：economy 审计 D4 记「`getFreeChar` 井参数写死」、D5 记「联动池 120 井未实现」。复查发现 D4 早在 42802c2 就由内容包 `LimitParam` 数据化（11 个 LIMITED 池 `hasFreeChar=true`/`freeCount=300`；老池 `hasFreeChar=false` 但 `limitedCharId` 非空 ⇒ 必须同判两字段），审计结论陈旧；D5 才是真实缺口。
  - 数据：9 个 LINKAGE 池——老式 6（`guaranteeTarget6Count=120`、`guaranteeTarget6Char` 空时目标取详情 UP 六星、命中即收尾）、新式 3（`LINKAGE_LOOP6_NEW5`、`loopTarget6Count=120`、命中后 `count` 重置重记）、ATTAIN 族 8 池 `attainRare6Num=1`。官服档铁证：`gacha.linkage[pool][rule].must6Count = 120 - gacha.normal[pool].cnt`（48_0_3 cnt=10/count=110、54_0_1 cnt=61/count=59）。
  - 实现：仅 `crates/dtnext-rules/src/gacha.rs`——新增 `LinkageWell` 与 `linkage_well`/`linkage_read`/`linkage_force_target`/`finish_linkage`/`advance_attain_count`；`pull_one` 先算 `ordinal=pity.cnt+1`，到 120 时先强制目标 6★（老式收尾 `must6=false`、新式重置 `count`），抽后推进账本；recorded 回放走同一账本函数确定性复算；`pool_detail` 透传井参数。shard/net/契约零改动。
  - 验证：`tmp/s140/probe.mjs` **116 断言全绿**——真实档 gacha 全量零差异；119 抽不强制 / 120 抽强制 `char_456_ash` 且 `must6=false`/`count=0`；循环井强制后 `count` 重置 120 且 `must6` 保持 true；ATTAIN 到上限不再增；`getFreeChar` 299 拒 / 300 发 / 重复拒 / `hasFreeChar=false` 拒；kill -9 不翻倍。PERF getPoolDetail p50 0.52ms / p95 0.60ms、advancedGacha p50 0.56ms / p95 0.71ms。
  - 取舍/未验证：ATTAIN 只推进计数、不强制定名单干员（客户端自展示名单）；新式循环池无官服存档样本；老式池缺账本时 `count` 初始化为 `threshold` 而非 `threshold-cnt`（展示可能差一抽，强制点仍按 ordinal 正确）。
- 第一百四十一切片：商店过期窗口由「整体顺移」改为按商品窗口过滤（economy D3）。
  - 动机：第六十九切片为让夹具商品在冻结时刻可见，把 High/Classic/Extra 的 `goodStartTime`/`goodEndTime` 整体顺移（now-60 ~ now+90 天），相当于伪造有效期：过期商品仍可买、真实上架窗口被抹平。
  - 实现：`shop.rs` 新增 `good_window_open`（`-1`/`0`/缺失 = 无期限，`now==end` 仍开放）与 `retain_open_goods`，列表改为按窗口过滤；`shop_buy.rs` 两条直购路径用同一判定（过期 `result=1` + 空 `items`）；删除 `shift_expired_windows` 与 `extra_good_window_open`。
  - 验证：`tmp/s142/probe.mjs` **66 断言全绿**（Lead 独立 fresh 复跑一致）——过期商品不下发、窗口内与静态表逐项一致、同天两次逐字节一致、过期直购拒绝、合法购买扣费发货、`now==end` 边界、kill -9 持久、stderr 空。PERF high p50 0.67-0.76ms / p95 0.90-0.95ms、extra p50 0.41-0.47ms / p95 0.56-0.62ms。
  - 取舍/未验证：内容包 63 张表没有 `shop_table`，High/Classic/Extra 没有官方商品清单与周期（`shop_client_table` 只有展示/解锁/礼包/GP/LMTGS 档期，`item_table.ShopRelateInfoList` 只有 StartTs）⇒ 只能按 `data/shop/*.json` 夹具的窗口字段 fail-closed：冻结时刻高级区与资质凭证区变空（真实档 high 19→0、classic 3→0、extra 17→16、low 28→28）。夹具数值本身仍不可信，待补官方清单。
- 第一百四十二切片：家具分解副产物（`ProcessedByProductPercentage/Group`）与加速单位复核。
  - 动机：building DEV-6 记「分解只发主产物」、DEV-4 记「加速单位硬编码 180」。复核发现 DEV-4 早在第八十九切片就改成读内容包（`manufacture.rs:33-39` `ManufactReduceTimeUnit`、`trading.rs:94` `TradingReduceTimeUnit`，活路径与 WAL 重放同源），属陈旧判定；DEV-6 确实没实现。
  - 数据：内容包 2.7.71 的 `building_data.CustomData.Furnitures` 2918 条里 `ProcessedByProductPercentage` 全为 0（histogram `{0:2918}`）、`ProcessedByProductGroup` 全为空 ⇒ 现网没有副产物语义；换包后才可能生效。
  - 实现：`crates/dtnext-rules/src/furniture.rs`——`FurnitureInfo` 增 `byproduct_percentage`（clamp 0..=100）与 `byproduct_group`（`ItemId` 必需、`ItemCount`/`Weight` 缺省 1 且 `max(1)`）；`decompose_furniture` 成功后逐件掷 `pct/100`，命中按 Weight 加权只出组内一件并入包（同 id 合并）。随机源 = `dnExt.building.decomposeSeq` 计数器 + FNV-1a(counter, furniId, times) 播种 `SeededRng`，活路径与 WAL 重放同一前置状态 ⇒ 同序同结果，shard 零改动；只有真正掷过随机才推进计数器，官方数据下 dnExt 保持缺席。
  - 验证：`tmp/s143/probe.mjs` **193 断言全绿**（A 真实档首同步 building/inventory 零差异 + 无 dnExt + 二次同步稳定；B 制造加速数值/满仓/未开工/无人机不足边界；C 制造与贸易隔离；D 真实包分解 + SIGKILL WAL 重放一致；合成索引 12 轮互斥、3:1 加权 155:45、50% 命中 100/200、`ItemCount`/`times` 形状、确定性）。PERF syncData p50 23-40ms / p95 39-50ms、accelerateSolution p50 1ms / p95 1-2ms。
  - 取舍/未验证：真实包无非零副产物样本（解析路径只在全 0/空 + 合成索引两端验证）；百分比按整数 0..100 假设；「逐件掷、每命中一件」为推断口径（参考实现未实现、客户端 IL 方法体损坏）；换包启用副产物后旧 WAL 重放会重掷，上线需版本门控或清 WAL。
- 第一百四十三切片：成长静态族勋章 3 模板 15 枚（`CharSkillCount` 7 + `CharEvolvePhase` 2 + `GainSixStarGroupPoint` 6）。
  - 动机：勋章盘点（`docs/research/medal-batch3-feasibility.md`）里 A 档最便宜的一批——只读存档即可回算，零事件、零新增落盘。
  - 数据：`medal_growth_skill_01..07` 参数 `[目标人数, 7]`（目标 1/25/60/75/100/200/300）；`medal_rogue_5_12`（`char_4195_radian`）、`medal_rogue_6_12`（`char_4230_mcnist`）参数 `[charId, "2"]`；`medal_stage_sixstarpoint_01/015/02/025/03/035` 参数 `[main_15/16/17, 7 或 15]`。官服档 `troop.chars` 317 人、`mainSkillLvl>=7` 恰 134，与 `medal_growth_skill_06` 的 `val=[[134,200]]` 精确吻合。
  - 实现：`crates/dtnext-rules/src/medal_progress.rs::evaluate_progress` 三个分支——`CharSkillCount` 数 `mainSkillLvl>=need` 的干员数；`CharEvolvePhase` 按 `charId`（不是 `instId`）找任一 `evolvePhase>=need`，进度 1/1；`GainSixStarGroupPoint` 读 `dungeon.sixStar.groups.<group>.point`（分别缺失不建条目）。复用「半程不建条目 / 不夹目标 / `fts>0` 冻结」框架；无事件、无 WAL、无契约改动。
  - 验证：`tmp/s144/probe.mjs` **54 断言全绿**——真实档 1190 枚零差异、已达成 5 枚逐字节不变、未达成 `skill_06` 保持 `[[134,200]]`；删条目重建 5 枚点亮 `val=[[134,1..100]]`（进度不夹目标）、134<200/300 不建；全员 7 级 317 人点亮 06/07 且 kill -9 重启不变；进化 E1 不亮、E2 点亮 `[[1,1]]`；`sixStar` point=7/15 分别点亮对应两枚；无奖励组不推 `medalFinish`。PERF syncData p50 22ms / p95 36ms。
  - 取舍/未验证：`GainSixStarGroupPoint` 只读 `point`，不校验 `rewards`/`state`（官方是否要求领奖未证实）；官方 `val` 是事件时点冻结值，回算会写当前总数（达成状态一致，数值可能超过目标）。
- 第一百四十四切片：集成战略静态族勋章 5 模板 28 枚（`Rlv2PassNode` 4 + `Rlv2EndingCollect` 6 + `Rlv2CollectRelic` 6 + `Rlv2GetTeamReward` 6 + `Rlv2BpLevel` 6）。
  - 动机：勋章盘点（`docs/research/medal-batch3-feasibility.md`）A 档 TOP5 第 2 项。这 5 个模板只读 `rlv2.outer` 现存分区即可回算，零事件、零新增落盘；本仓尚未实现 rlv2 玩法端点，但引擎侧先落地后，导入官服档与将来端点写入的分区都会自动生效。
  - 数据：28 枚参数均为 `[主题, 目标]`（主题 rogue_1..rogue_6，目标 200/2/100/3/65）。BP 等级需内容表换算：`roguelike_topic_table.Details.<theme>.Milestones[].{Level,TokenNum}`，取 tokenNum ≤ `bp.point` 的最高 Level。硬 oracle：rogue_1..4 的 `bp.reward` 键数恰为 155/170/155/140，与按 `bp.point`(55000/61000/55000/49000) 换算出的等级逐一相等。
  - 实现：`medal_progress.rs` 新增 `Rlv2Theme` 快照 + `load_rlv2`（`stageCnt` 合计 / `endingCnt` 的 NORMAL+MONTH_TEAM 去重并集 / `collect.relic` 里 state==2 件数 / `monthTeam.reward` 键数 / `bp.point`）+ `rlv2_bp_level` 阈值换算，`evaluate_progress` 五个分支；复用「半程不建条目 / 进度只增不减 / fts>0 冻结」框架；无事件、无 WAL、无契约改动。
  - 验证：`tmp/s144/probe.mjs` **99 断言全绿**——真实档勋章分区逐字节不变（仅 `JoinGameDays` 随冻结时钟推进，单列断言）、20 枚已达成冻结、rogue_5/6 8 枚不建条目、二次同步稳定；零进度整分区不变；199→200 节点 / 2→3 结局 / 99→100 收藏品 / 2→3 委托 / 64→65 级的逐项分界；既有条目半程只改 val 不点亮、到目标点亮；kill -9 重启保持；无奖励组不推 `medalFinish`。PERF syncData p50 18-21ms / p95 21-26ms（三次 fresh 复跑）。
  - 取舍/未验证：`Rlv2PassNode` 按 `stageCnt` 合计（重复通关也计），与官服「通过 200 个节点」的累计口径一致（达成时 val 211/226/201/215 是冻结值，当前合计只会更大）；`Rlv2EndingCollect` 只并 NORMAL+MONTH_TEAM（官服 GetMethod「常规行动或实践者/月度小队下」，EASY/CHALLENGE/HARD 不计）；BP 等级不校验 `MaxBpLevel` 上限；本仓尚不写 rlv2 分区，纯导入档/将来端点回算。

- 第一百四十五切片：生息演算 Sbv2 静态勋章 9 模板 10 枚（`Sbv2UpgradeBase` / `Sbv2FinishQuest` / `Sbv2UnlockCook` / `Sbv2PlaceBuilding` / `Sbv2PassRiftLevel` / `Sbv2CatchAnimal` / `Sbv2UnlockTech` / `Sbv2SurviveDays` / `Sbv2KillBoss`）。
  - 动机：`docs/research/medal-batch3-feasibility.md` B 档沙盒族里「只读导入档分区即可回算」的部分。真实档 `sandboxPerm.template.SANDBOX_V2` 为空（Sbv2 12 枚里有 9 枚是已达成冻结值），但参考存档 `D:/develop/ref/LocalArknights/user.json` 带完整 `sandboxPerm.template.SANDBOX_V2.sandbox_1`（127 个节点、baseLv=8、bossKill 17 项、cook.book 53 键、tech.unlock 54 项、quest.complete 含 `mainline3c`、build.animal 满仓、riftInfo.difficultyLvMax 为 `{"hunt_dungeon_1":7,"random_dungeon_1":7}`），正好补上字段级 oracle。
  - 语义：`Sbv2UpgradeBase` 读 `base.baseLv`；`Sbv2FinishQuest` 判 `quest.complete` 精确含参数（实证元素就是 `mainline3c`）；`Sbv2UnlockCook` 数 `cook.book` 键；`Sbv2PlaceBuilding` 扫 `main.stage.node[*].building[].key`；`Sbv2PassRiftLevel` 把 `difficultyLvMax` 的值（最高通关难度等级）与参数 `difficulty_3` 解析出的 3 比较；`Sbv2CatchAnimal` 加总 `build.animal[参数里的动物 id]`；`Sbv2UnlockTech` 数 `tech.unlock` 数组长度；`Sbv2SurviveDays` 取 `main.game.day`（`challenge` 模式只算 `status.isChallenge` 的局）；`Sbv2KillBoss` 数 `base.bossKill` 数组长度。
  - 实现：`crates/dtnext-rules/src/medal_progress.rs::evaluate_progress` 九个分支 + `sandbox_v2_topic` / `sandbox_v2_topics` 读取器；复用「半程不建条目 / 进度只增不减 / `fts>0` 冻结」框架；无事件、无 WAL、无契约改动。沙盒分区本仓不写，属纯导入档与将来 sbv 端点回算。
  - 验证：`crates/dtnext-rules/examples/tmp_s145_probe.rs`（临时 Rust example 探针）**61 断言全绿**——A 真实档 26 枚沙盒章逐条零差异、勋章总数 1190、全场变更 id 仅 `medal_player_joingame_06`（时间驱动）；B 逐模板正反例（baseLv 1/2、quest 精确匹配、cook 19/20、建筑命中/未命中、rift 难度 2/3 与 hunt 7、`build.animal` 清单命中/未命中/不夹目标且节点 `enemy_*` 不计、tech 53/54、challenge 6 天、boss 3/6 与 125、无分区不 panic、二次同步稳定、半程条目只改 val）；syncData release first 28.9ms / steady 14.1ms（debug 构建 284/183ms）。
  - 取舍/未验证：`Sbv2BattleFinishWithChar`（携带红隼战斗 10 次）与 `Sbv2PassRiftCount`（完成 3 次陌域探索）跳过——前者存档无按干员战斗计数，后者 `riftInfo` 只有 `teamLv`/`fixFinish`/`reserveTimes`/`difficultyLvMax`、没有探索次数字段（参考实现把 `difficultyLvMax` 值求和会误点亮，该字段只有 hunt/random 两张图、键数也到不了 3）；`Sbv2CatchAnimal` 与参考实现口径不同（参数 id 是 `sandbox_1_animal_*`，节点上待捕的是 `enemy_*`，故取已捕获库存）；`Sbv2SurviveDays` 是否应取 `summary.<topic>.day`/`inChallenge` 待调研确认。
- 第一百四十六切片：危机合约 V1 兑奖 / V1·V2 商店取证（维持 MISSING，无权威数据源）。
  - 结论：V1 三个兑奖端点只写时间戳、`items` 恒空；V1/V2 `getGoodList` 恒空、`buy` 只记购买——两处都是**数据源缺失**而非实现偷懒。63 张表无危机商品表、整包 323 个文件扫 `good_rs_`/`good_cs_` 零命中、`data/crisis*` 无 `price`/`availCount`；唯一目录来自无授权抓包，按取证口径不采用。
  - 基线：`tmp/s146/probe.mjs` **119 断言全绿**（内容包取证 25 / 真实档首同步零差异 20 / V1 兑奖与商店 40 / V2 `confirmMissions` 34，含 kill -9 重放不双记）；syncData p50 24.4ms / p95 28.4ms。
  - 附带发现 BUG-1（已由第一百四十九切片修复）：V2 `confirmMissions` 的币 bundle 重复入 `grant` 管线，响应 600 而实到 300、inventory 多 300 假币。`crisis.rs` 本轮零改动。
- 第一百四十七切片：生息演算 Sbv3 静态勋章 6 模板 6 枚（`Sbv3BaseUpgrade` / `Sbv3QuestFinish` / `Sbv3GainCookbook` / `Sbv3ClearDebris` / `Sbv3PassDungeon` / `Sbv3TechUnlock`）。
  - 动机：接第一百四十五切片，沙盒族 B 档的 Sbv3 半区。真实档 `sandboxPerm.template.SANDBOX_V3` 为空；字段 oracle 取自参考存档 `D:/develop/ref/LocalArknights/user.json` 的 `SANDBOX_V3.sandbox_2`——`base.level=12`、`base.debris` 43 条、`inventory.cookbook` 21、`tech.unlock` 57、`dungeon.difficulty_0..5` 全 `state=2`、`quest.complete` 是 questLine id（`mainline1..4`）。
  - 语义：`Sbv3BaseUpgrade` 读 `base.level`（缺失回退 `summary.SANDBOX_V3.<主题>.baseLv`）；`Sbv3GainCookbook` 数 `inventory.cookbook`；`Sbv3ClearDebris` 数 `base.debris`；`Sbv3PassDungeon` 数 `dungeon.difficulty.difficulty_<n>` 中 `state>=2` 且 `n>=param[2]` 的个数；`Sbv3TechUnlock` 数 `tech.unlock`；`Sbv3QuestFinish` 按 questLine 语义判定（修正见第一百四十八切片）。
  - 实现：`crates/dtnext-rules/src/medal_progress.rs` 新增 `sandbox_v3_topic` 读取器 + `evaluate_progress` 六分支；复用「半程不建条目 / 进度只增不减 / `fts>0` 冻结」；无事件、无 WAL、无契约改动。沙盒分区本仓不写，属纯导入档与将来 sbv 端点回算。
  - 验证：临时 Rust example 探针（`crates/dtnext-rules/examples/tmp_s147_probe.rs`，跑完已删）覆盖 Sbv3 六模板正反例；与第一百四十八切片合并后共 **54 断言全绿**，release syncData first 35.9ms / steady 15.9ms。
  - 取舍：`Sbv3BattleTaskCount` / `Sbv3ElectricScore` / `Sbv3DungeonKillEnemyType`（2 枚）没有终身静态字段（`current.save` 只覆盖当前局，见 `docs/research/sandbox-v2v3-medal-semantics.md`），只能事件计数，暂不做。

- 第一百四十八切片：沙盒勋章语义按官方存档修正（Sbv2 四处 + Sbv3 两处，并补 `Sbv3DeployBuilding`）。
  - 动机：QA9（`tmp/qa9/REPORT.md`）与 `docs/research/sandbox-v2v3-medal-semantics.md` 用官方客户端类、官方真实抓包 `1002.json`、内容表三方独立对拍，指出第一百四十五切片的 4 处口径错误与 Sbv3 主线判定错误。
  - 修正：① `Sbv2SurviveDays` 改读 `challenge.best.day`（历史最佳险途天数）与「当前险途局 `main.game.day`」的较大值，不再跨主题扫 `main.game.day`；② `Sbv2PassRiftLevel` 只认 `random_dungeon_*` 陌域的最高难度（`hunt_dungeon_*` 是狩猎陌域，与百变陌域不是同一体系），修掉「任一键 >= 等级」的误点亮；③ `Sbv2CatchAnimal` 并入 `main.stage.node[*].animal[].enemy[]`（兽栏已放入的猎获动物）与 `build.animal`（道具库存）两边计数，修掉只读库存的漏计（官方真实档 `build.animal` 全 0、`node.animal` 有 `animal_7` count=1）；④ `Sbv2FinishQuest` 收紧为精确匹配（不再吃 `mainline3c_*` 前缀）；⑤ `Sbv3QuestFinish` 改为 questLine 语义（`quest.complete` 存 line id，任务 id 去掉末段数字即 line，同时兼容 `pending` 完成态）；⑥ 新增 `Sbv3DeployBuilding`（数 `base.building` 里的装饰建筑；内容表 `baseTrapData[].trapType==DECORATION` 的 itemId 在现内容包均以 `<主题>_building_base_decoration` 开头）。
  - 验证：探针 **54 断言全绿**——真实档 1190 枚零差异（唯一变更 `medal_player_joingame_06` 时间驱动）；官方真实抓包 `D:/develop/DoctorateTs/reference/tmp/account/syncData/1002.json`（含 Sbv2 真实进度）勋章分区逐字节不变、`medal_sandbox_1_09` 保持已达成；险途 99999/当前局 6 天分界、`hunt_dungeon_1=7` 不点亮而 `random_dungeon_1=3` 点亮、兽栏 `animal_7` 点亮而清单外 `animal_99` 不计、任务前缀不点亮而精确 id 点亮、Sbv3 line id 与 pending 完成态均点亮、2/3 个装饰建筑分界。
  - 说明：`Sbv3DeployBuilding` 的类型映射依赖内容表嵌套字典（`baseTrapData`），本仓数据层暂无该读取器，故按现有 itemId 命名约定判定并在代码注释标注；其余模板均为只读导入档回算，无事件、无 WAL、无契约改动。

- 第一百四十九切片：危机合约 V2 `/crisisV2/confirmMissions` 重复发币修复（BUG-1，第一百四十六切片取证发现）。
  - 问题：`bundles` 里的商店币 bundle 既累加到 `crisisV2.shop.coin`，又被 push 进 `others` 交给 `grant_rewards` ⇒ 同一份币发两次：`shop.coin` +300（正确）、`inventory` 多出 300 个 `CRISIS_SHOP_COIN_V2` 假物品、响应 `items` 合并后 600（客户端展示与实际存档不一致）。
  - 修法：`crates/dtnext-rules/src/crisis.rs::v2_confirm_missions` 分流时把 `CRISIS_V2_COIN_TYPE` bundle 只累加到 `coin`、不再进 `others`（响应仍合成单条 `CRISIS_SHOP_COIN_V2`，数值 == `shop.coin` 增量；多笔币聚合为一条）；同时 `store_crisis_v2` 改为 `claimed` 门控，消除真实档空调用因 `ensure_crisis_v2_root` 补缺省键产生的 delta。`shard` 与 WAL 格式不变（重放复用同一函数）。
  - 验证：`tmp/s149/probe.mjs` **106 断言全绿**（单币响应 300 + `shop.coin` +300 + `inventory` 无假币 + 响应==状态增量 + 状态差异恰 5 路径 + 二次幂等；多任务两笔 300 聚合单条 600；真实档空调用 `rewards=[]`/delta 空/逐字节零差异；`getInfo`/`getSnapshot`/`getGoodList`/`buyGood` 回归；kill -9 WAL 重放不双发）；PERF syncData p50 31.8ms / p95 33.2ms。
  - 未验证：官方响应里商店币是否应作为 `items` 条目下发（无 live 抓包）；历史存档里已写入的假币不自动清理；`getInfo` 仍会补 `currentSeason`。

- 第一百五十切片：商店凭证区月度轮转（B1 部分闭环：LS/HS/CLASSIC/ES 月度重置、真实档首同步不再误清购买历史）。
  - 动机：economy 审计 B1「购买记录/限购永不重置」——资质凭证区官方「每月 1 日 4:00 清空购买记录并重置所有物品库存」，我们此前全仓无轮转，玩家首月买满后永久不可再买；同时发现旧 `refresh_monthly_shop` 在存档没有月键时会无条件清 `shop.LS.info`，导入真实档首同步即丢 14 条购买历史。
  - 证据分级：A 级 PRTS 采购中心/凭证交易所原文（资质凭证区每月 1 日 4:00；高级凭证区寻访/中坚凭证、加急许可、模组数据块每月 1 日 4:00；通用凭证区中坚凭证每月 1 日 4:00；采购凭证区（ES）模组数据块「每月月初刷新重置兑换次数为 4 次」；EPGS 无限库存）；B 级参考实现（LS/HS 月度动作、`lggShdShopnumber<N>` 月份反推）；C 级实测（内容包 63 张表无 `shop_table`，`shop_client_table` 14 容器与 `item_table.ShopRelateInfoList` 都只有开售排期，无「限购周期/重置时刻」字段 ⇒ 周期只能按全局规则 + goodId 前缀族实现）；D 级无证据跳过（ES 信物批次、REP 批次）。
  - 实现（只改 `crates/dtnext-rules/src/shop_buy.rs`）：`ls_shop_month` 从 `shop.LS.curShopId` 反推存档月份（`N=(year-2019)*12+month-4`）；`reset_es_month_purchases` 只删 `ES_xShdShopMonth*` 前缀的月度兑换记录（数据驱动、不硬编码 item id）；`refresh_monthly_shop` 以 `dnExt.shop.lsResetMonth` 为基线——同月/时钟回拨 no-op，基线缺失时同月只记基线、落后才清、无法反推保守不清，跨月清 `shop.LS.info`、`shop.HS.info`+`progressInfo`、`shop.CLASSIC.progressInfo` 与 ES 月度条目；`buy_store_good` 的月度检查从 Low|High|Classic 扩到 Extra（无 sync 直接购买也能轮转）。shard/WAL/契约/内容包零改动（WAL 重放按记录时间戳重算同一函数）。
  - 验证：`tmp/s150/probe.mjs` **241 断言全绿**——真实档同月首同步 LS.info 14 / HS 34 / ES 22 / CLASSIC 8 逐字节不变（只 SOCIAL 日刷，HEAD 既有行为）、带基线时 shop 与种子逐字节一致；真实档跨月首同步 LS/HS/progressInfo 清空、CLASSIC.info 保留、ES 22→11（11 条 Monthly 删除、11 条 number/Perm/Temp 保留）；同周期限购不重置、跨月 sync 或直接 buy 都恢复可买、04:00 前后 1 秒边界、回拨 no-op、kill -9 WAL 不翻倍且旧 WAL 跨月先重放再重置；PERF buyGood p50 1.4-2.8ms / p95 2.5-4.7ms。
  - 未验证/取舍：首次见存档的「反推月份」是启发式（`curShopId` 长期不活跃的导入档可能落后于真实购买月，可能误清 ES 当月记录，NOTES R1/R8）；HS 合同/信物/T4 官方随常驻池轮换、本轮按月度近似（R2）；ES 信物与 REP 批次无数据源不做（R3）；`getGoodPurchaseState` 不触发轮转（该端点无 now，不在本切片写作用域，正常客户端先 syncData）。
- 性能优化轮（`/building/sync` 结算与编码快路径；不上新端点、不改契约、响应逐字节等价）。
  - 动机：`/building/sync` 每玩家每秒下发完整 building 分区（identity 192KB → gzip 29.5KB），整轮服务端成本约 956µs/请求（tick 310 + encode 357 + gzip 289，含临时 PROF 打点），gzip 已是 flate2+zlib-rs 的 `Compression::fast()`，继续压只能从「每秒都跑的结算与编码」里省。
  - 剖面（`DTNEXT_PROF` 门控的临时打点 + 自写探针 `tmp/perf-prof/probe.mjs`）：再拆下去，tick 里 `accrue_trading` 131µs（每间贸易站整对象克隆/重建，实测 3 间 ×15-25µs）、`accrue_passive` 148µs（labor/chap/favor）、encode 357µs、gzip 289µs；shard 线程内耗时 1021µs，HTTP 框架层只有 ~7µs（其余是客户端/loopback）。
  - 改动（4 个文件，全部输出等价）：① `crates/dtnext-rules/src/trading.rs::accrue_trading` 改「只读写标量叶子」快路径（只有真要生成新订单才回落整对象慢路径，`out` 计数与最终状态一致），配合 `crates/dtnext-state/src/lib.rs` 新增 `array_len`（扫原始字节数数组长度）；② `slots.rs::write_i64` 改两位一组 LUT（同一文本、少一半除法）；③ `slots.rs` 对象编码缓存 `,"key":` 前缀（同一字节流、少一次 extend）；④ `slots.rs::encoded_eq` 补 `Int`/`Float` 等价判定快路径（避免整值浮点与整数相遇时走两次编码）。
  - 主动撤掉的两项（关键取舍）：把整值浮点归一成 `Val::Int`（会让所有 `get_i64` 从 `None` 变 `Some`，等于改业务语义——QA10 抓到会客室 `MEETING.slot_36.speed` 220→160）；把整值浮点编码成整数文本（真实档一轮 1344 处字面量漂移，虽 JSON 语义相等，但「响应逐字节等价」这条最硬的回归门随之失效，只省约 10% 编码时间，不划算）。
  - 验证：干净 HEAD（ADDE475F）vs 定稿（3F451F35）**frozen 响应逐字节等价 4/4 PASS**（buildingSync 192,103B / gzip 29,502B、syncData 1,318,456B / gzip 231,084B 完全一致）；realtime `-Rate 1000` 交错 B/A/A/B（10s 预热 +30s 测量，分母=完成请求）**服务端 CPU/请求 723.6µs → 604.2µs（−16.5%，两对方向一致 −6.6%/−25.5%）**，同轮 syncData p99 21.9ms → 17.3ms（−21%）；真实时钟 probe-single p50：buildingSync gzip 13.44→11.87ms（−11.7%）、identity 7.10→5.86ms（−17.5%）、syncData gzip 47.86→39.35ms（−17.8%）。failed 全 0，无残留进程。
  - 结论/教训：frozen 口径下 `BodyCache` 命中会直接返回缓存字节，本轮 tick/编码优化不在关键路径（表观 ±8% 是噪声），**realtime 才反映收益**；性能优化要先建立「逐字节等价」门再谈快慢，凡是会改 wire 字节或状态值类型的「优化」都要单独裁决；剖析打点必须环境变量门控并最终剥除。

- 第一百五十一切片：用官服真实存档对拍修正勋章回算三处口径（家具「集齐主题数」、标志物/自走车装备退出回算、Sbv3 base 不再回退 summary）。
  - 动机：前几轮「真实档零差异」有两个盲区——真实档相关勋章 `fts>0` 会直接跳过回算（错误口径不暴露）、参考存档数值不可当 oracle。用户授权的 checkin 云端账号（zhu1w6qn / uid 230847132）抓到官服真实存档（971,634B、medal 1204 枚 / 48 枚已达成），用「seed 导入 → 删掉 medal 分区 → 重算 → 逐枚对拍」暴露 5 枚确定性误达成。
  - 修正 ① 家具勋章 `BuildingGotFurnitureThemeCount`：官服口径是「集齐的主题数」。官服档拥有 142 件家具、覆盖 13 个主题，但集齐的只有 4 个（15/15、19/19、18/18、12/12），官服 val 恰为 `[[4,5]]`/`[[4,10]]`；旧实现数去重主题数（13）⇒ 误点亮。`FurnitureIndex` 增 `theme_totals` 与 `complete_theme_count()`，按「拥有件数 ≥ 内容包该主题件数」计数。
  - 修正 ② `CharmUnlock` / `GainCarAccessories` 退出回算：官服档 `charm.charms` 恰好 48 键 = 参数清单、值全 1，官服 val 却是 `[[1,48]]` fts=-1；`car.accessories` 已有清单全部 34 件，官服 val `[[0,20]]`/`[[0,30]]` ⇒ 官方口径是「活动期内新获取事件计数」，不是拥有量；本仓没有获得时间/事件源，回算只能造出误达成。两条活动（act12side 2021-08、act20side 2022-08）窗口均已关闭。
  - 修正 ③ `Sbv3BaseUpgrade` 去掉 `summary.SANDBOX_V3.<主题>.baseLv` 回退：官服档 `SANDBOX_V3.sandbox_2=null`、`summary.baseLv=1`，官服 val 却是 `[[0,5]]` ⇒ 只认主题档 `base.level`（无档 = 0）。
  - 验证：`tmp/s151/probe.mjs` **28 断言全绿**（A 原样导入 1204 枚零差异，唯一差异 `joingame_08` 是官服 19 天前最后一次同步的进度停滞；B 删分区重算相对旧输出恰少 5 枚误达成、无新增漏达成/val 回退；C 5 条半程条目逐字节保留；D 集齐主题数 = 4）；`tmp/s151/probe-real.mjs` **5 断言全绿**（真实档 `1.json` 1190 枚只剩 JoinGameDays 时间推进：`joingame_06` 新达成、`joingame_07` 新增），本切片不改任何已达成章。覆盖：引擎模板 101 → **99**、覆盖 1531 → **1528 枚（91.0%）**、未支持 148 → **151 枚 / 75 模板**。
  - 方法论：抓档链路（checkin 云端 `GameSession.login` + 5 个只读 CGI）、对拍脚本与三处口径的证据链见新增 [official-save-medal-recalc.md](docs/research/official-save-medal-recalc.md)；这套「官服存档 → seed 导入 → 删分区重算 → 逐条对拍」可直接复用到 mission / charBuild / 解锁链。

- 第一百五十二切片：官服存档全分区对拍（首次把「首同步响应」与官服 60 个存档分区逐键对比；商店购买记录不再被首同步洗掉、tower 奖励周期语义按官服口径）。
  - 方法：把用户授权的官服存档（`tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json`，971,594B / 60 分区，抓取 2026-11-11T17:52:58Z）作为 `seed_save`，`frozen_time` 设为抓取时刻，跑一次 `/account/syncData` 后与官服文件逐分区 deep-diff（`tmp/s152/probe.mjs`）。
  - 修复前：60 个分区里只有 5 个有差异、共 55 条路径——medal 1（JoinGameDays 时间驱动）、pushFlags 1、status 2（时间）、**shop 47**（HS.info 31 条被清空）、tower 4。mission / building / troop / inventory 等其余 55 个分区**逐字节一致**，说明这些域的既有实现在官服档上是可靠的。
  - shop 根因：`refresh_monthly_shop` 在存档没有 `dnExt` 月键时用 `shop.LS.curShopId` 反推「存档月份」（`N=(year-2019)*12+month-4`），官服档 `lggShdShopnumber90` 被算成 2026-10 ⇒ 判「跨月」并清掉 HS.info。调研（[shop-monthly-rotation-notes.md](docs/research/shop-monthly-rotation-notes.md)）证明该编号由服务端在 `/shop/getLowGoodList` 请求时按当前时间生成（2026-11 应为 91），syncData/登录不推进，存档里的 90 只是「落后一期」。修法：删除反推函数，**首见存档一律只记基线、不清档**（player-safe）；轮转从 syncData 移到商店列表端点（Low/High/Classic/Extra）与购买端点；列表端点发生轮转时补写 WAL op=212（重放按同一 `dnExt.shop.lsResetMonth` 基线与记录时戳重算，幂等），崩溃后轮转不会丢、与后续购买记录保持原顺序；首见存档只播种基线、没有改动商店数据，不写这条 WAL（避免首见列表写空轮转记录）。
  - 月度重置范围也按官方「商品粒度」修正：HS / CLASSIC **不再整块清** `info`/`progressInfo`（官服档 HS.info 31 = 30 条 `count=0` 常驻皮肤结构项 + 1 条历史购买，CLASSIC.info 30 条皮肤；官方新号模板 `defaultSyncData.json` 就带 HS/CLASSIC 各 29 条 count=0），改为只把 `progressInfo` 中「key 数字后缀 = 当月商品编号」（`12*(year-2019)-5+month`，2026-11=90，官方抓包 `HS_3091.progressGoodId=AAA90`）的条目归零，旧月 key 保留；LS 仍清 `info`，ES 仍只清 `ES_xShdShopMonth*`。
  - 信用商店：首见存档按 `shop.SOCIAL.curShopId`（`SOCIALYYYYMMDD`，可信当日锚点）判同日，不再无条件清 `SOCIAL.info`（官服档 3 条当日记录保留）。
  - tower 根因：`season.period` 三处口径——`items` 是**本周期已入库累计数**（缺键 0），旧实现当成「剩余额度」并在周期开始预置 60/24；`cur` 是 **0 基**下标且锚点是「赛季内第一个 16 日 04:00 边界」（season1/season7 是中途开赛，直接用 `StartTs` 会多 1）；无编队时官方**省略** `outer.squad` 而不是写 `[]`。实现改为 `take=min(pending, limit-used)`、`used+=take`、周期刷新 `items={}`、`cur` 锚点公式、不预建 squad（参考实现 `DoctoratePy/server/tower.py:122/507-523` + 客户端 `ZoneHomeClimbTowerToDoModel` + PRTS 保全派驻，详见 [tower-period-semantics.md](docs/research/tower-period-semantics.md)）。
  - 验证：官服档首同步 shop 分区与官服**逐字节一致**（HS.info 31 / SOCIAL.info 3 / LS.info [] / progressInfo 保留）；全分区差异 55 → **4**（仅 medal joingame、pushFlags、status×2 四条纯时间驱动），二次同步幂等；`tmp/s152/verify.mjs` **40 断言**（首同步、跨月列表端点轮转 + 首次列表响应 delta 形状、当月 key 归零/旧 key 保留、syncData 只读、真实档 1.json 保留 LS 14/HS 34/ES 22/CLASSIC 8、kill -9 重启、**列表端点轮转后 SIGKILL 由 WAL op=212 重放补回且不重复**）；`tmp/s152/verify-tower.mjs` 18 断言（period 逐字节、跨期清空、扫荡累计封顶、满额零发放、squad 不预建）。
  - 取舍/残留：HS 寻访/加急/模组数据块的 `info.count` 归零仍缺商品级数据（只按 progress key 月份后缀）；tower 旧存档若带本仓旧「剩余额度」形状的 `items`（60/24）会被读成「已入库满额」，最多等到下一个奖励周期（每月 16 日 04:00）；赛季结束后 `termTs/cur` 行为无官服样本，按当前时间计算；轮转不推进 `LS.curShopId/curGroupId`（列表体仍来自 `data/shop` 静态夹具，等当期商品数据源到位再补）。

- 第一百五十三切片：战斗掉落体系（`battleFinish` 的 `rewards`/`unusualRewards`/`additionalRewards`/`furnitureRewards` 不再是恒空数组；审计 battle DEV-2 修复，`/quest/battleFinish` WEAK→OK、`/campaignV2/battleFinish` DEV→OK）。
  - 数据实测（内容包 3658 关）：`StageDropInfo` 的 `FirstPassRewards`/`FirstCompleteRewards`/`PassRewards`/`CompleteRewards` **整包全空**（0 关非空）；只有 `DisplayDetailRewards` 有数据（3101 关 / 13098 条；DropType 分布 ONCE 257 / NORMAL 2542 / SPECIAL 399 / ADDITIONAL 5410 / COMPLETE 4485 / CONDITION 5，无 `FUNITURE_DROP` 条目）。
  - 实现：dt1/dt8 仍走首通（dt8 源石进 `status.androidDiamond`）；dt2→`rewards`、dt3→`unusualRewards`、dt4→`additionalRewards`、`Type=FURN`→`furnitureRewards`；每命中 1 件（数据无 Count 字段）。概率桶取参考实现社区口径（ALWAYS 100% / ALMOST 75% / USUAL 40% / OFTEN dt2 15%·dt4 20% / SOMETIMES dt2 3%·dt3 4%·dt4 1%，**非官服证据，标 WEAK**），随机源 = battleId+stageId+条目序号哈希（FNV-1a + splitmix64，无新依赖）。
  - WAL：campaign/quest/addon/rune/vecBreak 五个 finish payload 记「已入账」四类结果，重放按载荷发放**不重掷** ⇒ kill -9 不重复不丢失；响应端四个 `b"[]"` 换成实际数组（alert 仍空）。
  - 验证：`tmp/s153/probe.mjs` 109 断言全绿（真实档同步零掉落、main_01-07 dt2 `30012`+dt4 `2001` 必发且不跨类、main_02-07 GOLD 必发、main_04-10 12 局概率档边界、演习/失败零掉落、重复 finish `result=1`、kill -9 恰好 +1、首通 dt8 `4002` 仅一次）。
  - 残留 WEAK：掉落数量 >1、稀有度/addPercent 加成、`pro_` 50/50、全空重试；概率数值如需严格只能保留 ALWAYS（会丢概率掉落）。

- 第一百五十四切片：`/building/buildRoom` 上限与产能投影**复核为早已实现**（无代码改动）。任务来源是审计旧正文（`building.md:110-114`「未修」）与同文件上文「DEV-2 已修（第八十九切片）」重复；独立探针 `tmp/s154/probe.mjs` 60 断言全绿（CONTROL 1/1、DORMITORY 4/4、MANUFACTURE 第 5 台 capacity=24、建满 5 台后第 6 台空 delta、L2/L3 36/54、降级回 24、SIGKILL 两次重放一致），代码位置 `construction.rs:223-240/351-376/549-582`。旧正文已改为「重复条目」指针。

- 第一百五十五切片：加工站资源点生产端与 `&bd` 倍率族（审计 building DEV-5 修复，`/building/workshopSynthesis` DEV→OK）。
  - 补齐两族生产端：办公室「每个招募位（额外位 = 办公室等级）」、控制中枢「每个 `<$cc.g.sui>` 岁干员进驻在宿舍/活动室以外设施 → `bd_b1+5`，最多 5 名」；重写消费句式识别（富文本步长/纯数字/「每拥有」/关键词包裹），修掉 6 条把消费或阈值误判为产出的技能（`manu_prod_bd[000]`、`manu_prod_spd&limit&bd`、`trade_ord_spd&limit&bd`、`meet_spd_bd[001]`、`manu_prod_spd_bd[100]`、frost 阈值段），补齐 `，同时` 分句；新增通用 `resource_point_scaled_percent`。
  - `&bd` 倍率族**按数据不实现**：内容包 778 条 buff 中 19 条含 `&bd`，全部不是 WORKSHOP 配方技能（WORKSHOP 109 条内 0 实例）；加工站唯一资源点消费 frost 走通用解析，静态探针实测 1.5/1.55/1.6/1.65/1.7 五档。任务事件本就由分片层实时与 WAL 重放派发，本切片只补证据。
  - 验证：`tmp/s155/probe.mjs` 90 断言全绿（真实档首同步 building/inventory 零差异且不产生 `dnExt`、HIRE Lv3/Lv1 投影 30/10 且 unassign 归 0、`times=300` 合成 guide_31=1/sub_30=300/gold −240000/ap −108000000/副产物 47：300、kill -9 不双发）；PERF sync p50 23ms/p95 26ms、单次合成 p95 3ms。

- 第一百五十六切片：生息演算 V3 成就桥接勋章 2 模板 2 枚（`Sbv3BattleTaskCount` / `Sbv3ElectricScore`；引擎模板 99→101、覆盖 1528→1530 枚（91.1%）、未支持 149 枚/73 模板）。
  - 只读桥接 `sandboxPerm.template.SANDBOX_V3.<主题>.collect`：`complete.achievement` 含成就 → 取内容表成就阈值（`achieve_3_26`=50 个关卡内任务 / `achieve_2_3`=4000 能源产能）作下界；否则取 `pending.achievement[id][0]`；无条目或 0 进度不建档。成就阈值 50/4000 高于勋章目标 20/3000，桥接只给「已完成」下界；自建进度仍需任务领奖事件（本仓无 sbv 路由）。
  - 版本陷阱：同名成就 id 在 V2/V3 含义不同（V2 `achieve_3_26` 是「参加 7 次庆典比赛」、`achieve_2_3` 是「部署 8 个种植箱集群」），不能拿 V2 抓包当 V3 oracle。
  - 验证：`tmp/s156/probe.mjs` 21 断言全绿（真实档不新增两枚、pending 半程不点亮、超阈值点亮、complete 取 50/4000、0 进度不建档、`fts>0` 冻结、二次同步幂等、kill -9 逐字节一致）。

- 第一百五十七切片：syncData 会话语义对齐官服（用户要求「在时间尺度上观察每次同步的变化」→「对比官服」）。
  - 观察结论（本机真实档 seed、真实时钟、1 次/秒 × 8 分钟共 476 样本）：本仓每次 syncData 都把 `status.lastRefreshTs`、`status.lastOnlineTs`、`pushFlags.status` 推进到当前时刻，响应字节数恒定 1,312,399B 但内容每次变 3 个叶子（`every-sync`）。
  - 官服对照（checkin 云端 zhu1w6qn 账号、10s 间隔 × 36 次）：用户对象**完全不变**（`avgChangedLeaves=0`、`distinctChangedPaths=0`、avgBytes 971,918B、avgMs 279.7ms）；跨会话抓档显示 `lastOnlineTs == pushFlags.status == 本次登录时刻`（1794419570→1794444213）、`lastRefreshTs` 只在「跨天后首次登录」推进（1794344437→1794430811）⇒ 官服只在登录时写这三个字段。
  - 修法：`reset_periodic` 只在 `day_due` 时推进 `lastRefreshTs`；新会话判定 `lastOnlineTs<=0 || now-lastOnlineTs>=60` 才写 `lastOnlineTs` + `pushFlags.status`；删除 shard live 路径的每请求 `set_push_flags_status`、`OP_SYNC_DATA` 重放不再无条件置位、删掉 state 里已无调用方的 setter（判定与 live 共用同一个 `reset_periodic`）。参考实现 `DoctoratePy/server/account.py:142-143/194-195` 是每请求写，本仓此前跟参考实现、与官服不一致。
  - 效果：真实档连续 5 次同步的**用户对象**与除顶层 `ts` 外的响应体逐字节相同（`playerDataDelta` 恒空）；官服档冻结导入（`frozen_time=1794419578`）首同步全分区 diff 由 4 路径降到 **1**（只剩已知的 `medal_player_joingame` 口径差）、dirty 分区 3→1；`tmp/s152/probe.mjs` 官服对拍仍 total diff 1 / dirty 1/60，`verify.mjs` 40 + `verify-tower.mjs` 18 全绿。
  - 验证：`tmp/s157probe/probe.mjs` 38 断言全绿（同会话 5 次用户对象/响应体除 `ts` 外逐字节相同、10s 不写/61s 写、跨天只推 `lastRefreshTs` 且重建 DAILY、kill -9 重放不推进、官服档冻结导入三字段不变且除 medal 外逐路径一致、真实时钟新会话三字段同步推进且二次同步幂等）。
  - 取舍：服务端看不到客户端登录事件，用「距上次在线 ≥60s」近似新会话（官服 10s 连续同步不写、隔夜重登必写，阈值证据区间 10s~15h）；崩溃后 60s 内快速重连会少一次 `lastOnlineTs` 写入，只影响社交名片/战斗 key 的展示时刻，不产生错误状态。
- 第一百五十八切片：危机合约 V1 四个领奖/商店端点取证（`/crisis/buyGoods`、`/crisis/challengeRewardTask`、`/crisis/challengeRewardPoint`、`/crisis/challengeRewardAll`）——裁决为「数据侧阻塞，不实现」。
  - 现状：四端点只记购买计数/写 `rts`/`pointList`/时间戳，响应 `items` 恒空、不扣币不发奖（审计 MISSING）。
  - 取证 ①内容包：2.7.71 `crisis_table` 只有 `seasonInfo`（13 季区间）+ `mapRankInfo`（rank 奖励是 `CRISIS_SHOP_COIN` 20/30/50，与三端点无关），`activity.typeAct5d1Data={}`，`shop_client_table` 无 crisis 商品；②四个官方客户端版本（2020-07 Client1.1.50、2022-05 Client1.8.01、2023-04-01 数据即 CC#12 赛季内、2023-05 Client2.0.01）的 `activity.TYPE_ACT5D1` 全 0 条、7 个 token（`good_rs_`/`shopGoods`/`coinItemId`/`stagePointLevelInfo`/`stageChallengeInfo`/`normalTask`/`dailyTask`）全 0 命中；③4 份真实 `/crisis/getInfo` 抓包 `data` 只有 `seasonInfo/trainingInfo/runeInfoList/stageRune` 且 `seasonInfo=[]`，没有任何奖励字段；④官服档 `crisis.shop` 26 条全 `count0`、四季 `taskList`/`pointList` 全 -1、`current=""` 无在季、`activity.TYPE_ACT5D1={}`。
  - 结论：价格与任务/积分档奖励定义都由官服 live-ops 的 `/crisis/getInfo`（`stagePointLevelInfo`/`stageChallengeInfo`）与 `/crisis/getGoodList`（`permanent`/`season`）下发，客户端包内从未携带 ⇒ 硬编就是发明数值。参考实现五仓均未实现；唯一商品目录在第三方 `opendoctoratepy` 仓（有 GPL-3.0 LICENSE，但 `shop.json` 无版本/来源标注、且缺任务/积分奖励数据），不采用。
  - 交付：`tmp/s158/NOTES.md`（13.7KB 证据链）+ `tmp/s158/probe.mjs` **174 断言全绿**（静态证据 123 + 服务端现状 51：领奖不改 inventory/coin、kill -9 后 rts/pointList/购买记录持久且不双写）；`crisis.rs` 零改动、判定计数不变。
  - 教训：审计标 MISSING 时要先分辨「实现漏了」还是「数据源不存在」；本次属于后者，四行判定保持 MISSING 但把根因写清，避免后续再派重复任务。
- 第一百六十三切片：危机合约 V2 存档字段形状对齐官服（wire 键 `current`、初值 -1）。
  - 问题（调研发现）：实现把当前赛季写在 `crisisV2.currentSeason`，而官服档顶层只有 `current/seasons/shop/newRecordTs/nst` 五个键；`newRecordTs`/`nst` 初值写 0，官服是 -1。客户端按 `current` 解析 ⇒ 本仓写的赛季永远「看不到」。
  - 修法（`crates/dtnext-rules/src/crisis.rs`）：`ensure_crisis_v2_root` 只保证 `current`，并把旧档的 `currentSeason` 一次性迁移到 `current`（`current` 为空时继承旧值）后删除旧键；`v2_get_info` 改写 `current`；`newRecordTs`/`nst` 初值改 -1。
  - 验证：`tmp/s163/probe.mjs` **48 断言全绿**（5 case：全新档 `getInfo` 后键集恰为五个 wire 键、`current` 为内容包赛季 id `crisis_v2_season_x_y`、`newRecordTs/nst=-1`、二次 `getInfo` 幂等；旧档 `currentSeason` 迁移后键集正确；官服档导入 23 条 `shop.info`/`coin=1000`/4 条 `progressInfo` 原样保留；`buyGood` 计数落档且 `kill -9` 重放不翻倍；WAL 重放后键集仍只有五个）；Lead 独立复跑 48/0；build 0 warning。
  - 未做：`/crisisV2/getGoodList` 仍为空壳、`/crisisV2/buyGood` 仍不扣币不发奖（商品价格/内容物属 live-ops 或 B 级第三方夹具，待单独裁决）；`runeCount`/`commentNew` 语义需官服抓包。
- 第一百六十切片：`/gacha/tenAdvancedGacha` 限定十连券识别（economy DEV：固定扣 `TKT_GACHA_10`）。
  - 数据：内容包 `gacha_table.LimitTenGachaItem` 26 条（字段只有 `ItemId`/`EndTime`）；26/26 券唯一映射一个 LIMITED 池，且券的 `EndTime` 与池 `EndTime` 逐值相等（例 `LIMITED_TKT_GACHA_10_6701`↔`LIMITED_67_0_1`↔1763150399）；`LIMITED_16_0_1` 无对应券 → 回退普通券；9 个 LINKAGE 池 `LMTGSID` 为空。官方客户端十连一律走 `useTkt=CombineTenTicket(9)+itemList`（`RecruitSlideState.cs:957-981`）。
  - 修法：`GachaTables.limit_ten` 读表；`limited_ten_ticket(pool, now)` 按池 `LMTGSID` 去 `LMTGS_COIN_` 后缀匹配券 id + `now<=EndTime`；`useTkt=2` 优先扣该池当期有效限定券、否则回退 `TKT_GACHA_10`（保留旧行为）；`useTkt=9/4` 的 itemList 逐项白名单（只放行抽卡货币，限定券须表内+未过期+匹配当前池），并用整单价值校验 ≥10 抽，堵住「单抽券/任意道具当十连」。live 与 WAL 重放共用同一函数。
  - 验证：`tmp/s160/probe.mjs` **79 断言全绿**（10 case：真实档零差异、限定券优先/普通券回退、跨池/过期/非货币/少付全 400、`now==EndTime` 边界、过期后回退、普通池、WAL kill -9 不翻倍不丢）；Lead 独立复跑 79/0；build 0 warning、契约 310/348/309/348 不变。
  - 风险：官服对「限定池无券时 `useTkt=2` 扣普通券」的真实口径未知（按旧行为回退）；客户端选券不带 poolId，同窗口多限池可能 400（当前包单限池活跃）；LINKAGE 券未做时间窗/池绑定。
- 第一百六十一切片：`/shop/getGPGoodList` 官方载荷数据化（经济审计 MISSING→OK）——礼包狗牙目录校验 + 组/商品时间窗 + 等级门 + 轮转 WAL。
  - 问题：原先直接回放静态夹具 12 条礼包（README 自述数值不可信），月卡/等级/自选组为空，`availCount` 与窗口也不校验；审计记 MISSING。
  - 证据：内容包 `shop_client_table.ShopGPDataDict` 880 条只有 goodId/giftPackageId/displayName/condTrigPackageType，**没有价格/items/限购/等级/窗口**；`AllProductList` 386 条只覆盖价格档；唯一完备载荷是官方真实响应抓包（`LocalArknights/data/shop/GPGoodList.json`，2026-11-08，含 `playerDataDelta`）。36 件中 35 件 goodId 在目录内，唯一例外月卡 `GP_mCard_1` 由内容包根字段 `ShopMonthlySubGoodId` 指定；5 个 tab 全在 `TabDisplayData`；月卡字段与 `checkin_table.monthlySubItem` 逐项一致。
  - 修法（`crates/dtnext-rules/src/shop.rs` + `shop_buy.rs` + `data/shop/GPGoodList.json`）：官方 36 件为基座（并入夹具独有且仍在目录的 `GP_Once_1` 共 37 件，删 `playerDataDelta`）；列表与购买共用 `gp_pack_sellable`（目录 + 组窗口 + 商品窗口 + 等级门）；周/月组轮转写 WAL 新 op `OP_SHOP_REFRESH_GP=213`，崩溃重放按同一 ts 幂等；月卡只下发不售卖（官方走支付回调写订阅账本，本仓无此链路，此前 `free_cash` 模式可无限领 6 源石，本切片一并堵住）。
  - 验证：`tmp/s161/probe.mjs` **87 断言全绿**（真实档 `shop.GP` 子树与非 SOCIAL 分桶零差异、官服档整 `shop` 分区零差异、未知/过期/未达等级/月卡购买拒绝、限购边界、票券正价兑换、轮转持久 + kill -9 重放不双发）；build 0 warning、契约 310/348/309/348 不变。
  - 风险：已购商品是否继续下发无官方证据（本仓与官方抓包一致，仍下发，客户端按 `purchaseState` 显示）；月卡订阅与每日奖励未实现，`buyGPGood` 明确拒绝。
- 第一百六十二切片：`/rune/battleFinish` 的 score/from/to 取证（battle 审计 DEV→MISSING「数据源不存在」）——**不实现**，源码零改动。
  - 问题：响应 `score/from/to` 恒 0，`shard` 直接把三个值置 0（`crates/dtnext-shard/src/lib.rs:9354-9445`）；审计按 DEV 记「未读取符文计分」。
  - 取证：2.7.71 内容包 63 表**无 `rune_table`**；`stage_table.RuneStageGroups` 在 manifest 无索引、2.7.91 excel dump 里是 `{}`；全包唯一用到 `RuneTable.PackedRuneData` 的索引是 `activity_table.TrapRuneDataDict` 13 条（生息演算陷阱符文，与 `/rune` 无关）。真实档/官服档都没有顶层 `rune` 分区，客户端 `PlayerData`(2.7.71) 无 Rune 字段；`/rune` 是退役旧「符文」模式（客户端 `RuneSquadHomeState.cs` 仍在调，但数据源 `StageTable.runeStageGroups` 已空）。net 侧 `server.rs:4470-4487` 也把 `req.rune` 丢弃。唯一可算分的 `stageRune.points` 在外置 `data/crisis/cc*.json`（live-ops 抓取、非内容包），`/crisis` V1 计分已完整实现。
  - 结论与交付：按「数据侧阻塞，不实现」收尾，判定改 DEV→MISSING 并把根因写清；`tmp/s162/NOTES.md`（将来实现清单：net 透传 `req.rune`、`runeStageGroups`/`rune_table` 数据源、from/to 语义抓包证据）+ `tmp/s162/probe.mjs` **72 断言全绿**（静态证据 46 + 服务端现状 26）。
- 第一百六十四切片：商店列表载荷官服化（High/Classic/Low/EPGS/Rep/Social 六端点，经济 DEV 5→0、OK→WEAK 1）。
  - 问题：六份手写夹具数值不可信（README 自述）、窗口/分组/进度奖励字段缺失，High/Classic 还被 fail-closed 裁剪；审计五条 DEV、一条 OK 名不副实。
  - 数据：用同一官服账号 2026-11-12 11:4x 真实响应整体替换 `data/shop/{High,Classic,Low,EPGS,Rep,Social}GoodList.json`（删 `playerDataDelta`）——High 54 件（34 无期限 + 17 当前窗口 + 3 未来窗口、progressGoodList 143 组、newFlag ["ES"]）、Classic 38/49、Low 37 件 3 组（lggThreshold 0/1490/11990、shopEndTime、type 1）、EPGS 54（startTime+sortId、avail -1）、Rep 24、Social 10 + charPurchase/costSocialPoint/creditGroup；GP 刷成 11-12 版（oneTime 30 + 保留目录内 GP_Once_1 = 31）。旧夹具专有批次 id 全部清除。
  - 实现：`shop.rs` 六端点改官方字段原样透传（High/Classic 不再裁剪窗口，未来窗口也下发，客户端自按 `goodStartTime/goodEndTime` 过滤；`newFlag`/`groups`/`shopEndTime`/`type` 透传）；新增 `refresh_ls_shop`（Low 期次轮转，写 `shop.LS` 四字段、WAL `OP_SHOP_REFRESH_MONTHLY {"ls":true}`、过期不轮转、幂等）；`shop_buy.rs` Low 购买先轮转再校验截止窗口、High/Classic 购买仍按窗口拒绝。
  - 验证：`tmp/s164/probe.mjs` **52 断言全绿**——官服档首同步 `shop` 分区严格零差异、Six 端点载荷形状/PROGRESS 商品 `item:null`/progressGoodList 逐项、Low delta 轮转 `…90→…91` 且二次空 delta、真实档 `…69→…91`、未来窗口/未知/上期 goodId 拒绝、EPGS `avail=-1` 可复购、SIGKILL 重放不双扣不双发；build 0 warning、契约 310/348/309/348 不变。
  - 残留（WEAK 原因）：新批次仍需随官服 live-ops 刷新数据文件；High/Classic 的未来窗口商品按 goodId 直购被拒（列表可见、购买等功能开）；Low 的 delta 只带变化叶子（官服恒带完整 `shop.LS` 对象，按叶子合并等价）；Social 商品池与累计信用仍是夹具推导。
- 第一百六十五切片：`/building/getAssistReport` 助战报告时间桶对齐官服 04:00 日界（building DEV→WEAK）。
  - 问题：响应恒为 4 条空报告、`ts = now + [0, -86400, -172800, -345600]`——既不是本地 04:00 日界（`now` 是当前时刻），又跳过 -3 天用了 -4 天，4 个桶实际跨 4 天且不连续；审计按 DEV 记「助战报告恒空」。
  - 官服证据（2026-11-12 抓包 `tmp/off2/…/assistReport.json`）：4 桶 `ts` = 1794427200 / 1794340800 / 1794254400 / 1794168000，正是本地（UTC+8）04:00 日界的当天 / -1 / -2 / -3 天；字段 `ts`/`manufacture`/`trading`/`favor`，真实形状 `manufacture` **产出物品 id**→{count,time}（2002 初级作战记录 / 3003 赤金）、`trading` 龙门币 4001→{count,order}、`favor`→[{charInstId,favorChange:[a,b]}]（本账号 5 个基建副手），`playerDataDelta` 恒空。客户端 `BuildingDailyReport.cs` 亦证这是**玩家自己基建最近 4 个游戏日的副手报告**，与好友无关。
  - 修法（`crates/dtnext-shard/src/lib.rs`）：新增 `local_day_boundary(now)`（`(now+14400).div_euclid(86400)*86400-14400`，与签到/开放平台/信用商店同口径），`get_assist_report_response` 改为 `boundary + [0,-86400,-172800,-259200]`。
  - 验证：`tmp/s165/probe.mjs` **48 断言全绿**（4 桶 = 官服抓包逐值一致、跨零点/04:00 边界稳定、`manufacture`/`trading`/`favor` 空数组、`playerDataDelta` 空对象、二次请求逐字节相同、kill -9 后不变）；Lead 独立复跑 48/0；build 0 warning。
  - 残留（WEAK 原因）：**自身基建日聚合未实现**（制造站按物品累计数量/时长、贸易站龙门币/订单数、副手信赖日增量的 4 天环形桶，成本 M–L）；数据全在本账号，不需要跨玩家，但日聚合口径（time 是否含副产物、跨日归属）需可控账号对照。
- 第一百六十七切片：`/building/getAssistReport` 自身基建 4 天副手报告日聚合（building WEAK→OK，官服受控实验驱动）。
  - 问题：第一百六十五切片只对齐了 4 个 `ts` 桶，`manufacture`/`trading`/`favor` 恒为空。
  - 官服受控实验（授权账号 `8c3d577f`，云端场景执行器 + 每 20 分钟采样）：结算 11 份 3003（库存 2152→2163）+ 交付 1 单后 `getAssistReport` 响应**逐字节不变（1224B）**⇒ 报告日内冻结，只在本地 04:00 日界结算；`time=77760=18×4320`（已结算方案数×`CostPoint`）精确吻合；`favor` 只列 `building.assist` 有效槽并 clamp 到 `FavorTable.maxFavor`（25570）。
  - 修法：`dnExt.building.assistReport` 分两层——`cur`（当前游戏日累计，不下发）与 `days.<ts>`（已结算桶，`ts`=该游戏日结束的 04:00）；跨 04:00 后首次写/读把 `cur` 结算成 `days[cur.dayStart+86400]` 再开新 `cur`，窗口只留 `boundary(now)` 起 -3 天；读端固定 4 桶，缺桶返回空对象/空数组（不伪造历史）。
  - 数据源：制造 `settle` 推 `(itemId, count, 生产秒)`、贸易四端点（`settleSale`/`deliveryOrder`/`deliveryBatchOrder`/`accelerateOrder`，龙门币 + 完成订单数）、building tick 前后 `favorPoint` 快照（浮点叶子必须 `get_f64`，否则日内 +gain 后报告退化成 0）；无 WAL 载荷改动、重放幂等。
  - 验证：`tmp/s167/probe.mjs` **82 断言全绿**（8 实例：日内冻结、跨日结算、两日桶并存、4 天窗口滚动清理、官服档/空档不伪造、SIGKILL 不双计、stderr 空）；Lead 独立复跑 82/0；回归 s152（仅已知 medal 口径差 1 路径）、s157 38/0；build all-targets 0 warning、契约 310/348/309/348。
  - 残留：离线跨多日只结算成 1 个桶（中间日空）；`favor.before` 取当日首次观测；官服档导入无 `dnExt` 历史 ⇒ 4 桶为空（不伪造）。
- 第一百六十八切片：`/gacha/advancedGacha`（含限定十连）重复 itemId 先聚合再校验（QA15 指出的 S1：预校验逐项扣、失败不回滚）。
  - 问题：`resolve_cost` 的 `COMBINE_TEN|USE_ITEM` 分支对 itemList 逐项 `ten_item_cost` 检查并逐项扣减；同一 id 出现两次（如 `[{7003,6},{7003,6}]`）第一项扣完、第二项超量报 400，票已扣走（HTTP 400 但票 10→4；限定券 1→0）。
  - 修法（`crates/dtnext-rules/src/gacha.rs::resolve_cost`）：逐项 `count>0` 前置校验 → 按 id 聚合（保留首现顺序、`saturating_add`）→ 对聚合量调 `ten_item_cost` 再统一 check/deduct；聚合后每 id 唯一，扣减不会中途失败。
  - 验证：`tmp/s168/probe.mjs` **42 断言**（红灯基线 29 PASS/12 FAIL 精确复现 S1；重复 id 与重复限定券均 400 且余额不变、合法十连照常、kill -9 WAL 重放不双扣）。
- 第一百六十九切片：邮件库迁入分片状态库 aux 行（`mail:<uid>`），旧 `data/mails.json` 降级为一次性导入来源。
  - 问题：邮件库在 reactor 侧 `crates/dtnext-net/src/mail.rs::MailStore`（整份状态 + Mutex + 原子 tmp+rename），不在玩家分片的快照/WAL 体系内；领取要先改文件再投 WAL，崩溃窗口只能靠 `revert_claim` 兜。
  - 改法：aux 表（`state.redb`，设计 §8.3 预留位）承载 `mail:<uid>`（邮件数组 JSON）、`mail:seq`（mailId 计数器）、`mail:imported`（旧文件导入标记）；`dtnext-net` 删除 `MailStore` 与 `mail.rs`，5 个 handler 改发分片命令（`MailMeta/MailList/MailReceive/MailReceiveAll/MailRemoveAll`），响应由分片拼；新增 `Store::aux_set_durable`（`Durability::Immediate`）专供 aux 持久写。
  - 关键坑：redb `Durability::None` 提交在下一次 Immediate 提交前不落盘，分区行有 WAL 重放兜底、aux 行没有 ⇒ 首版 kill -9 后邮件行整段丢失并重新播种重复发奖；改 durable 后一致。
  - 验证：`tmp/s169/probe.mjs` **37 断言**（种子/领取入账/一键领取/删除后不重播种/旧 `data/mails.json` 一次性导入/kill -9 后 claim 与库存一致不双计/无 seed 不伪造）；build all-targets 与 release 0 warning、契约 310/348/309/348 不变。
  - 取舍：多分片时 mailId 计数器各分片独立（单账号内唯一、跨账号可重号）；邮件读写依赖分片可用（无 `log_dir` 时 503）；旧文件导入会把其中所有账号行复制进每个分片库（仅测试/迁移场景）；领取两阶段的极端崩溃窗口仍在。
- 第一百七十切片：`data/` 下除内容包数据表以外的配置与状态全部迁入 redb（全局配置库 / 分片订单 aux / 社交控制面库）。
  - 口径：内容包 `data/pkg` 的表是数据表；`data/` 里的 shop 15 份、crisis 13、crisisV2 4、depot/voucher.json、gacha_detail_table.json、mail seed、pay orders、social 都是配置/状态，不再留 JSON 文件。
  - 分层：① 全局配置库 `data/config.redb`（reactor 独占打开，`config` 表；启动时一次性导入 34 行、带 mail seed 35 行，之后库是唯一来源，分片只拿解析后的静态表）；② pay 订单按 uid 所在分片进 `state.redb` aux 行 `pay:orders`（durable，旧文件一次性导入）；③ 社交跨账号跨分片 → 独立 `data/social.redb`（aux 行 `social:state`）；服务器 TOML 仍是 bootstrap（库路径/密钥只能从文件读）。
  - 加载层：`dtnext-rules` 新增 `blob_source.rs`（`BlobSource` / `DirSource` / `MemorySource`），shop/credit/templateShop/pay/crisis/gacha/mail 全部改从 source 加载（旧 `from_dir` 一行委托）；`dtnext-shard::ShardOptions` 删除 `shop_dir`/`voucher_path`/`crisis_v1_dir`/`crisis_v2_dir`/`gacha_detail_path`/`mail_seed_file` 六个路径字段，改为 `config: Option<Arc<dtnext_store::Store>>`。
  - pay：删 `OnceLock PAY_ORDERS_FILE` 与请求路径 load-modify-save，订单整表存 aux `pay:orders`（`aux_set_durable`），旧 `data/pay/orders.json` 只在首次启动导入（`pay:imported` 标记）；WAL `OP_PAY_CONFIRM` 重放从 aux 读并回写，kill -9 不丢单不双发。
  - social：`SocialStore` 从 `data/social.json` + tmp/rename 改为 `data/social.redb` 的 aux 行 `social:state`（durable），旧 JSON 一次性导入；好友图仍不写玩家 WAL。
  - 运行时文件进 `.gitignore`：`/data/*.redb`、`/data/mails.json`、`/data/social.json`、`/data/pay/orders.json`。
  - 验证：配置库 `tmp/s170/probe.mjs` **28 断言**（首次导入 34 行=shop15+crisis13+crisisV2 4+depot1+gacha1、keys=34；重启 imported=0；删掉源目录后仍加载 shop 12 表并正常列表；mail seed 导入 35 行、删文件后 templates=2；全部 SIGKILL 无 panic）；pay `tmp/s172/probe.mjs` **56 断言**（旧文件导入后不再读写、create→unconfirmed→confirm、kill -9 订单仍在且不双发、无 log_dir 降级 result=1、非法请求拒绝）；回归 s169 37、s161 87、s160 79、s162 72、s163 48、s164 52、s167 82 全绿，s152 仅已知 medal 口径差 1 路径；build all-targets 0 warning、release 0 warning、契约 310/348/309/348。
  - 运维语义：导入是「缺 key 才写」，运行期改外置 JSON 不会生效——需删 `data/config.redb`（或对应 key）再重启；`pay:imported` 标记后旧订单文件不再导入，保留空档同上；`social_path` 现在必须是 redb 路径，旧部署显式指向 `data/social.json` 的要改回缺省。旧 social JSON 损坏时启动直接失败（与旧实现 fail-fast 一致），不静默清空。
  - 教训：配置库没有 WAL 副本，写入必须 `Durability::Immediate`；一次性导入必须「缺行才写」否则重启会覆盖运维改库；探针不隔离 `config_path` 会串到仓库 `data/config.redb`（s169 的「无 seed 邮箱应为空」假失败即此，已改为每 case 独立库）。
- 第一百七十一切片：用户系统 wire 打磨（`/user/login` 独立 HGSDK 登录响应、短信/游客/改密改绑字段对齐客户端，user 3 条 WEAK→OK）。
  - 问题：`/user/login` 复用 `/account/login` 的 `login_body`（`Torappu.LoginResponse` 的 `secret/majorVersion`），客户端该路由要 `HGSDK.LoginResponse` 的 `token/role/isAuthenticate/...`（`token` 必读）⇒ 登录后拿不到 token；契约把请求体映射成 `token`，account/password 被丢弃。`sendSmsCode` 缺 `code`、`guestLogin` 恒回 `{result:3}`（游客入口不可用）、`changePassword`/`changePhone` 请求体带客户端不发的 `oldPassword`、漏 `phoneCode`。
  - 依据：2.7.71 反编译树 `D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp` 逐路由类（`HGSDK/LoginRequest.cs`、`LoginResponse.cs`、`UserSendSmsCodeResponse.cs`、`ChangePhoneCheckRequest.cs`、`ChangePwdRequest.cs`、`ChangePhoneRequest.cs`、`UserGuestLoginResponse.cs`）；参考实现的 SDK 会话层。
  - 修法（契约 + 服务端）：`contracts/endpoints.json` 11 条路由请求体改客户端字段（`sendSmsCode.type` 内部名 `sms_type` 规避 Rust 关键字，wire 仍 `type`）；`contracts/type-map.json` 按 CS 类重写 mappings，`/user/checkIn` 响应改 `CheckInResponse : PlayerDeltaResponse{playerDataDelta,signInRewards,subscriptionRewards}`。`server.rs` 新增 `user_sdk_login_body`（account 空→result4、password 空→result1、成功 `token/role/isAuthenticate/isMinor/needAuthenticate/isLatestUserAgreement`）与 `user_guest_login_body`（成功体 + `issueAt/expiresIn/captchaTips`）；短信/注册补 `role/issuedAt/expiresIn`；改密改绑补 `errMsg` 与 `code`；`state.rs` Single 模式 `login_body` 接受空 token（参考 `getUidByToken` 单例恒返回 singleUid）。
  - 附带修正：`/user/useItem` 的 AP_SUPPLY 只把理智折算写 delta，不再把 `AP_GAMEPLAY` 塞进响应 `items`（参考 `resolveUseItemRewards` 的 items 只含礼包产出）。
  - 验证：`tmp/s173/probe.mjs` **38 断言**（真实档登录/空账号/空密码/短信/游客 token 过 `/user/auth`/改密改绑成功失败体；合成档 AP_SUPPLY items 空且 delta ap 120；dev 模式仍 result3 与任意 token）；契约 310/348/309/348、build all-targets 0 warning、release 0 warning。
  - 取舍：无账号库 ⇒ 不校验旧密码/手机号占用/密码未变，secret 不轮换；canonical `/user/auth/v1/*` 与 `/auth` 前缀未做（需真机抓包证实路径）；`checkIdCard/authenticateUserIdentity/updateAgreement` 仍忽略请求体（WEAK 保留）。
- 第一百七十二切片：集成战略 rlv2 首批 4 条端点（`/rlv2/createGame`、`/rlv2/chooseInitialRelic`、`/rlv2/chooseInitialRecruitSet`、`/rlv2/giveUpGame`）。
  - 动机：契约里 37 条 `/rlv2/*` 全是 `implemented:false`、无 TypeMapping，真实存档 `rlv2` 分区 129KB 但服务端零读写。切片先落「建局 → 选分队 → 选招募组 → 放弃」这条不依赖地图生成的链；`finishEvent`（消费 pending 并生成 zone1 地图）留第一百七十三切片。
  - 取证：内容包 `roguelike_topic_table` 的 Init 行按 `(ModeId, ModeGrade, PredefinedId)` 三元组选中（ModeGrade 可为 null，37/40/37/39/37/22 行）、开局候选来自 `InitialBandRelic`（无 Bands 表，BandRef 只是升级组）、`RecruitGrps` 只有中文 `Desc`（「重装、术师、狙击招募券各一张」）、`Modules` 16 字段只有 `ModuleTypes` 对应组件非 null（rogue_2 san/dice、rogue_6 gridZone/weather/scrap）；官服抓包给八节形状、`pending` 三条、`r_0`/`dice`/`maxLevel` 与三张招募券；TS `app/game/modules/roguelike` 是唯一行为 oracle。
  - 实现：新增 `crates/dtnext-rules/src/rlv2.rs`（约 1450 行）：`create_game` 校验主题/难度（未知回 400「未知集成战略主题/难度」）→ CHALLENGE 无专属 init 行归一 NORMAL → `ensure_outer_theme` 只补缺失键（collect 12 键/band 状态按 BandLevel、bank/bp/buff/mission/record）→ 写 `current` 八节全量（player/map/troop/inventory/game/buff/record/module）与 `outer.<theme>.record.last` → pending 链 RELIC→GIFT→SUPPORT→RECRUIT_SET→RECRUIT（步数按 legacy/support 动态）；`choose_initial_relic` 只消费 `GAME_INIT_RELIC`（非法 select 静默 no-op）、把分队 Buff 落 `inventory.relic[r_N]`/`module.dice`/`property.maxLevel`；`choose_initial_recruit_set` 先删 RECRUIT_SET 再按组发 `inventory.recruit[t_N]` 并把券 index 写回 RECRUIT pending；`give_up_game` 写官方「僵尸态」八节 null（无局最初回 result=1，第一百七十四切片按官方 wire 改为恒 `"ok"`）。
  - 契约与链路：新增 5 条（4 条 implemented + `finishEvent` planned；createGame/giveUpGame 不在客户端 37 条 ServiceCode 里，标 `"surface":"generic"`），重生成 315 endpoints / 348 service codes / 311 covered / 348 mappings；分片新增 WAL op 214-217，重放用 `record.ts` 作 now（确定性随机与实时一致），net 4 臂转发。
  - 验证：`tmp/s174/probe.mjs` **54 断言**。真实档 rogue_2/NORMAL/15 建局：八节顺序、属性初值 hp4/gold6/pop6/cap6、`toEnding=ro2_ending_1`、pending RELIC[1,4]→SUPPORT[2,4]→RECRUIT_SET[3,4]→RECRUIT[4,4] 共 4 条 e_0..e_3、候选 band 13 个（22 个全解锁里按 BandRef 组过滤，与官服抓包同序）、recruit 组 4 项；未知主题/难度 400 且不改档；选分队 `r_0=rogue_2_band_22`、`dice.id=rogue_2_dice_5`、maxLevel 10→11（与抓包逐值一致）；选招募组 `t_1/t_2/t_3 = tank/caster/sniper`（与抓包一致），重复调用与非法 select 均静默幂等；kill -9 重启后三状态由 WAL 重放一致；放弃后八节 null、二次放弃幂等、重启仍清空；rogue_6 建局推 `rlv2ScrapLimit` 且模块为 gridZone/weather/scrap；真实档两次 syncData 的 rlv2 分区逐字节不变，重启后与种子的差异只落在「不做任何 rlv2 调用也会变的」status/mission/medal/shop/tower。
  - 取舍：`finishEvent` 与 zone1 地图生成留第一百七十三切片；不叠科技树 outbuff 与难度灯火（抓包 veteran 账号 hp7/gold21 含外 buff，我们按 Init 行原值 + 分队 Buff）、不推 `rlv2SanRangeChg`；`GAME_INIT_SUPPORT/GIFT/EXPLORE_TOOL` 只按内容包 legacy 与解锁状态生成、未逐项验证；giveUpGame 只做官方僵尸态清空，对局中结算页（record brief + GAME_SETTLE）留给 `gameSettle` 切片；契约之外不新增端点。
- 第一百七十三切片：syncData 刷新门控（稳态同步 15ms → 2ms，崩溃重放 3.4s → 0.3s）。
  - 动机：syncData 每次请求都跑「任务刷新 + 1679 枚勋章逐条回算」，稳态约 13ms（`refresh_medals` 12ms、`refresh_missions` 1ms），而客户端 15~30s 就同步一次、状态没变时这两步是纯幂等空转；更严重的是 WAL 重放同样逐条全量回算，崩溃恢复时间随同步次数线性增长（真实档 400 条 syncData 记录 = 3.4s，官服节奏下每玩家每天约 2880 条 ⇒ 重放不可用）。
  - 实现：新增 `crates/dtnext-rules/src/sync_refresh.rs` 的 `refresh_sync()`：把「刷新后的状态版本号、刷新时刻、游戏日」写进 `dnExt.sync.refreshGate {v,ts,day}`；下一次同步若 `state.version() == stored.v + 1`（门控写入自身 +1 正好对齐）、`day` 相同、`now >= ts` 且 `now - ts <= 60s` 就整段跳过。`dtnext-state` 的任何真实写入（战斗结算、领取、基建 tick、`dnExt` marker）都会 `version += 1` ⇒ **有变化一定重算**；进程重启后 `version()` 归零 ⇒ 至少完整回算一次；`day` 按 04:00 游戏日取 `(now+4h)/86400`，跨日自动重算。分片 live `sync_data` 与 `apply_record` 的 `OP_SYNC_DATA` 重放臂统一改调它（重放与实时同一门控，首条记录回算、其余空转）。
  - 验证：`tmp/s175/probe.mjs` **19 断言**（真实档 40 次重复同步逐字节不变；`settleManufacture` 一次真实写入后门控失配、响应变化且再次稳定；kill -9 重放后首个 syncData 与死前响应**逐字节相同**；`frozen_time + 1d` 跨 04:00 后只有 status/mission/shop 三个日重置分区变化、再次同步稳定；全程无 ERROR）。回归 `tmp/s174/probe.mjs` 54/0、`tmp/qa16/probe_rev.mjs` 32/0、build all-targets 与 release 0 warning、契约 315/348/311/348。
  - 基准（真实官服档，release，单连接，N=150，脚本 `tmp/perf172/bench.mjs`）：

    | 指标 | 优化前 | 优化后 |
    | --- | --- | --- |
    | `/account/syncData`（1.31MB 无压缩） | p50 14.89ms / p95 16.85 / mean 15.41 | **p50 1.84ms / p95 10.76 / mean 2.91** |
    | `/account/syncData`（gzip 231KB） | p50 13.01 / p95 14.28 / mean 13.26 | **p50 0.53 / p95 1.06 / mean 0.61** |
    | 冷启动到首个 syncData | 157ms | 162ms |
    | kill -9 后重放启动（400 条 WAL） | 3,404ms（首个 syncData 3,340ms） | **306ms（首个 syncData 244ms）** |
    | rules 层单次任务+勋章回算 | 12.99~13.20ms | 命中门控 **0.001ms**（写入后仍 12.4~13.2） |

  - 说明：无压缩 p50 里还含探针侧接收 1.31MB 的开销（gzip 行 231KB 同样请求即降到 0.53ms）；`building/sync` 0.35ms、`getAssistReport` 0.16ms 等其余端点无变化。
  - 取舍：60s TTL 是「纯时间窗类勋章/任务最多晚 60s 生效」的上界，任何状态写入都会立刻重算，因此不影响事件驱动点亮；基准用 `frozen_time` 固定时钟（全部命中门控），真实节奏下每 ≥60s 才重算一次；WAL 仍每请求一条 syncData 记录（未合并），属于后续可选优化。
- 第一百七十四切片：rlv2 4 路由审计 + 4 条漏审路由补审 + 奖励类型分派修复（`giveUpGame` 无对局回 `result:"ok"`；`grant_reward` 补 `UNI_COLLECTION`/`PLAYER_AVATAR`；`type-map` 手工映射与显式字段）。
  - 动机：第一百七十二切片新建的 4 条 `/rlv2/*` 从未逐条审计（summary 第五节挂了「未覆盖 4 条」）；审计中用官方抓包对拍发现 `giveUpGame` 在无对局时回 `result:1`，而官方 wire 恒为字符串 `"ok"`；同时 `misc.md` 记录的契约元数据缺口（reslock lockInventory/lockConsumable、templateTrap、performanceStory 的 type-map 条目为 null/plain）一直挂着。
  - 证据：官方真实客户端抓包 `D:/develop/DoctorateTs/reference/tmp/rlv2_giveUpGame_response90.json`（474B）/`_res_1647.json`（212B）都是 `{result:"ok", playerDataDelta:{modified:{rlv2:{current:{8 节 null}}}}}`；2.7.71 客户端类 `RoguelikeTopicGiveUpGameResponse` 只有基类 `PlayerDeltaResponse`、没有自有字段 ⇒ `result` 是客户端忽略的兼容字段。对局中放弃另有 `_response262.json`（17,636B：`current.player.state=PENDING` + `GAME_SETTLE` pending + `record.brief`），属 `gameSettle` 切片的结算页，本片不实现。
  - 改法：`crates/dtnext-shard/src/lib.rs` 的 `GiveUpOutcome::NoRun` 由 `Value::from(1)` 改为字符串 `"ok"`（不写 WAL、不改存档）；`contracts/endpoints.json` 的 `/rlv2/giveUpGame` 把 `result` 的 `source` 由 `client` 改 `compat`；`contracts/type-overrides.json` 新增 4 条带 evidence 的手工映射（`/reslock/lockInventory`、`/reslock/lockConsumable`、`/templateTrap/setTrapSquad` → 客户端 Request/Response 类 + delta；`/performanceStory/startStory` 只补 request），并给 `tools/type-map-gen` 的 OverrideDef 增加 `request_fields`/`response_fields`：`templateTrap` 的字段（类在 `Torappu.UI.TemplateTrap/` 子目录，生成器只解析根协议类）与切片171 手工对齐过却没持久化的 12 条 `/user/*` 映射（QA17 发现的全量重生成回归）都按 HEAD 逐项写回 overrides；重新生成 type-map（30 条 overrides）与 generated.rs。
  - 审计判定：新增 `docs/audit/rlv2.md`（4 条：**3 OK / 1 WEAK / 0 DEV / 0 BUG / 0 MISSING**）。OK 三条与官方抓包逐值一致（createGame 八节形状/pending 链/property 初值、chooseInitialRelic 的 `r_0=band_22`+`dice=rogue_2_dice_5`+`maxLevel=11`、chooseInitialRecruitSet 的 tank/caster/sniper 三券与 `GAME_INIT_RECRUIT.tickets` 回写）；WEAK 是 `giveUpGame` 对局中放弃缺官方 17KB 结算 pending（依赖 `finishEvent`/`gameSettle`）。审计计数 308 → **312 行 = 199 OK / 99 WEAK / 1 DEV / 0 BUG / 13 MISSING**；同切片续把最后 4 条漏审路由补完，最终 **316 行 = 201 OK / 101 WEAK / 1 DEV / 0 BUG / 13 MISSING**，implemented 314 条全覆盖。
  - 验证：新增 `tmp/s176/probe.mjs` **51 断言**（无对局放弃回 `"ok"` 且不写 WAL/不改档、对局中放弃八节 null、重复幂等、错误主题/难度/模式 400 不写档、开局链全量形状、rogue_6 推动与模块、kill -9 两轮重放）；回归 `tmp/s174/probe.mjs` 54/0（A45 旧断言已随新 wire 更新）、`tmp/s175/probe.mjs` 19/0；QA17 只读复核（报告 `tmp/qa17/REPORT.md`）确认 wire/overrides 正确、并用它自写的 53 断言探针复核；`type-map.ps1 -Check` 与 `contract.ps1 -Check` 均 up to date（348 paths / 192 both / 30 overrides；315 endpoints / 348 codes / 311 covered / 348 mappings）；build all-targets 与 release 0 warning。
  - 取舍：`/performanceStory/startStory` 的响应类在 2.7.71 CS 树不存在（只有 abstract `ExaminResponse`），type-map 保持 `response:null` 才是对齐；`admin/getVersion` 仍无客户端类（运维面自定义响应），不硬造映射；对局中 giveUpGame 的结算页、`rlv2SanRangeChg` 灯火推送、seed 模式的 `activityId` 派生都留给对应切片。
  - 同切片续（4 条漏审路由 + M1）：QA17 对账发现除 rlv2 4 条外还漏了 `/char/changeMarkStar` 与 `/retro/{unlockRetroBlock,getRetroTrailReward,getRetroPassReward}`；补审判定 **2 OK / 2 WEAK**（新增 `docs/audit/gapaudit.md`）。其中回溯轨迹奖励是有实际缺陷的 DEV：`crates/dtnext-rules/src/grant.rs` 的 `grant_reward` 只分派 FURN/CHAR/…，`UNI_COLLECTION`（家具收藏包）与 `PLAYER_AVATAR` 落到 `inventory_add` ⇒ 1_3 的 `uni_set_pizza` 没展开 16 件家具、1_5 的头像没写 `avatar.avatar_icon`，还把收藏包/头像 id 写进 inventory。修法按参考实现 `inventory.ts:646-676`：PLAYER_AVATAR 写 `{ts,src:"other"}`；UNI_COLLECTION 读 `item_table.UniCollectionInfo[id].UniqueItem`（实测 55 条收藏包、`uni_set_pizza` 16 条 `FURN`）逐条递归发放并在响应 items 展开，`retro_trail_reward` 改走 `grant_rewards`；影响任务/邮件/活动等所有奖励管线。
  - 契约元数据：overrides 30 → 34 条（changeMarkStar → `ChangeStarMarkChar*`、retro 两条、`/storyreview/trailReward` → `StoryReviewGetTrialReward*`，修掉 storyreview.md R5 的后缀误配）；`/char/changeMarkStar` 的 `set` required false → true（handler 本就 400）；重生成 type-map（348 paths / 195 both / 144 unmatched / 34 overrides）与 generated.rs。
  - 验证（续）：新增 `tmp/gapaudit/probe.mjs` **92 断言全绿**（修复前 87 PASS + 5 缺陷确认；覆盖 unlock 23 / trail 主路径 22 + 边界 7 / pass 10 / changeMarkStar 23 / fresh 7）；回归 s176 51/0、s174 54/0、s175 19/0；build all-targets 与 release 0 warning、type-map/contract -Check up to date。
  - 关联缺口（另立切片）：**retro 初始化 seeding 缺失**——fresh 账号没有 `user.retro`，unlock 恒 `result=1`、trail/pass 恒空；内容包已给 `retro_table.InitRetroCoin=2`/`RetroCoinPerWeek=3`。

- 第一百七十五切片：rlv2 `finishEvent` 进层与六主题 zone1 地图生成（新增 `rlv2_map.rs`，契约 planned→implemented）。
  - 动机：第一百七十二切片只做了开局前四步，`finishEvent` 一直挂在 planned；没有它客户端选完初始分队/招募组后点「进入第一层」会 404，整条 rlv2 玩法走不下去。
  - 证据：12 份官方真实客户端 `rlv2_finishEvent*.json`（2023-07..2024-05；`tmp/rlv2/zone1-captures.md` 对 254 份含地图响应做统计）+ 参考实现算法通读（`tmp/rlv2/zone1-algorithm.md`，478 行）。**两者在 zone1 布局上冲突，一律以抓包为准**：官方 rogue_1 zone1 是 6 列 1/3/1/4/3/1、13 节点（参考实现硬编码 4 列 7 节点）；rogue_2 是 5 列 1/2/{1,3}/2/1，中间列可出现 3 节点；rogue_3 是 4 列 2/{2,3}/{2,3}/2，起点固定 2 个战斗节点、终点固定 2 个 `BATTLE_SHOP`；节点字段只有 `index/pos/next/type` + 可选 `stage/visibility/zone_end`（抓包里没有 `refresh/hidden`）。
  - 改法：新增 `crates/dtnext-rules/src/rlv2_map.rs`（800 行）——六主题 zone1 生成器：固定列高 + 类型权重（B60/E15/I20/WISH 或 TREASURE）、跨列边按 |dy| 取最近 1..2 条并保证下一列入边、rogue_3 同列双向 `key:true` 竖边（x≥1）/rogue_2 概率竖边/rogue_1 无竖边、`next` 按 (x,y) 排序、终点 `next:[]`、rogue_3 非起点列下发 `type=256 + visibility(1/2)`；stage 池按内容包 `Stages` Key 向量前缀过滤（保持包内顺序，禁止排序）；随机用 `splitmix64 + FNV-1a(seed,key)` 键控 RNG，seed 由 `(now, theme, modeGrade)` 派生，WAL 重放用 `record.ts` 复算 ⇒ 崩溃重放与死前地图逐字节一致。`crates/dtnext-rules/src/rlv2.rs:550` 新增 `finish_event`：无局/已进层 400、队首 `GAME_INIT_MODE_RELIC` 提前分支只弹队首、正常清 pending + `cursor{zone:1,position:null}` + `trace[]` 并写 `map.zones`，rogue_1/2 → `WAIT_MOVE`、rogue_3 → `PENDING` + `PREDICT e_6`。接线：`OP_RLV2_FINISH_EVENT=218`（live + 重放）、shard worker、net `Handler::Rlv2FinishEvent`、契约 `planned→implemented`（response_layout 只有 `playerDataDelta`）并重生成。
  - 验证：新增 `tmp/s177/probe.mjs` **158 断言全绿**（六主题形状/列高/类型/边界；`map.zones` 键 `"1"`、`zone.index=1`、`index=x*100+y`、节点字段白名单、`next` 目标存在且排序、竖边双向 `key`；rogue_6 键 `"1000"`/起点 `268435456`/终点 `zone_end`；createGame→kill -9→重启→finishEvent 的 zone 与不崩溃逐字节相同；WAL op218 重放复现同一 zone；真实档 syncData 零差异；finishEvent p50 0.4ms）。回归 `tmp/s176` 51/0、`tmp/s174` 54/0；build all-targets/release 0 warning；`contract.ps1 -Check` = 315 endpoints / 348 codes / **312 covered** / 348 mappings。
  - 取舍：官方响应里还有 `record`（`{brief:null}`）、rogue_3 的 `module.totem.predictTotemId`/`vision` 推进与 `deleted.module.chaos.predict`、`innerMission`/`population.cost`，本切片只写 `player + map`（这些依赖预测/迷雾/节点任务/结算切片，判定 WEAK）；rogue_4/5/6 无官方抓包，按参考实现投影（rogue_6 仅 single-exit 模板）；重复调用 `finishEvent` 官方无抓包，本仓回 400；`createGame` 不生成 `GAME_INIT_MODE_RELIC`（CHALLENGE 首项缺口），`finishEvent` 的提前分支当前 wire 不可达但已按官方语义留好。
- 第一百七十六切片：rlv2 `confirmPredict` 预测确认（契约新增 1 条 generic 路由，WAL op=219）。
  - 动机：第一百七十五切片让 rogue_3 进层后停在 `PENDING + pending=[PREDICT e_6]`，但 `confirmPredict` 从未实现——客户端预测页点确认就是 404，rogue_3 的图仍然走不动。
  - 证据：15 份官方真实客户端 `rlv2_confirmPredict_response*.json`（1.7-3.2KB）——请求恒空体；`RoguelikeConfirmPredictResponse` 只有基类 `PlayerDeltaResponse`；响应只有 `playerDataDelta`，`modified.rlv2.current{player,record,map}`，`player` 从 `PENDING + pending=[PREDICT]` 变为 `WAIT_MOVE + pending=[]`，其余字段（property/cursor/trace/status/toEnding）逐值不变，`deleted={}`；`service-codes.json` 348 条没有该 code（与 `createGame`/`giveUpGame` 同属 topic 级）⇒ 契约 `surface:"generic"`。
  - 改法：`contracts/endpoints.json` 新增 `/rlv2/confirmPredict`（body optional-object 空字段、envelope delta、response_layout 只有 playerDataDelta、handler `rlv2-confirm-predict`、source client-observed、state implemented）；`rlv2.rs` 新增 `confirm_predict`——无对局（`current.player.state` 为 `NONE`/空/缺失）回 400「当前没有进行中的集成战略对局」，`pending` 里没有 `PREDICT` 回 400「当前没有待确认的预测」，否则删掉该 pending、`state=WAIT_MOVE`、只写回 `rlv2.current.player`（`record`/`map` 与进层时相同，不重写）；shard 新增 op=219 + 重放臂、net 新增 handler；重生成 `generated.rs`（316 endpoints / 312 covered / 348 mappings）。
  - 验证：`tmp/s178/probe.mjs` **43 断言全绿**——无对局 400 且不写 WAL 不改档、rogue_3 `finishEvent→confirmPredict` 的 delta 只含 `current.player`（`state=WAIT_MOVE`/`pending=[]`）、`record/map/inventory/game/troop/buff/module` 与确认前逐字节相同、二次确认 400 且档不变、finishEvent 后 kill -9 重启仍可确认（op218 重放 PENDING）、确认后 kill -9 重启为 WAIT_MOVE 且不重复消费（op219 重放）、rogue_2（无 PREDICT）400、20 轮 p50 0.26ms/p95 0.33ms、日志无 ERROR；回归 s177 158/0、s176 51/0、s174 54/0；build all-targets/release 0 warning；contract -Check 316/348/312/348。
  - 取舍：官方 delta 里 `record`/`map` 也出现在 `modified`（内容不变，只是重新下发）；本实现只写 `player`，客户端已持有这两节，语义等价但响应节数比官方少（判 WEAK 而非 OK）。另一个坑：真实档无对局时 `current.player` 并非缺失，而是 `state:"NONE"` 的默认对象——第一版只判断「player 是否存在」，探针立刻抓到错误文案「当前没有待确认的预测」；「有没有对局」只能看 `state`。

- 第一百七十七切片：rlv2 `moveAndBattleStart` + `battleFinish` 打通战斗闭环（WAL op=220/221，契约 318 endpoints / 314 covered）。
  - 动机：第一百七十五/一百七十六切片让客户端能进层、能确认预测，但地图上的战斗节点仍无路可走——`moveTo`/`moveAndBattleStart`/`battleFinish` 全挂在 planned，点战斗节点就是 404，整局卡在 `WAIT_MOVE`。
  - 证据：并行调研 `docs/research/rlv2-combat-loop.md`（420 行）——56 份 `rlv2_moveAndBattleStart` / 56 份 `rlv2_battleFinish` 抓包 + 2.7.71 客户端 `RoguelikeStartBattleRequest`/`RoguelikeFinishBattleRequest`/`RoguelikeFinishBattleResponse` + 参考实现 `battle.ts:552-1230`。关键结论：① 开战请求 `{to:{x,y},stageId,squad}`，**只有 `to` 权威**（服务端按坐标取目标节点）；② `battleFinish` 的 `data` 是 AES-128-CBC 加密战报（key=`md5("pM6Umv*^hVQuB6t&"+pushFlags.status)`、hex 末 16 字节 IV），`battleLog` 只是 base64+ZIP Journal、**不能替代判定**；③ `completeState>=2` 为胜（2 非完美 / 3 三星）、1 为败；④ pending 的 `index:"e_N"` 是**事件创建计数器**而非消费数（官方同一条链从 `e_0` 走到 `e_55`）。
  - 改法：`crates/dtnext-rules/src/rlv2.rs` 新增 `move_and_battle_start`（校验 `WAIT_MOVE`+`pending` 空+`cursor.zone`+`to` 坐标；目标节点不存在/非战斗节点 400；节点无 `stage` 时按内容包 `Stages` 前缀 `ro{N}_{n|e|b}_{zone}_` 键控选关并写 `stage`+`fts=now`；`cursor=to`、`trace` 追加、`state=PENDING`、前插 `BATTLE` pending，返回 `battleId`）、`battle_finish_with_data`（复用 `tower.rs` 的 `login_time_of`/`decrypt_battle_data` 解密后取 `completeState/killCnt/interrupt/giveUp`）、`battle_finish`（胜利且非终战 → `apply_battle_exp` + `BATTLE_REWARD` 骨架；失败/终战 → `GAME_SETTLE{success}`；终战判定 `zone_end || node.type&4`）、`apply_battle_exp`（读 `DetailConst.PlayerLevelTable`：下一级需求 + 三星 +3，逐级循环扣阈值、累加 `population.max`/容量/`hp.max`、三星 `conPerfectBattle+1`）。事件计数器落 `dnExt["rlv2","eventSeq"]`：`create_game` 记初始 pending 条数、`next_event_index` 取旧值并 +1、`finish_event` 的 PREDICT 从硬编码 `e_6` 改为计数器（本仓无 `activeRecruitTicket`/`recruitChar` 路由，PREDICT 索引因此比官方少 3）。接线：`OP_RLV2_MOVE_AND_BATTLE_START=220`/`OP_RLV2_BATTLE_FINISH=221` + 重放臂、shard worker、net 两个 handler、契约两条 `planned→implemented`（moveAndBattleStart 的 response_layout 带顶层 `battleId` + delta）。
  - 验证：新增 `tmp/s179/probe.mjs` **90 断言全绿**（真实档 syncData 零差异且无 dnExt 泄漏、无局调用不改档、开战 delta 只含 `rlv2.current{player,map}` 且目标节点 `stage`/`fts` 正确与其余节点逐字节不变、三星/二星/败三条分支的 exp/人口/等级与 `BATTLE_REWARD`/`GAME_SETTLE` 形状、错误路径全 400 且不写 WAL、op220/op221 两处 kill -9 重放幂等、p50 0.7ms/0.9ms）；回归 `tmp/s177` 158/0（C4 已改为按 createGame 的 pending 条数推导索引）、`tmp/s178` 43/0、`tmp/s176` 51/0、`tmp/s174` 54/0；build all-targets/release 0 warning；`contract.ps1 -Check` = 318 endpoints / 348 codes / **314 covered** / 348 mappings。
  - 取舍：战斗奖励组（每关 `rewards[]` 的分组、金币、藏品/招募券概率、`show` 语义）**只有参考实现单源**（`battle.ts:664-1230`），本片只发空 `rewards` 骨架并保留 `earn`（判 WEAK，留给 `chooseBattleReward`/`finishBattleReward` 切片）；`earn.damage/hp/shield` 恒 0、`GAME_SETTLE` 的 `brief/record` 空（等 `gameSettle` 切片）；胜利后的 `map` 展开官方在 `finishBattleReward` 才写，本片不写 map；`diceRoll` 写 `[1]`（官方样本有 `[2]`，骰子模块未实现）、`boxInfo` 空骨架；`stageId`/`squad` 不消费（官方以 `to` 为准）；zone1 没有 boss 节点，终战分支只能用合成档验证。

- 第一百七十八切片：rlv2 `chooseBattleReward` + `finishBattleReward`（WAL op=222/223，契约 320 endpoints / 316 covered）。
  - 动机：第一百七十七切片只把胜利后的 `BATTLE_REWARD` 压进 pending，客户端点「选择奖励」就是 404，战斗奖励界面无法收尾，整局仍卡在 PENDING。
  - 证据：并行调研 `docs/research/rlv2-battle-reward.md`（350 行）——56 份 `battleFinish` 拆成 51 组 `BATTLE_REWARD` + 5 份 `GAME_SETTLE`、183 组/224 项，组大小 1/2/3=147/31/5、多选组 36 个；76 份 `chooseBattleReward` 响应只改 `rlv2.current{player,record,inventory}`；`RoguelikeSelectRewardRequest{index,sub}`、`RoguelikeFinishRewardRequest` 空体（dump.cs:131992/132005、209337/209341）。`battle_extra_reward` 的 hp/dice/key/vision/treasure/capsule 官方放进奖励组而非 `earn`。
  - 改法：`crates/dtnext-rules/src/rlv2.rs` 新增 `choose_battle_reward`（按 `rewards[].index` 找组、`items[].sub` 选子项；未知组/已领组静默 no-op；`done` 先置 1 再按内容包 `Items.Type` 发奖：GOLD/HP/HPMAX/POPULATION/EXP（`PlayerLevelTable` 升级循环、无三星加成）/SQUAD_CAPACITY/SHIELD/RELIC/RECRUIT_TICKET/LOCKED_TREASURE（扣钥匙）/DICE_POINT/CAPSULE/BP_POINT 与 consumable 兜底；发招募券时前插 `RECRUIT` pending 并复用事件创建计数器）与 `finish_battle_reward`（删 `BATTLE_REWARD`、`state=WAIT_MOVE`）。**背包与骰子/胶囊是 `rlv2.current` 的兄弟节**（`inventory`/`module`/`buff`），发奖函数以 `current` 为单位传参，不能写进 `player`。接线：`OP_RLV2_CHOOSE_BATTLE_REWARD=222`/`OP_RLV2_FINISH_BATTLE_REWARD=223` + worker/重放、net 两个 handler、契约两条 planned→implemented 并重生成（320 endpoints / 316 covered）。
  - 验证：新增 `tmp/s181/probe.mjs` **36 断言全绿**（真实种子档 9 组奖励逐组：金币 21→23、HP 夹到 max、EXP 升 2 级余 10、population +4、relic `r_0`、`sub=1` 选狙击券并前插 `RECRUIT e_0`、钥匙 5→4 且发 `r_1`、population 只加一次、sub=1 只发容量、dice 3→5、finish 回 WAIT_MOVE 且 RECRUIT 保留、二次 finish 400、缺 `sub`/坏 body 400、op222 kill -9 重放不重复发奖、两次 sync 逐字节相同、p50 0.34ms/p95 0.49ms）；回归 s179 90/0、s178 43/0、s177 158/0、s176 51/0、s174 54/0；`contract.ps1 -Check` = 320/348/316/348。
  - 取舍：奖励**生成**（分组/金币公式/概率/`show` 1..14）仍只有参考实现单源，本片只做「消费 + 发奖」，生成仍是第一百七十七切片的空骨架（WEAK）；招募券只写 `state=0/list=[]`（官方是 `state=1` + 服务端摇出的候选，需招募流程切片）；`LOCKED_TREASURE` 只实现带 `_actual_id` 的钥匙路径（骰子路径未实现）；`finishBattleReward` 只清奖励回 WAIT_MOVE，官方另有 2/51 样本在层终点立刻转 `PENDING`（DICE/PREDICT，等层推进切片）。

- 第一百八十切片：rlv2 地图第 2..7 层生成（zone1 逐字节冻结，尚未接线层推进）。
  - 动机：第一百七十五切片只生成 zone1，`finishEvent` 进入第二层后地图为空，客户端走到层末没有下一层可展开。
  - 证据：参考实现 `D:/develop/DoctorateTs/app/game/modules/roguelike/map.ts` 的列高/边/终点投影 + 抓包层规模（rogue_2 z2..5/z7 列数 5/6/6/7/4、层尾 2/1/2/1/1；rogue_3 z2..5 列数 4/5/5/6、层尾 2/1/3/1/1）；rogue_1/4/5/6 第 ≥2 层无抓包。
  - 改法：`crates/dtnext-rules/src/rlv2_map.rs` 801→1810 行，`generate_zone` 支持 zone 1..各主题上限（rogue_1=6/rogue_2=7/rogue_3=7/rogue_4=8/rogue_5=8/rogue_6=6，超限 400），zone≥2 先 `fnv1a(seed,"map|zone|{theme}|{zone}")` 再分派；zone1 六个原生成器与键串不变，全部调用点仍传 zone=1。
  - 验证：`tmp/s180/verify.mjs` **21212 断言/0 FAIL**（zone1 六主题×4 seeds 与 HEAD 基线逐字节相同、2..7 层键/节点字段 allowlist/`next` 目标存在/终点无出边/列间连通/同 seed 两次逐字节一致/层数上限报错，以及与抓包列数/层尾对齐）。
  - 取舍：第 ≥2 层的列高分布、rogue_6 模板选取、`zone_s_*` 特殊区仍为推断（WEAK）；本片不动 `rlv2.rs`，moveTo/层推进/持久化留给下一切片。


- 第一百八十一切片：rlv2 `/rlv2/moveTo`（非战斗节点 SCENE/BATTLE_SHOP、next 邻接、key 竖边扣 `UnlockRouteItemId×Count`、入口列 `position=null`；WAL op=224，契约 321 endpoints / 317 covered）。同片修复 QA19 M1：`chooseBattleReward` 的 `sub` 必须精确匹配，不匹配 no-op（原先回退首项会随机发奖）。探针 `tmp/s182/probe.mjs` 94/0，真实档零差异、非法目标不改档不写 WAL、SCENE/BATTLE_SHOP 形状、key 扣钥匙 5→4、kill -9 重放一致。遗留：`selectChoice` 未实现 ⇒ zone_end 层推进不接线；迷雾 `visibility=2`、SHOP 投影、无抓包主题仍 WEAK。
- 第一百八十二切片：rlv2 `/rlv2/selectChoice`（场景选项结算：LEAVE 按「本层最大 x 列」推进下一层、WISH 奖励移入随后 DICE、EXPEDITION/BATTLE/链式 SCENE、`GAME_INIT_SUPPORT` 支援事件、items `{id,count}`；WAL op=225，契约 322 endpoints / 318 covered）。同片修 QA20 两项：`chooseBattleReward` 的 no-op（未知组/done/sub 不匹配）不再写空 op222；`moveTo`/`moveAndBattleStart` 的 `to` 规范化为 `{x,y}` 后落盘。探针 `tmp/s183/probe.mjs` 66/0（kill -9 重放 player/map/inventory 全等）。关键取证修正：层推进判据是「当前节点在本层最大 x 列」，不是 `zone_end` 标志（n=243 停留节点是 WISH）。遗留：DICE 完整结算与骰值、链式场景 choices（family 拟合）、独立场景/TELEPORT/特区/MISSION 仍 WEAK。

- 第一百八十三切片：rlv2 迷雾 shadow + vision 揭示（rogue_3）。公开面只给 `type=256(UNKNOWN)+visibility`（1 非战斗/2 战斗位），真实 type/stage 存服务端私有 `dnExt.rlv2.truth` 永不下发；进层/moveTo/moveAndBattleStart/奖励结算按 `vision` 揭示且可回退（未访问列重新隐藏），`key` 边扣 `module.vision`（`UnlockRouteItemId`）；`finishBattleReward` 预写 `cursor` 邻接战斗节点 stage（第二场战斗因此可直接开）；难度 `modeGrade>=12` 进 zone1/3/5 各 `vision-1`；顺手修 QA21 S1（`eventSeq` 缺失时按 pending 最大序号+1，导入官方中途档不再从 e_0 重号）。探针 `tmp/s184/probe.mjs` 71/0（真实档零差异、连续两场战斗打通、masked 不泄露、vision 3→2、re-hide、旧档 400 禁猜、kill -9 重放逐字节一致），回归 s183 66/s182 94/s181 37/s179 90/s180 verify 21212。遗留 WEAK：`vision_limitation_up`、`zone_s_*` 特区、请求 `stageId` 不信任、旧档无 truth 只能 400。
- 第一百八十四切片：rlv2 招募链 3 端点（`/rlv2/activeRecruitTicket`、`/rlv2/recruitChar`、`/rlv2/closeRecruitTicket`）——券 `state 0→1` 生成候选并前插 `RECRUIT`、选人写 `troop` 与希望成本、关闭置 `state=3`；候选按券的 `ProfessionList`（ProfessionID 序号）与角色表 `ProfessionCategory` 位掩码（`1<<id`）匹配（第一版相等比较导致坦克票串狙击），FREE 用确定性 seed、THIRD_LOW 取稀有度稳定排序第 3；WAL op=226/227/228，契约 **325 endpoints / 321 covered**。探针 `tmp/s185/probe.mjs` 106/0（真实档零差异、三票全链、重复 active no-op、非法 option 不改档、close 三态、kill -9 重放、无局 400 不写 WAL），回归 s184 71/s183 66/s182 94/s181 37/s179 90/s180 verify 21212。WEAK：希望曲线硬编码、候选池只验 rogue_3、`close` 语义与唯一抓包矛盾。
- 第一百八十五切片：rlv2 `gameSettle` 规则核心（阶段1，**不接网**）——新增 `crates/dtnext-rules/src/rlv2_settle.rs`（576 行）：`game_settle` 生成 `game{brief,record,score}`、`outer` 五节记账（bp.point/buff.score）、`current` 八节清空，`build_detail_str` 输出 base64+zlib(stored)；`score=floor(Σdetail×factor)`、`bp.cnt=floor(score×1.2000000000000002)`、accumulation 上限 rogue_2=22400/rogue_3=20000。6 份官方抓包（2047/2125/2233/2403/706/264）逐字段 **48/0**、detailStr `zlib.inflate` **68/0**；契约不变（`/rlv2/gameSettle` 仍 planned，端点/WAL/forced delta 属阶段2）。WEAK：HARD scoreFactor 回退 `(NORMAL,4)` 单样本、`buff` 常量来源、detailStr 未压缩、`zones.steps` 空。阶段2（接网）：`giveUpGame` 对局中放弃不再只做僵尸态清空，改写 `current.record={brief}` 并压 `GAME_SETTLE{success:0,result:{brief,record},detailStr,popReport:false}`；`battleFinish` 失败/终战同样压结算事件（success 0/1、`popReport=success==1`、`detailStr` 由 `build_detail_str` 生成），胜利非终战仍走 `BATTLE_REWARD`；端点 `/rlv2/gameSettle` 消费 pending 头部（无 pending 400「当前没有待结算的集成战略对局」），forced delta 回 `game`/`outer` 兼容节并把 `current` 八节置 null，WAL op=230；契约 **327 endpoints / 322 covered**（该路由与 createGame/giveUpGame 同属 topic 级，不在客户端 `ServiceCode.cs`，不计 covered）。探针 `tmp/s186/probe.mjs` 108/0（giveUp/失败/终战三分支、二次 settle 400 零副作用、kill -9 重放 save/current 逐字节一致、真实档零差异），回归 s182 94/0。

- 第一百八十六切片：rlv2 `/rlv2/diceChoice`（骰子事件 LEAVE/REROLL）——`pending[0]` 必须是 DICE；LEAVE 应用 `result.mutation`（`troop.chars[instId].charBuff`）并逐件 `grant_reward_item` 发 `result.reward`（RELIC/DICE_POINT/前插 RECRUIT），**发奖后重读 pending 再按事件 index 移除 DICE**（按位置删会删错），剩余 pending 空→`WAIT_MOVE` 否则 `PENDING`；REROLL 需 `rerollCount>0` 且 `module.dice.count>0`，扣 count、旧 result 进 `_history`、按 `DicePointMax` 档位重投、`rerollCount-1`、保持 `PENDING`，面数读 `module.dice.id → Dice.DiceFaceCount`（12 面/8 面实测生效，未知回退 6）；种子 `seed(now,theme,"dice-reroll|index|history_len|group")` 保证实时与 WAL 重放一致。WAL op=229，契约 **326 endpoints / 322 covered**。探针 `tmp/s187/probe.mjs` 109/0（真实档零差异、LEAVE 无效果/幂等、mutation、reward、REROLL 档位与二次 400、400 边界不改档、kill -9 重放、diceChoice p95 1-2ms），回归 s179 90/s181 37/s182 94/s183 66/s184 71/s185 106。WEAK：REROLL 不重生成 mutation/reward/virtue、组特异效果（group9 金币/group5 商店/VIRTUE）未实现、生成器仍占位（M 阶段换真实 E2E）。
- 第一百八十七切片：rlv2 BATTLE_SHOP 价格/折扣/回收口径按抓包对齐——`priceCount=ceil(origCost×ratio)`（原实现 floor 半价，r3 半价店 1 成本 boss 藏品被算成 0）；半价店集合按主题（r3 `default_shop`/`zone_6_shop`、r4 `zone_6_shop`、r2 不按店半价而是每件 `rd∈{0.4,1,1.5}`）；`_retainDiscount` 与实付分离（r2 写 rd、r3/r4 恒 1 由 `displayPriceChg` 表达）；r4 新增 `recycleGoods`（f_1..N、fragment 池、`priceCount=origCost∈{1,2}`、count=1）与 `bank.withdrawLimit=20`；r1/r5/r6 无抓包沿用旧口径标 WEAK。122 份商店快照离线复算 r2 141 条 3 违例（均为 0 元特殊快照）/r3 371 条 0 违例/r4 417 条 0 违例，探针 `tmp/s188/probe.mjs` 224/0（真实档 syncData 两次逐字节一致、r3 半价店 boss 藏品 1→1 证明 ceil、r4 recycle/withdrawLimit 全核对），Lead 在 settle+shop 合并树复跑 224/0、回归 s182 94/0。
- 第一百八十八切片：rlv2 商店消费端点 `/rlv2/buyGoods` 与 `/rlv2/leaveShop`——新增 `crates/dtnext-rules/src/rlv2_shop.rs`（697 行）：buyGoods 先整体校验（未知 select/重复购买/售罄）再一次性扣费发货（招募券前插 RECRUIT、藏品走 `r_N` 槽、探索工具走 `consumable`、vision 加 `module.vision`），失败 400 且零变更；leaveShop 清 `BATTLE_SHOP`，本层最后一列则生成下一层（r3 PREDICT / r2 DICE `rerollCount=1`），否则回 `WAIT_MOVE`；WAL op=231/232，契约 329 endpoints / 322 covered。探针 `tmp/s189/probe.mjs` 114/0（真实档零差异、二次购买 400 不扣费、层推进、kill -9 重放逐字节一致）。遗留：官方二次购买是静默 no-op、refreshShop/shopAction/shopBattleStart/bank*/confirmTraderReturn 未做。
- 第一百八十九切片：rlv2 战斗奖励生成与 exp/完美战——新增 `crates/dtnext-rules/src/rlv2_reward.rs`（615 行）：按主题/层/关卡用抓包拟合的组数/类别/金币与关卡基础 exp 生成 `BATTLE_REWARD.rewards`；`earn` 的 damage/hp/shield 由战报 `battleData.leftHp` 与开战前 hp/shield 计算；`isPerfect=(damage==0)`（23 份 raw 对拍纠正了 completeState==3 的旧判据）；升级按内容包 `DetailConst.PlayerLevelTable` 结算并写回 hp/shield/capacity；WAL payload 增 `leftHp` 透传（op=221 两处）。探针 `tmp/s190/probe.mjs` 109/0（四主题 exp 精确 r4 15/r2 14/r3 13/r1 12、完美/非完美分支、kill -9 重放 rewards/property 逐字节一致）。遗留：奖励概率与组数是抓包拟合非内容包、`earn.shield` 近似、旧 WAL 无 leftHp 按满血重放。
- 第一百九十切片：rlv2 骰子生成按内容包数据化——面数读 `Dice.DiceFaceCount`（空回退 6）、档位组按 `DicePointMax` 升序取首个 `roll<=max`、组来源按灯火 `SanRanges`（最小 `SanMax>=san`，null 按 0）/CHALLENGE `+18`/秘匣 `g9`/WISH `DiceChoices`（`g8`）/REROLL 沿用旧组、`rerollCount` 由 `isSancheck&&outbuff_36&&!diceRerollUsed` 决定、mutation 池 18 条；`createGame` 初始重投次数=1+`display_dice_point`=3。探针 `tmp/s191/probe.mjs` 433/0（真实档零差异、组来源与面数边界、reroll 语义、kill -9）。遗留：P2 层终点 DICE、P3 商店 g5、P4 outbuff_45、其它 `DiceChoices`、VIRTUE 叠层仍 WEAK。
- 尚未做：building 64/64、social 13/13、mission 6/6、mail 5/5、reslock 4/4、medal 2/2、businessCard 2/2、
   storyreview 5/5、story 1/1、templateTrap 1/1、performanceStory 1/1、survey 1/1、admin 2/2、vecBreakV2 1/1、depot 8/8、tower 12/12、recalRune 3/3、
   homeTheme/background/setting/npcAudio/charRotation/online/retro/invite/mailCollection 各自整域完成、shop **34/34**、templateShop **2/2**、pay **6/6**、user **23/23**（SDK 会话端点见第七十六切片）、captcha **1/1**、trainingGround **2/2**（首个战斗内核族端点，见第七十七切片）；
   campaignV2 **5/5**、activity **13/13**、
   quest **13/13**、rune **2/2**、charBuild **24/24**；
  覆盖清单见
  `scripts/contract.ps1 -Report`（**309/348**）。
  社交扩展（好友上限/红点推送面）、事件驱动缓存失效 + 按分区缓存编码
  （第四十五切片消除 tick 深拷贝、第四十八切片把每秒 delta 装配改成单遍、第五十五切片削掉 tick 里的浮点装箱与逐人读改写、第五十六切片换掉 gzip 后端；197KB 全量 building 编码仍是固有大头，
  客户端每秒需要完整分区渲染倒计时，下一步只在结算/生产完成时标脏并缓存分区编码）、任务事件触发点
  （进度引擎已落地：登录/同步刷新 + 战斗胜利推进 + 经商/公开招募/制造产出/交付订单/加工站合成五类事件（第九十六切片）
  + 干员升级/精英化/技能升级/领取社交点/获得信赖五类事件（第九十七切片）
  + 潜能/编队/名片/助战/基建副手/送线索/访问基建/心情恢复八类状态事件（第九十八切片）
  + 战斗类：通关/助战/代理/接管/剿灭/理智消耗/击杀（第九十九切片）；其余事件模板与 GUIDE_V3、勋章引擎继续补齐）。

## B：规则引擎（心情档位 / buff 投影 / 加工站合成）

M2 的房间类端点（派驻/换班/休息/预设队列）都要求「换班后干员心情档位立即生效」——这是客户端
渲染心情与 AP 累计速率的基础，也是此前明确的偏离项（换班后 `building.chars[].changeScale` 不重算）。
本切片把参考实现的基建技能引擎按官方存档对拍后落地（`crates/dtnext-rules/src/mood.rs`）。

- **数据来源（全部来自内容包，无硬编码干员表）**：`building_data.Chars[charId].BuffChar[].BuffData[]
  {BuffId, Cond{Level, Phase}}` + `building_data.Buffs[buffId]{RoomType, Description}`；
  `RoomType` 是位标志（实测 1=CONTROL、2=POWER、4=MANUFACTURE、512=TRADING、16=DORMITORY…），缺失 = 不限房间。
- **单位**：心情 1 点 = 360,000 raw AP；1 点/小时 = 100 raw AP/秒 ⇒ `changeScale` 就是 raw AP/秒。
- **宿舍**：`round((1.5 + 0.1×等级 + 氛围×0.0004 + 控制中枢宿舍全局加成) × 100)`
  （L5 + 氛围 5000 = 400；中枢 `control_dorm_rec` +0.05 点/时 → 405）。
  宿舍技能按官方 buffId 前缀分四种作用域：**all**（宿舍全员，同种取最高）、**self**
  （`dorm_rec_oneself*` / `dorm_rec_single&oneself` 第二值，仅施放者）、**single**
  （`dorm_rec_single*`，给除施放者外心情最低且未满的成员）、**shared**
  （`dorm_rec_all&single*`，总量均分给心情未满成员）；宿舍内涣散干员的宿舍技能仍生效
  （休息语境）。技能值取描述里第一个 `<@cc.vup>` 点数；资源点行（`<$cc.bd_…>` 且无「恢复」）
  不算恢复技能。
- **宿舍线格式投影**：重算时把 `rooms.DORMITORY[slotId].buff.apCost` 写成官方形状
  —— `all` = 房间级技能 + 中枢宿舍全局（**不含**结构基础）、`single.target/value` = 单体目标与恢复量
  （无目标时 `target: null`）；`self`/`exclude` 与 `point` 不投影。真实存档 4 个宿舍的
  `all = 5`（中枢 +0.05）、`single = {target: null, value: 0}` 被逐值复现。
- **输出房**（制造/贸易/加工/会客/人力/发电）：`-65` + 头数减免（制造/贸易 2 人 +5、3 人 +10）
  - 自身技能心情修正（`心情每小时消耗` 标签：`vdown +0.25` → -25、`vup -0.25` → +25；同组取已解锁最高档）。
  实测口径 `-65 + 10 = -55` 与官方存档一致；参考实现把基础写成 -55 再叠加减免会得到 -45，与存档不符，
  故按实测值实现（已在模块文档记录该偏离）。
- **控制中枢线格式投影**：重算同时把 `rooms.CONTROL[slotId].buff` 写成官方形状——
  `global.apCost`（中枢内全员共享恢复）、`apCost.<instId>`（逐干员恢复）、
  `manufacture/trading/meeting/hire/power.apCost`（其他设施恢复）、`dormitory.recover`（宿舍全局恢复）。
  数据来自中枢成员的 `control_mp_*` 技能描述：`control_mp_cost` 基础 +0.05；`&faction` 系列按
  「每个 <派系> 干员」计数（派系标签解析 `<$cc.g.sp>`→异格 `IsSpChar`、`<$cc.g.X>`→`GroupId`、
  `<$cc.tag.X>`→`TeamId`、`<$cc.nation.X>`→`NationId`，干员数据取 `character_table.Characters`）；
  同组（去 `[xxx]` 后缀）取最高档后，**`global` = 各持有者最大值、逐干员 `apCost` = 各持有者叠加**；
  `control_mp_expand_double`（其他设施 +0.1，魔王进驻时再 +0.1）与 `control_mp_lonely`（部分设施 +0.1）
  取较高者落到对应房间，`control_dorm_rec` → `dormitory.recover`。
  真实存档复现：`global = 25`（3 名 `control_mp_cost&faction[900]` 持有者 × 中枢 5 名异格 × 0.05）、
  中枢 5 名干员 `apCost = 75`（3 × 0.25）、5 个生产设施 `apCost = 10`（wisdel `control_mp_expand_double`）、
  `dormitory.recover = 5`；`changeScale` 本身不含这部分（官方存档中枢成员也是 0），故 oracle 仍 `changed = 0`。
  `control_mp_*` 里资源点/特例家族（`&bd1..3`、`&up`、`&faction2`、`aegir` 等）未建模。
- **控制中枢生产系数投影**：同一投影还写官方线格式里的 `manufacture.speed` / `trading.speed` /
  `meeting.speedUp` / `training.speed`（小数比例，如「所有制造站生产力 +2%」→ 0.02，与房间
  `buff.speed` 同口径）。来源是中枢成员的 `control_prod_*` / `control_bd_spd*` / `control_tra_*` /
  `control_meeting*` / `control_upMeeting*` / `control_train_spd*` 技能（buffId 前缀映射到目标房间）；
  同种效果（去 `[xxx]` 后缀）取最高后跨技能求和。条件技能支持「当与<派系>干员同驻中枢」
  （持有者自身同派系不算）、「每个进驻在<房间>的<派系>干员」、「每个存在 N 名<派系>干员的贸易站」、
  「基建内每有 N 名<派系>干员（可带『最多 +X%』上限）」；资源点（热情值）倍率与阈值类条件
  （若/小于/指定干员入驻）暂按 0 并记录在偏离清单。合成用例实测：kalts / amiya / lmlee / ascln →
  `0.02 / 0.07 / 0.25 / 0.05`（同组贸易技能不叠加）、hsgma2 单独 0 而与陈同驻 `0.03`、
  svash2 + 3 名谢拉格干员的贸易站 `0.10`；真实存档中枢成员无这类技能，四个字段重算回 0
  （identity 响应仍是 193,017B，wire 27,915B 不变）。中枢生产系数只做线格式投影、不改生产结算
  （制造站累计读的是存档里房间 `buff.speed`，官方存档该值已含中枢加成）；房间自身的 `buff.speed`
  由下一段的房间生产系数投影重算。
- **其它**：控制中枢/训练室/其他房间基础 0；注意力涣散（`ap ≤ 0`）时技能失效；
  房间级 `所有/全体干员心情每小时消耗 -X` 取同房间最高档叠加；`消除…心情消耗` 使该房间基础归零。
- **宿舍「患难之交」**（`dorm_exchangeAp`，当前内容包只有 `char_300_phenxi` 持有）：`assignChar` 换班后、
  重算档位前，从列表第 2 位起逐个检查——若该位干员满心情则与「前一位」互换 `ap`（任一方为空位 `-1` 跳过）。
  分片集成用例：把菲亚梅塔派进已有住户的宿舍，delta 直接带 `building.chars.<inst>.ap` 两条互换路径，
  kill -9 后 WAL 重放仍是互换后的值。
- **`dorm_recExcludeOther`**（自身 +N/时、且「无法获得其他来源提供的心情恢复效果」，目前也只有菲亚梅塔）：
  按独占口径只取自身技能点数（+2/时 → 档位 200），不叠加结构基础/氛围/中枢加成；
  参考实现按 `all` 处理会把它加给全宿舍并再叠加基础（得 605），与描述语义不符，本实现按描述实现并在模块文档记录偏离。
- **宿舍条件/计数型技能**（`mood.rs` 的 `DormConditionKind`）：官方有一批描述里带「每名 / 每有 / 每级 /
  低于 N」的宿舍技能，加成随基建状态变化，不能当固定值读：
  - `&profession`「基建内每名<职业关键词>干员」→ 按子职业计数（如「行医」= `wandermedic`），每人 `+0.06/时`；
  - `&group`「基建内每名<$cc.g.X>干员」→ 按 `character_table.Characters.GroupId` 计数（如「岁」= `sui`）；
  - `&tired`「心情低于 N 点的干员额外 +0.1」→ 逐成员条件（N 点 = N×360000 AP）；
  - `&unfull`「每有 1 名心情未满的干员额外 +0.01」→ 按宿舍内心情未满人数；
  - `&lv`「当前宿舍每级额外 +0.02」→ 按宿舍等级；`dorm_powToRecAll`「每有 1 间发电站额外 +0.05」→ 按发电站数；
  - 均支持「最多生效 N 名」上限；同种效果（去 `[xxx]` 后缀分组）按折算后的总值取最高，不与固定式技能叠加。
  合成用例（真实内容包，条件型需要 E2 才解锁）：纯烬艾雅法拉（行医）单人在宿舍 → 全员 206，5 名行医触发上限 → 224；
  余 + 年 2 名「岁」→ 212；响石 `&lv[100]` + 固定 `&lv[000]` 同组取最高 → L5 档位 225；
  波卜 `&unfull[001]` + 1 名心情未满 → 全员 221；撷英调香师 `&tired[100]` → 满心情 215、低于 20 点者 225；
  流明 `dorm_powToRecAll` + 3 间发电站（E2 解锁 [010]）→ 230。真实存档宿舍成员没有这类技能，oracle 仍 **changed = 0**。
  未建模：`dorm_hireToRecAll` 的「每个招募位（不含初始招募位）」计数、`&tag` 的逐目标阵营加成、`&bd` 资源点倍率。
- **房间心情消耗修正投影**：`rooms.<type>.<slot>.buff.apCost.self[<inst>]`（值为「点/小时 × 100」的
  **消耗减少量**，正数 = 消耗变少）。技能描述里的「心情每小时消耗 +0.25 / -0.25 / -0.52」直接换算成
  `-25 / +25 / +52`；同一干员多个消耗类技能按组名取最高档后折算。覆盖 MANUFACTURE / TRADING / HIRE /
  POWER / MEETING（TRAINING 的 `apCost` 是数字、宿舍的 `all/single/exclude` 已由宿舍投影处理）。
  真实存档逐值复现：制造 slot_25 `{"295": -25}`（aroma 配方 +0.25）、贸易 slot_14 三人各 `+25`、
  发电 slot_7 `{"41": 52}`（therex -0.52），其余房间保持空表 ⇒ 重算 **0 写入**；换班把 aroma 移到 slot_15 时
  新房间写 `-25`、旧房间的同名条目写 `0`（delta 只能表达路径改写，0 与官方「条目缺失」语义等价），
  涣散（`ap <= 0`）时技能失效条目归零；分片层验证 delta 路径与 kill -9 后的 WAL 重放。
- **房间生产系数投影**：`rooms.<room>.<slot>.buff.speed`（POWER 是 `buff.laborSpeed`）= 每个在岗干员
  `*_spd` 族技能百分比（同组去 `[xxx]` 后缀取最高）之和 + 房间基础系数。基础系数由官方存档 7 个房间实例
  反推：MANUFACTURE / TRADING `+0.03`，POWER / HIRE / TRAINING `+0.05`（制造 slot_15 0.75+0.03=0.78、
  贸易 slot_14 0.90+0.03=0.93、发电 0.20/0.15/0.10+0.05、人力 0.40+0.05=0.45、训练 0.60+0.05=0.65）。
  真实存档重算 **0 写入**（简单房间与官方值逐位一致），SMOKE-BUILDING 的 identity 因此仍是 193,017B。
  **fail-safe**：只要房间里出现计数型/条件型技能（描述含「每…间/条/名/个/级/点」，如 malist「每 16 个工程
  机器人 +5%」、archet「每间宿舍每级 +2%」）或房间 buff 带 `sSpeed` / `flag.ignoreGlobalSpeed` 特殊分流，
  整间跳过保留官方值；会客室线索速度口径未确认，也跳过（官方 slot_36 是 0，按技能求和会得 0.5）。
  行为验证：193 号发电干员涣散 → slot_26 `laborSpeed` 落回 0.05；slot_16 换人 179→41 → 0.20→0.15；
  换班热路径（`recompute_char_scales` 末尾复用已解析的在岗干员/激活技能）一次算完，分片层验证 delta 路径与
   kill -9 后的 WAL 重放。
- **真实存档对拍（oracle）**：312 个 `building.chars` 条目 / 43 名在岗干员，重算后 **changed = 0**：
  宿舍 405×12、制造 -55（含 -80 的 char_446_aroma）、贸易 -55/-30、发电 -65/-13、中枢/训练 0 全部逐值复现。
- **性能**：`crates/dtnext-rules/examples/mood_bench.rs`（release、真实存档）首次 5.5–7.4ms（区间为机器噪声；
  首次解析 building/roomSlots/troop 分区）、**稳态 0.155–0.201ms/次**（只做路径级读取，不克隆整棵子树；
  在岗干员技能行每人只解析一次）。宿舍作用域 +5%、中枢心情投影 +13%；生产系数投影复用已读到的
  `charId` 建「在岗分布」走廊，稳态回到 0.155ms（首版重复读 `troop.chars` 时曾涨到 0.396ms，19×→ 优化）；
  加工站 buff 投影再 +13%（6.17ms / 0.177ms）；宿舍条件/计数型技能再 +14%（6.11ms / 0.201ms，主要是构建
  「基建内在岗干员」列表与房间计数，真实存档没有这类技能时也只在有条件的宿舍槽位上付出）；
  房间 apCost 投影再 +19%（7.33ms / 0.239ms，复用上面已解析的激活技能；首版独立重解析时 0.270ms）；
  房间生产系数投影再 +15~25%（**7.6–7.8ms / 0.276–0.299ms**；首版逐间重解析 `troop.chars` 与技能表时
  0.445ms，改为复用已解析的在岗干员/激活技能后回落）。
- **加工站 buff 投影**（`crates/dtnext-rules/src/workshop.rs`）：`rooms.WORKSHOP[slotId].buff` 的官方线格式——
  `rate[W_*]`（副产品概率倍率，中性 1）、`goldFree[W_*]`（龙门币减免）、`cost`/`costRe`/`costForce`/`costDevide`
  （四类心情消耗修正，官方结构每间只有一个对象）、`recovery {type, pace, recover}`（每 N 次无副产品恢复心情）。
  技能来自进驻干员的 WORKSHOP buff（`Targets` 的 `F_*` 换算成 `W_*`，同条技能多目标时 `type` 取第一个）。
  中性结构逐字段对齐真实存档（`goldFree` 含 `W_EVOLVE: 0`、`apRate {all:{"2880000":1}}`、`costFormula: null`、
  `fFix {asRarity:{}}`）；真实存档 slot_32 空槽重算后 **0 写入**（与官方值逐字段相同）。合成用例：
  kalts（任意材料 +70%）→ `rate.W_EVOLVE/W_BUILDING/W_SKILL/W_ASC = 1.7`、`all` 保持 1；mudrok →
  `costForce {W_EVOLVE, 2}`；mgllan → `costRe {W_BUILDING, 4, -2}`；crow → `cost {W_SKILL, 2, 1}`；
  lolxh → `costDevide {W_BUILDING, 4, 4}`；thorns → `recovery {W_BUILDING, 2, 0}`；blemsh → `goldFree.W_EVOLVE = 1`。
  随换班一起刷新（`recompute_char_scales` 末尾调用），分片层验证派驻/撤下/WAL 重放。
- **加工站合成**（`crates/dtnext-rules/src/workshop_synth.rs` + `/building/workshopSynthesis`）：配方表来自
  `building_data.WorkshopFormulas`（68 条：`ItemId`/`Count`、`GoldCost` 手续费、`ApCost` 心情、`BuffType`、
  `Costs` 材料、`RequireRooms`（房间类型位标志 + 曾达等级 + 房间数）、`RequireStages`（通关星数）、
  `ExtraOutcomeRate` 副产物基础概率、`ExtraOutcomeGroup` 副产物池）。
  解锁判定 `formula_unlocked` = 房间曾达等级/数量（`roomSlots` 计数 + `building.maxLevelReached` 合并）+
  `dungeon.stages[stageId].state >= rank`；满配真实存档只有 6 条需要未通关主线的配方（63–68）未解锁。
  心情/龙门币成本修正来自加工站干员的 WORKSHOP 技能描述（`心情消耗恒定为 N` 覆盖、`N 的配方全部 ±X`、
  `N 以上的配方全部 ±X`、`N 以上的配方全部除以 D`、`减免龙门币消耗`），同组去 `[xxx]` 后缀取更高档、
  `absolute` 优先、`Targets` 的 `F_*` 与配方 `BuffType`（`W_*`）逐条比对。
  流程是**先算计划 → 写 WAL → 再执行**：计划阶段只读状态（可合成次数按「材料成本 → 龙门币手续费 → 干员心情」
  依次钳制 + 副产物随机判定 + 蓄力推进 + 恢复计数），执行阶段扣材料/手续费/心情、加主产物 `count × 次数` 与副产物；
  无进驻干员或涣散（`ap <= 0`）时技能与副产物概率都不生效（不扣心情、概率锁定 0，但蓄力计数仍推进）；
  `times <= 0`、未知配方、未解锁、一件都合不起 → no-op（`results: null` + 空 delta）。响应 200 identity、无 ts：
  `{results, playerDataDelta}`，`results = {type: 3 (MATERIAL), id, count: 合成次数}`。
- **合成副产物与蓄力**（B 第十切片，同文件）：配方 `ExtraOutcomeRate`（真实数据 0.1）× 进驻干员「副产品的产出概率」
  技能倍率（锚点子句第一个 `<@cc.vup/vdown>` 百分比，`宿舍内每有` 按宿舍低心情人数放大，同组去 `[xxx]` 取最高后
  连乘，上限 1）→ 逐次判定；命中后按 `ExtraOutcomeGroup` 的 `Weight` 加权抽一件 `ItemCount`。
  `WorkshopBonus` 表（charId → `ws_bonus{tier}_{threshold}`，真实内容包只有 `char_4019_ncdeer`）：每合成一次累积
  1 点，满格后 `bonusActive = 1`，下一次合成**必出**副产物并把首个蓄力位清零；`workshop_formula_recovery`
  （每 N 次没有副产物 → 恢复自身一次配方心情）的余数落在 `rooms.WORKSHOP[slot].statistic.noAddition`，
  触发时按 `apCostPer × 触发次数` 回补（上限 8,640,000）。随机性可重放：WAL 仍只记 `{formulaId, times}`，
  种子 = FNV-1a(uid, 记录 seq, ts, formulaId, times) 走 splitmix64，实时与重放逐字一致；无持久化分片用进程内计数器补 seq。
  真实存档验证：formula 1（碳 3112 ×2 + 800 金币 → 3131 ×1）3 次后 3112 1948→1942、3131 0→3、gold −2400
  （空加工站，概率锁定 0）；合成用例：roll 0.0 必中副产物 3112、roll 0.99 全不中、ncdeer 预置 `[39,40]` + `bonusActive:0`
  → 一次蓄力满格后下一次必出并清零、thorns 两次无副产品后 ap 回补 360,000 且 `noAddition` 归 0。
 - **指定副产物**（B 第十一切片，同文件）：`workshop_formula_drop[0x0]`「产出 T{d} 品质的副产品时，副产品
   必定为 X」（`Targets` 必须含配方类型，否则不生效）——抽中的副产物 `rarity == d` 时替换成 X，名称经
   `item_table.Items` 的 name → id 索引查回，**不消耗额外随机数**。真实内容包 4 条（均为 `F_EVOLVE`、cond L1/P2）：
   `char_4040_rockr` 聚酸酯组、`char_489_serum` 异铁组、`char_4117_ray` 固源岩组、`char_4169_caledo` 酮凝集组；
   rockr 另有 `workshop_proc_probability[031]` +65% → formula 12 的实际命中率 16.5%。替换只影响命中后的产物，
   概率判定链路不变；真实存档加工站空槽（概率锁定 0）⇒ 冒烟 identity 仍 193,017B。
  - **概率条件项**（B 第十二切片，同文件）：`extra_outcome_multiplier` 从固定百分比扩展为可求值的三类条件——
    ① `workshop_formula_dorm[0x0]`「宿舍内每有 1 名心情 N 以下的干员 +5%」，阈值 N 从描述解析（真实包有 4/20/12
    三档，此前硬编码 4 点会把 20/12 档算错），人数 = 宿舍在岗干员里 `ap < N×360000` 的数量；
    ② `workshop_formula_frost[000]`（rfrost）「基础 50%，每 1 点情报储备（`bd_ash`）额外 +5%；乌萨斯特饮
    （`bd_tachanka`）达到 4 瓶再 +15%」，资源点池由在岗干员技能产出汇总（B 第十三切片，见下条 bullet）；③ `workshop_proc_probability&ext[001]`（cathy）「如果白铁进驻在
    宿舍额外 +10%」，具名条件经新 `CharNameIndex`（`character_table.Characters` 的 Name→charId）比对宿舍在岗
    干员；条件加成同样同组取最高后连乘。实测：spikes（E1 解锁阈值 20 档）在 3 名 3 点心情干员下 1.10、3 名 6 点
    心情干员下 1.15、全满心情 1.0；rfrost 3 点情报储备 + 4 瓶乌萨斯特饮 → 1.5 → 1.80；cathy 白铁在宿舍 → 1.60；
    真实存档宿舍 12 人、`bd_malist` 64 点，加工站空槽 ⇒ oracle 不变（identity 仍 193,017B）。
    **未实现**：任务事件（`cost2` 两段已有回归测试、`cost&dorm` 门槛成本由 B 第十八切片补齐，见 §M2 清单）。
  - **资源点生产端**（B 第十三切片，新 `crates/dtnext-rules/src/resource_points.rs`）：把「在岗干员技能 → 资源点池」
    从「读官方存档存量」改为**实时产出汇总**，覆盖四类产出：`(该)宿舍内每有 N 名干员 → +M`（× 宿舍在岗人数）、
    `当自身心情大于/处于 N 时 → +M`（阈值 N×360000 AP）、`当前宿舍每级提供 N 层/个 <资源>`（× **有干员**宿舍
    等级和）、无条件 `<$cc.bd_x> … +M`；`manu_constrLv` 的工程机器人按官方口径
    `min(上限 64, 除通道/电梯外设施等级和)`（真实存档 73 → 64，与官方 `buff.point.bd_malist=64` 吻合）；
    转化规则 `每 N 点 X 转化为 M 点 Y` 链式套用最多 4 轮。真实存档 oracle：池**恰好** `{bd_malist: 64}`
    （其余 42 名在岗干员无产出）；没有内容包时 `workshop_prob_context` 回退读 `rooms.*.buff.point` 存量。
    未覆盖（模块文档偏离清单）：派系/子职业计数（`每有 N 名<$cc.g.X>`）、每个招募位、依赖子资源（小节/梦境/
    记忆碎片）的产出。。
  - **资源点房间投影**（B 第十四切片，同文件）：`write_from_active` 复用 `recompute_char_scales` 已扫的槽位与已解析
    技能，把每名在岗干员的产出写回**持有者所在房间**的 `rooms.<type>.<slot>.buff.point`（官方线格式；同房间多人
    产出累加），换班/休班后随心情档位一起刷新。写盘口径：只处理已有 `buff` 对象的房间（不凭空创建房间 buff）、
    ≤0 标签不创建、不再产出的旧标签归零（沿用 apCost 投影的「0 ≈ 缺失」约定）。真实存档投影 **0 写入**
    （`MANUFACTURE.slot_25.buff.point = {bd_malist:64}` 与官方逐值一致）；把 malist 换到 slot_15 后 slot_25 → 0、
    slot_15 → 64，WAL 重放后保持。。
  - **资源点消费端 → 房间生产系数**（B 第十五切片，`room_speed.rs` 重写）：资源点不再只是展示字段，房间 `buff.speed` /
    `buff.laborSpeed` 改为**由在岗技能 + 全基建资源池 + 宿舍等级**算出：`每 16 点 <$cc.bd_x> +M%` 一类消费技能按池折算
    （`floor(points/step)×M%`，无上限），`每间宿舍每级 +2%` 按**全宿舍等级和**（含空宿舍）；制造站同时统计
    `manu_prod_spd*`（通用生产力）与 `manu_formula_spd*`（配方类型生产力）两族——真实存档 slot_25 的 0.78 =
    0.30 + 0.25 + 工程机器人 64/16×5% + 基础 0.03，漏掉配方族只能得 0.23。真实存档投影 **0 写入**：制造 slot_15/slot_25、
    贸易 slot_14/slot_24、发电 slot_7/16/26、人力 slot_23、训练 slot_13 共 9 间逐值复现官方值；slot_5（设施数量类）
    与 slot_6（赤金生产线计数）在此片仍整间透传（分别由第十六、十七切片补齐）；会客室口径不同（官方 0）不投影。把 malist 撤下后 slot_25 speed 0.78 → **0.58**
    且房间 `buff.point.bd_malist` 同时归零；把空宿舍降级到 L1 → slot_24 0.78 → **0.70**；WAL 重放后二者保持。
    ~24µs、speed 写入 ~25µs）。
  - **贸易站赤金生产线 → 房间生产系数**（B 第十六切片，`room_speed.rs`）：`trade_ord_spd&gold` / `trade_ord_line_gold` 一类
    「每有 N 条赤金生产线 +M%」按**产线数**折算，产线数 = 制造站里 `formulaId` 对应配方 `BuffType == "M_GOLD"` 的房间数
    （真实存档 3 间）+ `trade_ord_line_durin` 提供者按**杜林族在岗人数**（名单从 `gamedata_const.TermDescriptionDict`
    的 `cc.tag.durin` 描述解析，非 GroupId/Tag）折算，每名 1 条、上限 4。真实存档 slot_6 官方 0.48 = 冰酿 4×5% +
    图耶 5%+15% + 绮良 5% + 基础 3%，本模块独立算出同一值（投影 **0 写入**）；绮良自身「额外提供 2 条」**不反馈**进计数
    （否则会算成 0.55/0.58，与官方矛盾）。把 slot_25 配方改成非赤金（keep formula 1）→ 产线 3 → slot_6 **0.28**；
    撤下唯一在岗杜林族（至简 inst 198）→ 同样 **0.28**；WAL 重放后保持。
    3 分片测试；mood 稳态 **0.335–0.388 ms/op**（无主测回归）。
  - **设施数量类技能与归零标记 → `buff.sSpeed` / `buff.flag.ignoreGlobalSpeed`**（B 第十七切片，`room_speed.rs`）：
    `manu_prod_spd&power` / `&manu` / `&trade` 这些「每个发电站 / 每名站内干员 / 每个贸易站 +M%」按**设施数量**折算
    （`floor(设施数 / 步长) × M%`；发电站/贸易站按全基建房间数、`&manu` 按当前房间在岗人数）。官方把这一族单独放进
    `buff.sSpeed`（真实存档 slot_5 = weedy 0.45 + zumama 0.15 + pasngr 0.15 = **0.75**），房间 `speed` 仍包含它
    （0.78 = 0.75 + 基础 0.03）。归零技能（「当前制造站内其他干员提供的生产力全部归零（不包含根据设施数量提供加成的
    生产力）」）只抹掉**非持有者的普通生产力**，设施数量类保留，并把 `flag.ignoreGlobalSpeed` 置 1（技能撤离后归零）。
    真实存档投影 **0 写入**（slot_5 的 speed/sSpeed/flag 逐值一致）；换成三名普通 +25% 干员后 sSpeed 0.75→**0**、
    flag 1→**0** 而 speed 仍 0.78；weedy + 两名 +25% 干员 → speed **0.48**（0.03+0.45）、sSpeed 0.45；拆掉一间发电站 →
    speed **0.53**、sSpeed 0.50；WAL 重放后保持一致。。
  - **宿舍门槛成本与 `cost2` 两段回归**（B 第十八切片，`workshop_synth.rs`）：`workshop_formula_cost2` 的
    「副产物概率 + 心情消耗为 N 以上的配方 -X」本来就能被通用解析器拆成概率段（`extra_outcome_multiplier`）与
    成本段（`parse_cost_rule` 的 delta 分支），但此前没有测试同时锁定两段，文档里还挂着「攻击型条件未实现」；
    本切片补 `cost2_combines_probability_and_threshold_cost` 固化（blemsh E2 + formula 12 → 1,440,000 且概率 1.4；
    ju E2 → 2,160,000 且 1.8）。真正新增的是 `workshop_formula_cost&dorm`（ironmn「宿舍内每有 10 名心情 12 以下的
    干员时，心情消耗为 4 的配方心情消耗全部 -1」）：此前与参考实现一样对含「宿舍内每有」的成本描述整条 `continue`，
    现在由 `dorm_cost_condition` 解析（门槛 N、步长 M），只有 `ctx.dorm_low_mood(N) >= M` 才让规则参与求值。
    成本计算拆出 `effective_ap_cost_with(buffs, formula, ctx)`（旧 `effective_ap_cost` 用默认上下文委托，两参调用不变）；
    `plan_workshop_synthesis` 把 `prob_ctx` 提前构造一次、成本与概率共用（顺带去掉重复构造）。实测 ironmn +
    formula 15（4 点、W_EVOLVE）在 9 名 10 点心情宿舍下不变（1,440,000）、10 名 → 1,080,000、10 名 14 点心情 → 不变。。
  - **宿舍恢复的资源点倍率**（B 第十九切片，`mood.rs`）：`dorm_rec_all&bd`（cello）「该宿舍内所有干员的心情
    每小时恢复 +0.2，每有 5 点无声共鸣，该宿舍内所有干员的心情每小时恢复额外 +0.01（同种效果取最高）」
    此前只吃到 +0.2 基础值，`每有 N 点` 一项被忽略。新增 `dorm_resource_point_rate` 解析「每 … 点 <$cc.bd_x>
    … 额外 +Y」子句（步长取「每…」子句里的数字，避开开头 +0.2 基础值），按 `floor(池/步长) × Y` 并入该宿舍的
    房间级加成——既进 changeScale，也进官方线格式投影 `buff.apCost.all`（同房间取最高）。资源池用本端**全基建**
    口径（产出持有者常不在同一宿舍），参考实现用房间局部池，偏离记录在模块文档。实测：真实存档
    `slot_9`（orchid 32 + 121）基线 405；把 cello（inst 256）站进 `slot_9` → 宿舍 13 人、13 点无声共鸣 →
    `floor(13/5)×0.01 = 0.02` 加 +0.2 基础 = **+22**（405 → 427）；撤下 cello 回到 405；真实存档重算仍 **0 写入**。
  - **中枢派系资源点产出**（B 第二十切片，`resource_points.rs`）：`control_mp_bd*` 一族
    「控制中枢内每有 N 名<派系>干员，则 <资源> +M」此前被「名<$cc.」守卫整条跳过。新增
    `control_factions`（术语 → 中枢内命中人数，按 `gamedata_const.TermDescriptionDict` 名单名字匹配，
    `ResourcePointCtx` 加字段、池/投影入口多一个 `package` 参数）与产出分支 `M × floor(人数/N)`；
    步长 N 既可能是富文本标签也可能是纯数字（官方中枢技能写纯数字，用 `step_after_phrase` 兼容）。
    名单只在成员技能真的含该句式时才解析，常态零成本。实测：灰烬（P2，技能激活）+ 战车（P1，技能未激活但
    占派系人数）站进 `slot_34` → `bd_ash = 2` 并投影到 `CONTROL.slot_34.buff.point`；只留战车 → 归零；
    火龙S黑角（L1P0 即生效）→ `bd_felyne = 2`。。
- **尚未实现**（记录在模块文档偏离清单）：资源点（人间烟火）概率倍率、宿舍计数型技能
  （`dorm_rec_all&profession`/&tired 的额外档位）、`control_mp_*` 资源点的阈值类条件
  （若/小于/指定干员入驻）与 `&tag` 逐目标阵营口径、中枢 `point`/`roomCnt`/`notOwned` 子字段。中枢
  `hire.spUp{base,up}`/`sSpeed`/`roomSpeed` 判定不做：客户端反编译树全树搜 spUp/roomSpeed/speedUp 零命中。

## 模块 #1：/user/useItem（M0）

    target/release/dtnext.exe --listen 127.0.0.1:19100 --frozen-time 1700000000         --seed-save D:/develop/DoctorateTs/data/user/databases/1.json         --package data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793

    curl -X POST -H 'Content-Type: application/json' -H 'uid: 1' -H 'secret: 1'         --data '{"itemId":"30011","count":3}' http://127.0.0.1:19100/user/useItem
    # => {"items":[],"playerDataDelta":{"modified":{"inventory":{"30011":725}},"deleted":{}}}

- 链路：鉴权 → 分片线程 → dtnext-rules（`item_table` 查类型/礼包/理智配置）→ 余额校验 + 扣减 + 发放
  → 脏路径 delta → 全量响应缓存按版本失效。
- 语义对齐旧实现：余额来源三选一（status 字段 / `inventory[id]` / `consumable[id][instId].count`）、
  礼包 `ItemPackInfos.content` 按"份数 × count"发放、AP_SUPPLY 按 `apSupplies.ap` 折算 AP_GAMEPLAY（缺配置 fail-closed）。
- 错误码：余额不足/未知物品/数量非正 → 400 `{"status":1,"msg":…,"code":"BAD_REQUEST"}`；缺 uid/secret → 401。
- 实测（真实存档，inventory 3003 约 2,100）：1 连接 7,219 rps / p50 96µs；8 连接 22,553 rps / p50 227µs；
  响应体 84B（路径级 delta）。细节见 docs/perf/2026-11-03-m0-baseline.md。

## 契约生成（contract-gen，M0）

    # 重新生成端点契约表（crates/dtnext-contract/src/generated.rs）
    pwsh scripts/contract.ps1

    # 校验生成文件是否最新（CI/提交前）
    pwsh scripts/contract.ps1 -Check

    # 打印客户端服务码面的按域覆盖率（写行前先看还差多少）
    pwsh scripts/contract.ps1 -Report

    # 重新生成客户端类型映射（需要反编译树；用 -Reference 或 $env:ARKNIGHTS_REF 指定）
    pwsh scripts/type-map.ps1

    # 校验类型映射是否最新（需要反编译树）
    pwsh scripts/type-map.ps1 -Check

- 清单：contracts/endpoints.json（service/path/method/request/response/envelope/priority/state/source/body/surface）；
  客户端路径面：contracts/service-codes.json（348 个全局 ServiceCode）。
- 生成器：tools/contract-gen（确定性输出、按 path 排序、重复端点报错、service 前导斜杠归一化）。
- 契约 crate：crates/dtnext-contract（Endpoint 静态表 + find_by_path 二分 + find_by_service + implemented()）。
- **请求体解析生成（B 第一步）**：清单里每个端点可带 `body` 段——`mode` 决定宽松度（`lenient` 任何 body 都不报错，
  `nullable-object` 空体/null 用默认值，`optional-object` 空体合法如官方"自动换班"，`strict-object` 必须有对象体），
  `fields` 描述 Rust 字段名、JSON 线名 + 兼容别名（`roomSlotId|slotId`、`charInstIdList|charInstIds|list`）、
  类型（string / string-or-number / i64 / i64-list / string-list）与是否必填。生成器输出
  `dtnext_contract::request::<Xxx>Request { .. }` 与 `parse(&[u8]) -> Result<_, BodyError>`，字段提取/别名/
  数字字符串/缺省/类型校验收敛到手写的 `crates/dtnext-contract/src/body.rs` 运行时；`dtnext-net` 里 5 个手写
  `parse_*` 已删除，400 行为由生成代码 + body mode 决定。当前 5 个请求类型：LoginRequest / UseItemRequest /
  SettleManufactureRequest / AssignCharRequest / BatchChangeWorkCharRequest（13 个契约 crate 测试覆盖别名、
  数字字符串、null 语义、必填缺失与模式声明）。
- **路由与 handler 注册表生成（B 第二步）**：清单里每个实现端点带 `handler`（kebab-case，生成期校验唯一）与 `auth`，
  生成 `Handler` 枚举 + `Endpoint { handler, auth }` + `find_endpoint(method, path)`。`dtnext-net` 的 `handle()`
  不再写死任何 path 字符串：先查契约表拿 endpoint（未实现的 planned 端点按 404），`auth=false` 的端点跳过鉴权，
  再 match 生成的 `Handler` 做业务分发。新增端点 = 清单加一行 + 写一个 handler 分支，路由/鉴权/读 body 都不用动。
- **客户端服务码面与覆盖率（B 第三步）**：contracts/service-codes.json 是从客户端 2.7.71 反编译
  `Torappu.Network.ServiceCode` 抽出的全量 348 个服务码（347 唯一路径、44 域、1 对同路径别名
  `/building/visitBuilding`；原始字面量里的无前导 `/`、尾随空格在归一化时修掉，`raw_path` 保留证据）。
  生成器把路径面锚死：端点表里声明为 client 的路径**必须**出现在服务码面里，否则生成失败（防凭空发明路径；
  server_time 这类不属客户端服务码的端点标 `"surface": "generic"`）。生成 `dtnext_contract::surface`
  ——`ServiceCode { code, path, kind, refs, implemented }` 静态表（348 行）+ `find(path)` + `domain(path)`，
  `implemented` 由端点表覆盖情况回填；`-Report` 打印 44 域各自的 codes/done/pct（当前 account 4/4、
  building 4/64、user 1/23、其余 0）。
- **请求体字段级 fail-closed（B 第五步）**：名字对齐之后把**字段**也对齐。`contracts/type-map.json` 的每条映射
  带客户端类的字段清单（含继承链，如 `BuildingAssignCharRequest { roomSlotId: string, charInstIdList: List<int> }`），
  `contract-gen` 逐字段校验：body 里声明为 client 的字段必须在客户端请求类里找到同名 wire 名，且类型能对上
  （`string`→string/string-or-number、`int`→i64/string-or-number、`List<int>`→i64-list、`List<string>`→string-list，
  其余复杂类型不校验）；客户端类没有的字段必须显式 `"source": "compat"` 并写明理由。
- 实测校验确实会咬人（负例）：把 assignChar 的 `roomSlotId` 改成 `roomSlotIDX` →
  `body field room_slot_id (roomSlotIDX) ... is not a field of client class BuildingAssignCharRequest (client fields: roomSlotId, charInstIdList)`；
  把 settleManufacture 的 `roomSlotIdList` 类型改成 `i64` →
  `... declares i64 but client class BuildingSettleManufactRequest has List<string> roomSlotIdList`，两例都退出码 1。
- `BuildingBatchChangeWorkCharRequest` 在客户端**没有任何字段**（官方换班按钮的空体），所以清单里那两个兼容字段
  标了 `compat`——这条差异现在被数据记录，而不是埋在代码注释里。
- 生成的 `dtnext_contract::types` 增加 `FieldSpec { name, ty }` 与每条的 `request_fields`/`response_fields`；
  `contract.ps1 -Report` 追加类型映射统计（348 路径 / 178 请求+响应 / 161 未匹配 / ground truth 13/13）。
- 当前 24 个端点：server_time 两条（generic）+ login/syncData/syncStatus/syncPushMessage/useItem +
  building-sync/building-settleManufacture/building-assignChar/building-batchChangeWorkChar/building-batchRestChar/
  building-changeManufactureSolution/building-buildRoom/building-upgradeRoom/building-completeUpgradeRoom/
  building-degradeRoom/building-useOnePresetQueue/building-addPresetQueue/building-deletePresetQueue/
  building-editPresetQueue/building-changeBGM/building-setBuildingAssist/building-workshopSynthesis
  均已实现（22 个覆盖到客户端服务码）。
- dtnext-net 的 server_time 路由已改为从契约表取路径与实现状态；tests/smoke 通过。
- **客户端类型映射抽取（B 第四步）**：新增 `tools/type-map-gen`，扫客户端反编译树（Cpp2Il 产物：方法体被抹掉、
  调用点没有字面量，所以只靠路径/类名约定 + 极稀疏的 `BindToResponse<T>("path",…)` 字面量做证据），产出
  `contracts/type-map.json`：348 条路径 → 请求/响应类候选 + 置信档（`exact` / `domain-stripped` / `suffix` /
  `prefix-*`）+ 响应基类推出的 envelope（`PlayerDeltaResponse`→delta、`PlayerInitResponse`→init、无基类→plain）
  + 类字段清单（含继承链）。规模：23,170 个 .cs / 24,518 个类 / 747 个 `*Request` / 686 个 `*Response`；
  348 条路径里 178 条同时拿到请求+响应类、6 条只有请求、3 条只有响应、161 条未匹配；13 条字面量 ground truth
  **13/13 命中**（`/shop/*GoodList` 系列）。
- 该映射直接**修正了手写清单里 5 个凭空发明的类型名**（真实客户端类）：`AssignCharRequest`→
  `BuildingAssignCharRequest`、`SettleManufactureRequest`→`BuildingSettleManufactRequest`（manufacture ~ manufact，
  `prefix-exact` 档才匹配得上）、`BatchChangeWorkCharRequest`→`BuildingBatchChangeWorkCharRequest`、
  `SyncStatusRequest`→`PlayerSyncStatusRequest`、syncData 响应→`SyncDataResponse`（基类 `PlayerInitResponse`）。
- 生成器现在**类型名 fail-closed**：声明为 client 类型的端点，其 request/response 类名与 envelope 必须与
  `contracts/type-map.json` 一致，否则 `contract-gen` 报错；服务端自有类型必须显式标 `"type_source": "internal"`
  （server_time 两条、syncPushMessage）。生成 `dtnext_contract::types`：`TypeMapping { path, request, response,
  response_base, envelope, confidence }` 静态表（348 行）+ `find(path)`；`Endpoint` 新增 `client_surface`/
  `client_types` 两个标记，契约测试据此断言「已实现端点用的是客户端契约类、envelope 与响应基类一致」。
- **手工类型覆盖（B 第六步）**：类型映射是启发式的，总会有类名与路径词序对不上的路径（例如
  `/building/changeManufactureSolution` 4 词路径对 `BuildingChangeManufactRequest` 3 词类名，类名省略了 Solution）。
  新增 `contracts/type-overrides.json`：`{path, request?, response?, evidence}`，evidence **必填**（说明类从哪来、
  为什么启发式匹配不到），生成期校验 path 必须在服务码面里、类必须在扫描到的类清单里；覆盖后该条 confidence 记
  `manual-override`、type-map stats 记 `manual_overrides` 计数（当前 1 条），契约测试断言覆盖条目与字段清单。
  这是 161 条未匹配路径的现实出口：人工核对 + 留证据，而不是放宽启发式。
- **统一错误响应与成功状态码生成（B 第七步）**：`dtnext-net` 里最后两块手写常量也搬进契约——新增
  `contracts/errors.json`（`{ version, errors: [{ code, status, body, note }] }`，body 必须与旧实现**逐字节一致**），
  生成 `dtnext_contract::errors`:
  `ErrorDef { code, status, body }` + `BAD_REQUEST` / `MISSING_SECRET` / `SHARD_UNAVAILABLE` + `ALL` / `find(code)` /
  `body_bytes(def)`；`dtnext-net` 的 `bad_request()` / `unauthorized()` / `service_unavailable()` 全部改为
  `error_response(errors::XXX)`，状态码与 body 都不再是代码里的字面量。
  端点表的 `status` 字段（200 默认 / 202）也进生成物：`Endpoint { status }`，`dtnext-net` 的成功响应统一走
  `shard_reply(result, endpoint.status)`（`202` → `ACCEPTED`，其余 `OK`），原先 `shard_response` / `shard_accepted`
  两个分支合并；目前声明 202 的三个端点：batchChangeWorkChar / completeUpgradeRoom / useOnePresetQueue。
  生成期校验：错误码必须 `UPPER_SNAKE` 且唯一、status 必须 4xx/5xx、body 必须是 JSON 对象；端点 status 只接受
  `200`/`202`。契约测试 `success_status_comes_from_the_manifest`、`error_definitions_match_the_legacy_bodies`
  锁住这三条错误 body 的字节与 202 集合（`contracts/errors.json` 与 `contracts/endpoints.json` 是唯一事实来源）。
- **响应字段抽取修正 + 响应形状一致性（B 第八步）**：把类型映射从「类名对得上」推进到「**响应字段可执行校验**」。
  ① 修了 `type-map-gen` 的字段抽取 bug：Cpp2Il 反编译字段常带初始化器（`public long ts = -1L;`），原实现按
  `public <ty> <name>;` 拆分会把这类字段整条丢掉（`BuildingSyncResponse.ts`、各 `battleStart` 的 `battleId`
  都在此列）。修后 9 条映射补回 9 个字段（`/building/sync` 现在声明 `playerDataDelta`+`ts`），type-map stats
  变为 177 同时命中 / 162 未匹配。② `contract-gen` 新增 fail-closed 校验：已实现的 delta 端点，其客户端响应类
  必须声明 `playerDataDelta`，否则报错点名类与字段清单。③ 新测试 `crates/dtnext-net/tests/response_shape.rs`：
  对 19 个已实现 POST 端点各发一组合法请求，断言 **HTTP 状态码等于端点声明的 status**（200/202）、响应不带 gzip
  （不加 `Accept-Encoding`）、顶层 JSON 键**全部落在客户端响应类声明的字段集合**里，delta 端点必须带
  `playerDataDelta`；客户端有意的两个多余键（syncData 的空 `playerDataDelta`、syncStatus 的 `result:{}`）以
  `EXTRA_KEYS` 显式登记并注明证据；两条 GET server_time 单独测返回 `{status:0,msg:"OK",data:{serverTime,...}}`
  且时间是冻结值。契约测试新增 `response_field_extraction_includes_initializers`（防抽取 bug 回归）与
  `implemented_delta_endpoints_declare_player_data_delta`，contract 35→37。
- **请求体值域校验生成（B 第九步）**：值域约束不再散落在 handler/规则层，而是和类型一起声明在
  `contracts/endpoints.json` 的 `body.fields[].check`（整数 `min`/`max`、字符串 `non_empty`/`len_max`），由
  `contract-gen` 生成到 parse 里：违反约束与类型错误**同层** → 400 `BAD_REQUEST`（body 逐字节一致）。
  运行时新增 `dtnext_contract::body::{require_i64_in, require_i64_in_opt, require_string, require_string_opt}`，
  新错误变体 `BodyError::OutOfRange(field)` / `BadLength(field)`（字符串长度按 `chars().count()`，中文按字算）。
  生成期 fail-closed：`str-or-number` 与列表字段不允许 check、`str` 不允许 min/max、`int` 不允许字符串约束、
  `min > max` 与 `len_max = 0` 直接让生成失败。当前只给两条「参考实现会报错」的字段加约束——
  `/user/useItem.cnt >= 1`、`/building/changeBGM.musicId` 非空且 ≤128 字符；**参考实现 clamp/忽略的字段故意不加**
  （`settleManufacture.supplement`、`changeManufactureSolution.solutionCount`、`upgradeRoom.targetLevel`
  的负数照旧放行交给规则层钳制），契约测试 `value_checks_run_inside_generated_parsers` 同时锁住两侧行为；
  `crates/dtnext-net/tests/body_checks_http.rs` 验证 HTTP 层 400、鉴权优先于解析、128 字符通过长度检查后落到业务
  错误（`BGM_UNKNOWN`）。
- **响应体编码器生成（B 第十步）**：响应信封也不再手写——`contracts/endpoints.json` 的 `response_layout.fields`
  声明顶层字段顺序与种类（`i64` / `bool` / `json`（调用方给已序列化片段）/ `delta`（brace-less 增量，
  运行时装 `{...}`）），`contract-gen` 生成 `dtnext_contract::response::<handler>_body(...) -> Vec<u8>`（当前 19 个
  端点），花括号/逗号/字段顺序全由运行时 `encode::body` 统一拼。生成期 fail-closed：
  - 只有已实现端点可声明 layout；字段名去重、种类合法、**必须且只能有一个 delta 字段**；
  - 声明为 client 的字段必须能在客户端响应类里找到，且种类相容（`i64` ↔ long/int/short/…、
    `bool` ↔ bool、`delta` ↔ `PlayerDataDelta`）；客户端类没析出字段的端点（`syncPushMessage`）跳过该项检查；
  - `syncStatus` 的 `result:{}` 是客户端响应类里没有的兼容字段（抓包实测），显式标 `"source": "compat"`；
  - `syncData`（需要 `user` 整段拼接）与 login / server_time 仍手写，作为剩余两个信封例外记录在案。
  `dtnext-shard` 的 19 个响应构造全部改为调用生成函数（`take_delta_part()` 给出 brace-less 增量），
  空增量用 `encode::EMPTY_DELTA`，字节与旧实现逐字节一致（契约测试
  `generated_response_bodies_match_the_legacy_wire_bytes` + 全部冒烟/byte 断言复核）。
- **业务 result 码与动态错误模板（B 第十一步）**：契约最后两类手写响应也搬进清单。
  - 新增 `contracts/results.json`（`{ version, results: [{ code, result, body, note }] }`）：业务 result 码是
    **HTTP 200 + 固定 `{"result":N}`** 响应体（客户端按 `result` 分支，不是传输层错误）。首个条目
    `LOGIN_INVALID_TOKEN`（result 3）由 `dtnext_contract::results::body_bytes` 供 login 失败分支使用。
  - `contracts/errors.json` 支持**动态文案模板**：body 里允许一个 `{msg}` 占位符，生成
    `body_with_msg(def, msg)`（`encode::fill_template` 做 JSON 转义后填入）。新增 4 条：
    `INTERNAL_SERVER_ERROR`（500 `{"status":500,"msg":"…"}`）、`SHARD_ERROR`（503 同形）、
    `RULE_BAD_REQUEST`（400 `{"status":1,"msg":"…","code":"BAD_REQUEST"}`）、`RULE_INTERNAL_ERROR`
    （500 同形）；`wire_code` 让生成标识与线上 code 分离（规则层错误生成名是 `RULE_*`，线上仍是 `BAD_REQUEST`/
    `INTERNAL_ERROR`）。
  - `dtnext-shard` 的 `ShardError::{unavailable,internal}` 与 `From<RuleError>` 全部改走模板；
    `dtnext-rules` 里手写的 `RuleError::to_body`（serde_json 拼 body）已删除——规则层只给文案，不再知道信封形状。
  - 校验：模板必须恰好一个 `{msg}`、填入样例后是含 `msg` 的 JSON 对象、body 里的 `code` 必须等于 `wire_code`；
    results body 必须是 JSON 对象、`result` 与声明值一致、标识唯一。字节由契约测试
    `dynamic_error_templates_match_the_legacy_bodies` / `business_results_match_the_legacy_bodies` 锁定。

## 数据查询（dtnext-data）

    cargo run -p dtnext-data --example probe -- data/pkg/<content_hash> character_table Characters char_002_amiya

输出：package content_hash / tables=63 / indexes 字段列表 / record_offset + 记录头部字节；未命中返回 <miss>。

另外两个专用探针（实现 building 切片时用来核对内容包数值，参数省略时用默认内容包）：

    cargo run -p dtnext-data --example record_probe    # building_data 根记录标量 + 房间相位/解锁条件类结构
    cargo run -p dtnext-data --example formula_probe   # building_data.Rooms[roomType].Phases[0] 的电量/建造成本/解锁条件 id

## M0 验收（进行中）

- [x] Rust workspace 可构建（debug）
- [x] GET /general/v1/server_time 与 GET /auth/general/v1/server_time 响应逐字节对齐旧实现
- [x] ~~单元/集成测试~~（已按用户要求全量移除，不再维护）
- [x] 轻请求压测器
- [x] 轻请求基线：83,488 rps / p99 1.52ms / 冷启动 57ms（本机回环，见 docs/perf/2026-11-03-m0-baseline.md）
- [x] data-package：官方 .dat → UnityFS → TextAsset → 内容包（63/63：56 FBO + 7 AES-JSON），verify 通过
- [x] 内容包校验（manifest + sha256 + FlatBuffer 结构）
- [x] 主键索引 sidecar（schema 驱动，54 表 / 258 容器 / 102,671 键）
- [x] dtnext-data：mmap 内容包 + 索引二分查找（probe 验证）
- [x] contract-gen 骨架（8 端点、生成器 + 契约 crate + 接入 net）
- [x] 契约：统一错误响应与成功状态码生成（contracts/errors.json 9 条错误定义，含 4 条 `{msg}` 动态模板；`wire_code` 分离；端点 status 200/202；23 端点 / 21 覆盖服务码）
- [x] 契约：响应字段抽取修正 + 响应形状一致性（type-map 字段含初始化器，stats 177 命中 / 162 未匹配；
  delta 端点必须声明 playerDataDelta；net response_shape 覆盖 19 个 POST 端点 + 2 个 GET server_time）
- [x] 契约：请求体值域校验生成（`body.fields[].check` → 生成 parse 内校验；OutOfRange/BadLength → 400；
  useItem cnt≥1、changeBGM musicId 非空≤128；参考 clamp 字段保持放行）
- [x] 契约：响应体编码器生成（19 个端点 `response_layout` → `response::<handler>_body`；delta/i64/bool/json
  四种字段；客户端响应类字段与种类 fail-closed；shard 全部改调生成函数，字节与旧实现一致）
- [x] 契约：业务 result 码与动态错误模板（`contracts/results.json` 1 条业务 result；`errors.json` 4 条动态模板；
  shard 的 503/500 与规则层 400/500 动态错误改走生成模板；`RuleError::to_body` 删除；字节与旧实现一致）
- [x] login / syncData 全量路径（dtnext-state 桥接导入旧存档；release 4.1-4.8ms / 1.32MB）
- [x] syncStatus / syncPushMessage（空增量 + ts / now-next 时间窗）
- [x] syncData identity/gzip 字节缓存：identity 缓存命中 ~1.5ms；gzip 215,770B（16.3%）命中 ~0.6-1.1ms
- [x] 分片运行时（每分片线程独占状态；请求/回执通道；追加日志骨架 DT L1）
- [x] 分区状态 + 脏路径 delta（delta 从"整分区"改"脏路径"，useItem 响应 7,940B → 84B）
- [x] 模块 #1 `/user/useItem`（表查询 → 校验 → 扣减/发放 → delta → 缓存失效；错误码 400/401 已覆盖）
- [x] 模块 #2 `/building/sync` 第一切片（完整 building + 强制 event + 时间线 tick + 缓存）
- [x] 模块 #2 第二切片：制造站生产累计（processPoint/remain/output + 配方表；只累计不结算）
- [x] 分片日志恢复（WAL 重放 + 快照 + 冷存储；kill -9 后状态可恢复，见 M1）
- [x] 类型化状态（惰性分区 + 槽树 + 直接字节编码，替换 serde_json Value；见 M1 节与 docs/perf）

## M1 验收（三门槛已达成）

- [x] 分片多玩家：uid 哈希路由 + 按需加载 + LRU 上限（隔离性曾由已移除的测试/smoke 覆盖）
- [x] dev 鉴权模式（token 即 uid；single 保持旧行为）
- [x] 分片日志升级 DTL2（uid / WAL 意图 / crc32 帧）
- [x] HTTP keep-alive 修复（所有 POST 先耗尽 body）
- [x] ~~smoke-multi.ps1~~（脚本已移除）
- [x] 日志重放 + 快照（kill -9 恢复 ≤ 1s）：实测恢复 **316-372ms**（含进程启动），
  alice/bob 状态与 pushFlags 与 kill 前一致；耗时明细见下
- [x] 类型化状态（惰性分区槽模型：未改分区零拷贝共享、改过的分区类型化编码；生成式结构体留后续，见上节）
- [x] M1 三门槛：500 活跃玩家 / syncData 缓存命中 p99 ≤ 20ms / kill -9 恢复 ≤ 1s
  （实测 50,662 rps mixed、syncData gzip p99 3.47ms、恢复 353ms；见 docs/perf/2026-11-04-m1-load-500.md）
- [x] 之后转 M2：`/building/sync` 等高频端点（已开工，见下）

## M2 验收（进行中）

- [x] 契约：building-sync + building-settleManufacture + building-assignChar + building-batchChangeWorkChar +
  building-changeManufactureSolution + building-buildRoom + building-upgradeRoom + building-completeUpgradeRoom +
  building-degradeRoom + building-batchRestChar + building-useOnePresetQueue +
  building-addPresetQueue/deletePresetQueue/editPresetQueue/building-changeBGM/building-setBuildingAssist implemented
  （contract-gen 重新生成，23 端点 / 21 覆盖服务码 / 5 错误定义）
- [x] `/building/sync` 第一切片：完整 building + 强制 `event.building` + 时间线 tick + (ts, version) 缓存
- [x] 第二切片：制造站生产累计（`building_data.ManufactFormulas` 14 条；processPoint/remain/output + lastUpdateTime + 重算倒计时）
- [x] 第三切片：`/building/settleManufacture`（产出入包、扣材料/金币、部分结算、免费配方 supplement 补货、WAL 重放）
- [x] 第四切片：被动结算（充能恢复 / 心情 AP / 信赖 favor；building_data 根记录常数；11 个单测 + 4 个分片测试）
- [x] 第五切片：`/building/assignChar`（容量校验、训练锁、TRAINING trainer/trainee 同步、幂等、WAL 重放；8 单测 + 5 分片 + 4 HTTP 测试）
- [x] 第六切片：`/building/batchChangeWorkChar`（空体全局自动换班按平均心情比例选预设队列、显式跨房间清位、训练/涣散组排除、
  202 + delta、WAL 重放；7 单测 + 5 分片 + 4 HTTP 测试）
- [x] 第七切片：`/building/changeManufactureSolution`（先结算旧配方已产出再切目标配方、未知房间/配方 no-op、
  solutionCount 钳制 [0,99]、200 + change/delta、WAL 重放；6 单测 + 4 分片 + 4 HTTP + 2 契约测试；类型映射手工覆盖通道）
- [x] 第八切片：`/building/buildRoom`（成本/解锁/电力三重校验、建造计时、maxLevelReached、房间对象补齐、
  200 + 空 delta 的业务拒绝、WAL 重放；8 单测 + 5 分片 + 4 HTTP + 1 契约测试）
- [x] 第九切片：`/building/upgradeRoom` + `/building/completeUpgradeRoom`（202）+ `/building/degradeRoom`（升级/完成/降级，
  解锁位标志计数语义修正、event 边界刷新、canLevelDown 保护、200/202 + delta、WAL 重放；
  10 单测 + 5 分片 + 5 HTTP + 2 契约测试；completeUpgradeRoom 类型映射手工覆盖）
- [x] 第十切片：`/building/batchRestChar`（显式清岗 + 自动宿舍补位/满心情让位、200 + delta、真实存档空体 no-op、WAL 重放；
  7 单测 + 5 分片 + 4 HTTP + 2 契约测试；batchRestChar 类型映射手工覆盖）
- [x] 第十一切片：`/building/useOnePresetQueue`（挑平均心情比例最高的预设组并应用、训练位/涣散组排除、202 + delta、
  目标房间整体替换 + 其它房间清位、真实存档 slot_34 重排 / slot_36 空 delta、WAL 重放；4 单测 + 4 分片 + 4 HTTP + 2 契约测试）
- [x] 第十二切片：`/building/addPresetQueue` + `/deletePresetQueue` + `/editPresetQueue`（追加当前排班/按下标删改、
  越界与缺 queue no-op、同值不标脏、官方线格式无名称/锁定、200 + delta、WAL op=14/15/16；
  7 单测 + 5 分片 + 4 HTTP + 1 契约测试）
- [x] 第十三切片（B：规则引擎）：心情档位 changeScale 重算（building_data.Chars/Buffs 技能行 + 位标志房间类型 +
  宿舍基础/控制中枢加成 + 头数减免 + 技能消耗同组最高档 + 涣散失效），接入 4 个房间交互端点；
  真实存档 312 条目 / 43 名在岗干员 **changed = 0** 逐值复现；稳态 0.156ms/次。
- [x] 第十四切片（B：规则引擎）：宿舍技能作用域（all/self/single/shared 分发、单体目标选心情最低者、
  均分给心情未满成员、宿舍内涣散技能仍生效）+ 宿舍线格式投影 `buff.apCost.all/single`
  （真实存档 4 宿舍 all=5、single={null,0} 复现）。
- [x] 第十五切片（B：规则引擎）：控制中枢线格式投影（`global.apCost` / 逐干员 `apCost` /
  其他设施 `manufacture·trading·meeting·hire·power.apCost` / `dormitory.recover`；
  `control_mp_cost` 家族 + `&faction` 派系计数 + 同组取最高 + max↔sum 语义 + 魔王/部分设施加成；
  真实存档 25/75/10/5 复现、changeScale 不受影响）。
- [x] 第十六切片（B：规则引擎）：控制中枢生产系数投影（`manufacture.speed` / `trading.speed` /
  `meeting.speedUp` / `training.speed`，小数比例；`control_prod/tra/meeting/train` 前缀映射 +
  同种取最高后求和 + token/房间派系计数/基建派系计数（含上限）条件；真实存档全 0、合成用例
  0.02/0.07/0.25/0.05 与 0.03/0.10）。
- [x] 第十七切片（B：规则引擎）：宿舍「患难之交」（`dorm_exchangeAp`，assignChar 换班后与前一位互换
  `ap`，WAL 重放保持）+ `dorm_recExcludeOther` 独占口径（自身 +N/时、屏蔽其他来源，档位 200）。
  goldFree / cost·costRe·costForce·costDevide / recovery；中性结构与官方逐字段对齐，真实存档 0 写入；
  随换班刷新、WAL 重放保持）。
- [x] 第十九切片（B：规则引擎）：宿舍条件/计数型技能（`&profession` 子职业计数 / `&group` 阵营术语计数 /
  `&tired` 心情阈值逐成员 / `&unfull` 未满人数 / `&lv` 宿舍等级 / `dorm_powToRecAll` 发电站数，均带
  「最多生效 N 名」上限、同组取最高；真实存档 oracle 仍 changed=0）。
- [x] 第二十切片（B：规则引擎）：房间心情消耗修正投影 `rooms.<type>.<slot>.buff.apCost.self`
  （点/小时 × 100 的消耗减少量；制造/贸易/人力/发电/会客；aroma -25、midn 等 +25、therex +52 逐值复现，
  真实存档重算 0 写入；换班迁移写 0 清理旧条目、涣散归零）。
- [x] 第二十一切片（M2：基建设置）：`/building/changeBGM` + `/building/setBuildingAssist`（200 + delta 无 ts；
  changeBGM 用内容包 MusicData.MusicDatas 做权威校验、未知/缺包 fail-closed 400 BGM_UNKNOWN；
  assist 校验 troop.chars 实例、同干员跨位迁移、-1 清位、越界 no-op 400 CHAR_INST_NOT_FOUND；
  业务错误码进契约 errors.json。
- [x] 第二十二切片（B：规则引擎）：房间生产系数投影 `rooms.<room>.<slot>.buff.speed`（POWER 是
  `buff.laborSpeed`）= 在岗干员 `*_spd` 技能（同组取最高）之和 + 基础系数（制造/贸易 +0.03、发电/人力/训练
  +0.05，官方存档 7 个房间实例反推）；真实存档重算 **0 写入**（identity 仍 193,017B）；计数型技能与
  `sSpeed`/`ignoreGlobalSpeed` 特殊分流房间、会客室线索速度整间跳过保留官方值；涣散/换人/换班热路径
  即时生效、WAL 重放保持）。
- [x] 第二十三切片（B：规则引擎）：加工站合成 `/building/workshopSynthesis`（`building_data.WorkshopFormulas` 68 条；
  解锁 = 房间类型位标志 + 曾达等级 + 房间数 + 主线星数，满配存档只有 63–68 未解锁；心情/龙门币成本按 WORKSHOP 技能
  描述修正（`恒定为 N` 覆盖、`±X` 等值/阈值档、`除以 D`、`减免龙门币消耗`），同组取更高档且 absolute 优先；
  合成确定性命中「材料 → 手续费 → 干员心情」依次钳制、无干员/涣散不扣心情；200 identity 无 ts，
  `{results:{type:3,id,count:次数}}`，不可承担/未解锁 → `results:null` + 空 delta；真实存档 formula1 ×3
  （3112 1948→1942、3131 0→3、gold −2400）、×1 第二单、formula12/68 no-op 全部复现。
- [x] 第二十四切片（B：规则引擎）：加工站合成副产物 + `ws_bonus` 蓄力 + 心情恢复计数（`ExtraOutcomeRate` ×
  技能倍率逐次判定、命中按 `ExtraOutcomeGroup` 权重抽、`WorkshopBonus` 满格后下一次必出并清零、
  `workshop_formula_recovery` 每 N 次无副产品回补配方心情并写 `statistic.noAddition`；
  种子 = FNV-1a(uid, seq, ts, formulaId, times) ⇒ 实时与 WAL 重放逐字一致；真实存档空加工站概率锁定 0、
  identity 仍 193,017B）。
- [x] 第二十五切片（B：规则引擎）：加工站指定副产物 `workshop_formula_drop`（「产出 T{d} 品质的副产品时必定为 X」，
  `Targets` 过滤配方类型，命中后按 rarity 档位把池物品替换成名称对应的 itemId、名称缺失保留原产物、不消耗随机数；
  真实内容包 4 条持有者与替换物；真实存档 oracle 池物品不变）。
  保持基线、替换物 30033 增加、drop 后 WAL 重放背包/金币/心情一致）
- [x] 第二十六切片（B：规则引擎）：合成概率条件项（宿舍心情阈值从描述解析 4/20/12 三档、`workshop_formula_frost`
  的资源点加成读官方存档 `rooms.*.buff.point` 全基建求和、`workshop_proc_probability&ext` 的具名干员条件经
  `CharNameIndex` 比对宿舍在岗；`WorkshopProbContext` 一次扫描供三条技能复用；实测 1.10/1.15/1.80/1.60）。
- [x] 第二十七切片（B：规则引擎）：资源点生产端（新 `resource_points` 模块——宿舍人数/自身心情档位/宿舍等级/
  工程机器人 `min(64, 设施等级和)`/无条件产出 + `每 N 点 X 转化为 M 点 Y` 转化链；池由**在岗干员技能产出**汇总，
  `workshop_prob_context` 接入，无内容包时回退读房间 `buff.point` 存量；真实存档池恰好 `{bd_malist: 64}`）。
- [x] 第二十八切片（B：规则引擎）：资源点房间投影（`write_from_active` 复用心情重算的槽位/技能扫描，把在岗干员
  产出写回持有者房间 `rooms.*.buff.point`；只处理已有 buff 的房间、≤0 不创建、旧标签归零；真实存档 0 写入，
  malist 换房后 slot_25→0 / slot_15→64，WAL 重放保持；mood 稳态 0.323 ms/次）。
- [x] 第二十九切片（B：规则引擎）：资源点消费端 → 房间生产系数（`manu_prod_spd`/`manu_formula_spd` 双族、
  `每 N 点 bd_x +M%` 按池折算、`每间宿舍每级 +2%` 按全宿舍等级和；真实存档 9 间 0 写入，撤下机器人持有者
  slot_25 0.78→0.58、空宿舍降级 slot_24 0.78→0.70，WAL 重放保持；`sSpeed`/赤金生产线/会客室仍透传）。
- [x] 第三十切片（B：规则引擎）：贸易站赤金生产线（`trade_ord_spd&gold` / `trade_ord_line_*` 按 M_GOLD 制造站数与
  杜林族在岗人数折算；真实存档 slot_6 0.48 四分解逐值复现、0 写入，改配方/撤下杜林族 → 0.28，WAL 重放保持）。
- [x] 第三十一切片（B：规则引擎）：设施数量类技能 → `buff.sSpeed` + 归零技能 `flag.ignoreGlobalSpeed`
  （`manu_prod_spd&power`/`&manu`/`&trade` 按设施数折算、sSpeed 单列、归零只抹普通生产力；真实存档 slot_5
  0.78/0.75/1 逐值复现 0 写入，换普通干员 → sSpeed 0、flag 0，weedy+2 名 +25% → 0.48/0.45，拆发电站 → 0.53/0.50，
  WAL 重放保持）。
- [x] 第三十二切片（B：规则引擎）：加工站 `workshop_formula_cost2` 阈值心情成本 + `workshop_formula_cost&dorm`
  宿舍心情门槛成本（cost2 概率段与「N 以上 -X」同技能求值：blemsh 1.4×/-4、ju 1.8×/-2；cost&dorm 按宿舍内
  心情低于阈值的在岗人数过步长门槛：ironmn 9 名 10 点心情不变、10 名 → 4 点档 -1、14 点心情不计；
  `effective_ap_cost_with` 暴露上下文、`plan_workshop_synthesis` 复用同一 `prob_ctx`）。
- [x] 第三十四切片（B：规则引擎）：中枢派系资源点产出（`control_mp_bd*` 的「控制中枢内每有 N 名<派系>
  干员则 +M」按术语表名单统计中枢在岗人数、`M × floor(人数/N)`；步长兼容纯数字；灰烬+战车 → bd_ash 2 并投影，
  战车单独 → 0，火龙S黑角 → bd_felyne 2）。
- [x] 第三十五切片（M2：无人机购买）：`/building/buyLabor`（`buyCount = buyCount ?? costAp×ratio`，中枢 ≥4 级走理智
  `ceil(buyCount/ratio)`、否则源石 1:10；`labor.value` 封顶 maxValue 且溢出照扣费；非法/余额不足 200 空 delta；
  真实存档 `{"costAp":10}` → `status.ap` 853→843、满仓 labor 不重写；WAL OP_BUY_LABOR=20，重放幂等；
  契约生成 `buy_labor_body`，服务码覆盖 22→23）
- [x] 第三十七切片（M2：贸易站订单链路）：`/building/settleSale`（202）+ `/building/deliveryOrder` +
  `/building/deliveryBatchOrder` + `/building/accelerateOrder`（202）；`accrue_trading` 按 `elapsed × (1 + buff.speed)`
  推进 `processPoint`、越 `maxPoint` 生成订单到站级上限（6/8/10）；贵金属订单按站级分布确定性抽条数、
  `3003×count → 4001×count×500`、`maxPoint` 改写 8640/12600/16560；`O_DIAMOND` → `3141×2 → 4003×20`；
  真实存档 `/building/sync` 把三间 9/9/8 单推到 10/10/10，settleSale 清空付金币、deliveryOrder 10→9、
  deliveryBatchOrder 交付 9 单、accelerateOrder cost 3 → labor 225→222；WAL OP_SETTLE_SALE=23 / OP_DELIVERY_ORDER=24 /
  OP_DELIVERY_BATCH_ORDER=25 / OP_ACCELERATE_ORDER=26 重放逐字一致；服务码覆盖 25→29）
- [x] 第三十六切片（M2：宿舍指派/清空）：`/building/setPrivateDormOwner` 与 `/building/cleanRoomSlot`（`rooms.PRIVATE`
  主人迁移三向同步：房间 owners + 新/旧主人 privateRooms，`charInstId`/`charInsId` 双拼写兼容；清空宿舍把 charInstIds
  全置 -1 并重算 changeScale；未知槽位/缺 id 一律 200 空 delta；真实存档 slot_47 1→81、slot_28 清空后 char27
  changeScale 405→0；WAL OP_SET_PRIVATE_DORM_OWNER=21 / OP_CLEAN_ROOM_SLOT=22 重放幂等；服务码覆盖 23→25）；
  8 rules + 5 分片 + 6 HTTP 测试
- [x] 第三十三切片（B：规则引擎）：宿舍恢复的资源点倍率（`dorm_rec_all&bd` 的「每有 N 点无声共鸣…额外 +Y」
  按全基建池 `floor(池/步长)×Y` 并入房间级加成，进 changeScale 与投影 `all`；cello 站入 `slot_9` → 13 点
  无声共鸣 → 405→427、撤下回 405，真实存档 0 写入）。
- [x] 第三十九切片（M2：基建编辑/干员互动）：11 个端点 —— 信赖 `gainIntimacy`/`gainAllIntimacy`/`gainAssistIntimacy`/
  `confirmPrivateDormIntimacy`（+12 每日，chars 与 charGroup 同步，confirm 抬到 MaxFavor 25570）、助战
  `getAssistReport`/`getThumbnailUrl`、`upgradeDiyLevel`（只刷 event.building）、贸易站 `changeStrategy`/
  `changeSaleSolution`/`deleteOrder`（并且 `accrue_trading` 不再重写 stockLimit）、家具 `workshopDecomposition`
  （产物缺省 30012×2）；WAL OP_GAIN_INTIMACY=28 … OP_WORKSHOP_DECOMPOSITION=36，服务码覆盖 40→51
  （building 35→46）；真实存档逐端点验证 + 重启重放一致
- [x] 第四十切片（M2：自定义方案/预设队列/家具锁定/无人机加速）：5 个端点 —— 方案读写
  `changeDiySolution`（200，slot_36 会客室只写方案不重算 comfort，其余槽位按家具表重算 comfort）/ `saveDiyPresetSolution`
  （key = name ?? String(solutionId)，未知家具 no-op，坐标只留 x/y）、预设队列 `changePresetName` / `editLockQueue`
  （lockPos → 宿舍 `lockQueue`，旧形态 → `presetQueues[].locked`，均 fail-closed）、`accelerateSolution`
  （cost×180×(1+speed) 推进度，缺省立即完成 1 个方案）；WAL OP_CHANGE_PRESET_NAME=37 … OP_ACCELERATE_SOLUTION=41，
  服务码覆盖 51→56（building 46→51）；真实存档逐端点验证（comfort 5000→570、labor 225→208）+ 重启 WAL 重放一致
- [x] 第四十一切片（M2：干员特殊化）：2 个端点 —— `upgradeSpecialization`（技能/精英/技能等级/档位/房间/材料门控 +
  起训写 trainee.maxPoint 与 completeUpgradeTime）、`completeUpgradeSpecialization`（先 accrue 再结算，未完成空 delta）；
  武道 `train_spd_bd&reduceTime` 满 3 点 + 近卫 + 目标 1 级 → 立即完成并清点数；WAL OP_UPGRADE_SPECIALIZATION=42 /
  OP_COMPLETE_UPGRADE_SPECIALIZATION=43；服务码覆盖 56→58（building 51→53）；真实存档验证专一/二/三与 WAL 重放
- [x] 第四十二切片（M2：社交好友）：9 个端点 —— 申请 `sendFriendRequest`（红点经 SetPushFlag、冷却 14400s）/`processFriendRequest`
  （接受双向登记、清收件箱与红点）/ 删好友 / 备注 / 星标 `setStarFriendList`（仅好友、上限 5）/ 读 `getFriendList` /
  `getFriendAndRequestSendList` / `getFriendRequestList` / `searchPlayer`（friendStatusList 0/1/2）；跨玩家关系落
  `data/social.json`（SocialStore 内存 + tmp+rename 整体落盘），WAL 只记 OP_SET_PUSH_FLAG=44；端点 60→69、服务码覆盖
  58→67；真实存档 4 个 uid 全链路验证 + kill -9 后 WAL 重放红点 1→0 + 好友图跨重启保持；非驻留名片模板缓存 65ms/次 → 0.53ms/次
- [x] 第四十三切片（M2：留言板）：5 个端点 —— `getMessageBoardContent`（messageLeave 懒初始化 + lastShowTs 推进，
  `weeklyVisit/lastWeekVisit/lastWeekSpReward` 投影，访客明细 v1 取空）、`getOthersMessageBoardContent`（空/自己 → 空板，
  否则只读目标 `MessageBoardSnapshot`，非驻留走种子基线缓存）、`confirmMessageBoardReward`（`sp.lastWeek → socialPoint`，
  回 `SOCIAL_PT` 道具，无则 `[]`）、`startInfoShare`（accrue AP + `infoShare{ts,reward}`）、`sendEmoji`（202 纯透传）；
  契约 69→74、服务码覆盖 67→72（building 53→58）；WAL 复用 OP_CLUE=27；真实存档构造种子验证 + kill -9 后 WAL 重放
- [x] 第四十四切片（M2：会客室社交读取/访客）：5 个端点 —— `getInfoShareVisitorsNum`（好友数）/ `getClueFriendList`
  / `getRecentVisitors` / `getInfoShareReward`（return list + accrue AP + infoShare 推进 + search 信用按访客数
  累积、封顶 100）/ `visitBuilding`（真实好友计次、每日 10 次、同好友每日 1 次、+30 socialPoint）；
  WAL OP_VISIT_BUILDING=45 + OP_CLUE 新 op infoShareReward；端点 74→79、服务码覆盖 72→78（building **64/64**）；
  真实存档多 uid 验证 + kill -9 后 WAL 重放（计数/好友列表/社交点延续）+ 跨日重置
- [x] 第四十五切片（M2：性能，building/sync 每 tick 深拷贝消除）：`accrue_char_ap`/`accrue_favor` 与
  `building::tick` 改为 `object_keys` + 标量叶子读写（不再克隆 76KB building.chars / 32KB rooms / 逐人对象），
  剖面 tick 2.9-5.6ms → 约 1.5ms；旧/新二进制对拍（3 冻结时刻 × 2 次调用 + 两次 tick 的 WAL 重放）响应逐字段一致；
  冻结门槛 46,573 rps / buildingSync p99 3.32ms，实时 1000 req/s 混合 buildingSync p50 4.59→3.06ms、p99 33.44→22.30ms
  （TRADING 的 `next` 是原始字节叶子，必须整体克隆再读）
- [x] 第四十六切片（M2：社交剩余 4 端点，social 13/13）：`getSortListInfo`（type 0 搜索 / 1 好友按 sortKeyList
  裁剪 / 2 待处理申请，附 starFriendList）、`receiveSocialPoint`（yesterdayReward 计入 socialPoint 后清零）、
  `setAssistCharList`（校验 charInstId 存在，未知 400）、`setCardShowMedal`（EMPTY/CUSTOM/TEMPLATE，模板勋章按
  内容包 medal_table 展开进阶章并过滤已拥有）；规则层 `social_ops.rs`，WAL OP_SET_ASSIST_CHAR_LIST=46 /
  OP_SET_CARD_SHOW_MEDAL=47 / OP_RECEIVE_SOCIAL_POINT=48；端点 79→83、服务码覆盖 78→82（social 13/13）；
  真实存档 + 内容包 + dev 多 uid 验证 + kill -9 后 WAL 重放（懒重放：目标账号物化后生效）
 - [x] 第四十七切片（M2：user 域基础端点 8 个）：`changeSecretary`/`changeAvatar`（内容包头像表校验，未知 400）/
   `changeResume`/`bindNickName`（长度/特殊字符/敏感词三段判定）/`useRenameCard`（消耗改名卡）/`buyAp`（每日额度、
   至纯源石、135 AP）/`exchangeDiamondShard`（180 碎片/源石，余额不足 result 1）/`useItems`（批量、整批校验）；
   规则层 `user_profile.rs` + `item.rs` 的 `check_use_item`/`grant_ap`（物品 AP 不封顶）；WAL 49-56；端点 83→91、
   服务码覆盖 82→90（user 9/23）；真实存档验证 + kill -9 后 WAL 重放 + release 端点 p50 0.56-0.77ms
  - [x] 第四十八切片（M2 性能：building/sync 单遍装配 + 逐人查找收敛）：信赖三张 HashSet → `PlayerState::contains` 逐人查键；
    新增 `append_partition_json`/`dirty_paths`/`partition_is_whole`/`append_other_dirty_entries` + `DeltaNode::encode_entries`，
    building/sync 单遍拼响应（whole / 额外脏路径退回通用 forced-delta）；基线二进制对拍 0 差异；实时 500 玩家 buildingSync
    p50 3.06→1.66ms、p99 22.30→17.49ms；冻结混合 49,843 rps
  - [x] 第四十九切片（M2：任务域 6 个端点，mission **6/6**）：`confirmMission`/`confirmMissionList`/`autoConfirmMissions`
    （DAILY/WEEKLY 周期点数 + 当前奖励组自动兑换）/`confirmMissionGroup`/`confirmMultiGroupMissionList`/`exchangeMissionRewards`；
    规则层新增 `grant.rs`（奖励类型分派）+ `mission.rs`（任务表读取与结算）；WAL `OP_CONFIRM_MISSION=57` …
    `OP_EXCHANGE_MISSION_REWARDS=62`；契约 91→97 端点、服务码覆盖 90→96；真实存档验证 + kill -9 后 WAL 重放逐字节一致
  - [x] 第五十切片（M2：charBuild 基础养成 10 端点 + char/changeMarkStar，charBuild **10/24**、char **1/1**）：默认技能/技能升级/
    换装/异格模板/皮肤特殊态/潜能/语音（单体+批量）/lockChar 与 sellChar 空操作 + changeMarkStar；规则层 `char_ops.rs`，
    WAL 63-71；契约 97→108 端点、服务码覆盖 96→107；真实存档验证 + kill -9 后 WAL 重放（`pending_records=27`）逐值复演
  - [x] 第五十一切片（M2：charBuild 养成进阶 5 端点，charBuild **15/24**）：`upgradeChar`/`evolveChar`/`evolveCharUseItem`/
    `upgradeCharLevelMaxUseItem`/`upgradeSpecializedSkillUseItem` + 技能/模组 reconcile；规则层 `char_growth.rs`，
    内容包读取新增嵌套 `int_lists`；WAL 72-76；契约 108→113 端点、服务码覆盖 107→112；真实存档验证 + kill -9 后
    WAL 重放（`pending_records=26`）逐字段一致
- [x] 第五十二切片（M2：模组 setEquipment/unlockEquipment/upgradeEquipment，charBuild 18/24）——模组条件/任务/材料扣费与等级上限语义，契约 113→116 端点、服务码覆盖 112→115；真实存档验证 31 项 + kill -9 后 WAL 重放（pending_records=28）逐字段一致
- [x] 第五十三切片（M2：主页/背景/低电量/音效语言/界面配置/在线心跳 10 端点）——display_meta_table 白名单与界面配置同步语义，契约 116→126 端点、服务码覆盖 115→125；真实存档验证 51 项 + kill -9 后 WAL 重放（pending_records=28）逐字段一致
- [x] 第五十四切片（M2：邮件 5 端点）——独立邮件库 + 种子模板 + 领取两阶段与失败回滚，契约 126→131 端点、服务码覆盖 125→130；真实存档验证 31 项 + kill -9 后 WAL 重放（pending_records=7）不重复发奖
- [x] 第五十五切片（M2：性能，building/sync tick 常数因子）——状态层类型化浮点叶子 + AP/信赖批量遍历，AP 阶段 3.5×；旧新二进制对拍 24/24 逐字节一致；实时 buildingSync p50 1.35 / p99 15.02ms、冻结 52,765 rps
- [x] 第五十六切片（M2：性能，gzip 后端换 zlib-rs）——压缩耗时约 −37%、字节 +5.7%；HTTP 层解压与 identity 逐字节一致；实时 buildingSync p50 1.217 / p99 14.94ms、冻结 56,641 rps
- [x] 第五十七切片（M2：任务域 9 端点，quest 9/13）——编队/隐藏关/剧情首通/牛关/主线节点奖励/主线缓存/助战列表；契约 131→140 端点、服务码覆盖 130→139；真实存档验证 56 项 + kill -9 后 WAL 重放（pending_records=28）syncData 逐字节一致
- [x] 第五十八切片（M2：保险库 / 勋章 / 名片 / 签到 / 团队收集 10 端点，reslock 4/4、medal 2/2、businessCard 2/2、user 11/23）——CanReslock 双侧移入移出、勋章四重判定与自定义布局、名片 id 白名单、签到惰性日/月重置、团队收集势力信赖门槛；契约 140→150 端点、服务码覆盖 139→149；真实存档验证 57 项 + kill -9 后 WAL 重放（pending_records=47）与次日惰性重置 10 项
- [x] 第五十九切片（M2：剧情回顾 5 端点 + 剧情推进 1 端点，storyreview 5/5、story 1/1）——组 key 推导/阅读计数/碎片解锁/组奖励/试玩奖励/剧情 flags；契约 150→156 端点、服务码覆盖 149→155；真实存档验证 59 项 + kill -9 后 WAL 重放（pending_records=22）逐字段一致
- [x] 第六十切片（M2：charBuild 收尾 4 端点，异格干员任务 / 密录解锁 / 专精别名，charBuild 22/24）
- [x] 第六十一切片（M2：公开招募 7 端点 + 干员获取核心，gacha 7/12）
- [x] 第六十二切片（M2：回溯域 3 端点，retro 3/3）——事相结晶解锁插曲（成本/已解锁/余额三重校验）、轨迹奖励星级门槛与幂等、通行证奖励占位；WAL 117-118 可重放；契约 167→170 端点、服务码覆盖 166→169；真实存档验证 24 项 + kill -9 重放 11 项全绿——招募槽位状态机 / 标签随机刷新 / 稀有度保底与资深词条 / 出干员入队与重复干员潜能信物 / 人脉次数扣减；随机结果写 WAL 保证重放不重抽；契约 160→167 端点、服务码覆盖 159→166；真实存档验证 44 项 + 新干员路径 12 项 + kill -9 重放 11 项/5 项全绿——任务条件校验与奖励、密录归属与 AWAKE/FAVOR 门槛、CharStoryUnlock 勋章、专精别名复用既有 WAL；契约 156→160 端点、服务码覆盖 155→159；真实存档验证 37 项 + kill -9 后 WAL 重放（pending_records=17）18 项断言全绿
- [x] 第六十三切片（M2：CHAR 奖励接入发放管道）——`grant_reward`/`grant_rewards` 增加内容包参数并接 `char_grant::grant_char`，任务 / 邮件 / 回溯轨迹的干员奖励可入队（新干员建档 + 凭证、重复干员潜能道具与计数）；真实存档 4 场景 35 项 + kill -9 重放（pending_records=5/4）全绿；契约保持 170 端点 / 169 covered
- [x] 第六十五切片（M2：开服签到 3 端点 + 邀请 4 端点 + 邮件收藏列表，activity 3/13、invite 4/4、mailCollection 1/1）——连签/累计签到的 history 推进与惰性日刷新（新增 openServerRefreshDay）、单条 vs 数组奖励形状按客户端、邀请 closeAccept/收件箱删条、邮件收藏 id 列表；WAL 122-126 可重放；契约 173→181 端点、服务码覆盖 172→180；真实存档 57 项 + kill -9 重放 6 项全绿
- [x] 第六十六切片（M2：陷阱队 / 演出剧情 / survey+admin stub / 矢量突破赛季记录，6 端点；templateTrap 1/1、performanceStory 1/1、survey 1/1、admin 2/2、vecBreakV2 1/1）——陷阱队缺参/未知领域回 result:1 不写档、演出剧情按 storyVariantData 变体键+StoryId fail-closed、遥测/管理 stub 恒回固定体、赛季记录只读投影 act3break 的 32 关状态与最佳层；真实存档 32 项断言 + kill -9 重放（pending_records=4）全绿，契约 187 端点 / 186 covered
- [x] 第六十七切片（M2：仓库/凭证 8 端点，depot 8/8）——voucher.json 可选数据文件（28 条干员凭证池）+ 内容包材料池/满潜反查、四重校验的自选凭证、随机抽中结果写 WAL 不重抽；真实存档 55 项断言 + kill -9 重放（pending_records=25）逐字段一致，契约 195 端点 / 194 covered
- [x] 第六十八切片（M2：保全派驻 / 爬塔 12 端点，tower 12/12）——8 状态严格守卫（非法顺序 400）、战斗 AES 解密与 pendingBattle 凭证、completeState 2/3 才算通关、招募轮次按 charRecruitTimes、结算级联（best/hardBest/unlockHard/training/canSweep/hasTowerPass/passWithGodCard/season slots/7 种赛季任务）、层奖与扫荡的持有上限 60/24 与扣费；WAL 134-145 可重放（battleFinish 记 completeState/trap/seed 不再解密）；真实存档 85 项断言（含 completeState=1 不推进、困难 _ex 层、部分结算）+ kill -9 重放（pending_records=51）逐字段一致；修复三处奖励未入账；契约 207 端点 / 206 covered
- [x] 第六十九切片（M2：商店只读 16 端点，shop 16/34）——静态售卖表 + 存档已购合并 + CS 字段补齐；High/Classic/Extra 过期窗口整体顺移（now-60/now+90 天）、REP availCount 抬到已购、Skin 按 CharSkins 过滤并重排 slotId、Social 合并 charPurchase/costSocialPoint、GP/Furni/Low 字段补齐、purchaseState 7 桶判 1/-1、checkForbidden 两空数组；`data/shop` 12 份表随仓库提交、参数 `shop_path`；真实存档 78 项断言（含伪 skinId 过滤与 WAL 无写入）+ kill -9 重放（pending_records=6）shop 分区逐字节一致；契约 223 端点 / 222 covered
- [x] 第七十切片（M2：商店写端点 18 个，shop 34/34）——`shop_buy.rs` 先校验后写（400/业务拒绝/成功三分支）、8 商店按静态表价格扣币、
  HS/CLASSIC 进度商品一次一档、GP 限购与组合包票券、Furni 单件/整组精确扣 3401、皮肤写入与重复空增量、两类潜能道具按稀有度
  转换表分解；CASH/GP 支付通道用 `shop_free_cash_purchase` 显式开关（缺省关）；WAL OP 146-163 只记成功操作可重放；
  真实存档 57 项断言 + kill -9 重放（pending_records=41，五分区逐字节一致）；契约 241 端点 / 240 covered
- [x] 第七十一切片（M2：危机合约 V1/V2 18 端点，crisis 11/11、crisisV2 7/7）——`data/crisis`（cc0-cc12）与 `data/crisisV2`（cc1-cc4）静态表随仓库提交，参数 `crisis_v1_path`/`crisis_v2_path`/`crisis_v1_season`/`crisis_v2_season`；V1 battleStart/Finish 只按所选符文风险点落历史最高分（凭证缺失按存档既有分回包）、三个 challengeReward* 只写领取时间戳、unlockMapRank/unlockRune 写 confirmed/符文=3、buyGoods 只记购买计数；V2 battleStart 校验地图属当前赛季、battleFinish 按 6 维纯规则计分（互斥组最高分 + bag rewardScore + 逐槽 runeData）写 scoreSingle/runePack/challenge/reward、confirmMissions 三类节点 1→2 并让 CRS_SHOP_COIN_V2 直接入账（修掉参考实现丢币）、getSnapshot 恒空；WAL OP 164-181；真实存档 86 项断言 + kill -9 重放（pending_records=33）crisis/crisisV2 分区逐字节一致；契约 241→259 端点、服务码覆盖 240→258
- [x] 第七十二切片（M2：高级寻访 5 端点，gacha **12/12**）——`data/gacha/gacha_detail_table.json`（453 池详情、5,061,903 B）随仓库提交、参数 `gacha_detail_path`；规则层新建 `gacha.rs`：按 GachaType 区分单抽/十连的券种与钻石消耗（BOOT 池 380/3800）、先整体校验余额再扣费、六星概率 2% + `nonHit` 连抽补偿（DN 扩展，官方在账号侧）、一次性五星保底 maxCnt、自选 UP 覆盖静态 perCharList、新手池第 21 抽强制六星、SINGLE 定选 150/300 抽强塞、LIMITED 免费次数按自然日刷新（`freeDay` 扩展）与 300 抽赠送 `getFreeChar`（发 LMTGS_COIN）、`getPoolDetail` 合并玩家自选且缺详情池回退首个完整详情；抽卡结果写 WAL OP 182-185 的 charIds，重放跳过 rng 不重抽；真实存档 76 项断言 + kill -9 两轮 WAL 重放逐字节一致；契约 259→264 端点、服务码覆盖 258→**263/348**
- [x] 第七十四切片（M2：模板商店 2 端点，templateShop **2/2**）——外置表 `data/shop/templateShop.json`（34 家活动商店、526,313 B）随仓库提交，沿用 `shop_path`（缺省 data/shop）；规则层新建 `template_shop.rs`：`TemplateShopTables::from_dir` 归一 `shopGroup`/`shopGood` 字典形态与 `progressGoods` 数组形态，`get_good_list` 回归一商店 + `allPriceDict[{startTime,maxPrice}]`（maxPrice = 全店一次买完的总价，PROGRESS 累计全部档位）并在 `tshop.{shopId}.coin` 不足时补足（与参考实现一致，客户端商店币读这里），`buy_good` 校验 `availCount` 限购与余额，PROGRESS 逐档取 `tiers[bought+i]` 的价格/物品（任一档缺失整单拒绝，跨档价格不重复计入），成功写 `tshop.{shopId}.{coin,info,progressInfo}` 后 `grant_rewards`；`shop_act1arkhub`/`shop_act53side` 的活动币镜像只在活动分区存在时读写；WAL OP 189/190 只记成功操作（GET 记 `{shopId,coin}`、BUY 记 `{shopId,goodId,count,price,progress,items}`），重放不查静态表；真实存档种子（剔除该店既有购买记录，冻结 1760000000）**63 项断言全绿**（档位 200/240/280/320/360 逐档扣币、限购/档位耗尽/余额拒绝零副作用、未知店空列表、枢纽店补币 1780 不建活动分区、4 类协议负例）；kill -9 后同 WAL 重启 `pending_records=19`、stderr 空，tshop/inventory/status/activity/furniture/background 六分区 sha 一致（`58fb4078…`，183,979 B），重放后幂等 4 项全绿；契约 267→**269** 端点、服务码覆盖 266→**268/348**
- [x] 第七十三切片（M2：重构符文 3 端点，recalRune **3/3**）——数据全在内容包 `crisis_v2_table`.`clz_Torappu_CrisisV2SharedData`.`RecalRuneData`（2 赛季 × 4 关、逐关符文分值/奖章门槛/ItemBundle 奖励），无外置 JSON；规则层新建 `recal_rune.rs`：battleStart 校验赛季/关卡并把 `{seasonId,stageId,runes}` 写进 `recalRune.pendingBattle`（DN 文档化扩展键），battleFinish 消费上下文、逐符文取该关 `Score` 求和、可选 `data` 解密（`completeState==3` + `battleData.stats.leftHp`，解密失败/缺 data 按通关）后写 `stage[stageId]={state,record,runes}`（通关不可逆、record 单调不减、同分不算新纪录、runes 记录取得该 record 那次作战）；gainSeasonReward 按「record ≥ 该档关卡奖章分的关数 ≥ ConstData 门槛」判定，写 `reward.{junior|senior}=1` 后 `grant_rewards`（本切片补齐 `HOME_BACKGROUND` → `background.bgs[id]={unlock:now}`）；WAL OP 186-188，重放不查表不解密；真实存档 61 项断言 + kill -9 重放（pending_records=23，recalRune/background/furniture 逐字节一致）+ 重放后幂等 8 项全绿；契约 264→267 端点、服务码覆盖 263→**266/348**
- [x] 第七十五切片（M2：支付订单 6 端点，pay **6/6**）——外置商品表 `data/shop/AllProductList.json`（386 条商品位、148,862 B）随仓库提交，订单持久化到配置项 `pay_orders_path`（缺省 data/pay/orders.json，JSON 数组，状态机 created/paid/delivered）；规则层新建 `pay.rs`：`PayTables` 按 store_id 查商品并要求在售且 goodId 与 product_id 一致，下单生成「14 位 UTC 时间 + 18 位随机数字」订单号（对已有订单去重，冻结时间跨进程不撞号）并回 extension JSON（appCode/amount/productName/extension.appStoreProductId/uid/outOrderId/ts/platform/sign），确认订单校验归属/状态/支付模式后复核商品表，按前缀发货（CS_ 复用 `shop_buy::buy_cash_good`、GP_ 复用 `buy_gp_good`，均 free_cash），GP_ 无发放项拒绝且订单保留，成功后把订单置 delivered（先记 WAL 再落盘）；getUnconfirmedOrderIdList 返回本 uid 未发货订单；Appstore 三端点固定回 {result:0}；真实存档验证 **63 项断言** + kill -9 重放 **12 项**全绿（CS_1 首充 +2 钻 / CS_2 +13 钻、GP_Once_1 礼包发货、GP_mCard_1 与 GP_gW_10_W_1 商品缺失拒绝且订单保留、重复确认拒绝、未知订单拒绝、协议负例）；契约 269→**275** 端点、服务码覆盖 **274/348**。
- [x] 第七十六切片（M2：SDK 会话端点 13 个，user **23/23**、captcha **1/1**）——`/user/login`、`/user/auth`、`/user/register`、`/user/sendSmsCode`、`/user/loginBySmsCode`、`/user/changePassword`、`/user/changePhone`、`/user/changePhoneCheck`、`/user/authenticateUserIdentity`、`/user/checkIdCard`、`/user/updateAgreement`、`/user/v1/guestLogin`、`/captcha/v1/register`；这些端点不碰玩家状态、不写 WAL，全部在 reactor 侧按鉴权模式回参考实现同形 JSON：`/user/login` 与 `/account/login` 同语义（复用 `login_body`，空 token 回 result 3），`/user/auth` 回固定账号身份（single 固定 uid / dev token 即 uid），注册/改密/换绑是宽松空操作（口令按 8-16 位含字母数字校验、手机号纯数字 ≥6 位，格式错误分别回 result 5/1/8 + code），短信登录按账号存在即成功、游客登录恒 result 3、实名/身份证/协议端点恒 `{result:0,message:"OK",isMinor:false}`、`/captcha/v1/register` 恒 `{status:0,msg:"OK"}`；真实存档验证 **48 项断言**全绿（13 端点成功体逐字段、弱口令/无数字口令回 result 5 + errMsg、改密/换绑格式负例、空 token 回 result 3、GET 与未知路径 404、account/login + syncData 回归、SDK 端点无 secret 亦可调、探针期间不产生 WAL/快照）；kill -9 后同 WAL 重启 `pending_records=2`、stderr 空、syncData 分区 sha **d6212fff…**（1,319,882 B）逐字节一致、重放后 48 项复验全绿；release 延迟 p50 0.23–0.53ms / p95 0.31–2.06ms；契约 275→**288** 端点、服务码覆盖 274→**287/348**（user 23/23、captcha 1/1 均 100%）。
- [x] 第七十七切片（M2：训练场 2 端点，trainingGround **2/2**，首个战斗内核族端点）——`/trainingGround/battleStart`、`/trainingGround/battleFinish`；关卡表不在 StageTable，而在内容包 `story_review_meta_table.TrainingCampData.StageData`（`ch_1..ch_7` 七关，无解锁前置、无理智/掉落），首通奖励 `Consts.RewardItem` 为 4003 合成玉×200（DIAMOND_SHD）；规则层新建 `training_ground.rs`：battleStart 只校验关卡并记录战斗凭证 `trainingGround.pendingBattle{stageId,battleId,ts}`（战斗号为 UUID v4 形状 32 hex，由 now/uid/进程内序号混洗生成；参考实现把 BattleInfo 落账号库，本仓无独立账号库），缺 stageId/未收录关卡回被拒骨架（result 1、battleId 空串、不落凭证），成功回规范骨架（apFailReturn/isApProtect 0、两个 bool false）并带 `playerDataDelta`；battleFinish 只认 `battleData.isCheat`（兼容旧版扁平 `isCheat`，base64 每字节 −7 还原 battleId），训练场结算请求与战报都没有 stageId，归属只能来自凭证，命中后消费凭证：首通写 `stages[stageId]={stageId,state:3,rts}` 并发放奖励，重复通关幂等（空 firstRewards、不重复发奖）；无凭证/凭证不匹配/缺奖励配置一律回空 `firstRewards` 空增且不写状态，**不解密战报**（context-only 族，坏 data 不影响结算）；WAL op=192/193 可重放（重放不查静态表）；真实存档种子（清空 trainingGround 便于观察首通）验证 **33 项断言**全绿（ch_1/ch_2/ch_3/ch_4 首通各 +200 合成玉 1570→2170、state=3/rts=1760000000、bad base64/错 battleId/无 isCheat 回空、重复结算空增、GET 与未知路径 404）、kill -9 同 WAL 重启 `pending_records=16`、stderr 空、训练场+合成玉快照 sha 一致且 **8 项幂等**全绿；release 延迟 battleStart 0.92/2.00ms、battleFinish 0.77/0.96ms（p50/p95）；契约 288→**290** 端点、服务码覆盖 287→**289/348**。
- [x] 第七十八切片（M2：campaignV2 战斗 2 端点，campaignV2 **5/5**，标准战斗内核首次落地）——`/campaignV2/battleStart`、`/campaignV2/battleFinish` 复用参考实现 BattleManager 语义：从内容包 `stage_table.Stages` 取 ApCost/ApFailReturn/ExpGain/GoldGain/PassFavor/CompleteFavor/PracticeTicketCost 与 `StageDropInfo.DisplayDetailRewards` 里 DropType∈{1,8} 的首通奖励；规则层新建 `battle.rs`（类型统一加 Standard 前缀避免与 tower 同名导出冲突）：battleStart 校验关卡/演习券/理智，`noCostCnt==1`、ApCost==0 与演习视为理智保护，扣 AP 或练习券、startTimes+1，并把凭证写进 `dungeon.pendingBattle{stageId,battleId,isPractice,apCharged,apFailReturn,practiceCost,loginTime,squad,ts,settled:0}`；battleFinish 用 AES-128-CBC（key=md5("pM6Umv*^hVQuB6t&"+loginTime)，载荷 hex 末尾 32 hex 为 IV）解密战报取 battleId/completeState/checkKilledCnt，无凭证或 battleId 不符回空壳、settled==1 重复提交回 result 1、失败(completeState 1) 把 state 0→1 并写 `dexNav.enemy.stage[stageId]`、按 noCostCnt/ApFailReturn 返理智（封顶 apCharged）、演习只把 state 0→1、胜利(2/3/4) 按 3|4→1.2 / 2→1.0 的 exp/gold 倍率、首通（state!=3&&cs==3 或 state==3&&cs==4）发首通奖励、state 推进与 completeTimes+1、出战干员 favorPoint（cs3 用 CompleteFavor、cs2 用 PassFavor）、经验按 `gamedata_const.PlayerExpMap` 升级并回满 maxAp、剿灭关（stage_id/zone_id 以 camp 开头）把 kills 交给 `campaign::accrue_kills`（instances[stageId].maxKills、周额度 1800 封顶、missions 0→1）并发 4003 合成玉；WAL `OP_CAMPAIGN_V2_BATTLE_START=194`、`OP_CAMPAIGN_V2_BATTLE_FINISH=195`（finish payload 带结算结果与 enemies/writeDex，重放才能复原 dexNav）；真实存档种子（清空 main_00-01/main_01-01/camp_01 与 pendingBattle、ap 45）**115 项断言全绿**（失败返理智 45→39→45、三星首通 exp/gold+72×1.2 与 7001/4002 首通、演习券 1→0 且不扣 AP、错 battleId 空壳后正解 cs2、camp_01 kills 400→合成玉 +400/额度 400、未知关卡/坏战报/缺参/无 secret 负例）；kill -9 后同 WAL 重启 `pending_records=28`、stderr 空，status/dungeon/campaignsV2/dexNav/troop 五分区 sha `96a661fd…`（586,113 B）逐字节一致 + 9 项幂等全绿（含新战斗号与历史不同）；release 延迟 battleStart p50 15.93 / p95 22.06ms、battleFinish 13.64 / 27.20ms（dungeon 大分区整块读改写的固有大头，见 perf 文档）；契约 290→**292** 端点、服务码覆盖 289→**291/348**。取舍：概率掉落/unlockStages 解锁链/任务与勋章事件/悖论模拟/apProtectZoneInfo 时段/战斗记录均未实现（文档注明），经验只升玩家等级不推任务。
- [x] 第七十九切片（M2：任务战斗 4 端点，quest **13/13**，标准战斗内核 + 回放存储）——`/quest/battleStart`、`/quest/battleFinish` 直接复用第七十八切片的标准战斗内核（`battle_start`/`battle_finish`，仅换响应骨架与 WAL op），`/quest/getBattleReplay`、`/quest/saveBattleReplay` 新增回放存储：参考实现把回放写账号库 replays 表，本仓无独立账号库，改为写玩家存档 `dungeon.battleReplays[stageId]`（客户端忽略未知分区），并在 battleStart 落库时额外记 `dungeon.lastBattle{stageId,battleId,ts}`（不随结算删除），作为 battleId→stageId 的反查来源（优先在途 `pendingBattle`，其次 `lastBattle`）；未知 battleId 回 400「无法保存回放：未找到战斗 {battleId} 的关卡记录」，未知 stageId 的 getBattleReplay 回空串（对齐参考实现缺省）；battleStart 请求按契约收 stageId/usePracticeTicket/squad/assistFriend/isReplay/startTs/pry/battleType/isRetro（当前只用前三者），battleFinish 只消费 data（battleData/completeTime/isCheat 为兼容字段不读）；WAL 新增 `OP_QUEST_BATTLE_START=196`、`OP_QUEST_BATTLE_FINISH=197`、`OP_QUEST_SAVE_REPLAY=198`（前两个与 campaignV2 的 194/195 共用同一段重放分支，saveReplay 只记 `{stageId,battleReplay}`）；真实存档种子（清空 main_02-01/main_02-02 与 pendingBattle/lastBattle/battleReplays、ap 45、练习券 1、exp 0）**62 项断言全绿**（主线 2-1 三星首通：ap 45→36、startTimes 1、exp +108、gold +108、两名出战干员 favorPoint +9、首通 4002×1、state 3/completeTimes 1；重复结算 result 1；保存回放后 getBattleReplay 逐字回读、未知 battleId 400、未知 stage 空串；演习 2-2：练习券 1→0、不扣 AP、state 0→1、exp/gold 不变；失败返理智：2-3 开战 ap 36→24、completeState 1 返还 12 回 36、startTimes 8→9；缺 data result 1、坏 data 400、无 secret 401 等负例）；kill -9 后同 WAL 重启 `pending_records=20`、stderr 空，status/dungeon/dexNav/troop 四分区 canonical sha `74a3046d…`（583,562 B）逐字节一致 + 16 项重放后幂等全绿；release 延迟 battleStart p50 15.10 / p95 20.74ms、battleFinish 12.88 / 16.53ms、getBattleReplay 8.15 / 10.19ms、saveBattleReplay 9.49 / 12.44ms（同样受 dungeon 大分区整块读改写拖累）；契约 292→**296** 端点、服务码覆盖 291→**295/348**。取舍：`hasBattleReplay` 标记仍不写（参考实现也只读不写该标记）、回放只保留每个关卡最近一次（不做账号库多槽位）、unlockStages/概率掉落/任务事件沿用第七十八切片的未实现清单。
- [x] 第八十切片（M2：活动小游戏战斗 4 端点 + 符文战斗 2 端点，activity **7/13**、rune **2/2**）——`/activity/arcade/battleStart`、`/activity/arcade/battleFinish`、`/activity/football/battleStart`、`/activity/football/battleFinish`、`/rune/battleStart`、`/rune/battleFinish`：arcade 开战恒回 `minimalBattleStartResponse`（随机 UUID 战斗号，不落档、不写 WAL），arcade 结算只回 `playerDataDelta` 增量（参考实现先 emitArcadeCollectBadge，本仓无徽章事件，等价空操作）；football 开战按参考 `startFootballBattle` 语义：stageId 在 `stage_table.Stages` 命中才走通用战斗内核（落 `dungeon.pendingBattle`，`OP_FOOTBALL_BATTLE_START=199`），否则回最小开战响应，football 结算按参考实现固定响应（result 0 / apFailReturn 0 / expScale 0 / goldScale 0 / 空数组 / selfScore 99 / isNewRecord true / milestone 0），完全不写档、不记 WAL；rune 开战走 `mini_battle_start`（`usePracticeTicket` 透传，命中才落凭证，`OP_RUNE_BATTLE_START=200`），结算走标准内核（AES 解密战报、AP/经验/金币/首通/信赖），`OP_RUNE_BATTLE_FINISH=201`，响应补 `score/from/to` 恒 0（存档无符文分数字段），缺 data 回 result 1 空壳；WAL 199/200 并入 campaignV2/quest 的 battleStart 重放分支、201 并入 battleFinish 分支（payload 同形，重放不查静态表）；真实存档种子（清空 main_00-01/main_01-01 与 pendingBattle、ap 45，冻结 1760000000）**108 项断言全绿**（arcade 两次开战号不同且不落凭证、football 命中关卡 apCharged 0 且只建 state 0 的关卡项、固定结算后重复仍 result 0 且 pendingBattle 未 settled、rune 未知关卡最小兜底不覆盖凭证、main_00-01 三星首通 ap 45→39 / exp+72 / gold+72 / 首通奖励入账 / state 3 / completeTimes 1、重复结算 result 1、main_01-01 二星 expScale 1.0、坏战报 400、bad JSON 400、无 secret 401）；kill -9 后同 WAL 重启 `pending_records=18`、stderr 空，status/dungeon/dexNav/troop 四分区 sha `c1be1a3f…`（583,607 B）逐字节一致 + 18 项重放后幂等全绿；release 延迟 p50/p95（×40）：arcade battleStart 1.13/2.54ms、arcade battleFinish 0.44/0.69ms、football battleStart 20.55/31.10ms、football battleFinish 0.52/1.00ms、rune battleStart（未知关卡）0.89/2.29ms、rune battleFinish（空壳）0.53/1.04ms；契约 296→**302** 端点、服务码覆盖 295→**301/348**。取舍：arcade 徽章事件、football 比分/里程碑、rune 符文计分（存档无字段）均按参考实现现状或空操作处理，不虚构数值。
- [x] 第八十一切片（M2：矢量突破 6 端点，activity **13/13**）——`/activity/vecBreakV2/changeBuffList`、`setDefend`、`defendBattleStart`、`defendBattleFinish`、`battleStart`、`battleFinish`（wire 路径必须是 `/activity/vecBreakV2/*`，service-code manifest 里就是这 6 条；`/vecBreakV2/getSeasonRecord` 是第六十六切片的独立路径）：静态数据全在内容包 `activity_table`.`clz_Torappu_ActivityTable`.`Activity`.`TypeActVecBreakV2Data`，按赛季取 `BasicInfo.StartTime` 升序、当前赛季取最大者，`OffenseStageDict`/`HardStageDict`/`DefenseBasicDict` 给出可打关卡，`StageRewardDict` 给出每关 `CompleteRewardCnt`/`NormalRewardCnt` 与限时窗口（仅 sp01..sp06 有，冻结时钟 1760000000 不在窗口内）；`changeBuffList` 校验活动与 buff 关卡后整表覆盖 `activity.VEC_BREAK_V2.<season>.activatedBuff`，同值空增量；`setDefend` 只写 `defendStages[id].defendSquad`（首通结算时才可能被真实编队覆盖）；`defendBattleStart` 复用 `mini_battle_start`（`usePracticeTicket` 恒 false，命中才落 `dungeon.pendingBattle`），成功写赛季 `pendingDefend{stageId,squad,ts}` 标记，`OP_VEC_BREAK_DEFEND_START=202`；`defendBattleFinish` 从标记取上下文，首通判定 = `defendStages` 无该关条目，加分按首通 Complete/非首通 Normal（`NormalRewardCnt` 缺失按 0），限时窗口内再追加 `RewardCnt`，写 `recvNormal`/`recvTimeLimited`、首通把该关追加进 `activatedBuff`、`milestone.point` 累加并以 `bestShowTs=null` 记录，`OP_VEC_BREAK_DEFEND_FINISH=204`；`battleStart` 走标准战斗内核（`OP_VEC_BREAK_OFFENSE_START=203`，响应补 `msBefore/msAfter/finTs`），`battleFinish` 先跑标准结算（AES 解密、AP/经验/金币/首通/信赖），再按「未结算的 `dungeon.pendingBattle`」或 `pendingOffense` 标记判首通（`prev_state < 2`）累加里程碑并写 `bestShowTs=now`，`OP_VEC_BREAK_OFFENSE_FINISH=205`；WAL 重放：206/207 直接重放整表写，202/203 = `standard_battle_start_replay` + 标记重放，204 = `defend_finish_replay`，205 = 标准 finish 重放 + `offense_milestone_replay`（都**不查静态表**，避免包升级后重放漂移）；真实存档种子（无 VEC_BREAK_V2、无 pendingBattle，ap 853，冻结 1760000000，端口 8781）**71 项断言全绿**（changeBuff 未知活动/未知关卡 400、setDefend 校验、防守 sp01 首通 0→20 且 defendSquad/activatedBuff/milestone 全对、sp02 非首通不加分、进攻 act3break_01 三星首通 20→95、重复结算 result 1、同关二战非首通 95→120、错 battleId 不加分、坏战报 400、缺参数 400、无 secret 401）；kill -9 后同 WAL 重启 `pending_records=2`、stderr 空，activity/dungeon/status/troop 四分区 sha `0f5d9fc3…`（517,098 B）逐字节一致 + 13 项重放后幂等全绿；release 延迟 p50/p95/max（×40）：changeBuffList 1.64/2.66/42.31ms、setDefend 1.01/2.23/6.96ms、defendBattleStart 14.09/35.27ms、defendBattleFinish 1.40/2.22/2.49ms、battleStart 13.46/17.95/18.02ms、battleFinish 11.98/27.99/38.17ms（战斗开战/结算同样受 dungeon 大分区整块读改写拖累）；契约 302→**308** 端点、服务码覆盖 301→**307/348**。取舍：不实现无限/限时外赛季奖励、不做勋章事件、`stageInfo` 仍只投影 `dungeon.stages` 的 state、防守编队首通才覆盖（`setDefend` 预置的编队保留）；教训：① 活动赛季 id 与关卡 id 分属两张字典，关卡的 activityId 不能反推赛季，必须双校验；② 防守首通判定不能只看 `recvNormal`（`setDefend` 预置条目会让它恒存在），要看条目是否由结算创建；③ 里程碑在「结算被拒/重复提交」时必须回退到当前点数而不是加分，否则客户端重试会翻倍；④ 标记（pendingDefend/pendingOffense）与 `dungeon.pendingBattle` 是两套上下文，重放顺序决定是否双写。
- [x] 第八十二切片（M2：悖论模拟 2 端点，charBuild **24/24**）——`/charBuild/addonStage/battleStart`、`/charBuild/addonStage/battleFinish`（干员密录 mem_ 关卡）：这些关卡**不在** `stage_table.Stages`，静态数据在内容包 `handbook_info_table.HandbookStageData`（vec<{Key,Value}>，Key=charId，共 316 条；每条含 CharId/StageId/LevelId/ZoneId/UnlockParam/RewardItem，实测每关首通 4003×200 合成玉）；规则层 `battle.rs` 扩展：`resolve_stage` 增加回退——StageTable 未收录时用 `paradox_meta` 构造最小关卡（apCost/exp/gold/favor/practiceTicketCost 全 0），`battle_finish` 在胜利（completeState 2/3）且关卡属于悖论模拟时写 `troop.addon.<charId>.stage.<stageId>`（fts 保留既有值否则 now、rts=now、startTimes+=1、completeTimes+=1、state=completeState、startTime 缺省 2；开战不计次，结算才 +1），首通顺手发放 RewardItem；`battle_finish_replay` 增 `addon` 字段以复原该条目；net 两个 handler，WAL `OP_CHAR_BUILD_ADDON_START=208`、`OP_CHAR_BUILD_ADDON_FINISH=209`（start 并入标准 start 重放臂、finish 并入标准 finish 重放臂并额外带 addon 条目）；真实存档种子（无 mem_ 关卡、char_151_myrtle 已有 {startTimes:2,completeTimes:0,state:1,fts:-1,rts:-1}、diamondShard 1570，冻结 1760000000，端口 8783）**45 项断言全绿**：mem_rope_1 三星首通 diamondShard 1570→1770、addon {fts/rts=NOW,startTimes 1,completeTimes 1,state 3,startTime 2}、错 battleId 空壳不结算且凭证保留、重复结算 result 1；mem_myrtle_1 既有条目 fts=-1 保留、startTimes 2→3、completeTimes 1；mem_yuki_1 失败(completeState 1) 不写 addon、ap 不变；未知关卡回最小开战响应（result 0 + battleId，不落档）、坏 hex 400、缺 data result 1、无 secret 401；kill -9 后同 WAL 重启 `pending_records=17`、stderr 空，status/dungeon/troop.addon 三处 canonical sha `d7e1693467427994…`（318,091 B）逐字节一致 + 4 项重放后幂等全绿；release 延迟 p50/p95/max（×40）：battleStart 22.67/44.61/51.59ms、battleFinish 19.53/28.82/31.08ms（每次循环附带一次 syncData 取 loginTime，且 mem_ 结算同样整块读改 dungeon 分区）；契约 308→**310** 端点、服务码覆盖 307→**309/348**。取舍：不做密录解锁门禁（参考实现同样不校验 UnlockParam）、不写 `dungeon.stages` 之外的新分区、addon 只记录 stage 进度不改 token/皮肤；教训：① mem_ 关卡必须走 handbook 表回退，否则 `resolve_stage` 返回 None 会让开战与结算都静默空转；② startTimes 只在结算 +1，开战不计次；③ fts 是「首次通关时间」，已有进度要保留而不是覆盖；④ 悖论模拟奖励由结算阶段发而非开战，重复结算要挡在 settled 分支。
- [x] 第六十四切片（M2：剿灭作战 campaignV2 3 端点，campaignV2 3/5）——每周合成玉额度与周界（UTC+8 周一 04:00）重置、BreakLadders 档位结算与额度封顶、委托任务惰性刷新、扫荡的代理卡 / 理智 / 额度三重前提；WAL 119-121 可重放；契约 170→173 端点、服务码覆盖 169→172；真实存档验证 39 项 + kill -9 重放 4 项 + 周重置 4 项全绿
- [x] WAL OP_BUILDING_SYNC + OP_SETTLE_MANUFACTURE + OP_ASSIGN_CHAR + OP_BATCH_CHANGE_WORK_CHAR + OP_CHANGE_MANUFACTURE_SOLUTION +
  OP_BUILD_ROOM + OP_UPGRADE_ROOM/OP_COMPLETE_UPGRADE_ROOM/OP_DEGRADE_ROOM + OP_BATCH_REST_CHAR +
  OP_USE_ONE_PRESET_QUEUE + OP_ADD_PRESET_QUEUE/OP_DELETE_PRESET_QUEUE/OP_EDIT_PRESET_QUEUE + OP_CHANGE_BGM/OP_SET_BUILDING_ASSIST +
  OP_WORKSHOP_SYNTHESIS（只记 `{formulaId, times}`；随机种子由 `(uid, seq, ts, formulaId, times)` 推出，重放逐字一致）
  （重放幂等，被动结算随 building/sync 记录重放）+ 状态层强制 delta
- [x] 测试策略：自动化测试（单元/集成/契约/冒烟脚本）已按用户要求全量移除，仓库不再包含任何测试；改动验证靠真实存档、真实内容包与手工 HTTP/真机核验（历史切片的测试记录仅存于本文档叙述中）。
- [x] 500 玩家混合负载（冻结时钟）：59,558 rps、buildingSync p99 2.51ms、syncData p99 2.88ms、失败 0
- [x] 实时时钟口径（`-RealTime -Rate`）：每玩家每秒 building/sync 成本 ≈1.0-1.4ms（tick ~0.6ms + delta ~0.35ms + body/gzip）；500 玩家 1 次/秒 buildingSync p50 1.35ms / p99 15.02ms；1000 req/s 混合 500 玩家 failed 0
- [ ] M2 后续：事件驱动缓存失效 + 按分区缓存编码结果（tick 深拷贝与 delta 单遍装配已完成；下一步只在结算/生产完成时标脏并缓存 197KB building 分区编码）；战斗类端点的大分区读写已消除（`dungeon` 263KB 从「整分区读改写 + 整分区 delta」改为「按关卡条目路径读写」，单次响应 264KB→0.7KB、p50 24.66→1.4ms，见 perf 文档「战斗端点 delta 粒度」章节）→ 社交扩展（好友上限/名片缓存/红点推送面）→ 任务进度事件（quest 13 个端点已实现，任务进度推进事件尚未 emit；战斗内核已接训练场 2 个（第七十七切片）、campaignV2 2 个（第七十八切片）、quest 4 个（第七十九切片）、activity 小游戏 4 个与 rune 2 个（第八十切片），activity 6 个（第八十一切片）、charBuild 悖论模拟 2 个（第八十二切片）已补齐，剩余 rlv2 37、roguelike 2 共 39 个端点）
- [ ] 规则引擎后续：任务事件、
  `control_mp_*` 资源点家族与阈值类条件技能、中枢 `point` / `roomCnt` 子字段；中枢 `hire.spUp{base,up}` 与
  中枢 `sSpeed`/`roomSpeed` **判定不做**——客户端反编译树全树搜 spUp/roomSpeed/speedUp 零命中（客户端不消费），
  无权威口径可对拍
