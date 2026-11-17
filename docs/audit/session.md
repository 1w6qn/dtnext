# session 族审计（58 路由）

> `/social` 最新进展见 [2026-11-17 缺口实施报告](social-gaps-2026-11-17.md)：已补昨日信用、助战事实、迟到补记、跨玩家投递、关系资料与 TEAM_QUEST 公开排序，并验证日界、真实 WAL 和检查点。新增分支原生复验被客户端登录故障阻塞，部分活动／模式仍缺。前轮 13 条原生请求及契约复核见 [2026-11-16 报告](social-2026-11-16.md)。下方逐项内容及计数是历史静态审计，不覆盖两份报告的新结果。

> `/setting`、`/story` 的 2026-11-16 原生调用和恢复复核见[联合报告](setting-survey-story-2026-11-16.md)。省电 wire 保持 0/1；finishStory 现按内容包发教学完成奖并推进引导，不再恒空奖励。下文其它历史统计口径保留。

- 范围：`roster.md` 家族 session（user 23、social 13、mail 5+1、invite 4、businessCard 2、auth/account/online/setting/story/captcha 各 1-4），共 58 条。
- 方法：原静态审计逐条对 `contracts/endpoints.json` + `crates/dtnext-net/src/server.rs` handler + rules/shard 实现 + 2.7.71 客户端反编译 wire 类 + 内容包实测数据。2026-11-16 的邮件两域追加 PC 2.7.91 原生契约、隔离请求、真实客户端与冷恢复验证，见[邮件](mail-2026-11-16.md)和[收藏](mailCollection-2026-11-16.md)报告。判据优先级：内容包数据、客户端契约与实测抓包；参考实现只作线索。
- 档位：OK=可直接用；WEAK=可用但语义/校验不足，单账号开发可接受；DEV=与官方或客户端契约不符，会功能缺失/错乱；BUG=崩溃/必然错误；MISSING=无实际实现。未跑真机=标"未验证"。

## 结论先行

下表保留原静态审计的历史分类计数，不随逐域复核重算；邮件两域当前均已完成，具体修复、证据及未证实行为见专题报告与下方 #42–47。

| 族 | 路由数 | OK | WEAK | DEV | MISSING | 一句话结论 |
|---|---|---|---|---|---|---|
| user | 23 | 12 | 11 | 0 | 0 | 登录/游客/短信/物品/头像/兑换/签到可用；改密改绑与实名仍为宽松桩；改名卡校验/月卡订阅已修（第一百零五切片）；buyAp 数据驱动已修（第一百一十三切片）；HGSDK 登录/游客/短信回执形状对齐客户端（第一百七十一切片） |
| auth+account | 5 | 3 | 2 | 0 | 0 | server_time 双路由、login/syncData 对齐；syncStatus/PushMessage 待细验 |
| social | 13 | 8 | 5 | 0 | 0 | 关系增删/星标/冷却/徽章可用；getFriendAndRequestSendList wire / getFriendList alias（第一百一十二切片）、好友上限 115 / 每日申请 100 / 星标 5 / 助战 3 槽稀有度（第一百一十五切片）已修；FriendData 字段仍缺 |
| mail+mailCollection | 6 | 5 | 0 | 1 | 0 | 历史计数；2026-11-16 两域 6/6 完成复核，已修原子领奖、日期、问卷分流、未读删除与玩家收藏账本；官方精确解锁时机仍未证实，见专题报告 |
| invite | 4 | 0 | 2 | 0 | 2 | send/process 无跨玩家投递语义（MISSING），列表永不出现 |
| businessCard/setting/story/captcha/online | 7 | 4 | 3 | 0 | 0 | 名片编辑、低功耗、剧情完成可用；名片查询缺字段、验证码/在线心跳为固定值 |
| **合计** | **58** | **32** | **23** | **1** | **2** | 无 BUG 级崩溃；问题集中在宽松桩 + 未落存档 + 跨玩家语义缺失 |

TOP10 修复优先级（路径 + 一句修法）：

1. `/invite/sendInvite`、`/invite/processInvite`（MISSING）：把邀请写入目标账号 `invite[type][id].inviteList` 并推 delta；process 需校验 fromUid/fromIdx 后回写发起方。
2. ~~`/social/getFriendAndRequestSendList`（DEV）~~ **已修（第一百一十二切片）**：响应改为 `{friendsList:[{uid,friendAlias}],requestSendIdList:[uid]}`，envelope 改 plain、请求体清空；客户端 `GetFriendAndRequestSendListResponse` 不继承 `PlayerDeltaResponse`。
3. ~~`/mailCollection/getList`（DEV）~~ **已修（2026-11-16）**：保留正确 wire 键 `collections`/`extra`；改为当前玩家的隐藏收藏账本加已读／已领邮件历史，删除及重启后保留，成功读领时原子写入并推送。官方精确触发时机未证实，见[报告](mailCollection-2026-11-16.md)。
4. `/user/checkIn` 月卡订阅奖励恒空（DEV）：`crates/dtnext-rules/src/checkin.rs:140` 的 `entry.list("Value")` 改为 `entry.list("Items")`（内容包 `MonthlySubItem` 条目类 `clz_Torappu_MonthlyDailyBonusGroup` 只有 `Items` 无 `Value`）。
5. `/user/useRenameCard`（DEV）：返回真实 `evaluate_nick_name` 结果，非 0 时不消耗改名卡（现不管昵称如何都返回 0）。
6. ~~`/social/getFriendList`（WEAK）~~ **已修（第一百一十二切片）**：`friendAlias` 按请求 `idList` 顺序逐项取、与 `friends` 同序同长；`FriendData` 仍缺 infoShareVisited/clueSendToMe/clueReceiveFromMe/secretarySkinSp/team 等字段（WEAK 保留）。
7. ~~`/user/buyAp`（WEAK）~~ **已修（第一百一十三切片）**：PRTS 理智页核实为最多恢复至 999 点、若溢出则无法使用，且无每日次数限制 → 改由 `BuyApTimeNoLimitFlag`/`ApBuyThreshold` 数据驱动。
8. `/social/receiveSocialPoint`（WEAK）：`reward` 恒空 `[]`（`dtnext-shard/src/lib.rs:18958`），且 `social.yesterdayReward` 无计算来源，信用经济闭环缺失。
9. ~~`/social/setAssistCharList`（WEAK）~~ **已修（第一百一十五切片）**：可设置槽位 = `FriendAssistRarityLimit` 长度 = **3**（不是 9；9 是助战选择界面展示的提供者数），逐槽稀有度上限运行期读包 `[4,-1,-1]`，重复/未知实例 400。
10. `/user/checkIn` 时间窗（风险）：内容包签到组只到 2026-12（signin100 覆盖 2026-12-01 04:00 ~ 2027-01-01 04:00），2027 起 `current_group` 返回 None → 签到静默不发奖。

