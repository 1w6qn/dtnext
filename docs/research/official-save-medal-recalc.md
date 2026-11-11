# 官服真实存档对拍：勋章回算三处口径修正（第一百五十一 切片）

> 本文记录 2026-11-12 用「官服真实存档」当 oracle 对 medal 回算做的对拍，以及据此修正的三处口径。
> 数据来源：用户授权使用的 checkin 云端服务器（D:/develop/checkin）上 zhu1w6qn 账号（uid 230847132，level 60，133 干员）的官方存档抓取；抓取只做只读 CGI，不写官服。
> 对拍工具与原始产物：`tmp/off/`（存档 971,634B）、`tmp/s151/probe.mjs`（28 断言）、`tmp/s151/probe-real.mjs`（5 断言）。

## 1. 为什么要用官服存档对拍

前几轮的「真实档零差异」有两个盲区：

1. 真实档 `1.json` 里相关勋章大多 `fts>0`（已达成），引擎直接跳过回算，**错误口径不会暴露**；
2. 参考存档（`LocalArknights/user.json` 之类）是占位或半成品，字段有、数值不可当 oracle。

官服真实档能同时给出「已达成 / 半程 / 未达成」三种状态，把「删掉 medal 分区再回算」的输出与官服逐枚对比，就能定位确定性误达成。

## 2. 抓取链路（可复用）

- 云端服务器 `120.27.249.186`（阿里云 ECS），项目 `/opt/ark-checkin`，数据 `/var/lib/ark-checkin`；
- 探针脚本：本地 `tmp/probe.cjs` → 服务器 `/root/probe/probe.cjs`。脚本读取 `accounts.json` 与 `master.key`（AES-256-GCM 解密 `passwordEnc`），用项目自带的 `GameSession.login({region,phone,password,devices,logger})` 走 `token_by_phone_password → oauth2/v2/grant → u8 getToken → /account/login → syncData`，登录后 `session.data` 即完整 `user`；
- 只读 CGI 白名单（与 `src/protocol/session.ts:77` 的 `READ_ONLY_CGIS` 一致）：`/account/syncData`、`/mail/getMetaInfoList`、`/shop/getSocialGoodList`、`/building/getClueFriendList`、`/quest/getBattleReplay`；
- 结果：`assetsVersion=26-11-06-12-56-09-07186384`、`clientVersion=2.7.91`，`syncData` 971,634B / 60 个顶层分区；medal 分区 `{medals, custom}`，`medals` 是 **对象**（1204 条，键=勋章 id，值 `{id,val,fts,rts}`），其中 `fts>0` 48 枚、有 `val` 683 枚；
- 一处接口细节：`/mail/getMetaInfoList` 需要 `from` 参数（缺省 HTTP 400，`code=222`），其余 4 个 CGI 空 body 可通。

## 3. 对拍方法（case A–E）

统一用 `seed_save` 把官服存档灌进本仓服务器（`frozen_time=1794420500`），触发一次 `/account/syncData` 后取响应 `user` 对比。

**配置必须带 `package` 键**（`data/pkg/7b477ef3…`），否则勋章模板枚举为空、一枚都不回算（上一轮 caseB 首跑就踩过）。

| case | seed | 断言 |
| --- | --- | --- |
| A | 官服存档原样 | medal 分区应逐字节不变，只允许「时间驱动」进度漂移 |
| B | 删掉 `medal.medals` | 重算结果：0 误达成、0 新增漏达成、已达成 val 不回退 |
| C | 只留 5 枚半程条目（`fts=-1`） | 这 5 条 `val` 原样保留、不被点亮 |
| D | 只留 `medal_build_furniset_01`（`val=[]`） | 回算出的 `val[0][0]` 必须是「集齐主题数」4，不是去重主题数 13 |
| E | 真实档 `1.json` 原样 | medal 分区只允许 JoinGameDays 族随时间推进 |

## 4. 对拍结果

### 4.1 case A（原样导入）

