# misc 族审计（9 路由：reslock / admin / templateTrap / performanceStory / survey）

> **2026-12-09 补充**：旧表的 `/admin/getVersion` 固定回执已过时。当前端点返回构建版本；PC 调试面板 `UIDebugVersionInfo.Show` 通过原生 `PlayerRawJsonResponse` 读取，而非独立 DTO。还没有验证调试面板实际渲染。


> `/reslock` 四条于 2026-11-16 完成修复、原生及新旧 WAL 复核，见[保险库／回溯报告](reslock-retro-2026-11-16.md)。新增分类、int32、有效期和形状门控，准备态提交防止失败污染状态；下文相关实现说明保留为历史证据。

> `/survey` 于 2026-11-16 再次复核，已修复恒 `{}` 成功体，服务未配置时明确拒绝，并通过原生拒绝回调验证；见[联合报告](setting-survey-story-2026-11-16.md)。下文的问卷 stub 行为保留为历史证据，不能据此声称问卷服务已实现。

- 范围：本批剩余的 9 条路由（reslock 4、admin 2、templateTrap 1、performanceStory 1、survey 1）。
- 方法：9/9 路由判定 → `contracts/endpoints.json` + `crates/dtnext-net/src/server.rs` handler + rules/shard/WAL 实现 + 2.7.71 客户端反编译 wire 类 + 内容包/真实存档实测 + 独立探针 `tmp/slice-misc/probe.mjs`（87 断言）+ 参考实现（DoctorateTs / ODPY / Lua 管道）对照。判据优先级：真实档/内容包数据 > 客户端 wire > 参考实现。
- 档位：OK=可直接用；WEAK=可用但语义/校验不足，单账号开发可接受；DEV=与官方或客户端契约不符，会功能缺失/错乱；BUG=崩溃/必然错误；MISSING=无实际实现。未跑真机=标"未验证"。
- 与 `battle.md` 的关系：`battle.md:128-136` 已对 templateTrap / performanceStory / survey / admin×2 逐行判定（2 OK / 3 WEAK），本表复核后维持原判；reslock 4 条为本表新增。注意 battle.md 该小节标题写「其它（10）」但表内实有 8 行（76 = 68 + 8），汇总去重时以本表 9 行为准。 入总表只计 **reslock 4 条（2 OK / 2 WEAK）**；其余 5 条（admin×2/templateTrap/performanceStory/survey）已在 battle 面计数，不重复计入。

## 结论先行

| 族 | 路由数 | OK | WEAK | DEV | BUG | MISSING | 一句话结论 |
|---|---|---|---|---|---|---|---|
| reslock | 4 | 2 | 2 | 0 | 0 | 0 | 存入资格（578 件）+ 容器搬移 + 归零保留与官服库存惯例一致；消耗品 ts/实例语义无官方样本 → 2 WEAK；被拒请求也落 WAL（垃圾记录，重放 warn skip） |
| templateTrap | 1 | 1 | 0 | 0 | 0 | 0 | 与参考实现逐分支一致；真实档 domain 形状匹配，echo+delta 客户端可消费；不建新 domain（与参考一致） |
| performanceStory | 1 | 1 | 0 | 0 | 0 | 0 | 变体白名单 fail-closed；unlock 存档形状被客户端类证实；时间与前置条件仍有证据缺口，见下文 |
| survey | 1 | 0 | 1 | 0 | 0 | 0 | 恒返回 `{}`，客户端 `StartSurveyResponse.url` 无值；无内容包/邮件数据源，与参考实现同为 stub |
| admin | 2 | 0 | 2 | 0 | 0 | 0 | ODPY 管理端别名，无官方游戏客户端调用面；恒 `{status:0,result:0}` |
| **合计** | **9** | **4** | **5** | **0** | **0** | **0** | 无 BUG；reslock 是唯一有真实游戏语义的新增面，核心链路 OK |

一句话结论：9 条全部路径可达且无崩溃/必然错误；需要后续动作的只有 reslock consumable 的 ts/实例语义补样本与 survey 的 url 数据源。**契约元数据缺口已在第一百七十四切片修复**（`contracts/type-overrides.json` 4 条手工映射 + 重生成，见文末「修后状态」）。

TOP 修复/遗留（路径 + 一句修法）：

