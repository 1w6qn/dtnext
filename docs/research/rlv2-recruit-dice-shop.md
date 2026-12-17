# rlv2 招募 / 骰子 / 商店等交互端点取证

> **当前对照（2026-12-09）**：下文的「TAKE_OUT 尚未接入」是历史判断；当前[通宝规则](../../crates/dtnext-rules-rlv2/src/rlv2/jiyuan/copper.rs)已有投出状态筛选和战斗 `change_reward` 入口，不等于逐件实测或概率已校准。

> task-136（只读调研）。唯一写入：本文件。取证日期：2026-11-13。
> 证据分级：**[抓包]** D:/develop/DoctorateTs/reference/tmp 官方请求/响应；**[读码]** DoctorateTs 参考实现/本仓 Rust；**[内容包]** roguelike_topic_table.json；**[CS]** 客户端类注解；**[推断]** 外推；**[WEAK]** 单源、样本矛盾或不足。
> 相关：rlv2-combat-loop.md、rlv2-battle-reward.md、rlv2-move-scene.md（BATTLE_SHOP 生成）、rlv2-game-settle.md（结算全量）。本文不重复。
> 计数口径：文中 N 对/N 份指可成功配对的请求-响应；原始目录文件数含响应文件、旧命名与重复，故大于任务描述里的请求数。

> **实施状态（2026-11-23）**：招募券常规激活/招募/关闭、助战列表/助战招募、特殊主题存票/取票均已接入契约、rules、shard、HTTP 与 WAL 重放。助战候选按 `{orig,recruit}` 形状缓存并随 WAL 冻结；仅初始招募阶段且 `needAssist=true` 的票允许助战，入队时按内容包信赖上限置满信赖并正常消耗希望。机制按 PRTS Wiki《集成战略》r448680（2026-11-08）校核，具体主题差异仍以内容包为准。response102 抓包显示助战招募返回顶层 `chars` 与 `playerDataDelta`，优先于反编译类 delta-only 形状。存票端点无配对抓包，按参考实现与内容包字段实现并标为 WEAK。其余专题的实施情况见对应审计文档与当前契约。

> **实施增补（2026-11-25）**：补齐候选级一次性招募费用、跨票限次直升预留、主题临时/固定干员候选和 Rogue5 逐层留存券；战斗与商店招募券使用内容包 `change_reward` 改写，战斗候选包含有奖励样本依据的职业、双/四职业及折扣票。Rogue5 通宝 TAKE_OUT 的投出状态尚未接入，故 `copper_buff_S_4_*` 战斗改券效果不生效；战斗池权重和候选概率仍为 WEAK。

## §0 结论速览

1. 全部 greenfield；契约必须由 endpoints.json + contract-gen 生成，不能手改 generated.rs。[读码]
2. 响应以 playerDataDelta 为主；顶层额外字段仅 recruitChar.chars、diceChoice.result、expeditionChoice.result、useTotem.nodeIndex、battlePass.items、gameSettle.game/outer（个别带 pushMessage）。[抓包]
3. 状态由 player.state（INIT/PENDING/WAIT_MOVE）+ pending[0] 控制；pending.index=e_N 必须持久化为私有计数器，不能按长度重算。[抓包][读码]
4. 招募票四态 0/1/2/3；active 生成 list+RECRUIT，recruitChar 消费并写 result/troop，close 只置 3 不删票。[抓包][读码]
5. recruitChar 顶层 chars[0].instId 保留选项号（"26"），troop.chars 重新编号（"1"），不能混用。[抓包]
6. diceChoice 官方仅 LEAVE（18/19）与 REROLL（1/19），result 恒 1；LEAVE 后进入 WAIT_MOVE/SCENE/BATTLE_SHOP/BATTLE_REWARD 四类。[抓包]
7. buyGoods 官方请求是 {"select":["N"],"leave":0}，select 为 string 数组（参考实现写 number 是错的）；售罄只置 count=0；买招募券自动 active+前插 RECRUIT。[抓包]
8. rogue_2 refreshShop 官方行为与参考相反：refresh 先产生 DICE、货品暂不变；diceChoice LEAVE 后才换货并 refreshCnt-1。其他主题直接换货。[抓包][WEAK]
9. leaveShop 空体，清 BATTLE_SHOP 后 checkZoneEnd：6/10 PREDICT、2/10 DICE、2/10 WAIT_MOVE；未见 traderReturn。[抓包][WEAK]
10. expeditionChoice 的 choice 是字符串（可逗号多选），追加 troop.expedition；nodeMission confirm 置 state2 + independent SCENE；closeTip 样本与参考矛盾，giveUp 无抓包。[抓包][WEAK]
11. useTotem 顶层 nodeIndex 是实际作用节点数组（请求 null 时服务端选点）；**作用成功的** totemPiece.used=true（请求 2 个不一定都成功），改 module.chaos，可能 push rlv2ChaosChange。[抓包]
12. battlePass 只写 outer.<theme>.bp.reward 并发 items；bankPut 每次扣 1 gold、outer.bank 累加、status.bankPut+1。[抓包]
13. readEndingChange 与 gameSettle 独立：selectChoice 置 chgEnding=true，readEndingChange 只清标志回 WAIT_MOVE；gameSettle 才读 GAME_SETTLE 收尾。[抓包]
14. 内容包无 V2 希望表、无商店价格表、无战令/图腾专属表；参考实现硬编码 populationFor 与价格，是本批最大数据风险（§3）。[内容包]
15. 建议切片：A 商店离店/骰子+招募（解锁主循环与队伍），B 购买/刷新/远征/图腾，C 节点任务/战令/结局/银行（§7）。

## §1 状态机、pending 与时序

### 1.1 player.state

| 值 | 含义 | 进入 |
| --- | --- | --- |
| NONE | 无对局 | 初始/结算后 |
| INIT | 初始事件未消费完 | createGame、chooseInitialRecruitSet |
| PENDING | pending[0] 待处理 | activeRecruitTicket、moveTo、battleFinish、dice |
| WAIT_MOVE | 可移动 | finishEvent、leaveShop、dice LEAVE、readEndingChange、finishBattleReward |

