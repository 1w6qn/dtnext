# setting / survey / storyreview / story 逐域复核（2026-11-16）

状态：**8 / 8 条路由已检查、修复并完成隔离 HTTP、原生客户端和相关恢复验证**。其中 `/survey` 仅完成入口契约与明确拒绝：本地没有问卷服务和 URL 数据源，不能视为在线问卷功能已实现。

## 路由与修复

| 路由 | 核对和处理 |
| --- | --- |
| `/setting/perf/setLowPower` | 原生请求 `newValue:int`，存档为 0/1、原生模型为 bool。保留范围限制、重复设置空增量；补齐 `SetLowPowerRequest/Response` 类型映射。 |
| `/survey/startSurvey` | 原生 `StartSurveyResponse.url:string` 不继承 delta，成功回调直接打开 URL。修复恒 `{}` 的伪成功：缺参、错误类型、空白 ID 拒绝；服务未配置时返回 400 业务拒绝，不打开空网页。成功契约保留 url 字段，没有伪造官方链接。 |
| `/storyreview/markStoryAcceKnown` | 保留已知加速标签及幂等；补齐原生 `MarkStoryAcceKnownResponce` 映射，保留官方 Responce 拼写。 |
| `/storyreview/readStory` | 阅读计数夹紧到原生 int 上限；保留此前已存在的内容包解锁资格、事件补建与勋章派发。 |
| `/storyreview/unlockStoryByCoin` | 契约及网络解析改用原生 `UnlockReviewByCoinRequest/Response`。组归属从内容表反查，并检查组 StartTime；只对 USE_ITEM 按表扣费，重复请求不再扣碎片。 |
| `/storyreview/rewardGroup` | 保留此前已存在的完整解锁资格检查和领取幂等。本轮将校验、发奖、响应编码纳入准备态提交，未满足条件为空奖励。 |
| `/storyreview/trailReward` | 路径 trail、类名 Trial 均为原生拼写。新增 RewardStartTime、TargetStoryCount 门控；只计本组内容表内唯一已解锁剧情，请求重复 ID 不重发；领取记录类型异常在发奖前拒绝。 |
| `/story/finishStory` | 按 NeedCommit、Disabled、Condition 检查；首次完成发 CompletedRewards，写自身及附加 flags，单调推进 status.progress；响应返回实际 items，重复不重发。 |

剧情六个写入口先在 `PlayerState::fork()` 副本中完成规则和响应编码，成功后写 WAL 再提交，避免失败污染玩家状态或记录为成功业务。新 op102–107 payload 带 `storyReviewVersion:2`；未带版本的旧 op103–107 使用精确保留本轮开始时工作树行为的 `story_review::legacy`，不以 git HEAD 替代已部署基线。

本轮保留已有未提交改动。`story_review.before.rs` 和逐函数比较证据记录了实际起点；此前已补齐的整组资格／事件补建没有重复归为新修复。

## 依据

- 内容包 `7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`。真实表中 17 组 Trial；`act8mini` 的 RewardStartTime 为 1676361600，奖励所需已解锁剧情数为 3 / 5 / 6，rc=0 也计入。
- 客户端 `Torappu/SetLowPowerRequest.cs`、`StartSurveyResponse.cs`、`UnlockReviewByCoinResponse.cs` 等 DTO；PC 2.7.91 dump 交叉核对。`HomeMailDetailState.cs:245–252` 消费 url；`StoryReviewPage.cs:1103–1123` 按解锁总数决定组领奖；`MiniActTrialItemModel.cs:149–181,278–299` 与 `StoryReviewGroupViewModel.cs:294–307` 确认 Trial 时间和计数。
- `Torappu/StoryData.cs:147–222,250–285` 声明条件、进度及完成奖励。官方包实测 1791 条 NeedCommit、29 条 SetProgress 非负、3 条 CompletedRewards 非空；所有 SetFlags 为空。
- 三条奖励剧情：`obt/guide/equip/uniequip_intro` 给模组数据块 4；`obt/guide/equip/uniequip_upgrade` 给模组数据块 4、数据增补条 60；`Obt/Guide/LEGION/legion_tr03_end` 给模组数据块 4、数据增补仪 20。索引 key 大小写均已核实。

## 实际验证

