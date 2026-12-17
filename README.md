# DoctorateNext

DoctorateNext 是用 Rust 编写的明日方舟（Arknights）本机工具箱和私服服务端。桌面可以独立查看存档、浏览历史活动、规划战斗与基建，也可以启动游戏。只需要服务端时可直接用命令行。版本覆盖和已知缺口见[审计记录](docs/audit/README.md)。

## 快速开始

安装 Rust 后，在仓库根目录运行 [cargo xtask](tools/xtask/src/main.rs)。Windows 主工作区优先使用 `tmp/rust` 下的 GNU 工具链，换机器时请核对 [MinGW 路径](.cargo/config.toml)。

```sh
cargo xtask run
```

默认增量构建并启动服务端，加载[开发配置](config/dtnext.toml)。游戏 API 监听 `127.0.0.1:8443`，[管理控制台](http://127.0.0.1:8444/console)凭据在 `run/admin-token`，分片日志与状态库在 `run/logs`。

默认使用最小玩家状态。联调时可在配置中设置 `package` 和 `seed_save`，或直接指定[内容包](docs/resource-updates.md)和[存档](docs/data/02-player-state.md#官服存档导入)。

```sh
cargo xtask run server --package "data/pkg/<content_hash>" --seed-save "<player.json>"
```

## Windows 桌面与 PC 客户端

完整解压[独立桌面包](docs/operations/github-release.md#windows-桌面版)，双击 `start-gui.vbs` 或直接打开 `target/gpui/x86_64-pc-windows-msvc/debug/dtnext-gpui.exe`，运行无需 PowerShell。源码仓库的 [start-gui.vbs](start-gui.vbs) 在缺少 EXE 时通过 `cargo xtask gui --build-only` 构建。完整版先打开工具箱；管理版只提供管理功能。首次编译、游戏安装和资源准备见[首次构建与接入](docs/client-service-2026-11-16.md#从游戏外启动)。

| 想做什么 | 从工具箱进入 |
| --- | --- |
| 快速打开常用页面 | 按 `Ctrl+K`，搜「编队」「卫戍协议」或「插件」。可以固定到首页。 |
| 启动游戏 | 打开「开始游戏」，选择服务器；本机私服再选存档。 |
| 看一关怎么打 | 打开「战斗规划 → 离线规划」，选择已导入的资源，输入关卡并生成部署图。[模型边界和命令行示例](tools/battle-plan/README.md) |
| 比较换班收益 | 选择已保存的本机档，打开「基建规划」。[规划手册](tools/base-plan/usage.md) |

## 代码导航

`cargo xtask help` 列出任务和工具，`cargo xtask check --plan` 预览本地改动对应的检查项。

[源码与工具](docs/README.md#常用代码定位) · [分层架构](docs/design.md#2-分层架构) · [开发约定](AGENTS.md#按需构建与检查) · [配置说明](docs/configuration.md) · [文档导航](docs/README.md)