### 1.2 pending 类型

| type | 产生 | 消费 | 最小 content |
| --- | --- | --- | --- |
| GAME_INIT_RECRUIT | createGame/chooseInitialRecruitSet | 不消费（长期保留） | step、tickets、showChar、team |
| RECRUIT | activeRecruitTicket/买券/战斗奖励 | recruitChar/recruitAssistChar | recruit.ticket |
| DICE | selectChoice sancheck/WISH、refreshShop(rogue_2) | diceChoice | result{diceRoll,diceEventId,diceRuleGroupId}、rerollCount、_isSancheck、_done、_history |
| BATTLE_SHOP | moveTo 商店 | buyGoods/refreshShop/leaveShop | battleShop{id,goods,bank,refreshCnt,...} |
| SCENE | selectChoice/confirm/expedition | selectChoice | scene{id,choices,choiceAdditional,independent?} |
| BATTLE_REWARD | battleFinish | choose/finishBattleReward | rewards、show |
| BATTLE | moveAndBattleStart | battleFinish | battle{stage,...} |
| GAME_SETTLE | battleFinish 失败/终战、giveUp | gameSettle | success、result{brief,record}、detailStr |
| PREDICT | 层推进 | confirmPredict | predict 内容 |
| EXPEDITION | selectChoice 远征 | expeditionChoice | 远征候选（形状 WEAK） |

### 1.3 envelope 与裁剪

- 成功 200，body={playerDataDelta:{modified:{rlv2:{current,outer?}},deleted:{}}}；个别加顶层字段。[抓包]
- current 常见节：player、record、inventory、map、troop、module、buff、game；按副作用裁剪，至少不漏状态节。
- 非法业务多为 200+空 delta（静默 return）；无对局/缺模块才 400。实现要与客户端幂等重试兼容。[读码][推断]

### 1.4 时序

~~~text
INIT: activeRecruitTicket -> RECRUIT+ticket.state1+list
      recruitChar/assist -> state2, RECRUIT removed, troop.chars+1
      closeRecruitTicket -> state3, list=[]
WAIT_MOVE: moveTo -> SCENE/BATTLE_SHOP/PREDICT
  BATTLE_SHOP: buy* -> refresh? -> leaveShop -> checkZoneEnd -> PREDICT/DICE/WAIT_MOVE
  SCENE: selectChoice -> SCENE/EXPEDITION/DICE/...
  DICE: diceChoice LEAVE/REROLL -> 应用结果 -> 下一事件
PENDING(GAME_SETTLE) --gameSettle--> current 八节 null + outer 记账
(独立) selectChoice 置 chgEnding --readEndingChange--> false, WAIT_MOVE
~~~

### 1.5 事件号与幂等

- 新事件共用 next_event_index（本仓 rlv2.rs:1930），不能各用各的；事件号是服务端私有状态，WAL/快照持久化。[读码]
- 幂等：active 对 state!=0 no-op；recruitChar 对 state2+result 返回该 result，state2 无 result 返回空；buy 对 count<=0 no-op；dice 无 DICE 时 result=1+WAIT_MOVE；refresh 对 refreshCnt<=0 no-op；leave 无商店 no-op/400。[读码][抓包]


## §2 逐路由 wire 规格

### 2.1 招募族

#### 2.1.1 POST /rlv2/activeRecruitTicket

请求：{"id":"t_1"}（ticket index）。响应只有 delta，建议回 inventory+player+record。[抓包 res1049]

~~~json
{"playerDataDelta":{"modified":{"rlv2":{"current":{
  "inventory":{"recruit":{"t_1":{"index":"t_1","id":"rogue_3_recruit_ticket_tank_sp",
    "state":1,"list":[{"instId":"0","charId":"char_500_noirc","type":"NORMAL",
      "favorPoint":25570,"potentialRank":5,"mainSkillLvl":1,"skin":"char_500_noirc#1",
      "level":30,"exp":0,"evolvePhase":0,"defaultSkillIndex":0,"skills":[],
      "upgradeLimited":false,"upgradePhase":0,"isUpgrade":false,"isCure":false,
      "population":0,"charBuff":[],"troopInstId":"0"}],
    "result":null,"ts":1689739151,"from":"initial","mustExtra":0,"needAssist":true}}},
  "player":{"state":"INIT","pending":[
    {"index":"e_3","type":"RECRUIT","content":{"recruit":{"ticket":"t_1"}}},
    {"index":"e_2","type":"GAME_INIT_RECRUIT","content":{"initRecruit":{"step":[3,3],
      "tickets":["t_1","t_2","t_3"],"showChar":[],"team":null}}}]},
  "record":{"brief":null}}}},"deleted":{}}}
~~~

- 票不存在/state=2|3/state1 已有同票 RECRUIT → 200 空 delta。合法：state0→1、result null、list 长度 26/27/44/52/56 因票/主题而异、前插 RECRUIT、e_N 递增，GAME_INIT_RECRUIT 保留。
- 候选对象字段见 §4.1；本仓已有 gain_recruit_ticket（rlv2.rs:3346）建 state0 票，本路由在其上补候选生成。
- 内容包：details.<theme>.recruitTickets/items、detailConst.playerLevelTable；候选由账号 `troop.chars` 按 `ProfessionList/RarityList` 筛选，再追加该票 `ExtraCharIds` 中未重复的特殊干员。六个主题均使用这一内容包字段。
- 激活会复用已存在的同票 `RECRUIT` 待办，避免战斗奖励发票后重复入队；state=1 但待办缺失时保留已冻结候选并补回待办，不重新抽取。
- 藏品修正以候选为单位冻结到 `dnExt`：`recruit_cost_once` 只在招募对应候选后消费，放弃释放预留；一次性槽不因选择同票其他候选而消耗。`limited_direct_upgrade` 在开票时预留跨票限额，招募成功后递增限次计数。
- `ExtraCharIds` 合并前会去重，并过滤已在队伍中的主题固定干员；RL06 票配置允许的预设干员例外沿用原规则。
- 成本 M，不阻塞移动；WAL 新 op，payload {id}；随机 list 必须用持久 now/计数作种子，不能 rand()。
- 未验证：候选数量/池过滤规则、希望曲线（§3）、官方是否允许一次生成多票。

