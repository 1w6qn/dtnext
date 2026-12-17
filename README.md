# DoctorateNext

在 Windows 上用一个工具箱启动已安装的明日方舟、管理本机存档、看历史活动和安排基建。项目不提供游戏、官方账号或游戏资源。

[下载 Windows x64 桌面完整版](https://github.com/1w6qn/dtnext/releases/latest) · [其他版本与构建说明](docs/operations/github-release.md#产物清单)

<!-- desktop:start -->
## 怎么装

1. 从对应版本的发行页下载桌面完整版和 SHA256SUMS.txt，核对压缩包的 SHA-256。只需要管存档和基建时可选管理版，它不能启动游戏。
2. 将整个压缩包解压到本机可写的新文件夹，双击根目录的 DoctorateNext.exe。无需另装 PowerShell，也不用改 PATH。若缺少 Visual C++ 运行库，按提示打开微软页面，安装 x64 版后重试。
3. 升级不要覆盖解压。把新 ZIP 和同版 SHA256SUMS.txt 放在一起，在「构建版本 → 选择升级包」核对后确认。退出游戏、服务和桌面，再双击原入口切换。可在同一页退回上一版；窗口打不开时按住 Shift 双击原入口。
4. 更换程序不回退存档。不要分享用过的整个文件夹。

## 怎么玩

- **开始游戏**：核对检测到的目录与 PC 版本。若有多个安装，点选一个。选择服务器和存档；用本机服务前，先确认对应资源和客户端组件可用。
- **本机资源**：优先使用已安装游戏的匹配资源；缺少文件时，导入同一客户端和资源版本的完整发布，不要混用几个版本。
- **只想规划**：在「基建规划」选本机存档，或在完整版「战斗规划」选关卡。查看方案不会直接改档。

## 怎么求助

只需写三件事：用的版本、实际发生了什么、你原本希望看到什么。打不开时可写压缩包的文件名。

如需附诊断，在「操作记录」选中出错的那一步，点「预览脱敏诊断」，去掉不想分享的字段再「导出到本机」。文件不会自动上传。不要发账号凭据、管理令牌、完整存档或整份日志。
<!-- desktop:end -->

[反馈问题](https://github.com/1w6qn/dtnext/issues/new?template=player-journey.yml) · [查看已有反馈](https://github.com/1w6qn/dtnext/issues) · [桌面操作与快捷键](docs/gui-design.md#windows-原生桌面控制台) · [资源准备](docs/resource-updates.md) · [版本覆盖与限制](docs/audit/README.md)

## 从源码运行

在仓库根目录用 PowerShell 7+ 执行 `./dev.ps1 run gui` 打开开发版桌面，或用 `./dev.ps1 run` 只启动服务端。工具链与参数见[开发约定](AGENTS.md#按需构建与检查)、[配置](docs/configuration.md)和[代码导航](docs/README.md)。
