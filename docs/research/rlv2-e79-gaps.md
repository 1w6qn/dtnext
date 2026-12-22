# 集成战略原包审计：本轮接线与剩余缺证

基线：DTNext `90ef9556`；同版 PC 2.8.01（资源版本 `26-12-16-17-03-02-23582173`，e79，原包表 bd798852）。这是调查与验收清单，不是玩法配置。本轮从 `roguelike_topic_table` 深入同版敌人战斗表、敌人手册、干员/技能表、变体 LevelData 资源及 BuffTemplateHolder；没有开启实机、服务或读取实际存档。本文区分“原包有字段”“服务器已消费”“仍需同版证实”，不把旧实现、社区概率或临时值呈现为原包权威。

## 一、本轮生产接线

- 古堡上轮已接 47/124 条明确原文；剩余 77 行本轮接通 70 条明文，其中两条银行文字按真实历史最高余额的资格另行核对，不重复发奖励。剩余三条隐文已有现成路线实际获得，四条 `？？？` 仍不能证实。难度必须有原包 `CanUnlockItem`，拓展必须按 `Enrolls` 真正开放。只写图鉴资格；旧档 `state≥1` 不降、不据旧结算摘要重建动作。以下“已接”表示处理新接受事件或已有合法银行历史记录，不保证缺报的动作或未开活动也计数。
- 记录资格事实来自真实招募/晋升后编队、实际经过第三层的资源和编队、真实非战斗落脚、实际店铺金币成交、一次真实投币选择、以及流程已经接受的战斗结果。实战损失取结算的目标生命损失而非护盾，需有 `stats.leftHp`；治疗取明确 `stats.totalHeal`。胜利职业按战斗选定编队，不拿局末所有人冒充；部署只数真实干员，不数召唤物。目标生命的跨局计数当前是有证实战下界：场景扣生命是否纳入同一官方计数，原包没给，不按付款或推断差值硬补。
- 敌人手册 1856 个原始敌人行没有 `EnemyTags`；同版 `enemy_database.Enemies[].EnemyData.EnemyTags` 的 `MDefined/MValue` 才有实值。其中 `sarkaz/infection/seamonster` 分别见 158/108/74 个原始等级项；分类名仍由手册 `RaceData.RaceName` 绑定。等级无一致已定义类别则不猜。古堡精确统计击败感染生物、让萨卡兹入点；水月委托 13 同样读取真正的海怪分类。
- 萨米 `endbook_rogue_3_4_4` 使用真实终战 `REACH_EXIT`，手册明确 `enemy_2057_smkght` 哈兰杜汗、大地之鞭与 `enemy_2058_smlion` 路加萨尔古斯，历法之王；萨卡兹 `endbook_rogue_4_4_3` 使用同一已接受事实，手册明确 `enemy_2089_skzjkl` / `enemy_2099_skzfkl` 是同名奎隆两变体。只在对应结局真正胜利、相应 `Enroll` 可见时解锁；其他关、未成功终战或只知漏怪总数都不算。
- 历史预设：只有原生活动 `BasicDatas.Id/Type/ValidMode/StartTime/EndTime` 能通过所属主题及有效时窗检查；即使在时窗内，缺原生种子开局和同图同奖励语义时也不伪装成常规开局。无活动 ID 的常规局、原有月队及挑战不走该闸门。历史列表另外遵循原包 `HistoricalRecordsMode=2`（常规）、`Count=6` 和各自起点；不会在限时活动结束时截断普通历史。
- 界园《安全的角落》四族真实选择，仅具原包 `ro5_rest_band=1` 的天师府分队19/20/28显示、可提交；8号还必须确实有留存券，不动其它岁兽残识入口。12条筹谋 `sacrifice_copper` 真换币尚缺原生结果，未向玩家收取不能兑现的生命。
- 萨米《流浪术师的怀乡》迷境转场用原包可证“净化3”与真实进入一次，已存在 / 新地图共用；黑流浮标改用原包节点类型，不凭目标文字随意传送。界园 44 条原包明写“不投出”的铜钱门控覆盖普通/检定及宝箱抽前校验。水月国王明确失败后留原场，允许再实付 1 骰或离开；已显示的真实许愿选项按其唯一原生终幕结束，原包缺池的初始随机菜单未伪开。
- 萨卡兹专业人士在**已有明确本地货架政策**时，把原包唯一绑定的临时招募券接到既有 8 锭报价；原包新货架的独立售价未证，未放开原包价格/候选门，也不借给界园。萨卡兹 D9 祭坛 30% 作用己方对应伤害，D14 敌军 50% 物理与法术减伤取原包动态条件，未擅自再加 Boss HP。黑流进新网格的原包 `zone_into_reward_once` 只消费已合法持有的 FEATURE 一次；不新增其获得途径。

## 二、古堡 77 条逐行覆盖

来源：`Details.rogue_1.Items[*].UnlockCondDesc` 与 `ArchiveComp.Relic`；以下 ID 省略统一前缀 `rogue_1_relic_`。同名关以原包 `Stages.Name/IsElite` 区分（例如普通 `ro1_n_2_5` 不是紧急 `ro1_e_2_5`）；通过第三层只认常规 `zone_3`，不认同名隐藏 `portal_zone_3`。微型舞台 `scene_ent1_enter/1…9` × `choice_ent1_1`，原包明确 2 锭但一次真实选择只算一次；同一真实节点计连续投币，不把返金算投币。银行 `bank_reward_2/4` 明示无瑕宝玉、金酒之杯及 100/325，用实际长期 `bank.record`，不读取当前余额或累计存入来替代。

