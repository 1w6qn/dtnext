# 资源自动更新实施与验证（2026-11-17）

## 实现结果

- `data-package update`：官方 Windows 版本发现、热更清单与 anon bundle 下载、缓存完整性验证、Excel 构建和索引、辅助资源合并、SHA-256 不可变发布及原子 current 指针。
- `--watch <秒>`：周期准备新发布，最小间隔 60 秒；失败保留旧发布。
- 服务端 `[resource_update]`：启动前更新与校验，默认失败使用先前已校验发布；required 模式拒绝失败；内容包与辅助资源在重启时一起应用。
- 商店／卡池／凭证／危机资源：目录、可信单文件 URL／快照源，以及可选的专用官服会话；配置行与发布标记一笔 redb 事务提交，同发布不重复覆盖。
- 官方会话：八类商店账号视图及当前开放池详情，独占锁、原子序号预留、不确定结果停止；不登录、不自动读取客户端凭据。
- 发布与启动共享 JSON 形状校验，包内文件引用必须全部受发布摘要覆盖。客户端版本与 schema 漂移时保守停止发布。

使用、配置与回滚说明见 [资源自动更新](../resource-updates.md)。

## 实际验证

本轮未新增自动化测试，按仓库约定执行构建、手工更新和隔离服务请求。

| 项目 | 实际结果 |
| --- | --- |
| 受影响目标构建 | 当前完整工作区 `cargo build -p data-package -p dtnext-bin` 通过 |
| 官方完整下载与构建 | 资源版本 `26-11-13-06-34-18-84612175`，客户端 `2.7.91`；下载 152 个 bundle；63/63 表；258 个索引、103299 条索引记录；`verify` 无坏表／坏索引 |
| 包版本 | `690cf02040c4e55c69f8e2d685cd838704074584d1dc94b48aa7594b85575ea3` |
| 资源发布 | `c76d6d9f819b028604db4adc7e060a571afa2e508fbf6d9575b6e8d4da16e7d4`，包含 34 份辅助 JSON |
| 重复更新 | 约 5982 ms；复用已校验内容包；发布 ID 和 current 内容不变 |
| 失败保留 | 缺失 JSON 源退出 1；原 current 内容不变；服务 `required=false` 可回退已校验发布并启动 |
| 错误结构拒绝 | `GPGoodList` 的 `monthlySub=null` 退出 1，明确报告字段必须为数组，原 current 内容不变；最终完整发布再次校验通过 |
| 配置库应用 | 首次更新 34 行，重复启动更新 0 行，保留已有库并使用同发布标记 |
| 隔离服务读取 | `account/syncData` result=0；`shop/getLowGoodList` 返回 3 组、37 商品；管理健康接口 status=ok |
| 损坏发布 | 修改副本 release.json，服务退出 1，报告 manifest hash mismatch |
| 强制更新 | `required=true` 且更新器失败，服务退出 1 |
| 新旧包混用 | 显式指定旧 `7b477ef3…` 包，服务退出 1，明确拒绝与当前发布配置混用 |

隔离服务使用 `tmp/resource-update-evidence/` 下的配置库、社交库和 WAL，端口 18861/18862；验证后已结束本轮进程。首次未配置 WAL 的隔离请求返回 503；补齐隔离 `log_dir` 后请求通过，未为此修改业务代码。没有修改正在运行的玩家会话或实际玩家存档。

原始本机证据保留于忽略目录：`tmp/resource-update-live.log`、`tmp/resource-update-repeat.log`、`tmp/resource-update-build.log`、`tmp/resource-update-evidence/`。schema 从本机已有的 `DoctorateTs/scripts/vendor/fbs-schemas` 复制至被忽略的 `data/schemas`，未把第三方 schema 作为本轮源码提交。

## 限制与未验证范围

- 没有用户提供的专用官服会话，未对八种商店同步和新池详情执行真实认证请求。默认 34 份辅助资源来自本机已有快照，不宣称已刷新到官方当前在售库存；需要配置会话或可信资源源后才能持续获取新的辅助数据。
- 未执行真实游戏客户端登录、购买或抽卡；未验证长时间 `--watch` 运行及生产服务重启。当前服务内不进行资源热切换。
- 为确保只提交本轮内容，另将本轮改动覆盖到干净 HEAD 快照构建：资源更新工具可编译，服务端遇到 17 项既存肉鸽响应函数／生成契约不匹配错误（例如 `rlv2_node_mission_give_up_body`）。相关分片和生成代码不在本轮变更内；当前工作区已有的其他修复参与构建时通过。本轮没有把那些既有未提交修复带入提交。日志：`tmp/resource-update-commit-build.log`。
- Windows 原子文件替换和当前配置路径已实测；跨平台运行、断电耐久与 schema 字段语义升级尚未核验。
