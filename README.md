# DoctorateNext

DoctorateNext 是使用 Rust 编写的明日方舟（Arknights）私服服务端，包含游戏 API、玩家状态与持久化、Web 管理面和 Windows 原生桌面控制台。项目仍在对齐游戏行为，已核对的版本、范围和缺口见[审计记录](docs/audit/README.md)。

## 架构

服务端从客户端契约生成路由和请求校验；同一玩家的请求在所属分片内按序处理。内容包、玩家状态与持久化各有独立边界，见[分层架构](docs/design.md#2-分层架构)。

## 快速开始

在仓库根目录执行以下 PowerShell 命令。构建依赖 Rust 和 MinGW；当前脚本使用 `tmp/rust` 下的本地工具链，换机器时需核对[环境脚本](scripts/env.ps1)和[链接器配置](.cargo/config.toml)中的路径。

```powershell
# 构建 workspace；release 构建追加 -Release
pwsh -NoProfile -File scripts/build.ps1

# 加载本地工具链，使用仓库的本机配置启动
. ./scripts/env.ps1
cargo run -p dtnext-bin -- --config config/dtnext.toml
```

构建脚本要求 PowerShell 7 或以上版本（`pwsh`），不能用 Windows PowerShell 5.1 代替。

[开发配置](config/dtnext.toml)启用游戏 API `127.0.0.1:8443` 和管理控制台 `http://127.0.0.1:8444/console`。管理凭据保存在 `run/admin-token`，分片日志与状态库保存在 `run/logs`。配置须通过 `--config` 显式加载。

未配置种子存档时使用内置最小玩家状态。联调实际游戏业务时，通过 `--package` 指定内容包、`--seed-save` 指定玩家存档，或在配置文件中设置 `package` 与 `seed_save`：

```powershell
cargo run -p dtnext-bin -- --config config/dtnext.toml --package "data/pkg/<content_hash>" --seed-save "<player.json>"
```

需要准备内容包时看[资源更新](docs/resource-updates.md)；迁移指定私服账号进度时看[存档导入](docs/data/02-player-state.md#官服存档导入)。服务端完整参数可用 `cargo run -p dtnext-bin -- --help` 查看。

## Windows 桌面与 PC 客户端

使用[Windows 独立桌面包](docs/operations/github-release.md#windows-桌面版)时，整体解压后双击 `start-gui.vbs`，再导入已有资源发布。

从源码运行时双击仓库根目录的 [start-gui.vbs](start-gui.vbs)，在「开始游戏」选择本机私服或官服。侧栏可进入历史活动、管理存档或打开玩法与诊断工具。首次构建和客户端接入见[从游戏外启动](docs/client-service-2026-11-16.md#从游戏外启动)。

## 代码导航

| 要找什么 | 放在哪里 |
| --- | --- |
| 联机服务与业务逻辑 | [crates/](crates/)：服务端程序及它依赖的协议、规则、分片和存储模块。 |
| 某个活动的实现 | 先定位[网络路由](crates/dtnext-net/src/server/activities/)，再看[分片执行](crates/dtnext-shard/src/activities/)和[玩法规则](crates/dtnext-rules/src/activities/)。 |
| 独立程序 | [tools/](tools/)：生成器、诊断和离线工具，以及[桌面控制台](tools/dtnext-gpui/)和[战斗求解器](tools/battle-solver/README.md)。 |
| 日常命令与配置 | [scripts/](scripts/) 负责编排启动、构建和维护；[config/](config/) 放随仓配置，字段见[配置说明](docs/configuration.md)。 |
| 协议与游戏数据 | [contracts/](contracts/) 放客户端契约和端点清单；[data/](data/) 放规则数据及本地资源目录，格式见[数据清单](docs/data/01-tables.md)。 |

## 开发与文档

[文档导航](docs/README.md)按任务索引运维手册、设计、调研和历史证据，也说明新文件放在哪里；开发约定与契约生成命令见 [AGENTS.md](AGENTS.md)。
