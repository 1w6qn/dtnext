# PC 客户端路由实测（2026-11-28 至 29）

客户端为 Windows 2.7.91，资源版本为 `26-11-13-06-34-18-84612175`，内容包为 `690cf02040c4e55c69f8e2d685cd838704074584d1dc94b48aa7594b85575ea3`。前几批使用的服务二进制 SHA256 为 `d0289aedb4d0b35deea4ded20cf77c8ece5113a5ba962afd23f6c789567597e4`，构建自 `7fb51805` 所在工作树，包含开始前已有的服务端改动。干员养成、编队、招募、采购、基建、任务、账号、好友、名片、主线、保全派驻、剿灭和重启锚点续测使用现有构建 `253f2ee4fde4a0e6c1ae1b29b62d7fa7df7ef532f103d1047d985192acbceec8`。玩家操作使用本地隔离存档。

累计从 PC 客户端触发 31 个域的 256 条契约路由，其中 20 个域已完成本轮场景核对。契约登记 820 条 `implemented` 路由。

## 实测后修复（待 PC 复测）

- 保全派驻的战术装备按客户端职业位标志解析；重启锚点开局允许难度为 null 或省略，探索节点仍走原有难度校验。
- 主界面预设和基建线索板使用删除增量，避免客户端字典保留旧键。零份量、空配方的制造请求结算已完成产物并停止生产。到期施工以存档等级结算，兼容 PC 多传一级的情况。装扮按数字栏位保存完整预设模型，改名只更新该栏位的名称。
- 高级、通用凭证商品去掉已过期的条目，保留未开售及无截止时间的商品。缺源数据、资源不匹配与仍待定位的客户端异常不记为已修复。

- 后续补上历史存档的无效生日及已专三待领取状态修复；原值留在服务端修复备份。补齐 2026 感谢庆典物资补给的详情候选，未配置权重时仍不发奖或扣券。

- 导入或加载时清除没有对应录像的 `hasBattleReplay` 标记（战绩、歼灭及委托资格不变），保存入口拒绝空录像。用本轮内容包及服务时间 1795905639 重算，服务端开放关卡为 camp_r_34；未在 PC 复测地图 holder 的实际构建及旧焦点缓存，不将自动聚焦列为已修复。

- 集成战略开局分队现兼容待选表的编号与唯一的分队 ID。两种请求选择同一份待办快照，不接受未提供或歧义的 ID；实测界面原始请求仍待取证。

- 好友访问基建响应现附访问场景快照及本次实际到账的信用回执。仅投影访问场景所需字段，不下发好友库存、生产数据、线索或访客历史；PC 跳转仍待复测。

## 启动与大厅

热更新页到达 `READY_TO_LOGIN` 后，点击「开始唤醒」对应的原生按钮 `UIRoot/panel_root/panel_finish`。点击后正常进入 `home`，`localService.synced=true`。使用原生 UI 或结构化检查逐批读取网络和 Unity 日志，全程无截图。

