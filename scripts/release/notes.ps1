#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$')][string]$Repository,
    [Parameter(Mandatory)][ValidatePattern('^v\d+\.\d+\.\d+$')][string]$Tag
)
$base = "https://github.com/$Repository/releases/download/$Tag"
@"
## [下载 Windows x64 桌面完整版（推荐）]($base/dtnext-$Tag-windows-x64-desktop.zip)

此版可打开工具箱、管理存档和启动已安装的游戏。游戏、游戏资源和账号不随包提供。[安装与求助](https://github.com/$Repository/blob/$Tag/README.md) · [校验文件]($base/SHA256SUMS.txt)

<details>
<summary>其他版本（不能单独启动游戏）</summary>

- [Windows 本机管理版]($base/dtnext-$Tag-windows-x64-management.zip)：管理资源、服务、存档与基建，不含游戏启动组件。
- [Windows CLI]($base/dtnext-$Tag-windows-x64-core.zip) · [Linux CLI]($base/dtnext-$Tag-linux-x64.tar.gz)：命令行和服务端工具，无游戏启动界面。
- [桌面开发组件]($base/dtnext-$Tag-windows-x64-gpui.zip)：仅用于开发组装，不能单独使用。

</details>
"@
