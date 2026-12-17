# rlv2 moveTo + 场景/选项/BATTLE_SHOP pending 取证报告

> task-125 / 只读调研 / 2026-11-13
> 证据分级：**[抓包]** 官方客户端与私服交互抓包（tmp/movescene/pairs.json 等）；**[内容包]** data/package/torappu 解包 excel；**[dump]** 客户端 dump.cs 线格式；**[参考]** DoctorateTs 参考实现；**[推断]** 由上述证据归纳，未直接证实。
> 抓包资产：D:/develop/DoctorateTs/reference/tmp 下 103 个 rlv2_moveTo 文件；配对与聚合产物见 tmp/movescene/（pairs.json / scenes.json / shops.json / rows.json）。

> **实施状态更新（2026-11-23）**：`moveTo`（WAL op=224）、`selectChoice`（op=225）及 zone 推进已接通；选项效果、随机奖励和续幕由显式内容包、事件状态与确定性种子驱动。`type=32` 不期而遇已能生成 SCENE、结算可识别的描述成本/道具奖励、串接续幕，并通过 `/rlv2/moveAndBattleStart` 的 `to:null` 启动遭遇战（复用 op=220，WAL 重放同规则）。Portal 已接入 rogue_2 的时空跳层、rogue_3 深埋迷境、rogue_4 诡谲断章、rogue_5 岁兽残识与 rogue_6 黑潭；rogue_3 仅两种布局有直接抓包，其余按楼层地图 WEAK 回退；rogue_4 隐藏布局与 rogue_5 sky 权重也缺抓包验证。rogue_6 载具移动规则和节点 push 尚未闭环。规则不读取参考侧 `event_choices.json`。

> **不期而遇抓包闭环（2025-01-20）**：`scene_ro4_bat5_enter`（type=32）→ `choice_ro4_bat5_1` → `scene_ro4_bat5_1` → `choice_ro4_bat5_3` → `BATTLE`（stage `ro4_t_5`）→ `to:null` → `battleFinish` / 奖励 / `finishBattleReward`。同日 `ro4_duel_2/3` 的两条 `to:null` 流程来自 type=262144「狭路相逢」，不计入不期而遇证据。抓包客户端与本机内容包标记版本不同，场景/选项/关卡映射需以各自样本边界理解。

## 0 结论速览

1. **moveTo 请求极简**：请求体只有 {"to":{"x":..,"y":..}}；响应是标准 PlayerDeltaResponse（modified.rlv2.current，deleted 为空），cursor.position 立即等于请求的 to，player.state 变为 PENDING，trace 追加一项 [抓包][dump]。
2. **51 对有效样本**（rogue_3 41 对、rogue_2 10 对）：每次 moveTo 只前进一格；落点若是普通节点，pending 为 SCENE 或 BATTLE_SHOP；**没有任何一对落点是战斗节点**——战斗节点只能走 /rlv2/moveAndBattleStart [抓包][参考]。
3. **响应地图是完整 zones 快照**：modified.rlv2.current.map.zones 每次都带全部已进入层（不是增量），节点字段只有 index/pos/next/type/visibility/stage?/zone_end?/attach?/fts?，没有 state 字段 [抓包]。
4. **层推进不在 moveTo 里完成**：上一步的 pending 结算后（selectChoice / finishEvent）才 checkZoneEnd。~~判据是 zone_end 节点~~ **修正（第一百八十二切片取证）**：判据是「当前节点位于本层最大 x 列」，不是 `zone_end` 标志（n=243 停在 (4,1) 的是 WISH type=512；n=159/343 在 x<max 一律 WAIT_MOVE）：cursor={zone:N+1,position:null}、map 追加新层、rogue_3 额外生成 PREDICT pending，confirmPredict 后才是 WAIT_MOVE，此时下一次 moveTo 由客户端从新层入口列中任选 [抓包][参考]。
5. **特殊区键值规则**：普通层 zone_N 键=1..7；portal 特殊区键 = 8 + gameConst.portalZones 数组下标（如 zone_s_3_1a_1→9、zone_s_2_2a_2→88），节点的 id 是内容区 id 而非层键 [抓包][内容包]。
6. **SCENE 的 choices 是家族严格子集**：实测 2~4 个（家族 2~16 个不等），剔除 type=LEAVE，NEXT/关键项常驻，其余随机；值 1/0，0 表示条件未满足但需展示（lockedCoverDesc 有文案）[抓包]。**内容包没有 scene→choice 映射、也没有权重/数量字段，该子集规则无法从内容包推导**——本任务最大风险。
7. **choiceAdditional.rewards 在生成 SCENE 时预 roll 并定格**（不能按 reference 全空实现）：chest/task/wish 等随机奖励项在服务端生成场景时就写入 choiceAdditional[choice].rewards [抓包][参考]。
8. **BATTLE_SHOP 的 id/方法字段全为服务端约定**：id 观测 zone_1_shop / default_shop / zone_6_shop，内容包 grep 0 命中；goods 为 1 招募券 + 1 战术道具 + 分层藏品（+可选 vision/totem/boss 藏品），价格表可从内容包 items.type/rarity 推导；bank 解锁态决定 canBattle/showRefresh；_retainDiscount 是服务端私有键（客户端 dump 无）[抓包][内容包][dump]。
9. **pending index e_N 是全局事件创建计数**，不是移动步数：抓包序列 e_15→e_17→e_35→e_36(PREDICT)→e_37、e_50，包含 PREDICT/战斗等非移动事件；wire 里没有计数字段，服务端必须私有持久化（否则崩溃重放会重号）[抓包][参考]。
10. **现行实现边界**：地图生成、`moveTo`、`selectChoice`、层末推进和 WAL 重放已实现；本调研的历史契约/切片编号仅描述 2026-11-13 之前状态。SCENE 子集和预 roll 仍有抓包拟合部分，内容包未给出完整 scene→choice 图。