## 路由判定表（58/58）

| # | 路由 | 档位 | 事实与证据 |
|---|---|---|---|
| 1 | /user/auth | OK | `server.rs:112` 回 `{uid,isAuthenticate,isMinor,needAuthenticate,isLatestUserAgreement,...}`；客户端 HGSDK `AuthResponse` 为其子集，多余字段忽略 |
| 2 | /user/authenticateUserIdentity | WEAK | `server.rs:126` 固定 `{result:0,message:"OK",isMinor:false}`，不校验实名信息 |
| 3 | /user/bindNickName | WEAK | `user_profile.rs:50-66` 自造规则（长度>16→1、特殊字符→2、5 个敏感词→3），与官方 evaluateNickName 同码位但词表/SNS 规则不全 |
| 4 | /user/buyAp | OK | `user_profile.rs:186-243`：`BuyApTimeNoLimitFlag=true` ⇒ 不限次数（旧包 false 回退每日 10 次）；`ap+OneDiamondAp > ApBuyThreshold(999)` ⇒ result:1 空增量不扣石；扣 `ApBuyCost=1` 源石发 `OneDiamondAp=135`（可超 maxAp）；源石不足 400（第一百一十三切片已修） |
| 5 | /user/changeAvatar | OK | `user_profile.rs:84-117` 用 `display_meta_table.PlayerAvatarData.AvatarList`（实测 201 条，含 `avatar_ass_01`/AvatarType=1）校验 AvatarId；客户端只发 `ASSISTANT+NONE` 且 id 均来自该表 → 不误杀；初始 `status.avatar` 的 `{secretary}#1` 不参与校验 |
| 6 | /user/changePassword | WEAK | `server.rs:137` 先格式校验（`state.rs:5723 user_password_ok`：8-16 位、字母+数字、仅字母数字与 `!@#$%^&*`）后固定回 token；不校验旧密码 |
| 7 | /user/changePhone | WEAK | `server.rs:148` 只校验新手机格式（≥6 位数字，state.rs:5740），不校验旧手机/密码/验证码 |
| 8 | /user/changePhoneCheck | OK | `server.rs:162` 回 `{result:0,errMsg:""}`；客户端 `ChangePhoneCheckRequest` 只发 `token`（`HGSDK.cs:3215-3233`）、`ChangePhoneCheckResponse` 只读 `result/errMsg`，单账号恒已登录 ⇒ 无待校验项（第一百七十一切片） |
| 9 | /user/changeResume | WEAK | `user_profile.rs:120-123` 直接写 `status.resume`，无长度/字符校验 |
| 10 | /user/changeSecretary | WEAK | `user_profile.rs:69-81` 只查 `troop.chars[inst].charId` 存在，写 `status.secretary/secretarySkinId`；不校验皮肤归属/是否拥有 |
| 11 | /user/checkIdCard | WEAK | `server.rs:126` 固定 result0/isMinor=false，不校验 18 位身份证 |
| 12 | /user/checkIn | WEAK | 签到发奖可用（`checkin.rs`，4h 日界，组切换重置）；月卡订阅奖励按 `MonthlySubItem` 当前档位发放（第一百零五切片修，见「内容包实测」）；2027 起无活跃组 |
| 13 | /user/exchangeDiamondShard | OK | `user_profile.rs:219-239`：count≤0→400、余额不足→result、`DiamondToShdRate=180`（实测内容包一致） |
| 14 | /user/login | OK | `server.rs:119` 现走 `user_sdk_login_body:5730`（HGSDK 形状 `result/uid/role/token/isAuthenticate/isMinor/needAuthenticate/isLatestUserAgreement`），空账号→4、空密码→1；旧 `/account/login` 仍走 `login_body`（`Torappu/LoginResponse` 形状）——两者客户端类不同，第一百七十一切片分开（原实现复用 account 形状，token 字段客户端读不到） |
| 15 | /user/loginBySmsCode | WEAK | `server.rs:130` 不校验 smsCode；account 空→result1，否则 result0+uid/token/...（字段与 HGSDK 类兼容） |
| 16 | /user/receiveTeamCollectionReward | OK | `checkin.rs` team_collection_reward：`handbook_info_table.TeamMissionList`（实测 13 条，reward10_1 glasgow/FavorPoint=200/furni...）校验信赖合计后发奖；响应 items+delta |
| 17 | /user/register | WEAK | `server.rs:160` 密码规则 OK（错→result5+中文 errMsg）；单账号模式全部注册归一到同一 uid（AuthMode::Single），多账号不可用（dev 预期） |
| 18 | /user/sendSmsCode | OK | `server.rs:132` 回 `{result:0,msg:"OK",code:""}`；客户端 `HGSDK/UserSendSmsCodeResponse.cs` 的 `result/code/captcha` 中 `code` 已补、`captcha` 可空（newtonsoft 缺省）；请求体 `account/type/captcha` 已进契约（第一百七十一切片） |
| 19 | /user/updateAgreement | WEAK | `server.rs:126` 固定 result0，不落存档（客户端下一次仍会提示协议） |
| 20 | /user/useItem | OK | `item.rs:132-191`：类型/余额校验、礼包 `ItemPackInfos.Content` 展开、AP_SUPPLY→`ApSupplies.ap`、消耗走 consumable/inventory；响应 items（GrantedItem {type,id,count}）+delta，客户端 `UseItemResponse.items` 为 `List<ItemGet>` 兼容 |
| 21 | /user/useItems | OK | `item.rs:281+` 先 `check_use_item` 全量预检再逐项执行（state.rs:1840 起 handler）；请求 Item{instId:int,itemId,cnt} 解析兼容 int/string |
| 22 | /user/useRenameCard | OK | `user_profile.rs`：先物品类型白名单（`RENAMING_CARD`/`_2`）→ `evaluate_nick_name`，非 0 直接回 `result` 且不写任何状态（不扣卡/不改名）；通过后才扣 1 张并写 `status.nickName`（第一百零五切片已修） |
| 23 | /user/v1/guestLogin | OK | `server.rs:174` → `user_guest_login_body:5717`：`{result:0,message:"",uid,role:1,token,issueAt,expiresIn,isLatestUserAgreement:true,captchaTips:""}`，token 可直接过 `/user/auth`；参考实现回 result3 是桩，官方游客入口可用（第一百七十一切片） |
| 24 | /auth/general/v1/server_time | OK | auth 时间路径带 type=A，/general/v1/server_time 不带 type；2026-11-16 复核无需鉴权、Unix 秒请求时间窗口、7 分区只读及原生客户端 GET，通过，见 [报告](general-2026-11-16.md) |
| 25 | /account/login | OK | `server.rs:101` 与 /user/login 共用 login_body，客户端两处共用 `Torappu/LoginResponse` |
| 26 | /account/syncData | OK | `dtnext-shard/src/lib.rs:16300`：`{result:0,ts,user:<全量存档>,playerDataDelta:{modified/{},deleted/{}}}`，支持 accept_gzip 缓存与 `set_push_flags_status` |
| 27 | /account/syncPushMessage | WEAK | `lib.rs:16482` 实现未细读（本次时限）；客户端 pushMessage 语义为玩家消息列表，需确认是否恒空且兼容 |
| 28 | /account/syncStatus | WEAK | `lib.rs:16473` 走增量 delta（取 `take_delta_part`）；官方 syncStatus 还带 pushMessage/active 状态，待细验 |
| 29 | /social/deleteFriend | OK | dtnext-social `delete_friend` 双向删；响应 delta only 与契约一致 |
| 30 | /social/getFriendAndRequestSendList | OK | `server.rs:1236-1259` 按客户端类输出 `friendsList:[{uid,friendAlias}]` + `requestSendIdList`（我发出且未处理的申请，已好友/已处理排除），envelope=plain、无 `playerDataDelta`；`type-map.json` 本就如此声明（第一百一十二切片已修） |
| 31 | /social/getFriendList | WEAK | `server.rs:1204-1235`：`friendAlias` 已按请求 `idList` 顺序逐项取、非好友位回空串，`resultIdList` 回显 `idList`（分页/子集不再错位，第一百一十二切片已修）；`FriendData` 仍缺 infoShareVisited/clueSendToMe/clueReceiveFromMe/secretarySkinSp/team 等字段 |
| 32 | /social/getFriendRequestList | WEAK | `server.rs:1254` 回 requestList+resultIdList；2.7.71 无同名 Response 类（仅 Request+ServiceCode），wire 无法证伪，待真机 |
| 33 | /social/getSortListInfo | WEAK | `server.rs:1412`：type0 在 `social.players`（只在 social 写操作时懒创建，见 dtnext-social/src/lib.rs:97）里精确匹配昵称，只回 {uid,level}；好友/申请两型回全 profile 按 sortKeyList 裁剪，可能缺 lastOnlineTime |
| 34 | /social/processFriendRequest | OK | 删收件箱条目、action==1 双向加好友、返回 friendNum，与契约 friendNum+delta 一致；任一方好友数达 115 时拒绝接受（申请保留、删好友后可再接受） |
| 35 | /social/receiveSocialPoint | WEAK | `social_ops.rs` 读 `social.yesterdayReward{canReceive,assistAmount,comfortAmount}` 累加 `status.socialPoint`；但昨日奖励无任何计算通道（无跨玩家助战/会客室产出），`reward` 恒 `[]`（`lib.rs:18958`），客户端无奖励展示 |
| 36 | /social/searchPlayer | WEAK | 仅 exact `nickName+nickNumber`、池=SocialStore 出现过的账号（`server.rs:1434`/`2530`），无模糊/分页；friendStatusList 语义未验证 |
| 37 | /social/sendFriendRequest | OK | 冷却 `RequestSameFriendCd=14400`（严格 `<`，恰满放行）+ `FriendAddUidLimit=100` 每日不同目标上限（按 `request_log` 当日 04:00 日界计数，同目标当天重复不占额）+ 已好友/已有未处理申请；好友数上限在接受时校验（沿用官方语义，发送不拦对方满） |
| 38 | /social/setAssistCharList | OK | `social_ops.rs:44-100`：槽位数 = `gamedata_const.FriendAssistRarityLimit` 长度 = 3（缺包回退 `[4,-1,-1]`）、逐槽稀有度上限（槽 0 至 TIER_5）、重复实例、未知实例四类校验；客户端 `FriendAssistState.cs:99-138` 同口径本地拦截 |
| 39 | /social/setCardShowMedal | OK | `social_ops.rs`：type∈EMPTY/CUSTOM/TEMPLATE，TEMPLATE 用 `medal_table` 展开并过滤已有；delta only |
| 40 | /social/setFriendAlias | OK | 非好友静默不写；delta only |
| 41 | /social/setStarFriendList | OK | 覆盖式/仅好友/去重/截断 5（`MaxStarFriendNum=5` 一致）；result+newIdList+delta |
| 42 | /mail/getMetaInfoList | OK（2026-11-16 复核） | 修正 `createTime` 字段并兼容旧数据；保留字符串问卷 ID，原生解码日期为 2026 年。两域 77 项边界与 17 个原生流程通过，见[报告](mail-2026-11-16.md) |
| 43 | /mail/listMailBox | OK（2026-11-16 复核） | 三组 ID 严格按个人／系统／问卷类别匹配；普通 `mailList` 与独立 `surveyMailList` 原生解码通过；契约已更新，见[报告](mail-2026-11-16.md) |
| 44 | /mail/receiveAllMail | OK（2026-11-16 复核） | 状态副本上完整发奖，奖励／邮箱／收藏同事务持久化；无效混合批次不部分发奖，同一邮件并发单领／批领只发一次，见[报告](mail-2026-11-16.md) |
| 45 | /mail/receiveMail | OK（2026-11-16 复核） | 修复失败后前置附件仍到账的缺陷；原子提交及旧 OP88 重放兼容，角色附件保留原生 `charGet:GachaResult`；冷恢复及重复领取通过，见[报告](mail-2026-11-16.md) |
| 46 | /mail/removeAllReceivedMail | OK（2026-11-16 复核） | 只删请求命中的已读／已领邮件，保护未读空信和未领附件；删除前保留收藏历史，类型隔离及原生流程通过，见[报告](mail-2026-11-16.md) |
| 47 | /mailCollection/getList | OK（2026-11-16 复核） | 当前 UID 的 `dnExt.mailCollection.collections` 合并旧已读／已领历史；不再目录全解锁，不过滤目录外已拥有 ID，删除和重启后保留，空历史回空。官方精确解锁时机未证实，见[报告](mailCollection-2026-11-16.md) |
| 48 | /invite/processInvite | MISSING | `lib.rs:6409` 只从自己的 inviteList 删除 (fromUid,fromIdx) 条目；无跨玩家邀请、无 item/奖励结算（契约 delta only） |
| 49 | /invite/refreshInviteList | WEAK | `server.rs:3065` 只回 delta；客户端 `CommonInvitedRefreshHandler` 响应类型正是 `PlayerEmptyDeltaResponse`（wire OK），但邀请列表须由某处 playerDataDelta 写入，本项目从不写 → 列表永远空 |
| 50 | /invite/sendInvite | MISSING | `server.rs:3076` 固定 `invite_send_body(0,delta)`，不投递目标、不写目标 inviteList，跨玩家邀请功能不存在 |
| 51 | /invite/switchInviteAccept | WEAK | `lib.rs:6374` 写 `invite[type][id].closeAccept=(operate==0)`，但入口列表不存在，实际不可达 |
| 52 | /businessCard/editNameCard | OK | 2026-11-16 实机修复复核：原生1/2/4/8组合mask、皮肤拥有权、可移除组件唯一性／数量、模板范围、misc布尔兼容、原子校验及幂等任务事件；原生读回和重启恢复通过，见 [报告](businessCard-2026-11-16.md) |
| 53 | /businessCard/getOtherPlayerNameCard | OK（2026-11-16 复核） | 详情查询拒绝未知UID、恢复已有冷存档／WAL；补模板映射及secretarySkinSp，助战好感度按原生int投影；真实客户端响应完整解码、冷启动及只读检查通过，见 [报告](businessCard-2026-11-16.md)；上方分类汇总保留原静态审计计数 |
| 54 | /setting/perf/setLowPower | OK | 2026-11-16：校验 0..1、原生 bool 模型、省电开关／重复及 WAL 恢复通过；类型映射已补齐，见联合报告。 |
| 55 | /story/finishStory | OK | 2026-11-16：内容包资格、CompletedRewards、flags 和单调引导进度；三条教学奖励、重复、原生模型及新旧 WAL 对拍通过，见联合报告。 |
| 56 | /captcha/v1/register | WEAK | `server.rs:111` 固定 `{"status":0,"msg":"OK"}`；客户端 HGSDK captcha 流程期望字段未在类名中定位到（未验证） |
| 57 | /online/v1/loginout | OK | `server.rs:2309` 固定 `{"result":0}`，客户端 `LoginoutResponse{result}` 一致 |
| 58 | /online/v1/ping | WEAK | `server.rs:2306` 固定 `{alertTime:600,interval:120,message:"OK",result:0,timeLeft:-1}`；客户端 `PingResponse{result,interval,message}` 子集兼容，但契约 auth=true，若 SDK 登录前 ping 会 401（风险） |

