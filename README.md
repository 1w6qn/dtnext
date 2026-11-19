# DoctorateNext

DoctorateNext 是使用 Rust 编写的明日方舟（Arknights）私服服务端，包含游戏 API、玩家状态与持久化、Web 管理面及客户端调试工具。项目仍在持续实现和对齐游戏行为，覆盖范围与已知缺口见[审计记录](docs/audit/README.md)。

## 架构

- 玩家状态按分片独占，同一玩家的请求按序执行。
- 从客户端契约生成路由表、请求校验与响应编码。
- 通过 mmap 和索引读取官方内容包，按分区维护玩家状态、delta 与响应缓存。
- 使用 WAL 记录操作、redb 保存分区快照，重启后重放恢复状态。

## 快速开始

在仓库根目录执行以下 PowerShell 命令。构建依赖 Rust 和 MinGW；当前脚本使用 `tmp/rust` 下的本地工具链，换机器时需核对 [环境脚本](scripts/env.ps1) 和 [链接器配置](.cargo/config.toml) 中的路径。

```powershell
# 构建 workspace；release 构建追加 -Release
pwsh -NoProfile -File scripts/build.ps1

# 加载本地工具链，使用样例配置启动
. ./scripts/env.ps1
cargo run -p dtnext-bin -- --config config/dtnext.toml
```

没有 `pwsh` 时，可将其替换为 `powershell -ExecutionPolicy Bypass`。

[样例配置](config/dtnext.toml) 启用游戏 API `127.0.0.1:8443` 和管理控制台 `http://127.0.0.1:8444/console`。管理凭据保存在 `run/admin-token`，分片日志与状态库保存在 `run/logs`。配置文件须通过 `--config` 显式加载。

未配置种子存档时使用内置最小玩家状态。联调实际游戏业务时，通过 `--package` 指定内容包、`--seed-save` 指定玩家存档，或在配置文件中设置 `package` 与 `seed_save`：

```powershell
cargo run -p dtnext-bin -- --config config/dtnext.toml --package "data/pkg/<content_hash>" --seed-save "<player.json>"
```

内容包由 `tools/data-package` 从官方资源构建，格式与生成流程见[数据清单](docs/data/01-tables.md)。[资源自动更新](docs/resource-updates.md)支持官方 Excel 下载、商店与卡池同步、校验发布及启动时导入。完整启动参数可用 `cargo run -p dtnext-bin -- --help` 查看。

集成战略支持按主题和层号覆盖地图生成参数，见[地图配置](docs/rlv2-map.md)。

## PC 客户端接入

游戏内按 **F8** 打开插件面板，选择“官服／私服切换”，点击对应服务器按钮即可清理旧会话并回到资源更新阶段；私服服务须事先启动。切换不需要退出游戏进程。

也可在游戏关闭时，通过统一启动入口选择官服／私服：

```powershell
# 官服：恢复原生登录与游戏服务地址
pwsh -NoProfile -File scripts/start-client.ps1 -Mode Official
# 私服：构建、启动本机服务并接入（需要内容包与种子存档）
pwsh -NoProfile -File scripts/start-client.ps1 -Mode Private
```

追加 `-ConfigureOnly` 可只保存连接模式，随后手动启动游戏；私服服务须另行就绪。模式会保存在客户端插件配置中，后续普通启动沿用该模式。原 `start-client-service.ps1` 仍作为私服启动入口保留，存档与日志隔离在 `run/client-service`。参数、备份与验证边界见[切换说明](docs/client-server-switching.md)；私服前置条件见[客户端接入说明](docs/client-service-2026-11-16.md)。

## 代码导航

| 位置 | 职责 |
| --- | --- |
| `crates/dtnext-bin`、`dtnext-core`、`dtnext-net` | 启动、配置、HTTP 与鉴权 |
| `crates/dtnext-shard`、`dtnext-state`、`dtnext-store` | 分片、玩家状态、WAL 与快照 |
| `crates/dtnext-rules`、`dtnext-data` | 游戏规则与内容包查询 |
| `crates/dtnext-contract`、`contracts/` | 协议契约、清单与生成代码 |
| `crates/dtnext-social`、`dtnext-mail`、`dtnext-manage` | 社交、邮件与管理面 |
| `crates/dtnext-bench`、`scripts/` | 压测、构建与本机操作 |
| `tools/` | 数据打包、契约生成、APK 与客户端工具 |

## 开发与文档

开发约定、验证方式及契约生成命令见 [AGENTS.md](AGENTS.md)。按任务查阅：

- [架构设计](docs/design.md) · [管理面约束](docs/gui-design.md)
- [数据与状态结构](docs/data/00-index.md) · [协议清单](docs/data/03-protocol.md)
- [PRTS 机制知识库](docs/kb/index.md) · [知识库同步工具](tools/prts-kb/README.md)
- [行为调研](docs/research/) · [语义审计](docs/audit/README.md)
- [IL2CPP 元数据工具](tools/il2cpp-metadata/README.md) · [运行时桥](tools/il2cpp-bridge/README.md)
- [APK 改包流程](docs/apk-workflow.md) · [性能记录](docs/perf/)
- [历史实施记录](docs/archive/readme-2026-11-16.md)（原 README 归档，含工具用法、故障排查与阶段验收）

历史文档中的阶段、计数和性能数字属于对应日期的快照，当前实现以源码、配置和实际验证结果为准。