## 1 移动合法性与地图更新

### 1.1 线格式

~~~text
RoguelikeMoveToRequest  { to: RoguelikeNodePosition{x:int, y:int} }   // dump.cs:131882-131893
RoguelikeMoveToResponse = PlayerDeltaResponse                         // dump.cs:131894（无自有字段）
~~~

- 抓包请求体逐字只有 to，没有 theme/zone/pendingIndex 等冗余字段 [抓包]。
- 响应外层键恒为 modified / deleted；modified.rlv2 下除 current 外还带主题级数据（outer[theme].bank.reward 等，商店判定用）[抓包]。
- 响应 modified.rlv2.current 含 player（state/cursor/pending/trace）、map（zones），有时带 record 增量；不返回 theme/troop 等未变分区 [抓包]。

### 1.2 前置状态机

PlayerRoguelikePlayerState：NONE=0 / INIT=1 / PENDING=2 / WAIT_MOVE=3（dump.cs:143943）[dump]。

- 只有 WAIT_MOVE 才允许 moveTo：进入层后先 INIT→(finishEvent)→WAIT_MOVE；落点事件未结算时 state=PENDING，此时再 moveTo 应拒绝 [推断，强：客户端 UI 只在 WAIT_MOVE 放开点击]。
- 本仓 finish_event 已按此建模：finishEvent 后 rogue_1/2 直接 WAIT_MOVE，rogue_3 进 PENDING + PREDICT（crates/dtnext-rules-rlv2/src/rlv2.rs:547-609）。
- 非法 moveTo 的官方错误码/文案：**无法取证**。客户端 RoguelikeDungeonNode.CustomZonePlugin.CanMoveToDirectly()/CheckIfMoveTo（dump.cs:176302/176328）只有签名，实现在 RL05/RL06 插件、无方法体；抓包也没有非法请求样本。建议自定 service code 并在契约登记（§6 R4）。

### 1.3 合法目标判定

两种情形 [抓包][参考]：

1. **同层推进**：目标必须在当前节点的 next 列表里（next:[{x,y,hidden:SHOW=0/HIDE=1/APPEAR=2,key:bool}]，dump.cs:176232）。key=true 的边是锁路，需要 unlockRouteItemId × unlockRouteItemCount，不足则拒绝；参考实现 battle-nav.ts:455-724 仅在此时校验并扣钥匙。
2. **新层入口**：cursor.position == null（刚 checkZoneEnd 完）时，客户端可从新层第一列（x=0）任意节点进入；抓包入口坐标实测 z1(0,0)/(0,1)、z2(0,0)/(0,1)、z3(0,2)/(0,1)、z4(0,2)/(0,0)、z5(0,1)、z7(0,1)、z9(0,0)、z88(0,1)。特殊区返回可出现 x>0（zone3 回 (4,0)、zone5 回 (3,1)）[抓包]。

- 抓包中普通移动的 to 恒在 next 中；未观测到越格/回头/跳跃样本，因此“官方是否也校验 next”只有参考实现旁证（强）。
- 参考实现仅当当前位置节点的 next 里找不到 to 时静默不处理（先校验 activeTheme），不区分“非法目标”错误码。
- rogue_3 portal 特区（`zone_s_*`）由 CustomZonePlugin 接管，首步可从入口节点直达后续列。2026-11-23 抓包补齐两种布局的进入、移动和返回；其它 `zone_s_*` 布局仍未取证，不能套用这两种模板。

### 1.4 落点节点的变化（响应 delta 观测）

- cursor.position 置为 to；trace 追加 {zone,position}（长度 4~17 的中局样本，每次 +1）[抓包]。
- 落点节点写入 fts（首次到达时间戳，秒）；已访问节点保留 fts，不会再次刷新 [抓包]。
- 同层邻接节点的 next/visibility/type 可能随侦察揭示而变化：未揭示节点在 rogue_3 中为 type=256(UNKNOWN) + visibility=1(HIDE_INVISIBLE)/2(HIDE_BATTLE)，x=0 列多为真实 type；落点节点显示真实 type（如 4096/512/32768）。抓包未观察到一次 moveTo 内把多个 UNKNOWN 揭成真实 type 的完整样本，仅有局部 delta [抓包]。
- zone_end:true 标记层末节点；落在它上面时 pending 是事件内容，结算后才推进（§1.5）。**注意：结算判据不是这个标志，而是「本层最大 x 列」**（第一百八十二切片抓包修正）。
- attach 是节点附加效果（如 node_effect_G_E2_a、node_effect_boss），在 map 快照与 pending 场景中同时出现；语义未完全取证（疑为层末/首领修饰）[抓包][推断]。

### 1.5 层推进时序（关键实测链）

