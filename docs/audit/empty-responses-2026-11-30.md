# 服务端空响应审计（2026-11-30）

> **当前对照（2026-12-09）**：823／827 是当时的契约数；现有 828 条，不等于每条业务完整。基建缩略图已按配置 ID 真实查询并填位，旧固定空列表结论已过时。回归预览、App Store 与固定兼容分支见[现状复核](../roadmap.md#文档未接项复核)。

范围：DoctorateNext 的游戏 HTTP 接口、管理面、资源与插件下载、支付回调；逐层检查入口、响应编码和业务逻辑中的空值候选。这是静态审计加本地 PC 客户端回归，不是在一个存档上盲跑所有写接口；活动、iOS 支付、权限和存档分支仍需对应夹具。

## 路由基线

- 契约共 823 项（819 POST、4 GET），全部标记 implemented，但这个标记表示已接入分发，不代表行为完整。固定成功码：794 项 200，29 项 202。
- 436 项显式布局有业务字段，274 项布局仅含协议字段（如 delta、result、push），113 项没有显式布局（例如二进制下载、手写 JSON 或通用编码）。没有显式零字段布局；以上不是空壳计数。
- 沿分发路径判断四种形态：零字节 HTTP body、空 JSON（{} / [] / null）、只有成功标记或空增量、业务字段固定为空。另列无路由 404，不与空响应混计。

## 确认的空壳与降级行为

| 优先级 | 路由 | 现状与后续建议 |
| --- | --- | --- |
| 高 | `/pay/createOrderAppstore`、`/pay/confirmOrderAppstore`、`/pay/confirmOrderAppstoreNew` | 请求解析后共用 `PAY_APPSTORE_STUB`，固定 result=0 和空增量，没有订单、验单或发货。未支持时应按 iOS 客户端约定明确拒绝，不能把假成功当作付款已完成。不是微信或支付宝路径。 |
| 中 | `/backflowv2/getShowDetail` | 固定 result=0、`shopInfo:{ }`。兼容原生客户端、防止之前的 404，但不会展示生息演算回归商店奖励预览；后续按请求商店 ID 查真实预览数据。 |
| 中 | `/building/getThumbnailUrl` | 当前为 `url:[]` 加 delta；处理器没有读取缩略图数据。不等同于已有条件处理的图库缩略图下载。先用含真实缩略图的基建夹具验证字段。 |
| 中 | `/admin/getVersion` | 固定 status=0、result=0，没有输出版本。核对消费者后，接到受控的实际构建版本。 |
| 中 | `/admin/cheat` | 固定 status=0、result=0，不执行命令；保留禁用，不应把它改成可任意写数据的端点。按客户端协议改成明确拒绝，或只使用已授权的独立管理入口。 |
| 低 | `/invite/refreshInviteList` | 已知活动有实际分发；不匹配任何活动的分支固定空增量。需要抓取客户端邀请类型，否则不能把这个分支当成所有邀请都缺实现。 |
| 兼容 | `/captcha/v1/register`、`/online/v1/loginout` | 前者只返回 status=0/msg=OK，不签发验证码；后者只回 result=0，不撤销会话。属于兼容确认，不证明真实验证码或登出撤销已实现。 |
| 兼容 | `/online/v1/ping` | 固定允许在线的心跳值，有约定字段，不是零字节响应；没有实际时长策略。 |

证据：`crates/dtnext-net/src/server.rs`（上述路由与常量）、`crates/dtnext-shard/src/player/building/workshop.rs`（基建缩略图）。

## 明确排除的正常空响应

- 资源、插件的 HEAD、304、范围错误等不必有正文；微信回调处理成功使用 204。这些不能批量改为 JSON。入口：`assets/mod.rs`、`plugin_delivery.rs`、`external_pay/mod.rs`。
- 查询无数据、未发放额外物品、无新增通知，或已处理/无变化的操作可以返回空列表、空 delta。确认奖励必须同时验证真实发放、持久化与重复请求，不靠 result=0 单独判断。
- `/account/syncStatus` 的 `result:{ }` 是固定协议字段，其余时间、push 与玩家增量仍动态编码。
- 卫戍协议多条响应的 `pushMessage:[]` 不等于空壳；例如举报路径仍验证结算成员、原因并记录举报。多人 v2/v3 的部分规则返回 {}，网络/分片层补充状态或队伍数据。
- 战斗结算的空外壳用于无效、拒绝或防重复分支。未开始战斗没有可领取的奖励，不应把空壳一律改成发奖。
- 分片层 `tower_bytes(Vec::new())`、`ShardReply` 的空字节多为同步前的内部刷新/持久化确认。按调用点检查其是否真的写入 HTTP 响应，不单独计为客户端缺口。

## 回归模块专项

- 已抓到并修复：`/backflowv2/getDisposableReward`。2.7.91 原生欢迎弹窗请求；首次返回真实 `items` 与玩家增量，与本地 `/backflow/claim` 的 once 共用防重。隔离真实数据包验证：第一次发放 7 条，重复请求或经另一入口重试均无额外发放，未认证 401、无效请求 400。
- 审计后续：PC 原生签到复现 `/backflowv2/getSignInReward` 404；与 `/backflowv2/autoGetReward`、`/backflowv2/getMissionReward`、`/backflowv2/getPointReward` 一并接入，契约更新为 827 项。四个入口执行实际领取事务，不是空成功回执。

回归顺序：登录与公告 → 欢迎礼 → 签到、任务、积分、自动领取分别按资格和已领取/未领取复测 → 与正常支付的未开通、已支付、重试场景分别验证。
