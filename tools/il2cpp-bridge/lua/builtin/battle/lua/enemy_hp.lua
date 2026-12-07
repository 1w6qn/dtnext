-- Lua 插件：enemy-hp
--
-- 战斗内给敌方血条补一个「当前/上限」数字（参考 DoctorateTs/reference/main.ts 的
-- EnemyHpSliderHook，但 2.7.91 的 HUD 已重构成插件式，`UIUnitHUD` 上没有
-- `_hpSlider` 了）。
--
-- 实现方式：每 `update()` 扫描 `Torappu.Battle.UI.UIHudEnemyHpSlider`（继承链
-- `UIHudEnemyHpSlider → UIFollowHpSlider → UIFollowSlider → UITextSlider`），
-- 对 `_text` 缺失或已销毁的实例：只借用原生字体创建干净 Text，居中挂到原生血条上方，
-- 写回 `UITextSlider._text`，并把 `_textMode` 设为 `A_SLASH_B`——之后
-- 游戏自己的 `SetValue(current, maximum)` 就会画「当前/上限」。
--
-- 不 hook `OnAttach`：那个方法需要「先做原逻辑再补 UI」，而 xlua.hotfix 不会
-- 自动调原方法；轮询既不改游戏逻辑，也不依赖 map/callback 注册。
--
-- 私有字段（`_text`/`_textMode`）靠 `xlua.private_accessible` 打开。`update()` 由
-- 战斗辅助按配置间隔调度；`DTNEXT_ENEMY_HP=0` 时默认不启用。

DTNEXT_PLUGINS = DTNEXT_PLUGINS or {}
if DTNEXT_PLUGINS['enemy-hp'] then DTNEXT_PLUGINS['enemy-hp']:disable() end
local B=DTNEXT_BATTLE
local owned = {}
local controller,scanOffset=nil,0
local SCAN_LIMIT,CREATE_LIMIT=96,16
local options = {fontSize=16}
local M = {
  name = "enemy-hp",
  enabled = false,
  patched = 0,
  failed = 0,
}

local xlua = _G.xlua
local Slider, Text, Object, Resources, Vector2, Vector3, Color, TextAnchor
local template = nil

local function emit(kind, text)
  pcall(dtnext.emit, "enemy-hp", kind, text)
end

local function ready()
  if Slider ~= nil then
    return true
  end
  local ok = pcall(function()
    Slider = CS.Torappu.Battle.UI.UIHudEnemyHpSlider
    Text = CS.UnityEngine.UI.Text
    Object = CS.UnityEngine.Object
    Resources = CS.UnityEngine.Resources
    Vector2 = CS.UnityEngine.Vector2
    Vector3 = CS.UnityEngine.Vector3
    Color = CS.UnityEngine.Color
    TextAnchor = CS.UnityEngine.TextAnchor
    if xlua ~= nil and type(xlua.private_accessible) == "function" then
      xlua.private_accessible(CS.Torappu.UI.UITextSlider)
      xlua.private_accessible(CS.Torappu.Battle.UI.UIHudEnemyHpSlider)
    end
  end)
  if not ok then
    Slider = nil
  end
  return ok
end

local function alive(object)
  if object == nil then return false end
  local ok, value = pcall(function() return Object.op_Implicit(object) end)
  if ok then return value == true end
  ok, value = pcall(function() return not Object.op_Equality(object, nil) end)
  if ok then return value == true end
  -- 一些 xLua 绑定不导出运算符；name 会访问原生对象，销毁后的包装会抛异常。
  ok, value = pcall(function() return object.name ~= nil end)
  return ok and value == true
end

local function usable_template(candidate)
  local ok, value = pcall(function()
    return alive(candidate) and alive(candidate.gameObject)
      and candidate.gameObject.activeInHierarchy and alive(candidate.font)
  end)
  return ok and value == true
end

local function find_template()
  if usable_template(template) then
    return template
  end
  template = nil
  local arr = Resources.FindObjectsOfTypeAll(typeof(Text))
  if arr == nil then return nil end
  for i = 0, arr.Length - 1 do
    local candidate = arr[i]
    if usable_template(candidate) then
      template = candidate
      return candidate
    end
  end
  return nil
end

local function text_mode()
  local ok, value = pcall(function()
    return CS.Torappu.UI.UITextSlider.TextMode.A_SLASH_B
  end)
  if ok then
    return value
  end
  return nil
end