1204 条 id 集合完全一致、`custom` 一致；逐条比较**只有 1 条差异**：

- `medal_player_joingame_08`：官服 `[[2241,2555]]`、本仓 `[[2260,2555]]`，`fts=-1`。

差 19 天 = 该账号「上次在线」与抓档时间的间隔，官服 `JoinGameDays` 的 `val` 停在上次登录，本仓按当前时间推进。属预期漂移，不是 bug。

### 4.2 case B（删 medal 重算）

- 修复前：回算 35 枚已达成，其中 **5 枚误达成**（官服 `fts=-1`）；
- 修复后：回算 30 枚已达成，与修复前输出相比**恰好少了这 5 枚，没有新增任何条目**；
- 修复后 0 枚误达成、0 枚「官方已达成但本轮未达成」是相对旧输出而言（旧的 18 枚漏达成是删档实验的固有损失：删掉 `medals` 会连 `dnExt` 计数器基线一起丢，计数器族只能靠存档 `val` 反推历史）。

5 枚误达成与官服值：

| 勋章 | 模板 | 官服 | 修复前本仓 |
| --- | --- | --- | --- |
| `medal_build_furniset_02` | `BuildingGotFurnitureThemeCount` | `[[4,5]]` fts=-1 | `[[13,5]]` fts=now |
| `medal_build_furniset_03` | 同上 | `[[4,10]]` fts=-1 | `[[13,10]]` fts=now |
| `medal_activity_12side_11` | `CharmUnlock` | `[[1,48]]` fts=-1 | `[[48,48]]` fts=now |
| `medal_activity_20side_05` | `GainCarAccessories` | `[[0,20]]` fts=-1 | `[[34,20]]` fts=now |
| `medal_activity_20side_055` | 同上 | `[[0,30]]` fts=-1 | `[[34,30]]` fts=now |

### 4.3 case C（半程条目）

只保留这 5 条 `fts=-1` 条目后同步：5 条 `val`/fts 逐字节不变；引擎另外凭真实进度补建的条目全部是「已达成」（`fts>0`），没有补建半程条目（沿用「不凭空造进度」口径）。

### 4.4 case D（家具集齐数）

只留 `medal_build_furniset_01`（目标 1、`val=[]`）时，回算写回 `[[4,1]]` 并点亮 —— 证明线上的「集齐主题数」是 4。

## 5. 三处口径与证据

### 5.1 家具勋章 = 「集齐的主题数」，不是「拥有的去重主题数」

内容包 `building_data.CustomData.Furnitures`：2918 件家具、2529 件有 `ThemeId`、141 个主题。

官服存档 `building.furniture`：142 个家具 id、覆盖 13 个主题、47 件无主题。逐主题 owned/total：

```
furniM_set_basicRoom   15/15 COMPLETE
furni_set_photoStudio  19/19 COMPLETE
furni_set_snowVenue    18/18 COMPLETE
furni_set_warehouse    12/12 COMPLETE
（其余 9 个主题 1/17、2/19、2/21、10/18、5/16、4/18、2/15、4/16、1/22）
```

集齐 4 个主题，恰好等于官服 `medal_build_furniset_02/03` 的 `[[4,5]]`/`[[4,10]]`。旧实现数的是「去重主题数」（13），因此在官服档上把这两枚（以及目标 15/30 的两枚前景）推到目标、误点亮。

修法：`FurnitureIndex` 增 `theme_totals` 与 `complete_theme_count()`（逐主题统计拥有件数 ≥ 内容包该主题件数），`medal_progress::furniture_theme_count` 改为调用它。

### 5.2 `CharmUnlock` / `GainCarAccessories` = 活动期内新获取事件，不是拥有量

