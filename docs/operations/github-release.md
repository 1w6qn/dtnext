# GitHub 自动构建与发布

[Check and release](../../.github/workflows/build-release.yml) 仅在推送新建的稳定版本标签 `vMAJOR.MINOR.PATCH` 时进行生产构建、打包和发布。Windows Core 和 Linux 使用 `production` 配置，GPUI 使用独立工作区的 `release` 配置。

分支推送、拉取请求、手动运行（包括选择已有标签）、更新标签和新建其他标签时，只在上述三个平台运行 `cargo check --locked`。检查沿用各平台的发布组件和特性，不生成或上传发行包，也没有写仓库或发布的权限。删除分支或标签时跳过任务。

工作流使用固定版本的 Rust 和两个工作区各自的 `Cargo.lock`，按平台和工具链缓存依赖。标签任务只读取可用缓存。

## Windows 桌面版

安装、启动和求助见[项目首页](../../README.md#怎么装)。包内使用说明也由该入口生成。源码版启动和独立构建步骤见[开发入口](../client-service-2026-11-16.md#从游戏外启动)。

原生启动器使用静态 CRT，不依赖系统脚本宿主；桌面脚本使用随包提供的自包含 PowerShell。构建时只取[锁定版本及校验和](../../scripts/release/desktop/runtime.ps1)，保留上游许可与第三方声明，不从构建者的个人安装目录收集模块。离线构建用 `-RuntimeZip` 指向对应官方原始 ZIP，或事先放入 `target/release-runtime/`。

桌面包不含游戏客户端、游戏资产、安装记录、账号和存档。准备本机资源需要匹配的表结构和必需数据，见[资源更新](../resource-updates.md)。启动桌面不会安装客户端桥。

## 本机管理包

只需要本机资源、服务端、存档、备份与导入及基建规划时，可在 Windows 的干净源码目录运行以下命令。它使用项目的 GNU 工具链和桌面 MSVC 工具链，核对宿主和版本，按两个工作区的锁文件构建。默认从本机 Windows SDK 定位 x64 着色器编译器，也可设置 `GPUI_FXC_PATH`。依赖已缓存时可加 `-Offline`。

```powershell
pwsh -NoProfile -File scripts/release/management.ps1 -RustVersion 1.99.1
```

取 `target/release-out` 中的管理包与相邻的 `.sha256`。本机构建使用单独的服务组件包；GitHub 使用同批 Core 包中的服务白名单，两个入口均排除游戏启动工具。

## 产物清单

| 产物 | 内容 |
| --- | --- |
| `windows-x64-desktop.zip` | 服务端、资源打包器、基建规划器、[离线战斗规划器](../../tools/battle-plan/README.md)、客户端桥工具与 DLL、GPUI，以及原生启动器、内置运行环境、运行脚本、公开配置模板和使用说明。开发工具见 Core 包 |
| `windows-x64-management.zip` | 仅本机管理：服务、资源、存档、基建和桌面。不能启动游戏 |
| `windows-x64-core.zip` | Windows GNU 构建的服务端、资源工具、基建规划器、`dtnext-planner`、客户端桥，以及 bench、APK、协议生成、元数据和卫戍环境 CLI |
| `windows-x64-gpui.zip` | 独立 Windows MSVC 工作区构建的原生桌面 GUI |
| `linux-x64.tar.gz` | Linux x86-64 服务端和命令行工具，不含 GPUI 或 Windows 桥 |

所有包保留编译产物、对应的 `.version.json`、`build-manifest.json`、逐文件 SHA-256 和许可证说明。[桌面组装脚本](../../scripts/release/desktop.ps1) 核对两个输入包的哈希、提交、版本及组件指纹，从同一 Git 提交按文件清单提取运行文件，独立生成合并清单和校验和。包内保留 `target/` 布局，以兼容工具版本管理。

Core、GPUI 分包仅供开发组装，不可单独当作能启动游戏的桌面包。Linux 执行文件在 `bin/`，运行服务仍需已准备的本地配置和资源。标签版本、Cargo 组件版本、客户端及游戏资源版本是四个独立概念，包名中的标签不改变游戏版本。

Windows Core 和 Linux 构建显式启用卫戍环境 CLI 的 Cargo 特性；其它平台及普通本地构建不改变默认特性。Linux 的元数据工具支持离线解析和 PE 检查，进程运行时子命令仅支持 Windows。

## 版本规则

DTNext 的首个项目版本为 `0.1.0`，Git 标签写作 `v0.1.0`。采用 `X.Y.Z`：日常修复和迭代只增加 `Z`（如 `0.1.0 → 0.1.1`）；仅在明确标记为「重大更新」的发布里增加 `Y`，并将 `Z` 归零（如 `0.1.3 → 0.2.0`）。不按提交数或构建次数自动升版。


## 从标签发布

1. CI 通过后，在仓库默认分支的已确认提交上创建稳定标签 `vMAJOR.MINOR.PATCH`，例如 `v1.2.0`，推送该标签。
2. 标签触发三路构建和桌面组装。独立发布任务检查标签格式、提交在默认分支历史中、五个压缩包的 SHA-256 和构建清单都匹配。任一环节失败就不创建 Release。
3. 全部通过后先创建 Release 草稿，上传五个包与统一的 `SHA256SUMS.txt`。上传成功才转为正式发布，不覆盖已有的同名版本。如果上传或发布中断，先检查是否留了草稿及已上传文件，不要改写已发标签。
4. 建议用 GitHub 仓库规则限制 `v*` 标签的创建、更新与删除权限，并保护默认分支。工作流使用仓库自带的 `GITHUB_TOKEN`，不需要长期 PAT；公开性沿用仓库可见范围。

下载后先核对外层压缩包哈希（Windows 用 `Get-FileHash -Algorithm SHA256`，Linux 用 `sha256sum -c SHA256SUMS.txt`），再取同一标签的包，不要混搭不同提交的 GUI 和服务。压缩包内另有每个文件的哈希，`.version.json` 记录它的 Cargo 版本、提交、目标平台、构建 profile 与 SHA-256，可用于桌面版本管理。校验和用于发现不完整或修改，不等于代码签名。

GitHub 托管任务只执行构建和安全的命令行启动检查，不启动服务、不安装游戏桥、不登录游戏。成功的 CI 不是客户端兼容性验收。