| 域 | 本轮实际表现 | 进度 |
| --- | --- | --- |
| `/general` | PC 进程内 UnityWebRequest 调用 `GET /general/v1/server_time`，返回 200，`status=0`、`msg=OK`、Unix 秒 `1795879922`、`isHoliday=false`。 | 本轮完成 1/1 |
| `/auth` | 同一客户端原生 GET 调用 `/auth/general/v1/server_time`，同秒返回 200，额外字段 `type=A`。 | 本轮完成 1/1 |
| `/account` | 「开始唤醒」后原生 `login`、`syncData`、`syncStatus` 均为 200，客户端进入大厅并绑定存档。玩家导航时可继续同步状态，等待期间的 `syncPushMessage` 连续三次返回 200，未打断界面。 | 本轮完成 4/4 |
| `/user` | 月度和累计签到、组合收集、资源补充、个人资料及本地账号兼容响应均有证据。详见[个人资料与名片](#个人资料与名片)和[账号、签到与资源](#账号签到与资源)。 | 本地 single 已覆盖 25/25 |
| `/pay` | 登录后原生 `getUnconfirmedOrderIdList` 返回 200。 | 部分 |
| `/activity/actRewardOnly` | 从感谢庆典特别招募弹窗返回时触发 `setChoice`。选择队列 I、确认招募触发 `getReward`，揭晓银灰并显示「招募已完成」。两条路由均为 200。 | 本轮完成 2/2 |
| `/setting` | 点击设置中的「隐私模式」打开再关闭，`friendPrivate` 两次返回 200，原生模型依次读到 `false → true → false`。通过原生请求切换并还原 `perf/setLowPower`，模型读到 `true → false → true`。 | 本轮完成 2/2 |
| `/background` | 原生请求切换到 `bg_rhodes_night` 并还原到 `bg_rogue_2`，响应可按原生 DTO 解析，模型与每次请求一致。 | 本轮完成 1/1 |
| `/homeTheme` | 原生请求切换到 `tm_rhodes_night` 并还原到 `tm_rogue_4`，响应可按原生 DTO 解析，模型与每次请求一致。 | 本轮完成 1/1 |
| `/npcAudio` | 原生请求切换 `char_511_asnipe` 的语音，模型读到 `CN_MANDARIN → JP → CN_MANDARIN`，两次均 `result=0`。 | 本轮完成 1/1 |
| `/charRotation` | 界面选择「夜幕」并确认，实际发出 `updatePreset`，模型背景改为 `bg_rhodes_night`。原生请求还原背景、创建临时预设 4、改名、应用并切回 1 均成功，删除当前预设按预期返回 400。删除已切出的预设返回 200，管理读回只剩 1 和 3，PC 模型仍有 4。 | 删除增量异常 |
| `/shop` | 打开采购中心加载购买记录。批量切换列表、兑换凭证商品和信物、购买单件家具，并以原生请求核对历史限定兑换。信用交易所购买酯原料时信用 138→38，获得酯原料 ×2，并刷新列表。详见[采购中心](#采购中心)。 | 部分 24/34，有异常 |
| `/social` | 核对好友申请收发与处理、备注、挚友、删除、助战和昨日信用。详见[好友与助战](#好友与助战)和[个人资料与名片](#个人资料与名片)。 | 本轮完成 14/14 |
| `/businessCard` | 核对好友名片查询和个人名片编辑。详见[个人资料与名片](#个人资料与名片)。 | 本轮完成 2/2 |
| `/gacha` | 核对公招同步、第四槽解锁、刷新标签、开始、停止、加急和聘用。完成新人池详情、单抽和十连。以 PC 原生请求核对历史池的自选 UP 和限定赠送。详见[公开招募与寻访](#公开招募与寻访)。 | 已覆盖 12/12，有异常 |
| `/building` | 核对制造、贸易、会客室、副手、排班、加工、训练、设施建设、回收、活动室、装扮及好友往来。详见[基建](#基建)。 | 已覆盖 65/65，有异常 |
| `/mission` | 核对日常单领与一键领取、引导列表与组奖励、周常档位兑换。详见[任务领取](#任务领取)。 | 本轮完成 6/6 |
| `/reslock` | 从仓库打开保险库，初始列表为空。原生 `lockInventory`、`unlockInventory` 存取一个信物，仓库／保险库数量为 `1/0 → 0/1 → 1/0`，两次 DTO 均可解析。续测从消耗品页选中「罗德岛物资补给VII」，用两个数量确认页各存取 2 个，`lockConsumable`、`unlockConsumable` 均为 200，数量为 `5/0 → 3/2 → 5/0`，实例时效保持 `-1`。重开保险库提示「暂无已收入保险库物品」。 | 本轮完成 4/4 |
| `/depot` | 材料补给、材料自选、干员自选、随机干员和干员满潜均有 PC 操作证据，详见[仓库凭证](#仓库凭证)和[客户端错误日志](#客户端错误日志)。 | 已覆盖 8/8，有异常 |
| `/story` | 从首页打开终端，沿高亮操作完成曲谱改版引导。`finishStory` 返回 200，服务日志记录 `obt/guide/stage/chapter3in1`，PC 原生 `status.flags` 读回 `true`，引导退出。 | 本轮完成 1/1 |
| `/campaignV2` | 核对单档及一键突破领奖、当期委托领奖、常规与封顶全权委托，以及龙门外环实际开战和撤退。详见[剿灭作战](#剿灭作战)。 | 已覆盖 5/5，有异常 |
| `/tower` | 核对开局、战术装备、编队、开战、失败与胜利结算、两轮增调、配件甄选、结束委托、领奖和全权委托。详见[保全派驻](#保全派驻)。 | 已覆盖 12/12，有异常 |
| `/sandboxPerm` | 核对主题切换、置顶和取消置顶，以及重启锚点建档、倾向、初招、开始建设、复登后清除行动及模式切换。详见[生息演算·重启锚点](#生息演算重启锚点)。 | 部分 8/70，有异常 |
| `/mail` | 空邮箱显示「没有新邮件」。有效发件人夹具中，`getMetaInfoList`、`listMailBox` 显示三封。详情内单封领取触发 `receiveMail`，龙门币增加 3。一键领取触发 `receiveAllMail`，再增加 12。点击「删除已读邮件」触发 `removeAllReceivedMail`，邮箱回到空列表，余额不变。五条路由均为 200。 | 本轮完成 5/5 |
| `/mailCollection` | 两次点击邮件夹均触发 `getList` 并返回 200。空存档显示空列表，带收藏 ID 的邮件领取并从收件箱删除后，邮件夹仍显示「来自塔露拉的赠礼」。 | 本轮完成 1/1 |

## 普通作战

`/quest` 累计覆盖 15/16。普通作战已观察到 `squadFormation`、`changeSquadName`、`battleStart`、`battleFinish`、`getAssistList`、`getBattleReplay`、`saveBattleReplay`。主线及隐藏关续测新增 8 条。

- 在 1-7 编队点助战，`getAssistList` 返回 200。客户端显示「挚友优先」和「更新列表」，隔离存档的列表无干员，返回后可继续编队。
- 1-7 演习的 `squadFormation`、`battleStart` 均为 200，演习券 30→29、理智保持 853。等待超过两分钟仍在编队，随后发现终端改版引导。继续引导后，同一个战斗 ID 进入 `level_main_01-07`，演习券没有再次扣除。未部署时在第 1854 帧自然失败。点失败页继续触发 `battleFinish` 200，原生输出为 `FAIL`、`isServiceSucceed=true`，退出结算后回到终端，战斗输入清空。
- 普通 1-7 在引导退出后开战，理智 853→847，演习券保持 29。打开「放弃行动」先点「返回」，战斗恢复，未发出结算请求。再次打开放弃并确认，进入失败画面。点继续触发 `battleFinish` 200，原生输出为 `FAIL`、`isServiceSucceed=true`、`isGiveUp=false`，理智按界面提示全部返还至 853。服务确认两次失败结算均为 `applied=true`、`result=0`、`complete_state=1`。本次普通流程的新增 Unity 错误为 0。
- 续测使用 1-7 的 PC 作业，依序部署桃金娘、煌、塞雷娅、能天使，随后等待自然结束。普通行动两次报 `COMPLETE: 3`，`battleFinish` 均为 200。通关次数 4209→4210→4211，结算页显示常规掉落和额外物资。第二场在三星结算页确认保存代理阵容，`saveBattleReplay` 返回 200。
- 开启代理时，若隔离种子已有录像标志而服务上缺少录像，`getBattleReplay` 返回 200，PC 提示「相关的战斗记录已经失效，无法代理指挥」，理智保持 841，未开战。保存后冷启动再开代理，`getBattleReplay` 返回 200，进入锁定阵容的编队并开战，原生 `isAutoBattle=true`。代理自然完成并报 `COMPLETE: 3`，`battleFinish` 返回 200，通关次数 4211→4212，理智 835→829。结算后正常返回终端。
- 正常退出一场正在运行的普通 1-7，保留同一个本地服务。冷启动并唤醒后，登录和同步返回 200，客户端回到大厅，战斗输入为空，理智保持已扣费后的 841。未观察到继续原战斗的入口。契约中的 `battleContinue` 来自 2024 年连续代理记录，职责是结束当前场并开下一场，2.7.91 客户端服务码表未登记这条 HTTP 路由。

### 主线与隐藏关

将剧情未完成、记录点待领、缓存、特殊剧情待领、推演和两类隐藏关集中准备在一个隔离副本，服务时钟固定为 `1795905639`。打开终端时按当前高亮完成曲谱改版引导，再用客户端导航定位关卡。关卡标识与前置参考 [10-1 被追逐者](https://prts.wiki/w/St_10-01)、[绿野幻梦](https://prts.wiki/w/%E7%BB%BF%E9%87%8E%E5%B9%BB%E6%A2%A6) 和 [多索雷斯假日复刻](https://prts.wiki/w/%E5%A4%9A%E7%B4%A2%E9%9B%B7%E6%96%AF%E5%81%87%E6%97%A5%E5%A4%8D%E5%88%BB)，到账数值以本轮包和读回为准。

| 操作 | PC 实测 |
| --- | --- |
| 首次读主线剧情 | 在第十章打开 10-1「被追逐者」，点「开始剧情」，以快速播放及可见对白选项继续，最终显示至纯源石 ×1。 `finishStoryStage` 200，`st_10-01.state` 0→3、源石 4→5。 |
| 曲谱一键领取 | 第十章曲谱只剩 10-2 档可领。点「一键领取」，`getMainlineRecordRewards` 200，领取键 `main_10-01` 写为 1，技巧概要·卷 1 和装置分别增加 5、3。 |
| 主线缓存 | 空缓存用 PC 原生请求读到空 `items`，库存保持 112。含缓存时在 10-2 预览调用原生领取回调，`getMainlineCache` 200，到账页显示中级作战记录 ×3，库存 112→115，缓存清空。 |
| 特殊剧情奖励 | 第八章 EG-3 显示「点击领取」。调用其原生领取回调，`getCowLevelReward` 200，到账页显示至纯源石 ×1，源石 5→6。领取时间由 `-1` 更新为 `1795905639`，解锁时间与条件记录保持。 |
| 15-3 沙盘推演 | 在词条弹层选择「冰镇饮料机的生命值大幅提升」并确认，`editStageSixStarTag` 200，新增 `main_15-02_1b` 并保留 `main_15-02_2a`，计分保持 2。打开推演计分点「一键领取」，`confirmSixStarReward` 200，首档 `main_15_1.state` 1→2，源石 6→7。积分由隔离夹具提供。 |
| 绿野幻梦隐藏关 | 打开实验基地的「未知事件01」，两项记录已达成。点「事件重构」，`unlockHideStage` 200，`hideStages.act19side_s01.unlock` 0→1，并新建 `state=0` 的关卡。PC 打开 DV-S-1「困心」预览。 |
| 多索雷斯迷雾 | 常驻「暗流涌动」持有《鬼虎双星》时，调用 PC 原生解除迷雾回调。 `unlockStageFog` 200，新建 `act12side_s01.state=0`，《鬼虎双星》仍为 1，地图显示 DH-S-1。 |

本轮未执行的 `/quest` 路由为历史连续代理 `battleContinue`。两个隔离进程均启用结构化网络和 Unity 日志采集，验证期间无 Unity 错误或堆栈，采集无丢弃。

## 仓库凭证

- 「罗德岛物资补给VII」详情经 `getMaterialVoucherDetail` 加载。确认开启 1 个触发 `useMaterialVoucher`，返回 200，库存 5→4，获酮凝集 ×1。
- 打开高级材料提货券的选择界面触发 `getVoucherDetail`。选中固源岩组并确认两步，`useOptionVoucher` 返回 200，券 8→7、固源岩组 7→8。
- 高级干员调用凭证-新人的 `getVoucherDetail` 返回 200，界面列出 6 人。选择煌并确认，`voucherGacha` 返回 200，客户端揭晓煌，券 1→0、煌的信物 0→1。
- 用同一内容包和独立凭证文件配置单人测试池。打开「α类新人寻访凭证」触发 `getCharGachaVoucherDetail`，点击「使用」触发 `useCharGachaVoucher`，两次均为 200。客户端揭晓煌，券 1→0、煌的信物 1→2。合成夹具的 `gachaObjList` 为空，点击详情后的说明区域为空。
- 在格拉尼的潜能页确认使用私人信件，`useFullPotentialItem` 返回 200，信件 1→0、原生潜能 4→5，界面显示「干员 格拉尼 潜能已达到最高等级」。

## 剧情回顾

`/storyreview` 已核对 5/5，首次加速提示待证。下列请求均返回 200。

- 从终端「曲谱」进入「乐章收录」，打开《如我所见》。确认用事相碎片重建第一篇，`unlockStoryByCoin` 使碎片 1→0、已解锁篇目 5→6。打开「我不曾怀揣希望」两次，`readStory` 两次使原生阅读次数 0→1→2。
- 在「特别行动记述」定位《如我所见》并领取篇组奖励，`rewardGroup` 更新领取时间。客户端显示龙门币 ×5,000 和中级作战记录 ×5，原生模型读回对应数量。在记录修复页点击领取，`trailReward` 解锁同名头像。随后可从个人名片的头像列表应用该头像。
- 剧情和阅读器设置中未出现首次加速提示。通过 PC 原生 `LuaSender` 调用 `markStoryAcceKnown`，使用 `MarkStoryAcceKnownResponce` 解码，原生状态由无 `knownStoryAcceleration` 标记变为 1。

## 蚀刻章

`/medal` 已核对 2/2，鼠标拖放待证。定位「公开招募奖章·III」并点击「点击领取」，`rewardMedal` 返回 200，界面显示「火神因陀罗招募券」，券 0→1，原生领取时间与奖励组 `default` 已更新。

在自定义编辑页选中「公开招募奖章·I」，通过原生框格校验后把摆放设在 `[8,10]`。预览显示一枚章，点击「完成并保存」触发 `setCustomData` 200，显示「保存成功」，原生槽位 1 读回同一章和坐标。随后重开蚀刻章入口和个人名片，自定义框都显示一枚章，新增 Unity 错误为 0。Windows 鼠标拖动尝试未形成摆放，复验通过编辑器的摆放接口设置坐标。

## 个人资料与名片

以下是同一隔离存档上的资料和名片操作，全部返回 200。

- 在个人名片填写简介，`changeResume` 更新为「PC资料核对」。选择记录修复解锁的头像并确认应用，`changeAvatar` 将原生头像切到 `avatar_activity_VI`。选择展示自定义蚀刻章，`setCardShowMedal` 将展示类型从 `TEMPLATE` 切换到 `CUSTOM`，读取槽位 1。
- 从仓库打开「ID信息更新卡」，填写「路由核对员」并确认。`useRenameCard` 更新原生昵称，改名卡 1→0。
- 生日编辑器能选到 1 月 1 日。隔离夹具的 `0/0` 占位使最后确认直接关闭，未发出生日接口请求。PC 原生调用 `bindBirthday` 后，回调与 DTO 解码均成功，原生生日变为 1 月 1 日。未登记状态的正常确认仍待复验。
- PC 原生调用 `changeSecretary`，用隔离存档已拥有的煌及皮肤 `char_017_huang@as#1`。回调和解码成功，原生 `status` 中的助理由浊心斯卡蒂切换为煌。该路由的主页入口待证。
- PC 原生调用 `getNameCardWithStatus` 查隔离账号自己的名片，返回 `friendStatus=-1`，读到同一昵称、头像、简介和自定义蚀刻章。生日展示关闭时，名片返回 `0/0`，个人状态保持登记的日期。业务 DTO 使用游戏的网络解码配置验证。用同一个 `CaseId` 再取结果时，只观察到一条业务请求。
- 从好友列表打开 UID `2` 的名片，`getOtherPlayerNameCard` 200，显示「联调乙#8102」。在另一隔离副本从个人名片的原生编辑入口打开编辑器，点击删除蚀刻章模块，预览先移除模块，存档布局保持。点返回后触发 `editNameCard` 200，组件顺序由 `[module_medal,module_sign]` 变为 `[module_sign]`。切到好友列表，再重开个人名片编辑器，签名模块仍在，蚀刻章模块未显示。

## 好友与助战

在一个隔离目录准备四个测试账号。服务时钟固定在 `1795819239` 时，用 `dev` 准备两份入站申请，用主号同步建立昨日结算基线。正常停服后将时钟切到 `1795905639`，以 `single` 启动 PC。开始唤醒后登录 UID `1`，同步生成可领宿舍信用 200。PC 操作后的对端读回用同一目录的 `dev` 服务完成。

| 操作 | PC 实测 |
| --- | --- |
| 列表与处理申请 | 好友列表的 `getSortListInfo` 200，初始显示「暂无好友」。进入「添加好友」，`getSortListInfo` 和 `getFriendRequestList` 都返回 200，显示 UID `2` 和 `3` 的申请。接受 `2`、拒绝 `3`，两次 `processFriendRequest` 均为 200，待处理列表 2→1→0，好友列表只增加 `2`。此前空搜索显示「未搜索到相关玩家」。 |
| 备注与好友资料 | 从好友行菜单设置备注「联调同行」，`setFriendAlias` 200，PC 显示备注。PC 原生 `getFriendList` 200，原始响应的昵称、备注和 `resultIdList` 均对应 UID `2`，修正后的观察器通过同一 DTO 解码。 |
| 搜索与发送 | 完整输入「联调丁#8104」，`getSortListInfo` 和 `searchPlayer` 均为 200，显示 UID `4`。点发送后 `sendFriendRequest` 200，PC 提示「已发送好友申请」。PC 原生 `getFriendAndRequestSendList` 200，读到好友 `2` 的备注及发出申请 `["4"]`。对端收件箱含 UID `1`。 |
| 挚友与解除关系 | 编辑挚友时选中 UID `2`，`setStarFriendList` 200，挚友列表包含 `2`。随后确认「是否确定删除好友？」，`deleteFriend` 200，PC 显示「暂无好友」，好友列表和挚友列表清空。用两个账号读回，双方好友关系均已清除。拒绝过的 UID `3` 也已清除发给 `1` 的待处理申请。 |
| 助战设置 | 在「助战干员」打开第三槽技能，选「点燃」。`setAssistCharList` 200，艾雅法拉的技能索引 2→1，另外两个槽位和第三槽模组均保持原设置。 |
| 昨日信用 | 从好友页快捷菜单直达采购中心。「信用交易所」点「收取信用」，`receiveSocialPoint` 200，到账页显示「信用」×200。余额 58→258，可领标志和待领金额清空，关闭到账页后领取按钮消失。 |

本批从 PC 触发 12 条好友路由，其中 11 条是新增覆盖。加上此前的 `getNameCardWithStatus` 和 `setCardShowMedal`，`/social` 合计 14/14。启动时 PC 和服务进程已创建，最后一次启动状态文件替换报错。核对进程、端口与配置后沿用原进程唤醒并登录。启动脚本已为可重试的 Windows 文件替换错误增加有界重试，短读锁释放后写入通过，持续锁保留原文件并报错。

## 任务领取

当前时钟的隔离存档预置同业务日的日常任务和可领取的引导任务。以下六条路由均返回 200。

| 操作 | PC 实测 |
| --- | --- |
| 日常单领和一键 | 修改前，单领 `daily_7101` 后服务端同一响应自动兑换 `reward_daily_692`，加 500 龙门币但绕开客户端的档位兑换提示。单领现只确认任务并增加点数，由 `exchangeMissionRewards` 扣点并发放档位奖励。一键领取 `autoConfirmMissions` 仍合并发放并返回 `items`；原实测有 500 龙门币提示。新流程已用回环 HTTP 核对周常点数、赤金及重复领取，待 PC 点击复测。 |
| 列表和任务组 | PC 原生 `confirmMissionList` 领取 `guide_1`，状态 2→3，基础作战记录 +5。该兼容入口用具体的 `AutoConfirmMissionsResponse` 核对同结构响应。`confirmMissionGroup` 领取 `guide_g_1`，组标记 0→1，寻访凭证 0→1。随后 `confirmMultiGroupMissionList` 领取 `guide_10`，状态 2→3，基础作战记录再 +6，按活动模板原生 DTO 解码。 |
| 档位兑换 | 原生 `exchangeMissionRewards` 重复兑换已领的 `reward_daily_692`，点数、领取标记和龙门币保持。另一隔离副本预置 2 周常点与未领的 `reward_weekly_406`，同一路由扣完 2 点，标记 0→1，赤金 +10。理智补给新增实例 `600`，数量 1，到期为北京时间 2026-12-07 03:59:59。 |

## 账号、签到与资源

- 月度签到 `checkIn` 200，「今日配给」显示 2,000 龙门币。预置累计 365 天的副本签到后显示 366 天，在累计签到弹窗依次领取 180 天和 360 天档。两次 `recvLongTermCheckInReward` 均为 200，到账页分别显示「组织」和「情感」各 1。原生记录 `signin_1`、`signin_2` 都为 1，同步返回两个头像所有权。
- 从档案进入关系网的「信赖总览」，行动组 A4 显示总计信赖 800。点领取触发 `receiveTeamCollectionReward` 200，到账页显示宿舍用桌游矮桌 ×1，读回 `reward1_1=1`。
- 大厅资源条确认以 1 至纯源石兑换 180 合成玉，`exchangeDiamondShard` 200，源石 4→3、合成玉 1,570→1,750。理智补充页用一份药剂发出 `useItems` 200，界面预估恢复 120，实例数量 3→2，原生理智 20→142。切到源石补充并确认，`buyAp` 200，理智 142→277、源石 3→2。
- 旧 `useItem` 的初次原生发送被客户端移除，网络和服务状态均无消耗。随后在同一 PC 进程内向隔离服务发 HTTP 请求，200，实际响应可按 `UseItemResponse` 解码，服务同步读回理智 277→397、实例数量 2→1。桥把这一类直接 UnityWebRequest 的方法记作 GET，原生请求按契约构造为 POST。
- `bindNickName` 用 PC 原生请求绑定「任务核对」，200、业务码 0，原生模型更新。提交空昵称仍是 200、业务码 1，昵称保持。
- 账号批次使用 `single` 隔离配置与测试数据。从 PC 进程通过 UnityWebRequest 批量请求 `/user/login`、`/user/v1/guestLogin` 和 `/user/auth`，有效请求均为 200，返回本地身份，有效登录返回本地令牌。无效 `/user/auth` 返回 401。该批次验证本地协议，入口为 PC 内的 HTTP 请求。
- 同一账号批次的 `authenticateUserIdentity`、`checkIdCard`、`changePassword`、`changePhone`、`changePhoneCheck`、`sendSmsCode`、`loginBySmsCode`、`register` 和 `updateAgreement` 均为 HTTP 200、业务码 `65535`，没有发放令牌。`sendSmsCode` 另返回 `LOCAL_SERVICE_UNSUPPORTED`。

两次 PC 启动均通过 `Enter-ClientAuditHome` 实际点击「开始唤醒」并完成同步。周常批首次启动遇到 Windows 文件替换错误，启动记录停在 `waiting-for-service`。核对原专用服务的健康状态、PID、启动时间和端口后复用该进程启动客户端。两轮均退出并清理专用目录，端口释放，配置按启动前字节恢复。

## 干员养成

`/char` 本轮完成 1/1。芬的星标按钮触发 `changeMarkStar` 200，原生状态由 `NONE` 变为 `STARED`，冷重登后保留。

`/charBuild` 已从本批 PC 触发 19/24。下列请求均为 200。

- 芬在潜能页选普通信物，确认缺少中坚信物的提示后发出 `boostPotential`，潜能 0→1、信物 1→0。用等级页自动选择素材，将目标设为 40 并确认升级。`upgradeChar` 使 39→40，扣基础作战记录 ×2、初级作战记录 ×1 和龙门币 992。`evolveChar` 扣龙门币 10,000，芬到精一 1 级，显示晋升动画。退出动画后重开详情，`upgradeSkill` 使公共技能 1→2，扣技巧概要·卷1 ×1。冷重登后各项结果保留。
- 能天使的「能天使的杰作」升至二级，`upgradeEquipment` 扣模组数据块 ×4、数据增补条 ×60、材料 `30145` ×3 和龙门币 100,000。返回模组列表装配，`setEquipment` 将原生选择从基础证章切到 `uniequip_002_angel`。技能页的原生选项回调使 `setDefaultSkill` 将默认技能从过载模式切为扫射模式。服装页点击「穿戴」触发 `changeCharSkin`，原生装扮由「野地秘行」切为基础 `char_103_angel#1`。本次点选「午夜邮差」后未等预览绑定切换，穿戴读回为基础装扮。
- 斯卡蒂第一档异格任务通过 `getSpCharMissionReward` 发给龙门币 50,000、中级作战记录 ×50 和技巧概要·卷1 ×10，领奖后该档领取按钮消失。米格鲁的《小队的盾牌》点「点击解锁干员密录」，`addonStory/unlock` 写入解锁时间，确认提示后显示已解锁故事卡片。
- 从斯卡蒂档案的「个人关卡」进《纯粹的强大》，选跃浪击并点「开始模拟」。`addonStage/battleStart` 进入 `level_memory_skadi_1`。暂停后打开菜单并点「放弃行动」，失败页点击继续，`addonStage/battleFinish` 返回 200。原生结果为 `FAIL`、`isServiceSucceed=true`，首通及其它奖励均为 0。理智始终 853，关卡仍可开始模拟，首次完成时间仍为 `-1`。返回大厅后原生 `BattleInOut` 仍持有本场输入和输出，再次开战时的表现待证。
- PC 原生 `setCharVoiceLan` 将能天使和芬切到日语，`batchSetCharVoiceLan` 将二者恢复至普通话。原生 `changeCharTemplate` 将阿米娅从医疗切回初始职业，`changeSkinSpState` 写入 `char_1012_skadi2#2` 动态开关。`upgradeCharLevelMaxUseItem` 使德克萨斯 79→80，实例 531 的五星满级券 1→0。五条请求的原生 DTO 均解码成功。
- 旧兼容 `lockChar` 和 `sellChar` 通过 PC 原生请求观察到 `proceed`，芬、龙门币均未发生变化。`sellChar` 的 DTO 解码成功。`lockChar` 当前无已确认的具体响应类，抽象 `PlayerDeltaResponse` 的观察解码失败，未见 Unity 错误。

`evolveCharUseItem`、`upgradeSpecializedSkillUseItem`、`unlockEquipment`、`upgradeSpecialization`、`completeUpgradeSpecialization` 待本系列复验。隔离种子的相应培养券余额为 0。待领取工位关联的伊内丝对应技能已专三，模组也没有现成可解锁的候选。

## 编队

从大厅打开编队并切到第四组。输入「路由编队」并确认，`/quest/changeSquadName` 返回 200，原生组名与界面一致。在「快捷编队」同时选嵯峨和风笛，确认后切到第一组，触发 `/quest/squadFormation` 200。原生第四组由 5 人增到 7 人，原先成员和顺序均保留，返回大厅后仍可读回。

## 公开招募与寻访

在本地隔离存档中保留三个公招槽和三级人力办公室，准备新人池 `BOOT_0_1_3`、6,600 合成玉和一份芬的信物。启动时实际点击「开始唤醒」，登录后依次完成以下流程。

| 操作 | PC 实测 |
| --- | --- |
| 同步与解锁 | `syncNormalGacha` 200，过期的在招槽变为可聘用，办公室联络机会 2→3。第四槽界面还显示「人力办公室3级后解锁」，旧购买回调弹出源石不足。取消后用 PC 原生请求 `buyRecruitSlot`，200，源石保持 4。重开公招页后第四槽可配置，有五个标签。 |
| 刷新与开始 | 确认消耗 1 次联络机会，`refreshTags` 200，次数 3→2，标签实际变化。选择「近战位」，设为九小时并确认，`normalGacha` 200，槽位开始计时，招聘许可 112→111，龙门币余额保持。 |
| 停止、再招募和聘用 | `cancelNormalGacha` 200，槽位回到空闲，标签刷新，许可保持 111。再次开始一小时招募，许可 111→110。`boostNormalGacha` 200，加急许可 639→638，槽位可聘用。`finishNormalGacha` 200，实际揭晓玫兰莎，显示资质凭证 +5、玫兰莎的信物 +1。 |
| 新人池 | 「查看详情」发出 `getPoolDetail` 200，PC 展示「新人特惠寻访」详情。确认单抽发出 `advancedGacha` 200，揭晓米格鲁，合成玉 6,600→6,220。确认十连发出 `tenAdvancedGacha` 200，合成玉 6,220→2,420，结果页展示干员，领奖页展示信物。原生累计次数 0→1→11。 |

此前用四个待聘用槽的存档，`finishNormalGacha` 聘用第一槽时揭晓安德切尔，显示资质凭证 +5、信物 +1。公招和新人池操作没有新增 Unity 错误。标准池 `NORM_79_0_4` 的详情 500 单独保留。

### 历史开放窗口

用 `-FrozenTime` 将独立服务固定在北京时间 2026-05-14 12:00（`1778731200`），服务时间接口读回相同值。隔离存档预置限定池累计 300 次、未领取和 75 枚在期契约。点击「开始唤醒」后两次进入大厅都遇到历史资源错误和重新登录提示。以下结果来自该 PC 进程的原生请求和模型，界面证据见[客户端错误日志](#客户端错误日志)。

- `choosePoolUp` 200，`FESCLASSIC_73_0_1` 的原生响应可解码，模型保存艾雅法拉、星熊两名六星和德克萨斯、蓝毒、赫默三名五星，组内顺序与选择一致。
- `getFreeChar` 200，`LIMITED_73_0_1` 的原生模型从未领取变为已领取，累计次数保持 300，契约保持 75。存档已拥有该干员，`p_char_1052_kalts2` 数量 0→1。

## 采购中心

从大厅进入触发 `getGoodPurchaseState`，购买记录加载成功。实点组合包、时装、家具、源石交易所和各凭证区，`getGPGoodList`、`getSkinGoodList`、`getFurniGoodList`、`getCashGoodList`、`getLowGoodList`、`getHighGoodList`、`getClassicGoodList`、`getExtraGoodList`、`getEPGSGoodList` 和 `getRepGoodList` 均返回 200。源石交易所只浏览商品列表。时装缺图和凭证倒计时见[客户端错误日志](#客户端错误日志)。

| 操作 | PC 实测 |
| --- | --- |
| 资质、采购和参数模型兑换 | `buyLowGood` 200，8 资质凭证换招聘许可 ×1，原生余额 1,913→1,905。`buyExtraGood` 200，20 采购凭证换事相碎片 ×1，原生余额 652→632。`buyEPGSGood` 200，80 参数模型换聚能动力单元 ×1，原生余额 934→854。三个到账页与模型一致。 |
| 高级和通用凭证兑换 | `buyHighGood` 200，高级凭证 166→126，原生模型新增玫兰莎时装「威塞克斯的信件」。`buyClassicGood` 200，通用凭证 80→50，到账页显示图耶的信物 ×1，关闭到账页后读回库存 0→1。 |
| 批量兑换信物 | 在资质凭证区确认兑换满潜干员的多余信物，`decomposePotentialItem` 200，到账页显示高级凭证 ×155、资质凭证 ×35，与转换预览和原生余额一致。芬的信物 2→0。通用区的「信物兑换凭证」提示「暂时没有可以兑换的中坚信物」。 |
| 单件家具 | 改用存档内的至纯源石支付，购买一件沃尔特风潮壁纸，`buyFurniGood` 200。源石 4→2，到账页显示壁纸 ×1，重开商品详情显示「已有 1」。 |
| 情报凭证余额为零 | 打开售价 20 情报凭证的合成玉商品，点增加数量，购买数量与总额保持 0。`buyRepGood` 待用有余额的存档验证。 |
| 限定兑换、时装券及限制查询 | PC 原生请求 `getLMTGSGoodList`、`getVoucherSkinGoodList`、`checkForbidden` 均返回 200。两份商品和两份限制列表均为空。观察器的 Lua 反序列化阶段失败，改用同一服务的原始 JSON 后，三个响应均可用游戏的原生网络设置解码。 |
| 历史限定兑换 | 冻结窗口下 `getLMTGSGoodList` 返回 7 件商品，原始响应可按游戏 DTO 解码。PC 原生 `buyLMTGSGood` 购买 `LIMITED_73_0_1_3` 返回 200，契约实例 `900001` 数量 75→0，重复获得的干员信物 `p_char_4225_tanya` 数量 0→1。 |

`/shop` 已触发 24/34 条路由。待测路由包括情报兑换、家具套组、时装与时装券的使用、组合包与调用券、中坚信物兑换和支付回调。

## 基建

此前公开招募入口触发 `sync` 200。进基建后在待办一键收获触发 `settleManufacture`，原有 3 项消失。一键交付触发 `deliveryBatchOrder`，待办 7→3，龙门币增加 49,000。一键收取信赖触发 `gainAllIntimacy` 202，原有 7 项消失。

续测使用当前时钟和满配隔离存档，从大厅打开自己的基建。入口 `sync`、`getRecentVisitors`、`getInfoShareVisitorsNum` 均为 200。`getMeetingroomReward` 首次请求在服务日志记录发放 40 信用。后续再请求时发放 0，PC 信用保持 188，观察器未能解码这次空领取回复。

| 操作 | PC 实测 |
| --- | --- |
| 制造收取和加速 | 在制造站 B301 点收取，`settleManufacture` 200。浮层显示 198/54，原生待收 99 批，赤金 2,140→2,239。随后以 225 架无人机加速，`accelerateSolution` 202，余额 225→0、待收 0→9、待制造 99→90，对应确认页的 9 份。收取后赤金 2,239→2,248。 |
| 无人机充能 | 从无人机详情点「急速充能」，确认 1 理智换 2 架。`buyLabor` 200，理智 853→852，服务日志记录购入 2 架，更新后无人机余额为 3。 |
| 换配方 | 界面选「基础作战记录」，将生产份数设为 00 并确认取消旧计划。`changeManufactureSolution` 返回 200，但服务日志的目标配方为空且 `accepted=false`，PC 回到赤金。随后用 PC 原生请求提交配方 `1` 和 6 份，响应可解码，原生模型显示新配方和 6 份。 |
| 贸易单笔操作 | 贸易站 B302 交付订单 `28205`，`deliveryOrder` 200，赤金扣 4，龙门币增加 2,000。确认删除下一笔可交付订单，`deleteOrder` 202，订单 9→8，两项资产保持。`accelerateOrder` 202 扣 3 架无人机，下一单的进度读数 12,549.53→12,006.44。 |
| 策略与本设施结算 | 选「获取源石订单」后退出策略弹层，`changeStrategy` 200，原生策略变为 `O_DIAMOND`。随后以原生请求 `changeSaleSolution` 202 恢复贵金属订单，上限 10→9。`settleSale` 202 结算 8 笔，赤金扣 26，龙门币增加 13,000，订单清空，上限重新读为 10。 |
| 线索上板、取下与回收 | `putClueToTheBoardAuto` 202，PC 棋盘 0→5 类。点取下黑钢的 `takeClueFromBoard` 200，服务日志记录 `changed=true`，原始同步读回 4 类，PC 仍显示第 3 格的黑钢线索。回收一条自有线索的 `deleteOwnClue` 202，自有 10→9、信用 138→143。 |
| 线索整理与每日领取 | PC 原生 `getClueBox` 200，接收库的过期线索 23→0，7 条历史自有线索补齐期限。用已有效的黑钢线索发出 `putClueToTheBoard` 202，服务记录放置 1 条，原生模型读到同一条线索。腾出一个自有库位置后调用 `getDailyClue` 202，自有 9→10，标记已领取，信用 168→188。 |
| 副手及排班 | 「副手简报」触发 `getAssistReport` 200。选择嵯峨确认，`setBuildingAssist` 200，主副手实例 309→129。制造站的 PC 原生批次走完 `addPresetQueue`、`editPresetQueue`、`useOnePresetQueue`、`deletePresetQueue` 和 `assignChar`，五次响应均可解码，预设数 2→3→2，驻员 `[94,97,217] → [15,33,92] → [94,97,217]`。 |
| 队列轮换、休整与锁位 | 从「进驻总览」点「队列轮换」，`batchChangeWorkChar` 202，三间制造站均切到候补组，其中 `slot_5` 驻员 `[94,97,217] → [15,33,92]`。切到「非工作区」点「干员休整」，`batchRestChar` 200，四间宿舍合计 1→20 人。进入「锁定编辑」，选首个床位并处理确认弹窗，`editLockQueue` 202，独立同步读回 `slot_28.lockQueue=[1,0,0,0,0]`。 |
| 加工与家具分解 | 加工站 B105 派驻九色鹿后选「基础加固建材」加工 1 份。`workshopSynthesis` 200，「获得物资」显示成品 ×1。同步读回碳 1,948→1,946、龙门币减 800、干员心情减 1。切到家具配方分解 1 件货物垫板，`workshopDecomposition` 202，PC 留在加工台，可用垫板 6→5。同步读回总数 7→6、在用 1 件，服务日志记录家具零件 +5，库存读为 31。 |
| 专精领取 | 训练室 B305 点「训练完成」，`completeUpgradeSpecialization` 202。原存档将已专三的「独影归途」留在待领取状态，服务端以 `MaxLevel` 拒绝，PC 显示「已完成专精等级4」。对照副本将待领取技能改为专二，同入口显示专精等级 3，独立同步读回专二→专三、学员 `state=2→3`、`targetSkill=2→-1`。 |
| 开始专精训练 | 同一对照副本选择伊内丝「淬影突袭」。全新装置显示 1/5 时确认，客户端未发出训练请求。通过材料「获取方式」跳转加工站，空岗加工 4 份全新装置，`workshopSynthesis` 200，到账页显示 ×4。返回训练室，报价显示 5/5，`upgradeSpecialization` 202，技能保持原等级，学员和协助者均进入训练状态，PC 显示「训练中」。同步读回技巧概要·卷3、精炼溶剂、全新装置分别扣除 8、4、5。 |

排班、锁位和加工批无新增 Unity 错误。训练室的异常与对照见[客户端错误日志](#客户端错误日志)。

### 设施建设、回收与装扮

在同一隔离副本中，清出 B1 的 `slot_25` 并提供建材，预置 B4 的三级回收站和一件待收产物。建造和装扮均使用实际 PC 控件，表中注明原生请求对照。

| 操作 | PC 实测 |
| --- | --- |
| 新建和升级 | 在建造模式选择 B1 空位建制造站。`buildRoom` 200，基础加固建材 2→1、无人机 225→215，房间进入一级施工，容量 24。一级完工后经界面升级，`upgradeRoom` 200，进阶加固建材 7→4、无人机 216→156，房间进入二级施工。两次龙门币保持 5,731,506。 |
| 完工 | 点已到期的一级和二级制造站，`completeUpgradeRoom` 均为 202，服务记录完成 0 间。二级实测请求为 `roomSlotId=slot_25,targetLevel=3`，此时服务端施工等级为 2。同一 PC 分别以原生请求提交正确等级 1、2，原生 DTO 可解码，两次均转为完工，二级容量 24→36。定向请求观察器已还原。 |
| 降级与清理 | 二级设施的降级弹窗列出返还 3 份材料。`degradeRoom` 200，等级 2→1、容量 36→24，进阶加固建材仍为 4。随后从建造图选未清理的 `slot_49`，确认页列出材料 4/1、无人机预览 156/225→160/229。`cleanRoomSlot` 200，日志记录 `UnknownRoomSlot`，同步仍无该槽，库存及无人机保持。 |
| 回收站 | 在 B402 点「收取产物」，`settleRecycleRoom` 200，「获得物资」显示晶体电路 ×1，库存 2→3、产物列表清空。选择库存 7 件且报价 2 小时的固源岩组，确认投入并通过二次确认，`boostRecycleRoom` 200，固源岩组 7→6。读回提效时长 0→7,200 秒、PC 显示 +50%。 |
| 活动室与壁纸 | B206 邀请夜刀，`setPrivateDormOwner` 200，房间归属 `[2]`，夜刀的 `privateRooms` 含 `slot_44`。选「暖调美食壁纸」并保存，`changeDiySolution` 200，家具占用 0→1，其它家具的列表长度保持 11。PC 从 750 预览到 990，保存返回活动室仍显示 990，独立同步的氛围值为 825。 |
| 装扮预设 | 选择首个空预设栏，输入「联调壁纸」保存，`saveDiyPresetSolution` 202，PC 提示「成功保存预设」。同步增加以名称为键的方案，十个可见预设栏仍显示「空」，PC 原生字典里该项的名称为空。用原生 `changePresetName` 请求对编号 1 改名，202、DTO 可解码，服务日志记 `applied=true`，公开预设键保持「联调壁纸」。 |
| 缩略图、装扮等级和音乐 | PC 原生 `getThumbnailUrl` 查询方案编号 1，返回 200 和空 URL 数组。观察器的 DTO 解码失败，服务原始响应可由同一 PC 使用游戏解码配置解析。原生 `upgradeDiyLevel` 202，将 `event.building` 从 `1795911806` 刷到 `1795939200`，兼容 `PlayerDeltaResponse` 的观察器解码未通过。原生 `changeBGM` 200，客户端模型与独立同步均读到「视野-生命流」`bgm_bg_default`，`inUse=true`。 |

设施建设和装扮批的 Unity 错误为 0，`Player.log` 未命中异常检索，网络和错误采集均无丢弃。

### 好友往来、线索与信赖

同一隔离目录固定服务时间 `1795905639`。先用 `dev` 服务为 UID `1`、`2` 建立好友、来访与两张已投递线索，再用同一存档以 `single` 启动 PC，登录 UID `1`。下表只统计 PC 进程内触发的路由。

| 操作 | PC 实测 |
| --- | --- |
| 单人信赖 | 在三个可见气泡各点一次。`gainIntimacy` 202、`gainAssistIntimacy` 202、`confirmPrivateDormIntimacy` 200，伺夜、林、阿米娅分别增加 100、500、93 点信赖。干员与干员组数据一致，三个气泡均清空。 |
| 线索交流 | 打开会客室时自动触发 `getInfoShareReward` 200，显示「本次线索交流活动」，领取已到期的 210 信用，待领奖标志清空。点满板的「解锁线索」触发 `startInfoShare` 202，线索板 7→0，库存 9→2，界面显示「线索交流开启中」，新到期时间为 `1795992039`。 |
| 收取线索 | 从右上角「接收线索」打开列表，在 11 张卡片中定位来自 UID `2` 的莱茵生命线索并单领。`receiveClueToStock` 202，接收库 2→1，自有库存 9→10，到账 15 信用。 |
| 赠送线索 | 打开发送页触发 `getClueFriendList` 200，显示好友及最近收到的 2 条线索。选择自有莱茵生命线索和该好友，`sendClue` 202，己方移除该线索并到账 20 信用，好友接收库读回该线索。 |
| 删除和自动赠送 | 接收库删除控件未处于活动状态，自动赠送入口显示「未持有重复线索」。通过 PC 原生请求对照，`deleteReceiveClue` 202，接收库 1→0。`sendClueAuto` 202，己方库存 2→1、信用 405→425，好友接收库新增该线索。两次响应均可由对应客户端类型解析。 |
| 留言板 | 在会客室调用原生留言板入口，`getMessageBoardContent` 200，页面显示本周来访和「上周未领取的信用 30」。退出预览后点「点击领取」，`confirmMessageBoardReward` 200，到账 30 信用并显示领取结果。按钮仍可点，第二次响应 200，信用保持 375。 |
| 回访和好友留言板 | 从访客详情点进好友基建，`visitBuilding` 202，己方到账 30 信用，对方本周访客记录读到 UID `1`。界面留在原访客详情，当前响应契约只返回 `playerDataDelta`，客户端访问响应还声明 `snapshot` 等字段。随后从 PC 原生留言板入口查 UID `2`，`getOthersMessageBoardContent` 200，页面显示 UID `1` 对应的访客。 |
| 表情 | 在 PC 用原生请求发送访客表情 `building_basic_01`，`sendEmoji` 202，回调可解码，下次可发送时间为 `1795905649`。管理读回在 UID `2` 的本周来访记录中找到 UID `1` 发送的表情。 |

本批覆盖剩余 15 条，基建合计 65/65。操作期间 Unity 错误和错误堆栈各为 0，网络及 Unity 采集均无丢弃。客户端退出时的 DOTween 汇总见[客户端错误日志](#客户端错误日志)。

## 集成战略

从终端待办进入「萨卡兹的无终奇语」，选择普通难度并开始一局，`/rlv2/createGame` 返回 200。客户端显示「选择分队」，原生对局状态为 `INIT`，有 4 项待办、0 件藏品。

分别选择指挥分队和后勤分队并确认，`/rlv2/chooseInitialRelic` 两次均返回 200。页面仍显示「选择分队」，服务端分区保留 `GAME_INIT_RELIC`，藏品仍为空。随后用服务端待选列表中的键 `"1"` 走原生请求，DTO 解码成功，原生待办 4→3、藏品 0→1。界面点击送出的原始 `select` 值仍待确认。原生请求观察器已还原。

回到主题入口后选择放弃，`/rlv2/giveUpGame` 返回 200，客户端进入结束统计。点击统计区触发 `/rlv2/gameSettle`，返回 200，原生对局状态变为 `NONE`。各批均无新增 Unity 错误，`/rlv2` 保留部分状态。

## 保全派驻

两次启动均在热更新就绪后点「开始唤醒」并同步存档。第 12 季测试冻结在 Unix 秒 `1795905639`。隔离档预置荒废灯塔六层清理记录、两张全权委托代理卡和 20 人编队记忆。日达诺夫园区从新建委托开始作战。配件甄选另用首层实测存档派生的夹具，预置第二、三层通过和第四层前的甄选状态。 [全权委托更新公告](https://ak.hypergryph.com/news/1461)

| 玩家操作 | PC 和服务端读回 |
| --- | --- |
| 领取周期任务 | 在「周期任务」领取「通关荒废灯塔」，`seasonMissonsAward` 200，`tower_season12_1.hasRecv` 变为 `true`，到账龙门币 ×20,000、异铁块 ×2。 |
| 一键领取清理记录 | 荒废灯塔的 `layerReward` 200，领奖记录写入第 1 至 6 层，库存增加模组数据块 ×5、数据增补条 ×30、数据增补仪 ×10。周期报酬累计仍为空。 |
| 启用全权委托 | 确认消耗两张代理卡后 `sweepGame` 200，代理卡 2→0，清理结果显示 6/6，数据增补条 +20、数据增补仪 +10，库存和本期累计同步增加。 |
| 开局和元件 | 日达诺夫园区 `createGame` 200，生成六层并进入 `INIT_GOD_CARD`。选「“主动脉”支援系统」后 `initGodCard` 200，记录 `card_tower_21` 并进入 `INIT_BUFF`。前一批在荒废灯塔选战地援护无人机后确认离开，`settleGame` 200，回到可重新开局的入口。 |
| 装备与编队 | 两次确认战术装备均触发 `initGame` 400，停在 `INIT_BUFF`。用八个空装备字段做原生对照后返回 200，服务端与 PC 均进入 `INIT_CARD`。沿用 20 人编队记忆确认阵容，`initCard` 200，待部署队伍和编队记忆均为 20 人。 |
| 部署及战斗 | 两次 `battleStart` 均为 200，加载 `level_lt21_01` 并显示换牌页。首战失败后点继续，`battleFinish` 200，仍为第一层 `STANDBY`。重试击倒 42/42，`battleFinish` 200，第一层通过并进入第二层前的 `RECRUIT`，剩余两轮。 |
| 临时增调 | 选择镜匠并确认，`recruit` 200，编队 20→21，剩余 2→1。下一轮选「无需增调干员」，同路由 200，人数保持 21，轮次 1→0，回到第二层 `STANDBY`。 |
| 配件甄选 | 从终端待办恢复隔离进度，第四层前显示两种导能配件。选「抑制解除模组」，`chooseSubGodCard` 200，PC 原生模型及同步存档均记录 `subtowercard_21_01` 和第四层 `STANDBY`，`outer.pickedGodCard` 记录该配件。 |

战术装备失败响应为 `BAD_REQUEST`，拒绝 `PIONEER="tatical_pioneer_01"`。内容包的先锋装备职业是位值 `512`，战术装备规则通过合并枚举查职业，当前合并表的 `PIONEER` 值为 `10`。空字段对照返回的默认装备同样有错位，`MEDIC` 被写为 `tatical_tank_01`，`PIONEER` 和 `TANK` 留空。 [战术装备规则](../../crates/dtnext-rules/src/game_modes/tower.rs#L299)

## 剿灭作战

在 Unix 秒 `1795905639` 启动隔离档，点击「开始唤醒」并完成同步。从终端的每周合成玉待办打开米诺斯灰石剧场 `camp_r_34`，再从分区的关卡跳转列表选择龙门外环 `camp_02`。夹具预置龙门外环 400 歼灭和对应无助战纪录、当期首项委托可领取、两张常态事务代理卡及周报酬 `1370/1375`。 [全权委托机制](https://prts.wiki/w/%E5%B8%B8%E6%80%81%E4%BA%8B%E5%8A%A1%E4%BB%A3%E7%90%86%E5%8D%A1)

| 玩家操作 | PC 和服务端读回 |
| --- | --- |
| 单领后批量领取突破 | 在龙门外环的作战进度中先领 100 歼灭档，`getBreakReward` 200，首档写入已领取，龙门币增加 5000、初级作战记录增加 5，周上限 1375→1425。关闭到账弹层后点「一键领取」，同路由 200，领取剩余七档。关闭作战进度弹层后，PC 显示「阶段8/8」和周报酬 `1370/1775`。 |
| 领取当期委托 | 点「每周报酬」打开委托列表，领取 200 歼灭项。`getExMissionReward` 200，`exterminateActivity_1` 由 `1` 变为 `2`，PC 显示 `1370/1800`，合成玉余额保持 1570。 |
| 常规全权委托 | 启用全权委托后确认使用一张卡，预览显示按 400 歼灭纪录计算、预计合成玉 330。`battleSweep` 200，代理卡 2→1，理智 853→828，合成玉 1570→1900，龙门币增加 250，结算页周进度升至 1700。 |
| 封顶全权委托 | 再次进确认页，预览显示预计合成玉 100 并标记较低收益档。`battleSweep` 200，代理卡 1→0，理智 828→813，合成玉 1900→2000，龙门币增加 150，PC 显示 `1800/1800`。 |
| 手动作战与撤退 | 返回预览后关闭普通代理指挥，确认编队并开战。`battleStart` 200，实机加载 `level_camp_02`，理智 813→788。部署煌、艾雅法拉、桃金娘和能天使，2 倍速下击溃 8 名敌人后选「放弃行动」。`battleFinish` 200，返还全部 25 理智，本周进度保持 1800，完成次数 0→1。「作战简报」显示 8，关闭简报和结算后回到龙门外环预览。 |

## 生息演算·重启锚点

在 Unix 秒 `1795905639` 启动已通主线 3-8 的隔离档。两次启动均点击「开始唤醒」并完成同步。首次 `changeTopic` 200，`sandbox_2` 初始化为基地一级，默认标准模式，地图开放新基地和 RA-1「起点」。早先置顶再取消置顶均经 `pinTopic` 返回 200，按钮文案从「已添加终端」回到「添加到终端」。重启锚点的本轮新增证据来自以下操作。 [官方主题说明](https://ak.hypergryph.com/ra/relaunchanchor)

| 玩家操作 | PC 和服务端读回 |
| --- | --- |
| 沿引导开启 RA-1 | 点击高亮「开启建设」，`createGame` 返回 HTTP 400，存档未建立行动。本机 2.7.91 的普通关卡请求对象将 `difficultyId` 留为 `null`。契约要求必填字符串，同一隔离服务收到省略难度的请求时返回「请求体格式错误」。改用 PC 原生请求显式传 `""` 后，路由返回 200，开局状态为 `0`、第 1 日、待招募 5 人。原生公共回调通过，行动以同步存档读回确认。 |
| 恢复与初招 | 从地图「继续建设」恢复同一局。选择「精耕细作」后 `chooseBand` 200，保存 `band_farmer` 等级 1，进入初始休整。引导指向的「开始建设」此时仍禁用。通过当前休整页的原生招募入口打开快捷编队，选伊内丝、百炼嘉维尔、赤刃明霄陈、凛御银灰和贝洛内，经两层确认后 `initRecruit` 200，5 个槽位对应局内编号 1 至 5，PC 显示「干员招募完成」。 |
| 开工与终止 | 点高亮「开始建设」，`battleStart` 200，存档状态为 `2`，实机加载 `level_sandbox2_empty`。在卡牌许可地块部署采集基站，PC 提示「采集基站已部署，开始建设」。点击「确认终止」后管理器标记 `QUIT`，战斗控制器仍运行。原生 2 倍速观察到计时 `00:00`，未发 `battleFinish`，服务端仍为状态 `2`。当时主调度器无结束阻塞键、待处理行动和受管敌人，具体停在何处仍待定位。 |
| 复登结束行动 | 正常退出后用同一隔离目录启动，复登保留第 1 日、状态 `2`、五人队伍和倾向。RA-1 预览显示「前往结算」。点击后实际发出 `giveUpGame` 并返回 200，清空当前行动，按钮变回「开启建设」，期间未发 `settleGame`。 |
| 切换模式与打开基地详情 | 在地图切换到辅助建设模式后再回标准，`switchMode` 两次 200，存档依次读到 `sandbox_2_mode_safe` 和 `sandbox_2_mode_normal`。打开罗德岛新基地详情时，一级基地的「进入新基地」处于禁用状态。 |

## 客户端错误日志

- 邮箱夹具初次使用自定义发件人 `本地审计`。虽然 `/mail/listMailBox` 返回 200，Unity 仍为三封邮件各报一次 `[LoadMailSenderInfo] Mail sender not found for id [本地审计]`。堆栈位于 `DataConvertUtil.LoadMailSenderInfo → MailItemViewModel.LoadViewModel`，见 Unity 事件 213、215、217，`Player.log` 中有相同记录。
- 已用资源表 `display_meta_table.MailSenderData.SenderDict` 确认 `rhodes_island` 是当前版本罗德岛的发件人标识。新夹具使用该标识后，客户端正常显示「罗德岛」，从打开收件箱到领取、删除和查收藏各批均无新增 Unity 错误。
- 删除预设 4 的真实回调为 `proceed`，原生 DTO 可解析，Unity 错误数为 0。服务日志记录 `changed=true`，管理端分区读回与 PC C# 字典读回不一致。规则整分区回送 `modified.charRotation`，没有 `deleted.charRotation.preset` 删键标记。原生界面的额外删除回调仍待验证。
- 标准池 `NORM_79_0_4` 的「查看详情」返回 HTTP 500，PC 显示「与神经网络断开连接，请重新登录」，Unity 错误数为 0。隔离 HTTP 读请求也返回 `INTERNAL_ERROR`。运行配置加载 453 条详情，`data/gacha/gacha_detail_table.json` 缺这个可见卡池，当前规则在缺详情时返回内部错误。
- 从终端待办进入剿灭时，Unity 和 `Player.log` 均记录 `view not found fot stage [camp_r_34]`。主要堆栈为 `CampaignWorldView.GetStageView → CampaignPage.CameraFocusStage → CampaignPage._EventOnWorldViewInited`。这一入口未触发 `/campaignV2` 业务路由。当前包的轮换期选中米诺斯的 `camp_r_34`，发布清单包含地图预览和战斗资源。手动快速切换到龙门外环可打开作战预览，自动聚焦的阶段视图仍待定位。
- 从首页打开终端后，在引导完成前直接跳到关卡预览，继续引导时两次复现 `[Tutorial] Can not find target which is tagged "tutorial": [mix_story_layout] during script [obt/guide/stage/chapter3in1]`，随后各报一次 `NullReferenceException`。堆栈在 `AVGTutorialPanel._SetButtonTarget` 和 `AVGController.DoExecuteCommands`，Unity 事件 187、189、262、264 与当时的 `Player.log` 一致。重新打开终端并留在对应页面，能按高亮进入曲谱及乐章收录并完成引导，Unity 错误为 0。
- 点「2026感谢庆典物资补给」触发 `/depot/getMaterialVoucherDetail` 200，独立读回确认响应为 `{"info":null}`。PC 弹出「与神经网络断开连接，请重新登录」，确认后重新登录，Unity 错误为 0。当前运行配置和内置池均缺该物品的详情。同一客户端的原生请求仍可把该实例存入、取出各 2 个，DTO 可解析，数量和时效均按预期回读。改用有详情池的「罗德岛物资补给VII」后，存入、取出和开启的界面流程都成功。
- 随机干员券用完返回旧详情后，「使用」仍可点击。再次点击触发 `useCharGachaVoucher` 200，库存保持 0、煌的信物保持 2，未再次揭晓，也未显示明确的库存提示。仓库凭证和普通通关续测的 Unity 错误均为 0。
- 首批网络事件无丢弃，后段桥事件缓存滚动。对应进程的 `Player.log` 另核到剿灭入口一条、测试发件人三条。仓库对照进程的 Unity 采集器累计为 0。
- 剧情、蚀刻章和个人资料的续测进程累计有 5 条错误及对应堆栈。生日夹具保存了 `status.birthday={month:0,day:0}`，三次返回主页时 `BirthdayUtil.GetCurrYearBirthdaySyncTs` 报 `ArgumentOutOfRangeException`，见事件 134、201、224。绑定合法日期后，返回主页的 `syncStatus` 正常返回 200，未再出现日期异常。
- 初次蚀刻章摆放通过编辑器模型设在 `[0,0]`。保存页仍提示成功，但名片和蚀刻章入口延迟报 `[MedalDIYGroup] invalid DIY detected`，见事件 193、195。该坐标未通过客户端框格校验。改用 `[8,10]` 后，两处展示均正常。两类异常在 `Player.log` 中均有对应记录。该进程的网络与 Unity 采集均无丢弃。
- 名片查询的初次解码失败来自原生观察工具。该工具改用游戏网络的日期转换配置，并恢复 `nameCard` 已知列表字段在 Lua 回调中丢失的空数组形状。独立读取服务原始响应后，用相同的游戏解码配置验证成功。正文较长时可只读回调、解码与请求事实。
- 干员养成首个进程在芬的技能操作后，通过 `UIPageController.ClosePage` 快速退回列表并打开德克萨斯，触发一次 `NullReferenceException`。堆栈是 `StateEnginePage.get_stateEngine → StateEnginePage.OnStop → UIPageController._AddTop`，见 Unity 事件 134、135 和轮转后的 `Player-prev.log` 第 95 行。转场标志一直为 true，点返回未解除。关闭该客户端并保留同一隔离服务，重新唤醒后已完成的养成和星标保留。第二个进程用原生返回或主页菜单导航，编队、模组、密录及悖论等批次未再出错，累计 Unity 错误为 0，网络与错误事件无丢弃。
- 采购中心时装页两次触发 `[Shop] Missing Portrait : char_225_haak_nian#5`。首次切页和返回大厅后重进均复现，对应的 `getSkinGoodList` 均为 200，其余时装名称继续显示。主要堆栈为 `CharacterUtil.LoadShopSkinPortrait → SkinShopPerItemView.Render → SkinShopListAdapter.UpdateView`。Unity 事件 186、187、290、291 与该进程 `Player.log` 第 92、108 行一致。这一进程共两条错误、两条堆栈，网络和 Unity 采集无丢弃。
- 高级凭证和通用凭证列表均返回 200，但过期商品显示「剩余-14401分钟」「剩余-4321分钟」，重新进入后倒计时继续减少。按服务器时间核对原始列表，高级区 54 条中有 16 条已过期，通用区 38 条中有 3 条已过期。进入列表期间 Unity 错误数为 0。
- 冻结在 2026-05-14 的 PC 2.7.91 首次登录和确认提示后的重登均返回 200。两次回大厅都弹出「数据更新失败，请重新登录」。`act59sign`、`act15pray`、`act3access`、`act3video` 和 `act4mainss` 缺活动图标资源，堆栈在 `ActivityTopBarView._RenderBasicInfo` 或 `HomeActTabOnBattle._LoadEntryIcon`。Unity 共 20 条错误及 20 条堆栈，和对应进程的 `Player.log` 一致。两次登录和后续三次原生写请求的网络与 Unity 采集无丢弃，写请求本身无新增 Unity 错误。
- 基建制造的零份量换配方和取下黑钢线索均返回 200，现场仍显示原配方和原线索。前者服务端收到空配方后未应用，后者原始同步中已移除黑钢，PC 模型保留旧键。两次均无 Unity 错误。
- 基建训练室遇到「已专三且待领取」的旧存档，聚焦训练室时报一次 `Tiny Specialized Not Found, Specialized Lvl 4`，领取响应后又报两次。Unity 事件为 131、136、138，各有对应堆栈，出自 `DataConvertUtil.GetTinySpecializedPic → BuildingFloatTrainingView.InitData`，该进程 `Player.log` 第 108、129、148 行复现相同消息。服务记录 `applied=false`、`MaxLevel`，真实专精等级保持 3。专二待领取的对照进程正确结算到专三，后续开启另一技能训练也无错误。两进程的网络和 Unity 采集均无丢弃。
- 基建好友往来批的 `Player.log` 第 138–141 行在 `DOTweenComponent.OnDestroy` 输出安全模式汇总，记录 1 次 `missing target or field`，汇总仅提供类别和次数。回访停留在详情页时，Unity 未记录错误或堆栈。
- 好友域操作期间 Unity 错误与堆栈均为 0，采集无丢弃。退出后 `Player.log` 未命中异常检索。原生 `getFriendList` 的原始响应在同一 PC 的游戏解码器中通过，观察器在将空数组重新编码为对象后解码失败。修正数组形状后，`getFriendList`、`getFriendRequestList` 和 `searchPlayer` 的原生回调及 DTO 解码均通过。
- 名片与主线续测在操作期间各有 0 条 Unity 错误和堆栈。名片进程退出后的 `Player.log` 未命中异常检索。主线进程的 `Player.log` 第 168–171 行在 `DOTweenComponent.OnDestroy` 汇总 3 次 `missing target or field`，仅记录类别和次数。
- 任务和账号批两轮进程的 Unity 错误均为 0，`Player.log` 未命中异常检索，网络和 Unity 采集无丢弃。无效账号令牌的 401 记录在网络事件中。
- 保全派驻两轮进程的 Unity 错误和堆栈均为 0，退出后的 `Player.log` 均未命中异常检索，网络和 Unity 采集无丢弃。战术装备两次界面确认的 HTTP 400 对应首轮请求事件 47、49，原生请求对照事件 51 也返回 400。
- 剿灭续测从终端进入、两次全权委托返回和手动结算返回时，各有一条 `view not found fot stage [camp_r_33]`。Unity 事件为 48、77、92、157，对应该进程 `Player.log` 第 95、136、177、275 行，仍由 `CampaignPage._EventOnWorldViewInited → CameraFocusStage → CampaignWorldView.GetStageView` 触发。灰石剧场和龙门外环的预览均可正常打开。
- 同轮手动撤退进入结算后，Unity 事件 133 和 `Player.log` 第 240 行均为 `Failed to load the old BattleLog of camp_02 but it should be there.`，来自 `CampaignSaveBattleLogViewController.OpenCampaignSaveBattleLogPanel → BattleFinishSceneManager._DealWithAutoBattle` 所在调用链。隔离种子继承了 `hasBattleReplay=1`，客户端在本轮未能加载对应旧录像。作战简报、理智返还和返回预览均完成。剿灭进程累计 5 条 Unity 错误和 5 条堆栈，网络和 Unity 采集无丢弃。
- 重启锚点两次进程的 Unity 错误和堆栈均为 0，采集无丢弃。首次进程退出时，轮转后的 `Player-prev.log` 第 200–204 行记录 `DOTweenComponent.OnDestroy` 的安全模式汇总，共 2 次 `missing target or field` 和 159 次回调错误。汇总提供类别和次数，终止停滞尚无对应的单项堆栈。复登进程退出后的 `Player.log` 未命中异常检索。

## 其余路由的证据边界

契约的 `client_surface` 由生成器按入口形状给出，未记录当前 PC 可访问的版本和开放期。管理路由和外部支付回调属于独立入口，陈列室缩略图、ArkHub 像素图可在对应界面用原生加载取证。危机合约 V1、符文活动及旧卫戍协议入口需要同期客户端、内容或开放窗口，现行 PC 观察不能替代这些历史链路。好友互操作等场景还需要对应隔离夹具。

## 收尾

各批的隔离服务和所属 PC 客户端已正常退出。通关与凭证批在同一隔离服务内使用三次客户端启动，进程退出码均为 0。游戏插件配置按启动前备份逐字节恢复，测试端口已释放，隔离存档、凭证夹具、启动副本和临时日志已清理。各批没有保存截图，客户端日志按应用原有方式轮转。

迭代流程见 [PC 玩家操作](workflow.md#pc-玩家操作)。