#### 2.1.2 POST /rlv2/recruitChar

请求：{"ticketIndex":"t_1","optionId":"26"}。响应顶层 chars+delta，current 恒 [inventory,player,record,troop]。[抓包 res1051]

~~~json
{"chars":[{"instId":"26","charId":"char_199_yak","type":"FREE","evolvePhase":1,
  "level":60,"exp":0,"favorPoint":25570,"potentialRank":5,"mainSkillLvl":7,
  "skills":[{"skillId":"skchr_yak_1","unlock":1,"state":0,"specializeLevel":0,
    "completeUpgradeTime":-1}],"defaultSkillIndex":0,"skin":"char_199_yak#1",
  "upgradeLimited":true,"upgradePhase":0,"isUpgrade":false,"isCure":false,
  "population":0,"charBuff":[],"troopInstId":"0","currentEquip":"uniequip_002_yak",
  "equip":{"uniequip_001_yak":{"hide":0,"locked":0,"level":1}}}],
 "playerDataDelta":{"modified":{"rlv2":{"current":{
  "inventory":{"recruit":{"t_1":{"index":"t_1","state":2,"list":[],
    "result":{"instId":"26","charId":"char_199_yak","...":"同 chars[0]"},
    "ts":1689739151,"from":"initial","mustExtra":0,"needAssist":true}}},
  "troop":{"chars":{"1":{"instId":"1","charId":"char_199_yak","...":"同 chars[0]"}},
    "expedition":[],"expeditionReturn":null,"hasExpeditionReturn":false},
  "player":{"state":"PENDING","pending":[{"index":"e_2","type":"GAME_INIT_RECRUIT"}]},
  "record":{"brief":null}}}},"deleted":{}}}
~~~

- 前置 state=1；op 必须在该票 list 中，希望足够。成功：扣希望、移除该票 RECRUIT、ticket.state=2/list=[]/result=chars[0]；troop.chars 以顺序号新增（instId "1"，不是 "26"）；参考实现同时跑 next_recruit_upgrade_char_buff、任务计数、rogue_5 伺烛客标记等。
- state=2+result 时返回 [result]（幂等）；state=2 无 result/state=3 返回 []。
- 内容包：全局角色表 + playerLevelTable；人口/等级/精英化规则见 §3。成本 M，不阻塞移动（招募可选）。WAL 新 op，payload {ticketIndex,optionId}；候选已在 active 落档，选择消费确定，重放安全。
- 未验证：官方希望扣除公式、首次精二降级细则、mission/record 计数。

#### 2.1.3 POST /rlv2/getTicketAssistList

请求 {"ticketIndex":"t_3","profession":"MEDIC"}；响应只 delta，current 常 inventory，偶带 troop。[抓包 14 请求/11 对]

~~~json
{"playerDataDelta":{"modified":{"rlv2":{"current":{
  "inventory":{"recruit":{"t_3":{"index":"t_3","assistList":["MEDIC"]}}},
  "troop":{"chars":{},"expedition":[],"expeditionReturn":null,"hasExpeditionReturn":false}
}}}},"deleted":{}}}
~~~

- 仅初始招募阶段、`needAssist=true`、state=1 且该票允许请求职业时写入 `ticket.assistList[profession]`；每项含完整 `orig` 名片和按内容包构造的 `recruit` 干员快照，`needAssist` 保持原值。候选来自好友和已登记社交账号；资料不可用时按空列表处理。
- 空结果也是票状态变更，使用 WAL op=284。payload 冻结完整候选快照，重放不重新读取可能变化的社交资料。
- 响应类继承 `PlayerDeltaResponse`，没有独立顶层名单字段；名单保存在招募券并由 delta 下发。
- 仍 WEAK：`powerScore` 暂用现有社交助战路由的占位值；尚未做真实客户端流程回归。

#### 2.1.4 POST /rlv2/recruitAssistChar

请求 {"ticketIndex":"t_1","profession":"MEDIC","assistUid":"221094565","assistCharId":"char_1035_wisdel"}；成功消费该票对应的助战快照、置 state=2、清空 list/assistList、保存 result 和新增 `troop.chars` 实例，并移除该票的 RECRUIT pending。[抓包 6/5]

- 校验请求 UID/干员必须出现在此票按 profession 缓存的名单中，且客户端内容包职业匹配；成功后从 `recruit` 快照取干员、按内容包信赖上限置满信赖、校验并扣除对应希望、添加本局 troop 并累加 `dnExt.rlv2.run.assistRecruits`。
- response102 抓包实际返回 `chars` 和 `playerDataDelta`，并将 `player.property.population.cost` 增加候选 `population`；`chars[0]`、票 result 使用候选 `recruit` 投影，troop 版本剥离消耗和展示字段并分配局内序号。WAL op=285 只存四个请求字段，完整资料已由前序 op=284 写入票并冻结。
- 仍 WEAK：`powerScore` 暂用既有社交助战路由占位值；尚未完成真实好友客户端回归。

#### 2.1.5 POST /rlv2/closeRecruitTicket

