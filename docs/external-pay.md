# 外部支付

默认关闭。启用后，可通过微信 Native 扫码支付或支付宝电脑网站收银台购买在售的现金包、礼包和符合条件的常规月卡。需自己的商户号、产品签约和合法的收款权限。本功能不接官服商户，也不改原版游戏客户端的 SDK 收银台。

## 配置

合并 [配置示例](../config/external-pay.example.toml) 到使用的服务端 TOML；只启用一个渠道时删掉另一个渠道子表。配置路径相对服务进程的工作目录。必须使用单账号模式、规范数字 UID，配置分片持久化，关闭免费现金购买。现有游戏登录是本地开发模式，不可当作公网身份认证；**反向代理只对公网开放两个回调路径，不要把游戏端口、管理端口或下单/查单 API 直接暴露到公网。**

- 公网 HTTPS 回调域名只填源站，不附带路径或参数；代理保留原始字节及微信签名请求头。
- 管理者自生成独立、随机且至少 32 字符的下单凭据（URL 安全字符），通过配置指定的环境变量提供。仅信任的调用端可持有，不要写入分发客户端。
- 微信：绑定商户号与 AppID，开通 Native，填写商户证书序列号、RSA 商户私钥、**微信支付公钥 ID 和对应公钥**（不是商户证书或自己的公钥），通过环境变量提供 32 字节 API v3 密钥。该实现使用微信支付公钥模式。
- 支付宝：开通电脑网站支付，填写直连应用 AppID、收款账号 PID（seller_id）、应用 RSA 私钥及支付宝公钥（非应用公钥）。沙箱环境与生产凭据不混用；配置里的 sandbox=true 仅使用沙箱网关。
- 私钥只放在服务账号可读的 PEM 文件中（例如 PKCS#8 私钥和 SPKI 公钥）；不提交到 Git，不粘贴到聊天或终端历史。轮换密钥时保存旧订单的商户身份和待清算记录。
- prices_cents 是逐商品位核价清单，必须与服务端商品表价格一致；客户端不提供金额。改价只影响新订单。保留旧商品的发货配置，直至确认历史已付款订单全部发完。

协议来源：[微信下单](https://pay.wechatpay.cn/doc/v3/merchant/4012791877)、[微信查单](https://pay.wechatpay.cn/doc/v3/merchant/4012791880)、[微信回调](https://pay.wechatpay.cn/doc/v3/merchant/4012791882)、[支付宝页面支付 SDK](https://github.com/alipay/alipay-sdk-nodejs-all#pageexecute-示例代码)、[支付宝查询](https://aipay.alipay.com/docs/subscribe/api-list/other-basic-interfaces/alipay-trade-query.html)。

## 调用

| 请求 | 鉴权与输入 | 结果 |
| --- | --- | --- |
| POST /pay/external/create | 游戏 uid / secret 请求头 + Authorization: Bearer <独立支付凭据>；JSON channel（wechat 或 alipay）、storeId、goodId、requestId | orderId、amountCents、currency、expiresAt；微信 codeUrl 交给可信前端在本地转二维码，支付宝 checkoutUrl 交用户打开收银台。不要将链接交给第三方二维码服务。 |
| POST /pay/external/status | 同上；JSON orderId | created / paid / delivered / expired。创建态主动对账，已付款但未发货时重试发货。建议前端可见时按 5–10 秒间隔查询，过期后停止自动轮询。 |
| POST /pay/external/notify/wechat | 微信签名头和原始 JSON | 验签与解密后核对商户、应用、交易及订单金额；有效返回 204。 |
| POST /pay/external/notify/alipay | 支付宝签名的原始表单 | 核对同一商户与订单；有效返回纯文本 success。 |

创建前先用当前存档预检商品能否发货。相同用户与 requestId 只能重试同一订单，不能改商品或渠道。支付链接有效期 15 分钟，超时不再签发，但仍接收真实的晚到成功通知。网络失败的 502 携带已落盘的 orderId；可以复用原 requestId 重试。付款状态由签名通过的网关回调或查单写入；付款与发货分别可追踪，发货和发货标记在同一分片事务，重试不重复发放。现有游戏 /pay/confirmOrder 不信任客户端自报付款，也不能让未付款的外部订单发货。

如已付款但状态一直是 paid，先检查商品表/礼品条件并修复服务配置，再用 status 重试。不要手工把数据库改成已发货。建议保留对账与退款的商户后台操作权限；本实现不自动退款、不关闭网关交易，也未提供商户资金报表。运行中的分片数应保持稳定，否则现有订单号路由与玩家状态不再匹配。
