# /social 主要缺口实施与恢复验证（2026-11-17）

状态：**昨日信用、关系资料、真实跨玩家线索／访问和基础活动排序已接入；隔离 HTTP、日界、WAL 与检查点验证通过。本轮新增分支的原生客户端复验未完成，部分活动房间状态与助战模式仍保留缺口。**

本轮承接 [2026-11-16 社交复核](social-2026-11-16.md)。任务开始于 11 月 16 日，跨午夜完成；证据仍位于 `run/client-service/social-gaps-2026-11-16/`，没有把上一轮 13 条原生调用算作本轮新增行为验收。

## 已实现

| 范围 | 当前行为 |
| --- | --- |
| 昨日信用 | 国服 04:00 日界生成上一日的助战与宿舍信用；同日、领取后重复同步、回拨不重开；跳过多日只生成一天，不累积过期助战 |
| 助战事实 | Quest / CampaignV2 开战凭证记录提供者 UID 与开战时好友关系；有效、非演习、非代理的成功结算才记录使用；好友提供者通过持久化事件计被使用次数 |
| 迟到助战 | 当天按当天计数；恰昨日的延迟投递按昨日摘要补记。未领取只加助战差额；已领取仅重开差额奖励，宿舍为 0；重复、超限不再发奖 |
| 跨账号线索 | 源账号扣库存、发赠送信用并写 outbox；目标账号接收真实礼物并写 receipt；目标提交后才 ack 源。自动发送选择真实好友，不再自环 |
| 赠送校验 | 手动缺失／空线索 ID 拒绝，不代选第一张；过期、使用中、非法线索拒绝。礼物 ID 跨账号稳定唯一，UID 按原生 int，昵称／编号同步取当前发送者 |
| 关系资料 | 按查看者生成 `recentVisited`、`infoShareVisited`、`clueReceiveFromMe`、`clueSendToMe`，不再恒为默认值；访问同时更新访客与目标实际记录 |
| 搜索／排序 | 支持不带 `#编号` 的完整昵称精确查询，带编号时继续精确过滤。只公开内容包确认的 `TEAM_QUEST` 活动 `inTeam`／`leaveTs`，未知路径和私有字段不输出 |
| 红点修复 | 以社交关系库中实际待处理申请修复玩家红点；关系库已提交而红点延迟时不把成功申请／处理伪报为失败，下次同步继续修复 |

规则分别位于 `dtnext-rules/src/account/social_credit.rs`、`social_events.rs`、`social_sort.rs`，资料投影位于 `social_profile.rs`。规则显式接收内容包、状态和业务时间，不读取系统时钟或做 IO。计数、队列、回执、关系辅助字段均在隐藏分区 `dnExt`，不进入客户端全量／delta。

## 数值依据及实施口径

- 官方包确认：使用助战每次 30、每日上限 1；被好友使用 `{1:20}`；宿舍 Guaranteed=10、Ceiling=50、ComfortLimit=5000。
- 宿舍每间 `10 + floor(氛围 / 125)`、上限 50 的斜率及逐间取整来自已读取的 **PRTS「信用」oldid=410558**，并与上述包常量交叉核对。这是第二来源，不是官方服务端源码。`CreditComfortFactor` 的 FBO 省略默认值 0 不能作为现行发奖公式；返回 i32::MIN 的原生数学探针也未作为依据。
- 当前使用日结前的持久化宿舍状态取样，改建／布置等带业务时间的请求在变更前先执行日结。离线期间的官服精确取样时点仍缺一手证据。
- 首次导入只建立日基线，保留原有 `yesterdayReward`，不冒算历史次数；无本服 `rewardDay`／昨日摘要的旧状态不补昨日迟到事件。更早事件按过期处理，不并入今天。
- `clueReceiveFromMe` 是目标有效库存中来自查看者的阵营名去重列表；`clueSendToMe` 是查看者有效现存库存中来自目标的数量，**未声称是历史累计赠送数**。未取得可靠的禁止转赠主证，未凭猜测增加限制。
- 裸昵称请求有客户端依据；substring 模糊匹配未取得要求依据，未将其冒称为已实现需求。

静态原始依据见证据目录的 `credit-notes.md`、`relation-notes.md`、`search-sort-notes.md`、`battle-credit-notes.md`；这些文件中的分工时待验列表以本报告的整合结果为准。

## 提交、投递及恢复

新增 **OP_SOCIAL_COMMIT=267**，payload 为 version=1 的受影响分区 patch。源变更与 outbox、目标变更与 receipt 分别在其所属分片的同一条 WAL 内提交；候选状态在 `append_checked` 成功后才发布。投递失败保留队列，重复投递按 receipt 去重，目标成功后才能删除源事件。

Quest / CampaignV2 的提供者字段随原 START WAL 保存；信用计数、outbox 与日结结果的精确子路径 `socialPatch` 并入原 FINISH WAL，避免战斗先提交而信用事实未提交的两条日志窗口。四个 start／finish worker 均先在 fork 计算，成功追加后才发布、提取 delta。旧 WAL 无新增字段时保留旧语义，不追算历史奖励。

