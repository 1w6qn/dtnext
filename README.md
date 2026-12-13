# DoctorateNext

Rust 编写的明日方舟（Arknights）私服服务端，含游戏 API、Web 管理面和 Windows 桌面控制台。版本覆盖和已知缺口见[审计记录](docs/audit/README.md)。

## 快速开始

在仓库根目录使用 PowerShell 7+。脚本使用 `tmp/rust` 下的工具链，换机器时核对[环境脚本](scripts/env.ps1)和 [MinGW 路径](.cargo/config.toml)。

```powershell
pwsh -NoProfile -File scripts/build.ps1 -ServerOnly
. ./scripts/env.ps1
./target/debug/dtnext.exe --config config/dtnext.toml
```

去掉 `-ServerOnly` 可构建整个工作区，两种方式均可追加 `-Release`。开发构建仅保留工作区代码的调试行号。需要查看局部变量时，构建前设置 `$env:CARGO_PROFILE_DEV_DEBUG = '2'`。

通过 `--config` 加载[开发配置](config/dtnext.toml)后，游戏 API 监听 `127.0.0.1:8443`，[管理控制台](http://127.0.0.1:8444/console)凭据在 `run/admin-token`，分片日志与状态库在 `run/logs`。

默认使用最小玩家状态。联调时可在配置中设置 `package` 和 `seed_save`，或直接指定[内容包](docs/resource-updates.md)和[存档](docs/data/02-player-state.md#官服存档导入)。

```powershell
cargo run -p dtnext-bin -- --config config/dtnext.toml --package "data/pkg/<content_hash>" --seed-save "<player.json>"
```

## Windows 桌面与 PC 客户端

[独立桌面包](docs/operations/github-release.md#windows-桌面版)需完整解压，双击 `start-gui.vbs` 后导入已有资源发布。从源码运行时双击仓库根目录的 [start-gui.vbs](start-gui.vbs)，在「开始游戏」选择本机私服或官服。详见[首次构建与接入](docs/client-service-2026-11-16.md#从游戏外启动)。

## 代码导航

[源码与工具](docs/README.md#常用代码定位) · [分层架构](docs/design.md#2-分层架构) · [开发约定](AGENTS.md) · [配置说明](docs/configuration.md) · [文档导航](docs/README.md)
