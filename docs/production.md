# 生产构建与启动

面向提供自管账号的服务。仓库的本机开发样例、`single`、`dev` 和 PC 启动器都不是公网部署配置。

## 构建

从仓库根目录运行：

```powershell
pwsh -NoProfile -File scripts/build.ps1 -Production
# 已缓存锁定依赖时，可追加 -Offline
```

仅构建 `dtnext` 和 `data-package`，使用锁定依赖并打印真实产物路径、字节数及 SHA-256。默认在 `target/production/`（跨目标或设置 `CARGO_TARGET_DIR` 时看实际输出）。部署一对来自同一次构建的产物。其他平台可使用：

```sh
cargo build --locked --profile production -p dtnext-bin -p data-package
```

`production` 保持原 release 已有的 3 级优化、ThinLTO、单 codegen unit 和 panic abort，同时移除交付二进制的符号，不使用本机专用 CPU 指令集。首次编译仍需要完整构建依赖；只构建两个目标避免编译桥、基准和内部工具。剥离符号不等于提高请求吞吐；没有吞吐数据时不做性能倍数承诺。需要符号排查时用原 `release` 或另行保留受控诊断构建。不要将构建产物与运行数据打进同一个可覆盖目录。

## 生产配置

复制 [生产样例](../config/dtnext.production.example.toml) 为 `config/dtnext.production.local.toml`。至少核对：

1. **账号**：使用 `managed`。将网关占位 URL 换成自己控制的已验证服务，通过部署环境提供 pepper 和网关令牌，不写入 TOML，保持已有账号库的 pepper 不变。账号服务依赖、接口和上线限制见 [自管账号](data/user-accounts.md)。
2. **监听**：游戏 HTTP 绑定 `127.0.0.1`，公网只经可信 TLS 反代。不要公开游戏原端口、管理端口、开发控制台或账号网关。反代为注册、登录、发码配置限流，不记录凭据、验证码或证件请求正文。联机 TCP 为另一条接入链路，样例不对外开放；要对外使用，单独验证网关、主机名和防火墙，不只改游戏 HTTP 地址。
3. **状态**：用专用非管理员账号运行；固定工作目录，确保 `run/production` 下账号库、配置库、社交库和分片目录可写且互不共用。以一致快照备份数据库、WAL 和账号 pepper。真实实例首次迁移前核对源路径和目标是否已存在，不得用样例覆盖。
4. **资源**：启动不联网更新，要求已验证的发布。后台候选准备和生产实例分离；把确认过的不可变发布移交到指定资源库，记录上一份上线 ID。客户端二进制或分发变化按 [资源准备及回退](resource-updates.md) 验收。

样例关闭抓包采集和导入，并要求玩家分片存储在启动时全部可用；不要把启动前检查当成运行期存储健康保证。管理监听、Lua 控制台、免费现金购买、外部支付、插件仓库、客户端资源分发也关闭。若只需要管理界面，在私有管理通道启用回环绑定并从只读开始。不要用生产样例直接替换本机开发配置。

## 检查与切换

```powershell
./target/production/dtnext.exe --config config/dtnext.production.local.toml --check-config
# 在隔离实例验收后，把已验证的发布 ID 写入部署命令：
$releaseId = '替换为已验证发布的 64 位 ID'
./target/production/dtnext.exe --config config/dtnext.production.local.toml --resource-release $releaseId
```

带 `--resource-release` 的命令才会启动服务。配置检查不读密钥、不验证账号网关网络，也不等于客户端接入验收。上线前用隔离账号验证 TLS、登录、`syncData`、关停恢复及所需的联机路径；启动后还要确认实际监听和发布 ID。由进程管理器以前台方式运行并做正常退出，不用强杀作为部署流程。回退时成套恢复服务二进制、发布 ID 和版本相关 profile；如果失败版本已经写过存档，先验证旧服务可读当前 WAL，不要把资源回退当成状态回滚。
