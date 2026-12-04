# 卫戍协议管理员 CLI

构建：`cargo build -p dtnext-bin -p dtnext-manage --bin dtnext --bin dtnext-admin`。服务端要启用管理监听，并加载卫戍协议配置和房间库。CLI 默认连 `127.0.0.1:8444`，从 `run/admin-token` 读取现有 token；自定义用 `--addr`、`--token-file`。只接受回环 IP，远程部署可用本地转发，不会把 token 发送到外网。不要把 token 作为命令行参数。

~~~powershell
dtnext-admin stronghold rooms --limit 20
dtnext-admin stronghold rooms --limit 20 --after 100001
dtnext-admin stronghold room 100001
dtnext-admin stronghold player 123456
dtnext-admin stronghold close 100001 --scene-id ac-room-1234 --revision 7 --reason "清理卡房" --confirm
~~~

- 查询可在管理面只读模式下运行，输出带 `requestId` 的 JSON；`--compact` 输出单行。分页使用上页的 `data.nextCursor`；为 null 表示没有下一页。查询只返回运营摘要，不展示加入房间所需的令牌。
- 关闭是管理操作，不是结算。用 `room` 查询得到的 `sceneId` 和 `revision` 原样传入，防止同一房间号被重用或房间已经推进。默认只接受建房、匹配中以及已过期的房间。对已进入对局流程的房间，额外提供 `--allow-active`；它会终止整个房间，不发结算奖励。关闭过的房间在下次请求或重连同步时失效，不发送伪造战斗结果。
- 服务端复用管理员鉴权、只读开关与管理通道，持久化地清理房间、成员和匹配索引。关闭时记录原因及请求号。命令失败退出非零；超时或结果未确认时先重新查询，不盲重试。
- 范围是协作房间运营，不改玩家单人存档、背包、赛季积分或奖励。