## 关键证据汇总

### 内容包实测（探针，2026-11-09 跑，数据版本 79.0.0）

- `gamedata_const`：`BaseMaxFriendNum=115`、`FriendAddUidLimit=100`、`MaxStarFriendNum=5`、`RequestSameFriendCd=14400`、`MaxSquadAssistDisplayNum=9`、`CreditLimit=300`、`UseAssistSocialPt=30`、`ApBuyCost=1`、`ApBuyThreshold=999`、`BuyApTimeNoLimitFlag=true`、`OneDiamondAp=135`、`DiamondToShdRate=180`、`MaxPlayerLevel=120`。
  → 第一百一十五切片后：`BaseMaxFriendNum=115`（接受时校验双方）、`FriendAddUidLimit=100`（每日不同目标）、`MaxStarFriendNum=5`、`RequestSameFriendCd=14400`、`FriendAssistRarityLimit=[4,-1,-1]`（=3 个可设置助战槽位）均已消费（仍为硬编码常量 + 缺包回退，见「对 Rust 设计的启示」第 4 条）；`MaxSquadAssistDisplayNum=9` 是界面展示提供者数而非槽位；**信用上限 300 仍未实现**。
- `checkin_table`：Groups 48 个（signin53..signin100，2023-01~2026-12），每组 `Items` 28-31 条（例 signin100 十二月 start=1796068800 end=1798747199 items=31，item0 `{4001,type4,count2000}`）；`CurrentMonthlySubId="mCard_1"`；`MonthlySubItem[mCard_1]` 类 `clz_Torappu_MonthlyDailyBonusGroup`，字段只有 `{GroupId,StartTime,EndTime,Items,ImgId,BackId}`，**没有 `Value` 字段**（第一百零五切片已修：该值类型是 `dict<string, list<...>>`，索引 offset 指向值向量起点，改用 `Package::record_list` 读取后按 `StartTime/EndTime` 选档发 `Items`）。签到组只到 2026-12，2027 起 `current_group` 静默返回 None（风险）。
- `display_meta_table`：`NameCardV2Data.SkinData=36 / Removable=5 / Fixed=5`（business_card 数据源齐全）；`MailArchiveInfoDict=92`；`PlayerAvatarData.AvatarList=201`（首条 `avatar_ass_01` AvatarType=1=ASSISTANT，DefaultAvatarId=`avatar_def_01`）。
- `handbook_info_table.TeamMissionList=13`，例 `reward10_1 {PowerId:"glasgow",FavorPoint:200,Item:(furni_team001_victoria_graffiti_01,15,1)}`。