| ID | 原生条件 | 现有证据与消费 |
|---|---|---|
| `a15` 贵族刺剑 | 在源石锭恰好等于0时通过第三层【故土残躯】 | 成功跨出原包第三层，冻结该时点金币、生命或实际队伍站位。 |
| `a18` 银餐叉 | 在不损失目标生命的情况下胜利战斗【“骑士对决”】 | 准确的关卡名／紧急标志 + 真胜利 + 明确观测的目标生命零损失。 |
| `a30` 苍白花冠 | 在多局游戏中累计治疗总量不小于500000 | 已接受战斗的治疗、目标生命变化或胜败；仅累计确证数值。 |
| `a31` 演出用香水 | 在多局游戏中累计治疗总量不小于250000 | 已接受战斗的治疗、目标生命变化或胜败；仅累计确证数值。 |
| `a37` 铁棍面包 | 在一次【微型舞台】事件中，连续投硬币不小于10次 | 实际付费通过，按已访问节点累计真实投币动作。 |
| `a38` 试制巧克力 | 在多局游戏中累计招募总共70名干员 | 实际招募、辅助新入队与晋升，区分并只计一次。 |
| `a45` 空白名片 | 在多局游戏中累计招募总共120名干员 | 实际招募、辅助新入队与晋升，区分并只计一次。 |
| `m08` 漆黑的舞鞋 | 通过第三层【故土残躯】时已招募大于等于6名远程位干员或大于等于6名近战位干员，累计3次 | 成功跨出原包第三层，冻结该时点金币、生命或实际队伍站位。 |
| `m09` 洁白的舞鞋 | 通过第三层【故土残躯】时已招募大于等于6名远程位干员或大于等于6名近战位干员，累计3次 | 成功跨出原包第三层，冻结该时点金币、生命或实际队伍站位。 |
| `m15` 《世间的美与丑》 | 在一次战斗中累计失去20目标生命（包含战斗失败） | 已接受战斗的治疗、目标生命变化或胜败；仅累计确证数值。 |
| `m19` 替罪领巾 | ？？？ | 原有剧情真实获得后收录；不猜隐文、权重或直接发物。 |
| `m20` 替补演员 | ？？？ | 原有剧情真实获得后收录；不猜隐文、权重或直接发物。 |
| `m21` 恍悟 | ？？？ | 原有剧情真实获得后收录；不猜隐文、权重或直接发物。 |
| `p02` 钝爪-爆发 | 在多局游戏中累计击败领袖【“遗弃者”】1次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p04` 钝爪-振奋 | 在多局游戏中累计击败领袖【“遗弃者”】3次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p05` 钝爪-百战 | 在多局游戏中累计击败领袖【“遗弃者”】6次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p07` 折戟-锋刃 | 在多局游戏中累计击败领袖【“雪牝”】或【“霜牡”】2次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p09` 折戟-一夫当关 | 在多局游戏中累计击败领袖【“雪牝”】或【“霜牡”】6次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p10` 折戟-破釜沉舟 | 在多局游戏中累计击败领袖【“雪牝”】或【“霜牡”】12次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p12` 铁卫-侵掠 | 在多局游戏中累计击败领袖【漂泊颂偶】1次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p14` 铁卫-推进 | 在多局游戏中累计击败领袖【漂泊颂偶】3次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p15` 铁卫-无锋 | 在多局游戏中累计击败领袖【漂泊颂偶】6次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p17` 残弩-百步穿杨 | 在多局游戏中累计击败领袖【喷气人】1次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p19` 残弩-交叉火力 | 在多局游戏中累计击败领袖【喷气人】3次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p20` 残弩-神速 | 在多局游戏中累计击败领袖【喷气人】6次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p22` 断杖-织法者 | 在多局游戏中累计击败领袖【迷路的巨像】1次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p24` 断杖-凝神 | 在多局游戏中累计击败领袖【迷路的巨像】3次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `p25` 断杖-苦难巫咒 | 在多局游戏中累计击败领袖【迷路的巨像】6次 | 真击败记录 × 当前主题 GameConst.BossIds × 手册同名原生领袖，累计。 |
| `q01` 蓝色丝巾 | 在多局游戏中累计获得50希望 | 实得希望/收藏品或实际店铺原生金币成交，不算候选。 |
| `q02` 红色蝴蝶结 | 在多局游戏中累计获得150希望 | 实得希望/收藏品或实际店铺原生金币成交，不算候选。 |
| `q08` 《杜林地上环游记》 | 在多局游戏中累计损失50目标生命 | 已接受战斗的治疗、目标生命变化或胜败；仅累计确证数值。 |
| `q09` 《旧高卢地名源流考》 | 在多局游戏中累计损失125目标生命 | 已接受战斗的治疗、目标生命变化或胜败；仅累计确证数值。 |
| `q11` 爱丽舍钱袋 | 在目标生命值不小于15时通过第三层【故土残躯】 | 成功跨出原包第三层，冻结该时点金币、生命或实际队伍站位。 |
| `q22` “绽放” | 在不损失目标生命的情况下胜利战斗【悦耳杀机】 | 准确的关卡名／紧急标志 + 真胜利 + 明确观测的目标生命零损失。 |
| `q24` 悬丝傀儡 | 在不损失目标生命的情况下胜利战斗【寒渊惜别】 | 准确的关卡名／紧急标志 + 真胜利 + 明确观测的目标生命零损失。 |
| `q26` 投币玩具 | 在多局游戏中累计在商店消费100源石锭 | 实得希望/收藏品或实际店铺原生金币成交，不算候选。 |
| `q27` 骑士戒律·新编 | 在多局游戏中累计在商店消费300源石锭 | 实得希望/收藏品或实际店铺原生金币成交，不算候选。 |
| `q28` 金酒之杯 | 在“前瞻性投资系统”中的投资储备余额最高达到过325 | 原包银行奖励与实际历史最高余额；不重复发物。 |
| `q30` 073号安全试剂 | 在多局游戏中累计在事件【微型舞台】中投硬币不小于15次 | 实际付费通过，按已访问节点累计真实投币动作。 |
| `q32` “文明的存续” | ？？？ | 未证；日期或收藏品描述不能当剧情触发。 |
| `q34` “忠义” | 在多局游戏中累计在事件【微型舞台】中投硬币不小于50次 | 实际付费通过，按已访问节点累计真实投币动作。 |
| `q35` “时光之末” | 在一次战斗中累计失去8目标生命（包含战斗失败） | 已接受战斗的治疗、目标生命变化或胜败；仅累计确证数值。 |
| `q36` 王庭盟约 | 在多局游戏中累计使15个【萨卡兹】敌人进入目标点 | 真实击败/入点、原生 EnemyDatabase 标签、EnemyHandbook 种族名称。 |
| `q37` 浓缩抑制剂 | 在多局游戏中累计击败400个【感染生物】敌人 | 真实击败/入点、原生 EnemyDatabase 标签、EnemyHandbook 种族名称。 |
| `r08` 解约协议 | 在多局游戏中累计招募总共30名干员 | 实际招募、辅助新入队与晋升，区分并只计一次。 |
| `r13` 无瑕宝玉 | 在“前瞻性投资系统”中的投资储备余额最高达到过100 | 原包银行奖励与实际历史最高余额；不重复发物。 |
| `r15` Miss.Christine摸摸券 | 在多局游戏中累计进阶总共15名干员 | 实际招募、辅助新入队与晋升，区分并只计一次。 |
| `r16` 古旧铸物 | 在多局游戏中累计进阶总共35名干员 | 实际招募、辅助新入队与晋升，区分并只计一次。 |
| `r26` 全局作战文件 | 在任意时刻拥有5个五星干员 | 已接受阵容变动的实际持有与原包星级峰值。 |
| `r27` 人事部密信 | 在任意时刻拥有4个六星干员 | 已接受阵容变动的实际持有与原包星级峰值。 |
| `r30` 幸运硬币 | 在多局游戏中累计进入40次非战斗格 | 实际接受的非战斗落脚，排除仅预览/预生成。 |
| `r31` 假面舞会面具 | 在多局游戏中累计进入100次非战斗格 | 实际接受的非战斗落脚，排除仅预览/预生成。 |
| `r36` 四叶草化石 | 在多局游戏中累计获得收藏品150次 | 实得希望/收藏品或实际店铺原生金币成交，不算候选。 |
| `r37` 突击协议扩充 | 携带不小于4名先锋干员胜利一场战斗 | 胜局实出战名单上的原包职业；不拿候补全队凑数。 |
| `r38` 突击协议增援 | 携带不小于4名近卫干员胜利一场战斗 | 胜局实出战名单上的原包职业；不拿候补全队凑数。 |
| `r39` 堡垒协议扩充 | 携带不小于4名重装干员胜利一场战斗 | 胜局实出战名单上的原包职业；不拿候补全队凑数。 |
| `r40` 堡垒协议增援 | 携带不小于4名辅助干员胜利一场战斗 | 胜局实出战名单上的原包职业；不拿候补全队凑数。 |
| `r41` 远程协议扩充 | 携带不小于3名医疗干员胜利一场战斗 | 胜局实出战名单上的原包职业；不拿候补全队凑数。 |
| `r42` 远程协议增援 | 携带不小于4名狙击干员胜利一场战斗 | 胜局实出战名单上的原包职业；不拿候补全队凑数。 |
| `r43` 破坏协议扩充 | 携带不小于4名术师干员胜利一场战斗 | 胜局实出战名单上的原包职业；不拿候补全队凑数。 |
| `r44` 破坏协议增援 | 携带不小于4名特种干员胜利一场战斗 | 胜局实出战名单上的原包职业；不拿候补全队凑数。 |
| `sp01` 国王的新枪 | 在多局游戏中累计在目标生命值为1的情况下战斗胜利30次 | 已接受战斗的治疗、目标生命变化或胜败；仅累计确证数值。 |
| `sp02` 近卫军帽 | 累计在战斗中部署干员不小于200次的情况下完成游戏结局 | 同一真正完成结局的局内，累计真实干员的部署记录。 |
| `sp03` “苦痛的快乐” | ？？？ | 未证；日期或收藏品描述不能当剧情触发。 |
| `sp04` 古堡的子嗣 | 累计在战斗中部署干员不小于100次的情况下完成游戏结局 | 同一真正完成结局的局内，累计真实干员的部署记录。 |
| `sp05` 涌动之餐 | 在多局游戏中累计失去300目标生命 | 已接受战斗的治疗、目标生命变化或胜败；仅累计确证数值。 |
| `sp06` “夜骇” | 累计失去不小于30目标生命的情况下完成游戏结局 | 已接受战斗的治疗、目标生命变化或胜败；仅累计确证数值。 |
| `sp07` “无度” | ？？？ | 未证；日期或收藏品描述不能当剧情触发。 |
| `n01` 死囚之舞 | 【内容拓展 · 二】后，完成一次游戏结局 · `rogue_1_enroll_2` | 拓展二实际开放后真实完成结局；只开放图鉴资格。 |
| `n02` 初幕 | 【内容拓展 · 二】后，完成一次游戏结局 · `rogue_1_enroll_2` | 拓展二实际开放后真实完成结局；只开放图鉴资格。 |
| `n03` 今日菜谱 | 在不损失目标生命的情况下胜利紧急作战【先来后到】 · `rogue_1_enroll_2` | 准确的关卡名／紧急标志 + 真胜利 + 明确观测的目标生命零损失。 |
| `n07` 高闪相机 | 在不损失目标生命的情况下胜利紧急作战【雪山上的来客】 · `rogue_1_enroll_2` | 准确的关卡名／紧急标志 + 真胜利 + 明确观测的目标生命零损失。 |
| `n10` “逝者垂泪” | 在不损失目标生命的情况下胜利紧急作战【雕匠与石像】 · `rogue_1_enroll_2` | 准确的关卡名／紧急标志 + 真胜利 + 明确观测的目标生命零损失。 |
| `n11` 老蒲扇 | 在不损失目标生命的情况下胜利紧急作战【隔岸观火】 · `rogue_1_enroll_2` | 准确的关卡名／紧急标志 + 真胜利 + 明确观测的目标生命零损失。 |
| `n12` 食腐者手杖 | 在不损失目标生命的情况下胜利紧急作战【死斗】 · `rogue_1_enroll_2` | 准确的关卡名／紧急标志 + 真胜利 + 明确观测的目标生命零损失。 |
| `n15` “噤声” | 在不损失目标生命的情况下胜利战斗【观察】 · `rogue_1_enroll_2` | 准确的关卡名／紧急标志 + 真胜利 + 明确观测的目标生命零损失。 |
| `n16` “聚焦” | ？？？ · `rogue_1_enroll_2` | 未证；日期或收藏品描述不能当剧情触发。 |

四条隐文仍缺证：`q32`“文明的存续”、`sp03`“苦痛的快乐”、`sp07`“无度”、`n16`“聚焦”。原包只给 `？？？`和物品档案，`n16` 另有 `rogue_1_enroll_2` 日期；日期与拿到该物不是解锁触发。缺实际原生触发/条件与一次正常结算对照，玩家可能无法通过该隐藏条件新开资格，已有资格不受影响。三条另标“原有路线”的 `m19/m20/m21` 保留真持有后的收录，不宣称补齐隐蔽触发或三路线的候选概率。古堡银行的**触发开张/停止**所缺的随机条件不因 100/325 已接而解决；同包给银行容量、奖励阈值，不给这两种随机触发，故当前原包模式可能无法产生新的投资成交，不以旧自定义概率绕过。

## 三、回忆、月队与月任

- 水月 `Endbook.*` 四项见证、四个已验证战报条件、第四 CG 时间门保留；四条“触发某个故事”的独立来源字段未查得，旧兼容路径按实际结局开放，不宣称已辨识其原生故事绑定。
- 萨米 4 项见证5次、黑流 4 项见证3次，按原包描述和同一结局真实记录；萨卡兹与界园明确携带收藏/自身结局条件、原生 `ArchiveUnlockCond.Enroll`（档案类型正确才套）已接。R4/R5 其他书页“通过结局 X 的情况下通过结局”同时出现在不属于 X 的书页，原包没有说明应是曾完成 X、当前同局另一条件或全选项，不能把多结局历史当匹配权限。
- 全部 30 条原生 `MonthSquad.TaskDes`（萨米8、萨卡兹8、界园8、黑流6）走实际干员部署、唯一原生技能或 `DisplayTokenDict` 对应召唤物的进度。别名取最大已有同一次部署，召唤物与所有者已知计数不重复；没有真实战报就没有增长。不把队伍浏览、任务解锁或开局直接当进度；具体原文列在表后。月队 `MonthChatTrigType=TRANSITING` 取实际首层/跨层触发，`DUNGEON` 取已接受战斗进入，旧有水月/界园对白仅经单一投影且不降已记进度。古堡/水月简单也只在明确 `Difficulties.DoMonthTask` 允许时计月任，不顺带开放正式收藏。
- R1–3 `MonthMission.Template/ParamList` 实际触发与活跃历史月份边界已接的项目不退回旧实现。原包 `Constant.MonthlyTaskUncompletedTime=11` / `MonthlyTeamUncompletedTime=56` 未给可信单位及适用状态机，不能假设为小时、日期或保留期。失证玩法影响：不额外延长/缩短已结算月份，不用这些数字强行重开历史奖励；需要同版菜单倒计时/到期行为与对应字段证明。

### 未验证独立回忆条件

| 主题 / 行 | 原生目标与已证 | 尚缺 | 玩家影响 |
|---|---|---|---|
| 萨米 `endbook_rogue_3_1_4` | 清理全部积雪银凇后通过；手册 `enemy_2047_smtree`，可见击败数量。 | 不同有效关资源/分支究竟哪几个对象进入“全部”，被转换/消失是否计数，及正常完成的键。不能用至少1只代替全清。 | 仍不能凭清场数量判开该页。 |
| 萨米 `endbook_rogue_3_2_4` | 未损失任何目标生命；结算实际扣生命可验证。 | 官方条件是终战、当前区域还是整局；若为整局，缺场景/代价和完整旧轨迹的原生归并。 | 不将某一场无伤直接视作该页资格。 |
| 萨米 `endbook_rogue_3_3_4` | “苗圃”无干员退场；可证队伍与部署。 | 苗圃真实阶段范围、主动撤退/被击倒/召唤物/暂离的计入口径，正常已验退场事件键。 | 部署可以计月队，但不把缺退场字段当零。 |
| 萨卡兹 `endbook_rogue_4_1_3/2_3/3_3` | 黑棺召唤≥20、特蕾西娅震荡≤5、未被圣卫铳骑劝导。 | 黑棺实体/召唤实例如何计、动作名与已接受技能/劝导计数键同版对照；不存在可靠的“0 次”默认。 | 这三条特殊回忆不靠总击杀或胜利自动发。 |
| 界园 `endbook_rogue_5_1_3/2_3/3_3/4_3` | 易晦明变更≤8、岁不寐≥5、失气被击倒≤20、后兽自化≤20。 | 对应阶段/技能/状态和击倒同时成立的完整事件，不能借干员技能统计或不实计数。 | 四条特殊回忆仍不自动开。 |
| 界园 `endbook_rogue_5_5_3` | 来去处“命运所指”选择特定选项并通关。 | 同版 `ChoiceScenes/Choices` 没有明确由该书页指向选项的 ID；`EndBookId` 和最终 `ro5_ending_5` 不能反推选择。 | 有合法剧情选择与终战记录，但不能凭全通自动解锁该条。 |
| 萨卡兹 `endbook_rogue_4_[1–4]_4`；界园 `endbook_rogue_5_[1–4]_4` | 文案分别指定 `无瑕之日`、`落子无悔`；对应第五本“自身结局”的条目可证并已接。 | 其他四本的跨结局读法/可采历史边界。 | 不把异结局旧记录或一次所有书共同开放。 |

### 缺乏指针的逐项叙事

表中为有独立解锁需求、但没有原生故事/遗物/事件 ID 的行。原包证据是 `ArchiveComp.Endbook[*].ClientEndbookItemDatas` 的描述与每本的结局/整本 AVG，不是每行真实事件指针。若原玩法已有触发保留；其余不假定为“完成结局即可”。

| 主题 / EndBookId | 预期 | 缺证 / 玩家影响 |
|---|---|---|
| 水月 `endbook_rogue_2_1_1` | 需要触发某个故事 | 保留旧按真结局写入的兼容行为；独立原生故事绑定未证。 |
| 水月 `endbook_rogue_2_2_1` | 需要触发某个故事 | 保留旧按真结局写入的兼容行为；独立原生故事绑定未证。 |
| 水月 `endbook_rogue_2_3_1` | 需要触发某个故事 | 保留旧按真结局写入的兼容行为；独立原生故事绑定未证。 |
| 水月 `endbook_rogue_2_4_1` | 需要触发某个故事 | 保留旧按真结局写入的兼容行为；独立原生故事绑定未证。 |
| 萨米 `endbook_rogue_3_1_1` | 需要触发某个事件 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨米 `endbook_rogue_3_1_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨米 `endbook_rogue_3_2_1` | 需要获得某个遗物 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨米 `endbook_rogue_3_2_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨米 `endbook_rogue_3_3_1` | 需要获得某个遗物 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨米 `endbook_rogue_3_3_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨米 `endbook_rogue_3_4_1` | 需要获得某个遗物 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨米 `endbook_rogue_3_4_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨卡兹 `endbook_rogue_4_1_1` | 需要触发某个事件 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨卡兹 `endbook_rogue_4_1_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨卡兹 `endbook_rogue_4_2_1` | 需要触发某个事件 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨卡兹 `endbook_rogue_4_2_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨卡兹 `endbook_rogue_4_3_1` | 需要获得某个收藏品 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨卡兹 `endbook_rogue_4_3_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨卡兹 `endbook_rogue_4_4_1` | 需要获得某个收藏品 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨卡兹 `endbook_rogue_4_4_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨卡兹 `endbook_rogue_4_5_1` · `rogue_4_enroll_2` | 需要获得某个收藏品 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 萨卡兹 `endbook_rogue_4_5_2` · `rogue_4_enroll_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 界园 `endbook_rogue_5_1_1` | 需要触发某个事件 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 界园 `endbook_rogue_5_1_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 界园 `endbook_rogue_5_2_1` | 需要触发某个事件 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 界园 `endbook_rogue_5_2_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 界园 `endbook_rogue_5_3_1` | 需要获得某个收藏品 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 界园 `endbook_rogue_5_3_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 界园 `endbook_rogue_5_4_1` · `rogue_5_enroll_1` | 需要获得某个收藏品 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 界园 `endbook_rogue_5_4_2` · `rogue_5_enroll_1` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 界园 `endbook_rogue_5_5_1` · `rogue_5_enroll_2` | 需要获得某个收藏品 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 界园 `endbook_rogue_5_5_2` · `rogue_5_enroll_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 黑流 `endbook_rogue_6_1_1` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 黑流 `endbook_rogue_6_1_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 黑流 `endbook_rogue_6_2_1` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 黑流 `endbook_rogue_6_2_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 黑流 `endbook_rogue_6_3_1` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 黑流 `endbook_rogue_6_3_2` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 黑流 `endbook_rogue_6_4_1` · `rogue_6_enroll_1` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |
| 黑流 `endbook_rogue_6_4_2` · `rogue_6_enroll_1` | 需要触发某个故事 | 缺该行真实原生事件/选项或物品 ID 和正常完成映射；暂不新增资格，既有不降。 |