1. **规则 37 项全通过**：真实内容包；Trial 阈值、去重、外组／伪造记录、开放前与精确边界、损坏领取记录；碎片解锁；三条完成奖、重复、等级／进度／flag／阶段条件；引导不倒退；准备态拒绝。临时例子已清理，不新增永久测试，不运行 cargo test。
2. **HTTP 34 项**：覆盖 8 路由，代表性鉴权／方法／非对象体、值域／字段类型、业务成功／拒绝及重复。拒绝批次前后 inventory、setting、storyreview、medal、skin、troop、status 一致。两次剧情解锁共扣 2 碎片；组奖金币 5000、经验卡 5、材料 2；三条教学剧情共增加模组数据块 12、数据增补条 60、数据增补仪 20。
3. **原生 21 次回调核验**：真实 PC 2.7.91 通过 LuaSender.SendRequest 发出；20 个成功回调按原生响应类反序列化，1 个问卷请求走 400 拒绝回调。原生玩家模型中的省电、标签、两组剧情数／阅读次数／领取状态、碎片与奖励余额均已读回。原生模型的 HasFlag 确认三条剧情完成。
4. **24 条 BestHTTP 元数据**：21 条上述请求，加首次省电设置和客户端自动提交的两条模组教学剧情。观察器在登录前安装，首次省电请求未收到观测回调，已从原生模型确认生效，未重发；随后在主页重装观察器，再以关／开设置完成原生响应解码。两条模组教学首次奖励由客户端自然触发，本轮显式调用只验证其重入空奖励；LEGION 教学的首次奖励由显式原生调用验证。
5. **真实 WAL**：23 条实际 HTTP WAL，从 base_seq=0 的真实状态库重放后，53 个分区与实时落盘一致；checkpoint23 后再次冷启仍一致。另以真实 WalWriter 构造旧 op103–107 五条记录，旧 Trial 仅一篇剧情仍按旧解释领奖，53 分区与旧规则期望一致。不是以快照重启替代 WAL 验证。
6. 业务、HTTP／原生及恢复的 **48 项汇总核验全通过**；构建、contract-gen --check、type-map-gen --check 与 git diff --check 通过。

## 证据与环境

目录：`run/client-service/setting-story-2026-11-16/`。主要文件：

- `fixture-story-data.json`、`storyreview-package-probe.txt`、`storyreview-rule-probe.jsonl`、`storyreview-legacy-equality.json`；
- `http-progress.json`、`http-before.json`、`http-after-rejections.json`、`http-final.json`；
- `native-progress.json`、`native-final-model.json`、`native-final-flags.json`、`native-network.json`、`native-final-store.json`；
- `actual-wal/`、`http-live-store.json`、`wal-replayed-store.json`、`wal-cold-store.json`、`legacy-expected.json`、`legacy-replayed-store.json`；
- `http-recovery-verification.json`、`build.log`、各生成器检查日志和最终 `verification.json`。

服务器 SHA256：`35dc5b40fbca00b10e9945aed906bf7638a3d08313bcdd5ff822eb5d8ab891e2`。桥未修改，SHA256：`bca297803429fc41a4fd01d01fb77564da9c2ab3526ff6eb64306a73ae0387d4`。隔离使用 UID1 和 18543/18544、19543/19544；这些端口现均关闭。原环境三个实际存在的离线状态文件哈希未变，已恢复最终构建并进入主页，synced=true、Overlay 隐藏。恢复后 52 个公开分区中的静态分区及 status 资产字段均不变，只出现 lastOnlineTs、pushFlags 和基建时钟相关变化，dnExt 未泄漏。详细对比及最终状态见 verification.json。没有官方账号、支付或官方业务写入，没有提交代码。

## 明确保留的边界

- 问卷外部服务仍缺失；必填／非空及 400 拒绝是本地业务约束，不能宣称已恢复官服全部错误码或登录参数。
- Trial 对已有干员／皮肤／唯一物品的附加门槛，客户端 IL 不完整，未凭第三方实现猜测。当前包无非空 SetFlags，额外 flag 正向分支没有真实内容记录可验证。
- 回顾组首次播种后的 UI 解锁可达性仍涉及跨 battle/quest 事件链，本轮未新增登录期全量回算，也未实际点完全部剧情回顾界面。原生验证通过真实网络与玩家模型，不等同全部 UI 流程验收。
- Repeatable 没有解释成可重复领取；SetProgress 采用单调推进。迁移档若没有历史完成 flag，不能仅凭背包反推过去是否已经领过教学奖励。
- 启动脚本在本机的 File.Replace 问题沿用临时同目录副本以 File.Move 覆盖，正式脚本未修改；临时源码和启动副本在恢复验证后删除，共用 ClientAudit.psm1 保留。