### 客户端 wire 事实（2.7.71 反编译）

- 全局序列化：`Torappu/PlayerDataRequestHandler.cs` 静态构造注册 `BoolToIntJsonConverter`/`DateTimeJsonConverter` 等 → bool 收 0/1、DateTime 收 int64 时间戳（我们的 hasItem 0/1、createAt/expireAt/receiveAt 秒级兼容；receiveAt=-1 → 1969 但 UI 用 state 判定）。
- 邮件：`MailMetaInfo{mailId long,surveyMailId,state MailState(NotRecieve=0/Recieved=1),createTime DateTime,hasItem bool,type MailFromInfo}`；`GetMetaInfoListResponse{result}`（无 delta）；`ListMailBoxResponse.MailItem.state` 是 **int**（不是枚举）。
- 社交：`FriendDataWithNameCard : FriendData : FriendCommonData`（字段见 `Torappu/FriendDataWithNameCard.cs` 等）；`GetFriendAndRequestSendListResponse{friendsList,requestSendIdList}`；`GetSortListInfoResponse{result:List<FriendSortViewModel{uid,level,infoShare,infoShareVisited,recentVisited,lastOnlineTime,activity}>,starFriendList}`。
- 邀请：`CommonInvitedRefreshHandler` 的响应类型是 `PlayerEmptyDeltaResponse`（refresh 只发 delta 正确）；`InviteResponse/InvitedSettingResponse/ProcessInviteResponse` 均为 `PlayerDeltaResponse+result:int`（send/switch/process 我们分别回 result0/0/0+delta，对齐）。
- 签到：`CheckInResponse : PlayerDeltaResponse {signInRewards:ItemModel[], subscriptionRewards:ItemModel[]}`，`ItemModel{type,id,charGet,count}`；我们 granted item 只有 type/id/count（charGet=null，非干员奖励可接受）。
- 信用：`ReceiveSocialPointResponse : PlayerDeltaResponse {reward:List<RewardItemModel>}`；`BuildingFloatMeetingState.cs` 结算回调只做特效清理，reward 恒空可玩但无奖励展示。
- 头像：`PlayerAvatarSelectState.cs:216-222` 发 `{type: ASSISTANT|NONE, id: 条目 avatarId}`，助手头像 id 也是 `AvatarList` 内的 `avatar_ass_01` → 我们"所有 type 都查表"不会误杀。