请求 {"id":"t_41"}；响应骨架 {"playerDataDelta":{"modified":{"rlv2":{"current":{"inventory":{"recruit":{"t_41":{"state":3,"list":[]}}},"player":{"state":"PENDING","pending":[]},"record":{}}}}}；参考：ticket.state=3、list=[]，票保留，不发放/不删票。[抓包仅 2 请求/1 对，t_41 不在快照、t_4 样本 state=2/result null 矛盾 → WEAK]

- 成本 S，不阻塞；WAL 新 op {id}，state=3 再关 no-op。未验证：是否应移除该票 RECRUIT pending（建议保留，按参考）。

#### 2.1.6 POST /rlv2/stashRecruitTicket 与 2.1.7 POST /rlv2/useStashedTicket

- 两端点仅在有 `StashableTickets` 数据的主题可用；按 `GameConst.recruitStashMaxNum` 限制存量，存票时关闭原票并移除其 RECRUIT pending，取票时消耗一张存票、生成新票并立即激活。
- 存票 WAL op=286，取票 WAL op=287；取票用 WAL `record.ts` 复算候选。详细字段、主题范围和未确认边界集中记录于 [rlv2-meta-flow.md §2.9-2.10](rlv2-meta-flow.md)。目前没有配对抓包，按参考实现与内容包实现，判为 WEAK。

### 战斗招募券组的候选池

基础招募券组和 `battle_extra_recruit_ticket` 从内容包当前主题的普通职业券、双职业/四职业券及折扣券构造候选池，排除仅存档展示和非战斗发券用的 `_candle`、`_init`、VIP 与临时券。额外选项在改写前不放回抽取，并在应用 `change_reward` 后去除重复项。候选池类别依据内容包与战斗奖励样本，权重和主题/节点分布尚无权威表，属于 WEAK。战斗奖励其它类别的完整生成见 [rlv2-battle-reward-gen.md](rlv2-battle-reward-gen.md)。

### 2.2 骰子

#### 2.2.1 POST /rlv2/diceChoice

请求 {"choice":"LEAVE"} / {"choice":"REROLL"}；响应顶层 result=1+delta。

~~~json
{"result":1,"playerDataDelta":{"modified":{"rlv2":{"current":{
  "module":{"san":{"sanity":100},"dice":{"id":"rogue_2_dice_2","count":2}},
  "player":{"state":"PENDING","pending":[{"index":"e_57","type":"DICE","content":{"dice":{
    "result":{"diceRoll":3,"diceEventId":"rogue_2_diceEve_40",
      "diceRuleGroupId":"rogue_2_dicegroup_19"},
    "rerollCount":0,"_isSancheck":true,"_done":false,
    "_history":[{"diceRoll":1,"diceEventId":"rogue_2_diceEve_40",
      "diceRuleGroupId":"rogue_2_dicegroup_19"}]}}}]},
  "record":{"brief":null}}}},"deleted":{}}}
~~~

- 无 DICE → WAIT_MOVE+result1+空 delta。LEAVE：移除 DICE、应用结果、走后续/checkZoneEnd；19 样本分布 WAIT_MOVE 7、SCENE 7、BATTLE_SHOP 2、BATTLE_REWARD 2。
- REROLL：仅可重掷时；替换 result、旧值 push _history。唯一 REROLL 样本 rerollCount 仍 0、dice.count 仍 2，与参考 consume(1)+rerollCount+1 矛盾 → WEAK。
- 内容包 modules.<theme>.dice（dice/diceEvents/ruleGroups/diceChoices/predefines）、sanCheck.sanRanges；效果无统一表。成本 M–L（硬阻塞）。WAL 新 op {choice}；DICE 结果在产生时已落档，choice 只消费；LEAVE 新事件种子用 now/计数。
- 未验证：骰子效果数值、REROLL 次数、_history 顺序。

### 2.3 商店族

> BATTLE_SHOP 生成见 rlv2-move-scene.md §3；本节只讲交互。本仓 build_shop_content（rlv2.rs:1494）已有骨架，买入/刷新/离店未实现。

#### 2.3.1 POST /rlv2/buyGoods

请求（36/36）：{"select":["0"],"leave":0}；响应只 delta（偶带 pushMessage）。

~~~json
{"playerDataDelta":{"modified":{"rlv2":{"current":{
  "player":{"state":"PENDING","property":{"gold":15},"pending":[
    {"index":"e_30","type":"RECRUIT","content":{"recruit":{"ticket":"t_10"}}},
    {"index":"e_17","type":"BATTLE_SHOP","content":{"battleShop":{
      "id":"zone_1_shop","refreshCnt":1,"goods":[
        {"index":"0","itemId":"rogue_2_recruit_ticket_caster","count":1,
         "priceId":"rogue_2_gold","priceCount":4,"origCost":4,
         "displayPriceChg":false,"_retainDiscount":1}],
      "bank":{"open":true,"canPut":true,"canWithdraw":true,"withdraw":0,"cost":0},
      "canBattle":true,"hasBoss":true,"showRefresh":true,
      "withdrawMethod":"exchange","refreshMethod":"dice","_done":false}}}]},
  "record":{"brief":null},
  "inventory":{"recruit":{"t_10":{"index":"t_10","id":"rogue_3_recruit_ticket_medic",
    "state":1,"list":[{"instId":"0","charId":"char_120_hibisc"}],"result":null,
    "ts":0,"from":"shop","mustExtra":0,"needAssist":true}}}
}}}},"deleted":{}}}
~~~

- select 是 index 字符串数组，按序处理；官方未见 leave=1。CS 类 RoguelikeShopActionRequest 是 buy/recycle/leave，与抓包不符，以抓包为准并容忍 number。
- 校验 index 存在/count>0；售罄置 count=0 保留；支付金币扣 property.gold，HP 商店（rogue_5_hp）扣 hp.current 且不得≤0；余额不足静默 no-op。
- 发货：招募券→inventory.recruit+active+RECRUIT；relic→inventory.relic；active/explore tool/其他→inventory；另可能 gift_on_buy buff、runProgress.shopBuys、剧目价格重判、佣兵店 buyLimit。
- 内容包：商品池/价格见 §3（无价格表，参考硬编码）；币种由 gameConst.goldItemId/hpItemId/bankCostId 决定。成本 M，不阻塞（可离店）。WAL 新 op {select,leave}；先 log 再扣费/发货，售罄后重放 no-op。
- 未验证：select 多选、leave=1、折扣公式、购买 buff/任务链。