### 30 个原生月队 TaskDes 的已接输入

`MonthSquad.TeamChars[0].TeamCharId/TeamTmplId` + 下表文案 + 同版干员/技能/显示召唤物映射；不是从 `MonthBonus` 反推要求。

| 主题 / 月队 | 任务原文 | 类型 |
|---|---|---|
| 萨米 `month_team_1` / `char_248_mgllan` | 累计使用25个麦哲伦的召唤物 | 原生召唤物真部署/使用 |
| 萨米 `month_team_2` / `char_2012_typhon` | 累计部署10次提丰 | 部署：按原包干员／唯一具名附属单位 |
| 萨米 `month_team_3` / `char_341_sntlla` | 累计开启10次寒檀的“女巫之泪” | 原生技能开启 |
| 萨米 `month_team_4` / `char_4102_threye` | 累计开启10次凛视的“我见枯朽之后” | 原生技能开启 |
| 萨米 `month_team_5` / `char_350_surtr` | 累计部署10次史尔特尔 | 部署：按原包干员／唯一具名附属单位 |
| 萨米 `month_team_6` / `char_249_mlyss` | 累计部署10次缪尔赛思的战术点 | 原生召唤物真部署/使用 |
| 萨米 `month_team_7` / `char_003_kalts` | 累计部署20次Mon3tr | 部署：按原包干员／唯一具名附属单位 |
| 萨米 `month_team_8` / `char_291_aglina` | 累计部署10次安洁莉娜 | 部署：按原包干员／唯一具名附属单位 |
| 萨卡兹 `month_team_1` / `char_4146_nymph` | 累计部署10次妮芙 | 部署：按原包干员／唯一具名附属单位 |
| 萨卡兹 `month_team_2` / `char_311_mudrok` | 累计部署10次泥岩 | 部署：按原包干员／唯一具名附属单位 |
| 萨卡兹 `month_team_3` / `char_4151_tinman` | 累计部署10次锡人 | 部署：按原包干员／唯一具名附属单位 |
| 萨卡兹 `month_team_4` / `char_4134_cetsyr` | 累计开启10次魔王的“明日渺远不及” | 原生技能开启 |
| 萨卡兹 `month_team_5` / `char_4078_bdhkgt` | 累计开启10次截云的掷旧尘 | 原生技能开启 |
| 萨卡兹 `month_team_6` / `char_4133_logos` | 累计开启10次逻各斯的延异视阈 | 原生技能开启 |
| 萨卡兹 `month_team_7` / `char_350_surtr` | 累计部署10次史尔特尔 | 部署：按原包干员／唯一具名附属单位 |
| 萨卡兹 `month_team_8` / `char_002_amiya` | 累计部署10次阿米娅 | 部署：按原包干员／唯一具名附属单位 |
| 界园 `month_team_1` / `char_4121_zuole` | 累计开启10次左乐的“佑序有炎” | 原生技能开启 |
| 界园 `month_team_2` / `char_2014_nian` | 累计部署10次年 | 部署：按原包干员／唯一具名附属单位 |
| 界园 `month_team_3` / `char_2015_dusk` | 累计部署10次夕 | 部署：按原包干员／唯一具名附属单位 |
| 界园 `month_team_4` / `char_2023_ling` | 累计使用20个令的召唤物 | 原生召唤物真部署/使用 |
| 界园 `month_team_5` / `char_2024_chyue` | 累计开启20次重岳的“我无” | 原生技能开启 |
| 界园 `month_team_6` / `char_2025_shu` | 累计部署10次黍 | 部署：按原包干员／唯一具名附属单位 |
| 界园 `month_team_7` / `char_2026_yu` | 累计开启10次余的“灶里乾坤” | 原生技能开启 |
| 界园 `month_team_8` / `char_010_chen` | 累计部署10次陈 | 部署：按原包干员／唯一具名附属单位 |
| 黑流 `month_team_1` / `char_122_beagle` | 累计部署10次米格鲁 | 部署：按原包干员／唯一具名附属单位 |
| 黑流 `month_team_2` / `char_130_doberm` | 累计部署10次杜宾 | 部署：按原包干员／唯一具名附属单位 |
| 黑流 `month_team_3` / `char_4234_pedro` | 累计开启10次佩德洛的“交替撤离” | 原生技能开启 |
| 黑流 `month_team_4` / `char_4229_aphris` | 累计开启10次谬因的“混沌的本质” | 原生技能开启 |
| 黑流 `month_team_5` / `char_1027_greyy2` | 累计部署10次承曦格雷伊 | 部署：按原包干员／唯一具名附属单位 |
| 黑流 `month_team_6` / `char_4105_almond` | 累计开启10次杏仁的“强力牵引” | 原生技能开启 |


## 四、EndingDetailList 128 行：数据和协议分开

| 主题 | 原生总行 | SHOW_CHOICE | SHOW_CONST | SUM | SHOW_BOSS_END | SHOW_BATTLE | 有场景ID | 有特殊区域类型 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 古堡 R1 | 16 | 1 | 6 | 5 | 4 | 0 | 12 | 0 |
| 水月 R2 | 15 | 1 | 6 | 5 | 3 | 0 | 12 | 0 |
| 萨米 R3 | 18 | 2 | 11 | 1 | 4 | 0 | 14 | 0 |
| 萨卡兹 R4 | 16 | 3 | 7 | 1 | 5 | 0 | 11 | 0 |
| 界园 R5 | 63 | 26 | 22 | 0 | 5 | 10 | 48 | 32 |
| 黑流 R6 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |

原包这些行是叙事显示规则，不是 128 份新奖励。已验证的普通 `detailStr` 使用 zlib `zones[].steps`，如 `position/type/pass/battle/got`，原本真实战斗结果照旧；用真实已接受的事件选项、实际成交与真实跨区保存事实，不把候选、报价、预创建区或旧摘要当完成。部分选择型已有 `ChoiceSceneId/ParamList` 的字面匹配；实际商业买卖的金额/次数与图鉴继续用同一回执。原包不能单独证明客户端怎样从 `detailStr` 反解每条场景、商品、区域或带骰结果，是否已有客户端自行匹配，或者 `endBookDetail` 需要什么键/类型。本轮不新增未经验证的 wire 字段或输出编造文案。需要同版在各条件真实通过/失败时的正常 `gameSettle.detailStr` 对照；下表逐行明确要核哪些证据。十条界园战斗行（`ro5_fs_1…5` 与 `_b`）的 True/False 与现有真实 stage+state 都可证，缺的是独立叙事面向客户端的键位，非缺战斗胜败规则。