### 代码语义要点

- `crates/dtnext-social/src/lib.rs`：好友关系/申请/冷却/星标/别名/徽章状态均在 `SocialState.players`；第一百一十五切片补 `BASE_MAX_FRIENDS=115`（接受时双方校验）、`FRIEND_ADD_UID_LIMIT=100`（按 `request_log` 当日 04:00 日界计不同目标）、星标上限参数化；`friend_status` 仍未区分"对方已申请我"（只有 2=好友/1=我已申请/0=其它）。
- `crates/dtnext-mail/src/lib.rs`：首次访问按配置生成种子邮件，无种子时为空；元信息包含已领／过期邮件，普通领取跳过已领与过期。2026-11-16 已修三类 ID 分流、问卷独立投影、未读空信保护与原子提交；客户端兼容和当前实现边界已验证，未将未实测的官方规则宣称为一致，见[报告](mail-2026-11-16.md)。
- `crates/dtnext-shard/src/lib.rs`：`sync_data_response:16300` 全量 user+空 delta+缓存；`check_in_response:17714`/`team_collection_reward_response:17738`/`finish_story_response:17841` 均 items+delta；`invite_switch_accept:6374`/`invite_process:6409` 回 result0+delta；`receive_social_point_response:18952` reward 固定 `[]`。
- `crates/dtnext-rules/src/item.rs`：use_item/useItems 先算产出再扣（配置缺失 fail-closed）、礼包/AP_SUPPLY/consumable/inventory 分派、`grant_ap` 补自然恢复后可超上限；batch 先全量 check 再执行。AP_SUPPLY 只把理智折算写进 delta（`AP_GAMEPLAY`），不再把它塞进响应 `items` —— 参考 `inventory.resolveUseItemRewards` 的 items 只含礼包产出。


## 族内补充证据（写文档时逐条核对过）

### user / auth / account

- 登录链路：`/account/login` 走 `login_body`（state.rs:66，`Torappu.LoginResponse` 形状 `{result,uid,secret,serviceLicenseVersion,majorVersion}`）；`/user/login` 走 `user_sdk_login_body`（server.rs:5730，`HGSDK.LoginResponse` 形状 `result/uid/role/token/...`，空账号 result4、空密码 result1）。Single 模式下 `login_body` 对空 token 也返回固定 uid（参考 `getUidByToken` 单例恒返回 singleUid），Dev 模式仍严格校验 token。
- `/user/auth` 响应为 `user_auth_body`（state.rs:5690），比客户端 `AuthResponse` 多 `isGuest/isLatestUserAgreement` 等字段，Newtonsoft 忽略未知字段 → 兼容。
- SMS 注册/登录：`user_sms_login_body`（server.rs:5745）account 空回 `{result:1}`，否则 result0 + uid/role/token/isAuthenticate/isMinor/needAuthenticate/isLatestUserAgreement/issuedAt/expiresIn（客户端该两字段是 long 秒）；`user_register_body`（:5756）补 role/issuedAt/expiresIn/errMsg；`sendSmsCode` 回 `{result:0,msg,code:""}`；均不校验短信码（dev 预期）。
- 改密/改绑：`user_change_token_body`（server.rs:5764）回 `{result:0,token:secret,errMsg:""}`；格式失败分别回 `{result:1,code:"PASSWORD_FORMAT_INVALID",errMsg:"密码格式错误"}` / `{result:8,code:"PHONE_FORMAT_INVALID",errMsg:"手机号格式错误"}`。客户端请求体是 `token/newPassword/phoneCode` 与 `token/phoneCode/newPhone/newPhoneCode`（无 oldPassword），契约已按此改。
- 昵称：`evaluate_nick_name`（user_profile.rs:50-66）空或 >16→1、特殊字符 `~!@#$%^&*()_+{}|:"<>?[]\;',./`→2、5 个敏感词→3；改名卡流程先校验昵称（非 0 直接回 result、不扣卡、不改名），通过后才扣卡绑名，且只接受 `RENAMING_CARD`/`_2`（第一百零五切片已修）。
- 理智：`grant_ap`（item.rs:298-310）先按 `lastApAddTime` 每 360s 恢复 1 点且不超 `maxAp`，再叠加购买/补给量（可超上限）；`buy_ap` 按 `ApBuyThreshold=999` 拒绝溢出、`BuyApTimeNoLimitFlag=true` 时不限次数（第一百一十三切片已修）。
- 头像：`avatar_known`（user_profile.rs:102-117）读 `display_meta_table.PlayerAvatarData.AvatarList[].AvatarId`；实测 201 条，第一条 `avatar_ass_01`（AvatarType=1 助理干员），其余 `avatar_special_*`/`avatar_def_*`；客户端 `PlayerAvatarSelectState.OnClickSendNewAvatar` 里 `query` 来自条目数据，`isAssistant=query.type==ASSISTANT`，id=条目的 avatarId → 合法请求必命中表，不会误杀。
- 签到：`check_in`（checkin.rs:162-）用 `checkInRefreshDay` 记日、首次只记不推进、`+4h` 日界；`canCheckIn` 与 `checkInRewardIndex` 由月组切换重置（:171-178）。

### mail / mailCollection

