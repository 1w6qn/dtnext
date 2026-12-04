# 玩家状态：分区、delta 与持久化

分区与槽树由 `dtnext-state` 管理，客户端增量由 [delta.rs](../../crates/dtnext-state/src/delta.rs) 编码并消费。历史存档字段表与内存估算见[旧清单](../archive/common-docs-2026-11-17/data/02-player-state.md)，具体样本见 [02b-save-shape](02b-save-shape.md)。

## 表示与归属

- `PlayerState` 由玩家所属分片独占，顶层键对应分区；不同玩家的可变状态独立。
- 初始数据保留共享原始 JSON 字节，深读或修改时惰性解析槽树；未修改分区复用字节。
- 分区可缺席，未知字段继续透传。JSON 字符串、数字、null、数组和对象按实际协议区分。
- `fork` 共享已有槽树及未解析的分区字节，实际写入时复制对应槽树。候选状态保留 delta 与持久化脏位，每次按需生成全量响应缓存。

低内存配置使用 `max_hot_players_per_shard = 1`，每分片只给最近访问的账号保留解析槽树和同步响应缓存，状态库缓存为 8 MiB。较早访问的驻留账号保留紧凑分区、客户端增量和持久化脏位。较大分区以 LZ4 压缩，读取时按需展开，未修改时复用已有压缩字节。缺省值 `0` 表示不限解析缓存，状态库缓存为 32 MiB。驻留账号总数由 `max_players_per_shard` 管理。已有持久化目录应沿用原 `shards` 值，改变分片数时须先迁移状态库和 WAL。

## 常用接口

| 意图 | 接口 |
| --- | --- |
| 导入种子或存档 | `from_save_json`、`from_save_shared` |
| 准备一次候选状态 | `fork` |
| 输出客户端全量 | `user_bytes` |
| 消费本次客户端变化 | `take_delta_json` 输出完整增量，`take_delta_fields` 为已有响应提供字段并支持指定必发路径 |
| 同步基建 | `write_building_delta_fields` 直接向响应写入完整 `building`、`event.building` 和待发变化，同时返回该增量能否缓存 |
| 清客户端脏位 | `clear_dirty` |
| 提取落库数据 | `take_persist_partitions`、`take_full_partitions` |
| 删除字段 | `remove_value`、`remove_value_with_delta`，按是否需要客户端删除投影选择 |

具体读写类型沿用目标规则附近的状态接口。直接替换整分区或绕开状态接口，可能漏掉脏位、删除投影或缓存失效。

## 两种脏位

客户端 delta 描述本次响应的变化，输出后会消费；持久化脏位描述尚需写入状态库的分区。两者分别维护，`clear_dirty` 或发送响应不能替代落库。

基建同步和普通响应共用删除投影。同一父路径的删除键在 `deleted` 中合为数组。响应夹带一次性删除或其他分区的增量时，分片只向本次请求发送这份响应。

## 隐藏分区 dnExt

`dnExt` 存放服务端扩展状态，参与 redb 持久化和 WAL 恢复，但不进入普通 `user_bytes` 或客户端 delta。待结算状态、内部基线等需要随玩家恢复的数据放在这里，避免发到客户端。

## 官服存档导入

### 通过账号密码登录导入

先用 `scripts/start-client.ps1 -Mode Private -EnableSaveImport` 启动本机私服和装有本项目桥的 PC 客户端。首次使用须让脚本构建新版桥。用 F8 切换到官服，停在原生登录界面，然后在仓库根目录运行：

```powershell
pwsh -NoProfile -File scripts/import-official-save.ps1 -Uid 1
```

看到登录提示后，在游戏的官方登录界面输入账号密码，完成客户端要求的验证并进入大厅。脚本预览本次登录取得的玩家存档，输入 `IMPORT` 后写入所选私服 UID。切回私服并登录即可加载。密码和验证只在官方客户端处理，脚本通过本机管理面提交玩家存档。使用其他 `WorkDir` 启动私服时，通过 `-LaunchPath` 指定对应的 `launch.state.json`。

### 从已有 JSON 导入

准备官服 `/account/syncData` 的完整 JSON 响应或其中的 `user` 对象。服务器启用 `log_dir`，并在 `[manage]` 配置 `readonly = false` 后，打开管理台 `/console`，在「玩家 → 导入官服存档」填写目标私服 UID、选择文件并预览。`single` 模式使用配置的 `server_uid`，`dev` 模式使用登录时的 UID。覆盖前退出该私服账号的客户端，导入后重新登录以拉取新存档。

导入以文件为基准整档创建或覆盖，`status.uid` 写为目标私服 UID。输入中的 `dnExt` 会丢弃，私服按常规加载规则修复必要字段。好友关系、邮件和支付订单在玩家存档之外。官服当前活动内进行中的会话可能依赖官服服务端状态。`seed_save` 仍是给缺少本地基线的玩家使用的启动模板。

管理 API 使用 `POST /admin/v1/players/{uid}/import-save?mode=preview|create|replace`，请求体为原始 JSON，上限 8 MiB。`preview` 返回来源账号信息及目标存档是否存在。`create` 只允许创建，`replace` 只允许覆盖已有存档，目标存在状态不匹配时返回 409。接口沿用管理 Bearer 凭据或带 CSRF 的管理会话。导入整档同步写入 WAL 后确认，恢复、快照和淘汰都会应用替换结果。

## 分片提交与恢复

准备态分支先在 fork 上执行规则和构造响应，再写 WAL 并替换当前状态。计算 WAL 分区差异时跳过内容仍然共享的分区，对其余候选分区比较实际值。部分旧分支仍有不同顺序，修改时看对应处理分支，不能仅凭状态 API 假定原子提交。

redb 保存按 uid／分区组织的基线，WAL 补充其后操作；种子用于缺失基线的初始化。启动时逐帧校验 WAL，按 uid 记录待重放帧的文件位置。物化该玩家时再读取并复验载荷。配置持久化目录、快照顺序及降级边界见[架构 §8](../design.md#8-持久化日志即事实)。

## 修改时关注

保留未涉及字段及既有 JSON 形状，明确本次修改需要哪种脏位和删除语义；随机、时间与遍历顺序保持可重放。实际缺口回到相关规则与分片处理，不从旧样本推定所有玩家具有相同字段或分区数量。
