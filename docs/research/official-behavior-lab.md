# 官服受控实验台（official behavior lab）

> 建立于 2026-11-12。目的：**先对官服构造受控实验、观察真实行为、总结规律，再写实现**。此前多次出现「按参考实现/客户端反编译推断 → 实现后与官服不符」，本实验台是纠偏手段。

## 1. 硬约束

- **只允许授权账号 `8c3d577f`（uid 230847132 / zhu1w6qn）**。不得登录、不得操作其他账号（含其好友 `30b8a28e` / uid 100566259）。
- 优先只读；需要写操作时只做「可自然恢复的游戏动作」（排产、交付订单、领取），不做不可逆操作，不批量刷资源。
- 所有实验必须可复现：场景脚本 + 原始响应落盘 + 结论写进本文档；不把一次性手点当作证据。
- 实验结论优先级：**官服真实响应 > 客户端契约 > 内容包推断 > 参考实现**。

## 2. 实验台组成

部署位置：云端 `120.27.249.186:/root/probe/lab/`（本地源 `tmp/lab/`）。

| 组件 | 作用 | 产物 |
| --- | --- | --- |
| `lab.cjs` | 场景执行器。读取 `SCENARIO_FILE` 的 JSON steps（`login`/`sync`/`post`/`wait`），按 `account` 懒登录，逐步保存请求与响应 | `/root/probe/lab/out/<RUN_ID>/NNN-<cgi>.json` |
| `sample.cjs` | 安静采样器，每 20 分钟一次只读拉取（assistReport、building 制造/贸易/库存/assist、mailCollection、mailMeta、recentVisitors、infoShareNum） | `samples/samples.jsonl`；跨 04:00 额外落 `samples/sync-boundary-<dayTs>.json`（完整 syncData） |
| crontab | `*/20 * * * * cd /root/probe/lab && node sample.cjs` | 持续时间序列 |
| 回传 | `scp` 拉回本地 `tmp/off3/`（e1/e2/e3 场景 + samples） | 可离线分析 |

登录与请求细节：`sync` 的 body 必须是 `{platform:1}`（缺字段会 400 code 222）；所有 CGI 走官方网关，响应原样保存、不裁剪。

## 3. 已完成的实验与结论

### E1：制造/贸易结算是否实时反映到 getAssistReport

- 动作：结算 11 个制造产物（3003 库存 2152→2163），随后交付 1 个贸易订单；前后各取一次 `getAssistReport`，并间隔 2 分钟再采样两次。
- 结果：4 次响应**逐字节相同**（1224B，`ts` 也不变）。
- 结论：报告**日内冻结**，不是实时累加；只在本地 04:00 日界结算。这直接否定了「结算即累加」的朴素实现。

### E2：4 个桶的时间基与内容

- 结果：`ts` = 1794427200 / 1794340800 / 1794254400 / 1794168000，即 UTC+8 04:00 日界的当天 / -1 / -2 / -3 天；该账号产出稳定，四天内容相同。
- `favor` 只列 `building.assist` 中有效（>0）的 3 个槽，`favorChange=[25570,25570]`（clamp 到 `FavorTable.maxFavor`）。

### E3：`manufacture.time` 的口径

- 3003：`count=18, time=77760`，77760 = 18 × 4320 = 已结算方案数 × `CostPoint`（精确，整除）；2002：`count=20, time=95999` ≈ 20 × 4800。
- 结论：`time` 是「方案数折算的生产秒」，不是墙钟时长；实现用 `settle_count × CostPoint / 有效速度` 四舍五入。

### E4：`mailCollection` 是不是真实状态

- 官方返回 3 条真实 id（`mail_summer_2026_1` / `mail_callback_2021_CB` / `mail_thxfes_2026_1`）；内容包 `display_meta_table.MailArchiveData.MailArchiveInfoDict` 的 92 条只有 `Key`、无 `MailId`，是展示目录。
- 结论：既不能用目录冒充「全解锁」，也不能返回常量空；必须做记录型（读信解锁时写 `dnExt`，读端读记录）。邮件定义来自 live-ops，本仓无 mail 表。

### E5：社交/访客分区的真实形状（单账号）

- `recentVisitors=[]`（当前确实没有访客）、`infoShareNum=1`、`clueFriendList=[{uid:"100566259",level:120}]`、`starFriendList=["100566259"]`。
- `getClueBox` 的 box 条目带真实发送者 `uid/name/nickNum/chars/ts` —— 说明线索是**真实跨玩家投递**，不是本地自环。
- 结论：访客/线索/助战属于跨玩家语义，单账号无法构造完整样本；若要继续，需要用户明确授权两个账号（目前不做）。

### E6：基建制造房/贸易房的真实状态样例

- 制造：`slot_25` formulaId=4（3003 赤金）out=0 cap=36 remain=99；`slot_15` f=2 out=10 cap=36；`slot_14` state=0。
- 贸易：`slot_24` stock 6 单，每单 2×3003 → 1000 龙门币（4001）。
- 请求体：`settleManufacture` = `{roomSlotIdList:[...]}`；`deliveryOrder` = `{slotId, orderId}`（orderId 取 stock 的 instId，如 2055）；`deliveryBatchOrder` = `{slotList:...}`（缺字段 400 "slotList" is required）。

## 4. 由实验直接得出的实现口径（第一百六十七切片）

- `dnExt.building.assistReport` = `{cur:{dayStart,manufacture,trading,favor}, days:{<ts>:{...}}}`；`cur` 不下发。
- 跨 04:00 后首次写/读把 `cur` 结算成 `days[cur.dayStart+86400]`（= 刚结束那天的桶），再开新 `cur`；窗口只留 `boundary(now)` 起 -3 天。
- 读端固定 4 桶 `boundary(now)+[0,-86400,-172800,-259200]`；缺桶返回空对象/空数组，**不伪造历史**。
- 制造 `time` = 已结算方案数 × `CostPoint` / 有效速度；贸易 `count` = 龙门币、`order` = 完成订单数；`favor.before/after` = 当日首次观测/最近值。

## 5. 待做实验（等自然条件，不主动造）

1. **04:00 日界全分区 diff**：`sample.cjs` 会在跨日界时自动落完整 syncData 快照；次日对比「日界前后到底哪些分区/叶子变了、报告桶如何滚动」，用于验证 167 的结算时机与边界。
2. **mailCollection 读信解锁**：等官方当天有信（`mailMeta` 当前 0），读信前后比对集合增长。
3. **infoShareNum / recentVisitors 变化触发点**：等自然变化采样；若长期不变，再讨论是否需要受控动作。
4. **跨玩家语义**（访客、线索投递、助战）：单账号不可造，需用户授权第二个账号后才做。

## 6. 纪律

- 实验脚本与原始响应留在 `tmp/lab/`、`tmp/off3/`（本地）与 `/root/probe/lab/`（云端），不提交 git。
- 结论先进本文档，再改代码；文档里写清「观测到的」与「推断的」两类，推断必须标注。
- 一个实验只回答一个问题；不要把多个变量混在一次场景里。
