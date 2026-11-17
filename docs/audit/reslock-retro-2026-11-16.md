# reslock / retro 逐域复核（2026-11-16）

状态：**7 / 7 条路由已完成检查及隔离验证**。保险库四条和回溯解锁／轨迹已修复。**2026-11-17 续补已完成新账号播种和周补充，历史通关补领奖励源仍缺**，见[续补报告](retro-gap-2026-11-17.md)。下文保留 11 月 16 日这一轮的验证事实与当时边界，不能据此声称整个回溯系统已完整实现。

## 逐路由结果

| 路由 | 处理结果 |
| --- | --- |
| `/reslock/lockInventory` | 按官方分类与 CanReslock 校验；拒绝消耗品冒充库存、非正数、原生 int32 越界、余额不足、目的数量溢出及损坏容器；扣除和存入原子提交。 |
| `/reslock/unlockInventory` | 按分类防止跨容器；验证保险库余额及目的 int32 上限。历史存入物即使如今不允许新存，仍可取出；归零保留条目。 |
| `/reslock/lockConsumable` | 使用字符串实例 ID，规范化约束为正 int32 编号；检查实例存在、数量、有效期和同实例 ts 一致，避免存入过期物品或覆盖另一有效期。 |
| `/reslock/unlockConsumable` | 保留原 ts，拒绝过期实例复活及数量溢出；目的实例缺失时按原 ts 重建，已有实例的扩展字段保持不变。 |
| `/retro/unlockRetroBlock` | 校验官方 RetroActList ID 和 StartTime；兼容布尔及旧数字 open 标记，避免 open=true 二次扣币。请求只有 retroId；原生响应确实有 result:int，保留该字段。 |
| `/retro/getRetroTrailReward` | 校验块／轨迹开放时间、HaveTrail、block.open、真实星数与领取标志；修复布尔领奖幂等；已有干员、皮肤和唯一家具不重复发，收藏包只补家具缺额。 |
| `/retro/getRetroPassReward` | 确认当前包仍无权威奖励数据源；保留空 items、无副作用的兼容入口，成功发奖链仍未实现。 |

保险库 count 的契约增加 `1..2147483647` 限制，规则层同时防护目的余额溢出。`consumable.instId` 的原生 wire 类型是 string，不改成数字请求。原生库存／实例数量均为 int，实例键为 int，ts 为 long。

本轮复用准备态提交：规则和响应编码均在 `PlayerState::fork()` 完成，成功后才记 WAL 并提交。新 op96 带 `reslockVersion:2`，新 op117/118 带 `retroVersion:2`；缺版本的旧日志分别使用本轮 before 基线的 legacy 实现，不用 git HEAD 覆盖已经存在的修复。

## 关键依据与复现

- 官方内容包：`7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`。
- 578 件可存物品，分类为 535 MATERIAL、43 CONSUME。旧规则实际错误接受了跨类型、count=2147483648、目的 MAX+1、损坏 reslock 根、过期 ts=0、同实例不同 ts 六类操作。
- `Torappu.UI/ItemUtil.cs:64–76` 的 ConsumableInfo.IsValid 为 `count>0 && (ts<0 || ts>curTs)`。新版在 ts 等于当前时刻时也拒绝，负 ts 和正未来时间保留。
- `PlayerReslock`、`PlayerConsumableItem`、四个 `ItemRepoReslock*/ItemRepoResUnlock*` DTO 及 PC dump 129874–129965 支持数量／实例类型。`PlayerRetroBlock` 与 `PlayerRetro.trail` 使用 bool；旧 get_i64 读取 true 失败，造成幂等漏洞。
- 原生 `Torappu.StageDataUtil.CalcTotalStar` 的单关 oracle 已实测：普通 state0/1/2/3 为 **0/0/2/3**，FOUR_STAR 为 **0/0/1/1**。GetStageRank 仍返回原 state，不能直接拿它累加星数。探针同一主线程内暂存并恢复两个关卡的 state，另一个独立只读 chunk 确认均恢复为 3；没有业务请求或持久化。
- 34 套轨迹的最高阈值均等于普通关数×3＋四星关数。骑兵与猎人 12 个普通关、3 个四星关，满星为 **39**，全 PASS 为 **27**；旧算法能把全 PASS 算成 30 并提前发 30 星奖。
- `ItemUtil.CheckTrailItemAvail`、官方 UniqueInfo／UniCollectionInfo 及回溯规则文字确认唯一奖励前置；完整收藏包不可再次领取，部分缺失只补缺额。

## 实际验证

### 规则和 HTTP

- 保险库 **93 / 93**：78 个拒绝分支均核对完整状态、版本和 delta 不变；15 个成功场景核对守恒、零保留、ts／原有扩展字段、缺失目的重建、过期边界、分类与 int32。
- 回溯 **17 个场景**取得预期结果：合法／布尔重复／提前／伪造解锁，未通关／PASS／COMPLETE 计星，块和时间前置，布尔已领、已有干员／家具、部分及完整收藏包、pass 无源空响应。
- **42 项 HTTP** 覆盖 7 路由，复用一个连接会话和一次登录。拒绝批次前后公开状态整体一致。材料和消耗品均从 5 取存后回到 5，保险库保留零计数与原 ts；未来一秒边界可存取，过期及当前时刻拒绝。
- 骑兵与猎人全 PASS=27 时，30 星奖为空；已有干员和布尔已领奖均为空。部分披萨家具包只补 **15 种／25 件**，已有价目表保持 1，重复请求为空。

