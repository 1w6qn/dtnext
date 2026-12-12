# 邮箱与邮件夹：客户端路由复核（第六批，2026-11-30）

范围：全部 5 条 `/mail/` 与 `/mailCollection/getList`，均为已实现、需会话鉴权的 POST。PC 2.7.91 的服务路径和 RVA 来自[路由总表](client-route-index.csv)，成功流程取自[同版 PC 历史 UI 记录](pc-client-routes-2026-11-28.md#L50)及[早期隔离验证](mail-2026-11-16.md)。本次复核读取当前实现，没有用现用账号领信、删信或触发投递。以下区分历史实机、读取源码确认和未核实的官服语义。

## 服务端问题

1. **P1 · 后台系统邮件与积分折返邮件用了显示名，不是原生发件人 ID。** 此前用自定义发件人「本地审计」时，三封邮件虽然 `listMailBox` 返回 200，PC 仍在 `DataConvertUtil.LoadMailSenderInfo → MailItemViewModel.LoadViewModel` 报 `Mail sender not found`。同版 `MailSenderData.SenderDict` 的罗德岛 ID 是 `rhodes_island`，按这个 ID 重测后显示「罗德岛」，领取、删除和收藏均正常。当前[后台投递](../../crates/dtnext-shard/src/mail/operator.rs#L180)与[积分折返](../../crates/dtnext-shard/src/mail.rs#L115)仍硬编码 `from: "罗德岛"`；[列表投影](../../crates/dtnext-shard/src/mail.rs#L236)只去除独立收藏详情，不会把显示名转为资源 ID。这是当前两个生产路径的同类配置错误；本批未单独用新发的这两类信再触发。建议两处统一用稳定资源 ID、只对已核实的旧存档别名做读取兼容，并用实际后台投递走一次原生收件与领取。[历史错误和修正证据](pc-client-routes-2026-11-28.md#L312)。
2. **P2 · 单封请求未领取时也回成功，客户端无法区分失效或重复。** `receiveMail` 对过期、已领、ID 或类别不匹配、不支持的问卷一律发 HTTP 200、`result:0,items:[]`、空增量，实际不发奖；无附件普通邮件成功标已读时也可合法返回同样的奖励形状。此行为已由[旧隔离边界检查](mail-2026-11-16.md#验证结果)与[当前分片处理](../../crates/dtnext-shard/src/mail.rs#L254)印证。不能用「有没有 items」判断标记是否成功，已过期附件在 PC 上具体是无提示还是别的回调尚未实测。建议先取同版过期／重复样本确定业务码及刷新行为，保留批领与并发重试的幂等保证，再让可修复失败能被 UI 区分。
3. **P2 · 邮箱元数据忽略请求 `from`，过期未领仍会被报告为有附件。** [网络入口](../../crates/dtnext-net/src/server.rs#L2733)解析后弃用 `from`；[meta_list](../../crates/dtnext-rules/src/mail.rs#L427)遍历全量邮箱，`hasItem` 仅依据附件数量和是否领取，未检查过期。2.7.91 原生 `MailMetaInfo` 恰无 `expireAt`；只有完整邮件体有过期时间，不能认为客户端在元信息阶段可以靠该字段过滤。当前 `from` 的官服增量语义、客户端最终红点是否因过期旧信持续，以及正式服是否也发送过期元数据均未取证；不先假定 `from` 必定为时间戳，也不建议删掉确有历史意义的记录。优先验收「仅剩过期附件」与「不同 from」两组。

### 与旧报告相比

- 收藏已按玩家收件历史与账本计算，不是全目录解锁；原邮件可删而收藏仍保留。旧审计的「`extra` 固定空」已不适用：当前[收藏详情合并](../../crates/dtnext-shard/src/mail.rs#L350)从已拥有的 `archiveExtra` 或存档读入匹配 ID、类型 0..=2 的条目，再随 `extra` 输出；无可信配置才为空。该新增非空路径在本批仅做源码复核。官服精确解锁时机及运营数据来源仍未确认。
- 邮件领取使用同一 redb Immediate 事务保存资产、邮箱、收藏和玩家恢复边界；旧版「先发一项、后失败」已经由隔离验证排除，不能当本轮新缺陷。另，`mail_meta` 和 `mail_list` 虽在客户端是读取，服务端会经 `mail_ensure_row` 初始化首次邮箱及处理到期活动积分的待发折返；不等于绝对无写入，邮件夹直接用 `mail_row` 而非这一入口。
- 问卷展示与普通奖励是不同流程。详情点答卷走相邻域 `/survey/startSurvey`（`HomeMailDetailState._SendReceiveSurveyService @ 0x1ee02f0`）；问卷 URL 路由及提交/回调不计入本批，不能由上下游 200 推断已答卷。2.7.91 的原生一键领取构造器只接收个人/系统两组，服务端兼容第三组字段但不领取问卷。

## 逐条路由

`*` 为本仓契约必填，`Δ` 为 `playerDataDelta`。表内 RVAs 对应 PC 2.7.91；旧反编译树仅补充方法语义，不当成当前地址或实际操作。普通 ID 为整数、问卷 ID 为字符串。

| 路由 | 客户端入口与触发条件 | 输入 → 输出 | UI 与证据 | 服务端代码 |
|---|---|---|---|---|
| `/mail/getMetaInfoList` | 进入收件箱，或关闭需要更新列表的详情；`HomeMailState._LoadMetaData @ 0x1ee80e0`、`HomeMailDetailState.DismissSelfWithRefreshMetaInfo @ 0x1edecb0` | `from` 可省（当前忽略）→ plain `result:[{mailId,surveyMailId,state,createTime,hasItem,type}]`，无 Δ | 历史 PC 实机：空箱为「没有新邮件」，有信时下接详情批拉取；日期可由原生日期转换器解析。此步不返回主题、正文、过期时间及附件明细。 | [网络](../../crates/dtnext-net/src/server.rs#L2733) · [分片](../../crates/dtnext-shard/src/mail.rs#L211) · [投影](../../crates/dtnext-rules/src/mail.rs#L427) |
| `/mail/listMailBox` | 取得元信息后索取邮件本体；问卷状态核对也引用该路由；`HomeMailState._SendListMailBoxService @ 0x1ee8570`、`HomeMailDetailState._OnEnsureSurveyState @ 0x1edf9a0` | `mailIdList,sysMailIdList,surveyMailIdList` → `mailList,surveyMailList,Δ`（正常空增量）；三组都为空则两列表为空 | 历史 PC 实机：三封有效发件人的信可列出，展示主题、发件人、正文、附件及时间；未知发件人曾报错，见问题 1。问卷用独立列表，与普通信分开解析，不表示问卷已提交。 | [网络](../../crates/dtnext-net/src/server.rs#L2748) · [分片](../../crates/dtnext-shard/src/mail.rs#L226) · [按类别查找](../../crates/dtnext-rules/src/mail.rs#L450) |
| `/mail/receiveMail` | 普通邮件详情领取；旧原生方法体表明无附件的未读普通信进入详情也可调用以标记阅读；`HomeMailDetailState._SendReceiveMailService @ 0x1ee0100`、`HomeMailState.EventOnMailClick @ 0x1ee6c10`、`HomeMailState._SendReceiveMailService @ 0x1ee8eb0` | `mailId*,type` → `result,items,Δ`；若有新收藏可附 `pushMessage`；`type` 缺省/null、0/1/2、对应枚举名或数字字符串均能解析，问卷不通过此入口领取 | 历史 PC 实机：详情单领后龙门币 +3；早期原生解码覆盖空信标已读、角色附件 `charGet` 和收藏。已领/过期/错 ID 是成功空回包而不是发奖，见问题 2。 | [网络](../../crates/dtnext-net/src/server.rs#L2765) · [分片](../../crates/dtnext-shard/src/mail.rs#L254) · [规则](../../crates/dtnext-rules/src/mail.rs#L469) |
| `/mail/receiveAllMail` | 收件箱点「一键领取」；`HomeMailState._SendReceiveAllMailService @ 0x1ee8a80` | `mailIdList,sysMailIdList,surveyMailIdList` → `items,Δ`，不发问卷；匹配范围内跳过过期/已领，有新收藏可附 `pushMessage` | 历史 PC 实机：一键领取再增加龙门币 12；普通同类附件合并，干员保留独立获取明细。历史并发单领/批领只发一次。 | [网络](../../crates/dtnext-net/src/server.rs#L2784) · [分片](../../crates/dtnext-shard/src/mail.rs#L276) · [规则](../../crates/dtnext-rules/src/mail.rs#L496) |
| `/mail/removeAllReceivedMail` | 收件箱点「删除已读邮件」；`HomeMailState._SendRemoveAllReceivedMailService @ 0x1ee90a0` | 三组 ID → `Δ`，不带删除数；仅删除列表命中的已读/已领且无未领附件者 | 历史 PC 实机：领完点击删除，列表回到空，余额不变；早期隔离验证保留未读空信、未领附件和已获收藏。问卷 ID 可参与匹配，问卷完成如何入状态不由此路由处理。 | [网络](../../crates/dtnext-net/src/server.rs#L2802) · [分片](../../crates/dtnext-shard/src/mail.rs#L299) · [规则](../../crates/dtnext-rules/src/mail.rs#L543) |
| `/mailCollection/getList` | 点「邮件夹」进入；`HomeMailArchiveState.OnEnter @ 0x1edddd0`，旧方法体 `_OnGetListProceed` 对应消费者通过 `LoadData` 取收藏和详情 | 无业务字段 → plain `collections:[id],extra:[MailArchiveItemData]`，原生映射成 `unlockIdList,extraData`；无 Δ | 历史 PC 实机：空档邮件夹为空，读领有收藏的邮件再从收件箱删去，仍能看到「来自塔露拉的赠礼」。非空 `extra` 为当前代码确认，不是这次原生复测结果。 | [网络](../../crates/dtnext-net/src/server.rs#L3405) · [分片](../../crates/dtnext-shard/src/mail.rs#L545) · [当前非空详情设计](../design.md#收藏邮件详情) |

原生结构额外来源：本机 PC 2.7.91 `dump.cs` 约 130045（元信息）、130110–130160（普通和问卷本体）、130221–130280（单领/删除/批领）、130304–130362（元信息请求、请求构造器、收藏 DTO）。这些声明证明字段与方法，而不证明官服内部筛选策略。

## 第六批复核修复

- 后台定向系统邮件和活动积分折返统一写入原生资源 ID `rhodes_island`。已存系统邮件若仍使用已知旧值「罗德岛」，仅在玩家读取时投影为资源 ID；不改邮件账本、其他邮件类型或未知发件人。
- 元信息保留过期邮件和阅读状态，只隐藏过期未领附件的 `hasItem` 可领标记；正文与附件记录仍可读，过期领取仍不发货。未自定 `from` 游标语义或 `receiveMail` 的业务失败码。
- 隔离回环服务验证：真实后台预览、投递、列表回读、首领与重复领取；积分折返邮件出箱；旧系统发件人别名、个人与其他发件人保持边界；过期时元信息不标可领，正文仍保留，领取为空。离线构建通过；未改现用账号，未重跑原生客户端页面。
