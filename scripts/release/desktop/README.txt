DoctorateNext Windows 桌面版

文件名含 windows-x64-management 的本机管理版提供本机资源、服务端、存档、备份与导入、基建规划。首次打开后在「本机资源」导入已有发布。该版本不启动游戏，不包含客户端桥和开发工具。保留根目录的 build-manifest.json，桌面用它识别版本。

1. 使用 64 位 Windows，安装 PowerShell 7（pwsh.exe 可从 PATH 启动）和 Microsoft Visual C++ x64 运行库。双击入口使用 Windows Script Host 和 VBScript。
2. 将整包解压到 D 至 Z 盘的独立可写目录，如 D:\DoctorateNext。双击 start-gui.vbs。系统未启用 VBScript 时，也可以直接运行 target\gpui\x86_64-pc-windows-msvc\debug\dtnext-gpui.exe，仍需安装 PowerShell 7。
3. 在资源库导入已校验的完整资源发布。若需从本机客户端准备资源，先按 config\resources.toml 准备匹配版本的 data\schemas 和各必需 JSON 目录。客户端、游戏资产、客户端桥安装记录和账号数据均由使用者自行准备。启动桌面不会安装客户端桥。
4. 版本和文件指纹见 build-manifest.json、SHA256SUMS.txt。scripts 目录供桌面内部调用。需要重新构建时请另取相同版本的项目源码。
5. 桌面设置和本机存档在 run\native-gpui，默认资源库在 data\resources。升级前退出游戏、服务和桌面，备份本机数据及自行修改的配置。不要把使用过的目录重新分发给他人。
