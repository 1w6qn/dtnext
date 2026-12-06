# GitHub 自动构建与发布

[Build and release](../../.github/workflows/build-release.yml) 在普通分支提交、拉取请求和手动运行时，使用固定版本的 Rust 与两个 `Cargo.lock` 构建三种产物，只把验证通过的包上传到本次 Actions 记录。普通 CI 没有写仓库或发布的权限，也不会访问游戏、玩家存档或本机服务。

| 产物 | 内容 |
| --- | --- |
| `windows-x64-core.zip` | Windows GNU 构建的服务端、资源工具、基建规划器、求解器、客户端桥，以及 bench、APK、协议生成、元数据和卫戍环境 CLI |
| `windows-x64-gpui.zip` | 独立 Windows MSVC 工作区构建的原生桌面 GUI |
| `linux-x64.tar.gz` | Linux x86-64 服务端和命令行工具，不含 GPUI 或 Windows 桥 |

包中只有编译产物、对应的 `.version.json`、`build-manifest.json`、SHA-256 和许可证说明。不包含游戏客户端、安装文件、缓存、资源库、配置、任何账号信息或存档；使用时单独准备相容资源和本地配置。Windows 两个包保留仓库预期的 `target/` 路径，把对应标签的同一份源码检出到非 C 盘，确认服务、GUI 已退出后再解压到仓库根目录，运行 `start-gui.cmd`。桌面依赖系统图形组件及 x64 Visual C++ 运行库。Linux 执行文件在 `bin/`，运行服务仍需已准备的本地配置和资源。标签版本、Cargo 组件版本、客户端及游戏资源版本是四个独立概念；包名中的标签不改变游戏版本。

## 从标签发布

1. CI 通过后，在仓库默认分支的已确认提交上创建稳定标签 `vMAJOR.MINOR.PATCH`，例如 `v1.2.0`，推送该标签。
2. 标签触发三路构建。独立发布任务检查标签格式、提交在默认分支历史中、三个压缩包的 SHA-256 和构建清单都匹配。一个平台失败就不创建 Release。
3. 全部通过后先创建 Release 草稿，上传三个包与统一的 `SHA256SUMS.txt`。上传成功才转为正式发布，不覆盖已有的同名版本。如果上传或发布中断，先检查是否留了草稿及已上传文件，不要改写已发标签。
4. 建议用 GitHub 仓库规则限制 `v*` 标签的创建、更新与删除权限，并保护默认分支。工作流使用仓库自带的 `GITHUB_TOKEN`，不需要长期 PAT；公开性沿用仓库可见范围。

下载后先核对外层压缩包哈希（Windows 用 `Get-FileHash -Algorithm SHA256`，Linux 用 `sha256sum -c SHA256SUMS.txt`），再取同一标签的包，不要混搭不同提交的 GUI 和服务。压缩包内另有每个文件的哈希，`.version.json` 记录它的 Cargo 版本、提交、目标平台、构建 profile 与 SHA-256，可用于桌面版本管理。校验和用于发现不完整或修改，不等于代码签名。

GitHub 托管任务只执行构建和安全的命令行启动检查，不启动服务、不安装游戏桥、不登录游戏。成功的 CI 不是客户端兼容性验收。