~~~text
moveTo(req1806)        -> cursor z2 (3,0) 落 zone_end 节点；pending SCENE scene_ro3_chest_enter
selectChoice(req1808)  -> res1807: cursor 仍 z2 (3,0)，pending [e_35 SCENE scene_ro3_chest_1 {choice_leave:1} ... independent:false]
selectChoice(req1810)  -> res1809: cursor {zone:3, position:null}；map.zones 键 [1,2,3]；pending [e_36 PREDICT {predict:{}}]；state PENDING
confirmPredict(1812)   -> 清 PREDICT，state WAIT_MOVE
moveTo(1818)           -> 落 z3 入口 (0,2)，pending BATTLE_SHOP default_shop
~~~

要点：

- 推进发生在**上一步 cursor 所在节点的 pending 全部结算之后**（判据=本层最大 x 列，见 §1.4 修正），不是 moveTo 请求里；moveTo 本身从不改 cursor.zone 的层号（除新层入口首步）。
- checkZoneEnd 行为：生成下一层（map 追加完整层）→ cursor={zone:N+1,position:null} → rogue_3 额外发 PREDICT pending → 其他主题直接 WAIT_MOVE（参考 event.ts:355-447；本仓 rlv2.rs:581-609 已实现 INIT 版）。
- map 快照里新层在生成时即全量下发（含 UNKNOWN 占位节点），所以客户端能在 position=null 时点入口。
- 若 zone 数达到主题上限，结算流程不同（本仓未实现，抓包样本未覆盖末层）[推断]。

### 1.6 幂等 / 崩溃重放

- 同一 to 重复 moveTo：cursor 已是 to，官方应拒绝（客户端不会再发）；本仓实现必须显式拒绝，否则 trace 会重复追加、并可能重发 pending [推断，强]。
- 断线重连：客户端拿 player 快照继续；服务端 WAL 重放必须复现同一 RNG（场景选择/奖励 roll），否则重放后的 choices 与已下发内容不一致，客户端会因 choice 键不存在而报错 [推断，强]。
- 因此 moveTo 的落盘要同时记录：to、产生的 pending（含 content 全文）、选择的 scene/奖励、pending index；不要只记录“移动”这一动作。

## 2 SCENE 生成规则

### 2.1 节点类型 → 场景族

场景 id 形状：scene_<theme缩写>_<stem>_enter（rogue_2 用 scene_，rogue_3 用 scene_ro3_；另有少量 scene_trade1_enter/scene_side1_enter 无主题段）。stem 与节点内容/事件族对应 [抓包]。

| 节点 type（RoguelikeEventType） | 观测到的场景 id | 说明 |
|---|---|---|
| 256 UNKNOWN（未揭示）/INCIDENT(32) | scene_ro3_normal3_enter、scene_ro3_scout_enter、scene_ro3_chest_enter、scene_ro3_ex1_enter、scene_ro3_res1/res5_enter、scene_ro2_*_enter | 事件类，最多样本 |
| 512 WISH | scene_ro2_wish_enter | rogue_2 5 次，恒 {1,2} |
| 16 REST | scene_ro3_rest1_enter/rest4_enter、scene_ro2_rest_enter | rest 家族 |
| 32768 STORY / 65536 STORY_HIDDEN | scene_ro3_story2_enter、scene_ro3_story3_enter | 伴随 attach=node_effect_boss 的强制场景 |
| 1024 SACRIFICE | scene_ro3_sacrifice1_enter | |
| 8192 PORTAL | scene_ro3_portal0301a_enter、portal0202a_enter | |
| 16384 MISSION | scene_ro2_task_enter | 恰 4 choice=全家族 |
| 4096 BATTLE_SHOP | 不产 SCENE，产 BATTLE_SHOP pending（§3） | |
| 1/2/4 战斗类 | moveTo 抓包中不存在 | 只能 moveAndBattleStart |

- 有 attach 的场景可视为强制/固定场景（如 boss 前的 STORY），不随机；抓包样本太少无法判定规则 [推断，中]。
- 内容包 choiceScenes 只有 id/title/description/background/titleIcon/subTypeId/useHiddenMusic，没有“该场景属于哪个节点/事件”的映射；choices 也没有 sceneId 字段。因此**场景族 → 具体 scene 的选择只能从抓包拟合**（风险 R2）[内容包]。

### 2.2 场景实例分布（29 个不同 scene，41 个 SCENE 实例）

| scene | n | 观测 choices 键 |
|---|---|---|
| scene_ro3_normal3_enter | 2 | 1,2,3 |
| scene_ro3_scout_enter | 3 | 1,2,3 |
| scene_ro3_chest_enter | 2 | 1,2,3（3 为 0） |
| scene_ro3_sacrifice1_enter | 1 | 1,5,14 |
| scene_ro3_portal0301a_enter | 1 | 1,2 |
| scene_ro3_portal0202a_enter | 1 | 1,7 |
| scene_ro3_story3_enter | 1 | 1,2 |
| scene_ro3_story2_enter | 1 | 1,2 |
| scene_ro3_rest4_enter | 1 | 3,4,5 |
| scene_ro3_rest1_enter | 2 | {1,5,6} / {1,2,5} |
| scene_ro3_res5_enter | 1 | 1,2,3 |
| scene_ro3_ex1_enter | 2 | 1,2 |
| scene_ro3_res1_enter | 1 | 1,2 |
| scene_trade1_enter | 1 | 1,2 |
| scene_side1_enter | 1 | 1,2 |
| scene_ro2_key_enter | 1 | 1,2 |
| scene_ro2_bossb1_enter | 1 | 1,3,2 |
| scene_ro2_t1_enter | 1 | 1,2 |
| scene_ro2_wish_enter | 5 | 恒 1,2 |
| scene_ro2_grace_enter | 2 | 恒 1 |
| scene_ro2_bossa1_enter | 1 | 1,2,3 |
| scene_ro2_dice2_enter | 1 | 1 |
| scene_ro2_task_enter | 1 | 1,2,3,4 |
| scene_ro2_7_enter | 1 | 1,5 |
| scene_ro2_liar1_enter | 1 | 1,2 |
| scene_ro2_rest_enter | 2 | {1,2,3,4} / {1,4,5,6} |
| scene_ro2_2_enter | 1 | 1,2 |
| scene_ro2_teleport_enter | 1 | 1,2 |
| scene_ro2_king_enter | 1 | 1,2 |