- `MailItem` JSON 形状（dtnext-mail/src/lib.rs）：`{mailId,type,uid,items[{type,id,count}],from,subject,content,createAt,expireAt,receiveAt,state,style{route,banner},collectionId}`；`MailMetaInfo{mailId,surveyMailId,state,createTime,hasItem,type}`。客户端 `MailMetaInfo.createTime` 是 DateTime、`state` 是 MailState 枚举（0/1），`ListMailBoxResponse.MailItem.state` 是 int，我们统一整数兼容。
- 种子与存储（第一百六十九/一百七十切片后）：种子模板在启动时由 `mail_seed_file` 一次性导入配置库 `mail/seed.json`（分片从 `config: Arc<Store>` 读 `dtnext_mail::load_seed_bytes`）；分片首次访问邮箱时写入 aux 行 `mail:<uid>`（`crates/dtnext-shard/src/lib.rs` `mail_ensure_row`），aux 写用 `Store::aux_set_durable`（Immediate fsync，kill -9 不丢行）；配置库无 seed 行时邮箱空（`configs/` 在当前 checkout 不存在，配置由运行侧注入）——dev 可接受，正式需配欢迎邮件模板。旧 `data/mails.json` 只在启动时一次性导入（`import_legacy_mail` + `mail:imported` 标记）。
- 过期：`DEFAULT_EXPIRE_SECS=30 天`；`expireAt` 优先于 `expireDays`；`meta_list` 仍返回过期邮件（客户端按 expireAt 过滤），`receive` 拒绝领取。
- 收藏（2026-11-16 更新）：`mail_collection_snapshot(uid)` 合并当前玩家隐藏账本和已读／已领邮件历史；成功读领与发奖／邮箱原子提交，删除不丢收藏。wire 键 `collections/extra` 保持原生映射，`extra` 仍空；目录不代表拥有权，也不用于过滤已拥有 ID。官方精确解锁时机未证实，见[报告](mailCollection-2026-11-16.md)。

### invite / businessCard / social 流

- 邀请 UI：`CommonInvitedRefreshHandler : SortInfoHandler<InvitedRefreshRequest, PlayerEmptyDeltaResponse>`，`GenerateFriendIdList` 从 `PlayerData.instance` 的 `PlayerInviteData` 读 `PlayerInviteInfo{uid,idx,ts,msg[]}`。也就是说刷新只回 delta，列表来自 playerDataDelta——因此服务端必须在 sendInvite/processInvite 时把数据写进双方存档并推 delta，否则 UI 永远空。
- 名片：2026-11-16 已完成两条路由实机复核；修复编辑位标志／拥有权／模板、详情未知目标与冷存档回退，以及会使原生解码失败的小数助战好感度；最终响应通过游戏序列化器解码为 `FriendDataWithNameCard`。此处结论限名片详情，其他社交列表的兼容投影不随之整体标为完成，见 [报告](businessCard-2026-11-16.md)。
- 好友申请：`sendFriendRequest` 冷却 `RequestSameFriendCd=14400`、每日 `FriendAddUidLimit=100`（不同目标）、接受时双方 `BaseMaxFriendNum=115` 已于第一百一十五切片实现（拒绝统一 400 + 中文 msg，与该端点无 result 字段的契约一致）；`processFriendRequest` 返回 friendNum（好友数）。
- 助战：`setAssistCharList` 的槽位数 = `FriendAssistRarityLimit` 长度 = 3、逐槽稀有度上限运行期读包、重复/未知实例校验（第一百一十五切片）；`MaxSquadAssistDisplayNum=9` 是助战选择界面最多展示的提供者数（客户端 `FriendAssistState.cs:99-138`），不是可设置槽位数。

### 判定口径

- 单账号 dev 模式下的"宽松桩"（register/sms/changePassword/changePhone/checkIdCard/updateAgreement/authenticateUserIdentity）判 WEAK：客户端主流程可走通，但安全语义缺失；多账号/正式服需补齐。第一百七十一切片后 `sendSmsCode`/`changePhoneCheck`/`guestLogin` 的 wire 形状与单账号可达语义已对齐客户端类，升 OK；`changePhoneCheck` 请求只有 token，单账号恒已登录，确实无待校验项。
- 固定值响应：`captcha/v1/register` 的 `{status:0,msg:"OK"}` 仍判 WEAK/待证（CS 中未定位到客户端类）；guestLogin/sendSmsCode 已在第一百七十一切片按客户端类补齐字段并升 OK。
- 与客户端类字段名不符、或写入永不生效的功能判 DEV（mailCollection 的玩家收藏账本已在 2026-11-16 修复；getFriendAndRequestSendList 已在第一百一十二切片修复；useRenameCard 与月卡订阅已在第一百零五切片修复）；完全没有跨玩家语义的判 MISSING（sendInvite/processInvite）。

### 第一百零五切片修复记录（session DEV #4 月卡订阅 / #5 改名卡）

- #4 根因与修法：`checkin_table.MonthlySubItem["mCard_1"]` 的值类型是 `dict<string, list<MonthlyDailyBonusGroup>>`（class `clz_Torappu_MonthlyDailyBonusGroup`），
  索引 offset 指向**值向量的长度字段位置**；原代码按「记录表 + `Value` 字段」读，`has("Value")/has("Items")` 全 false → 订阅奖励恒空。
  数据层新增 `Package::record_list` + `List::from_vector`；`checkin.rs` 遍历档位取 `StartTime<=now<=EndTime` 的一档（`mCard_1_2`：4003×200 + `ap_supply_lt_80`×1），
  都不覆盖回退最后一档，再 `list("Items")` 发奖。参考实现硬编码下标 1 只是碰巧命中当前档，不作为语义依据。
- #5 修法：`use_rename_card` 先校验物品类型（`RENAMING_CARD`/`RENAMING_CARD_2`，复用 `item::item_meta`），再 `evaluate_nick_name`；结果码非 0 直接返回
  `RenameOutcome{result}` 且不写任何状态（不扣卡、不改昵称），通过后才 `use_item` 扣 1 张并写 `status.nickName`。与 `bindNickName` 判定同源。
- 验证（真实存档种子 + 冻结 1762500000）：40 项断言全绿——A 9（订阅奖励 2 条 + delta 落 `diamondShard`/`ap_supply_lt_80` + 同日二次空）、
  B 10（特殊字符→2 / 超长→1 / 敏感词 `admin`→3 且卡不动、非改名卡 400、合法昵称 result0 + 扣卡、无卡 400）、C 6（kill -9 重启不重复消耗）、
  D 3（月卡过期对照组订阅奖励为空、签到奖励仍发）。延迟 checkIn 0.54/2.61ms、useRenameCard(非法) 0.46/0.61ms；契约 310/348/309/348、build 0 warning。

### 第一百一十二切片修复记录（session #30 getFriendAndRequestSendList wire / #31 getFriendList alias）