| 主题 / 顺序 / TextId | 原生 ShowType · 场景和参数 · 特殊区域 | 期待现象 / 剩余证据与影响 |
|---|---|---|
| 古堡 1 `text_scene_1` | `SUM` · `scene_3_enter` · `choice_3_1, choice_3_2, choice_3_3, choice_3_4, choice_3_5` | 按真实事实汇总并显示；需验证累加口径及报告键。 |
| 古堡 2 `text_scene_2` | `SHOW_CONST` · `scene_3_enter` · `choice_3_6` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 古堡 3 `text_scene_3` | `SHOW_CHOICE` · `scene_6_enter` · `choice_6_2, choice_6_3, choice_6_4, choice_6_5` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 古堡 4 `text_scene_4` | `SHOW_CONST` · `scene_side1_enter` · `choice_side1_1` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 古堡 5 `text_scene_5` | `SHOW_CONST` · `scene_side2_enter` · `choice_side2_4` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 古堡 6 `text_scene_6` | `SHOW_CONST` · `scene_side3_enter` · `choice_side3_1` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 古堡 7 `text_scene_7` | `SHOW_CONST` · `scene_hidden1_enter` · `choice_hidden1_1` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 古堡 8 `text_scene_8` | `SHOW_CONST` · `scene_hidden2_enter` · `choice_hidden2_1` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 古堡 9 `text_scene_9` | `SUM` · `scene_ent1_enter` · `choice_ent1_1` | 按真实事实汇总并显示；需验证累加口径及报告键。 |
| 古堡 10 `text_scene_10` | `SUM` · `scene_ent2_enter` · `choice_ent2_1` | 按真实事实汇总并显示；需验证累加口径及报告键。 |
| 古堡 11 `text_scene_11` | `SUM` · `scene_ent3_enter` · `choice_ent3_1, choice_ent3_2, choice_ent3_3` | 按真实事实汇总并显示；需验证累加口径及报告键。 |
| 古堡 12 `text_scene_12` | `SUM` · `scene_ent4_enter` · `choice_ent4_1, choice_ent4_2` | 按真实事实汇总并显示；需验证累加口径及报告键。 |
| 古堡 13 `text_scene_13` | `SHOW_BOSS_END` · `ro_ending_1` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 古堡 14 `text_scene_14` | `SHOW_BOSS_END` · `ro_ending_2` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 古堡 15 `text_scene_15` | `SHOW_BOSS_END` · `ro_ending_3` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 古堡 16 `text_scene_16` | `SHOW_BOSS_END` · `ro_ending_4` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 水月 1 `text_scene_1` | `SUM` · `scene_3_enter` · `choice_3_1, choice_3_2, choice_3_3, choice_3_4, choice_3_5` | 按真实事实汇总并显示；需验证累加口径及报告键。 |
| 水月 2 `text_scene_2` | `SHOW_CONST` · `scene_3_enter` · `choice_3_6` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 水月 3 `text_scene_3` | `SHOW_CHOICE` · `scene_6_enter` · `choice_6_2, choice_6_3, choice_6_4, choice_6_5` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 水月 4 `text_scene_4` | `SHOW_CONST` · `scene_side1_enter` · `choice_side1_1` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 水月 5 `text_scene_5` | `SHOW_CONST` · `scene_side2_enter` · `choice_side2_4` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 水月 6 `text_scene_6` | `SHOW_CONST` · `scene_side3_enter` · `choice_side3_1` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 水月 7 `text_scene_7` | `SHOW_CONST` · `scene_hidden1_enter` · `choice_hidden1_1` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 水月 8 `text_scene_8` | `SHOW_CONST` · `scene_hidden2_enter` · `choice_hidden2_1` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 水月 9 `text_scene_9` | `SUM` · `scene_ent1_enter` · `choice_ent1_1` | 按真实事实汇总并显示；需验证累加口径及报告键。 |
| 水月 10 `text_scene_10` | `SUM` · `scene_ent2_enter` · `choice_ent2_1` | 按真实事实汇总并显示；需验证累加口径及报告键。 |
| 水月 11 `text_scene_11` | `SUM` · `scene_ent3_enter` · `choice_ent3_1, choice_ent3_2, choice_ent3_3` | 按真实事实汇总并显示；需验证累加口径及报告键。 |
| 水月 12 `text_scene_12` | `SUM` · `scene_ent4_enter` · `choice_ent4_1, choice_ent4_2` | 按真实事实汇总并显示；需验证累加口径及报告键。 |
| 水月 13 `text_scene_13` | `SHOW_BOSS_END` · `ro2_ending_1` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 水月 14 `text_scene_14` | `SHOW_BOSS_END` · `ro2_ending_2` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 水月 15 `text_scene_15` | `SHOW_BOSS_END` · `ro2_ending_3` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 萨米 1 `text_scene_1` | `SHOW_CHOICE` · `scene_ro3_bat9_enter` · `choice_ro3_bat9_1, choice_ro3_bat9_2, choice_ro3_bat9_3` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 萨米 2 `text_scene_2` | `SHOW_CONST` · `scene_ro3_bat4_enter` · `choice_ro3_bat4_2` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨米 3 `text_scene_3` | `SHOW_CHOICE` · `scene_ro3_pick1_enter` · `choice_ro3_pick1_1, choice_ro3_pick1_2, choice_ro3_pick1_3, choice_ro3_pick1_4` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 萨米 4 `text_scene_4` | `SHOW_CONST` · `scene_ro3_height_enter` · `choice_ro3_height_2` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨米 5 `text_scene_5` | `SHOW_CONST` · `scene_ro3_spring_enter` · `choice_ro3_spring_1` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨米 6 `text_scene_6` | `SHOW_CONST` · `scene_ro3_rec1_enter` · `choice_ro3_rec1_2` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨米 7 `text_scene_7` | `SHOW_CONST` · `scene_ro3_ent1_1` · `choice_ro3_ent1_5` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨米 8 `text_scene_8` | `SHOW_CONST` · `scene_ro3_ent1_2` · `choice_ro3_ent1_6` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨米 9 `text_scene_9` | `SHOW_CONST` · `scene_ro3_ent1_3` · `choice_ro3_ent1_7` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨米 10 `text_scene_10` | `SHOW_CONST` · `scene_ro3_ent1_4` · `choice_ro3_ent1_8` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨米 11 `text_scene_11` | `SHOW_CONST` · `scene_ro3_res5a_enter` · `choice_ro3_res5a_2` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨米 12 `text_scene_12` | `SUM` · `scene_ro3_ent2_7` · `choice_ro3_ent2_8` | 按真实事实汇总并显示；需验证累加口径及报告键。 |
| 萨米 13 `text_scene_13` | `SHOW_CONST` · `scene_ro3_ent3_8` · `choice_ro3_ent3_8` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨米 14 `text_scene_14` | `SHOW_CONST` · `scene_ro3_ent3_enter` · `choice_ro3_ent3_2` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨米 15 `text_scene_15` | `SHOW_BOSS_END` · `ro3_ending_1` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 萨米 16 `text_scene_16` | `SHOW_BOSS_END` · `ro3_ending_2` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 萨米 17 `text_scene_17` | `SHOW_BOSS_END` · `ro3_ending_3` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 萨米 18 `text_scene_18` | `SHOW_BOSS_END` · `ro3_ending_4` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 萨卡兹 1 `text_scene_1` | `SHOW_CHOICE` · `scene_ro4_relic1_enter` · `choice_ro4_relic1_1, choice_ro4_relic1_2, choice_ro4_relic1_3, choice_ro4_relic1_4` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 萨卡兹 2 `text_scene_2` | `SHOW_CONST` · `scene_ro4_rec2_enter` · `choice_ro4_rec2_3` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨卡兹 3 `text_scene_3` | `SHOW_CHOICE` · `scene_ro4_pick1_enter` · `choice_ro4_pick1_1, choice_ro4_pick1_2` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 萨卡兹 4 `text_scene_4` | `SHOW_CONST` · `scene_ro4_rec1_enter` · `choice_ro4_rec1_2` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨卡兹 5 `text_scene_5` | `SHOW_CONST` · `scene_ro4_normal8_enter` · `choice_ro4_normal8_1` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨卡兹 6 `text_scene_6` | `SHOW_CONST` · `scene_ro4_normal7_enter` · `choice_ro4_normal7_1` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨卡兹 7 `text_scene_7` | `SHOW_CONST` · `scene_ro4_normal5_enter` · `choice_ro4_normal5_2` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨卡兹 8 `text_scene_8` | `SHOW_CONST` · `scene_ro4_normal5_enter` · `choice_ro4_normal5_1` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨卡兹 9 `text_scene_9` | `SHOW_CHOICE` · `scene_ro4_fin2_enter` · `choice_ro4_fin2_1, choice_ro4_fin2_2, choice_ro4_fin2_3, choice_ro4_fin2_4` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 萨卡兹 10 `text_scene_10` | `SHOW_CONST` · `scene_ro4_bat4_enter` · `choice_ro4_bat4_5` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 萨卡兹 11 `text_scene_11` | `SUM` · `scene_ro4_ent1_enter` · `choice_ro4_ent1_2` | 按真实事实汇总并显示；需验证累加口径及报告键。 |
| 萨卡兹 12 `text_scene_12` | `SHOW_BOSS_END` · `ro4_ending_1` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 萨卡兹 13 `text_scene_13` | `SHOW_BOSS_END` · `ro4_ending_2` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 萨卡兹 14 `text_scene_14` | `SHOW_BOSS_END` · `ro4_ending_3` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 萨卡兹 15 `text_scene_15` | `SHOW_BOSS_END` · `ro4_ending_4` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 萨卡兹 16 `text_scene_16` | `SHOW_BOSS_END` · `ro4_ending_5` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 界园 1 `text_scene_1_1` | `SHOW_BATTLE` · `True, ro5_fs_1, ro5_fs_1_b` | 实际所列关的胜/负；已有 stage/state，不另造叙事键。 |
| 界园 2 `text_scene_1_2` | `SHOW_BATTLE` · `False, ro5_fs_1, ro5_fs_1_b` | 实际所列关的胜/负；已有 stage/state，不另造叙事键。 |
| 界园 3 `text_scene_2_1` | `SHOW_BATTLE` · `True, ro5_fs_2, ro5_fs_2_b` | 实际所列关的胜/负；已有 stage/state，不另造叙事键。 |
| 界园 4 `text_scene_2_2` | `SHOW_BATTLE` · `False, ro5_fs_2, ro5_fs_2_b` | 实际所列关的胜/负；已有 stage/state，不另造叙事键。 |
| 界园 5 `text_scene_3_1` | `SHOW_BATTLE` · `True, ro5_fs_3, ro5_fs_3_b` | 实际所列关的胜/负；已有 stage/state，不另造叙事键。 |
| 界园 6 `text_scene_3_2` | `SHOW_BATTLE` · `False, ro5_fs_3, ro5_fs_3_b` | 实际所列关的胜/负；已有 stage/state，不另造叙事键。 |
| 界园 7 `text_scene_4_1` | `SHOW_BATTLE` · `True, ro5_fs_4, ro5_fs_4_b` | 实际所列关的胜/负；已有 stage/state，不另造叙事键。 |
| 界园 8 `text_scene_4_2` | `SHOW_BATTLE` · `False, ro5_fs_4, ro5_fs_4_b` | 实际所列关的胜/负；已有 stage/state，不另造叙事键。 |
| 界园 9 `text_scene_5_1` | `SHOW_BATTLE` · `True, ro5_fs_5, ro5_fs_5_b` | 实际所列关的胜/负；已有 stage/state，不另造叙事键。 |
| 界园 10 `text_scene_5_2` | `SHOW_BATTLE` · `False, ro5_fs_5, ro5_fs_5_b` | 实际所列关的胜/负；已有 stage/state，不另造叙事键。 |
| 界园 11 `text_scene_6` | `SHOW_CHOICE` · `scene_ro5_lokk12_enter` · `choice_ro5_lokk12_1, choice_ro5_lokk12_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 12 `text_scene_7` | `SHOW_CONST` · `scene_ro5_lokk12_enter` · `choice_ro5_lokk12_2` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 13 `text_scene_8` | `SHOW_CHOICE` · `scene_ro5_lokk13_enter` · `choice_ro5_lokk13_1, choice_ro5_lokk13_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 14 `text_scene_9` | `SHOW_CONST` · `scene_ro5_lokk13_enter` · `choice_ro5_lokk13_2` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 15 `text_scene_10` | `SHOW_CHOICE` · `scene_ro5_lokk14_enter` · `choice_ro5_lokk14_1, choice_ro5_lokk14_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 16 `text_scene_11` | `SHOW_CONST` · `scene_ro5_lokk14_enter` · `choice_ro5_lokk14_2` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 17 `text_scene_12` | `SHOW_CHOICE` · `scene_ro5_lokk15_enter` · `choice_ro5_lokk15_1, choice_ro5_lokk15_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 18 `text_scene_13` | `SHOW_CONST` · `scene_ro5_lokk15_enter` · `choice_ro5_lokk15_2` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 19 `text_scene_14` | `SHOW_CHOICE` · `scene_ro5_lokk16_enter` · `choice_ro5_lokk16_1, choice_ro5_lokk16_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 20 `text_scene_15` | `SHOW_CONST` · `scene_ro5_lokk16_enter` · `choice_ro5_lokk16_2` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 21 `text_scene_16` | `SHOW_CHOICE` · `scene_ro5_lokk23_enter` · `choice_ro5_lokk23_3, choice_ro5_lokk23_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 22 `text_scene_17` | `SHOW_CONST` · `scene_ro5_lokk23_enter` · `choice_ro5_lokk23_1` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 23 `text_scene_18` | `SHOW_CHOICE` · `scene_ro5_lokk24_enter` · `choice_ro5_lokk24_3, choice_ro5_lokk24_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 24 `text_scene_19` | `SHOW_CONST` · `scene_ro5_lokk24_enter` · `choice_ro5_lokk24_1` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 25 `text_scene_20` | `SHOW_CHOICE` · `scene_ro5_lokk25_enter` · `choice_ro5_lokk25_3, choice_ro5_lokk25_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 26 `text_scene_21` | `SHOW_CONST` · `scene_ro5_lokk25_enter` · `choice_ro5_lokk25_1` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 27 `text_scene_22` | `SHOW_CHOICE` · `scene_ro5_lokk26_enter` · `choice_ro5_lokk26_3, choice_ro5_lokk26_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 28 `text_scene_23` | `SHOW_CONST` · `scene_ro5_lokk26_enter` · `choice_ro5_lokk26_1` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 29 `text_scene_24` | `SHOW_CHOICE` · `scene_ro5_lokk34_enter` · `choice_ro5_lokk34_3, choice_ro5_lokk34_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 30 `text_scene_25` | `SHOW_CONST` · `scene_ro5_lokk34_enter` · `choice_ro5_lokk34_1` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 31 `text_scene_26` | `SHOW_CHOICE` · `scene_ro5_lokk35_enter` · `choice_ro5_lokk35_3, choice_ro5_lokk35_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 32 `text_scene_27` | `SHOW_CONST` · `scene_ro5_lokk35_enter` · `choice_ro5_lokk35_1` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 33 `text_scene_28` | `SHOW_CHOICE` · `scene_ro5_lokk36_enter` · `choice_ro5_lokk36_3, choice_ro5_lokk36_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 34 `text_scene_29` | `SHOW_CONST` · `scene_ro5_lokk36_enter` · `choice_ro5_lokk36_1` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 35 `text_scene_30` | `SHOW_CHOICE` · `scene_ro5_lokk45_enter` · `choice_ro5_lokk45_3, choice_ro5_lokk45_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 36 `text_scene_31` | `SHOW_CONST` · `scene_ro5_lokk45_enter` · `choice_ro5_lokk45_1` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 37 `text_scene_32` | `SHOW_CHOICE` · `scene_ro5_lokk46_enter` · `choice_ro5_lokk46_3, choice_ro5_lokk46_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 38 `text_scene_33` | `SHOW_CONST` · `scene_ro5_lokk46_enter` · `choice_ro5_lokk46_1` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 39 `text_scene_34` | `SHOW_CHOICE` · `scene_ro5_lokk56_enter` · `choice_ro5_lokk56_2, choice_ro5_lokk56_3` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 40 `text_scene_35` | `SHOW_CONST` · `scene_ro5_lokk56_enter` · `choice_ro5_lokk56_4, choice_ro5_lokk56_7, choice_ro5_lokk56_8` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 41 `text_scene_36` | `SHOW_CHOICE` · `scene_ro5_bosslokk_enter` · `choice_ro5_bosslokk_1, choice_ro5_bosslokk_3, choice_ro5_bosslokk_4` · SpZoneEvtType=TRIAL_GATE | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 42 `text_scene_37` | `SHOW_CONST` · `scene_ro5_bosslokk_enter` · `choice_ro5_bosslokk_2, choice_ro5_bosslokk_3, choice_ro5_bosslokk_4, choice_ro5_bosslokk_6` · SpZoneEvtType=TRIAL_GATE | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 43 `text_scene_38` | `SHOW_CHOICE` · `scene_ro5_portal1_enter` · `choice_ro5_portal1_1, choice_ro5_portal1_2, choice_ro5_portal1_5` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 44 `text_scene_39` | `SHOW_CHOICE` · `scene_ro5_portal2_enter` · `choice_ro5_portal2_1, choice_ro5_portal2_2, choice_ro5_portal2_5` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 45 `text_scene_40` | `SHOW_CHOICE` · `scene_ro5_portal3_enter` · `choice_ro5_portal3_1, choice_ro5_portal3_2, choice_ro5_portal3_5` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 46 `text_scene_41` | `SHOW_CHOICE` · `scene_ro5_portal4_enter` · `choice_ro5_portal4_1, choice_ro5_portal4_2, choice_ro5_portal4_5` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 47 `text_scene_42` | `SHOW_CHOICE` · `scene_ro5_portal5_enter` · `choice_ro5_portal5_1, choice_ro5_portal5_2, choice_ro5_portal5_5` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 48 `text_scene_43` | `SHOW_CHOICE` · `scene_ro5_portal6_enter` · `choice_ro5_portal6_1, choice_ro5_portal6_2, choice_ro5_portal6_5` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 49 `text_scene_44` | `SHOW_CONST` · `scene_ro5_double3_enter` · `choice_ro5_double3_1, choice_ro5_double3_2, choice_ro5_double3_3` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 50 `text_scene_45` | `SHOW_CONST` · `scene_ro5_double3b_enter` · `choice_ro5_double3b_1, choice_ro5_double3b_2, choice_ro5_double3b_3, choice_ro5_double3b_23` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 51 `text_scene_46` | `SHOW_CONST` · `scene_ro5_double6_enter` · `choice_ro5_double6_13` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 52 `text_scene_47` | `SHOW_CONST` · `scene_ro5_double6b_enter` · `choice_ro5_double6b_13` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 53 `text_scene_48` | `SHOW_CONST` · `scene_ro5_bat4_enter` · `choice_ro5_bat4_1, choice_ro5_bat4_3` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 54 `text_scene_49` | `SHOW_CONST` · `scene_ro5_bat4_enter` · `choice_ro5_bat4_4, choice_ro5_bat4_5` | 原生场景/区域的固定文本；需区分客户端自读表与服务端触发标记。 |
| 界园 55 `text_scene_50` | `SHOW_CHOICE` · `scene_ro5_bat5_enter` · `choice_ro5_bat5_1, choice_ro5_bat5_2` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 56 `text_scene_51` | `SHOW_CHOICE` · `scene_ro5_pick1_enter` · `choice_ro5_pick1_1, choice_ro5_pick1_3` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 57 `text_scene_52` | `SHOW_CHOICE` · `scene_ro5_bat6_enter` · `choice_ro5_bat6_1, choice_ro5_bat6_2` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 58 `text_scene_53` | `SHOW_CHOICE` · `scene_ro5_bat6_enter` · `choice_ro5_bat6_3` | 实际场景/选择的叙事；骰结果、参数及客户端字段需同版对拍。 |
| 界园 59 `text_scene_54` | `SHOW_BOSS_END` · `ro5_ending_1` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 界园 60 `text_scene_55` | `SHOW_BOSS_END` · `ro5_ending_2` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 界园 61 `text_scene_56` | `SHOW_BOSS_END` · `ro5_ending_3` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 界园 62 `text_scene_57` | `SHOW_BOSS_END` · `ro5_ending_4` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |
| 界园 63 `text_scene_58` | `SHOW_BOSS_END` · `ro5_ending_5` | 真实终战结局驱动显示；需对应叙事字段，不能衍生独立故事。 |