WAL 追加失败会标记该 writer 故障，后续 checked 提交拒绝继续追加，管理面 `store_ok=false`，须恢复后再写。此修复覆盖本轮社交提交与四个战斗提交；**没有把全仓历史 `log_record` 调用都改造成失败原子事务**。底层仍沿用现有 flush／关闭同步策略，不声称本轮验证了掉电耐久性。

队列每次最多处理 32 项，源账号的同步／推送及相关业务触发重试；没有后台扫描全库，也不保证源永久离线时立即向目标投递。

## 最终构建的实测

最终服务器 SHA256：`f86efd0f83e8d1e17c2583ad7877ed5d54149d4b27bdc47e30196ec34e65af93`。使用独立 23543／23544 三分片及 24543／24544、25543／25544 恢复 fixture；UID 1→shard1、UID 2→shard0，赠送确实跨分片。未重启或替换原 8443 服务，全部本轮隔离服务已正常关闭。

1. **跨玩家业务批次**：22 个请求、19 项业务检查通过。覆盖裸昵称／编号、活动白名单和无私有泄漏、关系双向投影、真实赠送／自动赠送、缺 ID 拒绝、重复发奖防护、访问、outbox ack，以及加密真实 Quest 战报的提供者凭证、助战记次和重复结算。
2. **战斗边界批次**：14 个请求、7 项检查通过。自身／不存在提供者拒绝且不扣理智；演习、代理、失败、未带助战均不计信用；非好友只计使用方；随后正常好友通关仍能正确记双方次数。CampaignV2 接入已编译和静态贯通核对，本轮未运行实际 CampaignV2 战斗。
3. **日界及领取**：冻结时钟从 2026-11-16 推进到 **2026-11-17 04:00:00+08:00**。三账号依次生成／领取 131、131、111，重复领取均为空；`recentVisited` 跨日变 false。宿舍氛围 0／124／125／4999／5000／9000 的四间合计分别为 40／40／44／196／200／200。规则另核对跳 14 日、同日重复及初导保留。
4. **迟到／崩溃窗口**：真实 WalWriter 构造源已提交助战 outbox、目标已日结并领过 81 宿舍信用的状态；次日恢复投递后目标仅重开 20，今天次数保持 0、昨日次数为 1、receipt=1、源队列清空。补领后 181→201，重复为空。另一 fixture 构造目标已收礼但源未 ack，恢复仅确认一次，源 120、目标礼物 1、receipt 1，没有重复发奖。
5. **真实 HTTP WAL**：最终批次产生 45 条真实记录（shard0=23、shard1=22），从 base_seq=0 的状态库强杀恢复。三账号共 **159 分区业务值一致**；原始逐值比较有三处且仅三处 `dnExt.sync.refreshGate.v` 缓存版本差异，未把它写成原始完全相等。强杀后的文件复制有 shard0/state.redb 锁冲突；实际 WAL 文件均保留，基线完整内容另有 `final/initial.json`，没有把不完整库副本当作恢复证据。
6. **检查点与冷启**：正常 Ctrl+C 后离线库与恢复后状态 **159 分区原始逐值全等**。日界领取后再落检查点冷启，159 分区业务值仍相等；原始差异仍仅三处上述内部缓存版本号，奖励未重新开启。
7. **构建／契约**：最终 `cargo build -p dtnext-bin -p dtnext-shard --bin dtnext --example tmp_social_gaps --target-dir target/social-gaps-build`、contract/type-map `-Check`、受影响文件 `git diff --check` 通过。未新增自动化测试；临时手工探针／fixture 源码和临时脚本在验收结束删除，公共审计工具保留。

汇总及精确指纹见 [verification.json](../../run/client-service/social-gaps-2026-11-16/verification.json)。最终批次主要证据：`final-run/http-progress.json`、`battle-edges.json`、`next-day.json`、`wal-equality.json`、`checkpoint-equality.json`、`cold-equality.json`、`committed-before-ack.json`；迟到投递见根目录 `late-delivery-final.json`，数值／边界见 `rules-final.json`、`rule-edges-final.json`。同目录较早批次保留，不混算最终构建覆盖。

## 原生验收与剩余范围

本轮客户端当前在 `login`，`localService.phase=error`、`synced=false`；`VoiceManager.PlayRandomLoadingVoice` 在 `OnSDKLoginFinished` 抛列表索引越界异常。此前唯一新增关系原生请求因缺登录身份得到 401，活动／新日结原生领奖未发送。最新只读状态保存为 `native-final-state.json`，401 记录保存为 `native-progress.json`。未修改桥源码、插件配置或原服务来绕过该故障；本轮新增字段的原生解码和模型更新仍待复验。

仍未覆盖：MULTIPLAY_V3／ARK_HUB／AUTOCHESS_SEASON 的权威房间状态与完整活动排序；Quest／CampaignV2 之外缺乏提供者凭证的助战模式；宿舍取样时点及 `first` 生命周期的一手证据；更早于昨日的迟到补账、全库后台投递、真实磁盘故障／掉电注入、完整 UI 操作、全部官服错误码及外部审核。上述范围没有用默认值或正常持久化结果替代验证。