- choices 对象键顺序与抓包 JSON 顺序一致，疑与生成顺序一致（客户端 Dictionary 保持插入序）；本仓无需严格保序，但建议保序以减少与官方 diff [推断，弱]。
- 值观测为 int 1/0（dump 里声明 bool；JSON 数字可被 bool 反序列化器接受）[dump][抓包]。
- 场景载荷还有 independent:false 字段（客户端 dump 的 SceneContent 无该字段，可能为 2024 新版）[抓包][dump]。

### 2.3 choices 子集规则（核心未解）

计算方式：把每个观测 scene 的 choices 键与内容包同前缀家族（choice_<scene stem 去掉末尾 _enter> 前缀）全量比对 [抓包][内容包]。

| scene | 家族大小 | 观测子集大小 | 备注 |
|---|---|---|---|
| ro3_sacrifice1 | 16 | 3 | {1,5,14} |
| ro3_portal0301a | 11 | 2 | {1,2} |
| ro3_portal0202a | 11 | 2 | {1,7} |
| ro2_rest | 15 | 4 ×2 | 两次都含 1,4 |
| ro3_rest1 | 6 | 3×2 | 都含 1、5 |
| ro3_rest4 | 6 | 3 | {3,4,5}（不含 1/2） |
| ro2_7 | 6 | 2 | {1,5} |
| ro3_chest | 4 | 3 | choice_4 被省略 |
| ro2_wish | 7 | 2 ×5 | 恒 {1,2} |
| ro2_grace | 2 | 1 ×2 | 另一项 type=LEAVE |
| ro2_dice2 | 1 | 1 | |
| ro2_task | 4 | 4 | 全含 |

已确认的规律 [抓包，中-强]：

1. type=LEAVE 的选项永不出现在 choices（ro2_grace_2、ro2_bossb1_4、ro2_bossa1_4 等均被剔除）。
2. 子集大小 1~4，多数 2~3；不受家族大小线性影响；NEXT/WISH/REST 的关键选项常驻（wish 恒 {1,2}；rest/rest1 都含 1，rest4 例外）。
3. 值为 0 的选项 = 条件未满足但展示（chest_3 两次都为 0，lockedCoverDesc“需要抗干扰指数大于3”）；说明服务端会保留“条件不满足的展示项”，不能只输出可用项。
4. 内容包 choices 字段只有 id/title/description/lockedCoverDesc/type/leftDecoType/nextSceneId/icon/displayData/forceShowWhenOnlyLeave/isHiddenChoice/sortId，**没有 weight/cond/count**；choiceScenes 没有 choice 列表。⇒ 官方用服务端私有选择器（可能按 type 分层 + 权重 + 条件预筛），无法从内容包推导。
5. 参考实现取全家族且 rewards 全空（battle-nav.ts:764-812），与抓包矛盾，不能照抄。

建议实现（§7 切片 B）：以 type 分层做权重表——前半固定（NEXT/关键 trade）、后半从家族随机 0~2 个；值为 0 项按 lockedCoverDesc 非空保留。先用抓包 41 实例回归，至少保证“数量 1~4、无 LEAVE、关键项在场、0 值仅出现在有 lockedCoverDesc 的项”。

### 2.4 choiceAdditional.rewards 预 roll

- 绝大多数 choice 是 {"rewards":[]}；非空集中在随机奖励类：ro3_chest_1/2 → rogue_3_relic_legacy_105/96；ro3_rest1_6 → rogue_3_totem_R_L6；ro2_wish_1/2 → 随机 rogue_2_relic_*；ro2_task_1..3 → MISSION 类 rogue_2_task_001/008/018 [抓包]。
- 结构：choiceAdditional[choiceId] = {rewards:[{id,type:ITEM=1|MISSION=2,count}], costs:[...]}；本批样本 costs 未见非空 [抓包][dump]。
- 语义：奖励在**生成 SCENE 时** roll 并写死（客户端展示“完成后获得 X”），结算 selectChoice 时按该 rewards 发奖并校验/扣除 costs；因此 moveTo 落盘必须带 choiceAdditional 全文 [推断，强]。
- 随机池推断：rogue_*_relic_* 按主题藏品池；MISSION 用 rogue_2_task_* 表；具体分层/权重未取证 [推断，中]。

### 2.5 强制场景与 attach

- 抓包：req2014 落 type=32768 STORY 节点（attach=node_effect_boss）→ 直接 scene_ro3_story2_enter；req1818 落 BATTLE_SHOP 节点（attach=node_effect_G_E2_a）→ default_shop。推断 attach 决定“特殊场景/特殊商店”而不走随机 [推断，中]。
- 内容包 `gameConst.portalZones` 提供特殊区 id；map key 为 `8 + portalZones` 下标。已确认 `choice_ro3_portal0301a_2` → `zone_s_3_1a_1`（key 9），`choice_ro3_portal0202a_7` → `zone_s_2_2a_2`（key 88）；其它目标的地图布局/场景关联仍未取证。

