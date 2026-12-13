# /mailCollection 路由检查与验证（2026-11-16）

状态：**已完成，1 / 1 条路由**：`POST /mailCollection/getList`。当前实现与客户端兼容性已验证；官方精确解锁触发时机仍未证实。

## 依据与原缺陷

原生 `MailCollectionGetListResponse`（PC 元数据 `dump.cs` 约 130362 行）通过 `[JsonProperty]` 将 `collections` 映射到 `unlockIdList`、`extra` 映射到 `extraData`。这两个 wire 键原本正确，无需改名。

原实现把 `display_meta_table.MailArchiveData.MailArchiveInfoDict` 的全部 92 个目录 Key 返回给每个玩家，导致没有任何收藏历史的空邮箱账号也显示全部解锁。内容包是展示目录，不能代替玩家所有权。[官方历史采样](../research/official-behavior-lab.md) E4 仅见 3 项真实收藏，也否定了目录全解锁行为；读信前后的官方对照实验尚未完成。

## 修复

- `MailCollectionSnapshot` 显式携带 UID，只读取该玩家状态和对应 `mail:<uid>` 邮箱。
- 所有权存于隐藏分区 `dnExt.mailCollection.collections`，不进入客户端全量或 delta。
- 当前实现选择在成功阅读／领取带 `collectionId` 的邮件时记录收藏；和奖励、领取标记一起原子提交。兼容旧的已读／已领邮件历史，查询时合并历史与账本，去重并保持确定顺序。
- 删除已读邮件前保留其收藏；删除后和冷启动后均不丢失。空历史返回 `collections:[]`，不再返回整个目录。
- 按领取前后的收藏集合差异判定新解锁，避免跨邮件类型同编号造成重复提示。新解锁随成功响应发送 `pushMessage:[{path:"unlockMailCollection",payload:{collectionId:"..."}}]`；重复领取不重复推送。`extra:[]` 保留。
- 已持有的 ID 不按服务端展示目录过滤。实测服务端目录有 92 项、客户端有 94 项；客户端认识而服务端目录缺失的 `mail_thxfes_2026_1` 原先会被错误过滤，现可正常保留、反序列化并在重启后恢复。
- 没有证据确认请求字段 `from` 具有筛选语义，未添加猜测性过滤。

主要实现：`crates/dtnext-shard/src/lib.rs::mail_collection_snapshot`、`mail_commit` 和邮件收藏历史辅助函数；网络入口位于 `crates/dtnext-net/src/server.rs`。

## 验证

本域与 `/mail` 共用隔离存档和验证证据，完整结果见[邮件报告](mail-2026-11-16.md)。

- 77 项边界检查中的收藏鉴权、只读和失败不变检查通过；单领／批领无效附件不会新增收藏或留下部分发奖。
- 17 个原生成功流程覆盖旧历史兼容、空信阅读解锁、附件领取解锁、删除后保留及幂等；`MailCollectionGetListResponse` 原生解码得到正确 `unlockIdList` 和空 `extraData`。
- 副本恢复前后集合均为 `mail_callback_2021_CB`、`mail_summer_2026_1`、`mail_thxfes_2026_1`；冷启动后真实客户端进入主页并读到相同 3 项，包含服务端目录外已拥有的 ID。
- 原始环境在验证期间保持离线，恢复前四个状态文件哈希相同；恢复后、登录前 10 个分区与原快照相同。原始邮箱无历史，现正确返回 0 项收藏，而非旧逻辑的全部 92 项。
- 最终原始客户端进入主页并同步成功，Overlay 隐藏；原生读取邮箱和收藏均为 0，登录仅更新 `lastOnlineTs`，资产和其余检查分区不变。
- 损坏邮箱行返回 500，原字节保留，不伪造收藏，也不重建种子邮箱。

关键证据：`collections-before-fix.json`、`archive-catalog-compatibility.json`、`client-successes.json`、`atomic-rejection-after-fix.json`、`persistence-result.json`、`cold-native-restoration.json`、`original-restoration-before-login.json`、`original-restoration-final.json`、`verification.json`，均位于 `run/client-service/mail-2026-11-16/`。

## 已知限制

“成功阅读／领取时解锁”是当前实现选择，原生结构及现有官方采样只能证明收藏是玩家状态，不能证明官方精确触发时机。`extra` 的非空来源未有证据，仍返回空列表；未编造运营奖励或额外收藏内容。未做强制崩溃／断电实验，未进行官方账号操作。验证仅使用本地隔离 UID `1`，跨玩家隔离已做静态审查，没有进行双真实客户端的运行对照。

最终服务构建与 `/mail` 相同；生产构建、契约生成检查通过，未新增永久自动化测试、未运行 `cargo test`、未提交代码。
