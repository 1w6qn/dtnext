# DoctorateNext 使用与发行说明

DoctorateNext 是非营利社区项目，项目维护者免费提供本项目，不是明日方舟官方服务。遇到自称“官方授权”或把社区版冒充独家产品的收费服务，请先核验来源，不要交出游戏账号、密码或验证码。

- 本仓库自行开发的代码采用 **GPL-3.0-or-later**，许可证正文见 [LICENSE](LICENSE)。非营利是项目运营说明，不是对 GPL 权利的额外限制。游戏客户端、美术、音频和商标等第三方内容不随本项目代码获得授权。
- 服务端在玩家首次全量同步时下发 `pushMessage.serverNotice`（路径为 `serverNotice`，载荷为 `title`、`content`）。同一玩家工作区驻留期不重复发送。默认文案内置；可创建包含 `title`、`content` 的 `data/system/server-notice.json` 再启动服务，导入配置库。文件缺失时已有配置不变。
- `distributionId` 是非个人发行批次标识，同一发行包使用同一个值。它会出现在公告末尾及服务端启动日志中，便于对照截图和安装来源；不包含账号、设备信息，不做遥测、不限制运行。标识本身可复制，不能作为真实性证明。应由发布渠道同时提供发行标识、版本与文件的 SHA-256，验收时以可信渠道公布的哈希为准。Windows 可用 `Get-FileHash -Algorithm SHA256 <文件>` 核对。
- GPUI 构建使用修补后的 proc-macro-error2 2.0.1，遵循其 MIT 或 Apache-2.0 许可证，详见[补丁与来源](tools/dtnext-gpui/vendor/proc-macro-error2/DTNEXT-PATCH.md)。