local function patch(slider,source)
  local clone, cloneGo, previousMode, modeChanged
  local ok, changed = pcall(function()
    if alive(slider._text) then
      return false
    end
    local U=CS.UnityEngine
    cloneGo=U.GameObject('DTNextEnemyHp')
    cloneGo.layer=slider.gameObject.layer
    cloneGo:AddComponent(typeof(U.RectTransform))
    clone=cloneGo:AddComponent(typeof(Text))
    if not alive(clone) then error("新建的 UnityEngine.UI.Text 已失效") end
    clone.font=source.font
    cloneGo:SetActive(true)
    clone.raycastTarget = false
    clone.fontSize = options.fontSize
    clone.color = Color(1, 0, 0, 1)
    clone.alignment = TextAnchor.MiddleCenter
    clone.resizeTextForBestFit=false
    clone.supportRichText=false
    clone.horizontalOverflow=U.HorizontalWrapMode.Overflow
    clone.verticalOverflow=U.VerticalWrapMode.Truncate
    clone.text = ""
    local rect = clone.rectTransform
    local bar=slider._slider
    local parent=alive(bar) and bar.transform or slider.transform
    rect:SetParent(parent, false)
    rect.anchorMin=Vector2(.5,1); rect.anchorMax=Vector2(.5,1); rect.pivot=Vector2(.5,0)
    rect.anchoredPosition3D = Vector3(0, 3, 0)
    rect.localScale = Vector3.one
    rect.localRotation=U.Quaternion.identity
    local width=120
    pcall(function() width=math.max(120,math.min(220,parent.rect.width)) end)
    rect.sizeDelta = Vector2(width, options.fontSize+6)
    local mode = text_mode()
    if mode ~= nil then
      previousMode = slider._textMode
      modeChanged = true
      slider._textMode = mode
    end
    -- 最后发布引用。创建失败不标记成功，后续扫描仍会重试。
    slider._text = clone
    owned[slider] = {text=clone,go=cloneGo,mode=previousMode,ownedMode=mode,changedMode=modeChanged}
    return true
  end)
  if ok then
    if changed then M.patched = M.patched + 1 end
    return changed
  else
    if cloneGo ~= nil then
      pcall(function() if slider._text == clone then slider._text = nil end end)
      pcall(function() cloneGo:SetActive(false) end)
      pcall(function() Object.Destroy(cloneGo) end)
    end
    if modeChanged then pcall(function() slider._textMode = previousMode end) end
    M.failed = M.failed + 1
    if M.failed <= 3 then
      emit("error", "补血条文本失败：" .. tostring(changed))
    end
  end
end

local function release(slider,entry)
  pcall(function()
    if alive(slider) and (slider._text==entry.text or not alive(slider._text)) then
      if slider._text==entry.text then slider._text=nil end
      if entry.changedMode and slider._textMode==entry.ownedMode then slider._textMode=entry.mode end
    end
  end)
  pcall(function()
    if alive(entry.go) then entry.go:SetActive(false); Object.Destroy(entry.go) end
  end)
end
local function clear()
  for slider,entry in pairs(owned) do release(slider,entry) end
  owned={}; template=nil; scanOffset=0
end
function M:update()
  if not M.enabled then return end
  local c,ui=B.context()
  if c~=controller or not ui then
    if controller then clear() end
    controller=ui and c or nil
  end
  if not controller or B.get(controller,'isPlaying')~=true
    or B.get(controller,'isFinished')~=false or not ready() then return end
  for slider,entry in pairs(owned) do
    local ok,valid=pcall(function() return alive(slider) and alive(entry.text) and slider._text==entry.text end)
    if not ok or not valid then release(slider,entry); owned[slider]=nil end
  end
  local ok, arr = pcall(function()
    if Object.FindObjectsOfType then return Object.FindObjectsOfType(typeof(Slider)) end
    return Resources.FindObjectsOfTypeAll(typeof(Slider))
  end)
  if not ok or arr == nil then
    return
  end
  local n=arr.Length
  if n==0 then scanOffset=0; return end
  local source, looked, attempts=nil,false,0
  for _=1,math.min(n,SCAN_LIMIT) do
    local slider=arr[scanOffset%n]
    scanOffset=(scanOffset+1)%n
    pcall(function()
      if alive(slider) and slider.gameObject.activeInHierarchy and not alive(slider._text) then
        if not looked then looked=true; source=find_template() end
        if source then attempts=attempts+1; patch(slider,source) end
      end
    end)
    if attempts>=CREATE_LIMIT then break end
  end
end

function M:enable()
  M.enabled = true
  emit("status", "敌方血量已启用（居中跟随原生血条，原生逻辑更新数值）")
end

function M:disable()
  M.enabled = false
  clear()
  controller=nil
  emit('status', '敌方血量已停用，已回收插件创建的文本')
end
function M:configure(config)
  options.fontSize = config.fontSize or 16
  for slider,entry in pairs(owned) do
    local ok,valid=pcall(function()
      if not alive(slider) or not alive(entry.text) then return false end
      if entry.text.fontSize~=options.fontSize then entry.text.fontSize=options.fontSize end
      local rect=entry.text.rectTransform
      if rect.sizeDelta.y~=options.fontSize+6 then rect.sizeDelta=Vector2(rect.sizeDelta.x,options.fontSize+6) end
      return true
    end)
    if not ok or not valid then release(slider,entry); owned[slider]=nil end
  end
end

function M:status()
  return { enabled = M.enabled, patched = M.patched, failed = M.failed }
end

DTNEXT_PLUGINS = DTNEXT_PLUGINS or {}
DTNEXT_PLUGINS["enemy-hp"] = M
if DTNEXT_MANAGER then DTNEXT_MANAGER:Apply(M.name)
elseif (DTNEXT_CONFIG or {}).enemyHp then
  M:enable()
end
return M