### 2.6 pending index e_N

- e_N = 该局**全局事件创建序号**：抓包 e_15（155 步）、e_17（161）、e_35（1808 结算）、e_36（PREDICT）、e_37（1818）、e_50（1892），序号跳变与移动步数无关，且 PREDICT 也占号 [抓包]。
- 参考实现 events.ts：RoguelikeEventManager._index 从 0 起每 createEvent 自增，continue 时重置为 pending.length；index = "e_" + _index（events.ts:381）。与抓包一致（强）。
- 线格式 PlayerRoguelikePendingEvent.index 是字符串，服务端必须在私有状态里存下一个 index（玩家存档的 dnExt 或 rlv2.current 私有键），并在 WAL 中参与重放。本仓当前 pending_event 用 e_{step-1}（crates/dtnext-rules-rlv2/src/rlv2.rs:1517），实现 moveTo 时必须改为持久化计数器，否则多事件/PREDICT 时会重号。

### 2.7 建议伪代码（确定性可重放）

~~~text
on moveTo(to):
  require state == WAIT_MOVE
  require to in current_node.next  OR  cursor.position == null
  pay key edge if next.key
  player.state = PENDING; trace.push({zone, position:to})
  node = map.zones[zone].nodes[to]; node.fts //= now（首次）
  switch node.type:
    BATTLE_NORMAL/ELITE/BOSS: 不应出现（由 moveAndBattleStart 处理）
    BATTLE_SHOP / SHOP: pending = build_shop(pkg, theme, zone, node, rng)
    default: pending = build_scene(pkg, theme, node, rng)
  pending.index = next_event_index()
  persist(player, map, pending, rng_state)

build_scene(node):
  family = forced_scene(node.attach) || choose_family(theme, node.type)
  scene = family[rand_int(rng, len(family))]
  choices = pick_choices(scene, rng)   // 排除 LEAVE，关键项常驻，0 值保留 locked 项
  choiceAdditional = {ch: {rewards: roll_rewards(ch), costs: []}}
  return {type:"SCENE", content:{id:scene, choices, choiceAdditional, independent:false}}
~~~

- RNG 用与地图生成一致的 keyed splitmix64（crates/dtnext-rules-rlv2/src/rlv2_map.rs 内已有 Rng 与 seed 派生），key 建议 (run_id, "scene", zone, x, y, event_index)，保证重放稳定。

## 3 BATTLE_SHOP 生成规则

### 3.1 id 规则

| 观测 id | 出现位置 | 次数 | 推断 |
|---|---|---|---|
| zone_1_shop | rogue_3 第 1 层、rogue_2 第 1 层 | 6 | 普通层商店，命名 zone_<layer>_shop |
| default_shop | rogue_3 第 3 层（attach node_effect_G_E2_a）、rogue_2 第 2 层 | 2 | 特殊/事件商店（层末或 attach 决定） |
| zone_6_shop | rogue_3 第 4 层 | 1 | 层号语义不明（zone4 却是 6），疑与特殊区推进/主题层计数有关，置信度低 |

- 内容包全量 grep zone_1_shop/default_shop/withdrawMethod/refreshMethod 均 0 命中 ⇒ 这些字符串是服务端约定，必须自定映射表 [内容包]。
- 参考实现 buildShopContent 用 zone_<layerOf(zone)>_shop 命名（shop.ts:339-527），能覆盖 zone_1_shop，但解释不了 zone_6_shop/default_shop。

### 3.2 goods 组成（10 份观测）

| 抓包 | 主题 | 层 | 落点 | shop id | goods 数 | canBattle | refreshCnt | showRefresh | bank |
|---|---|---|---|---|---|---|---|---|---|
| 1110 | rogue_3 | z1 | (3,0) | zone_1_shop | 6 | false | 0 | false | {cost:1,open:true} |
| 1726 | rogue_3 | z1 | (3,1) | zone_1_shop | 7 | true | 1 | true | cost1 |
| 1818 | rogue_3 | z3 | (0,2) | default_shop | 9 | true | 1 | true | cost1 |
| 1970 | rogue_3 | z4 | (4,2) | zone_6_shop | 9 | true | 1 | true | cost1 |
| 2198 | rogue_3 | z1 | — | zone_1_shop | 7 | true | 1 | true | cost1 |
| 2294 | rogue_3 | z1 | — | zone_1_shop | 7 | true | 1 | true | cost1 |
| 2482 | rogue_3 | z1 | — | zone_1_shop | 7 | true | 1 | true | cost1 |
| 161 | rogue_2 | z1 | — | zone_1_shop | 6 | true | 1 | true | {cost:0,open:true} |
| 351 | rogue_2 | z1 | — | zone_1_shop | 5 | false | 1 | true | open:false |
| 407 | rogue_2 | z2 | — | default_shop | 5 | false | 1 | true | open:false |