1. ~~`contracts/type-map.json`：`/reslock/lockInventory`、`/reslock/lockConsumable` 的 request/response 为 null、envelope 误为 plain（unlock* 同类是全量 delta），与 `endpoints.json` 的 delta 不一致~~ → **已修（第一百七十四切片）**：`contracts/type-overrides.json` 新增 4 条手工映射（reslock lockInventory/lockConsumable、templateTrap/setTrapSquad、performanceStory/startStory 仅 request），重生成后 348 paths / 188 both / 151 unmatched / 18 overrides；`/performanceStory/startStory` 的 response 保持 null 是正确口径（2.7.71 CS 树只有 abstract `ExaminResponse`，不存在具体响应类）。
2. reslock 被拒请求仍写 WAL（先写后校验）：4 次 400 → `wal-0.log` 33→449B，重启重放 4 条 warn skip；不影响状态，但垃圾记录会累积（与第一百一十五切片「被拒助战留 WAL」同模式）。
3. `/reslock/unlockConsumable` 缺失实例时按 `reslock.ts` 重建：官方无 reslock 容器样本，ts 语义待真机/官服样本核对。
4. `/survey/startSurvey` 恒 `{}`：若后续播种 `TYPE_SURVEY` 调查邮件，客户端会用空 url 打开 MiniWeb → 邮件播种侧禁用调查邮件，或返回可打开的占位地址。
5. admin 两条保持 stub；若要用作运维入口需自定义版本响应协议（当前 `AdminVersionResponse` 在客户端不存在）。
6. `act32side` 领域的初始化、解锁及编组规则见[水晶箭行动](../design.md#限时活动)。

## 路由判定表（9/9）

| # | 路由 | 档位 | wire/契约 | 事实与证据 |
|---|---|---|---|---|
| 1 | /reslock/lockInventory | OK | envelope delta、auth=true；body `{itemId:string, count:i64}`；客户端 `ItemRepoReslockInventoryRequest.cs:10/:14`，Response 继承 `PlayerDeltaResponse` | `reslock.rs:114-137`：先 `assert_reslockable`（`item_table.Items[itemId].CanReslock=true`，实测 578 件），余额不足 400，`reslock.inventory[item]+=count` 且 `inventory-=count`；shard worker `lib.rs:6039-6060` 先 WAL(op=96) 后 apply。探针 A6-A15：200+delta、真实档 `p_char_391_rosmon` 1→inventory 0/reslock 1、余额不足/非资格/0/缺 count/未知 item 全 400 |
| 2 | /reslock/unlockInventory | OK | 同上；客户端 `ItemRepoResUnlockInventoryRequest` | `reslock.rs:140-160`：不查资格（版本变化后历史物品可取），`locked<count`→400，`inventory+=count`、reslock 归零保留。探针 A16-A20：200+恢复 1、reslock 条目 0 保留、重复 unlock/未存入 400 |
| 3 | /reslock/lockConsumable | WEAK | body `{itemId, instId, count}`；客户端 `ItemRepoReslockConsumableRequest.cs:10/:14/:18` | `reslock.rs:163-206`：要求 `consumable[item][inst]` 存在、ts 复制进 reslock、归零保留；探针 B1-B8（注入 `randomMaterial_3["5"]` count 3 → lock2 后实例 1/reslock 2/ts -1；超额、未知/非整数 instId、0、缺 count 全 400）。WEAK 理由：官方 reslock 容器无真实样本；ts 取原实例 ts vs now 未取证；参考实现零计数时 delete，本仓保留 0 |
| 4 | /reslock/unlockConsumable | WEAK | 同上 | `reslock.rs:209-251`：reslock 条目必须存在，实例在→count+，实例缺失→按 reslock.ts 重建；探针 B9-B16（200、1→2、归零保留、重复 400）。同 #3 的样本/ts 不确定性 |
| 5 | /templateTrap/setTrapSquad | OK | envelope delta；body `{trapDomainId?, trapSquad?}`；契约 7954-7991 **无 response_layout**；客户端 `SetTemplateTrapRequest.cs:10/:14`，Response `: PlayerDeltaResponse + trapDomainId + trapSquad` | `template_trap.rs:34-70`：domain/scaffold 校验失败→`{applied:false}`；同值→applied=true/changed=false；变更→整分区写。shard worker `lib.rs:6582-6627`：changed 才 WAL(op=127)，applied→echo+delta，rejected→`{result:1}+delta`。探针 C1-C15：首同步逐字节不变、成功 echo+delta、同值空 delta、未知 domain/缺参/空 body→result1、类型错 400、kill -9 重放保持、无 WARN |
| 6 | /performanceStory/startStory | OK | envelope delta；body `{storyId}`；客户端 `PerformanceStoryRequest.cs:10`；存档 `PlayerPerformanceStory.unlock: Dictionary<string,int>`（`PlayerPerformanceStory.cs:11`），`HasVariantStoryUnlocked = unlock.ContainsKey(storyId)`（`PlayerDataModel.cs:295-303`） | `performance_story.rs:23-58` 变体白名单取 `display_meta_table.StoryVariantData`（实测 2 条，template 前缀 `PerformanceStory`）；`:61-91` 未登记→400「未知演出剧情」，`unlock[storyId]=1` 幂等。探针 D1-D12：变体键与剧情键均 200、只写 unlock、重复稳定、未知/缺参/类型错 400、kill -9 重放保持 |
| 7 | /survey/startSurvey | WEAK | envelope plain；body `{surveyId?}`；客户端 `StartSurveyResponse.cs:10 url:string`（**不继承** PlayerDeltaResponse） | `server.rs:3169-3175` 解析后丢弃、恒回 `json_ok(b"{}")`；客户端 `HomeMailDetailState.cs:202-257` 用 `response.url` 打开 MiniWeb。探针 E1-E3：`{}` 与带 surveyId 均 200 `{}`、类型错 400。内容包无 survey 文件、mails seeds=0 ⇒ 当前不可达；参考 `misc-alignment/routes.ts:31` 与 ODPY `other.py:81-88` 同为 stub |
| 8 | /admin/cheat | WEAK | envelope plain；body `{cmd?}`；客户端 `CheatRequest.cs:10 cmd`、`CheatResponse` 空类、`ServiceCode.cs:89` | `server.rs:3176-3181` 解析后丢弃、恒回 `{"status":0,"result":0}`；无客户端发送点（ODPY 管理端别名）。探针 E4/E5/E7：200 恒定体、缺 uid/secret→401；参考 `misc-alignment/routes.ts:228-238` 一致 |
| 9 | /admin/getVersion | WEAK | envelope plain；request null；response `AdminVersionResponse`（客户端无此类、无对应 ServiceCode） | `server.rs:3182` 恒回 `{"status":0,"result":0}`；探针 E6 200。仅保证路径可达，无版本语义 |

## 关键证据汇总

### 内容包 / 真实档实测

- `data/excel/item_table.json`：`items` 1593 条；`canReslock=true` 恰 **578** 件（`reslockStatus` 分布 0:937、1:2、2:76、HIGH_PRIORITY:578）。578 件按 `classifyType`：MATERIAL 525、CONSUME 40、数字 `1`（=CONSUME）3、数字 `3`（=MATERIAL）10；按 `itemType` 与客户端 `CONSUMABLE_TYPES` 判定的容器类别 **0 冲突**（10 件数字 ClassifyType 中 `randomMaterial_act55side/7d5/message5` 的 itemType 30=VOUCHER_MGACHA）。
- 真实档 `data/user/databases/1.json`（user 顶层 52 键，1,319,667B）：`reslock` / `performanceStory` / `survey` 三块 **整块缺失**；inventory 400 件中 **296 件 count=0**、consumable 110 itemId/45 实例中 36 件 count=0、抽样 ts 全 -1 ⇒ 官服惯例 = 归零保留条目（客户端 `ItemRepoUtil.cs:356/:361` 按 num>0 过滤隐藏）。
- 真实档 `templateTrap` = `{domains:{act32side:{traps:{trap_rnfcar,trap_ads,trap_edd 各 count:1}, squad:["trap_ads","trap_edd"]}}}`；`display_meta_table.storyVariantData` 2 条（`obt/main/level_main_15-15_end_variation01/02` → storyId `obt/main/level_main_15-15_end`，template `PerformanceStoryH5GameChoice`，startTime 1743998400 / endTime 1745179199）；`data/excel` 无任何 survey 文件。
- 可存入候选：inventory 中 reslockable 且 count>0 的 14 件（全部 `p_char_*` 信物 count 1，如 `p_char_391_rosmon`）；consumable 中 reslockable 且 count>0 的 **0 件**（探针把 `randomMaterial_3` 实例 `"5"` 从 count 0 改为 3 注入用例）。

### 客户端 wire 事实（2.7.71 反编译，前缀 `Assembly-CSharp/`）

- reslock：`Torappu/ItemRepoReslockInventoryRequest.cs:10/:14`、`ItemRepoResUnlockInventoryRequest`、`ItemRepoReslockConsumableRequest.cs:10/:14/:18`、`ItemRepoResUnlockConsumableRequest`，四个 Response 均继承 `PlayerDeltaResponse`；`Torappu/PlayerReslock.cs:11/:15`、`PlayerDataModel.cs:261`；`ItemRepoUtil.cs:340-346/:356/:361`；`ItemRepoReslockConfirmState.cs:360-402` 按 IN_RESLOCK 选 unlock、按 `classifyType==CONSUME` 选 consumable；`ServiceCode.cs:326/329/332/335`。
- templateTrap：`Torappu.UI.TemplateTrap/SetTemplateTrapRequest.cs:10/:14`、`SetTemplateTrapResponse.cs:6/:10/:14`（继承 PlayerDeltaResponse 并回显 domain/squad）、`TemplateTrapState.cs:275-308` 消费、`ServiceCode.cs:542`。
- performanceStory：`Torappu/PerformanceStoryRequest.cs:10`、`PlayerPerformanceStory.cs:11`、`PlayerDataModel.cs:274/:295-303`、`Torappu.AVG/AVG.cs:89-112/:116-154/:176-179`、`ServiceCode.cs:221`。
- survey：`Torappu/StartSurveyRequest.cs:10`、`StartSurveyResponse.cs:10`（url，**不继承 delta**）、`Torappu.UI.Home/HomeMailDetailState.cs:202-257`、`ServiceCode.cs:275`。
- admin：`Torappu/CheatRequest.cs:10`、`CheatResponse` 空类、`ServiceCode.cs:89`；C# 中无 `AdminVersionResponse`、无 `/admin/getVersion` ServiceCode ⇒ 两条不属于官方游戏客户端调用面。
- 枚举：`ItemClassifyType` NONE=0/CONSUME=1/NORMAL=2/MATERIAL=3/MEMENTO=4（带 StringEnumConverter，兼容整数）；`ItemType` 序号 NONE=0…MATERIAL=3…VOUCHER_MGACHA=30。

### 参考实现 / 旁证对照

- DoctorateTs `app/game/modules/reslock/reslock.ts:69-82` 资格同源；`:91-108` lockInventory；`:119-138/:170-211/:220-262` 在归零时 **delete 条目**（与官服真实档的保留惯例相反；本仓选择保留，更贴近官服，客户端 num>0 过滤两种都兼容）。
- DoctorateTs `templateTrap/template-trap-actions.ts:27-47` 与 `routes.ts:18-30` 与 Rust 逐分支一致（含 `{result:1}` 拒绝信封）；`user/progress.ts:26-56` 与 `performance_story.rs` 一致（fail-closed BadRequest + unlock=1）。
- `misc-alignment/routes.ts:31`（survey 恒 `{}`）、`:228-238`（admin 别名恒 `{status:0,result:0}`）与本仓一致；ODPY `other.py:81-88` / `story.py:22` / `quest.py:331-343` 同为 stub/仅回 delta。
- Lua 权威 `D:/develop/dts-perf-base-r2/lua/server/item-pipeline.lua:390-395`（`_Inventory` 归零不删）、`:401-435`（`_Consumable` 归零不删、新建实例 `ts=-1`）、`:307-337`（余额校验），`consumable.lua:16-33/52-80`（instId 正整数）。

### 代码语义要点

- net 层 4 条 handler `server.rs:2734-2811` 解析失败 400，统一发 `ShardRequest::Reslock{uid,now,kind,item_id,inst_id(None=inventory/Some=consumable),count}`；templateTrap `:3135-3152`、performanceStory `:3153-3168`、survey `:3169-3175`、admin `:3176-3182`。
- `reslock.rs:85-101` 读/整分区写（缺失补 `{inventory:{},consumable:{}}`）；`:254-274` `apply_reslock` 在线与 WAL 重放共用；服务端不校验 classifyType（容器由客户端选端点决定），只校验资格/余额/存在性/计数>0。
- WAL：reslock worker `lib.rs:6039-6060` **先** `log_record(OP_RESLOCK=96，persist.rs:951)` 后 apply；replay `lib.rs:15040-15075` 失败 `warn!("...replay reslock failed; skipping...")`。template worker `lib.rs:6582-6627`、perf worker `lib.rs:6630-6649` 则是先改 state、changed 才 `log_record`（op=127/128，persist.rs:1036/1038），replay `:16089-16129`。
- `performance_story.rs:23-58` 的 `root_record("display_meta_table","clz_Torappu_DisplayMetaData").list("StoryVariantData")` Key/Value 读法与 schema `dict__string__clz_Torappu_StoryVariantData` 匹配；`:61-91` 未登记/空 id 400，`unlock` 非 object 时重建。
- 契约元数据缺口（**已修，第一百七十四切片**）：原 `contracts/type-map.json` 的 reslock lockInventory/lockConsumable 为 `request:null / response:null / envelope:plain`（unlock* 两条才是全量 delta）；templateTrap、performanceStory 为 None/Plain（但客户端请求类存在）；admin/getVersion 无 `AdminVersionResponse` 字段定义（该条保留：官方客户端没有此类，admin 是运维面自定义版本，不改）。修法：`contracts/type-overrides.json` 4 条带 evidence 的手工映射 + `scripts/type-map.ps1` 重生成；`generated.rs` 头部统计随之变为 188 request+response / 151 unmatched。
- 客户端日志：dtnext tracing 写 stdout（stderr 为空），审计断言口径用「stdout/stderr 无 WARN/ERROR」。

### 本轮审计（第一百三十三切片（原计划 132A））

- 审计只读：未改 `crates/`、未改一行代码；9 条中未发现证据充分且可一行修复的 BUG。
- 探针 `tmp/slice-misc/probe.mjs`：A-G 七组 **87/87 PASS**（真实档种子，frozen 1760000000）。A(22) reslock inventory 生命周期/拒绝/首同步 canary；B(17) consumable 生命周期/归零；C(15) templateTrap 成功/同值/负例/kill -9 重放；D(12) performanceStory 变体/幂等/负例/重放；E(9) survey/admin 形状与 401；F(8) 三类写入混合 + SIGKILL WAL 重放；G(4) 被拒请求仍写 WAL 的证据（`wal-0.log` 33→449B、重启 4 条 warn skip、状态不变）。
- 复现：`tmp/slice-misc/probe.mjs`、日志 `tmp/slice-misc/probe.log`、笔记 `tmp/slice-misc/NOTES.md`；服务端 release 二进制 mtime 2026-11-11 12:45:28（未重建，避开另一条线正在改的 `medal_progress.rs`）。

### 判定口径

- OK：wire/契约/数据/机制四方一致，核心状态可验证；WEAK：路径可用但存在未取证的边界语义或简化（单账号 dev 可接受）；本族 DEV/BUG/MISSING 为 0。
- reslock inventory 2 条判 OK：资格 578 与客户端按钮数据同源、归零保留有真实档 296/400 + Lua 管道双旁证、客户端 num>0 过滤；consumable 2 条判 WEAK：多出 ts 复制/实例重建语义且官方 reslock 容器无样本。
- 与 `battle.md` 重叠 5 行判据一致；admin 2 条不判 MISSING —— 属 ODPY 管理端别名、无官方客户端调用面，保证路径可达即可。

### 与 battle.md 逐行对照（去重口径）

| 路由 | battle.md:128-136 判定 | 本表判定 | 说明 |
|---|---|---|---|
| /templateTrap/setTrapSquad | OK | OK | 复核维持：实现/真实档/客户端消费三方一致 |
| /performanceStory/startStory | OK | OK | 复核维持：fail-closed + unlock 形状被客户端类证实 |
| /survey/startSurvey | WEAK（恒 `{}`） | WEAK | 复核维持：另外确认客户端消费 `url` 且无数据源 |
| /admin/cheat | WEAK（恒 status/result 0） | WEAK | 复核维持：无官方客户端调用面 |
| /admin/getVersion | WEAK（无版本语义） | WEAK | 复核维持：无响应类、无 ServiceCode |
| /reslock/lockInventory | 未覆盖 | OK | 本表新增 |
| /reslock/unlockInventory | 未覆盖 | OK | 本表新增 |
| /reslock/lockConsumable | 未覆盖 | WEAK | 本表新增 |
| /reslock/unlockConsumable | 未覆盖 | WEAK | 本表新增 |

### reslock 细节（4 条，协议链 `ItemRepoReslock*`）

- 资格边界：4 条端点中只有 **lock** 校验 `CanReslock`（`reslock.rs:53-66`）+ 容器/余额/实例存在性；**unlock 故意不查资格**（`reslock.rs:9-10` 注释：版本数据变化后历史存入物品必须仍能取出），与官方语义推断一致。
- 容器交叉兜底：同一 `itemId` 若被恶意客户端发到错误端点（CONSUME 物品发 lockInventory，或 MATERIAL 发 lockConsumable），会因 `inventory_count=0` / consumable 实例缺失得到 400 —— 服务端无需再读 classifyType，端点即容器选择（客户端 `ItemRepoReslockConfirmState.cs:360-402` 正是按 classifyType 选端点）。
- 零计数：`read_reslock`（`reslock.rs:85-96`）在分区缺失时补 `{inventory:{},consumable:{}}`；inventory lock/unlock 写 `count:0` 保留条目（`reslock.rs:114-160`）；consumable 的实例与 reslock 条目都归零保留、保留 ts（`:163-251`）。真实档 inventory 296/400 个 `count:0`、consumable 36/45 个 `count:0` → 官服惯例就是保留，参考实现 delete 是简化。
- ts 语义：`lockConsumable` 把实例当前 `ts` 原样写入 reslock 条目（缺省 -1）；`unlockConsumable` 实例存在则只加 count（不更新 ts），实例缺失才用 `reslock.ts` 重建 `{count,ts}`。真实档所有抽样实例 ts=-1，无法区分「获取时间」与「无限制」语义 → 记为未验证（R3）。
- 错误形态：4 条全部用 HTTP 400 + 中文 message（`RuleError::bad_request`）；契约该族 envelope=delta、无业务 `result` 字段，客户端 Response 只有 `playerDataDelta`，故失败走标准 HTTP 错误流。真机是否弹窗/重试未验证（R7）。
- WAL：`reslock_response`（`lib.rs:18303-18339`）在 apply 成功后取 `take_delta_part` 回 delta；重放 `lib.rs:15040-15075` 失败 warn skip。探针 F 证明 lock 记录在 SIGKILL 后能重放且不双写。

### templateTrap 细节

- 请求两字段都可选 → 缺 `trapDomainId`/`trapSquad` 时返回 `{result:1, playerDataDelta:{}}`（HTTP 200，不是 400）；只有 JSON 类型错误（如 `trapDomainId:123`、`trapSquad:"x"`）在 net 层 400 —— 与参考实现 `template-trap-actions.ts:27-47` 的分支口径一致。
- 成功响应 = 要求的 `trapDomainId/trapSquad` 回显 + `playerDataDelta`（`lib.rs:6608-6622` 手工拼 JSON，先 echo 去掉尾部 `}` 再拼 delta）；客户端 `TemplateTrapState.cs:275-308` 用回显初始化 ViewModel 并对 squad 逐项 toast，缺回显会导致 UI 不刷新。
- 本仓只改 `domains[domain].squad`，保留 `traps` 原样（C5 断言通过）；`templateTrap` 整分区缺失/domains 缺失/domain 不存在均 rejected，且不新建脏 domain（与参考 update no-op→false 一致）。
- 同值重复保存：applied=true / changed=false，响应回显 + 空 delta（`{modified:{},deleted:{}}`），不写 WAL —— 探针 C6/C7 验证。
- 顺序：worker `lib.rs:6582-6627` 先改内存 state、changed 才 `log_record`，与 reslock 的「先 WAL 后 apply」相反；两者都在 shard 单写者 actor 内串行执行，崩溃窗口仅影响「已回包但未落 WAL」的极小情形（下一轮快照会补，见 R1 同族讨论）。

### performanceStory 细节

- 白名单来源：`display_meta_table.clz_Torappu_DisplayMetaData.StoryVariantData` 是 `dict<string, StoryVariantData>`，每条 `Key` = 变体 id、`Value.Template` 前缀 `PerformanceStory`、`Value.StoryId` = 剧情 id；规则保留同时接受 Key 与 StoryId 的既有兼容范围。旧探针 D3/D7 只证明本服两种键均可解锁；客户端 `AVG.cs:89-109` 将输入 storyId 交给同步方法，但 `:176-179` 的发包方法反编译失败，不能据此确认请求最终使用哪一种键。
- 存档形状：客户端 `PlayerPerformanceStory.unlock: Dictionary<string,int>`，`PlayerDataModel.cs:295-303 HasVariantStoryUnlocked` 只判 `ContainsKey`，各整数值的业务含义未知。当前规则新增键写 1，已有键直接幂等，不覆写非 1 标记；正常对象仅写 `unlock[id]`，保留其他键和分区字段。
- 时间与前置条件：内容包 `startTime=1743998400 / endTime=1745179199`，还含 `PlotTaskId`、`Param` 和优先级。客户端 `AVG.cs:116-154 _ShouldSyncStoryVariant` 只有残缺反编译，不能证明具体时间门控、H5 选项校验或永久解锁例外。服务端当前未新增这些校验，不能宣称正常客户端必定阻止过期请求；这些仍为证据缺口。
- 提交与恢复（2026-11-17）：先在候选状态执行规则和编码响应，变更时 `append_checked` 成功后才发布状态；拒绝及幂等请求不写 WAL。op=128 恢复已提交的 `unlock[id]=1`，不再依赖当前内容包，仍保留旧 WAL 覆写非 1 标记的实际语义。类型映射通过显式 envelope 覆盖声明 delta，具体响应类继续保持未知。
- 负例：空 `storyId`/未登记 id 400「未知演出剧情」；`storyId:123` 在 net 契约层 400（required_string 类型错）—— 探针 D8-D10 全绿。

### survey / admin 细节

- survey：请求 `{surveyId?}`（可选），`server.rs:3169-3175` 解析后丢弃并恒回 `{}`；客户端 `StartSurveyResponse.url` 是唯一有值字段，`HomeMailDetailState.cs:245-257` 把它塞进 `MiniWebApplication.Params.DEFAULT`。当前 `mails.json` seeds=0、内容包无 survey 表 ⇒ 不可达；若后续播种调查邮件，需要补 URL 数据源或禁用该邮件（R4）。
- admin/cheat：`{cmd?}` 全忽略、恒 `{status:0,result:0}`；C# 无发送点、无 ServiceCode 调用，属 ODPY 管理端别名（`ServiceCode.cs:89` 的 CHEAT 只是路径常量）。`/admin/getVersion` 请求 null、C# 无 `AdminVersionResponse`/无 ServiceCode；两条都只保证路径可达，判 WEAK 而非 MISSING 的理由是：无官方客户端调用面，不存在「功能缺失」的用户可见路径。

### 探针用例清单（87/87 PASS）

| 组 | 断言数 | 覆盖内容 |
|---|---|---|
| A | 22 | reslock inventory 生命周期（锁/取/零保留）、首同步三块 absent canary、二次同步稳定、余额/资格/0/缺字段/未知 item 负例、重复 unlock |
| B | 17 | reslock consumable 生命周期（注入随机材料实例 count3）、ts 复制、实例/条目零保留、超额/未知/非法 instId/0/缺 count 负例、二次同步稳定 |
| C | 15 | templateTrap：首同步不变、成功 echo+delta、同值空 delta、未知 domain/缺参/空 body→result1、类型错 400、负例后不变、kill -9 重放保持 |
| D | 12 | performanceStory：变体键与剧情键 unlock、只写 unlock、重复稳定、未知/缺参/类型错 400、kill -9 重放保持 |
| E | 9 | survey 两形态 200 `{}`/类型错 400；admin/cheat 与 getVersion 恒定体；缺 uid/secret→401；survey/admin 不改 user |
| F | 8 | 三类写入混合（reslock+trap+perf）→ SIGKILL → 重放保持、二次同步稳定、无 WARN |
| G | 4 | 被拒 reslock 请求仍写 WAL：wal 33→449B、重启 4 条 warn skip、状态不变 |

## 对 Rust 高性能设计的启示

1. **元数据也是契约**：同一 path 在 `endpoints.json` 与 `type-map.json` 的 envelope/类不一致（reslock 两条、templateTrap、performanceStory）会让生成物与运行时两套口径；建议 contract-gen 增加一致性校验（同 path 的 envelope 与客户端类必须一致），否则后续文档/测试生成会踩空。
2. **WAL 先写后校验是既定模式，但需要垃圾回收**：reslock 与助战同模式，被拒请求留无效记录；建议把 `log_record` 收紧到「校验通过」分支，或重放时静默跳过并打点计数，避免长期运行 WAL 膨胀与启动 warn 噪声。
3. **零计数保留应作为全局存档规范**：reslock/inventory/consumable 一致保留 `count:0`，客户端按 >0 过滤；其他模块若在归零时删条目，应对齐真实档惯例以减少 delta 差异。
4. **内容包枚举有字符串/整数双形态**：13 件 reslockable 的 classifyType、3 件 itemType 为整数序列化；解析层需统一 StringEnumConverter 语义（数字按枚举序号），否则按字符串精确匹配的模块会漏。
5. **无数据源的接口要显式处理**：survey 返回 `{}` 但客户端消费 `url`；无内容包/邮件数据时应禁止播种调查邮件或返回可打开的占位地址，避免真机点击出现空白 WebView。

## 未验证 / 风险

- R1 被拒 reslock 请求落 WAL：实测 4×400 → `wal-0.log` 33→449B，重启重放 4 条 warn skip、状态不变；风险=长期垃圾记录/启动噪声（与第一百一十五切片助战同模式，非本切片引入）。
- R2 官方 reslock 容器无真实样本：真实档 `reslock` 缺失，零计数/ts 语义只能由 inventory/consumable 惯例 + Lua 管道推断；需真机或官服样本。
- R3 `lockConsumable` 的 ts 取实例原 ts、`unlockConsumable` 缺失实例按 `reslock.ts` 重建：与客户端 `PlayerConsumableItem.ts` 的语义（获取/过期时间？）未验证。
- R4 survey 无数据源且响应缺 url；当前 mails seeds=0 ⇒ 不可达；若后续播种 `TYPE_SURVEY` 邮件会打开空 MiniWeb。
- R5 admin 2 条无官方客户端调用面、返回常量；若用于运维需自定义协议。
- R6 ~~契约元数据缺口未修~~ → **已修（第一百七十四切片）**，见文末「修后状态」。
- R7 未跑真机：wire 结论来自 2.7.71 反编译类与独立探针；reslock 按钮/仓库 UI 的真实交互未在客户端验证。
- R8 templateTrap 依赖活动初始化 domain，当前实现见[水晶箭行动](../design.md#限时活动)。

## 修后状态（第一百七十四切片）

- `contracts/type-overrides.json` 由 14 条增至 **30 条**，新增：
  - `/reslock/lockInventory` → `ItemRepoReslockInventoryRequest` / `ItemRepoReslockInventoryResponse`（envelope=delta，响应基类 `PlayerDeltaResponse`）；
  - `/reslock/lockConsumable` → `ItemRepoReslockConsumableRequest` / `ItemRepoReslockConsumableResponse`（envelope=delta）；
  - `/templateTrap/setTrapSquad` → `SetTemplateTrapRequest` / `SetTemplateTrapResponse`（envelope=delta），并显式列出 `trapDomainId/trapSquad` 字段（类在 `Torappu.UI.TemplateTrap/` 子目录，生成器只解析根协议类字段，类名对了但字段为空）；
  - `/performanceStory/startStory` → 仅 request `PerformanceStoryRequest`（response 保持 null；2.7.71 CS 树没有具体响应类）；
  - 12 条 `/user/*`（login/register/sendSmsCode/changePassword/changePhone/changePhoneCheck/checkIdCard/authenticateUserIdentity/loginBySmsCode/updateAgreement/v1/guestLogin/checkIn）：切片171 手工对齐的字段没有持久化，重生成时被冲掉（QA17 MF-2）；给 [类型映射生成器](../../tools/contract-gen/src/type_map.rs) 的 `OverrideDef` 增加 `request_fields`/`response_fields` 后按 HEAD 逐项持久化，重生成后与 HEAD 语义 diff 只剩 confidence（exact→manual-override）。
- 重新生成：`scripts/type-map.ps1` → 348 paths / 192 request+response / 6 request_only / 147 unmatched / 30 manual overrides（`-Check` up to date）；`scripts/contract.ps1` → 315 endpoints / 348 service codes / 311 covered / 348 type mappings。
- 未修（非缺陷）：`admin/getVersion` 仍无客户端类（运维面自定义响应，不映射）。
