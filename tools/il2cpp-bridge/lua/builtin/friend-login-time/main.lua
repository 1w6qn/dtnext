-- 好友最近登录：原灰色标签显示 yyyy-MM-dd，原时间胶囊显示 HH:mm:ss。
-- lastOnlineTime 已由游戏反序列化为本地 DateTime，不再次转换时区。
-- 只改原生文本和 TwoStateToggle 状态，沿用字体、best-fit 与卡片布局。

DTNEXT_PLUGINS = DTNEXT_PLUGINS or {}
local previous = DTNEXT_PLUGINS["friend-login-time"]
if previous ~= nil then previous:disable() end

local M = { name = "friend-login-time", enabled = false, patched = 0, failed = 0 }
local Item, Text, Resources, State, Object
local entries = {}
local options = {showSeconds=true,dateFormat='yyyy-MM-dd'}

local function emit(kind, message)
  pcall(function() dtnext.emit(M.name, kind, message) end)
end

local function alive(object)
  return object ~= nil and object.gameObject ~= nil
end

local function ready()
  if Item ~= nil then return true end
  local ok = pcall(function()
    local item = CS.Torappu.UI.Friend.FriendListItemBase
    xlua.private_accessible(item)
    Text = CS.UnityEngine.UI.Text
    Resources = CS.UnityEngine.Resources
    Object = CS.UnityEngine.Object
    State = CS.Torappu.UI.TwoStateToggle.State
    Item = item
  end)
  return ok
end

local function remember(item)
  local toggle, away = item._onlineState, item._awayTime
  if not alive(toggle) or not alive(away) then return nil end
  local labels = toggle:GetComponentsInChildren(typeof(Text), true)
  for i = 0, labels.Length - 1 do
    local label = labels[i]
    if alive(label) and label.gameObject.name == "const_text" then
      local entry = { item = item, toggle = toggle, away = away, label = label,
        labelText = label.text, awayText = away.text, state = toggle.state,
        data = item.m_friendData }
      entries[item] = entry
      return entry
    end
  end
  return nil
end

local function observe_native(entry)
  -- ApplyData 可在两次轮询之间复用卡片。逐字段认领插件最后写入的值，
  -- 原生已经重写的字段不再属于插件，停用/重载时不能用旧快照覆盖它。
  local labelChanged = entry.label.text ~= entry.day
  local awayChanged = entry.away.text ~= entry.time
  local rebound = entry.item.m_friendData ~= entry.data
  if labelChanged then entry.labelText = entry.label.text end
  if awayChanged then
    entry.awayText = entry.away.text
  elseif rebound then
    -- 新绑定没有可观察的原生相对时间，旧好友的快照不能用于新好友。
    entry.awayText = nil
  end
  if labelChanged or awayChanged or rebound or entry.toggle.state ~= entry.ownedState then
    -- 原生状态可能恰好也为 UNSELECT，不能仅靠枚举值判断所有权。
    entry.state = entry.toggle.state
  end
  entry.data = entry.item.m_friendData
end

local function restore(entry)
  if not alive(entry.item) or not alive(entry.label) or not alive(entry.away)
    or not alive(entry.toggle) then return end
  observe_native(entry)
  if entry.label.text == entry.day then entry.label.text = entry.labelText end
  if entry.away.text == entry.time and entry.awayText ~= nil then entry.away.text = entry.awayText end
  if entry.toggle.state == entry.ownedState then entry.toggle.state = entry.state end
end

local function patch(item)
  local entry = entries[item]
  if entry ~= nil then
    -- ApplyData 会重写相对时间/切换“今日”状态：保存新好友的原生显示，
    -- 停用或转为隐私卡片时不能恢复到上一个好友。
    observe_native(entry)
  end
  local data = item.m_friendData
  local date = data ~= nil and data.lastOnlineTime or nil
  -- 隐私好友、默认/无效日期不展示精确时间。
  if data == nil or data.friendPrivate or date == nil or date.Year <= 1970 then
    if entry ~= nil then restore(entry); entries[item] = nil end
    return
  end
  local day, time = date:ToString(options.dateFormat), date:ToString(options.showSeconds and 'HH:mm:ss' or 'HH:mm')
  if entry == nil then entry = remember(item) end
  if entry == nil then return end
  -- 复用的卡片仍从当前 m_friendData 取时间；不缓存玩家或日期。
  entry.day, entry.time = day, time
  entry.ownedState = State.UNSELECT
  if entry.toggle.state ~= State.UNSELECT then entry.toggle.state = State.UNSELECT end
  if entry.label.text ~= day then entry.label.text = day end
  if entry.away.text ~= time then entry.away.text = time end
  M.patched = M.patched + 1
end

function M:update()
  if not M.enabled or not ready() then return end
  -- 场景销毁后释放引用；新建/复用的好友卡片下一次轮询自动补上。
  for item in pairs(entries) do
    local ok, valid = pcall(alive, item)
    if not ok or not valid then entries[item] = nil end
  end
  local ok, items = pcall(function()
    if Object and Object.FindObjectsOfType then return Object.FindObjectsOfType(typeof(Item)) end
    return Resources.FindObjectsOfTypeAll(typeof(Item))
  end)
  if not ok or items == nil then return end
  for i = 0, items.Length - 1 do
    local item = items[i]
    local success, err = pcall(function()
      if alive(item) and item.gameObject.activeInHierarchy then patch(item) end
    end)
    if not success then
      M.failed = M.failed + 1
      if M.failed <= 3 then emit("error", "更新好友登录时间失败：" .. tostring(err)) end
    end
  end
end

function M:enable()
  M.enabled = true
  M:update()
  emit("status", "已启用好友精确登录时间（日期 + 时:分:秒）")
end
function M:configure(config)
  options.showSeconds = config.showSeconds ~= false
  options.dateFormat = config.dateFormat or 'yyyy-MM-dd'
end

function M:disable()
  M.enabled = false
  for _, entry in pairs(entries) do pcall(restore, entry) end
  entries = {}
end

function M:status()
  return { enabled = M.enabled, patched = M.patched, failed = M.failed }
end

DTNEXT_PLUGINS[M.name] = M
if DTNEXT_MANAGER then DTNEXT_MANAGER:Apply(M.name)
elseif (DTNEXT_CONFIG or {}).friendLoginTime ~= false then M:enable() end
return M
