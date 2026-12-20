# DoctorateNext

DoctorateNext 是用 Rust 编写的明日方舟私服服务端，附带 Web 管理台和命令行工具。项目不提供游戏、官方账号或游戏资源。

[下载 Windows x64 桌面完整版](https://github.com/1w6qn/dtnext/releases/latest) · [其他版本与构建说明](docs/operations/github-release.md#产物清单)

<!-- desktop:start -->
## 怎么装

将完整的 Windows 桌面包解压到本机可写的新文件夹，双击根目录的 DoctorateNext.exe。升级前请保留原目录和存档。

当前源码构建的桌面端只显示空白窗口，保留系统标题栏和 Material You 主题。游戏、存档和服务端管理页面已移除。启动桌面窗口不会启动服务。

## 怎么求助

反馈时请说明版本、平台和复现步骤。不要分享账号凭据、管理令牌、完整存档或整份日志。
<!-- desktop:end -->

[反馈问题](https://github.com/1w6qn/dtnext/issues/new?template=player-journey.yml) · [查看已有反馈](https://github.com/1w6qn/dtnext/issues) · [桌面窗口说明](docs/gui-design.md#windows-原生桌面控制台) · [资源准备](docs/resource-updates.md) · [版本覆盖与限制](docs/audit/README.md)

## 从源码运行

安装 Rust 后，在仓库根目录运行 [cargo xtask](tools/xtask/src/main.rs)。Windows 主工作区优先使用 `tmp/rust` 下的 GNU 工具链，配置见[工具链说明](AGENTS.md#按需构建与检查)。桌面端的 MSVC 工具链见[首次构建与接入](docs/client-service-2026-11-16.md#从游戏外启动)。

```sh
cargo xtask gui
cargo xtask run
cargo xtask run server --package "data/pkg/<content_hash>" --seed-save "<player.json>"
```

[战斗规划](tools/battle-plan/README.md) · [基建规划](tools/base-plan/usage.md)

`cargo xtask help` 列出任务和工具，`cargo xtask check --plan` 预览本地改动对应的检查项。

[源码与工具](docs/README.md#常用代码定位) · [分层架构](docs/design.md#2-分层架构) · [开发约定](AGENTS.md#按需构建与检查) · [配置说明](docs/configuration.md) · [文档导航](docs/README.md)