### 原生客户端

真实 PC 2.7.91 在独立 UID1 fixture 上完成 **21 次** LuaSender 请求，网络元数据均为 BestHTTP。20 个成功回调按原生业务 DTO 解码，1 个过期实例请求走 400 拒绝回调；公共 delta 已由原生先应用，再查询玩家模型确认效果。

原生读回：材料 5、消耗品 5、保险库两者均 0、ts=-1；回溯 coin=1、block.open=true、locked=false；原有布尔领奖标志及本轮收藏包／独立家具／头像领奖均为 true。披萨家具总数 26（已有 1＋新增 25），独立家具 1。独立家具和 39 星头像的重复领取均空奖励。

首次安装通用观察器时，xLua 把接口实现还原为 Lua table，托管 ReferenceEquals 比较因此错误。该问题在发送前被守卫拦截，确认实际发送为 0 后修复为 Lua 身份比较，并以原生绑定方法恢复 callback。后续一条观察返回不确定时，先只读查询对应 CaseId 确认已成功，没有重发；21 条网络记录与 21 个业务 CaseId 一致。最终旧 callback 已明确恢复。

### WAL 与检查点

- **22 条真实 HTTP WAL** 从 base_seq0 状态库重放后，54 个分区与实时落盘一致；checkpoint22 后再次冷启仍一致。
- 通过真实 WalWriter 构造 **7 条旧格式记录**，覆盖 op96 四个方向、op117、op118，以及布尔 open 的旧解释。53 个分区与 legacy 实时结果一致；checkpoint7 后再次冷启仍一致。旧布尔重复扣币和旧收藏包发放行为仅用于保持历史解释，新的请求不走旧规则。
- HTTP／原生业务及恢复汇总 **48 项核验通过**。临时例子和脚本在收尾删除，未新增永久测试，未运行 cargo test，未提交代码。

## 构建与契约范围

本轮契约生成、主程序及临时 WAL 工具构建通过，实测服务 SHA256：`e5b896023b7a7db2875332055fc1cf391e5226206fdf8b02553c872b2b160fea`。桥未修改，SHA256：`bca297803429fc41a4fd01d01fb77564da9c2ab3526ff6eb64306a73ae0387d4`。

最终类型映射检查通过。并行任务随后把 `/user/buyAp` 改成无字段的 strict-object，导致全仓 contract-gen --check 被该不相关域阻断；没有回滚或修改它。另用官方生成器对当前这 7 条路由的隔离清单验证通过，保留 `scoped-endpoints.json` 和检查日志。这不能代替当前全仓生成文件的新鲜度检查，后者仍需由并行改动完成后复核。

## 环境、证据及保留边界

证据目录：`run/client-service/reslock-retro-2026-11-16/`。

- 规则／内容：两个 before 源码快照、`fixture-reslock-data.json`、`fixture-retro-data.json`、`reslock-rules-after.json`、`retro-rules-probe.jsonl`、原生计星 oracle 与恢复读回。
- 请求／模型：`http-progress.json`、`http-before.json`、`http-after-invalid.json`、`http-final.json`、`native-progress.json`、`native-final-model.json`、`native-final-server.json`、`native-network.json`、`native-observer-closed.json`。
- 恢复：`http-live-store.json`、`wal-replayed-store.json`、`wal-cold-store.json`、`legacy-expected.json`、`legacy-replayed-store.json`、`legacy-cold-store.json`、`native-final-store.json`。
- 汇总：`business-recovery-verification.json`、`contract-verification.json`、构建和检查日志、最终 `verification.json`。

常用 18543/18544 被并行 social 联调占用，未停止其服务；本轮改用 27543/27544 完成原生批次并已正常关闭。原 8443/8444 服务由并行任务先行恢复，本轮核实其路径、实际启动时间、端口、原配置和同一构建后复用，修正过时的 launch 时间／游戏 PID，再恢复客户端。最终已进入主页、synced=true、Overlay 隐藏。受保护资产分区、家具和 status 资产字段未变，公开差异仅 lastOnlineTs、pushFlags.status 和交易站 next.speed；dnExt 未泄漏。详细读回见 verification.json；不能把此并发窗口描述为原数据库全程离线未变。

尚未实现／未证范围：

- 新账号 retro 播种、原活动参与继承、BRANCHLINE 初始开放与周补充完整状态转换仍缺可执行依据。表中初值 2、60 级上限 3 及周一 04:00 机会规则已确认，但未凭文字猜测 locked/open/supplement/lst/nst 的全部转换。
- `getRetroPassReward` 所需奖励源在当前官方包、schema 和客户端声明中仍不存在；保留兼容空响应，未伪造发奖。
- 规范正实例编号、同标识 ts 冲突拒绝是本地状态安全约束；没有官服 reslock 抓包，不能声称全部错误码和边界均与官服逐包一致。
- 损坏顶层分区的无损读取防护限定在保险库入口，本轮未重写通用状态解析器。
- 原生验证覆盖真实网络、DTO 和玩家模型，未逐一点击全部保险库／记录修复界面或实际通关关卡。
