# /mission 与 /medal 领奖、实例与恢复闭环（2026-11-17）

状态：**现有 8 条路由复核完成（mission 6、medal 2）；构建、隔离 HTTP、原生网络／玩家模型及新旧 WAL 恢复通过。** 本轮范围是既有路由与实际领奖链，不表示所有活动任务事件源或全部勋章模板都已补齐。

## 主要修复

1. 两个容错批量任务入口逐项使用候选状态与独立奖励结果。单项失败丢弃该项的任务标志、余额与 delta，其余成功项照常提交。旧代码捕获错误前已可能将任务改为 state=3 并发部分奖励，不能仅靠请求外层回滚修复。
2. 8 条分片入口统一先完成规则及响应编码，再 `append_checked`，成功后发布候选玩家。新 WAL 使用原 op 编号及 `missionMedalVersion:2`；恢复也在候选状态执行同一响应路径。无版本记录继续调用旧规则入口，没有重解释历史发放。
3. 新版任务奖励使用数字 Int32 消耗品实例和完整 `{ts,count}`。支持当前表中的周常 `ap_supply_lt_100/120` 与日常 `EXTERMINATION_AGENT`，同物品同到期合并；全局实例分配确定、检查编号和数量溢出。隐藏游标在 `dnExt.mission.consumableCursorV2`，不下发客户端。
4. 新版勋章领奖将当前真实奖励 `voucher_recruitR5_pick2` 发到数字实例。优先复用既有永久实例，否则分配新实例；永久期限 `ts=-1`。`rts/reward` 与发券一起提交，重复领奖不重复发券或推送。游标在隐藏 `dnExt.medal.consumableCursorV2`。
5. 新版布局要求两个 Int32 坐标、同 id 唯一、最多 40 枚，修复空坐标可写入而原生加载直接索引坐标的问题。非法形状沿用归一为空布局的既有行为；非法 index 明确拒绝。二次 JSON 字符串兼容保留，同布局重复保存返回空 delta。

以上 WAL 版本描述仅适用于本次审计时的实现。现行[领奖规则](../../crates/dtnext-rules/src/progression/mission/claims.rs)与[奖励发放](../../crates/dtnext-rules/src/progression/mission/rewards.rs)由分片按 [DTL3 设计](../design.md)提交。`medal_progress.rs` 只校正推送证据表述，没有扩展推送时机。共用原生观察器增加带命名空间的响应类解析，以读取真实 `Torappu.UI.TemplateMission.TemplateActivityConfirmMissionResponse`。

## 依据与期限边界

