> 2026-11-17 改写前快照。本文保留原文，仅调整本地 Markdown 链接。当前入口见[重写后文档](../../README.md)；旧章节号、阶段状态与统计仅供追溯。普通路径仍按原文件位置或仓库根目录解读。

---

# DoctorateNext 文档索引

> 状态：设计阶段（第二版：从零设计）。没有实现代码；本目录是调研与设计产物。

## 主文档

- [从零设计：高性能明日方舟服务端](../../design.md) —— **先读这篇**。不可变约束、性能第一性原理、share-nothing 分片架构、状态/契约/数据/持久化/规则、性能模型、实施路线、风险。
- [GUI 约束](../../gui-design.md) —— 管理面独立监听 + token + WAL 写命令、控制台 SSR + 原生 JS、启动器 egui；只留约束，详细设计随切片决定。
- [第一版设计（归档）](../design-v1.md) —— 迁移视角的旧版，仅用于对比；结论不要当现状。

## 数据与结构清单（实现前冻结）

| 文档 | 内容 |
| --- | --- |
| [00-index](../../data/00-index.md) | 全景、规模快照、口径修正、生成 vs 手写、验收清单 |
| [01-tables](../../data/01-tables.md) | 官方游戏表（63 JSON / 61 FBS / FBO）逐表清单、关键表结构、索引、data-package 契约 |
| [02-player-state](../../data/02-player-state.md) | 玩家状态树（52 分区）、字段表、内存预算、dirty 与未知字段策略 |
| [02b-save-shape](../../data/02b-save-shape.md) | 真实存档形状快照（自动生成附录） |
| [03-protocol](../../data/03-protocol.md) | 端点/请求/响应/错误码清单与契约生成器输入规格 |
| [04-assets](../../data/04-assets.md) | 热更清单、.dat/AB/TextAsset、data-package、资源服务、mod 覆盖 |
| [05-runtime-structures](../../data/05-runtime-structures.md) | 分片/玩家/日志/快照/缓存等运行时结构 |

## 构建与打包

- [apk-workflow](../../apk-workflow.md) —— 官服 APK 就地改包（`tools/apk-build`）：manifest/arsc/NSC/zip/签名规则、`build.json`、验证 oracle 与未验证风险。

## 客户端工具

- [il2cpp-metadata](../../../tools/il2cpp-metadata/README.md) —— 平台无关的 IL2CPP 元数据核心（`tools/il2cpp-metadata`）：版本 29 的 `global-metadata.dat` 布局、类型/方法/字段查询 CLI、`GameAssembly.dll` 的 PE/注册表离线绑定（字段偏移、`Il2CppType` 类型名、方法 RVA）、已知限制与运行时桥路线图。
- [il2cpp-bridge](../../../tools/il2cpp-bridge/README.md) —— 进程内 IL2CPP 运行时桥（`tools/il2cpp-bridge`）：注入 DLL + 命名管道 JSON-RPC，按名字调用 `il2cpp_*` C API 读写字段、调用方法；协议、实现要点、注入路线与 ACE 风险。

## 调研（行为规格与证据，按主题）

| 文档 | 对象 | 一句话结论 |
| --- | --- | --- |
| [01-opendoctoratepy](../../research/01-opendoctoratepy.md) | OpenDoctoratePy-EX（Python/Flask 全量私服） | 单机参考实现；价值在协议形状与数据口径，反例是"存档即全量 + 无锁读改写" |
| [02-arkbattle](../../research/02-arkbattle.md) | ArkBattle（TS 确定性战斗引擎） | 30Hz 定步纯函数内核，可作权威重算库，但不是完整结算服务 |
| [03-stronghold](../../research/03-stronghold.md) | Stronghold-Protocol / Remake | 一致性教材（三级幂等/回执/投影）；并发与存储形态不可照抄 |
| [04-client-protocol](../../research/04-client-protocol.md) | 客户端反编译 + 协议实测 | 线上只有 JSON；seqnum 串行；资源链 Range/HEAD/禁 gzip；10 条协议红线 |
| [05-doctorate-ts-baseline](../../research/05-doctorate-ts-baseline.md) | 现有 DoctorateTs 基线 | 24 万行 TS；两个重端点占 92.9% 字节；单事件循环是硬上限 |
| [06-obs-server](../../research/06-obs-server.md) | OpenBachelorS（Python/FastAPI 全量私服） | 模板 + 稀疏 delta 存档模型；mod/热更链完整；每请求整行 UPDATE、无锁 |
| [07-obs-session-go](../../research/07-obs-session-go.md) | OpenBachelorSS（Go 实时会话服） | TCP 自研帧 + 房间状态机；并发模型有竞态；对 Rust 的 actor 化清单 |
| [08-obs-tooling](../../research/08-obs-tooling.md) | OpenBachelor 工具链（M/C/G/CF/Insight） | 只借 mod 覆盖/热更四维口径/离线分析分层，不引入改包与 Frida |

## 阅读顺序建议

1. design.md §0-§2（为什么重做、不可变约束、性能第一性原理）
2. design.md §3-§4（分片架构、进程拓扑、请求生命周期）
3. design.md §5-§9（状态投影、契约生成、FBO 数据、日志持久化、规则层）
4. design.md §12-§14（性能模型、实施路线、风险）
5. research/01-08（按需，作为契约/行为/数据的证据）

## 证据口径

文档使用【实测】【读码】【文档】【抓包】【统计】【方案】【推断】【未验证】标记；性能数字来自带日期的归档报告或推导，不作为持续状态。