- 官方 wire：`GetFriendAndRequestSendListRequest` 零字段；`GetFriendAndRequestSendListResponse` **不继承** `PlayerDeltaResponse`，仅 `friendsList:List<FriendSimpleInfo{uid,friendAlias}>` + `requestSendIdList:List<string>`；`FriendSimpleInfo` 只有 uid/friendAlias 两键。
- 修法：`server.rs` 该路由不再取名片 profile、不再拼 delta，改由 `friend_simple_json` 严格输出两键；`requestSendIdList` = `SocialState::sent_request_targets`（我发出的申请里「目标收件箱仍有我」且非好友的，按 ts 升序去重）。`contracts/endpoints.json` 清空请求体、envelope 改 plain、type_source 改 client，`contract-gen` 相应放宽非 delta envelope 的 delta 个数上限并把布局校验改比 wire 名。
- `getFriendList` 的 `friendAlias` 改为按请求 `idList` 顺序逐项 find（非好友位空串）、`resultIdList` 回显 `idList`，与 `CommonInviteDialog.cs:850` 的同下标语义一致。
- 验证：独立探针 39 项 + QA 复核 69 项全绿（反序/非好友/子集/去重/已好友排除/接受拒绝申请/坏 body 400）；延迟 p50 0.80ms/p95 1.39ms。契约计数不变（310/348/309/348）、build 0 warning。

### 第一百一十三切片修复记录（session #4 buyAp 数据驱动 / #47 mailCollection 审计纠正）

- #4：原实现硬编码每日 10 次且不校验上限；内容包 `gamedata_const` 的 `BuyApTimeNoLimitFlag=true`、`ApBuyThreshold=999`、`OneDiamondAp=135` 未被消费。PRTS 理智页给出「最多恢复至 999 点，若有溢出 999 点理智的可能性则无法使用」且无次数限制 → `buy_ap` 改为：先按阈值判溢出（`ap+OneDiamondAp > ApBuyThreshold` ⇒ result:1 空增量、不扣石），flag=true 时跳过每日额度（旧包 false 保留 10 次+跨天惰性重置），源石不足仍 400。
- #4 验证：探针 70 项 + QA 复核全绿（真实档 853→988、二买 result:1、kill -9 后仍 result:1、ap=864 恰 999 允许、diamond=0 双 400）；延迟 p50 0.58ms/p95 1.22ms。
- #47：客户端 `MailCollectionGetListResponse` 的 `[JsonProperty(PropertyName=collections/extra)]` 证明现 wire 键正确，原判字段名错是假阳性；per-player 解锁在真实存档无字段、无写入端点、`MailArchiveItemData` 无解锁条件 ⇒ 本切片 0 代码改动，DEV 判定保留（真实缺陷是内容语义与邮件历史的联动，非 wire）。

  后续：以上为该历史切片结论；2026-11-16 已实现隐藏收藏账本及邮件读领联动，完成真实客户端和冷恢复验证，见[收藏报告](mailCollection-2026-11-16.md)。

### 第一百一十五切片修复记录（session #34/#37/#38：好友上限 / 每日申请 / 星标 / 助战槽位）

- 判据：`gamedata_const` 实测 `BaseMaxFriendNum=115`、`FriendAddUidLimit=100`、`MaxStarFriendNum=5`、`RequestSameFriendCd=14400`、`FriendAssistRarityLimit=[4,-1,-1]`；**助战可设置槽位是 3 不是 9** —— 官服存档 `social.assistCharList` 恰 3 项且槽 0 = TIER_5、槽 1/2 = TIER_6，与 `[4,-1,-1]` 逐槽吻合；`MaxSquadAssistDisplayNum=9` 被客户端 `FriendAssistState.cs:99-138` 用作助战选择界面展示的提供者数上限，不是槽位。
- 修法：`send_request` 在冷却之后加每日不同目标计数（`request_log` 每天每目标只留一行，按 04:00 日界计入今天，同目标当天重发不占额）；`process_request` 在 action==1 前校验双方好友数 < 115（超限返回 `FriendLimit`，申请保留）；`set_star` 上限改为参数（net 层传 `MAX_STAR_FRIENDS`）；`set_assist_char_list` 校验槽位数/逐槽稀有度/重复/归属，缺包回退 `[4,-1,-1]`；拒绝统一 400 + 中文 msg（该族端点契约无 `result` 字段）。
- 验证：实现者探针 40 项 + QA2 独立 148 项全绿（第 115 个接受 200 / 第 116 个 400 且申请保留；第 100 个 200 / 第 101 个 400、04:00 边界、同目标重发不占额、14399 拒 / 14400 放行；星标 6 截断 5；助战槽 0 六星 400、槽 1/2 六星放行、4/10 槽 400、重复/未知实例 400；SIGKILL 重启后限额与状态保持；被拒助战留 WAL 但重放 warn+skip 不崩）。延迟 setStarFriendList p50 1.4–1.9 / p95 1.7–2.3ms。
- 未验证：官方拒绝语义是否用业务 `result` 而非 HTTP 400（该端点契约无 result 字段，按 400 实现）；`friendAddUidLimit` 是「不同目标数」还是「申请次数」；发送申请时不拦「对方好友已满」（接受时才拒）；常量仍为编译期硬编码。

### 第一百一十六切片修复记录（medalFinish 推送口径收紧，medal 面不改判定）

- 第一百零八切片让 `/medal/rewardMedal` 在领取时推 `medalFinish`；本切片补的是「勋章首次达成时」的推送，并把口径收紧到官服语义。
- 判据：官方 Lua `D:/develop/dts-perf-base-r2/lua/server/rules/medal.lua` 的 `Medal.PushCompleted` 注释写明 `medalFinish` 只写在 `rewardMedal` 里、`rewardMedal` 只被 `onMedalComplete` 在勋章**有 `medalRewardGroup`** 时调用 ⇒ **无奖励组的勋章完成时不推送**；该函数只推 `rewardPending`（有奖励但渠道未就绪）。内容包 `medal_table.MedalList` 1679 枚中 `MedalRewardGroup` 非空仅 2 枚（`medal_player_recruitcount_03/_05`）。
- 修法：`medal_progress.rs` 给 `MedalDef` 加 `has_reward_group`（读 `record.list("MedalRewardGroup").len()>0`），首次写 `fts` 时只有带奖励组的章才进 `finished_ids`；shard 的 syncData 响应在 `user` 之后、`playerDataDelta` 之前追加 `pushMessage`（该信封 `SyncDataResponse : PlayerInitResponse` 确有该字段），带推送的响应不写 body 缓存，WAL 重放不重复推。
- 验证：实现者探针 16 项 + QA2 独立 45 项全绿（有奖励组章推送 / 无奖励组章只写 `fts` 不推 / 同 ts 二次静默 / gzip 与 identity 一致 / 最小存档无 `pushMessage` 键且缓存命中 / SIGKILL 重放不重推 / 真实存档不误推）。
- 剩余风险：官服在「完成事件当下」推、本仓在下次 `syncData` 回算时补推（时机差）；战斗结算路径（battleFinish）不推；带推送的响应不写缓存，断连即丢提示；`contracts/type-map.json` 的 `SyncDataResponse` 未列基类字段 `pushMessage`（文档缺口，未改契约）。
### 第一百七十一切片修复记录（session user 面 3 条 WEAK→OK：登录/短信/游客 + 契约与客户端类对齐）

