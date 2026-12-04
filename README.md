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

向指定私服账号迁移进度时，可在管理台[导入官服存档](docs/data/02-player-state.md#官服存档导入)。

集成战略支持按主题和层号覆盖地图生成参数，见[地图配置](docs/rlv2-map.md)。

[战斗求解器](tools/battle-solver/README.md)按玩家实际练度搜索编队、部署和技能时机，支持 H8-4 原生验证与冻结测评集。

## Windows 桌面与 PC 客户端

桌面控制台可以启动本机服务、选存档、查日志和进入历史活动。安装条件、启动命令及官服切换步骤见[客户端接入](docs/client-service-2026-11-16.md#从游戏外启动)。游戏内的 F8 切换面板见[切换说明](docs/client-server-switching.md#游戏内切换)。

## 代码导航

服务端 crate、分片与存储、管理面和离线工具按职责列在[分层架构](docs/design.md#2-分层架构)。

## 开发与文档

开发约定与契约生成命令见 [AGENTS.md](AGENTS.md)；架构、数据、协议、客户端工具与历史记录见[文档导航](docs/README.md)。