#### 2.3.2 POST /rlv2/refreshShop

请求 {}；响应 delta，rogue_2 特有 DICE+BATTLE_SHOP。[抓包 8 对]

~~~json
{"playerDataDelta":{"modified":{"rlv2":{"current":{
  "module":{"san":{"sanity":65},"dice":{"id":"rogue_2_dice_5","count":2}},
  "player":{"state":"PENDING","pending":[
    {"index":"e_40","type":"DICE","content":{"dice":{
      "result":{"diceRoll":6,"diceEventId":"rogue_2_diceEve_10",
        "diceRuleGroupId":"rogue_2_dicegroup_5"},
      "rerollCount":0,"_isSancheck":false,"_done":false,"_history":[]}}},
    {"index":"e_17","type":"BATTLE_SHOP","content":{"battleShop":{
      "id":"zone_1_shop","refreshCnt":1,"goods":["...原商品不变..."],
      "refreshMethod":"dice","_done":false}}}]}
}}}},"deleted":{}}}
~~~

- 其他主题（样本 rogue_3）：直接换货、refreshCnt-1、按主题扣币。rogue_2：refresh 先耗 1 次掷骰并产生 DICE，货品暂不变、refreshCnt 仍 1；diceChoice LEAVE 后才换货、refreshCnt→0（关键分歧，WEAK）。
- 官方 BATTLE_SHOP 无 refreshCost 字段；refreshCnt<=0 no-op。内容包规则与价格见 §3。成本 M，不阻塞主循环（不刷新也能离店）；WAL 新 op {}/now，保证 rogue_2 只生成一次 DICE。
- 未验证：rogue_2 换货时点、refreshCnt 递减时点、其他主题费用。

#### 2.3.3 POST /rlv2/leaveShop

请求 {}；响应 delta，current 多为 [player,record,buff,map,module]。

~~~json
{"playerDataDelta":{"modified":{"rlv2":{"current":{
  "player":{"state":"WAIT_MOVE","pending":[]},
  "map":{"zones":{"...":"全量已进入层"}},"record":{"brief":null}
}}}},"deleted":{}}}
~~~

- 移除 BATTLE_SHOP；参考实现填 status.traderReturn（藏品池抽 1 件，confirmTraderReturn 发）；然后 checkZoneEnd：6/10 PREDICT、2/10 DICE、2/10 WAIT_MOVE。抓包未见 traderReturn（WEAK）。
- 成本 S，但必需（否则商店永远卡住）。WAL 新 op {}；重放幂等，不重复抽礼物/推进层。
- 未验证：traderReturn 官方字段、checkZoneEnd 随机依赖、leave 带 recycle。

### 2.4 远征

#### 2.4.1 POST /rlv2/expeditionChoice

请求 {"choice":"7","leave":0}（2 对）；响应 result+delta。

~~~json
{"result":1,"playerDataDelta":{"modified":{"rlv2":{"current":{
  "troop":{"chars":{"1":{"...":"..."}},"expedition":["7"],
    "expeditionReturn":null,"hasExpeditionReturn":false},
  "player":{"state":"PENDING","pending":[{"index":"e_32","type":"SCENE",
    "content":{"scene":{"id":"scene_ro3_scout_3","choices":{"choice_leave":1},
      "choiceAdditional":{"choice_leave":{"rewards":[]}}}}}]},
  "inventory":{"...":"..."},"record":{"brief":null}}}},"deleted":{}}}
~~~

- leave≠0：取消远征、清 pending、WAIT_MOVE、result=1；choice 是干员 instId 字符串（可能逗号分隔多个），追加 troop.expedition 去重；state=WAIT_MOVE（抓包后续还有 SCENE 故 PENDING）。归来 applyExpeditionReturn 发 2 希望+额外奖励（参考 expedition.ts:28-80）。
- 内容包 choices/taskData/stages/gameConst.expedition*；无专属表。成本 S/M；EXPEDITION/SCENE 阻塞。WAL {choice,leave}，重放幂等（已选不重复加）。
- 未验证：逗号多选上限、leave 类型、归来奖励表。

### 2.5 图腾

#### 2.5.1 POST /rlv2/useTotem

请求 {"totemIndex":["t_2","t_7"],"nodeIndex":["2"]}（nodeIndex 可 null）；响应顶层 nodeIndex 回显实际作用节点+delta。[抓包 7 对]

~~~json
{"nodeIndex":["2"],"playerDataDelta":{"modified":{"rlv2":{"current":{
  "module":{"chaos":{"level":1,"value":6,"curMaxValue":8,
    "chaosList":["rogue_3_chaos_7"],
    "deltaChaos":{"preLevel":0,"afterLevel":1,"dValue":4,
      "dChaos":["rogue_3_chaos_7"]}},
    "totem":{"totemPiece":[
      {"id":"rogue_3_totem_B_L4","index":"t_1","used":false,"ts":1714613309},
      {"id":"rogue_3_totem_A_L1","index":"t_2","used":false,"ts":1714613451},
      {"id":"rogue_3_totem_G_E2","index":"t_7","used":true,"ts":1714614224}]}},
  "map":{"zones":{"...":"全量"}},"record":{"brief":null}}}},"deleted":{}},
 "pushMessage":[{"path":"rlv2ChaosChange","payload":{"upgrade":false,
   "changeList":["rogue_3_chaos_5"]}}]}
~~~

- nodeIndex=null 时服务端选点（样本 ["300","302","203"]），非 null 按请求作用；**作用成功的**图腾 used 置 true（res1815 请求 t_2/t_7，仅 t_7 true，说明有条件/范围），可能改 chaos/deltaChaos、发 pushMessage、刷新 map。state 通常不变。
- 内容包 modules.<theme>.totem、图腾 buff/affix、chaos 表；无单一效果数值表（WEAK）。成本 M–L；不阻塞。WAL {totemIndex,nodeIndex}；null 选点必须确定。
- 未验证：nodeIndex=null 选点、chaos 公式、图腾重复使用边界。