- 问题：审计初期 `/user/login` 复用 `/account/login` 的 `Torappu.LoginResponse` 形状（`secret/majorVersion`），而客户端该路由用 `HGSDK.LoginResponse`（要 `token/role/isAuthenticate/...`，`token` 是必读字段）⇒ 客户端拿不到 token；契约请求体也把 account/password 丢成 `token`。`sendSmsCode` 少 `code`，`guestLogin` 恒回 `{result:3}` 使游客入口不可用，`changePassword/changePhone` 请求字段与客户端类不符（带 `oldPassword`/漏 `phoneCode`）。
- 依据：客户端反编译树 `D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp` 逐路由类字段（`HGSDK/LoginRequest.cs`、`LoginResponse.cs`、`UserSendSmsCodeResponse.cs`、`ChangePhoneCheckRequest.cs`、`ChangePwdRequest.cs`、`ChangePhoneRequest.cs`、`UserGuestLoginResponse.cs`）+ 参考实现（DoctorateTs 的 SDK 会话层；opendoctoratepy 的 `/user/login` 是账号形状，不能直接照抄）。
- 修法：契约 `contracts/endpoints.json` 11 条路由请求体改客户端字段（`sendSmsCode.type` 内部名 `sms_type` 规避 Rust 关键字、wire 仍是 `type`）；`contracts/type-map.json` 对应 mappings 按 CS 类字段重写，`/user/checkIn` 响应改 `CheckInResponse : PlayerDeltaResponse{playerDataDelta,signInRewards,subscriptionRewards}`（原 response_fields 污染）。server.rs 新增 `user_sdk_login_body`/`user_guest_login_body`，短信/注册补 `role/issuedAt/expiresIn`，改密改绑补 `errMsg`；`state.rs` Single 模式 `login_body` 接受空 token；`item.rs` AP_SUPPLY 不再把 AP_GAMEPLAY 塞进 items。
- 验证：`tmp/s173/probe.mjs` **38 断言**（真实档 single 登录字段/空账号 4/空密码 1、SMS 与注册补充字段、游客登录 token 过 `/user/auth`、改密改绑成功失败体、AP_SUPPLY 合成档 items 空 + delta ap 120、dev 模式仍 result3/任意 token 语义）；契约 310/348/309/348、build all-targets 0 warning、release 0 warning。
- 取舍：无账号库 ⇒ 登录只校验「非空账号+非空密码」，不轮换 secret、不查手机号占用/旧密码；未做 canonical `/user/auth/v1/*` 与 `/auth` 前缀（参考实现有，客户端实际路径需抓包证实）；`checkIdCard/authenticateUserIdentity/updateAgreement` 仍忽略请求体（WEAK 保留）。

## 对 Rust 高性能设计的启示

1. **无状态网关 + 每账号 actor 的分工是对的**：server.rs 只做鉴权/契约/分发，规则与存档在 shard（单写者）；本次 58 路由中绝大多数（约 50 条）可完全走该模型。只需为"跨玩家"类（friend/invite/mail 投递、社交点）引入明确的多 actor 事务边界。
2. **跨玩家写要显式建模**：invite 的 MISSING 本质是"两台 actor 的联合写"没有事务抽象。建议 `SocialCommand::Invite{from,to,...}` 由协调者（房间/邮箱 actor 或全局 social actor）串行执行，再向双方推 delta；不要在 net 层直接改目标存档（现在 sendInvite 就是不敢写 → stub）。
3. **wire 契约应生成而非手拼**：mail/social 历史字段顺序问题都源于手工拼 JSON；getFriendAndRequestSendList 的 envelope 与字段集错误已在第一百一十二切片按客户端类与 `type-map.json` 修复。contract 已生成 body builder（`dtnext-contract/src/generated.rs`），后续新增路由应强制走 builder + 客户端类字段对拍。
4. **内容包驱动的校验值集中一处**：115/100/5/14400/助战稀有度这些值现在要么硬编码（缺包回退）、要么未实现（信用上限 300）。建议启动时从 `gamedata_const` 装载 `GameConstants` 结构（room actor 共享 Arc），规则校验统一读取，避免"代码与数据各说各话"（月卡 `Value` 字段错配正是反例：应做启动期 schema 断言，字段缺失即 fail-fast）。
5. **时间窗是长期运行的最大风险**：签到组只到 2026-12、月卡奖励空、各种"每日刷新"用惰性 4h 偏移；私服会长期跑，必须在数据加载期校验"内容包数据覆盖未来 N 天"，否则 2027 起签到静默不奖励。可加 `/__debug/tables` 自检。
6. **缓存/背压**：syncData 的 gzip+版本缓存（lib.rs:16300-16355）、delta 脏分区机制是性能关键路径；审计中未见锁竞争热点（net 层无共享锁，shard 单写），保持该结构即可，不要为这些社交查询引入全局 Mutex。

## 未验证 / 风险

- 原静态审计未跑真机；2026-11-16 已对邮件 #42–47、名片 #52–53 和时间 #24 追加真实 PC 客户端验证，详见对应专题报告。邮件仍有官方精确收藏触发时机、非空 `extra` 来源等缺口。#27/#28（syncPushMessage/syncStatus）、#32（getFriendRequestList 响应类缺失）、#36（friendStatusList 语义）、#56（captcha 客户端期望）的原审计缺口不因本轮邮件验证自动关闭。
- `/online/v1/ping` 契约 auth=true 与 SDK 登录前 ping 的时序未验证（可能 401 导致 SDK 判定会话失效）。
- `buyAp` 语义已核实：PRTS 理智页「最多恢复至 999 点理智，若有溢出 999 点理智的可能性则无法使用」且无每日次数限制；已按 `BuyApTimeNoLimitFlag`/`ApBuyThreshold` 数据驱动（第一百一十三切片）。溢出时的官方 result 码仍属推断。
- `changeSecretary` 不校验皮肤归属：客户端正常只发已拥有皮肤，但恶意包可设任意 skinId（展示层可能资源缺失）。
- 社交点/信用经济（#35）无产出通道，若后续做助战/会客室需一并设计。
- 多账号：`AuthMode::Single` 下所有注册归一到同一 uid（#17），好友/邮件/邀请天然无法多账号联调，属 dev 单账号限制而非缺陷。
- 探针文件 `crates/dtnext-data/examples/tmp_session_probe.rs` 已在本审计结束时删除；本文数据可由 `dtnext-data` 重新探针复现。
