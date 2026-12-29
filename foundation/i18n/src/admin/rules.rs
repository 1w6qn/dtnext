pub(super) fn english(message: &str) -> Option<&'static str> {
    Some(match message {
        "玩家 UID 或存档分区无效" => "Invalid player UID or save partition.",
        "存档分区必须是 JSON 对象" => "The save partition must be a JSON object.",
        "分区内容嵌套过深" => "The partition data is nested too deeply.",
        "背包数量和货币余额必须是整数" => "Inventory quantities and currency balances must be integers.",
        "不能更改玩家 UID" => "The player UID cannot be changed.",
        "物品 ID 无效" => "Invalid item ID.",
        "干员实例 ID 无效" => "Invalid operator instance ID.",
        "干员缺少 charId" => "The operator is missing charId.",
        "默认技能不存在或尚未解锁" => "The default skill is missing or still locked.",
        "默认技能下标必须是整数" => "The default skill index must be an integer.",
        "技能缺少 skillId" => "The skill is missing skillId.",
        "所选模组未解锁或尚未显示" => "The selected module is locked or hidden.",
        "currentEquip 必须是字符串或 null" => "currentEquip must be a string or null.",
        "chars 必须是对象" => "chars must be an object.",
        "skills 必须是数组" => "skills must be an array.",
        "stages 必须是对象" => "stages must be an object.",
        "tmpl 必须是对象" => "tmpl must be an object.",
        "请通过卫戍协议专用入口修改赛季和暂停回合" => {
            "Use the Stronghold Protocol editor to modify the season or a paused round."
        }

        "见习迁移必须单独预览并确认，不接受其他存档编辑" => {
            "Preview and confirm the trainee mission migration separately from other save edits."
        }
        "旧版领取不完整或新版并非未领取的初始形态；为保留真实进度，拒绝修复" => {
            "The old rewards were only partly claimed or the new missions already show progress. Repair was declined to preserve that progress."
        }
        "未加载见习任务内容包" => "No trainee mission content pack is loaded.",
        "目标不是已确认的同一官服来源存档" => "The target save does not match the verified official server account.",
        "需要与本次官服导入版本一致的已校验内容包" => {
            "A verified content pack matching the official server import version is required."
        }

        "未加载集成战略内容包" => "No Integrated Strategies content pack is loaded.",
        "局内编辑仅适用于进行中的集成战略" => "Run edits require an active Integrated Strategies run.",
        "请先重新预览局内修改" => "Preview the run changes again first.",
        "本次操作未产生局内变化" => "This action did not change the run.",
        "请结束当前战斗后再修改本局探索" => "Finish the current battle before editing this run.",
        "不能创建或替换进行中的探索" => "You cannot create or replace an active run.",
        "不能修改待结算的探索或结算记录" => "You cannot edit a run awaiting settlement or its settlement record.",
        "缺少指挥属性" => "Command stats are missing.",
        "缺少生命上限" => "Maximum HP is missing.",
        "生命必须大于零且不超过生命上限" => "HP must be positive and cannot exceed maximum HP.",
        "缺少希望总额" => "Total Hope is missing.",
        "希望总额不能低于已用希望" => "Total Hope cannot be lower than the Hope already spent.",

        "局外养成必须是对象" => "Progress outside the run must be an object.",
        "主题记录必须是对象" => "The theme record must be an object.",
        "无法读取当前主题的资源包" => "Cannot read the content pack for this theme.",
        "未找到里程碑点数上限" => "The milestone point limit could not be found.",
        "里程碑点数无效" => "Invalid milestone points.",
        "可用成长点无效" => "Invalid available growth points.",
        "缺少投资余额" => "Investment balance is missing.",
        "投资余额无效" => "Invalid investment balance.",
        "缺少历史最高投资余额" => "Peak investment balance is missing.",
        "历史最高投资余额无效" => "Invalid peak investment balance.",
        "投资余额不能超过历史最高值" => "The investment balance cannot exceed its previous peak.",

        "见习任务里程碑分组缺少积分物品" => "The trainee milestone group is missing its point item.",
        "当前原包缺少本主题成长点总量" => "The current content pack lacks the total growth points for this theme.",
        "结算数据无效" => "Invalid settlement data.",
        "集成战略 GameConst.BankMaxGold 缺失或无效" => {
            "Integrated Strategies GameConst.BankMaxGold is missing or invalid."
        }
        "集成战略记录缺失" => "The Integrated Strategies record is missing.",
        "当前没有进行中的集成战略对局" => "There is no active Integrated Strategies run.",

        "请结束战斗后再编辑" => "Finish the battle before editing.",
        "当前探索已结束，请先结算" => "The run has ended. Settle it first.",
        "未知的局内编辑操作" => "Unknown run edit action.",
        "缺少探索主题" => "The run theme is missing.",
        "缺少指挥等级" => "Command level is missing.",
        "指挥等级必须为整数" => "Command level must be an integer.",
        "指挥经验必须为整数" => "Command EXP must be an integer.",
        "缺少指挥等级上限" => "The command level cap is missing.",
        "指挥等级或经验超出范围" => "Command level or EXP is out of range.",
        "缺少对应的指挥等级数据" => "Data for this command level is missing.",
        "缺少当前主题的指挥等级表" => "This theme lacks a command level table.",
        "指挥等级表为空" => "The command level table is empty.",
        "指挥等级配置无效" => "Invalid command level settings.",
        "缺少指挥等级配置" => "Command level settings are missing.",
        "当前主题没有该资源" => "This resource is unavailable in the current theme.",
        "主题资源必须是非负整数且不超过 2147483647" => {
            "Theme resources must be nonnegative integers no greater than 2,147,483,647."
        }
        "未找到灯火上限" => "The Light limit could not be found.",
        "超过当前主题的灯火上限" => "This exceeds the Light limit for the current theme.",
        "超过本局视野上限" => "This exceeds the vision limit for this run.",
        "无法计算当前难度的坍缩值" => "Cannot calculate Collapse at this difficulty.",
        "容量不能低于已持有零件数量" => "Capacity cannot be lower than the number of parts already held.",
        "行动步数耗尽会触发离开区域，请至少保留一步" => "Keep at least one move. Running out of moves exits the zone.",

        "请先完成当前事件，回到地图后再编辑" => "Finish the current event and return to the map before editing.",
        "仅常规探索可调整难度" => "Difficulty can only be adjusted in normal runs.",
        "难度应为整数" => "Difficulty must be an integer.",
        "当前内容包没有开放此常规难度" => "This content pack does not offer this difficulty in normal mode.",
        "缺少目标难度的坍缩等级配置" => "Collapse level settings are missing for the selected difficulty.",
        "当前没有地图" => "There is no active map.",
        "当前区域已变化" => "The current zone changed.",
        "缺少当前区域" => "The current zone is missing.",
        "特殊区域不支持改图" => "Maps cannot be edited in special zones.",
        "缺少地图规则" => "Map rules are missing.",
        "请选择节点" => "Select a node.",
        "当前区域没有节点" => "The current zone has no nodes.",
        "节点不存在" => "Node not found.",
        "缺少节点坐标" => "Node coordinates are missing.",
        "无法编辑层尾或已经过的节点" => "You cannot edit the last node of a floor or a node already passed.",
        "缺少节点类型" => "Node type is missing.",
        "请选择节点类型" => "Select a node type.",
        "仅可替换未访问且可见的普通作战、紧急作战或不期而遇" => {
            "You can only replace visible, unvisited normal operations, emergency operations or encounters."
        }
        "黑流树海仅可修改主图未触发的普通或紧急作战" => {
            "In the Black Current Forest, you can only edit untriggered normal and emergency operations on the main map."
        }
        "请选择关卡" => "Select a stage.",
        "本层对应作战池中没有此关卡" => "This stage is not in the selected combat pool for this floor.",
        "缺少迷雾节点原始数据" => "Original data for the hidden node is missing.",
        "迷雾节点与公开类型不一致" => "The hidden node type does not match the visible type.",
        "黑流树海使用固定网格，不能更改连线" => {
            "The Black Current Forest has a fixed grid. Its connections cannot be changed."
        }
        "目标节点不存在" => "Destination node not found.",
        "缺少目标坐标" => "Destination coordinates are missing.",
        "仅可编辑通向下一列的路线或解锁相邻纵向通路" => {
            "You can only edit routes to the next column or unlock adjacent vertical paths."
        }
        "缺少节点连线" => "Node connections are missing.",
        "须保留起点的免费前进路线和目标的免费入口" => {
            "Keep a free route forward from the starting node and a free way into the destination."
        }
        "路线操作无效或连线状态已变化" => "The route action is invalid or the connection changed.",

        "请选择干员" => "Select an operator.",
        "找不到可招募的干员" => "No recruitable operator found.",
        "该干员已在本局队伍中" => "This operator is already in the squad.",
        "本局尚无队伍" => "This run has no squad yet.",
        "账号未持有该干员" => "This account does not own that operator.",
        "缺少干员稀有度" => "Operator rarity is missing.",
        "缺少干员等级表" => "The operator level table is missing.",
        "干员精一等级上限缺失" => "The operator’s Elite 1 level cap is missing.",
        "账号干员资料无效" => "Invalid operator data on this account.",
        "请选择账号或预设练度" => "Choose account or preset operator stats.",
        "本局干员编号无效" => "Invalid operator ID for this run.",
        "干员不支持该精英阶段" => "This operator does not support that Elite rank.",
        "技能解锁条件无效" => "Invalid skill unlock requirements.",
        "请先清除干员各形态的专精" => "Clear Mastery for all forms of the operator first.",
        "请选择技能" => "Select a skill.",
        "干员当前形态无效" => "The operator’s current form is invalid.",
        "技能尚未解锁" => "The skill is still locked.",
        "缺少技能 ID" => "Skill ID is missing.",
        "缺少专精解锁条件" => "Mastery unlock requirements are missing.",
        "该技能不支持此专精等级" => "This skill does not support that Mastery level.",
        "专精需要精二及满级技能" => "Mastery requires Elite 2 and maximum skill level.",
        "请先完成正在进行的招募，再修改队伍" => "Finish recruitment before changing the squad.",
        "请选择本局干员" => "Select an operator from this run.",
        "该干员已离队" => "This operator has left the squad.",
        "请先确认该干员派遣归来" => "Confirm the operator’s return from dispatch first.",
        "缺少该干员的内容包资料" => "The content pack lacks data for this operator.",
        "缺少目标数值" => "The target value is missing.",
        "未知的本局干员操作" => "Unknown operator action for this run.",

        "本局已经持有该藏品或同系列藏品" => "This run already has this collectible or another from the same series.",
        "缺少藏品库存" => "Collectible inventory is missing.",
        "未写入藏品" => "The collectible was not saved.",
        "招募券正在使用该藏品，请先完成或放弃招募" => {
            "A recruitment voucher is using this collectible. Finish or cancel recruitment first."
        }
        "请先在游戏中选择初始招募组合" => "Choose your starting recruitment set in the game first.",
        "当前主题缺少该招募券的候选配置" => "The current theme has no candidate list for this recruitment voucher.",
        "缺少当前主题" => "The current theme is missing.",
        "请选择本局物品" => "Select an item from this run.",
        "请先处理完本局事件再替换通宝" => "Resolve the current run events before replacing a coin.",
        "当前主题没有该通宝" => "This coin is unavailable in the current theme.",
        "请选择钱袋中的通宝" => "Select a coin from the purse.",
        "该位置已经是这枚通宝" => "That slot already holds this coin.",
        "物品不属于当前主题" => "This item does not belong to the current theme.",
        "该物品不能放入所选库存" => "This item cannot be stored in the selected inventory.",
        "本局库存已变更，请刷新后重试" => "The run inventory changed. Refresh and try again.",
        "数量应为正整数且不超过 2147483647" => {
            "Quantity must be a positive integer no greater than 2,147,483,647."
        }
        "该招募券已处理" => "This recruitment voucher has already been processed.",
        "当前不能放弃该招募券" => "This recruitment voucher cannot be discarded right now.",
        "库存无效" => "Invalid inventory.",
        "不支持该库存操作" => "Unsupported inventory action.",

        "当前已不在普通整备阶段，请刷新回合状态" => "The regular preparation phase has ended. Refresh the round status.",
        "本次操作没有产生变更" => "This action made no changes.",
        "请选择盟约" => "Select a synergy.",
        "当前模式不能调整此盟约层数" => "This mode does not allow changes to this synergy’s stacks.",
        "盟约层数应为 0 到 999" => "Synergy stacks must be between 0 and 999.",
        "未知的卫戍协议局内操作" => "Unknown Stronghold Protocol round action.",
        "操作后的回合金币超出范围" => "The resulting round coin balance is out of range.",
        "仅普通棋盘支持编辑干员" => "Operators can only be edited on a regular board.",
        "卫戍协议干员不在本局可选棋池" => "This operator is outside the pool for this Stronghold Protocol run.",
        "卫戍协议干员实例不存在" => "Stronghold Protocol operator instance not found.",
        "卫戍协议干员无法晋升" => "This Stronghold Protocol operator cannot be promoted.",
        "卫戍协议干员无法降阶" => "This Stronghold Protocol operator cannot be demoted.",
        "未知的卫戍协议干员编辑操作" => "Unknown Stronghold Protocol operator edit.",
        "卫戍协议干员朝向无效" => "Invalid operator direction in Stronghold Protocol.",
        "卫戍协议干员没有站位" => "The Stronghold Protocol operator has no position.",
        "请先撤回干员的召唤物再移动" => "Withdraw the operator’s summons before moving.",

        "卫戍协议装备不存在" => "Stronghold Protocol equipment not found.",
        "卫戍协议装备实例不存在" => "Stronghold Protocol equipment instance not found.",
        "指定卫戍协议装备未佩戴" => "The specified Stronghold Protocol equipment is not equipped.",
        "该卫戍协议装备无法升级" => "This Stronghold Protocol equipment cannot be upgraded.",
        "无效的卫戍协议装备编辑操作" => "Invalid Stronghold Protocol equipment edit.",
        "当前商店配置不可用" => "The current shop configuration is unavailable.",
        "卫戍协议免费刷新次数超限" => "The Stronghold Protocol free refresh limit was exceeded.",
        "卫戍协议商店槽位无效" => "Invalid Stronghold Protocol shop slot.",
        "请选择卫戍协议商品" => "Select a Stronghold Protocol shop item.",
        "卫戍协议商品不可用或库存不足" => "This Stronghold Protocol item is unavailable or out of stock.",
        "未知的卫戍协议商店编辑操作" => "Unknown Stronghold Protocol shop edit.",
        "无效的卫戍协议商店槽位数" => "Invalid Stronghold Protocol shop slot count.",

        "卫戍协议干员整备区已满" => "The Stronghold Protocol operator bench is full.",
        "卫戍协议装备整备区已满" => "The Stronghold Protocol equipment bench is full.",
        "请先完成临时调度" => "Finish temporary deployment first.",
        "卫戍协议商店等级不可用" => "This Stronghold Protocol shop level is unavailable.",
        "卫戍协议干员的装备栏已满" => "This Stronghold Protocol operator has no free equipment slots.",
        "卫戍协议装备实例不可用" => "This Stronghold Protocol equipment instance is unavailable.",
        "卫戍协议博士投影的目标无法晋升" => "The target of the Doctor’s projection cannot be promoted.",
        "卫戍协议晋升目标不存在" => "Stronghold Protocol promotion target not found.",
        "卫戍协议移除目标不存在" => "Stronghold Protocol removal target not found.",
        "卫戍协议变换目标不存在" => "Stronghold Protocol transformation target not found.",
        "卫戍协议复制目标不存在" => "Stronghold Protocol copy target not found.",
        "卫戍协议变换干员不在本局棋池" => "The transformed operator is outside the pool for this run.",
        "卫戍协议装备调配池已用尽" => "The Stronghold Protocol equipment pool is depleted.",
        "卫戍协议奖励干员不在本局棋池" => "The reward operator is outside the pool for this run.",
        "卫戍协议可供特招的装备不足" => "Not enough equipment is available for special recruitment.",
        "卫戍协议目标干员没有第一盟约" => "The selected operator has no primary synergy.",
        "卫戍协议调度中心的干员不足" => "There are too few operators in the dispatch center.",
        "卫戍协议道具的可用招募候选不足" => "There are too few recruitment candidates for this item.",
        "卫戍协议没有符合条件的寻呼干员" => "No operators are eligible for paging.",
        "同盟模拟的信标需要可接收此干员的队友" => "The co-op beacon needs a teammate who can accept this operator.",
        "信标不能用于自编干员" => "The beacon cannot be used on a custom operator.",
        "卫戍协议信标的同阶干员不足" => "There are too few operators of the same tier for the beacon.",
        "卫戍协议部署上限已达到" => "The Stronghold Protocol deployment limit has been reached.",
        "无效的卫戍协议棋子站位" => "Invalid Stronghold Protocol piece position.",
        "卫戍协议部署数量不符或超限" => "The Stronghold Protocol deployment count is incorrect or exceeds the limit.",
        "卫戍协议站位引用了无效实例" => "A Stronghold Protocol position references an invalid instance.",
        "卫戍协议棋子或站位不可用" => "The Stronghold Protocol piece or position is unavailable.",
        "卫戍协议部署数量超限" => "The Stronghold Protocol deployment count exceeds the limit.",
        "卫戍协议棋子站位个数超限" => "Too many pieces have assigned positions in Stronghold Protocol.",
        "卫戍协议站位冲突" => "Stronghold Protocol positions overlap.",
        _ => return None,
    })
}
