# GitHub 自动构建与发布

[Build and release](../../.github/workflows/build-release.yml) 在拉取请求、手动运行或推送 `v*` 标签时，使用固定版本的 Rust 与两个 `Cargo.lock` 分三路构建，再用两个 Windows 包组装独立桌面版。只有验证通过的包会上传到本次 Actions 记录。普通分支推送不触发构建。非发布构建没有写仓库或发布的权限，也不会访问游戏、玩家存档或本机服务。

拉取请求的 Windows Core 和 Linux 包使用 `ci` 配置，关闭链接时优化、增加并行代码生成单元并降低优化级别。性能对比请用手动构建或标签发布的 `production` 包。GPUI 始终使用独立工作区的 `release` 配置。

工作流按平台、工具链和构建配置分别缓存 Cargo 依赖。标签构建只读取可用缓存。每次运行都会重新打包并校验。

## Windows 桌面版

只需下载 `dtnext-<版本>-windows-x64-desktop.zip`，核对 SHA-256 后整体解压到非 C 盘的可写目录，双击 `start-gui.vbs`。不需要 Git、Rust 或源码。运行环境为 Windows x64、PowerShell 7 或以上版本（PATH 中有 `pwsh.exe`）、x64 Visual C++ 运行库和系统图形组件。未启用 VBScript 时可直接打开 `target\gpui\x86_64-pc-windows-msvc\debug\dtnext-gpui.exe`。详见包内 [README.txt](../../scripts/release/desktop/README.txt)。

桌面包不包含游戏客户端、游戏资产、安装状态、缓存、账号、管理令牌、存档或本机配置。可以在资源库导入已有的完整资源发布。从本机游戏目录准备资源还需要与客户端匹配的 `data/schemas` 和 `config/resources.toml` 列出的必需 JSON 目录，见[资源更新](../resource-updates.md)。桌面启动器不负责安装客户端桥。

## 本机管理包

只需要本机资源、服务端、存档、备份与导入及基建规划时，可在 Windows 的干净源码目录运行以下命令。它使用项目的 GNU 工具链和桌面 MSVC 工具链，核对宿主和版本，按两个工作区的锁文件构建。默认从本机 Windows SDK 定位 x64 着色器编译器，也可设置 `GPUI_FXC_PATH`。依赖已缓存时可加 `-Offline`。

```powershell
pwsh -NoProfile -File scripts/release/management.ps1 -RustVersion 1.99.1
```

取 `target/release-out` 中的 `dtnext-<版本>-windows-x64-management.zip` 和相邻的 `.sha256`，整包解压后双击 `start-gui.vbs`。首次启动在「本机资源」导入完整发布。管理包只打入服务端、资源打包器、基建规划器、GPUI 和所需运行文件，不附游戏资源或客户端桥，也不启动游戏。管理包和构建它的服务组件包仅供本地生成，GitHub 的四项发行清单保持不变。

## 产物清单

| 产物 | 内容 |
| --- | --- |
| `windows-x64-desktop.zip` | 服务端、资源打包器、基建规划器、[离线战斗规划器](../../tools/battle-plan/README.md)、客户端桥工具与 DLL、GPUI，以及桌面启动器、运行脚本、公开配置模板和使用说明。开发工具见 Core 包 |
| `windows-x64-core.zip` | Windows GNU 构建的服务端、资源工具、基建规划器、`dtnext-planner`、客户端桥，以及 bench、APK、协议生成、元数据和卫戍环境 CLI |
| `windows-x64-gpui.zip` | 独立 Windows MSVC 工作区构建的原生桌面 GUI |
| `linux-x64.tar.gz` | Linux x86-64 服务端和命令行工具，不含 GPUI 或 Windows 桥 |

所有包保留编译产物、对应的 `.version.json`、`build-manifest.json`、逐文件 SHA-256 和许可证说明。[桌面组装脚本](../../scripts/release/desktop.ps1) 核对两个输入包的哈希、提交、版本及组件指纹，从同一 Git 提交按文件清单提取运行文件，独立生成合并清单和校验和。包内保留 `target/` 布局，以兼容工具版本管理。

开发时可将 Core、GPUI 分包解压到同一标签的源码目录，操作前退出服务和桌面。Linux 执行文件在 `bin/`，运行服务仍需已准备的本地配置和资源。标签版本、Cargo 组件版本、客户端及游戏资源版本是四个独立概念，包名中的标签不改变游戏版本。

Windows Core 和 Linux 构建显式启用卫戍环境 CLI 的 Cargo 特性；其它平台及普通本地构建不改变默认特性。Linux 的元数据工具支持离线解析和 PE 检查，进程运行时子命令仅支持 Windows。

## 版本规则

DTNext 的首个项目版本为 `0.1.0`，Git 标签写作 `v0.1.0`。采用 `X.Y.Z`：日常修复和迭代只增加 `Z`（如 `0.1.0 → 0.1.1`）；仅在明确标记为「重大更新」的发布里增加 `Y`，并将 `Z` 归零（如 `0.1.3 → 0.2.0`）。不按提交数或构建次数自动升版。


## 从标签发布

1. CI 通过后，在仓库默认分支的已确认提交上创建稳定标签 `vMAJOR.MINOR.PATCH`，例如 `v1.2.0`，推送该标签。
2. 标签触发三路构建和桌面组装。独立发布任务检查标签格式、提交在默认分支历史中、四个压缩包的 SHA-256 和构建清单都匹配。任一环节失败就不创建 Release。
3. 全部通过后先创建 Release 草稿，上传四个包与统一的 `SHA256SUMS.txt`。上传成功才转为正式发布，不覆盖已有的同名版本。如果上传或发布中断，先检查是否留了草稿及已上传文件，不要改写已发标签。
4. 建议用 GitHub 仓库规则限制 `v*` 标签的创建、更新与删除权限，并保护默认分支。工作流使用仓库自带的 `GITHUB_TOKEN`，不需要长期 PAT；公开性沿用仓库可见范围。

下载后先核对外层压缩包哈希（Windows 用 `Get-FileHash -Algorithm SHA256`，Linux 用 `sha256sum -c SHA256SUMS.txt`），再取同一标签的包，不要混搭不同提交的 GUI 和服务。压缩包内另有每个文件的哈希，`.version.json` 记录它的 Cargo 版本、提交、目标平台、构建 profile 与 SHA-256，可用于桌面版本管理。校验和用于发现不完整或修改，不等于代码签名。

GitHub 托管任务只执行构建和安全的命令行启动检查，不启动服务、不安装游戏桥、不登录游戏。成功的 CI 不是客户端兼容性验收。