### 2.6 节点任务族

> 同时注册斜杠与下划线两套：/rlv2/nodeMission/confirm|closeTip|giveUp 与 /rlv2/nodeMission_confirm|_closeTip|_giveUp。

#### 2.6.1 POST /rlv2/nodeMission/confirm

请求 {}；响应 delta，current [player,record,inventory]。[抓包 1 对]

~~~json
{"playerDataDelta":{"modified":{"rlv2":{"current":{
  "player":{"state":"PENDING",
    "nodeMission":{"id":"rogue_2_task_001","state":2,"progress":[4,4],"buff":6,"tip":true},
    "innerMission":[{"tmpl":"ITEM_GET","progress":[20,15]}],
    "pending":[{"index":"e_70","type":"SCENE","content":{"scene":{
      "id":"scene_ro2_taskreward3_enter",
      "choices":{"choice_ro2_taskreward3_1":1,"choice_ro2_taskreward3_4":1,
        "choice_ro2_taskreward3_5":1},
      "choiceAdditional":{"choice_ro2_taskreward3_1":{"rewards":[]}},
      "independent":true}}}]},
  "record":{"brief":null},"inventory":{"...":"..."}}}},"deleted":{}}}
~~~

- 要求 state=1；置 state=2、按 taskData.rewardSceneId 生成 independent SCENE、runProgress.completedNodeMissions+1。内容包 details.<theme>.taskData/choices。成本 S/M（会阻塞）。WAL {}；state=2 时 no-op，不能重复发奖/计数。
- 未验证：completed 判定/发奖时点、progress/buff 来源。

#### 2.6.2 POST /rlv2/nodeMission/closeTip

请求 {}；响应骨架 {"playerDataDelta":{"modified":{"rlv2":{"current":{"player":{"state":"WAIT_MOVE","pending":[],"nodeMission":{"state":1,"tip":true}},"record":{}}}}}}；样本 state=WAIT_MOVE、pending=[]，但 nodeMission.state=1、tip=true 未变，与参考“tip=false”矛盾 → WEAK。[抓包 1 对]

- 按参考只置 tip=false，不改 state/pending；成本 S，不阻塞。WAL 可省略/幂等。
- 未验证：官方 tip 是否真的清除、PENDING 中调用行为。

#### 2.6.3 POST /rlv2/nodeMission/giveUp

请求 {}；响应骨架（参考）{"playerDataDelta":{"modified":{"rlv2":{"current":{"player":{"state":"WAIT_MOVE","nodeMission":{"state":3}}}}}}}。参考：state=3、WAIT_MOVE。成本 S，不阻塞；WAL 幂等。未验证：是否清 innerMission、能否重接，标 WEAK。

### 2.7 战令

#### 2.7.1 POST /rlv2/battlePass/getReward（兼容 /rlv2/battlePass_getReward）

请求 {"theme":"rogue_2","rewards":["bp_level_165"]}；响应 items+delta（无 current，只 inventory+outer）。[抓包 1 对]

~~~json
{"items":[{"type":"MATERIAL","id":"31054","count":3}],
 "playerDataDelta":{"modified":{
  "inventory":{"...":"发放后的物品"},
  "rlv2":{"outer":{"rogue_2":{"bp":{"point":59248,
    "reward":{"bp_level_1":1,"...":"...","bp_level_165":1}}}}}},"deleted":{}}}
~~~

- 遍历 rewards：bp.reward[id]==0 且 point>=milestone.tokenNum 时置 1、itemCount>0 则 items.push；发奖。不足/已领先跳过。
- 内容包 details.<theme>.milestones（tokenNum/itemID/itemType/itemCount）。成本 S，不阻塞。WAL {theme,rewards}；先 log 再置位/发货，重放幂等。
- 未验证：bp 初始化/point 来源、itemType 映射、多里程碑顺序。

### 2.8 结局变更

#### 2.8.1 POST /rlv2/readEndingChange

请求 {}；响应只有 delta，current 只有 player。[抓包 4 对]

~~~json
{"playerDataDelta":{"modified":{"rlv2":{"current":{
  "player":{"state":"WAIT_MOVE","chgEnding":false,
    "toEnding":"ro3_ending_3","pending":[]}}}},"deleted":{}}}
~~~

- 前置：selectChoice 改结局后 chgEnding=true、toEnding=<新结局>（抓包 res1949/res2117）；本路由只清 chgEnding、回 WAIT_MOVE，保留 toEnding；不结算、不发奖、不动 outer。4 样本无 pushMessage（参考称可能带，WEAK）。
- 成本 S；不实现会卡结局 UI。WAL {}；重放幂等。
- 未验证：pushMessage、调用状态约束、多结局覆盖。

### 2.9 银行

#### 2.9.1 POST /rlv2/bankPut

请求 {}；响应 delta，current [player,record]。[抓包 3/3]

~~~json
{"playerDataDelta":{"modified":{
  "rlv2":{"current":{"player":{"state":"PENDING",
    "property":{"gold":1},"status":{"bankPut":2}},"record":{"brief":null}},
  "outer":{"rogue_3":{"bank":{"show":true,"current":40,"record":40,
    "totalPut":40,"reward":{"bank_reward_1":1}}}}}},"deleted":{}}}
~~~

- 要求 theme、outer.<theme>.bank 存在、gold>=1；扣 1 gold；bank.current/totalPut+1、record=max、show=true；status.bankPut+1；按 bankRewards.unlockGoldCnt 解锁并写 reward.<id>=1。抓包 gold 2→1→0、bank 39→40→41。
- 内容包 details.<theme>.bankRewards/gameConst（bankDrawLimit/bankMaxGold/goldItemId）。成本 S，不阻塞。WAL {}；先 log 再扣，重放 gold<1 时 no-op。
- 未验证：bank 初始化、阈值解锁字段、bankWithdraw 不在本任务。

