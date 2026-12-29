pub(in crate::window) fn english(zh: &str) -> Option<&'static str> {
    Some(match zh {
        "、" | "，" => ", ",
        "运行概览" => "Overview",
        "玩家管理" => "Players",
        "游戏内容" => "Catalog",
        "服务诊断" => "System",
        "请求抓包" => "Capture",
        "管理令牌无效，请重新登录。" => "Invalid admin token. Sign in again.",
        "输入或粘贴管理令牌" => "Enter or paste an admin token",
        "请输入管理令牌" => "Enter an admin token",
        "正在连接本机管理端口…" => "Connecting to the local admin port…",
        "请回到本机启动台" => "Return to the local launcher",
        "启动台正在执行其他操作，请稍后再导入" => {
            "The launcher is busy. Try importing again later."
        }
        "请从本机启动台的存档管理打开官服导入" => {
            "Open the official server import tool from Saves in the local launcher."
        }
        "正在刷新服务状态…" => "Refreshing server status…",
        "本服" => "Local",
        "官方客户端" => "Official client",
        "路径 / UID / 查询串" => "Path / UID / query string",
        "筛选" => "Filter",
        "正在读取抓包记录…" => "Loading captured requests…",
        "读取失败，请刷新重试" => "Could not load requests. Refresh to retry.",
        "暂无抓包记录" => "No captured requests",
        "没有符合筛选条件的请求" => "No requests match these filters",
        "读取请求详情" => "Loading request details",
        "缺少请求详情" => "Request details are missing",
        "请求路径" => "Request path",
        "状态" => "Status",
        "耗时" => "Duration",
        "清空请求记录" => "Clear request history",
        "将清空缓冲区中的全部抓包记录，包括未显示的记录。" => {
            "This clears all requests in the buffer, including hidden records."
        }
        "清空记录" => "Clear records",
        "导出全部抓包记录" => "Export all captured requests",
        "导出响应缺少抓包记录" => "The export response contains no captured requests",
        "抓包时间无效" => "Invalid capture time",
        "自动刷新" => "Auto-refresh",
        "请求记录" => "Request log",
        "外部" => "External",
        "请求体" => "Request body",
        "响应体" => "Response body",
        "正文超限，未记录" => "Body too large to record",
        "（无）" => "(none)",
        "关闭" => "Close",
        "说明" => "Notes",
        "Lua 插件" => "Lua plugins",
        "触屏浮层" => "Touch overlay",
        "键盘快捷键" => "Keyboard shortcuts",
        "MAA 在线导入" => "MAA online import",
        "选择客户端桥 JSON 快照" => "Select client bridge JSON snapshots",
        "正在读取本地快照…" => "Reading local snapshots…",
        "导入快照" => "Import snapshots",
        "清除" => "Clear",
        "仅在本机读取 info、plugins 或 client-inspect JSON。最多 4 份，每份不超过 1 MiB。" => {
            "Reads info, plugins or client-inspect JSON locally. Select up to 4 files, each no larger than 1 MiB."
        }
        "已加载插件 · plugins" => "Loaded plugins · plugins",
        "桌面检测 · client-inspect" => "Desktop check · client-inspect",
        "客户端桥 · 离线快照" => "Client bridge · Offline snapshots",
        "一次最多选择 4 份快照" => "Select up to 4 snapshots at a time",
        "无法打开快照" => "Could not open the snapshot",
        "每份快照不能超过 1 MiB" => "Each snapshot must be 1 MiB or smaller",
        "快照必须为有效的 UTF-8 JSON" => "The snapshot must be valid UTF-8 JSON",
        "请选择成功返回的 JSON 快照" => {
            "Select a JSON snapshot from a successful response"
        }
        "无法识别快照，请选择 info、plugins 或 client-inspect JSON" => {
            "Unknown snapshot. Select info, plugins or client-inspect JSON."
        }
        "采样时间" => "Captured at",
        "未记录，时效未知" => "No timestamp. Age unknown.",
        "时间无效，时效未知" => "Invalid timestamp. Age unknown.",
        "读取时距采样" => "Age when read",
        "采样晚于读取，请核对时钟" => {
            "Capture time is later than read time. Check the clock."
        }
        "未知" => "Unknown",
        "架构" => "Architecture",
        "运行域" => "Runtime",
        "已就绪" => "Ready",
        "未就绪" => "Not ready",
        "API 数量" => "API count",
        "累计请求" => "Total requests",
        "运行时间" => "Uptime",
        "支持" => "Supported",
        "不支持" => "Unsupported",
        "已加载" => "Loaded",
        "内置 / 动态" => "Built-in / dynamic",
        "事件容量" => "Event capacity",
        "原版客户端" => "Original client",
        "已校验" => "Verified",
        "校验未通过" => "Verification failed",
        "未读取" => "Not read",
        "桥安装" => "Bridge install",
        "客户端版本" => "Client version",
        "未识别" => "Unrecognized",
        "客户端进程" => "Client process",
        "未运行" => "Stopped",
        "插件配置项" => "Plugin settings",
        "平台" => "Platform",
        "桥包版本" => "Bridge version",
        "plugins 和 client-inspect 各限一份快照" => {
            "Select at most one plugins snapshot and one client-inspect snapshot"
        }
        "同时查看两份 info 时，请分别选择 Windows 和 Android 的快照" => {
            "To compare two info snapshots, select one each from Windows and Android"
        }
        "两份 info 缺少可对照的能力声明。" => {
            "The two info snapshots have no capabilities in common to compare."
        }
        "所报支持情况相同" => "Both report the same support",
        "桥包版本不一致，请核对各份快照的版本。" => {
            "Bridge versions differ. Check the version of each snapshot."
        }
        "桥包版本号相同，仍无法确认来自同一构建或同一次运行。" => {
            "Matching bridge versions do not establish that snapshots came from the same build or session."
        }
        "有快照缺少有效桥包版本号，无法核对全部版本。" => {
            "A snapshot lacks a valid bridge version. The versions cannot all be compared."
        }
        "plugins 与 info 所报平台不同，请分开解读。" => {
            "The plugins and info snapshots report different platforms. Review them separately."
        }
        "客户端版本不参与桥包版本对照。配置项数和已加载插件数分别统计。" => {
            "Client versions are excluded from bridge comparisons. Settings and loaded plugins are counted separately."
        }
        "物品" => "Items",
        "寻访" => "Headhunting",
        "活动" => "Events",
        "按名称、ID 或类型查询" => "Search by name, ID or type",
        "正在读取游戏内容…" => "Loading game data…",
        "当前内容包" => "Current package",
        "未加载" => "Not loaded",
        "查询" => "Search",
        "没有符合条件的记录" => "No matching records",
        "服务端未加载内容包" => "No content package loaded on the server",
        "正在读取服务诊断…" => "Loading diagnostics…",
        "开启" => "On",
        "管理配置" => "Admin settings",
        "监听地址" => "Listen address",
        "管理模式" => "Admin access",
        "只读" => "Read-only",
        "可写" => "Read/write",
        "会话有效期" => "Session lifetime",
        "公开健康检查" => "Public health check",
        "控制台" => "Console",
        "Lua 写入" => "Lua writes",
        "服务指标" => "Server metrics",
        "分片数" => "Shards",
        "分片记录玩家数" => "Players in shards",
        "管理会话" => "Admin sessions",
        "服务版本" => "Server version",
        "更新于" => "Updated",
        "内容包与战斗规则" => "Content package and battle rules",
        "未开始" => "Upcoming",
        "领奖期" => "Claim period",
        "已结束" => "Ended",
        "进行中" => "Active",
        "规则" => "Rules",
        "类型" => "Type",
        "物品名称" => "Item name",
        "名称 / ID" => "Name / ID",
        "阶段" => "Phase",
        "起止时间" => "Dates",
        "领奖截止" => "Claim by",
        "无已关联图片" => "No linked image",
        "本地历史规则推导" => "Derived from local history",
        "原包详情已验证" => "Package details verified",
        "已验证" => "Verified",
        "缺少可执行的本期规则" => "No executable rules for this period",
        "起止" => "Dates",
        "结算规则" => "Settlement rules",
        "完整" => "Complete",
        "缺少完整规则" => "Incomplete rules",
        "新人资源" => "Starter resources",
        "未知或未配置" => "Unknown or unset",
        "连续作战" => "Auto-repeat",
        "配置无效" => "Invalid settings",
        "信用结转" => "Credit rollover",
        "跨日结转，同日可超" => "Daily rollover, no same-day cap",
        "表值，未扣减" => "Table value before deductions",
        "理智恢复" => "Sanity recovery",
        "不可用，缺少恢复周期" => "Recovery interval missing",
        "内容包 SHA-256" => "Package SHA-256",
        "所属发布" => "Release",
        "独立内容包" => "Standalone package",
        "管理控制台" => "Admin console",
        "登录控制台" => "Sign in",
        "管理令牌" => "Admin token",
        "使用本机托管凭据登录" => "Sign in with local credentials",
        "DoctorateNext　/　服务端管理" => "DoctorateNext / Server admin",
        "深色模式" => "Dark mode",
        "浅色模式" => "Light mode",
        "退出登录" => "Sign out",
        "只读模式" => "Read-only",
        "刷新" => "Refresh",
        "分片状态" => "Shard status",
        "分片" => "Shard",
        "玩家数" => "Players",
        "状态库" => "State DB",
        "WAL 大小" => "WAL size",
        "正常" => "Healthy",
        "降级" => "Degraded",
        "暂无分片" => "No shards",
        "存储服务降级" => "Storage degraded",
        "服务运行正常" => "Server healthy",
        "已运行" => "Uptime",
        "玩家总数" => "Total players",
        "分片数量" => "Shards",
        "存储状态" => "Storage",
        "服务信息" => "Server details",
        "内容包指纹" => "Package fingerprint",
        "资源发布" => "Resource release",
        "战斗规则" => "Battle rules",
        "当前原包" => "Current package",
        "规则不完整" => "Incomplete rules",
        "筛选物品或输入新物品 ID" => "Filter items or enter a new item ID",
        "筛选实例 ID 或 charId" => "Filter by instance ID or charId",
        "筛选关卡 ID" => "Filter by stage ID",
        "新增此 ID" => "Add this ID",
        "切换时保留修改" => "Changes kept when switching",
        "未设置" => "Unset",
        "博士等级" => "Doctor level",
        "博士经验" => "Doctor EXP",
        "当前理智" => "Sanity",
        "理智上限" => "Max Sanity",
        "安卓至纯源石" => "Originium (Android)",
        "iOS 至纯源石" => "Originium (iOS)",
        "高级凭证" => "Distinctions",
        "资质凭证" => "Commendations",
        "通用凭证" => "Universal Certificates",
        "信用" => "Credits",
        "寻访凭证" => "Headhunting Permits",
        "十连寻访凭证" => "Ten-roll Permits",
        "中坚寻访凭证" => "Kernel HH Permits",
        "十连中坚寻访凭证" => "Kernel Ten-roll Permits",
        "招聘许可" => "Recruitment Permits",
        "加急许可" => "Expedited Plans",
        "演习券" => "Practice Plans",
        "干员等级" => "Operator level",
        "经验" => "EXP",
        "精英阶段" => "Elite phase",
        "潜能提升次数" => "Potential upgrades",
        "技能等级" => "Skill level",
        "关卡状态" => "Stage status",
        "作战次数" => "Attempts",
        "通关次数" => "Clears",
        "演习次数" => "Practices",
        "旧版失败保护次数" => "Legacy fail protection",
        "已解锁" => "Unlocked",
        "已尝试" => "Attempted",
        "已通过" => "Cleared",
        "三星完成" => "3-star clear",
        "物品数量" => "Item count",
        "请选择物品" => "Select an item",
        "背包格式错误" => "Invalid inventory format",
        "请选择干员" => "Select an operator",
        "请选择关卡" => "Select a stage",
        "撤销删除" => "Undo removal",
        "删除物品" => "Remove item",
        "已标记删除，提交后生效" => "Marked for removal on save",
        "留空编辑整个分区，或输入路径，如 /chars/1" => {
            "Leave blank for the whole partition or enter a path, e.g. /chars/1"
        }
        "原 JSON 路径已失效" => "The original JSON path is no longer valid",
        "JSON 格式错误" => "Invalid JSON",
        "JSON 路径" => "JSON path",
        "定位" => "Go",
        "根目录" => "Root",
        "整个分区" => "Entire partition",
        "切换路径时保留修改" => "Changes kept when switching paths",
        "此处数据量较大。可选择前 24 个子项中的一个，或输入完整路径定位其他字段。" => {
            "This section is large. Select one of its first 24 children or enter a full path for another field."
        }
        "加载全部 JSON" => "Load full JSON",
        "找不到该路径。请从分区根目录开始，例如 /chars/1" => {
            "Path not found. Start at the partition root, e.g. /chars/1"
        }
        "藏品" => "Collectibles",
        "招募券" => "Vouchers",
        "战术道具" => "Tactical items",
        "探索工具" => "Tools",
        "消耗品" => "Consumables",
        "通宝" => "Coins",
        "按名称或 ID 搜索本主题物品" => "Search theme items by name or ID",
        "目标数量" => "Target amount",
        "仅修改持有状态，不补发或扣回一次性奖励。藏品形态随本局难度确定。" => {
            "Changes ownership only. One-time rewards stay unchanged. Difficulty determines the collectible variant."
        }
        "发券后生成本局招募待办。放弃会关闭该券，保留处理记录。" => {
            "Issuing a voucher adds a recruitment task to this run. Abandoning it closes the voucher and keeps its history."
        }
        "本局只有一个战术道具栏，装备新道具会替换原道具。" => {
            "There is one tactical item slot. Equipping a new item replaces the current one."
        }
        "先选择钱袋中的位置，再从下方替换通宝。新通宝从初始层数和倒计时开始，不触发获得或失去奖励。" => {
            "Pick a pouch slot, then choose a coin below. New coins start with their initial stacks and timer. No gain or loss rewards trigger."
        }
        "添加和设定均使用目标数量。移除会删除整组物品。" => {
            "Add and Set both use the target amount. Remove deletes the whole stack."
        }
        "请选择要替换的通宝位置" => "Select the coin slot to replace",
        "已装备" => "Equipped",
        "没有匹配的本局物品" => "No matching items in this run",
        "放弃" => "Abandon",
        "移除" => "Remove",
        "当前通宝" => "Current coin",
        "替换" => "Replace",
        "发券" => "Issue",
        "装备" => "Gear",
        "装备道具" => "Equip",
        "设定" => "Set",
        "未开启" => "Off",
        "添加" => "Add",
        "迷雾" => "Fog",
        "普通作战" => "Combat",
        "紧急作战" => "Emergency",
        "首领" => "Boss",
        "商店" => "Shop",
        "休整" => "Rest",
        "不期而遇" => "Encounter",
        "宝箱" => "Chest",
        "娱乐" => "Recreation",
        "许愿" => "Wish",
        "献祭" => "Sacrifice",
        "派遣" => "Dispatch",
        "通道" => "Passage",
        "地区委托" => "Commission",
        "剧情" => "Story",
        "去伪存真" => "Discernment",
        "狭路相逢" => "Confrontation",
        "指点迷津" => "Guidance",
        "误入奇境" => "Wonderland",
        "曲折密道" => "Hidden path",
        "险路尽头" => "Path's end",
        "险路小径" => "Risky path",
        "应急助力" => "Assistance",
        "羽瞰点" => "Lookout",
        "“居民”据点" => "Settlement",
        "林间空地" => "Clearing",
        "特殊" => "Special",
        "尚未进入地图。" => "No map entered yet.",
        "地图预览" => "Map preview",
        "定位当前" => "Locate",
        " · 当前" => " · Current",
        "此区域没有可显示的节点。" => "No nodes to show in this zone.",
        "当前" => "Current",
        "已访" => "Visited",
        "层尾" => "Floor end",
        "已走路线" => "Route taken",
        "选中节点的去向" => "Outgoing paths",
        "虚线需解锁" => "Dashed paths need unlocking",
        "无后续连线" => "No outgoing paths",
        "通向" => "Leads to",
        " 锁定" => " Locked",
        "输入干员名或 ID 搜索并加入本局" => {
            "Search operators by name or ID to add to this run"
        }
        "未找到可加入的干员" => "No available operators found",
        "已入队" => "In squad",
        "按账号加入" => "Use account",
        "按预设加入" => "Use preset",
        "只调整本局队伍，不增减希望，也不改变账号练度。" => {
            "Changes only this squad. Hope and account progress stay unchanged."
        }
        "队伍暂无干员" => "No operators in squad",
        "移出队伍" => "Remove",
        "缺少本局干员的职业或精英阶段资料" => {
            "Missing class or Elite phase data for this operator"
        }
        "未精英化" => "Elite 0",
        "精一" => "Elite 1",
        "精二" => "Elite 2",
        "设为对应阶段满级，降阶将清除专精。" => {
            "Sets the maximum level for this phase. Lowering the phase resets mastery."
        }
        "该干员没有技能" => "This operator has no skills",
        "缺少当前阶段的技能解锁条件" => {
            "Missing skill unlock conditions for this phase"
        }
        "默认技能" => "Default skill",
        "设为默认" => "Set default",
        "当前不可专精" => "Mastery unavailable",
        "未解锁" => "Locked",
        "暂无进行中的探索" => "No active run",
        "待结算" => "Pending settlement",
        "当前探索" => "Current run",
        "生命" => "HP",
        "护盾" => "Shield",
        "源石锭" => "Ingots",
        "希望已用" => "Hope used",
        "暂无主题养成记录" => "No theme progress yet",
        "主题" => "Theme",
        "里程碑积分" => "Milestone points",
        "可用成长点" => "Available points",
        "投资余额" => "Investment balance",
        "当前难度" => "Difficulty",
        "等效难度" => "Effective difficulty",
        "完成当前事件并回到地图后，可调整难度、节点与连线。" => {
            "Finish the event and return to the map to edit difficulty, nodes and paths."
        }
        "仅常规探索可调整难度。" => "Difficulty can only be changed in standard runs.",
        "当前内容包没有开放的常规难度。" => {
            "The current package has no open standard difficulties."
        }
        "影响后续规则和结算，保留开局资源与已生成地图。" => {
            "Changes future rules and settlement. Starting resources and generated maps stay intact."
        }
        "变更难度会按现有坍缩值重新计算等级与范式。" => {
            "Changing difficulty recalculates levels and paradigms from current Collapse."
        }
        "仅可编辑当前区域的节点与连线。" => {
            "You can edit nodes and paths only in the current zone."
        }
        "特殊区域仅供查看。" => "Special zones are read-only.",
        "层尾与已经过的节点仅供查看。" => {
            "Floor exits and visited nodes are read-only."
        }
        "仅可替换未访问且可见的普通作战、紧急作战或不期而遇。" => {
            "Only unvisited, visible Combat, Emergency and Encounter nodes can be replaced."
        }
        "黑流树海保留固定网格，仅支持修改主图可见、未触发的普通作战与紧急作战。" => {
            "The Black Current Forest has a fixed grid. Only visible, untriggered Combat and Emergency nodes on the main map can be edited."
        }
        "连通" => "Connect",
        "解锁" => "Unlock",
        "断开" => "Disconnect",
        "可解锁单向通路或改动下一列连线。断开后须保留起点的免费前进路线和目标的免费入口。" => {
            "Unlock a one-way path or edit paths to the next column. After disconnecting, the origin needs a free way forward and the target needs a free entrance."
        }
        "改为不期而遇" => "Set Encounter",
        "本层没有此类作战关卡。" => "No stages of this type on this floor.",
        "傀影与猩红孤钻" => "Phantom & Crimson Solitaire",
        "水月与深蓝之树" => "Mizuki & Caerula Arbor",
        "探索者的银凇止境" => "Expeditioner's Joklumarkar",
        "萨卡兹的无终奇语" => "Sarkaz's Furnaceside Fables",
        "岁的界园志异" => "Sui's Garden of Grotesqueries",
        "沉沦者的黑流树海" => "The Drowned in the Black Current Forest",
        "未知主题" => "Unknown theme",
        "指挥等级" => "Command level",
        "指挥经验" => "Command EXP",
        "当前生命" => "HP",
        "生命上限" => "Max HP",
        "希望总额" => "Total Hope",
        "编队上限" => "Squad size",
        "灯火" => "Light",
        "骰子数量" => "Dice",
        "视野" => "Vision",
        "坍缩值" => "Collapse",
        "负荷上限" => "Load limit",
        "驱散步数" => "Dispel steps",
        "剩余行动步数" => "Moves left",
        "零件箱容量" => "Parts box capacity",
        "累计积分" => "Total points",
        "难度" => "Difficulty",
        "坍缩等级" => "Collapse level",
        "坍缩范式将随等级调整。" => "Collapse paradigms adjust with the level.",
        "历史最高余额" => "Peak balance",
        "图鉴状态将一并更新。" => "Collection status will also be updated.",
        "缺少集成战略存档字段" => "Missing Integrated Strategies save fields",
        "缺少历史最高投资余额" => "Peak investment balance is missing",
        "已使用" => "Used",
        "已获得" => "Obtained",
        "筛选难度或图鉴 ID" => "Filter by difficulty or collection ID",
        "当前没有进行中的探索" => "No active run",
        "等级上限" => "Level cap",
        "已用希望" => "Hope used",
        "战斗中，请结束战斗后刷新再编辑本局。" => {
            "Finish the battle and refresh before editing this run."
        }
        "指挥与资源" => "Command",
        "藏品与道具" => "Items",
        "地图与难度" => "Map",
        "局外养成" => "Progress",
        "缺少本局目录，请确认内容包已加载并重启新版服务端。" => {
            "Missing run catalog. Check the package and restart the updated server."
        }
        "点击操作可预览结果，其他页未保存的数值和图鉴修改将一并提交。" => {
            "Select an action to preview it. Unsaved values and collection edits on other pages will also be submitted."
        }
        "经验足够时自动升级。等级变动会调整生命、希望和编队上限，手动修改的字段优先。" => {
            "Enough EXP triggers a level-up. Level changes adjust HP, Hope and squad size. Manual edits take priority."
        }
        "主题资源" => "Theme resources",
        "尚无局外养成记录" => "No progress records yet",
        "已用成长点" => "Points spent",
        "累计投资" => "Total invested",
        "投资余额超过历史最高值时会更新纪录。切换主题保留草稿。" => {
            "A higher balance updates the investment record. Switching themes keeps drafts."
        }
        "常规难度" => "Standard",
        "分队" => "Squads",
        "仅修改已有图鉴状态，通关记录与奖励保持不变。重新进入玩法时，已达成的解锁条件可能再次生效。" => {
            "Only existing collection entries change. Clears and rewards stay the same. Met unlock conditions may take effect again when you return."
        }
        "存档中没有此类记录" => "No records of this type in the save",
        "没有匹配的记录" => "No matching records",
        "集成战略" => "Integrated Strategies",
        "表单编辑" => "Form",
        "JSON 编辑" => "JSON",
        "返回" => "Back",
        "预览修改" => "Preview changes",
        "建议先备份存档。确认保存后，客户端桥会通知本机连接到该服务的同一角色同步数据，无需重新登录。" => {
            "Back up the save first. On confirmation, the bridge syncs the same character in the local client connected to this service. No new login is required."
        }
        "正在读取完整存档分区" => "Reading full save partition",
        "读取编辑数据失败，请确认服务端已更新并重启" => {
            "Could not load editor data. Update and restart the server."
        }
        "未收到对应玩家的完整存档分区" => {
            "Missing complete save partition for the selected player"
        }
        "缺少分区版本" => "Missing partition version",
        "重新读取存档？" => "Reload save?",
        "刷新将丢弃当前分区的未保存修改。" => {
            "Refreshing discards unsaved changes in this partition."
        }
        "丢弃并刷新" => "Discard and refresh",
        "放弃修改？" => "Discard changes?",
        "当前分区的修改还没有保存。" => "This partition has unsaved changes.",
        "放弃修改" => "Discard changes",
        "集成战略表单" => "Integrated Strategies form",
        "当前 JSON 结构无法使用表单编辑" => {
            "This JSON structure cannot be edited as a form"
        }
        "没有需要保存的修改" => "No changes to save",
        "正在校验存档修改" => "Validating save changes",
        "服务端未确认本次变更" => "Server did not confirm this change",
        "缺少局内修改预览" => "Missing run preview",
        "局内修改预览凭据无效" => "Invalid run preview token",
        "服务端未返回局内修改预览" => "Server returned no run preview",
        "存档修改预览" => "Preview save changes",
        "确认保存" => "Confirm save",
        "内容已变化，请重新预览" => "Content changed. Preview again.",
        "正在保存修改" => "Saving changes",
        "保存结果未确认，请刷新核对" => "Save unconfirmed. Refresh to check.",
        "存档已保存，请刷新后查看" => "Save updated. Refresh to view.",
        "重试原请求" => "Retry original",
        "结束重试" => "Stop retrying",
        "请先核对邮箱。结束后再次发送会作为新邮件投递。" => {
            "Check the inbox first. Sending again after this creates a new message."
        }
        "取消盖戳（可自由修改）" => "Remove stamp and edit freely",
        "新建邮件" => "New mail",
        "有效天数" => "Valid days",
        "预览邮件" => "Preview mail",
        "正在预览邮件" => "Previewing mail",
        "保存修改" => "Save changes",
        "发送邮件" => "Send mail",
        "邮件预览" => "Mail preview",
        "正在提交邮件" => "Submitting mail",
        "已确认此前操作" => "Previous action confirmed",
        "邮件已更新" => "Mail updated",
        "邮件已发送" => "Mail sent",
        "已过期" => "Expired",
        "已领取" => "Claimed",
        "附件已过期" => "Attachments expired",
        "未领取" => "Unclaimed",
        "编辑" => "Edit",
        "撤回" => "Recall",
        "确认撤回" => "Confirm recall",
        "正在撤回邮件" => "Recalling mail",
        "邮件已撤回" => "Mail recalled",
        "史料不全，仅查阅" => "Incomplete archive, view only",
        "普通模板" => "Standard template",
        "原生盖戳" => "Original stamp",
        "载入草稿" => "Load draft",
        "加载历史邮件与模板" => "Loading mail history and templates",
        "邮件标题" => "Subject",
        "正文" => "Body",
        "附件每行：物品 ID 数量 [独立过期时刻：Unix秒或RFC3339]" => {
            "One attachment per line · Item ID quantity [expiry in Unix seconds or RFC3339]"
        }
        "发件人原生ID（空为罗德岛）" => "Sender ID (default Rhodes Island)",
        "请填写物品 ID" => "Enter an item ID",
        "附件每行填写物品 ID 和数量" => {
            "Enter the item ID and quantity on each attachment line"
        }
        "附件期限填写Unix秒或RFC3339时间" => {
            "Use Unix seconds or RFC3339 for attachment expiry"
        }
        "每行只能填写一项附件" => "Enter one attachment per line",
        "有效期应为 1 至 90 天" => "Validity must be between 1 and 90 days",
        "历史邮件与模板" => "History and templates",
        "暂无已入箱邮件" => "Inbox empty",
        "请填写目标私服 UID" => "Enter the destination private server UID",
        "选择官服存档 JSON" => "Select an official save JSON file",
        "正在预览存档" => "Previewing save",
        "存档不能超过 8 MiB" => "Save must be 8 MiB or smaller",
        "读取存档 JSON 失败" => "Could not read save JSON",
        "未收到有效的导入预览" => "No valid import preview received",
        "未提供目标存档状态" => "Missing destination save status",
        "未提供存档预览凭据，请更新本地服务" => {
            "Missing save preview token. Update the local server."
        }
        "覆盖存档" => "Overwrite save",
        "创建存档" => "Create save",
        "正在导入存档" => "Importing save",
        "未确认导入结果，请刷新核对" => "Import unconfirmed. Refresh to check.",
        "快进时长应为 1 至 86400 秒的整数" => {
            "Enter a whole number of seconds from 1 to 86400"
        }
        "正在预览快进" => "Previewing time skip",
        "未收到有效的快进预览" => "No valid time skip preview received",
        "缺少快进序号" => "Missing time skip sequence number",
        "基建快进预览" => "Base time skip preview",
        "确认快进" => "Confirm skip",
        "正在快进基建" => "Advancing base time",
        "请核对基建进度后再重试" => "Check base progress before retrying",
        "未确认快进结果，请先核对基建进度" => {
            "Time skip unconfirmed. Check base progress first."
        }
        "暂无备份" => "No backups",
        "手动备份" => "Manual backup",
        "需切回原内容包" => "Original package required",
        "恢复" => "Restore",
        "删除" => "Delete",
        "删除备份" => "Delete backup",
        "正在比对存档" => "Comparing saves",
        "当前存档和备份一致" => "The current save matches the backup",
        "请先腾出一个备份位" => "Free a backup slot first",
        "新增" => "Added",
        "改写" => "Changed",
        "\n恢复会自动备份当前存档并通知本机游戏同步。邮件、社交和支付记录保持不变。" => {
            "\nRestoring backs up the current save and prompts the local game to sync. Mail, social and payment records stay unchanged."
        }
        "恢复玩家存档" => "Restore player save",
        "确认恢复" => "Confirm restore",
        "正在更新备份" => "Updating backups",
        "已确认备份存在" => "Backup confirmed",
        "备份已创建" => "Backup created",
        "存档已恢复，已保留恢复前备份" => {
            "Save restored. The previous save was backed up."
        }
        "无需恢复" => "No restore needed",
        "备份已删除" => "Backup deleted",
        "预览" => "Preview",
        "修改" => "Edit",
        "数值没有变化" => "Value unchanged",
        "精锐·" => "Elite · ",
        "输入名称或 ID 筛选" => "Filter by name or ID",
        "输入目标值" => "Target value",
        "回合概览" => "Round",
        "干员与站位" => "Positions",
        "局内商店" => "Shop",
        "盟约" => "Synergies",
        "当前为特殊棋盘，返回普通棋盘后可调整干员。" => {
            "Return to a normal board to edit operators."
        }
        "在场" => "Deployed",
        "备战" => "Reserve",
        "降阶" => "Demote",
        "晋升" => "Promote",
        "朝向" => "Facing",
        "选择目标格移动，已有干员时交换位置。格内编号对应上方干员。" => {
            "Pick a tile to move or swap with its occupant. Numbers match the operators above."
        }
        "备战区" => "Bench",
        "添加干员" => "Add operator",
        "从本局棋池添加普通干员，不扣金币，不自动合成。晋升或移除会退回装备。" => {
            "Add a regular operator from the pool for free. No automatic merges. Promotion or removal returns equipment."
        }
        "卸下" => "Unequip",
        "升级" => "Upgrade",
        "选择干员穿戴或使用，消耗品会按原有规则生效。" => {
            "Choose an operator to equip or use this item. Normal consumable rules apply."
        }
        "添加装备" => "Add gear",
        "直接放入装备备战区，不触发购买和合成奖励。" => {
            "Adds gear to the bench without purchase or merge rewards."
        }
        "请先完成临时调度，再修改常规商店。" => {
            "Finish temporary deployment before editing the regular shop."
        }
        "商店等级" => "Shop level",
        "全部解冻" => "Unfreeze all",
        "全部冻结" => "Freeze all",
        "免费刷新次数" => "Free refreshes",
        "重抽全店" => "Reroll all",
        "重抽所有商品（含冻结商品），不扣金币或刷新次数" => {
            "Reroll all items, including frozen ones, without spending coins or refreshes"
        }
        "当前商店没有商品栏位。" => "No shop slots available.",
        "空位" => "Empty",
        " · 冻结" => " · Frozen",
        "清空此栏" => "Clear slot",
        "目标常驻层数 · 0 至 999" => "Permanent stacks · 0 to 999",
        "输入层数后，点击对应盟约的「设定」。生效状态由阵容决定，临时层数保持不变。" => {
            "Enter the stack count and select Set for the synergy. Squad composition determines activation. Temporary stacks stay unchanged."
        }
        "生效" => "Active",
        "未生效" => "Inactive",
        "不可叠加" => "Cannot stack",
        "正在预览卫戍协议回合修改" => "Previewing Stronghold Protocol round changes",
        "服务端未返回回合预览，请确认已更新服务端" => {
            "Missing round preview. Check that the server is up to date."
        }
        "卫戍协议局内修改预览" => "Stronghold Protocol run preview",
        "当前控制台为只读模式" => "The console is in read-only mode",
        "仅可修改当前赛季" => "Only the current season can be edited",
        "未开启存档持久化，无法修改" => {
            "Save persistence is disabled. Editing unavailable."
        }
        "协作房间状态不可用，暂时无法修改" => {
            "Co-op room status unavailable. Editing paused."
        }
        "协作房间进行中，暂时无法修改。" => "Co-op session active. Editing paused.",
        "请结束模拟、结算或协作房间后再修改" => {
            "Finish the simulation, settlement or co-op session first"
        }
        "本局内容版本与服务端不一致，无法修改。" => {
            "Content versions differ between this run and the server. Editing unavailable."
        }
        "战斗中暂时无法编辑。进入普通整备阶段后刷新即可。" => {
            "Finish combat and refresh in the normal preparation phase to edit."
        }
        "请完成机变选择，进入普通整备阶段后刷新。" => {
            "Finish the selection and refresh in the normal preparation phase."
        }
        "本局未开放编辑，请确认使用本机新版服务端及当前规程单人模拟存档。" => {
            "This run is locked. Check that you are using the latest local server and a solo save for the current season."
        }
        "单人模拟进入普通整备阶段后，刷新即可编辑本局。" => {
            "Refresh during the normal preparation phase of a solo simulation to edit."
        }
        "暂无单人模拟。进入普通整备阶段后刷新，即可编辑本局干员、装备、商店和盟约。" => {
            "No solo simulation. Refresh during normal preparation to edit operators, equipment, shop and synergies."
        }
        "当前 · " => "Current · ",
        "赛季记录" => "Season record",
        "商店余额" => "Shop balance",
        "奖杯" => "Trophies",
        "策略" => "Strategies",
        "输入新值" => "New value",
        "回合金币" => "Round coins",
        "回合生命" => "Round HP",
        "替补" => "Sub",
        "取消换下" => "Cancel swap",
        "选为换下" => "Swap out",
        "预览换上" => "Preview swap",
        "请刷新卫戍协议存档" => "Refresh the Stronghold Protocol save",
        "该玩家暂无卫戍协议赛季存档" => {
            "No Stronghold Protocol season save for this player"
        }
        "保存后将同步到游戏。若在游戏中进行了操作，请刷新后再编辑。" => {
            "Saving syncs changes to the game. Refresh before editing if you made changes in-game."
        }
        "暂停期间可调整本回合，继续模拟时生效。" => {
            "Adjust the round while paused. Changes apply on resume."
        }
        "整备中" => "Preparing",
        "卫戍协议修改预览" => "Stronghold Protocol preview",
        "所选存档已变化，请重新预览" => "The selected save changed. Preview again.",
        "正在保存卫戍协议存档" => "Saving Stronghold Protocol",
        "本回合已保存，整备阶段将自动同步棋盘" => {
            "Round saved. The board syncs during preparation."
        }
        "输入 UID 或前缀" => "UID or prefix",
        "搜索邮件标题或历史日期" => "Search subject or date",
        "目标私服 UID" => "Destination private server UID",
        "备份备注（可选）" => "Backup note (optional)",
        "未收到该玩家的卫戍协议存档" => {
            "No Stronghold Protocol save received for this player"
        }
        "未收到该玩家的集成战略存档" => {
            "No Integrated Strategies save received for this player"
        }
        "正在查询玩家" => "Finding players",
        "正在读取玩家" => "Loading player",
        "玩家列表" => "Player list",
        "尚未读取玩家列表" => "Player list not loaded yet",
        "没有匹配的 UID" => "No matching UID",
        "取消导入" => "Cancel import",
        "从 JSON 导入存档" => "Import save from JSON",
        "导入存档" => "Import save",
        "手机号密码登录：请到启动台 → 存档管理 → 官服账号导入。" => {
            "To sign in by phone and password, open Launcher → Saves → Import account."
        }
        "选取 JSON 并预览" => "Select JSON and preview",
        "正在读取玩家…" => "Loading player…",
        "暂无玩家存档。可以导入已有存档，或在游戏中创建角色后刷新。" => {
            "No player saves. Import one or create a character in-game and refresh."
        }
        "按 UID 查询并选择玩家，查看存档、备份和邮件。" => {
            "Search by UID and select a player to see saves, backups and mail."
        }
        "玩家详情" => "Player details",
        "存档分区" => "Partitions",
        "存档备份" => "Backups",
        "玩家邮件" => "Mail",
        "基础状态" => "Status",
        "背包" => "Inventory",
        "基建" => "Base",
        "关卡" => "Stages",
        "卫戍协议" => "Stronghold Protocol",
        "收起" => "Collapse",
        "更多分区" => "More",
        "暂无分区" => "No partitions",
        "该玩家还没有集成战略存档，进入玩法后可刷新查看。" => {
            "No Integrated Strategies save yet. Enter the mode and refresh."
        }
        "编辑存档" => "Edit save",
        "快进秒数" => "Seconds to skip",
        "预览快进" => "Preview skip",
        _ => return None,
    })
}