## 五、其余玩法缺证明细

| 域 / 原始字段、ID | 原包已证与当前真实表现 | 尚缺与玩家影响 |
|---|---|---|
| 水月国王 · `choice_ro2_king_1..4`、`scene_ro2_king_1..4`、骰组17 e35/e36 | e36 失败留在原场，实付1骰可重搜，或退出；六件王套确有 `rogue_2_relic_mark[king_suit]`（grace77/78、fight122/144/145/146）。 | 成功时六真品的权重、冠冕分流、耗尽处理没有原生执行池。普通寻找财宝不是王池；不能用通用藏品兑假，尚有多候选待兑现。 |
| 水月慷慨 · `SquadBuffData.rogue_2_virtue_7/_14` | 同版两条 `immediate_reward(pool_meide,1)`、四条 `pool_meide_challenge`，重复行独立保存待兑；挑战08明说随机4个启示，与慷慨+四藏品不同。 | 两具名池成员、分级、权重、排重和耗尽分支缺失。可取可证启示，不把2/4件随机奖励冒充已发。 |
| 水月得偿所愿 · `choice_ro2_wish_1..7`、`scene_ro2_wish_1`、组8 e18/e19/e20、`grace_51` | 四叶草确切是候选+1，不多发一件；已显示真候选可选，接唯一终幕。 | 初始报价候选、物尽其用隐藏槽、骰1替代、≥6补池与稀有度/排重无可执行成员或概率，新随机菜单仍非完整。 |
| 水月 D16+ 基因 · `rogue_2_feature_pill_[1..7].Buffs` | 28条 `battle_extra_drop id/count=1/uniq_id/rate/node`；普通基因第1–7层0/1/2/2/3/10/10%，精英/领袖0/2/4/4/6/20/20%；基因组普通全0，精英/领袖0/0/1/2/2/10/10%。`Difficulties.Grade16–18` 与[官网轮换](https://ak.hypergryph.com/news/7300)可证模式；`PILL_38/BIGPILL_39` 的使用仍正常。 | 7个 FEATURE 只有自定义及物品文字，没有可证激活入口、真实隐层序号、排异人数条件和双命中联合关系；不同 uniq_id 不证明独立。无等概率或沿用旧自定义20%×25%，不能保证原生奖励正确掉出。 |
| 萨米失与得 · `choice_ro3_sacrifice1a_3/7/10.Description` | 明示扣3或5、4或8、1或12；18个相同 `LockedCoverDesc` 门槛3已用原文。 | 伤害档概率原包未列。兼容既有分支不改，不说已验证旧50/50；需原规则或正常分布记录。 |
| 萨卡兹 D14 · `Difficulties[NORMAL,Grade14].RuleDesc` | 第一条已按拥有印痕的动态状态和50%物法减伤处理；D9 `ep_dark` 伤害增益已按阵营。 | 第二条只说特雷西斯、黑冠尊主最大 HP 增加，未找到倍率/专属 Rune；现无该独立加血，不套普通 BOSS 或楼层倍率。 |
| 萨卡兹罗德之门 · `rogue_4_relic_explore_8`、`battle_expedition(rogue_last_deploy,limit=1,node=DUEL)`、`env_022_ro4dlc2_log_final_deploy` | 五名即时招募已有；Buff holder 的 `rogue_4_log_final_locate` 确证八职业、排除 `MOVE_LIKE_RESPAWN_SELF`，在 ROGUELIKE 黑板记录次数与真实 CardUID。 | 缺环境如何筛“最后”、真实 selector 结构与 CardUID→局内 troop 实例映射、DUEL方向；无序 charStats 无法反推。现不误派成员，只有即时招募。 |
| 界园罗德岛应急援军 · `rogue_5_relic_explore_4.spzone_battle_temp_char(count=1,squad_limit=13)` | 已有即时+2希望；原包 THIRD 候选六名 `char_508_aguard/509_acast/510_amedic/511_asnipe/512_aprot/513_apionr`，另有萨米临时 `tmpChar` 规范。 | 没有同主题候选权/排重或13限制是在待编队还是实出战、何时取样。不能当永久军、用五位预备或套萨米白送。岁兽残识战斗仍未出现确定支援。 |
| 界园铜钱 · `Copper.CopperData` 2334项、`CopperDivineData` 3 DIVINE/132 EVENT、`gild_bat_10/11`、遗物166 | 44条真正出现在 CopperData 的“不投出”明文（含既有未识别22个交换别名）覆盖普通/检定/宝箱抽前；另外22条 Items 成色显示定义不算独立钱盒候选。日常路径上有30%/100%/15%附投的原生对象。 | EVENT是否套附投、自然/增益优先、两增益叠加、重掷全局硬帽和多币制冲突仍缺同版可观察事件。原有正常投掷保留，不复制普通副作用到检定。 |
| 界园筹谋 · `choice_ro5_swpp{,1}_{1,6,13,16,19,122}` (Type6, `sacrifice_copper`) | 两族1/1/2/2/3 HP原价，另两条明示花团锦簇专属 1HP；分队21的原包键 `ro5_swpp_band(_21)`。12行均无 ItemId / NextSceneId，和实际 GILD 及收藏品交换是不同能力。 | `CopperData/CopperDivineData` 无这些选项的换出资格/换入池与权重、原始结果领取关系。以前泛用生命报价不能兑现；现不吞生命、不假装完成1HP换币。旧已合法排队的附着/成色步骤与其它真实交易不受影响。 |
| 界园天师府 · `rogue_5_feature_band_28_1..4 / node_finish_all_reward` | 四类完成奖励：拾遗 `pool_battle_1×2`、祸乱 `pool_battle_2_band×3`、传说/杂疑 `pool_boss×2`；已知精确数量和时点。 | 三池无同版完整成员/权重/排重，社区列的14个示例不是完整池。还没有额外藏品奖励；原烛火、安全屋与普通战斗奖励不改。 |
| 界园分队随机收藏 · `rogue_5_band_23_16 / pool_sacrifice_n,pool_sacrifice_r_band_23_16,pool_sacrifice_sr` | 原文明确新层或岁兽残识随机1件：主图2/3为 `n`，4/5为 `r_band_23_16`，6–8为 `sr`，隐区 `n`。 | 未有原包三池成员/权重与同入口正式随机奖励；局内路径已有的行动力、显露与镇陵哨不变，不把它们当等价收藏。 |
| 萨卡兹/界园招募货架 · `pool_recruit_double_5..8` / `pool_recruit_temp_01` | 四组职业确定：重装/狙击、术/辅、先/特、近/医。R4 专业人士临时券唯一绑定 `rogue_4_recruit_ticket_temp_6`，原包只证券的身份；本轮仅在原有本地货架允许时沿已有明确8锭价接，原包新货架的售价仍未证；R5 知学可证同一券。 | 双职业无对应双券/单券组合及权重，不能当单职业；R5 缺此券售价/货位率，未借8。保留原合法货架。 |
| 界园/黑流出箱 · R5 `rogue_5_band_22.box_prob_up_cond_copper(prob≈.2,lucky_level=LOW,min=1)`、`Stages.BoxProb`、LevelData Actions | ActionType=6 是 ACTIVATE_PREDEFINED，原生同组候选存在；R5 `ro5_n_1_1` t1/t2 各空850/普通105/稀有35/坏15，`ro5_ev_1` 组别不同，`ro5_t_9_a` g1…g10每70/20/10但主题表只7个1；R6 `ro6_n_5_2_dlc1` 另有工具箱35。已接受的真葫芦击破结算不变。 | 缺 `BoxProb→hidden group/BoxInfo` 槽ID、替代关选择、空值交给客户端抽还是应由服务器发，以及棋行险着概率应加在哪一层。不能把原组权重再乘一次或硬套9:3:1；真实有箱关保留，新增精准箱出场与加成未实现。 |
| 黑流商店 · `SHOP/BATTLE_SHOP/SCRAP_SHOP`、`GameConst.ShopRefreshCostId`、`Scrap.*.SellPrice` | 真正已有货架可按知价交易，零件回收/初估和雇佣分别正常；以后者或换货价当普通买入价不成立。8个目的改池（`pool_recruit_2/pool_shop_upgrade_1` 各4）确有原生映射。 | 缺新货位的源池 ID、层数、成员、权重、购入价；旧货位没带来源，无法忠实换池。新入现无已存货架或刷新无法保证；`rogue_6_relic_final_2` 沙盘β 的少量公开示例不证明整架。 |
| 黑流行动力 · `rogue_6_feature_ap_2/3/4.zone_into_reward_once` | 当已真实获得该 FEATURE，依原包加1/2/3 AP，确证新网格材料化后消费，普通回放不会重复；与 `rogue_6_relic_fight_30→chase_1` 猎犬-1 机制分离。 | 原表 3 ID 仅定义及描述，无原生发奖时点/权重，不能让正常探索平白获得；目前只接到合法已有道具的真实用法。 |
| 萨卡兹剧情替换 · `choice_ro4_normal7_1/_2`（卫国前夜） | 原生前者5希望并出现不同险路恶敌，后者2希望；独立 `ro4_b_1_c/2_c/3_c` 与各自 `LevelReplaceIds` 是两层不同概念。 | Choice 未绑哪一关/保留原BOSS家族及抽签比例。不能把社区候选线索或后缀当原生选取规则，原真普通BOSS不受影响。 |


## 六、地图替换与 12 个历史预设

同版实际资源已读 **235 个 LevelData**（140 个唯一替代 / 95 个基础）；全部替代资源确实存在。168 行持有替换字段（萨卡兹104、界园64），共258个引用槽（166+92）、140个唯一真实资源（91+49）。140/140 替代资源的关内底图、大小都和各自基础图一致，140/140 的路线数量与出兵动作多重集都不同。因此是关内出兵/行军路线替代，不是 168 份独立新地形。只有2个变体的关内 `RandomSeed` 改了；不能充当局级官方种子。`Options.ConfigBlackBoard` 在140个皆空；已知 `level_enemy_replace` 是选关后关内动作，不是 `Stage.LevelReplaceIds` 的选择条件。未套统一后缀或最后一条。需可追溯同版的选择上下文（档次/剧情/族群/DLC状态）、优先级和两组以上真实选用对照。

下列历史码只是包内显示标识，不尝试解码、不把它哈希作为本地随机数。两个窗口按原始字段已经结束，**不是当前普通局的功能缺口**。

## 仍缺证据的地图玩法

| 主题 | 原包字段 / ID | 应有表现与已证分支 | 缺的证据 | 目前玩家影响 |
|---|---|---|---|---|
| 萨卡兹 | `Details.rogue_4.Stages.*.LevelReplaceIds`；104 行，166 个关联、91 个唯一地图资源 | 原包给每个 Stage 允许的地图资源，与独立紧急关 StageId/LinkedStageId、剧情专用 BOSS 行分离。天灾年代的 `Modules.rogue_4.Disaster.DisasterData.rogue_4_disaster_1_a/b/c.FunctionDesc` 已由 era::battle_runes 驱动 `level_hidden_group_enable(calamity)` 和额外刺血量；这不等于选某资源文件。 | 未见给出基础/第1/第2地图资源的实际选路条件或权重，不能按 r1/r2 字面猜，也不能把天灾统一映射为 r1。 | 原常态/紧急/剧情关与已接的天灾符文保留；无法按官方上下文选择这些替换地图资源。 |
| 界园 | `Details.rogue_5.Stages.*.LevelReplaceIds`；64 行，92 个关联、49 个唯一地图资源 | 原包确定每个 Stage 对应 DLC1 及/或 DLC2 的备选资源；发布公告只证明内容拓展开放，不证明替换优先级或同局触发。 | 缺扩展选项/岁怒/收藏品/进场状态或版本决策与每个备选资源明确绑定；不能默认装包即用最后一项。 | 原标准关与已有路线落点保留，未选用这些替换出兵/路线资源。 |
| 黑流 | `choice_ro6_task1_3`、`choice_ro6_task2_3`：MOVE(25)；`choice_ro6_task1_4`、`choice_ro6_task2_4`：VISION(26) | 同版选择明示最近“居民”据点或应急助力；NodeTypeData 为 `134217728`、`33554432`。四行 DisplayData 只给 Type 1、FuncIconId unknown，无 NextSceneId。VISION 已在现图目标可明确时显露，真实尾钩子可触发零行动力追猎/返回。 | 缺 MOVE 是否传送、是否穿越未完成节点、如何选最近及处理同距、何种营地、行动力和沿途增减计算；GridZone.ModuleConsts 没有脚本费用规则。 | 可接受剧情和保守标记/离开，直接前往选项仍不可用，不会静默扣费或吞场景。 |
| 黑流 | `Details.rogue_6.Relics.rogue_6_relic_cargo_4 → rogue_6_bubble_07 → immediate_reward(pool_scrap_7,count=1)` | 原包 GameConst.TreasureBuffs 只列 bubble_07；对应 Item Usage 只说随机、较为稀有的自然物。全同版已装表中 pool_scrap_7 字面只出现此处。 | Scrap 模块含零件分类、具体物品、范围及回收等，无这个具名池的成员、权重、替抽条件；“较为稀有”不能用某 Rarity 或等权替代。 | 不新投不可兑现的藏果地；旧节点可通过和出层，保留未兑现记录，不伪造领过。 |
| 萨米 | `Zones.BuffDescription` 330条；`VariationData[variation_1…6,variation_shop,variation_shelter].Desc` 8条 | 迷境变体2的40条区描述与 Variant.Desc 独立明确“距离2格或以上”；实际战斗按此边界。变体3能证部署减少/再部署加快，4能证自动开技能，5能证移速下降/防御法抗重量提升，6能证生命上限和漏怪损失增加。 | 没有其余倍率、数量、折扣与概率：1缺攻/生命提升幅度和国度数量，2缺攻击降低/伤害倍率，3缺部署与再部署幅度，4缺技力倍率，5缺敌方属性幅度，6缺生命上限与漏怪增量，商店缺资金和折扣概率，避难缺每步希望数量。 | 不把现有本地旧数值当同版证据；迷境原有入口保留，不增加新猜值或禁用。 |
| 萨卡兹/界园 | `Activity.ActivityTable.SeedModeDict.{rogue_4_seedmode_1,rogue_5_seedmode_1}.OfficialSeedDataList` | 每主题六个原厂种子、主题、难度写在 Seed 字符串，原包文案说同种子基本同地图/藏品；简介说明不解锁更高难度、蚀刻章和结局勋章等。 | 原包缺编码或映射、原始 RNG 与调用顺序、按此编码的参考地图/藏品快照；当前地图入口只使用时间、模式档和事件序号盐，不解析官方码。 | 历史预设地图/奖励序列不能宣称复现；不把原码 hash 或拼接本地 seed 伪装为官服结果。 |

## 12 个历史预设的同版原始字段

| 主题 | ActivityId | 窗口（北京时间） | 排序 | 原始 Seed（包含主题、难度） |
|---|---|---|---:|---|
| rogue_4 | `rogue_4_seedmode_1` | 2025-01-09 16:00:00+08:00 至 2025-02-14 15:59:59+08:00 | 1 | `auE5I11OU67772o8E6,rogue_4,0` |
| rogue_4 | `rogue_4_seedmode_1` | 2025-01-09 16:00:00+08:00 至 2025-02-14 15:59:59+08:00 | 2 | `ui2au45II2u5O5o1AU,rogue_4,0` |
| rogue_4 | `rogue_4_seedmode_1` | 2025-01-09 16:00:00+08:00 至 2025-02-14 15:59:59+08:00 | 3 | `o40A5481iU92au082e,rogue_4,0` |
| rogue_4 | `rogue_4_seedmode_1` | 2025-01-09 16:00:00+08:00 至 2025-02-14 15:59:59+08:00 | 4 | `48UIu3ui9aAI1e0OeO,rogue_4,0` |
| rogue_4 | `rogue_4_seedmode_1` | 2025-01-09 16:00:00+08:00 至 2025-02-14 15:59:59+08:00 | 5 | `06OaaIaiAIA1aEA1U4,rogue_4,5` |
| rogue_4 | `rogue_4_seedmode_1` | 2025-01-09 16:00:00+08:00 至 2025-02-14 15:59:59+08:00 | 6 | `o98oI29a8uAEI51Ia3,rogue_4,10` |
| rogue_5 | `rogue_5_seedmode_1` | 2026-01-24 16:00:00+08:00 至 2026-03-03 15:59:59+08:00 | 1 | `24013Uu3a3u0I1a10i,rogue_5,0` |
| rogue_5 | `rogue_5_seedmode_1` | 2026-01-24 16:00:00+08:00 至 2026-03-03 15:59:59+08:00 | 2 | `aAU5eOa37a6262i71E,rogue_5,0` |
| rogue_5 | `rogue_5_seedmode_1` | 2026-01-24 16:00:00+08:00 至 2026-03-03 15:59:59+08:00 | 3 | `4502E0O0Uaao55i6a9,rogue_5,0` |
| rogue_5 | `rogue_5_seedmode_1` | 2026-01-24 16:00:00+08:00 至 2026-03-03 15:59:59+08:00 | 4 | `54a76e2A0aiia3a142,rogue_5,0` |
| rogue_5 | `rogue_5_seedmode_1` | 2026-01-24 16:00:00+08:00 至 2026-03-03 15:59:59+08:00 | 5 | `8Ei30oiauuU1u93uuu,rogue_5,5` |
| rogue_5 | `rogue_5_seedmode_1` | 2026-01-24 16:00:00+08:00 至 2026-03-03 15:59:59+08:00 | 6 | `A2ooE9ooiIU810A444,rogue_5,10` |

## 全量 `Stage → LevelId → LevelReplaceIds`（168 行、258 关联、140 个唯一候选资源）

### rogue_4

#### r1 / b 前缀（12 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro4_b_1` | 守望的河水 | `Obt/Roguelike/RO4/level_rogue4_b-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_b-1_r1` |
| `ro4_b_1_b` | 或然面纱 | `Obt/Roguelike/RO4/level_rogue4_b-1-b` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_b-1-b_r1` |
| `ro4_b_1_c` | 离歌的庭院 | `Obt/Roguelike/RO4/level_rogue4_b-1-c` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_b-1-c_r1` |
| `ro4_b_2` | 卫士不语功 | `Obt/Roguelike/RO4/level_rogue4_b-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_b-2_r1` |
| `ro4_b_2_b` | 奉献 | `Obt/Roguelike/RO4/level_rogue4_b-2-b` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_b-2-b_r1` |
| `ro4_b_2_c` | 赴敌者 | `Obt/Roguelike/RO4/level_rogue4_b-2-c` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_b-2-c_r1` |
| `ro4_b_3` | 存亡之战 | `Obt/Roguelike/RO4/level_rogue4_b-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_b-3_r1` |
| `ro4_b_3_b` | 斩首 | `Obt/Roguelike/RO4/level_rogue4_b-3-b` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_b-3-b_r1` |
| `ro4_b_3_c` | 王冠之下 | `Obt/Roguelike/RO4/level_rogue4_b-3-c` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_b-3-c_r1` |
| `ro4_b_4` | 紧急授课 | `Obt/Roguelike/RO4/level_rogue4_b-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_b-4_r1` |
| `ro4_b_5` | 朝谒 | `Obt/Roguelike/RO4/level_rogue4_b-5` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_b-5_r1` |
| `ro4_b_6` | 圣城 | `Obt/Roguelike/RO4/level_rogue4_b-6` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_b-6_r1` |

#### r1 / e 前缀（13 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro4_e_2_6` | 卡兹瀑布 | `Obt/Roguelike/RO4/level_rogue4_2-6` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-6_r1` |
| `ro4_e_3_7` | 火力小队 | `Obt/Roguelike/RO4/level_rogue4_3-7` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-7_r1` |
| `ro4_e_4_8` | 神出鬼没 | `Obt/Roguelike/RO4/level_rogue4_4-8` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-8_r1` |
| `ro4_e_4_9` | 混沌 | `Obt/Roguelike/RO4/level_rogue4_4-9` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-9_r1` |
| `ro4_e_5_8` | 建制 | `Obt/Roguelike/RO4/level_rogue4_5-8` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-8_r1` |
| `ro4_e_7_1` | 洞天福地 | `Obt/Roguelike/RO4/level_rogue4_7-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_7-1_r1` |
| `ro4_e_7_2` | “外道” | `Obt/Roguelike/RO4/level_rogue4_7-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_7-2_r1` |
| `ro4_e_t_2` | 信号灯 | `Obt/Roguelike/RO4/level_rogue4_t-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-2_r1` |
| `ro4_e_t_3` | 劫虚济实 | `Obt/Roguelike/RO4/level_rogue4_t-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-3_r1` |
| `ro4_e_t_4` | 鸭速公路 | `Obt/Roguelike/RO4/level_rogue4_t-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-4_r1` |
| `ro4_e_t_5` | 战场侧面 | `Obt/Roguelike/RO4/level_rogue4_t-5` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-5_r1` |
| `ro4_e_t_6` | 继承 | `Obt/Roguelike/RO4/level_rogue4_t-6` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-6_r1` |
| `ro4_e_t_8` | 玩具的报复 | `Obt/Roguelike/RO4/level_rogue4_t-8` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-8_r1` |

#### r1 / ev 前缀（2 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro4_ev_1` | 物权纠纷 | `Obt/Roguelike/RO4/level_rogue4_ev-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_ev-1_r1` |
| `ro4_ev_2` | 叙事要约 | `Obt/Roguelike/RO4/level_rogue4_ev-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_ev-2_r1` |

#### r1 / n 前缀（7 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro4_n_2_6` | 卡兹瀑布 | `Obt/Roguelike/RO4/level_rogue4_2-6` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-6_r1` |
| `ro4_n_3_7` | 火力小队 | `Obt/Roguelike/RO4/level_rogue4_3-7` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-7_r1` |
| `ro4_n_4_8` | 神出鬼没 | `Obt/Roguelike/RO4/level_rogue4_4-8` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-8_r1` |
| `ro4_n_4_9` | 混沌 | `Obt/Roguelike/RO4/level_rogue4_4-9` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-9_r1` |
| `ro4_n_5_8` | 建制 | `Obt/Roguelike/RO4/level_rogue4_5-8` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-8_r1` |
| `ro4_n_7_1` | 洞天福地 | `Obt/Roguelike/RO4/level_rogue4_7-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_7-1_r1` |
| `ro4_n_7_2` | “外道” | `Obt/Roguelike/RO4/level_rogue4_7-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_7-2_r1` |

#### r1 / t 前缀（8 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro4_t_1` | 失败的试胆 | `Obt/Roguelike/RO4/level_rogue4_t-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-1_r1` |
| `ro4_t_2` | 信号灯 | `Obt/Roguelike/RO4/level_rogue4_t-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-2_r1` |
| `ro4_t_3` | 劫虚济实 | `Obt/Roguelike/RO4/level_rogue4_t-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-3_r1` |
| `ro4_t_4` | 鸭速公路 | `Obt/Roguelike/RO4/level_rogue4_t-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-4_r1` |
| `ro4_t_5` | 战场侧面 | `Obt/Roguelike/RO4/level_rogue4_t-5` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-5_r1` |
| `ro4_t_6` | 继承 | `Obt/Roguelike/RO4/level_rogue4_t-6` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-6_r1` |
| `ro4_t_7` | 时光凯旋 | `Obt/Roguelike/RO4/level_rogue4_t-7` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-7_r1` |
| `ro4_t_8` | 玩具的报复 | `Obt/Roguelike/RO4/level_rogue4_t-8` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_t-8_r1` |

#### r1 + r2 / e 前缀（31 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro4_e_1_1` | 坏邻居 | `Obt/Roguelike/RO4/level_rogue4_1-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-1_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-1_r2` |
| `ro4_e_1_2` | 公害 | `Obt/Roguelike/RO4/level_rogue4_1-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-2_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-2_r2` |
| `ro4_e_1_3` | 安全检查 | `Obt/Roguelike/RO4/level_rogue4_1-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-3_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-3_r2` |
| `ro4_e_1_4` | 夺路而跳 | `Obt/Roguelike/RO4/level_rogue4_1-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-4_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-4_r2` |
| `ro4_e_2_1` | 见闻峰会 | `Obt/Roguelike/RO4/level_rogue4_2-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-1_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-1_r2` |
| `ro4_e_2_2` | 拆东补西 | `Obt/Roguelike/RO4/level_rogue4_2-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-2_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-2_r2` |
| `ro4_e_2_3` | 排风口 | `Obt/Roguelike/RO4/level_rogue4_2-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-3_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-3_r2` |
| `ro4_e_2_4` | 炉工志愿队 | `Obt/Roguelike/RO4/level_rogue4_2-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-4_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-4_r2` |
| `ro4_e_2_5` | 有序清场 | `Obt/Roguelike/RO4/level_rogue4_2-5` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-5_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-5_r2` |
| `ro4_e_3_1` | 大棋一盘 | `Obt/Roguelike/RO4/level_rogue4_3-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-1_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-1_r2` |
| `ro4_e_3_2` | 血脉之辩 | `Obt/Roguelike/RO4/level_rogue4_3-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-2_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-2_r2` |
| `ro4_e_3_3` | 遮天蔽日 | `Obt/Roguelike/RO4/level_rogue4_3-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-3_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-3_r2` |
| `ro4_e_3_4` | 劳作的清晨 | `Obt/Roguelike/RO4/level_rogue4_3-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-4_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-4_r2` |
| `ro4_e_3_5` | 溃乱魔典 | `Obt/Roguelike/RO4/level_rogue4_3-5` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-5_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-5_r2` |
| `ro4_e_3_6` | 盲盒商场 | `Obt/Roguelike/RO4/level_rogue4_3-6` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-6_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-6_r2` |
| `ro4_e_4_1` | 年代断层 | `Obt/Roguelike/RO4/level_rogue4_4-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-1_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-1_r2` |
| `ro4_e_4_2` | 朽败考察 | `Obt/Roguelike/RO4/level_rogue4_4-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-2_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-2_r2` |
| `ro4_e_4_3` | 飞越大水坑 | `Obt/Roguelike/RO4/level_rogue4_4-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-3_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-3_r2` |
| `ro4_e_4_4` | 猩红甬道 | `Obt/Roguelike/RO4/level_rogue4_4-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-4_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-4_r2` |
| `ro4_e_4_5` | 现代战争法则 | `Obt/Roguelike/RO4/level_rogue4_4-5` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-5_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-5_r2` |
| `ro4_e_4_6` | 假想对冲 | `Obt/Roguelike/RO4/level_rogue4_4-6` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-6_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-6_r2` |
| `ro4_e_4_7` | 幽灵城 | `Obt/Roguelike/RO4/level_rogue4_4-7` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-7_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-7_r2` |
| `ro4_e_5_1` | 寄人城池下 | `Obt/Roguelike/RO4/level_rogue4_5-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-1_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-1_r2` |
| `ro4_e_5_2` | 计划耕种 | `Obt/Roguelike/RO4/level_rogue4_5-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-2_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-2_r2` |
| `ro4_e_5_3` | 巫咒同盟 | `Obt/Roguelike/RO4/level_rogue4_5-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-3_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-3_r2` |
| `ro4_e_5_4` | 通道封锁 | `Obt/Roguelike/RO4/level_rogue4_5-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-4_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-4_r2` |
| `ro4_e_5_5` | 无罪净土 | `Obt/Roguelike/RO4/level_rogue4_5-5` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-5_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-5_r2` |
| `ro4_e_5_6` | 浮空城接舷战 | `Obt/Roguelike/RO4/level_rogue4_5-6` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-6_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-6_r2` |
| `ro4_e_5_7` | 残损学院 | `Obt/Roguelike/RO4/level_rogue4_5-7` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-7_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-7_r2` |
| `ro4_e_6_1` | 谋求共识 | `Obt/Roguelike/RO4/level_rogue4_6-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_6-1_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_6-1_r2` |
| `ro4_e_6_2` | 神圣的渴求 | `Obt/Roguelike/RO4/level_rogue4_6-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_6-2_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_6-2_r2` |

#### r1 + r2 / n 前缀（31 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro4_n_1_1` | 坏邻居 | `Obt/Roguelike/RO4/level_rogue4_1-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-1_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-1_r2` |
| `ro4_n_1_2` | 公害 | `Obt/Roguelike/RO4/level_rogue4_1-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-2_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-2_r2` |
| `ro4_n_1_3` | 安全检查 | `Obt/Roguelike/RO4/level_rogue4_1-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-3_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-3_r2` |
| `ro4_n_1_4` | 夺路而跳 | `Obt/Roguelike/RO4/level_rogue4_1-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-4_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_1-4_r2` |
| `ro4_n_2_1` | 见闻峰会 | `Obt/Roguelike/RO4/level_rogue4_2-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-1_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-1_r2` |
| `ro4_n_2_2` | 拆东补西 | `Obt/Roguelike/RO4/level_rogue4_2-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-2_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-2_r2` |
| `ro4_n_2_3` | 排风口 | `Obt/Roguelike/RO4/level_rogue4_2-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-3_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-3_r2` |
| `ro4_n_2_4` | 炉工志愿队 | `Obt/Roguelike/RO4/level_rogue4_2-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-4_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-4_r2` |
| `ro4_n_2_5` | 有序清场 | `Obt/Roguelike/RO4/level_rogue4_2-5` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-5_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_2-5_r2` |
| `ro4_n_3_1` | 大棋一盘 | `Obt/Roguelike/RO4/level_rogue4_3-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-1_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-1_r2` |
| `ro4_n_3_2` | 血脉之辩 | `Obt/Roguelike/RO4/level_rogue4_3-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-2_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-2_r2` |
| `ro4_n_3_3` | 遮天蔽日 | `Obt/Roguelike/RO4/level_rogue4_3-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-3_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-3_r2` |
| `ro4_n_3_4` | 劳作的清晨 | `Obt/Roguelike/RO4/level_rogue4_3-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-4_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-4_r2` |
| `ro4_n_3_5` | 溃乱魔典 | `Obt/Roguelike/RO4/level_rogue4_3-5` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-5_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-5_r2` |
| `ro4_n_3_6` | 盲盒商场 | `Obt/Roguelike/RO4/level_rogue4_3-6` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-6_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_3-6_r2` |
| `ro4_n_4_1` | 年代断层 | `Obt/Roguelike/RO4/level_rogue4_4-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-1_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-1_r2` |
| `ro4_n_4_2` | 朽败考察 | `Obt/Roguelike/RO4/level_rogue4_4-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-2_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-2_r2` |
| `ro4_n_4_3` | 飞越大水坑 | `Obt/Roguelike/RO4/level_rogue4_4-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-3_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-3_r2` |
| `ro4_n_4_4` | 猩红甬道 | `Obt/Roguelike/RO4/level_rogue4_4-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-4_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-4_r2` |
| `ro4_n_4_5` | 现代战争法则 | `Obt/Roguelike/RO4/level_rogue4_4-5` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-5_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-5_r2` |
| `ro4_n_4_6` | 假想对冲 | `Obt/Roguelike/RO4/level_rogue4_4-6` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-6_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-6_r2` |
| `ro4_n_4_7` | 幽灵城 | `Obt/Roguelike/RO4/level_rogue4_4-7` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-7_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_4-7_r2` |
| `ro4_n_5_1` | 寄人城池下 | `Obt/Roguelike/RO4/level_rogue4_5-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-1_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-1_r2` |
| `ro4_n_5_2` | 计划耕种 | `Obt/Roguelike/RO4/level_rogue4_5-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-2_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-2_r2` |
| `ro4_n_5_3` | 巫咒同盟 | `Obt/Roguelike/RO4/level_rogue4_5-3` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-3_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-3_r2` |
| `ro4_n_5_4` | 通道封锁 | `Obt/Roguelike/RO4/level_rogue4_5-4` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-4_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-4_r2` |
| `ro4_n_5_5` | 无罪净土 | `Obt/Roguelike/RO4/level_rogue4_5-5` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-5_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-5_r2` |
| `ro4_n_5_6` | 浮空城接舷战 | `Obt/Roguelike/RO4/level_rogue4_5-6` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-6_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-6_r2` |
| `ro4_n_5_7` | 残损学院 | `Obt/Roguelike/RO4/level_rogue4_5-7` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-7_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_5-7_r2` |
| `ro4_n_6_1` | 谋求共识 | `Obt/Roguelike/RO4/level_rogue4_6-1` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_6-1_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_6-1_r2` |
| `ro4_n_6_2` | 神圣的渴求 | `Obt/Roguelike/RO4/level_rogue4_6-2` | `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_6-2_r1`, `Obt/Roguelike/RO4/LevelReplacers/level_rogue4_6-2_r2` |

### rogue_5

#### dlc1 / e 前缀（13 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro5_e_1_1` | 狡鼷三窟 | `Obt/Roguelike/RO5/level_rogue5_1-1` | `Obt/Roguelike/RO5/DLC1/level_rogue5_1-1_dlc1` |
| `ro5_e_1_2` | 赶集 | `Obt/Roguelike/RO5/level_rogue5_1-2` | `Obt/Roguelike/RO5/DLC1/level_rogue5_1-2_dlc1` |
| `ro5_e_1_3` | 正经生意 | `Obt/Roguelike/RO5/level_rogue5_1-3` | `Obt/Roguelike/RO5/DLC1/level_rogue5_1-3_dlc1` |
| `ro5_e_1_4` | 老戏骨 | `Obt/Roguelike/RO5/level_rogue5_1-4` | `Obt/Roguelike/RO5/DLC1/level_rogue5_1-4_dlc1` |
| `ro5_e_2_1` | 有教无类 | `Obt/Roguelike/RO5/level_rogue5_2-1` | `Obt/Roguelike/RO5/DLC1/level_rogue5_2-1_dlc1` |
| `ro5_e_2_2` | 飞来横祸 | `Obt/Roguelike/RO5/level_rogue5_2-2` | `Obt/Roguelike/RO5/DLC1/level_rogue5_2-2_dlc1` |
| `ro5_e_2_3` | 所守者，义 | `Obt/Roguelike/RO5/level_rogue5_2-3` | `Obt/Roguelike/RO5/DLC1/level_rogue5_2-3_dlc1` |
| `ro5_e_2_4` | 明抢暗偷 | `Obt/Roguelike/RO5/level_rogue5_2-4` | `Obt/Roguelike/RO5/DLC1/level_rogue5_2-4_dlc1` |
| `ro5_e_3_1` | 啖之以利 | `Obt/Roguelike/RO5/level_rogue5_3-1` | `Obt/Roguelike/RO5/DLC1/level_rogue5_3-1_dlc1` |
| `ro5_e_3_2` | 长驱不复 | `Obt/Roguelike/RO5/level_rogue5_3-2` | `Obt/Roguelike/RO5/DLC1/level_rogue5_3-2_dlc1` |
| `ro5_e_3_3` | 背山面水 | `Obt/Roguelike/RO5/level_rogue5_3-3` | `Obt/Roguelike/RO5/DLC1/level_rogue5_3-3_dlc1` |
| `ro5_e_3_4` | 去晦 | `Obt/Roguelike/RO5/level_rogue5_3-4` | `Obt/Roguelike/RO5/DLC1/level_rogue5_3-4_dlc1` |
| `ro5_e_3_5` | 落叶归根 | `Obt/Roguelike/RO5/level_rogue5_3-5` | `Obt/Roguelike/RO5/DLC1/level_rogue5_3-5_dlc1` |

#### dlc1 / n 前缀（13 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro5_n_1_1` | 狡鼷三窟 | `Obt/Roguelike/RO5/level_rogue5_1-1` | `Obt/Roguelike/RO5/DLC1/level_rogue5_1-1_dlc1` |
| `ro5_n_1_2` | 赶集 | `Obt/Roguelike/RO5/level_rogue5_1-2` | `Obt/Roguelike/RO5/DLC1/level_rogue5_1-2_dlc1` |
| `ro5_n_1_3` | 正经生意 | `Obt/Roguelike/RO5/level_rogue5_1-3` | `Obt/Roguelike/RO5/DLC1/level_rogue5_1-3_dlc1` |
| `ro5_n_1_4` | 老戏骨 | `Obt/Roguelike/RO5/level_rogue5_1-4` | `Obt/Roguelike/RO5/DLC1/level_rogue5_1-4_dlc1` |
| `ro5_n_2_1` | 有教无类 | `Obt/Roguelike/RO5/level_rogue5_2-1` | `Obt/Roguelike/RO5/DLC1/level_rogue5_2-1_dlc1` |
| `ro5_n_2_2` | 飞来横祸 | `Obt/Roguelike/RO5/level_rogue5_2-2` | `Obt/Roguelike/RO5/DLC1/level_rogue5_2-2_dlc1` |
| `ro5_n_2_3` | 所守者，义 | `Obt/Roguelike/RO5/level_rogue5_2-3` | `Obt/Roguelike/RO5/DLC1/level_rogue5_2-3_dlc1` |
| `ro5_n_2_4` | 明抢暗偷 | `Obt/Roguelike/RO5/level_rogue5_2-4` | `Obt/Roguelike/RO5/DLC1/level_rogue5_2-4_dlc1` |
| `ro5_n_3_1` | 啖之以利 | `Obt/Roguelike/RO5/level_rogue5_3-1` | `Obt/Roguelike/RO5/DLC1/level_rogue5_3-1_dlc1` |
| `ro5_n_3_2` | 长驱不复 | `Obt/Roguelike/RO5/level_rogue5_3-2` | `Obt/Roguelike/RO5/DLC1/level_rogue5_3-2_dlc1` |
| `ro5_n_3_3` | 背山面水 | `Obt/Roguelike/RO5/level_rogue5_3-3` | `Obt/Roguelike/RO5/DLC1/level_rogue5_3-3_dlc1` |
| `ro5_n_3_4` | 去晦 | `Obt/Roguelike/RO5/level_rogue5_3-4` | `Obt/Roguelike/RO5/DLC1/level_rogue5_3-4_dlc1` |
| `ro5_n_3_5` | 落叶归根 | `Obt/Roguelike/RO5/level_rogue5_3-5` | `Obt/Roguelike/RO5/DLC1/level_rogue5_3-5_dlc1` |

#### dlc1 + dlc2 / e 前缀（14 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro5_e_4_1` | 山海必争 | `Obt/Roguelike/RO5/level_rogue5_4-1` | `Obt/Roguelike/RO5/DLC1/level_rogue5_4-1_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_4-1_dlc2` |
| `ro5_e_4_2` | 贪饵 | `Obt/Roguelike/RO5/level_rogue5_4-2` | `Obt/Roguelike/RO5/DLC1/level_rogue5_4-2_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_4-2_dlc2` |
| `ro5_e_4_3` | 识文 | `Obt/Roguelike/RO5/level_rogue5_4-3` | `Obt/Roguelike/RO5/DLC1/level_rogue5_4-3_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_4-3_dlc2` |
| `ro5_e_4_4` | 赶场戏班 | `Obt/Roguelike/RO5/level_rogue5_4-4` | `Obt/Roguelike/RO5/DLC1/level_rogue5_4-4_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_4-4_dlc2` |
| `ro5_e_4_5` | 峥嵘战功 | `Obt/Roguelike/RO5/level_rogue5_4-5` | `Obt/Roguelike/RO5/DLC1/level_rogue5_4-5_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_4-5_dlc2` |
| `ro5_e_4_6` | 暗箭难防 | `Obt/Roguelike/RO5/level_rogue5_4-6` | `Obt/Roguelike/RO5/DLC1/level_rogue5_4-6_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_4-6_dlc2` |
| `ro5_e_5_1` | 青山不语 | `Obt/Roguelike/RO5/level_rogue5_5-1` | `Obt/Roguelike/RO5/DLC1/level_rogue5_5-1_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_5-1_dlc2` |
| `ro5_e_5_2` | 离域检查 | `Obt/Roguelike/RO5/level_rogue5_5-2` | `Obt/Roguelike/RO5/DLC1/level_rogue5_5-2_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_5-2_dlc2` |
| `ro5_e_5_3` | 薄礼一份 | `Obt/Roguelike/RO5/level_rogue5_5-3` | `Obt/Roguelike/RO5/DLC1/level_rogue5_5-3_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_5-3_dlc2` |
| `ro5_e_5_4` | 往事喑哑 | `Obt/Roguelike/RO5/level_rogue5_5-4` | `Obt/Roguelike/RO5/DLC1/level_rogue5_5-4_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_5-4_dlc2` |
| `ro5_e_5_5` | 邙山镇地方志 | `Obt/Roguelike/RO5/level_rogue5_5-5` | `Obt/Roguelike/RO5/DLC1/level_rogue5_5-5_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_5-5_dlc2` |
| `ro5_e_5_6` | 不成烟火 | `Obt/Roguelike/RO5/level_rogue5_5-6` | `Obt/Roguelike/RO5/DLC1/level_rogue5_5-6_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_5-6_dlc2` |
| `ro5_e_6_1` | 炎灼 | `Obt/Roguelike/RO5/level_rogue5_6-1` | `Obt/Roguelike/RO5/DLC1/level_rogue5_6-1_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_6-1_dlc2` |
| `ro5_e_6_2` | 人镇 | `Obt/Roguelike/RO5/level_rogue5_6-2` | `Obt/Roguelike/RO5/DLC1/level_rogue5_6-2_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_6-2_dlc2` |

#### dlc1 + dlc2 / n 前缀（14 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro5_n_4_1` | 山海必争 | `Obt/Roguelike/RO5/level_rogue5_4-1` | `Obt/Roguelike/RO5/DLC1/level_rogue5_4-1_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_4-1_dlc2` |
| `ro5_n_4_2` | 贪饵 | `Obt/Roguelike/RO5/level_rogue5_4-2` | `Obt/Roguelike/RO5/DLC1/level_rogue5_4-2_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_4-2_dlc2` |
| `ro5_n_4_3` | 识文 | `Obt/Roguelike/RO5/level_rogue5_4-3` | `Obt/Roguelike/RO5/DLC1/level_rogue5_4-3_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_4-3_dlc2` |
| `ro5_n_4_4` | 赶场戏班 | `Obt/Roguelike/RO5/level_rogue5_4-4` | `Obt/Roguelike/RO5/DLC1/level_rogue5_4-4_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_4-4_dlc2` |
| `ro5_n_4_5` | 峥嵘战功 | `Obt/Roguelike/RO5/level_rogue5_4-5` | `Obt/Roguelike/RO5/DLC1/level_rogue5_4-5_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_4-5_dlc2` |
| `ro5_n_4_6` | 暗箭难防 | `Obt/Roguelike/RO5/level_rogue5_4-6` | `Obt/Roguelike/RO5/DLC1/level_rogue5_4-6_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_4-6_dlc2` |
| `ro5_n_5_1` | 青山不语 | `Obt/Roguelike/RO5/level_rogue5_5-1` | `Obt/Roguelike/RO5/DLC1/level_rogue5_5-1_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_5-1_dlc2` |
| `ro5_n_5_2` | 离域检查 | `Obt/Roguelike/RO5/level_rogue5_5-2` | `Obt/Roguelike/RO5/DLC1/level_rogue5_5-2_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_5-2_dlc2` |
| `ro5_n_5_3` | 薄礼一份 | `Obt/Roguelike/RO5/level_rogue5_5-3` | `Obt/Roguelike/RO5/DLC1/level_rogue5_5-3_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_5-3_dlc2` |
| `ro5_n_5_4` | 往事喑哑 | `Obt/Roguelike/RO5/level_rogue5_5-4` | `Obt/Roguelike/RO5/DLC1/level_rogue5_5-4_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_5-4_dlc2` |
| `ro5_n_5_5` | 邙山镇地方志 | `Obt/Roguelike/RO5/level_rogue5_5-5` | `Obt/Roguelike/RO5/DLC1/level_rogue5_5-5_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_5-5_dlc2` |
| `ro5_n_5_6` | 不成烟火 | `Obt/Roguelike/RO5/level_rogue5_5-6` | `Obt/Roguelike/RO5/DLC1/level_rogue5_5-6_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_5-6_dlc2` |
| `ro5_n_6_1` | 炎灼 | `Obt/Roguelike/RO5/level_rogue5_6-1` | `Obt/Roguelike/RO5/DLC1/level_rogue5_6-1_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_6-1_dlc2` |
| `ro5_n_6_2` | 人镇 | `Obt/Roguelike/RO5/level_rogue5_6-2` | `Obt/Roguelike/RO5/DLC1/level_rogue5_6-2_dlc1`, `Obt/Roguelike/RO5/DLC2/level_rogue5_6-2_dlc2` |

#### dlc2 / b 前缀（6 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro5_b_4` | 破岁阵祀 | `Obt/Roguelike/RO5/level_rogue5_b-4` | `Obt/Roguelike/RO5/DLC2/level_rogue5_b-4_dlc2` |
| `ro5_b_4_b` | 天数将易 | `Obt/Roguelike/RO5/level_rogue5_b-4-b` | `Obt/Roguelike/RO5/DLC2/level_rogue5_b-4-b_dlc2` |
| `ro5_b_5` | 昔字如烟 | `Obt/Roguelike/RO5/level_rogue5_b-5` | `Obt/Roguelike/RO5/DLC2/level_rogue5_b-5_dlc2` |
| `ro5_b_5_b` | 往昔难忆 | `Obt/Roguelike/RO5/level_rogue5_b-5-b` | `Obt/Roguelike/RO5/DLC2/level_rogue5_b-5-b_dlc2` |
| `ro5_b_6` | 谋岁者 | `Obt/Roguelike/RO5/level_rogue5_b-6` | `Obt/Roguelike/RO5/DLC2/level_rogue5_b-6_dlc2` |
| `ro5_b_7` | 末狩 | `Obt/Roguelike/RO5/level_rogue5_b-7` | `Obt/Roguelike/RO5/DLC2/level_rogue5_b-7_dlc2` |

#### dlc2 / e 前缀（2 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro5_e_7_1` | 越山海 | `Obt/Roguelike/RO5/level_rogue5_7-1` | `Obt/Roguelike/RO5/DLC2/level_rogue5_7-1_dlc2` |
| `ro5_e_7_2` | 借力打力 | `Obt/Roguelike/RO5/level_rogue5_7-2` | `Obt/Roguelike/RO5/DLC2/level_rogue5_7-2_dlc2` |

#### dlc2 / n 前缀（2 行）

| Stage.Id | 关卡名 | 默认 LevelId | 有序 LevelReplaceIds |
|---|---|---|---|
| `ro5_n_7_1` | 越山海 | `Obt/Roguelike/RO5/level_rogue5_7-1` | `Obt/Roguelike/RO5/DLC2/level_rogue5_7-1_dlc2` |
| `ro5_n_7_2` | 借力打力 | `Obt/Roguelike/RO5/level_rogue5_7-2` | `Obt/Roguelike/RO5/DLC2/level_rogue5_7-2_dlc2` |


## 七、离线核对

使用真实 e79 原包和内存中的独立状态，8 个一次性回归均通过：古堡 117/124 条谓词识别及银行最高余额；古堡生产跨层带有“新层金变0”效果时仍取离层前真实金币7，并验证付费及图鉴姿态；萨米/萨卡兹具名终战漏怪只在该结局成功后解锁；30个月队解析到真实原生目标；两历史窗口的头尾、错误模式/过期及无活动开局走正式入口；D9/D14 投影的阈值、唯一性、阵营及原生数值；黑流成层前不耗、成层后按1/2/3实加且不重复；界园44个真实 CopperData 含别名都在普通投掷入口排除。离线 `cargo check --offline --locked -p dtnext-bin`（完整生产依赖图）通过。探针源码未保留。此处没有同版客户端实战、动画、伤害屏显、真正历史种子复刻、未采集 `detailStr` 字段或实档兼容的实机验收。
