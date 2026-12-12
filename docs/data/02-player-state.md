# 玩家状态：分区、delta 与持久化

分区与槽树由 `dtnext-state` 管理，客户端增量由 [delta.rs](../../crates/dtnext-state/src/delta.rs) 编码并消费。存档字段样本见 [02b-save-shape](02b-save-shape.md)。

## 表示与归属

- `PlayerState` 由玩家所属分片独占，顶层键对应分区；不同玩家的可变状态独立。
- 初始数据保留共享原始 JSON 字节，深读或修改时惰性解析槽树；未修改分区复用字节。
- 分区可缺席，未知字段继续透传。JSON 字符串、数字、null、数组和对象按实际协议区分。
- `fork` 共享分区索引、分区名及其 JSON 编码、已有槽树和未解析的分区字节。新增分区时按需复制索引。修改嵌套字段时，只复制写入路径上仍共享的对象，其他子树继续共享。候选状态保留 delta 与持久化脏位，每次按需生成全量响应缓存。

低内存配置使用 `max_hot_players_per_shard = 1`，每分片只给最近访问的账号保留解析槽树和同步响应缓存，状态库缓存为 8 MiB。较早访问的驻留账号保留紧凑分区、客户端增量和持久化脏位。较大分区以 LZ4 压缩，读取时按需展开，未修改时复用已有压缩字节。缺省值 `0` 表示不限解析缓存，状态库缓存为 32 MiB。驻留账号总数由 `max_players_per_shard` 管理。同一格式的实例应沿用原 `shards` 值；不要对旧格式目录更改 `shards` 后尝试打开。此版本用新的隔离目录，不执行旧库迁移。

## 常用接口

| 意图 | 接口 |
| --- | --- |
| 导入种子或存档 | `from_save_json`、`from_save_shared` |
| 准备一次候选状态 | `fork` |
| 补齐缺失字段 | `set_if_missing` 保留显式 null，`set_if_missing_or_null` 同时补齐 null。两者仅在需要写入时构造默认值，沿用 `set_value` 的路径检查和脏位处理 |
| 输出客户端全量 | `user_bytes` |
| 消费本次客户端变化 | `take_delta_json` 输出完整增量，`take_delta_fields` 为已有响应提供字段并支持指定必发路径 |
| 同步基建 | `write_building_delta_fields` 直接向响应写入完整 `building`、`event.building` 和待发变化，同时返回该增量能否缓存 |
| 清客户端脏位 | `clear_dirty` |
| 提取落库数据 | `take_persist_partitions`、`take_full_partitions` |
| 删除字段 | `remove_value`、`remove_value_with_delta`，按是否需要客户端删除投影选择 |

具体读写类型沿用目标规则附近的状态接口。直接替换整分区或绕开状态接口，可能漏掉脏位、删除投影或缓存失效。

## 两种脏位

客户端 delta 描述本次响应的变化，输出后会消费；持久化脏位描述尚需写入状态库的分区。两者分别维护，`clear_dirty` 或发送响应不能替代落库。

基建同步和普通响应按最终状态生成删除投影。同一父路径的删除键在 `deleted` 中合为数组，同一响应内恢复的键归入 `modified`。当前 PC 客户端先合并修改，再执行删除。同一节点只能表示子路径对象或删除键数组，因此跨层冲突的删除留待后续增量，投递前重新核对路径当前是否仍应删除。全量同步直接覆盖终态并清除待发记录。响应夹带删除或其他分区的增量时，分片只向本次请求发送这份响应。

## 隐藏分区 dnExt

`dnExt` 存放服务端扩展状态，参与 redb 持久化和 WAL 恢复，但不进入普通 `user_bytes` 或客户端 delta。待结算状态、内部基线等需要随玩家恢复的数据放在这里，避免发到客户端。

## 本机新角色

注册本机账号不会建角色。通过本机账号的协议和实名要求后，`/account/login` 建立游戏会话；首次有效的 `/account/syncData` 初始化新建的无种子角色。建档前验证内容包的等级理智表和 0-1。初始理智取等级 1 上限，登记时间和秘书阿米娅的获取时间取服务端业务时间；不把任何关卡或教程标成已完成，也不把最小测试种子的占位物品当成开局奖励。保底随新档建立，不会在重登时重置。

初始昵称为空。PC 客户端 `LoginViewController.EventOnNamed` 在未命名时调用 `/user/bindNickName`；写入后重试同名幂等，不同名须使用改名流程。角色初始化和命名通过所属分片持久化，重登或重启不会重复创建；旧档、导入档和配置了种子的档不触发这套流程。未采集官服全新角色的完整首包，确切初始资产、赠品和教程分支不作为已对齐项。

停服后可用 `dtnext --inspect-save-snapshot <分片目录>/state.redb` 核对最近已提交快照。`progress` 包含建档和刷新时间、是否命名、本机建档阶段、0-1、TR-1、0-2 与 1-7 开战和通关次数、录像标记及是否存有非空录像数据，以及各组任务已领奖数量。建档阶段不代表教程已完成。所有分区取自同一只读事务，不重放尾部 WAL。

单个可选分区超过 8 MiB 或读取失败时，`unavailablePartitions` 按分区名分别标记 `tooLarge` 或 `readFailed`。其余分区仍可查看。例如 `dnExt` 超限时保留关卡开战与通关次数，单人续局状态未知。已置录像标记但无法核对正文时，`replayAvailable` 为 `null`。`dungeon` 超限时仍可读取建档阶段和单人续局。核心分区超限或损坏会使整次读取失败。

## 官服存档导入

### 桌面「官服账号」页（手机号密码直连官服）