- `CharmUnlock`（`medal_activity_12side_11`，参数是 48 个标志物 id + 目标 48）：官服存档 `charm.charms` **恰好 48 个键、与参数清单完全一致、值全为 1**，按拥有量算就是 48/48；但官服 `val=[[1,48]]` `fts=-1` —— 只在活动期内解锁了 1 个。
- `GainCarAccessories`（`medal_activity_20side_05/055`，参数是 34 件自走车装备 + 目标 20/30）：官服存档 `car.accessories` 已有清单全部 34 件，官服 `val=[[0,20]]`/`[[0,30]]` —— 活动期内一件没拿（全部是之后获得的）。

两条活动窗口在内容包 `activity_table.BasicInfo` 里都已关闭：`act12side` 1627963200–1629748799（2021-08 多索雷斯假日）、`act20side` 1660190400–1661975999（2022-08 理想城）。

结论：官方口径是「活动窗口内的获得事件计数」。存档里只有「拥有/未拥有」、没有获得时间，本仓也**没有解锁标志物 / 获取自走车装备的端点**，无法重算 ⇒ 这两族退出回算（`return None`），保留存档原值，等有事件源再按窗口累加。

### 5.3 `Sbv3BaseUpgrade` 不能回退 `summary.baseLv`

官服存档：`sandboxPerm.template.SANDBOX_V3.sandbox_2` 为 `null`，而 `sandboxPerm.summary.SANDBOX_V3.sandbox_2.baseLv = 1`；官服 `medal_sandbox_2_03` 的 `val=[[0,5]]`。

⇒ 官方只认主题档里的 `base.level`（无档 = 0），`summary.baseLv` 是进局快照、不是勋章口径。旧实现回退到 summary 会把 0 写成 1（case A 里就是这个差异）。修法：去掉回退，无档按 0。

## 6. 验证

`tmp/s151/probe.mjs`（release `dtnext.exe`，自起服务器、自清 log_dir）**28 断言全绿**：

- A：id 集合不变、`custom` 不变、唯一差异是 `joingame_08` 且只涨进度不改目标；
- B：相对旧输出恰少 5 枚、0 误达成、无新增漏达成、已达成 val 不回退、5 枚指定章不点亮；
- C：5 条半程条目逐字节保留、额外条目全部 `fts>0`、保留条目进度不变；
- D：家具集齐数 = 4 且目标 1 的章点亮；
- 全 case stderr 空。

`tmp/s151/probe-real.mjs`（真实档 `1.json`：1190 枚勋章）**5 断言全绿**：无条目删除、无条目新增（唯一新增 `medal_player_joingame_07` 属 JoinGameDays 随时间达成）、共有条目差异只有「进度增长 / 时间门槛新达成」（`joingame_06`）、二次同步逐字节相同、stderr 空。该档 5 枚相关勋章全部 `fts>0`，本切片不改变它们。

## 7. 局限与后续

- 只有 1 个官服样本（level 60 小号）：高等级档、活动进行中档的窗口内行为未验证；
- 「半程不建条目」口径不变：官服有 `val=[[4,5]]` 这类半程条目，我们仍然不凭空补建（只在已有条目上更新）；
- `CharmUnlock` / `GainCarAccessories` 要真正支持，需要先有「标志物解锁 / 自走车装备获取」事件端点（或活动打开时的获取流水），本轮不新增端点；
- 同一套「官服存档 → seed 导入 → 删分区重算 → 逐条对拍」的方法可直接复用到 mission / charBuild / 解锁链，后续可作为通用验证手段。

## 8. 复现

```powershell
# 1) 在云端抓档（需服务器与账号授权；只读 CGI）
scp $env:USERPROFILE\.ssh\id_ed25519_alicloud_120 ... # 略：见对话记录
node tmp/probe.cjs   # 服务器侧运行，产物 /root/probe/out/<accountId>/
scp root@120.27.249.186:/root/probe/out/<accountId>/syncData.json tmp/off/

# 2) 本地对拍（release exe 内含被测代码）
cargo build --release -p dtnext-bin
node tmp/s151/probe.mjs        # case A-D，28 断言
node tmp/s151/probe-real.mjs   # case E，真实档 1.json
```