- 共同常量：hasBoss=true、_done=false、bank.withdraw=0、refreshCost 缺省（免费）、refreshMethod：rogue_2=dice / rogue_3=direct、withdrawMethod：rogue_2=exchange / rogue_3=fee_add（1110 旧版同为 fee_add/direct）[抓包]。
- goods 常见组成：1 张职业招募券（ticket_*）+ 1 个 ACTIVE_TOOL + 分层藏品（NORMAL/RARE/SUPER_RARE 各至少 1）+ 可选 vision_item / totem / 第二张券 / boss 专属藏品（rogue_3_relic_boss_4a，price=1）；rogue_2 基础 5~6 件，rogue_3 基础 6~7 件，特殊商店 9 件（半价全套）[抓包]。
- 数量与 ADD_SHOP_POS（bank_reward_3/_5）解锁相关：1818 解锁 1..3 → 9 件；1110 仅 1 → 6 件；rogue_2 open:false 样本 5 件 [抓包，推断中]。

### 3.3 价格表

| 商品类别 | price | 依据 |
|---|---|---|
| 招募券 RECRUIT_TICKET | 4 | 抓包 2 张券 price=4；double_4 特殊券=5 |
| 战术道具 ACTIVE_TOOL | 8 | 抓包 tool price=8 |
| 藏品 NORMAL | 8 | items.rarity |
| 藏品 RARE | 12 | items.rarity |
| 藏品 SUPER_RARE | 16 | items.rarity |
| 视野 VISION | 12 | vision_item 6/12 半价 |
| 图腾 TOTEM | 8 | totem_B_E2 4/8 半价 |
| boss 专属藏品 | 1 | rogue_3_relic_boss_4a |

- 价格来源：内容包 items 的 type/rarity 与抓包 origCost 完全吻合（强）；货币是当前 run 的源石锭/金币类（priceId 抓包未细看，实现前需补）。
- 半价样本（1818/1970）：所有 goods displayPriceChg=true、priceCount=origCost/2；折扣如何触发（事件/层/藏品）未取证 [抓包]。
- _retainDiscount = priceCount/origCost（1 或 1.5）：ro2_relic_grace_27 orig 8 → price 12 retain 1.5（涨价档），其余为 1；该键不在客户端 ShopContent/Goods 声明中，属服务端附加字段，客户端忽略 [抓包][dump]。

### 3.4 bank / canBattle / showRefresh / refreshCnt

- 内容包 bankRewards（rogue_2/rogue_3 同 5 档）：bank_reward_1 UNLOCK_WITHDRAW(25)、_2 UNLOCK_SHOP_BATTLE(100)、_3 ADD_SHOP_POS(200)、_4 UNLOCK_ITEM(325)、_5 ADD_SHOP_POS(500) [内容包]。
- outer[theme].bank.reward 记录已购买档位：1110 仅 1 → canBattle=false；1726/1818/161 含 1..3 → canBattle=true；407/351 bank.open=false 且 showRefresh=true，疑 bank 功能未解锁（open 由 outer.bank.show 或首层事件决定，未定）[抓包，中]。
- showRefresh 与 refreshCnt：全部样本 refreshCnt∈{0(旧版),1}，showRefresh 多为 true；shopRefreshCostId=null ⇒ 刷新免费；canBattle 基本跟随 bank_reward_2 解锁 [抓包][内容包]。
- hasBoss=true 恒成立；_done 未见 true（商店未结算样本）；_done/_retainDiscount 需在实现时保留，避免客户端 diff 或后续接口依赖 [推断，弱]。
- canBattle 为 true 时客户端可发起“打劫商店”战斗，走 /rlv2/battleStart（本轮未取证战斗请求形状）。

### 3.5 商店生命周期与落盘

- moveTo 落到 BATTLE_SHOP 节点时生成 ShopContent 全文写入 pending；goods 的 index 是 1..N 序号，购买/刷新需要按 index 定位并改写，因此商店状态必须整体持久化。
- recycleGoods/recycleCount/buyLimit/hasBuyLimit 在抓包中为空/缺省；实现可先省略，但保留键以免客户端 diff。
- 购买/刷新接口（本轮未做）：预计 /rlv2/shopBuy、/rlv2/shopRefresh；实现前需要另一轮抓包。

## 4 其它节点类型的 pending 形状

| 节点类型 | 观测/推断 pending | content 形状 | 证据 |
|---|---|---|---|
| BATTLE_NORMAL(1)/ELITE(2)/BOSS(4)/SAVAGE(134217728) | 无（moveTo 不处理） | — | 抓包 51 对无战斗节点；参考 moveAndBattleStart 先 moveTo 再战 |
| BATTLE_SHOP(4096) | BATTLE_SHOP | ShopContent（§3） | 抓包 10 份 |
| SHOP(8) | SHOP（推断） | ShopContent（无 canBattle 或恒 false） | 未观测 |
| REST(16)/WISH(512)/INCIDENT(32)/TREASURE(64)/ENTERTAINMENT(128)/SACRIFICE(1024)/EXPEDITION(2048)/PORTAL(8192)/MISSION(16384)/STORY(32768)/STORY_HIDDEN(65536)/UNKNOWN(256) | SCENE | SceneContent | 抓包（含 sacrifice/portal/story/mission） |
| ALCHEMY(131072) | ALCHEMY（推断） | Content.alchemy | 参考实现；未观测 |
| DUEL(262144)/STASHED_RECRUIT/SPECIAL_ZONE/SCRAP_SHOP/DOOR/FINAL/EVACUATE/EMPLOY/LIGHT/EMPTY | 未知 | 可能也有独立 pending type | dump 有枚举但本批无样本 |

- 结论：**移动类路由只产出 SCENE 与 BATTLE_SHOP 两类 pending**（本批样本内）；战斗节点不能通过 moveTo 触发，必须 moveAndBattleStart [抓包，强]。
- 参考实现 default→forcedSceneOf 或 createNodeScene 与观测一致（除 choices 子集与 rewards）。

