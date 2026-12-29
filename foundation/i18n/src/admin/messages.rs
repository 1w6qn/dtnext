pub(super) fn english(message: &str) -> Option<&'static str> {
    Some(match message {
        "读取请求体超时" => "Timed out while reading the request body.",
        "管理响应编码失败" => "Failed to encode the admin response.",
        "缺少或无效的管理凭据" => "Missing or invalid admin credentials.",
        "请求来源不在允许列表" => "This request origin is not allowed.",
        "分片读请求超时" => "Timed out while reading from the shard.",
        "分片不可用" => "Shard unavailable.",
        "方法不允许" => "Method not allowed.",
        "CSRF 校验失败" => "CSRF validation failed.",
        "管理面处于只读模式" => "The Admin Console is in read-only mode.",
        "玩家写操作需要操作员权限" => "Operator access is required to modify player data.",
        "缺少 token 字段" => "The token field is missing.",
        "缺少 ticket 字段" => "The ticket field is missing.",
        "存档导入结果未确认，请勿重复覆盖。请在分片恢复后核对存档" => {
            "Save import unconfirmed. Do not overwrite again. Verify the save when the shard recovers."
        }
        "写入未提交，控制通道暂不可用。" => "Write not submitted. The control channel is temporarily unavailable.",
        "deltaTime 必须为 1–86400 整数秒，expectedSerial 必须为非负整数" => {
            "deltaTime must be a whole number of seconds from 1 to 86,400. expectedSerial must be a nonnegative integer."
        }
        "目标玩家或基建存档不存在" => "Player or base save not found.",
        "快进序号或基建时钟已变化；请核对是否已提交，不要直接重发" => {
            "The sequence or base clock changed. Check whether the fast-forward was submitted before retrying."
        }
        "快进未确认；用原序号重试不会重复快进" => {
            "Fast-forward unconfirmed. Retrying with the original sequence will not advance time twice."
        }
        "存档备份暂不可用；请刷新列表和存档状态" => {
            "Backups are temporarily unavailable. Refresh the list and save status."
        }
        "目标玩家不存在" => "Target player not found.",
        "邮箱暂不可用；发送失败时请用同一预览重试" => {
            "The inbox is temporarily unavailable. If sending failed, retry using the same preview."
        }
        "请等待旧授权码过期" => "Wait for the previous authorization code to expire.",
        "本机 Lua 控制台写入未启用" => "Local Lua console writes are disabled.",
        "UID 无效" => "Invalid UID.",
        "玩家不存在" => "Player not found.",
        "内容分类不存在" => "Content category not found.",
        "搜索词最多 100 字" => "Search terms can contain up to 100 characters.",
        "分区不存在" => "Partition not found.",
        "分区内容超过 256 KiB，请用导出工具查看" => "This partition exceeds 256 KiB. Use the export tool to view it.",
        "接口不存在" => "Endpoint not found.",
        "该序号已不在抓包环中" => "This capture is no longer in the ring buffer.",
        "邮件请求 JSON 无效" => "Invalid mail request JSON.",
        "发送需要预览摘要与幂等键" => "Sending mail requires a preview digest and an idempotency key.",
        "备份操作请求无效" => "Invalid backup request.",
        "基建快进需要 deltaTime（整数秒）" => "Fast-forwarding the base requires deltaTime in whole seconds.",
        "历史序号必须是非负整数" => "A history sequence must be a nonnegative integer.",
        "请单独查询事件序号、起止序号（from ≤ to）、历史序号与分区或路径，或组合列表筛选条件" => {
            "Query a single event, a range (from ≤ to), a sequence with a partition or path, or a combination of list filters."
        }
        "历史路径缺少分区名" => "The history path is missing a partition name.",
        "path 必须是包含分区名的绝对 JSON Pointer，如 /status/gold" => {
            "Enter an absolute JSON Pointer with a partition name, such as /status/gold."
        }
        "JSON Pointer 中 ~ 只能用作 ~0 或 ~1 转义" => {
            "In JSON Pointer, ~ is only valid in ~0 and ~1 escape sequences."
        }
        "时间轴不记录服务端扩展分区" => "The timeline excludes the server extension partition.",
        "内存分片未启用持久化时间轴" => "Persistent history is disabled on in-memory shards.",
        "历史结果过大，请缩小比较范围或改查单次变更" => {
            "The history result is too large. Narrow the comparison range or inspect a single change."
        }
        "无法读取该条记录" => "Unable to read this entry.",
        "时间轴中缺少分区" => "The partition is missing from the timeline.",
        "时间轴中缺少父对象" => "The parent object is missing from the timeline.",
        "历史路径的父级不是对象" => "The parent of this history path is not an object.",

        "目标 UID 无效" => "Invalid target UID.",
        "附件发放规则无效" => "Invalid attachment delivery rules.",
        "未加载内容包，无法核对附件期限" => "No content pack is loaded. Attachment expiry cannot be verified.",
        "邮件编号无效" => "Invalid mail ID.",
        "邮件已更新或删除，请刷新后重试" => "The message was updated or deleted. Refresh and try again.",
        "仅可操作尚未领取的运营邮件" => "Only unclaimed operator mail can be changed.",
        "幂等键必须为 32 位小写十六进制" => "The idempotency key must contain 32 lowercase hexadecimal digits.",
        "同一幂等键已用于不同邮件" => "The idempotency key was already used for a different message.",
        "邮件与预览不一致，请重新预览" => "The message differs from the preview. Preview it again.",
        "邮件已过期，无法编辑" => "Expired mail cannot be edited.",
        "邮箱达到运营写入上限" => "The inbox has reached its operator mail limit.",
        "附件 ID 不得重复，数量须为 1 至 1000000" => {
            "Each attachment ID must be unique and each quantity must be between 1 and 1,000,000."
        }
        "当前内容包没有可发放的该附件" => "This attachment is unavailable in the current content pack.",
        "干员及所有权附件数量无效" => "Invalid quantity for an operator or ownership attachment.",
        "该附件缺少原生发放规则或独立有效期，请核对物品与时间" => {
            "This attachment lacks a delivery rule or separate expiry. Check the item and expiry time."
        }
        "附件原生或指定期限已过，不能补发失效物品" => {
            "The original or specified expiry has passed. Expired items cannot be reissued."
        }
        "请填写有效标题、正文或附件；有效期为 1 至 90 天，附件最多 10 项" => {
            "Enter a valid subject and a message or attachments. Set expiry to 1–90 days and include up to 10 attachments."
        }
        "发件人不是当前内容包的原生 ID" => "The sender ID is not in the current content pack.",
        "所选盖戳不在当前原生邮件夹目录" => "The selected stamp is missing from the current mail collection.",
        "盖戳内容须与原包完全一致；修改正文、发件人或附件时请移除盖戳" => {
            "Stamped mail must exactly match the original pack. Remove the stamp to change the message, sender, or attachments."
        }
        "当前玩家的生日或入职日期不符合这封盖戳的原生条件；可移除盖戳再手动补发" => {
            "The player’s birthday or start date does not qualify for this stamp. Remove it to reissue the mail manually."
        }
        "动态盖戳与当前玩家条件不一致" => "The player does not qualify for this dynamic stamp.",

        "目标 UID 必须为 1 至 64 个非控制字符" => {
            "Use 1–64 characters for the target UID, excluding control characters."
        }
        "目标已有存档，请重新预览后确认覆盖" => {
            "The target already has a save. Preview it again and confirm the overwrite."
        }
        "目标存档不存在，请重新预览后创建" => "The target save is missing. Preview again before creating it.",
        "官服快照覆盖必须使用差异预览凭据" => {
            "Overwriting with an official server snapshot requires a change preview token."
        }
        "本地邮件夹记录无法安全合并" => "Local mail collection records cannot be safely merged.",
        "本地存档已发生变化，请重新预览后确认" => "The local save changed. Preview again before confirming.",
        "存档 JSON 无效" => "Invalid save JSON.",
        "syncData 响应未成功" => "The syncData request was unsuccessful.",
        "官服快照来源信息无效" => "Invalid official server snapshot source.",
        "官服快照未成功读取" => "Could not read the official server snapshot.",
        "存档必须包含玩家对象" => "The save must contain a player object.",
        "存档必须包含 troop.chars 和 dungeon.stages 对象" => {
            "The save must contain troop.chars and dungeon.stages objects."
        }
        "存档缺少 inventory 对象" => "The save lacks an inventory object.",
        "存档缺少 status 对象" => "The save lacks a status object.",
        "官服快照 UID 与来源不一致" => "The official server snapshot UID differs from the source UID.",
        "官服快照与本地资源发行版本不一致" => {
            "The official server snapshot and local resources are from different releases."
        }
        "官服快照无法转换为本地玩家存档" => "Cannot convert the official server snapshot to a local save.",
        "官服邮件夹快照无法安全导入" => "The official server mail collection snapshot cannot be safely imported.",
        "本地档的官服来源无效，请新建存档" => {
            "The local save has an invalid official server source. Create a new save."
        }
        "本地档属于另一个官服 UID，请新建存档" => {
            "The local save belongs to a different official server UID. Create a new save."
        }

        "备份 ID 无效" => "Invalid backup ID.",
        "玩家存档超过 8 MiB 备份上限" => "The player save exceeds the 8 MiB backup limit.",
        "备注最多 60 个字符且不能有控制字符" => "Notes can contain up to 60 characters, excluding control characters.",
        "该备份 ID 已被使用" => "This backup ID is already in use.",
        "备份位已满，请先删除不再需要的备份" => "All backup slots are full. Delete an unneeded backup first.",
        "备份不存在" => "Backup not found.",
        "备份与当前内容包不同，不能跨包恢复" => {
            "The backup uses a different content pack. Switch to its original pack before restoring."
        }
        "当前存档或备份已变化，请重新预览" => "The current save or backup changed. Preview again.",
        "需要一个空备份位来保留恢复前的存档" => {
            "A free backup slot is required to preserve the current save before restoring."
        }

        "未收到最终写入回执，结果未知；请刷新核对，不要重复提交。" => {
            "The write outcome is unknown because no final receipt arrived. Refresh to verify. Do not resubmit."
        }
        "页面不存在" => "Page not found.",
        "控制台未启用" => "The console is disabled.",
        "分片 id 必须是数字" => "The shard ID must be a number.",
        "分片不存在" => "Shard not found.",
        "limit 必须是正整数" => "limit must be a positive integer.",
        "limit 和 offset 必须是非负整数" => "limit and offset must be nonnegative integers.",
        "offset 必须是非负整数" => "offset must be a nonnegative integer.",
        "items 不能为空" => "items cannot be empty.",
        "抓包上报体不是合法 JSON" => "Invalid capture upload JSON.",
        "since 必须是非负整数游标" => "since must be a nonnegative integer cursor.",
        "status 必须是 2xx/4xx/5xx 或 2/4/5" => "status must be 2xx/4xx/5xx or 2/4/5.",
        "status 类别必须在 1..=5" => "The status class must be between 1 and 5.",
        "序号必须是正整数" => "The sequence number must be a positive integer.",
        "partition 仅用于查询指定序号的分区，不能与 path 同时使用" => {
            "Use partition only with a specific sequence number. It cannot be combined with path."
        }
        "缺少时间轴记录" => "Timeline entry is missing.",
        "时间轴游标损坏" => "The timeline cursor is corrupt.",
        "时间轴游标越界" => "The timeline cursor is out of bounds.",

        "龙门币请求无效" => "Invalid LMD request.",
        "请先预览相同的余额变更" => "Preview the same balance change first.",
        "无效的余额或玩家存档" => "Invalid balance or player save.",
        "当前余额已变更，请重新授权并预览" => "The balance changed. Authorize and preview the change again.",
        "此关卡没有保存作战录像" => "No battle replay was saved for this stage.",
        "关卡编号无效" => "Invalid stage ID.",
        "mode 必须为 preview、create 或 replace" => "mode must be preview, create or replace.",
        "存档预览凭据无效" => "Invalid save preview token.",
        "奇象交换或存档替换尚未完成，请在恢复后重试" => {
            "An ArkHub exchange or save replacement is still in progress. Try again after recovery."
        }
        "存档编辑需要分区内容、原版本和提交标记" => {
            "Editing a save requires the partition data, original version and apply flag."
        }
        "存档分区已变更，请重新读取后再编辑" => "The save partition changed. Reload it before editing.",
        "玩家或存档分区不存在" => "Player or save partition not found.",
        "存档暂不可用，请重新读取并核对分区内容" => {
            "The save is temporarily unavailable. Reload and verify the partition data."
        }
        "当前本机玩家不存在" => "The current local player was not found.",
        "需要提交预览返回的存档版本" => "Submit the save version returned by the preview.",
        "仅本机管理员可结算已达成进度" => "Only a local administrator can claim earned progress.",
        "存档已更新，请重新预览" => "The save changed. Preview it again.",
        "未能确认结算，请先读取存档结果，不要重复提交" => {
            "Settlement is unconfirmed. Check the save before submitting again."
        }

        "玩家或编队不存在" => "Player or squad not found.",
        "仅本机管理端可编辑编队" => "Squad editing is only available on the local admin console.",
        "编队编号无效" => "Invalid squad ID.",
        "slots 必须由空槽或干员实例编号组成" => "slots must contain only empty slots or operator instance IDs.",
        "编队槽位无效，或包含重复、未拥有的干员" => "A squad slot is invalid or contains a duplicate or unowned operator.",
        "编队已变更，请重新加载后再编辑" => "The squad changed. Reload it before editing.",
        "未能保存编队，请重新加载后核对" => "Could not save the squad. Reload it to check the result.",
        "仅本机管理端的管理员可调整基建" => "Only a local administrator can modify the base.",
        "玩家尚未建立基建" => "This player has not built a base yet.",
        "基建操作或房间状态无效" => "Invalid base action or room state.",
        "当前房间不支持此操作" => "This room does not support this action.",
        "房间已变更，请刷新后再试" => "The room changed. Refresh and try again.",
        "操作未生效，请核对施工时间、前置条件、建材、电力、进驻和待收取产物" => {
            "The change did not take effect. Check construction time, prerequisites, materials, power, staffing and uncollected products."
        }
        "基建服务暂不可用，请刷新核对" => "The base service is temporarily unavailable. Refresh to check its status.",

        "本机存档尚无此玩家" => "This player has no local save.",
        "仅本机管理端可查看好友" => "Friends can only be viewed on the local admin console.",
        "仅本机管理端可编辑好友" => "Friend editing is only available on the local admin console.",
        "好友操作 JSON 无效" => "Invalid friend action JSON.",
        "缺少好友操作" => "Friend action is missing.",
        "好友 UID 格式错误" => "Invalid friend UID format.",
        "不能操作自己的好友关系" => "You cannot change your own friend status.",
        "备注最多 32 字，不能包含控制字符" => {
            "Notes can contain up to 32 characters and cannot include control characters."
        }
        "不支持的好友操作" => "Unsupported friend action.",
        "当前内容包缺少有效的好友规则" => "The current content pack lacks valid friend rules.",
        "缺少好友 uid" => "Friend UID is missing.",
        "对方不接收好友申请" => "This player does not accept friend requests.",
        "好友关系已解除，请刷新好友列表" => "You are no longer friends. Refresh your friends list.",
        "不能向自己发送好友请求" => "You cannot send a friend request to yourself.",
        "对方已是你的好友" => "You are already friends with this player.",
        "好友请求已发送，请勿重复发送" => "A friend request has already been sent. Do not send another one.",
        "好友数量已达上限" => "You have reached the friend limit.",
        "今日添加好友数量已达上限" => "You have reached the daily limit for adding friends.",
        "无效的好友请求处理操作" => "Invalid friend request action.",
        "好友请求不存在或已处理" => "The friend request was not found or has already been handled.",

        "仅本机管理端的管理员可调整卫戍协议存档" => "Only a local administrator can modify a Stronghold Protocol save.",
        "仅本机管理端可查看卫戍协议存档" => "Stronghold Protocol saves can only be viewed on the local admin console.",
        "无效的卫戍协议存档操作" => "Invalid Stronghold Protocol save action.",
        "未找到玩家存档" => "Player save not found.",
        "字段或数值不受支持" => "Unsupported field or value.",
        "请结束现有模拟、结算或协作房间后再修改" => {
            "Finish the current simulation or settlement, or leave the co-op room before editing."
        }
        "赛季、字段或原值已变化，请刷新后再试" => "The season, field or previous value changed. Refresh and try again.",
        "卫戍协议存档暂不可用" => "The Stronghold Protocol save is temporarily unavailable.",
        _ => return None,
    })
}