「官服账号」页用手机号密码向官服换一次只读会话，再读取 `/account/syncData`，不需要运行游戏或安装客户端桥。读取到的账号数据写入 `run/native-gpui/official/syncData.json`，会话写入同目录的 `session.json`；密码只经环境变量交给子进程，不写入磁盘、不进入命令行与日志，登录成功后输入框即清空。页面上依次可以：

- 用「到存档页导入」把刚读取的存档带进「备份与导入」，由原有预览、覆盖前备份和确认流程写入目标私服 UID（语义见下文「从已有 JSON 导入」）。
- 查看当前卡池与自己的保底计数（游戏存档不包含逐抽历史），并用「导出当前卡池详情」把开放池的 `getPoolDetail` 结果写到 `run/native-gpui/official/gacha/gacha_detail_table.json`；该快照是[资源更新](../resource-updates.md#可选官服会话同步)里卡池详情的来源。
- 用「查询官服寻访记录」打开[鹰角官网个人中心](https://ak.hypergryph.com/user/headhunting)。官网登录独立于游戏会话；可查看近 90 天逐抽记录，最新记录可能延迟约 30 分钟。此入口不会传递桌面登录凭证。
- 用「导出录像」向 `/quest/getBattleReplay` 取某一关已保存的原生录像，写出 `BattleReplay.zip` 与 `default_entry` 里的 Journal JSON，可直接在「回放检查」打开。

会话有效时可免密码刷新；失效后需重新登录。换号登录只有在新账号同步成功后才会替换本机会话和存档；「退出登录」删除本机会话与账号数据。对应命令（密码走环境变量）：

```powershell
$env:DTNEXT_OFFICIAL_PASSWORD = '...'
data-package official login  --phone <手机号> --out run/native-gpui/official --package data/resources/releases/<id>/pkg/<hash>
data-package official sync   --session run/native-gpui/official/session.json --out run/native-gpui/official --package <同上>
data-package official pools  --session run/native-gpui/official/session.json --package <同上> --out run/native-gpui/official
data-package official replay --session run/native-gpui/official/session.json --stage 1-7 --package <同上> --out run/native-gpui/official/replays/1-7
```

这些命令只发只读请求：不结算、不领奖、不改账号状态。协议与端点依据 checkin 的三段登录（手机号密码 → OAuth → u8 getToken → `/account/login`）。此入口支持手机号密码登录；扫码或短信验证码登录仍需下面的客户端桥路径。

### 用客户端桥导入（游戏内登录）

先用 `scripts/start-client.ps1 -Mode Private -EnableSaveImport` 启动本机私服和装有本项目桥的 PC 客户端。首次使用须让脚本构建新版桥。用 F8 切换到官服，停在原生登录界面，然后在仓库根目录运行：

```powershell
pwsh -NoProfile -File scripts/import-official-save.ps1 -Uid 1
```

看到登录提示后，在游戏的官方登录界面输入账号密码，完成客户端要求的验证并进入大厅。脚本预览本次登录取得的玩家存档，输入 `IMPORT` 后写入所选私服 UID。切回私服并登录即可加载。密码和验证只在官方客户端处理，脚本通过本机管理面提交玩家存档。使用其他 `WorkDir` 启动私服时，通过 `-LaunchPath` 指定对应的 `launch.state.json`。

「玩法工具 → 战斗求解／回放检查」的官服导入卡片走同一条桥路径，用于扫码登录，或需要读取本次刚在游戏中打开的那份录像时。

### 从已有 JSON 导入

准备官服 `/account/syncData` 的完整 JSON 响应或其中的 `user` 对象。服务器启用 `log_dir`，并在 `[manage]` 配置 `readonly = false` 后，打开管理台 `/console`，在「玩家 → 导入官服存档」填写目标私服 UID、选择文件并预览。`single` 模式使用配置的 `server_uid`，`dev` 模式使用登录时的 UID。覆盖前退出该私服账号的客户端，导入后重新登录以拉取新存档。

导入以文件为基准整档创建或覆盖，`status.uid` 写为目标私服 UID。输入中的 `dnExt` 会丢弃，私服按常规加载规则修复必要字段。好友关系、邮件和支付订单在玩家存档之外。官服当前活动内进行中的会话可能依赖官服服务端状态。`seed_save` 仍是给缺少本地基线的玩家使用的启动模板。

管理 API 使用 `POST /admin/v1/players/{uid}/import-save?mode=preview|create|replace`，请求体为原始 JSON，上限 8 MiB。`preview` 返回来源账号信息及目标存档是否存在。`create` 只允许创建，`replace` 只允许覆盖已有存档，目标存在状态不匹配时返回 409。接口沿用管理 Bearer 凭据或带 CSRF 的管理会话。导入整档同步写入 WAL 后确认，恢复、快照和淘汰都会应用替换结果。

## 分片提交与恢复

玩家结果先在 fork 上计算规则与原生响应；持久化已生效的状态结果后发布候选态。分类钱包、顶层库存和关卡进度树 `dungeon.stages` 不能通过普通路径写入；受信任的种子和持久化恢复使用显式整分区接口。附属数据库的跨玩家协调仍需要单独的持久化决定和可重试收据，不是同一个状态对象的原子操作。

redb 和 SQLite 保存按 uid／分区组织的内部版本化基线，应用 WAL 补充其后的状态结果。新账号先冻结初始化快照；恢复现有账号不重新运行种子、玩法规则或内容表。启动时验证 WAL，按 uid 记录需恢复帧的位置，物化读取时复验载荷。持久化目录与快照边界见[架构 §8](../design.md#8-持久化日志即事实)。

## 修改时关注

保留未涉及字段及既有 JSON 形状，明确本次修改需要哪种脏位和删除语义；随机、时间与遍历顺序保持可重放。实际缺口回到相关规则与分片处理，不从旧样本推定所有玩家具有相同字段或分区数量。