## 5 内容包字段与推导可行性

| 需要的信息 | 内容包是否可得 | 字段/位置 | 结论 |
|---|---|---|---|
| 场景家族（scene id 列表） | 部分 | details.<theme>.choiceScenes（227 条） | 可得 id，但无节点映射 |
| scene→choices 列表 | 否 | details.<theme>.choices（271 条）无 sceneId；无映射表 | 只能抓包拟合 |
| choices 权重/数量/条件 | 否 | choices 字段无 weight/count/cond，仅 lockedCoverDesc | 服务端私有 |
| 随机奖励池 | 部分 | items/choices.displayData | 需按类型自建池 |
| 层布局/节点数 | 否 | zones 仅元数据（id/name/description/background/isHiddenZone） | 需硬编码/拟合（本仓已有 zone1 证据） |
| 特殊区键与 portal | 是 | gameConst.portalZones 数组 | 键=8+下标（强） |
| 商店商品池/价格 | 是 | items.type/rarity | 价格表可推导 |
| 商店 id/方法字段 | 否 | 无 | 自定映射 |
| bank 档位 | 是 | bankRewards 5 档 | canBattle/位置数可推导 |
| 事件序号上限/层数 | 部分 | gameConst 内相关键（未细查） | 需补查 |

- 内容包 details.rogue_2 59 个 key、details.rogue_3 zones 337（330 个 zone_s_*）；choices 271 条全部字段已 dump 过，确认无隐藏关联字段 [内容包]。
- 本仓已有 zone1 生成证据（tmp/rlv2/zone1-captures.md），可扩展到 2..7 层，但每层布局仍需更多抓包回归；特殊区目前只有上述两个布局样本。

## 6 未验证 / 风险

以下 R1-R10 是 2026-11-13 调研时的风险快照；已实施项以本节 6.1 和现行 [rlv2 审计](../audit/rlv2.md) 为准。

### 6.1 不期而遇实现补充（2026-11-23）

- **已闭合样本**：2025-01-20 `scene_ro4_bat5_enter`（地图 type=32）→ `choice_ro4_bat5_1` → `scene_ro4_bat5_1`（只展示 `choice_ro4_bat5_3`）→ `BATTLE` → `/rlv2/moveAndBattleStart` `{to:null,stageId:"ro4_t_5"}` → `BATTLE_REWARD` → `finishBattleReward` 回原 cursor 的 `WAIT_MOVE`。入口/续幕选项及 stage 由 `D:/develop/DoctorateTs/reference/tmp/rlv2/` 配对抓包确认；内容包元信息为 2.7.91，抓包客户端版本未证明相同。
- **节点与战斗约束**：`to:null` 仅在 cursor 对应 type=32 节点且有 state=0 的 BATTLE pending 时接受；请求 stage 必须属于当前主题，若地图已有 stage 则必须匹配。stage 缺失时由请求补入 map，客户端 stage 的主题内合法性是当前可验证边界。
- **未闭合处**：官方包没有完整的 scene→choice 图。本实现按 `ChoiceScenes`/`Choices`/`Items` 生成入口候选、描述成本与奖励；续幕编号映射和 scene 子集存在推断。不同主题全部事件分支尚无完整闭环抓包；非 Portal 的 `JUMP/JUMP_PROB` 与 MISSION 进度仍未覆盖。`ro4_duel_2/3` 属 type=262144「狭路相逢」，不作为 type=32 证据。

### 6.2 rogue_3 portal 特殊区（2026-11-23）

- **进入证据**：`choice_ro3_portal0301a_2` 把 cursor 置为 `{zone:9,position:null}` 并加入 `zone_s_3_1a_1`；`choice_ro3_portal0202a_7` 对应 key 88 与 `zone_s_2_2a_2`。两项均从 `gameConst.portalZones` 按 `8 + 下标` 定位。内容包描述要求消耗 1 点 vision；第一条响应观察到 3→2，进入时 trace 不追加节点。
- **移动/返回证据**：zone 9 从 null cursor 直达 `(1,0)` 时 trace 还记录自动经过的 `(0,0)`；zone 88 从 null cursor 进入 `(0,1)` 时只记录目标。特殊区末列选择 `choice_leave` 后 cursor 回到 trace 中最近的普通区位置，`map.zones` 保留特殊区。
- **实现边界**：上述两个布局按抓包生成；其余合法 `zone_s_*` 目标使用对应普通层地图结构回退，未验证官方是否同形。zone 9 隐藏终点类型按已观测候选作确定性选择。证据文件：`D:/develop/DoctorateTs/reference/tmp/rlv2_selectChoice_res_1867.json`、`res_1891.json`、`res_1895.json`、`res_2337.json`、`res_2339.json`、`res_2355.json`。