### 2.10 结算（只补关系）

#### 2.10.1 POST /rlv2/gameSettle

请求 {}；响应 {game,outer,playerDataDelta}，current 八节全 null。完整规格见 rlv2-game-settle.md。本文只确认：

- gameSettle 读 pending GAME_SETTLE（battleFinish 失败/终战、giveUpGame），写 outer 并清 current；不调用 readEndingChange。抓包后客户端直接 createGame。
- readEndingChange 是 selectChoice 改结局的独立确认（chgEnding true→false），不持有 GAME_SETTLE、不写 outer。两者不能合并。
- 当前本仓无此路由，battleFinish 已会压 GAME_SETTLE → 对局无法收尾，属主循环阻塞缺口，优先级高于本文件多数交互路由。
- 未验证/未实现：整条路由（见 rlv2-game-settle.md）；本文只确认它与 readEndingChange 的独立关系。


## §3 内容包来源与数据缺口

| 路由/系统 | 内容包 | 可验证字段 | 缺口/证据 |
| --- | --- | --- | --- |
| 招募票 | details.<theme>.recruitTickets、items | id/professionList/rarityList/extraEliteNum/extraFreeRarity/extraCharIds/team；票 itemType=RECRUIT_TICKET/UPGRADE_TICKET/CUSTOM_TICKET | 候选池无独立表；职业/稀有度过滤规则读码 |
| 招募人口/等级 | detailConst.playerLevelTable、charUpgradeTable | 等级 exp/populationUp/maxHpUp；精二满技能 | 希望曲线无表；参考 recruit.ts:221-233 硬编码 [0,0,0,2,3,6]（rogue_1..4）、[0,0,0,0,2,6]（rogue_5/6） |
| 商店商品 | details.<theme>.items/relics/active_tools | type/rarity/id | 价格无表；参考 shop.ts:110-140 硬编码 4/8/6/8/8/8/12/16，约 25% 半价 |
| 商店刷新 | gameConst.shopRefreshCostId、items type | rogue_5 票券/rogue_6 源石锭/rogue_2 掷骰 | 刷新次数/步长在参考硬编码（shop.ts:760-767） |
| 骰子 | modules.<theme>.dice | dice/diceEvents/ruleGroups/diceChoices/predefines 字段齐全；rogue_2 diceEvents 42/choices 23/groups 19 | 效果（VIRTUE/MUTATION/chaos）分散，无统一表 |
| 远征 | choices/taskData/stages/gameConst.expedition* | 场景、奖励 | 无专属远征表；归来奖励公式 WEAK |
| 图腾 | modules.<theme>.totem、图腾 buff/affix、chaos | totemPiece/buff id | 无效果数值表；用途映射 WEAK |
| 节点任务 | taskData/choices/choiceScenes | taskId/rewardSceneId/template/paramList/tokenRewardNum | 完成判定/奖励时点 WEAK |
| 战令 | details.<theme>.milestones | tokenNum/itemID/itemType/itemCount/isGoodPrize | 初始化/point 来源 WEAK |
| 银行 | details.<theme>.bankRewards、gameConst | unlockGoldCnt/rewardType/bankDrawLimit/bankMaxGold | 阈值解锁与 record 初始化 WEAK |
| 结局 | endings、choices/choiceScenes | id/familyId/changeEndingDesc | 改结局触发条件在 choices/effects，需读码 |

关键缺口：

- roguelike_topic_table 全表搜 recruitPopulation/upgradePopulation/populationCost=0，搜 shopPrice=0；**希望与价格必须硬编码或新增配置**。硬编码会随主题/版本漂移，需在代码注释标 WEAK 并集中成表。
- detailConst.charUpgradeTable 只给升阶目标（精二/技能 7/专三），首次招募降级规则在参考实现里是代码分支，不是数据。
- 内容包没有 battlePass/useTotem 专属表，二者都复用 milestones/图腾 buff；实现时不要臆造表名。

## §4 pending 与关键对象形状

### 4.1 招募票/候选

ticket 固定键：index、id、state、list、result、ts、from（initial/shop/battle）、mustExtra、needAssist。候选 list 元素键：instId、charId、type（NORMAL/FREE/THIRD_LOW/ASSIST/TEMP）、favorPoint、potentialRank、mainSkillLvl、skin、level、exp、evolvePhase、defaultSkillIndex、skills[]、upgradeLimited、upgradePhase、isUpgrade、isCure、population、charBuff[]、troopInstId、master?、equip?、currentEquip?。troop.chars 值另含 instId（顺序号）、charId、type、evolvePhase、level、exp、favorPoint、potentialRank、mainSkillLvl、skills、defaultSkillIndex、skin、upgradeLimited/upgradePhase、currentEquip、equip、charBuff。[抓包]

### 4.2 DICE

content.dice={result:{diceRoll,diceEventId,diceRuleGroupId,reward?},rerollCount,_isSancheck,_done,_history[]}；_history 元素只含 diceRoll/diceEventId/diceRuleGroupId。sancheck=true 由 selectChoice 的层末检定/刷新产生；WISH 产生的 DICE 可预 roll reward。[抓包][读码]

### 4.3 BATTLE_SHOP

battleShop={id:"zone_<layer>_shop"|"default_shop",bank{open,canPut,canWithdraw,withdraw,cost},goods[{index,itemId,count,priceId,priceCount,origCost,displayPriceChg,_retainDiscount}],canBattle,hasBoss,refreshCnt,showRefresh,withdrawMethod("exchange"/"fee_add"),refreshMethod("direct"/"dice"),_done}；抓包 rogue_3 的 bank.cost 可为 1，rogue_2 为 0；UI 用 refreshCnt/showRefresh 决定刷新按钮。[抓包]

### 4.4 SCENE

scene={id,choices:{choiceId:1},choiceAdditional:{choiceId:{rewards:[]}},independent?:bool}；nodeMission confirm 的 independent=true，普通 moveTo SCENE 无该键。choices 子集/预 roll 规则见 rlv2-move-scene.md §2。[抓包]