- 官方包：`7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`。核对任务定义、组前置、奖励组及物品类型；全量扫描 209 个普通任务组、1208 个普通任务。现包唯一正组窗口为 `weekly_g_7`，覆盖本轮时刻，没有正 `CountEndTs`；本轮未顺带改写历史窗口逻辑。
- 原生客户端：`Mission*Response`、`TemplateActivityConfirmMissionResponse`、`MissionGroupRewards/RewardItemModel`、`GetRewardMedalResponse`、`MedalSetCustomData*`、`PlayerPerMedal`、`PlayerConsumableItem` 与 `ListDictConverter`。勋章布局依据 `DIYConsts.MAX_DIY_MEDAL_COUNT=40`、`Dictionary<string,HexPoint>` 和 `MedalUtil.LoadDIYInfo` 的坐标下标读取。
- 周常理智补给期限主证为 [2019-07-08 官方维护公告](https://www.taptap.cn/moment/15202829547342528) 的原公告配图：领取后下个自然周结束，即下下周一凌晨。代理卡使用 PRTS「常态事务代理卡」规则文字与官服导入档的周一到期实例交叉支持；**没有取得新的官服代理卡领取前后包**，证据等级与周常补给主证有别。
- 官服导入档中相同理智药也有周五到期实例，故期限按任务来源裁决，不能全局按物品名套用。`ApSupplies.HasTs` 不提供天数，`ItemTimeLimit` 中的 24 条记录均是改名卡，不能用作理智药期限公式。
- 业务时钟使用 UTC+8 周一 04:00 游戏周，期限为 `(week_index(now)+14)*86400-14401`；其中 `week_index` 是该周周一游戏日序号。本轮 `now=1794888000`，两类任务补给到期为 `1795982399`，即 **2026-11-30 03:59:59（北京时间）**。没有简单地从领取秒数加 14 天。

完整来源、表扫描和人工周界对照在证据目录 `mission-rules/`。未核验来源期限的其它消耗品在新版任务领奖中明确失败，不能退回会生成空实例键的旧管道；未知选择券同样不猜永久期限。

## 逐路由结果

| 路由 | 本轮验证 |
| --- | --- |
| `/mission/confirmMission` | 合法任务领取、重复空 delta、失败请求不发布部分变更、原生 state=3 |
| `/mission/confirmMissionList` | 重复／未知 id 跳过、失败项与成功项隔离、真实奖励汇总、原生公共增量与兼容 DTO |
| `/mission/autoConfirmMissions` | GUIDE 批量实际领取、奖励与原生状态同步 |
| `/mission/confirmMissionGroup` | 组奖励与重复幂等；德克萨斯重复获取保留真实实例、潜能道具及凭证明细 |
| `/mission/confirmMultiGroupMissionList` | `missionIds` 实际领奖，RewardItemModel 解码，失败项回滚 |
| `/mission/exchangeMissionRewards` | 当前档位、重复、历史奖励组拒绝；周常药／日常代理卡真实实例及期限 |
| `/medal/rewardMedal` | 合法、重复、未知章／组、未完成、数量溢出；永久券复用／新建，rts/reward 与一次 medalFinish |
| `/medal/setCustomData` | 合法负坐标、同布局幂等、二次 JSON；40／41 枚、重复 id、坐标维数／小数／Int32 溢出、非法 index |

## 实际验证

固定服务构建 SHA-256：`520254248839c83318bf36e898322e6ce16fec66b8cdbdd3ae5aedff55d0c9d8`。使用已验证桥 DLL `dfbb4bf5257b51b5bdb11872c6c32a2beba2d8aead8b623832e6a93548b8cc0b`。本轮没有修改桥的生产源码。

- HTTP 主批 23 次请求（含前后同步），另有 3 条损坏状态请求、10 条勋章边界请求和 1 条混合批量请求。检查实际状态、资产与 delta，没有用 HTTP 200 代替业务成功。
- 真实包规则探针复现旧批量的部分写入：`main_1` 领奖中途报错后旧代码留下 state=3、经验卡 +5；新路径保留 state=2、余额不变。真实 HTTP 中单条返回 500、两个容错批量返回 200，相关状态都不变。混合 `[guide_1,main_1,guide_2,guide_1]` 只发两条合法任务的经验卡 +10，失败任务仍为 2。
- 两批原生共 15 次业务请求，全部 `proceed`，覆盖 8 条路由，callback 转发错误为零。其中 14 次所选 DTO 解码通过；初次内部兼容路由 `confirmMissionList` 误选抽象 `PlayerDeltaResponse` 导致**观察器**解码失败，业务增量已经应用，未对该存档重发。独立第二夹具改用同结构的具体 `AutoConfirmMissionsResponse` 解码并验证正向状态。此路由在契约中本就标为 internal，不冒称发现了客户端不存在的同名 DTO。
- 原生模型确认 GUIDE 指定任务 2→3、组奖励券 0→1、德克萨斯重复获取明细、勋章 `rts/reward` 与布局。第二批确认：药新实例 600、代理卡 601 都为 `ts=1795982399/count=1`；券新实例 602 为 `ts=-1/count=1`，已有非永久 32 实例的数量及期限保留。第一批另验证原永久 32 实例复用 0→1。
- 原生首次取快照遇到诊断 JSON 不接受原生 userdata／快照超过事件长度限制，均在发起本批业务前停下并改为有界原生字段快照。第一隔离会话在该间隙还收到本批脚本未发起的基建／周期档位请求；完整 WAL 保留这些事实，原生前快照在其后。第二独立夹具显式重置待验奖励标记，单独证明消耗品正向发放，没有把已领空转当成验收。
- 5 组 WAL 共 **70 条**：HTTP 24、失败批 3、首批原生 28、第二原生 7、旧无版本 8。首次恢复确有 pending 日志，经只读管理查询物化、正常停服写检查点，再次冷启 pending 为零。共 10 次启动，全部分区与实时 golden 及 base_seq 相同；4 组各 53 分区，legacy 组实际为 52 分区，没有人为补分区。
- 汇总 `verification.json` 的 29 项业务／状态／恢复核对通过。契约检查、受影响服务构建及 `git diff --check` 通过。没有运行或新增自动化测试；临时诊断源和一次性请求脚本归档至本轮证据 `review/`，共享手工操作模块保留。

未注入磁盘满／掉电故障；`append_checked` 发布条件由源码核查，本轮不把正常重放等同掉电耐久性验证。布局及领奖通过网络和原生模型核验，未声称覆盖所有 UI 视觉、动画或交互。

## 环境恢复与历史数据边界

隔离副本使用独立端口、日志和状态库，原种子只读。原插件配置按字节恢复，连接切回 8443；原账户的 10 项主要资产、消耗品与干员数量与入场快照核对。隔离奖励没有写回原账户。本轮固定新构建用于隔离验收，原 8443 服务保留其原构建与存档。

入场时原存档已有 `consumable.ap_supply_lt_120[""]={count:1}`，没有 `ts`。新版避免继续产生此类记录，但未猜测这条历史实例的领取来源／期限，也未删除或重发这份资产。旧 WAL 恢复仍保持旧形状，不能将“兼容历史恢复”表述成“已迁移全部历史脏数据”。原客户端最后读取为 `hot_update`、8443 连接 `ready=true/synced=false`，尚未重新返回大厅；不能把本轮两个隔离副本的 `home/synced` 验收冒称为原环境登录成功。原客户端状态见 `original-runtime-restored.json`。

证据目录：`run/client-service/mission-medal-2026-11-17/`。入口为 `verification.json`、`evidence-manifest.json`、`package-evidence.json`、`partial-failure-evidence.json`、各批请求／原生模型、原始 WAL、两次恢复全分区快照及 `mission-rules/review.md`。

2026 年 11 月的勋章事件计数记录见[第 101 切片](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/2026-11-04-m2-building-sync.md#medal-counters)和[当期审计](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/route-audit-2026-11.md#medal-counters)。
