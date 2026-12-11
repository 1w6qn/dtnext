# 历史规则补充数据

运行时优先读取资源包可直接解析的字段。下列 JSON 只补充分离的历史规则，不复制可从资源表取得的记录。设置 `rule_data_dir` 后，目录中同名 JSON 整份替换内置对应文件；没有该文件时继续使用仓库内的基准数据。字段校验仍由消费域负责。

| 文件 | 规则来源与边界 |
| --- | --- |
| [`battle-policy.json`](battle-policy.json) | [夏日嘉年华公告第九节](https://ak.hypergryph.com/news/6277.html)给出演习免费及普通作战失败全额返还的切换时间。净理智计算信赖见 [PRTS 信赖值旧版 430483](https://prts.wiki/index.php?title=%E4%BF%A1%E8%B5%96%E5%80%BC&oldid=430483)，切换时间见 [未许之地维护公告](https://ak.hypergryph.com/news/4947)。关卡成本、旧制信赖与旧制返还仍读取原生关卡表。 |
| [`sandbox-racing.json`](sandbox-racing.json) | [沙洲遗闻旧版 449274](https://prts.wiki/index.php?title=%E6%B2%99%E6%B4%B2%E9%81%97%E9%97%BB&oldid=449274)给出驻扎地 Lv5/Lv6/Lv7 的饲养箱容量。捕获箱 100 延续原服务实现，也是[行囊旧版 416022](https://prts.wiki/index.php?title=%E6%B2%99%E6%B4%B2%E9%81%97%E9%97%BB%2F%E8%A1%8C%E5%9B%8A&oldid=416022#饲养箱)记载的上限；未证实为官服所有等级的初始容量。对应成就来自 `sandbox_perm_table.achievementData`，实际开区按原生地图、关卡、石门和捕虫节点判断。 |
| [`stronghold-regulation.json`](stronghold-regulation.json) | [卫戍协议·规程旧版 458404／开始模拟](https://prts.wiki/index.php?title=%E5%8D%AB%E6%88%8D%E5%8D%8F%E8%AE%AE%C2%B7%E8%A7%84%E7%A8%8B&oldid=458404#开始模拟)给出联合前序胜场 1/1/3、隐秘核心追加一级与跨级上限 15。配置的 5–13 是保留原行为的隐秘胜利来源范围，`advanceBy=2` 合计正常下一等级与隐秘额外一级；没有推断生命值挑战。PC 2.8.01、V080 内容包 `bd79885223b4f8a09e2e91c9cd8d022d45fbc7ebdfcfd392b350d36bd68835cf` 的 `V3_1`、`V3_1_1` `modeDataDict` 提供模式分组、难度、双向独立的 `unlockDiffierentModeId` 及终局回合，均在运行时读取。 |
| [`carving-round-experience.json`](carving-round-experience.json) | [《太阳甩在身后》首开](https://prts.wiki/w/太阳甩在身后#结业进度)与[复刻](https://prts.wiki/w/太阳甩在身后2025#结业进度)的最高轮次增量经验表。首次结课经验仍取实际 V080 期次的 `ChallengeDataMap.PassRoundScore`；`RoundDataMap.PassRoundCoin` 是本局周边兑换券，不是结业经验。 |
| [`recruit-slot-rules.json`](recruit-slot-rules.json) | 公招槽位数量直接取 `gacha_table.NormalGachaUnlockPrice` 长度；精确匹配的历史内容包补充关卡和办公室等级，并校验关卡与设施等级在该包确实存在。未知内容包不会猜测解锁条件。 |
| [`sandbox-rift-revisits.json`](sandbox-rift-revisits.json) | [PRTS《沙洲遗闻》旧版 434001](https://prts.wiki/index.php?title=%E6%B2%99%E6%B4%B2%E9%81%97%E9%97%BB&oldid=434001)核对复访行为；使用 `data-package story read --id order_rift_fixed --rift-revisits` 读取安装的原生 AVG，导出对话跳转和选项条件，不复制剧情文本。市场节点由原生地图解析。 |
| [`arkhub-private-room.json`](arkhub-private-room.json) | [PRTS「奇象巡展」旧版 430656](https://prts.wiki/index.php?title=%E5%A5%87%E8%B1%A1%E5%B7%A1%E5%B1%95&oldid=430656#%E5%A6%82%E4%BD%95%E5%8F%82%E5%B1%95)记载成功开设私人展馆后间隔 5 分钟。对应 V080 原生数据不带创建间隔，客户端读取绝对期限 `protectTs`。重启加载新规则不更改已有期限。 |
| [`rlv2-prepare-abandon.json`](rlv2-prepare-abandon.json) | [水月](https://prts.wiki/w/%E6%B0%B4%E6%9C%88%E4%B8%8E%E6%B7%B1%E8%93%9D%E4%B9%8B%E6%A0%91?oldid=457241)、[萨卡兹](https://prts.wiki/w/%E8%90%A8%E5%8D%A1%E5%85%B9%E7%9A%84%E6%97%A0%E7%BB%88%E5%A5%87%E8%AF%AD?oldid=457243)、[界园](https://prts.wiki/w/%E7%95%8C%E5%9B%AD%E5%BF%97%E5%BC%82?oldid=458419)的常规行动准备阶段由已核实历史规则控制；特殊模式和已排队结算不走此规则。旧数据包只保留原有服务端行为，不声明原生客户端实测。 |