| # | 风险 | 影响 | 缓解 |
|---|---|---|---|
| R1 | **choices 子集无法从内容包推导** | 场景选项与官方不一致，客户端可能因缺少预期选项/多出选项而表现异常（视觉/流程），但不会崩（客户端按服务端下发渲染） | 用 41 实例回归拟合权重表；把规则集中在 rlv2_scene.rs 一个函数，后续按抓包迭代 |
| R2 | 场景族→scene 选择规则未知（无映射表） | 可能选到不该出现的场景（例如 boss 场景提前出现） | 优先保守：按 type 白名单 + 已观测 scene 列表；未知 type 用通用 family |
| R3 | 层布局 2..7 与特殊区无充分证据 | 地图形状与官服不同；入口坐标/节点数与抓包不符 | 只锁已观测 theme/层；每层记录 schema 与抓包 diff；先实现 rogue_3 1..7 + 已观测 zone_s_* |
| R4 | 官方非法移动错误码未知（dump 无实现体） | 客户端错误提示差异 | 自定义 service code 并在契约登记；抓包补齐前不承诺文案 |
| R5 | pending index e_N 无 wire 计数字段 | 崩溃重放/多事件重号，客户端可能拒绝或错位 | server-private 持久化 next_event_index，WAL 参与重放；探针覆盖 kill -9 重放 |
| R6 | 商店 id/withdrawMethod/refreshMethod 无内容包来源 | 商店表现与官服不同 | 自定映射表 + 抓包回归；先实现 zone_1_shop/default_shop |
| R7 | 折扣触发条件未知（半价/涨价档） | 价格不一致 | 先只实现无折扣 + 显式保留 _retainDiscount 键；后续补 |
| R8 | 客户端 dump 版本旧（缺 independent/_retainDiscount/withdrawMethod/refreshMethod） | 新字段含义靠抓包猜 | 以抓包 wire 为准；新增字段用 Map 透传，不硬编码结构体 |
| R9 | 战斗/购买/刷新接口未取证 | moveTo 之后的链路无法端到端验证 | 分切片交付，先 moveTo+SCENE；BATTLE_SHOP 只生成不消费 |
| R10 | rogue_1/rogue_4/5/6 无样本 | 通用实现可能不兼容其他主题 | 代码按 theme 分支，未支持主题返回明确错误 |

## 7 实现拆分建议

### 切片 A：moveTo 合法性 + 地图扩展 + WAL（后端）

改动文件（预计）：

- crates/dtnext-rules-rlv2/src/rlv2.rs：新增 move_to(state, pkg, to, now)，校验 state=WAIT_MOVE、next 边/新层入口、钥匙扣费、trace/fts 更新；pending_event 的 index 来源改为持久化计数器。
- crates/dtnext-rules-rlv2/src/rlv2_map.rs：generate_zone 去掉“仅第 1 层”，支持 2..7 与特殊区（键=8+portalZones 下标，id 用内容区 id）；抽 zone_id(theme, zone)。
- crates/dtnext-shard/src/lib.rs + persist.rs：新增 OP_RLV2_MOVE_TO（下一号 220），写路径与 replay。
- crates/dtnext-contract/src/generated.rs：/rlv2/moveTo implemented 置 true（契约生成器重跑）。

断言清单：

1. state!=WAIT_MOVE 时 moveTo 拒绝；2. to 不在 next 且 position!=null 拒绝；3. key 边无钥匙拒绝、有钥匙扣 1；4. cursor/trace/fts 正确；5. 响应 map=完整 zones 快照；6. kill -9 后重放 trace/地图一致、无重复事件；7. 真实档零差异（未调用新接口时）。

### 切片 B：SCENE 生成（含 choices 子集与预 roll 奖励）

改动文件：新建 crates/dtnext-rules-rlv2/src/rlv2_scene.rs（或 rlv2.rs 内子模块）：choose_scene_family、pick_choices、roll_choice_rewards；rlv2.rs 的 move_to 落点分支调用。

断言清单：

1. 41 个抓包实例回放：choices 数量 1~4、无 LEAVE、关键项在场、0 值仅出现在 lockedCoverDesc 非空项；2. choiceAdditional 键与 choices 键完全一致；3. rewards 非空项按类型/池正确；4. 同一 seed 重放结果一致；5. rogue_3 场景 id 前缀正确、forced 场景（attach）不随机。

### 切片 C：BATTLE_SHOP 生成与展示

改动文件：新建 crates/dtnext-rules-rlv2/src/rlv2_shop.rs：build_shop_content(pkg, theme, zone, node, rng)、shop_price(item)、bank_state(outer)；rlv2.rs move_to 分支调用；契约无需改（/rlv2/moveTo 已开）。

断言清单：

1. zone_1_shop goods 5~7 件、含 1 券 1 道具、分层藏品；2. 价格表正确；3. bank 未解锁时 canBattle=false/open=false；4. 半价样本 displayPriceChg/priceCount；5. _retainDiscount 保留；6. kill -9 重放商店内容一致；7. 10 份抓包结构逐个 diff（忽略随机商品）。

## 8 附录：取证资产与复现

- tmp/movescene/lib.mjs：稳健 loader（处理 Python bytes / 双 JSON 字符串 / 截断）。
- tmp/movescene/pairs.json：51 对 moveTo 请求+响应（含绝对路径、reqBody、current、外层键）。
- tmp/movescene/rows.json：每对 theme/cursor/trace/zones/落点节点/pending 摘要。
- tmp/movescene/scenes.json：29 个场景聚合（choices/choiceAdditional）。
- tmp/movescene/shops.json：10 个 BATTLE_SHOP 全字段。
- tmp/movescene/*.mjs：summary/extract/rows/family/choices/shops2/zones2-4 分析脚本，可直接 node tmp/movescene/summary.mjs 复现。
- 抓包源目录：D:/develop/DoctorateTs/reference/tmp（rlv2_moveTo_req_NNNN / rlv2_moveTorequestNNN 等 103 文件）。

> 本文所有行号以 2026-11-13 工作区版本为准；代码引用为 crates/dtnext-rules 当前实现。