### 4.5 outer 账务

- outer 以 theme 为键（outer.rogue_2/rogue_3），不是固定节；bp={point,reward:{bp_level_N:1}}；bank={show,current,record,totalPut,reward:{bank_reward_N:1}}。[抓包]
- gameSettle 响应 current 八节全 null，outer 为 {mission,missionBp,relicBp,totemBp,relicUnlock,totemUnlock,gp}+theme 账务；详见 rlv2-game-settle.md。[抓包]

## §5 本仓接入点与 WAL

### 5.1 分层

- 契约：contracts/endpoints.json 每条需 service/path/request/response/body/handler/auth/response_layout；status=200、envelope=delta（gameSettle 的 game/outer 用 response_layout 顶层字段）。生成后 generated.rs 才有 ServiceCode/TypeMapping；**不能手改 generated.rs**。
- net：crates/dtnext-net/src/server.rs 按 handler 名注册；新路由要加 Handler 枚举分支、严格 body 解析（select 数组、nodeIndex 可 null、theme/rewards）。
- rules：crates/dtnext-rules-rlv2/src/rlv2.rs 已具备复用件——build_shop_content:1494、take_shop_item:1602、gain_recruit_ticket:3346、module_state:2969、dice_predefine_count:3100、dice_event_content:3879、next_event_index:1930、pending_event:3153、ensure_outer_theme:2455、grant_reward_item:3400。
- shard：crates/dtnext-shard/src/lib.rs 加请求变体/分发/响应构造；规则函数只拿 state/package/now，不在 shard 里写业务。

### 5.2 WAL 编号与重放

- 现有 rlv2 op：persist.rs:1222-1244，214 createGame … 224 moveTo、225 selectChoice。新路由从 226 起按路由成对分配；每个 op 必须在 lib.rs 的 record（现有 rlv2 :12208-12489）与 replay（:12948-13215+）两侧成对出现，replay 调同一规则函数、now=record.ts。[读码]
- 先 log_record 再 apply；被拒绝的请求也应记录（与现有模式一致）但不改状态。重放必须幂等：state 已推进时重复 apply 只能 no-op 或复现同一结果。
- 随机性：候选 list、商品、骰子、场景都含随机。禁止 rand()/系统时间；用固定 seed(now, theme, ...) + 持久计数器（事件号或 dnExt）。若随机结果在生成 pending 时写进 state/存档，重放无需重算随机；若重算，种子必须同源。新增字段若必须在首同步零差异，像既往切片一样只在首次写时落 dnExt。

### 5.3 验证建议

每路由至少 6 类探针：真实档首同步零差异；合法请求状态迁移与字段；重复请求幂等；非法前置 200 空/400；SIGKILL 重启 WAL 重放一致；PERF（p95）。招募/商店需构造合成内容或临时 seed，因为真实包无价格/希望数据；构造法参考 tmp/s143（家具）与 tmp/s179（战斗）的 probe.mjs 框架。

## §6 未验证项与风险

| 编号 | 风险 | 影响 | 证据 |
| --- | --- | --- | --- |
| R1 | 希望/population 公式缺失 | 招募结果 population 可能全错，影响战斗编队 | 内容包无表，参考硬编码 |
| R2 | 商店价格/折扣缺失 | 买卖金额与官方不一致 | 内容包无表，参考硬编码 |
| R3 | rogue_2 刷新链与参考相反 | 换货时点/refreshCnt 错，客户端 UI 可能不刷新 | 抓包 2 例 vs 参考 |
| R4 | REROLL 次数扣减矛盾 | 可无限重掷或次数错 | 1 例样本 rerollCount 0/count 2 |
| R5 | closeRecruitTicket/closeTip 样本矛盾 | 票/提示状态可能与官服不同 | 2/1 对、1 对样本 |
| R6 | useTotem 效果与选点算法 | 图腾实际效果偏差 | 仅 7 对、无效果表 |
| R7 | nodeMission 完成/发奖时点 | 任务奖励重复或漏发 | 1 对样本 |
| R8 | gameSettle 缺失 | 对局无法收尾（主循环断） | 本仓无路由 |
| R9 | outer 初始化/序列化 | bp/bank 首次写入可能不显示 | 仅结算/bank 抓包 |
| R10 | 契约 type-map 缺口 | 客户端字段校验/生成不稳 | generated.rs 多条 None/Plain |

## §7 建议切片

**切片 A（主循环解锁，优先级最高）**：leaveShop + diceChoice（最小闭环：清 BATTLE_SHOP/DICE、回 WAIT_MOVE 或既有事件）+ activeRecruitTicket/recruitChar/closeRecruitTicket。验收：商店离店后能继续移动；招募票可激活/选人/关闭；RECRUIT 消费正确；WAL 重放与真实档零差异。理由：没有 leave/recruit，客户端在商店和招募 UI 卡死，后续内容无法测。

**切片 B（经济与队伍）**：buyGoods、refreshShop（含 rogue_2 DICE 分支）、getTicketAssistList、recruitAssistChar、expeditionChoice、useTotem。验收：买卖/刷新/远征/图腾的状态与扣费；单账号 assist 返回空；CONTENT 缺口用集中常量表 + WEAK 注释。

**切片 C（收尾与可选系统）**：nodeMission 三路由、battlePass/getReward、readEndingChange、bankPut；gameSettle 单独立项（按 rlv2-game-settle.md）。验收：任务确认产生 SCENE、战令 items/outer、改结局清 chgEnding、银行扣 gold；gameSettle 能读 GAME_SETTLE 并清 current。

依赖顺序：契约（endpoints.json + contract-gen）→ net handler → rules 函数 → shard 请求/WAL/响应 → probe。每片必须同时补 docs/audit/rlv2.md 的覆盖记录，避免下一轮审计仍按“未实现”口径重复派单。
