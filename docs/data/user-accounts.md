# 自管账号：短信、实名和协议

账号注册和游戏角色创建是两步。根据[鹰角通行证隐私政策](https://user.hypergryph.com/protocol/plain/privacy)和[明日方舟隐私政策](https://user.hypergryph.com/protocol/plain/ak/privacy)，通行证用手机号、验证码和密码注册；通行证注册本身与游戏要求的实名认证分开。官方维护公告也分别列出注册和创建角色（例如[12 月 2 日公告](https://ak.hypergryph.com/news/6239)）。DTNext 只实现本地账号和游戏角色，不替官方注册或复制官方凭据。

`single` / `dev` 保持原来的开发鉴权。要用独立的手机号账号，请选择自管的 `managed` 模式：

```toml
auth_mode = "managed"
listen = "127.0.0.1:8443"
log_dir = "data/managed/shards"

[user_accounts]
store_path = "data/managed/accounts.redb"
pepper_env = "DTNEXT_ACCOUNT_PEPPER"
gateway_url = "https://accounts.example/internal/"
gateway_token_env = "DTNEXT_ACCOUNT_GATEWAY_TOKEN"
agreement_version = 1
require_identity = true
```

- `store_path` 必须是独立数据库，不要指向配置或玩家分片库。用密码管理器生成至少 32 字节的随机 pepper 和网关令牌，通过所列环境变量注入；备份 pepper，改变它会导致原库无法打开。公网请在回环监听前配置 TLS 反代，管理及账号网关端口不得直接暴露；反代还应按来源限制注册、登录和发码接口。账号与游戏登录路由不进入管理抓包环，外部抓包导入也跳过这些路由；反代和网关同样不应记录正文。
- 运营方提供两个 Bearer 鉴权的 JSON POST 接口。DoctorateNext 不连接鹰角账号服务，也不附带短信或实名认证供应商密钥和商户适配器。HTTPS 必须使用有效证书；仅允许数字回环 HTTP 作本地网关。
  - `sms/send`：`{"phone":"<手机号>","purpose":0,"code":"<6 位验证码>","expiresIn":300}`。提交给短信供应商后返回 2xx；失败返回非 2xx。验证码不放进客户端响应。用途：0 注册、1 登录、101 新手机号、102 改密、103 原手机号。验证码单用途、使用后失效，最多尝试 5 次，并限制发码频率。
  - `identity/verify`：`{"name":"<姓名>","idCardNum":"<18 位号码>"}`。返回 `{"verified":true,"isMinor":false}` 仅当供应商确认为本人并确认年龄类别，否则返回 `{"verified":false}` 或非 2xx。按最小必要处理，不在 DoctorateNext 数据库保存姓名、证件号码或原始手机号。网关不应接收密码、游戏会话或玩家存档。
- `checkIdCard` 只检查日期、格式和校验位并计算年龄，不代表已实名。只有 `authenticateUserIdentity` 得到网关核验通过才更新账号。启用实名要求时，未核验账号不能换取游戏会话；已核验未成年账号也不能进入游戏，本实现不提供未成年人时段/时长服务。
- `register` 需要注册码；`loginBySmsCode` 需要独立登录码。原 `/user/login` 在此模式使用手机号和密码，`/user/auth` 返回账号当前状态。开发 secret 和游客入口在此模式不可用。会话有效期 24 小时，服务重启需重新登录；`/account/login` 和游戏请求不能使用其他账号的 token。
- `changePhoneCheck` 校验账号会话；`changePhone` 要求原号码和新号码的两枚验证码，不能占用已绑定号码。改密使用发送到当前号码的专用验证码，改密和换号均撤销其他会话。协议仅为本服务协议；调整 `agreement_version` 后须重新确认，`updateAgreement` 持久化当前版本，不向官方服务提交。
- 奇象巡展的 TCP 会话绑定初次登录使用的游戏会话。源会话登出、被撤销或到期时，现有连接和重连凭据随之失效。
- 账号及索引使用独立 redb 事务；密码存带唯一随机盐的 PBKDF2-SHA256。验证码和会话为进程内短期状态，不写入玩家 WAL。生产使用前请用自己的供应商和客户端完成联调，确认短信模板、身份服务、协议文本及地区适用性。


## 管理员开通账号（无短信网关）

保留 `auth_mode = "managed"`，在 `[user_accounts]` 显式设置 `provisioned_only = true` 和 `require_identity = false`，不配置网关。两种模式不共用同一个账号库。

停服后，在具备该实例配置、pepper 和数据目录权限的环境运行 `dtnext --config /path/to/server.toml --provision-account`。从标准输入提供 `{"account":"11 位登录编号","password":"12 到 16 字节的强密码"}`。编号沿用客户端手机号格式；密码使用字母、数字和受支持符号。不要把密码放到命令行、环境变量、历史记录或持久文件。命令只输出新 UID，重复编号拒绝。开通完成后重启服务。

玩家用密码登录并确认协议。不开放注册、短信、游客、在线改密、换绑或身份核验；不会把未核验账号标为实名。管理员负责准入及安全交付凭据。
