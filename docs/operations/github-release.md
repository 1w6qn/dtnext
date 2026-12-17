# GitHub 自动构建与发布

[Check and release](../../.github/workflows/build-release.yml) 仅在推送新建的稳定版本标签 `vMAJOR.MINOR.PATCH` 时进行生产构建、打包和发布。Windows Core 和 Linux 使用 `production` 配置，GPUI 使用独立工作区的 `release` 配置。

分支推送、手动运行（包括选择已有标签）、更新标签和新建其他标签时，只在上述三个平台运行 `cargo check --locked`。创建或更新拉取请求不会额外触发检查。检查沿用各平台的发布组件和特性，不生成或上传发行包，也没有写仓库或发布的权限。删除分支或标签时跳过任务。

工作流使用固定版本的 Rust，主工作区、GPUI 和 xtask 各自使用已提交的 `Cargo.lock`。依赖按平台和工具链缓存，标签任务只读取可用缓存。

## 在本地复用发布命令

工作流和本地构建使用同一套 `cargo xtask release` 命令。运行 `cargo xtask release build --platform <平台> --toolchain <工具链>` 生成对应分包。只检查编译时追加 `--check`。在对应系统上选择与工作流匹配的工具链。

| 平台 | Rust 工具链 |
| --- | --- |
| `windows-x64-core` | `1.99.1-x86_64-pc-windows-gnu` |
| `windows-x64-gpui` | `1.99.1-x86_64-pc-windows-msvc` |
| `linux-x64` | `1.99.1-x86_64-unknown-linux-gnu` |

- `cargo xtask release desktop --directory <分包目录>` 从 Windows Core 和 GPUI 分包组装桌面包。组装管理包时使用对应的管理组件分包并加 `--management-only`。
- `cargo xtask release third-party` 生成第三方依赖说明。
- `cargo xtask release verify-assets --directory <发行目录> --tag <版本标签> --commit <提交哈希>` 核对四个压缩包、校验和与构建清单。

## Windows 桌面版

只需下载 `dtnext-<版本>-windows-x64-desktop.zip`，核对 SHA-256 后整体解压到非 C 盘的可写目录，双击 `start-gui.vbs`。无需安装 PowerShell、Git 或 Rust。运行环境为 Windows x64、x64 Visual C++ 运行库和系统图形组件。未启用 VBScript 时可直接打开 `target\gpui\x86_64-pc-windows-msvc\debug\dtnext-gpui.exe`。详见包内 [README.txt](../../tools/xtask/desktop/README.txt)。

桌面包不包含游戏客户端、游戏资产、安装状态、缓存、账号、管理令牌、存档或本机配置。可以在资源库导入已有的完整资源发布。从本机游戏目录准备资源还需要与客户端匹配的 `data/schemas` 和 `config/resources.toml` 列出的必需 JSON 目录，见[资源更新](../resource-updates.md)。完整桌面版自带客户端桥工具与代理加载器，可在检测到游戏安装后安装或更新客户端桥；不会安装或下载游戏本体和游戏资源。

## 本机管理包

只需要本机资源、服务端、存档、备份与导入及基建规划时，可在 Windows 的干净源码目录运行以下命令。它使用项目的 GNU 工具链和桌面 MSVC 工具链，核对宿主和版本，按两个工作区的锁文件构建。默认从本机 Windows SDK 定位 x64 着色器编译器，也可设置 `GPUI_FXC_PATH`。依赖已缓存时可加 `--offline`。

```sh
cargo xtask release management --rust-version 1.99.1
```

取 `target/release-out` 中的 `dtnext-<版本>-windows-x64-management.zip` 和相邻的 `.sha256`，整包解压后双击 `start-gui.vbs`。首次启动在「本机资源」导入完整发布。管理包只打入服务端、资源打包器、基建规划器、GPUI 和所需运行文件，不附游戏资源或客户端桥，也不启动游戏。管理包和构建它的服务组件包仅供本地生成，GitHub 的四项发行清单保持不变。

## 产物清单

| 产物 | 内容 |
| --- | --- |
| `windows-x64-desktop.zip` | 服务端、资源打包器、基建规划器、[离线战斗规划器](../../tools/battle-plan/README.md)、客户端桥工具、DLL 与代理加载器、GPUI，以及桌面启动器、公开配置模板和使用说明。开发工具见 Core 包 |
| `windows-x64-core.zip` | Windows GNU 构建的服务端、资源工具、基建规划器、`dtnext-planner`、客户端桥与代理加载器，以及 bench、APK、协议生成和元数据 CLI |
| `windows-x64-gpui.zip` | 独立 Windows MSVC 工作区构建的原生桌面 GUI |
| `linux-x64.tar.gz` | Linux x86-64 服务端和命令行工具，不含 GPUI 或 Windows 桥 |

所有包保留编译产物、对应的 `.version.json`、`build-manifest.json`、逐文件 SHA-256 和许可证说明。`cargo xtask release desktop` 核对两个输入包的哈希、提交、版本及组件指纹，从同一 Git 提交按文件清单提取运行文件，独立生成合并清单和校验和。包内保留 `target/` 布局，以兼容工具版本管理。

开发时可将 Core、GPUI 分包解压到同一标签的源码目录，操作前退出服务和桌面。Linux 执行文件在 `bin/`，运行服务仍需已准备的本地配置和资源。标签版本、Cargo 组件版本、客户端及游戏资源版本是四个独立概念，包名中的标签不改变游戏版本。

Windows Core 和 Linux 包均使用 `contract-gen type-map` 提取客户端类型映射。Linux 的元数据工具支持离线解析和 PE 检查，进程运行时子命令仅支持 Windows。

## 版本规则

DTNext 的首个项目版本为 `0.1.0`，Git 标签写作 `v0.1.0`。采用 `X.Y.Z`：日常修复和迭代只增加 `Z`（如 `0.1.0 → 0.1.1`）；仅在明确标记为「重大更新」的发布里增加 `Y`，并将 `Z` 归零（如 `0.1.3 → 0.2.0`）。不按提交数或构建次数自动升版。


## 从标签发布

1. CI 通过后，在仓库默认分支的已确认提交上创建稳定标签 `vMAJOR.MINOR.PATCH`，例如 `v1.2.0`，推送该标签。
2. 标签触发三路构建和桌面组装。独立发布任务检查标签格式、提交在默认分支历史中、四个压缩包的 SHA-256 和构建清单都匹配。任一环节失败就不创建 Release。
3. 全部通过后先创建 Release 草稿，上传四个包与统一的 `SHA256SUMS.txt`。上传成功才转为正式发布，不覆盖已有的同名版本。如果上传或发布中断，先检查是否留了草稿及已上传文件，不要改写已发标签。
4. 建议用 GitHub 仓库规则限制 `v*` 标签的创建、更新与删除权限，并保护默认分支。工作流使用仓库自带的 `GITHUB_TOKEN`，不需要长期 PAT；公开性沿用仓库可见范围。

下载后先核对外层压缩包哈希（Windows 用 `certutil -hashfile "<压缩包路径>" SHA256`，Linux 用 `sha256sum -c SHA256SUMS.txt`），再取同一标签的包，不要混搭不同提交的 GUI 和服务。压缩包内另有每个文件的哈希，`.version.json` 记录它的 Cargo 版本、提交、目标平台、构建 profile 与 SHA-256，可用于桌面版本管理。校验和用于发现不完整或修改，不等于代码签名。

GitHub 托管任务只执行构建和安全的命令行启动检查，不启动服务、不安装游戏桥、不登录游戏。成功的 CI 不是客户端兼容性验收。
