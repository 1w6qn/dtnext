-- 玩家仪表板 v2（用户视角重设计）
-- 从玩家日常需求出发，而非功能分类
-- F9 快捷键，自适应屏幕，实时更新关键指标

local UIBase = require('ui_base')
local Dashboard = require('dashboard_v2')

local old = DTNEXT_PLAYER_OVERLAY
if old and old.root then
  pcall(function() old.root:SetActive(false); CS.UnityEngine.Object.Destroy(old.root) end)
end

local P = {
  VERSION = '2.0',
  visible = false,
  alpha = 0,
  tick = 0,
  nextRefresh = 0,
  dirty = true,
  -- 响应式布局参数
  screenWidth = 1920,
  screenHeight = 1080,
  minPanelWidth = 320,
  maxPanelWidth = 500,
  panelHeight = 700,
  -- 当前计算结果
  panelWidth = 400,
  panelX = 0,
  panelY = -100,
}

setmetatable(P, {__index=UIBase})

local function clamp(v, min, max)
  if v < min then return min end
  if v > max then return max end
  return v
end

function P:CalculateLayout()
  -- 根据屏幕尺寸和比例计算最优面板尺寸和位置
  local screenW = CS.UnityEngine.Screen.width or 1920
  local screenH = CS.UnityEngine.Screen.height or 1080

  -- 面板宽度：屏幕宽度的 18-26%，但不超过 min/max
  local panelW = clamp(screenW * 0.22, self.minPanelWidth, self.maxPanelWidth)

  -- 面板高度：屏幕高度的 60-75%
  local panelH = clamp(screenH * 0.65, 500, screenH - 100)

  -- 位置：右上角留 20px 边距
  local posX = screenW - panelW - 20
  local posY = 20

  self.panelWidth = panelW
  self.panelHeight = panelH
  self.panelX = posX
  self.panelY = posY
  self.screenWidth = screenW
  self.screenHeight = screenH
end

function P:Build()
  if self:Built() then return end

  self.controls = {}
  self.nodes = {}
  self.sections = {}
  self.items = {}
  self.appliedScale = nil

  if not (alive(self.font) and alive(self.displayFont) and alive(self.numberFont)) then
    self.font, self.displayFont, self.numberFont = self:ResolveFont()
  end
  if not alive(self.font) then error('找不到可用中文字体') end

  self:CalculateLayout()
  local palette = self.PALETTES.dashboard

  local ok, err = pcall(function()
    local root, rootRect = self:CreateGameObject('DTNextPlayerOverlay', nil)
    rootRect.anchorMin = CS.UnityEngine.Vector2(0, 0)
    rootRect.anchorMax = CS.UnityEngine.Vector2(1, 1)
    rootRect.offsetMin = CS.UnityEngine.Vector2(0, 0)
    rootRect.offsetMax = CS.UnityEngine.Vector2(0, 0)

    self.root = root
    self.canvas = root:AddComponent(typeof(CS.UnityEngine.Canvas))
    self.canvas.renderMode = CS.UnityEngine.RenderMode.ScreenSpaceOverlay
    self.canvas.sortingOrder = 29999

    root:AddComponent(typeof(CS.UnityEngine.UI.GraphicRaycaster))

    self.scaler = root:AddComponent(typeof(CS.UnityEngine.UI.CanvasScaler))
    self.scaler.uiScaleMode = CS.UnityEngine.UI.CanvasScaler.ScaleMode.ScaleWithScreenSize
    self.scaler.referenceResolution = CS.UnityEngine.Vector2(1920, 1080)
    self.scaler.screenMatchMode = CS.UnityEngine.UI.CanvasScaler.ScreenMatchMode.MatchWidthOrHeight
    self.scaler.matchWidthOrHeight = 0.5

    -- 主面板
    self.panel, self.panelRect = self:CreateGameObject('DTNextPlayerPanel', root.transform)
    self:PlaceRect(self.panelRect, 0, 1, self.panelX, self.panelY, self.panelWidth, self.panelHeight)

    self.group = self.panel:AddComponent(typeof(CS.UnityEngine.CanvasGroup))
    self.group.blocksRaycasts = true
    self.group.interactable = true
    self.group.alpha = 1

    -- 背景（略深的卡片效果）
    self:CreateImage('Background', self.panel.transform, 0, 1, 0, 0, self.panelWidth, self.panelHeight,
                     self:TintColor(palette, 'bg')).raycastTarget = true

    -- 顶栏：标题 + 关闭按钮
    self:CreateImage('Header', self.panel.transform, 0, 1, 0, 0, self.panelWidth, 50,
                     self:TintColor(palette, 'panel'))
    self:CreateImage('HeaderAccent', self.panel.transform, 0, 1, 0, 0, 3, 50,
                     self:TintColor(palette, 'active'))

    self.titleText = self:CreateText('Title', self.panel.transform, 0, 1, 12, -12, 200, 26, 16,
                                      self:TintColor(palette, 'white'), CS.UnityEngine.TextAnchor.MiddleLeft)
    self:SetText(self.titleText, '待办')

    self.closeButton = self:CreateText('Close', self.panel.transform, 0, 1, self.panelWidth - 50, -12, 40, 26, 14,
                                        self:TintColor(palette, 'muted'), CS.UnityEngine.TextAnchor.MiddleCenter)
    self:SetText(self.closeButton, 'F9')

    -- 分隔线
    self:CreateImage('HeaderRule', self.panel.transform, 0, 1, 0, -50, self.panelWidth, 1,
                     self:TintColor(palette, 'dim'))

    -- 滚动区域容器
    self.scrollView, self.scrollRect = self:CreateGameObject('ScrollView', self.panel.transform)
    self:PlaceRect(self.scrollRect, 0, 1, 0, -52, self.panelWidth, self.panelHeight - 102)

    -- 禁用滚动视图的自身图像，只留边界
    -- （可选：添加 ScrollRect 组件以支持鼠标滚轮）

    -- 内容容器
    self.itemsContainer, self.itemsRect = self:CreateGameObject('ItemsContainer', self.scrollView.transform)
    self:PlaceRect(self.itemsRect, 0, 1, 8, 0, self.panelWidth - 16, 10000)
    self.itemsContainer:AddComponent(typeof(CS.UnityEngine.LayoutGroup)).type = 'Vertical'

    -- 底栏：资源概览 + 最后更新时间
    self:CreateImage('Footer', self.panel.transform, 0, 1, 0, -self.panelHeight, self.panelWidth, 50,
                     self:TintColor(palette, 'panel'))
    self:CreateImage('FooterRule', self.panel.transform, 0, 1, 0, -self.panelHeight, self.panelWidth, 1,
                     self:TintColor(palette, 'dim'))
    self:CreateImage('FooterAccent', self.panel.transform, 0, 1, 0, -self.panelHeight, 3, 50,
                     self:TintColor(palette, 'caution'))

    self.statusText = self:CreateText('Status', self.panel.transform, 0, 1, 12, -self.panelHeight,
                                       self.panelWidth - 80, 50, 10, self:TintColor(palette, 'muted'),
                                       CS.UnityEngine.TextAnchor.MiddleLeft)
    self:SetText(self.statusText, '加载中...')

    CS.UnityEngine.Object.DontDestroyOnLoad(root)
    self.alpha = self.visible and 1 or 0
    self.group.alpha = self.alpha
    self:SetActive(root, self.visible)
    self.dirty = true
    self.error = nil
    self:Refresh(true)
  end)

  if not ok then
    if self.root then pcall(function() self.root:SetActive(false); CS.UnityEngine.Object.Destroy(self.root) end) end
    self.root = nil
    error(err, 0)
  end
end

function P:Built()
  return alive(self.root) and alive(self.canvas) and alive(self.panel) and alive(self.group)
end

function P:Refresh(force)
  if not self.root or (not self.visible and not force) then return end

  local snapshot = Dashboard:Snapshot()
  if not snapshot then return end

  if self.dirty then
    -- 清空旧项
    if self.itemsContainer then
      for i = #self.itemsContainer.transform - 1, 0, -1 do
        pcall(function() CS.UnityEngine.Object.Destroy(self.itemsContainer.transform:GetChild(i).gameObject) end)
      end
    end
    self.sections = {}
    self.items = {}

    local palette = self.PALETTES.dashboard
    local itemY = 0

    -- 渲染各个分段：紧急 → 日常 → 进度 → 资源
    for _, section in ipairs(snapshot.sections) do
      if #section.items > 0 then
        -- 分段标题
        local secHeaderGo, _ = self:CreateGameObject('SecHeader_' .. section.id, self.itemsContainer.transform)
        local secHeaderText = self:CreateText('SecTitle', secHeaderGo.transform, 0, 1, 4, 0,
                                              self.panelWidth - 24, 28, 12,
                                              self:TintColor(palette, section.color or 'dim'),
                                              CS.UnityEngine.TextAnchor.MiddleLeft)
        self:SetText(secHeaderText, section.title .. ' (' .. #section.items .. ')')

        -- 分段项
        for _, item in ipairs(section.items) do
          local itemGo, _ = self:CreateGameObject('Item_' .. item.action, self.itemsContainer.transform)

          -- 项背景
          local itemBg = self:CreateImage('ItemBg', itemGo.transform, 0, 1, 0, 0,
                                          self.panelWidth - 16, 44,
                                          self:TintColor(palette, item.bgColor or 'surface'))
          itemBg.raycastTarget = true

          -- 交互按钮
          local button = itemGo:AddComponent(typeof(CS.UnityEngine.UI.Button))
          button.targetGraphic = itemBg

          -- 图标 + 标题
          local itemIconText = self:CreateText('Icon', itemGo.transform, 0, 1, 4, 0,
                                               16, 32, 14, self:TintColor(palette, 'text'),
                                               CS.UnityEngine.TextAnchor.MiddleCenter)
          self:SetText(itemIconText, item.icon or '•')

          local itemTitleText = self:CreateText('Title', itemGo.transform, 0, 1, 24, -2,
                                                self.panelWidth - 80, 16, 11,
                                                self:TintColor(palette, 'text'),
                                                CS.UnityEngine.TextAnchor.UpperLeft)
          self:SetText(itemTitleText, item.title)

          local itemSubText = self:CreateText('Sub', itemGo.transform, 0, 1, 24, -20,
                                              self.panelWidth - 80, 14, 9,
                                              self:TintColor(palette, 'muted'),
                                              CS.UnityEngine.TextAnchor.UpperLeft)
          self:SetText(itemSubText, item.subtitle)

          -- 计数或状态徽章
          if item.count and item.count > 0 then
            local badge = self:CreateImage('Badge', itemGo.transform, 0, 1,
                                           self.panelWidth - 44, -6, 28, 20,
                                           self:TintColor(palette, item.badgeColor or 'active'))
            badge.raycastTarget = false

            local countText = self:CreateText('Count', itemGo.transform, 0, 1,
                                              self.panelWidth - 44, -6, 28, 20, 10,
                                              self:TintColor(palette, 'white'),
                                              CS.UnityEngine.TextAnchor.MiddleCenter)
            self:SetText(countText, tostring(item.count))
          end

          -- 按钮点击
          button.onClick:AddListener(function()
            local result = Dashboard:Toggle(item.action)
            if result and result.ok then
              self:SetText(self.statusText, result.title or '操作成功')
            else
              self:SetText(self.statusText, (result and result.error) or '操作失败')
            end
          end)

          table.insert(self.items, item)
        end
      end
    end

    -- 底栏状态：资源简览 + 时间
    local statusLine = string.format('理智 %d/%d | 体力 %d/%d | %s',
                                     snapshot.stamina.current, snapshot.stamina.max,
                                     snapshot.ap.current, snapshot.ap.max,
                                     os.date('%H:%M', snapshot.timestamp))
    self:SetText(self.statusText, statusLine)

    self.dirty = false
  else
    -- 不重新布局，只更新实时数据（倒计时、资源数值）
    if snapshot.statusLine then
      self:SetText(self.statusText, snapshot.statusLine)
    end
  end
end

function P:Toggle()
  self.visible = not self.visible
  self.alpha = self.visible and 1 or 0
  if self.root then
    pcall(function()
      self:SetActive(self.root, self.visible)
      self.group.alpha = self.alpha
    end)
  end
  self.dirty = true
  self.nextRefresh = 0
end

function P:Pulse()
  self.tick = self.tick + 1
  local stamp = os.clock() or (self.tick / 30)

  if not self.root or stamp >= (self.nextRefresh or 0) then
    if not self:Built() then
      self.nextRefresh = (stamp or 0) + 0.5
      local ok, err = pcall(function() self:Build() end)
      if not ok then self.error = tostring(err) end
    else
      self:Refresh()
      self.nextRefresh = (stamp or 0) + 1  -- 每秒刷新一次
    end
  end
end

function P:HandleInput(key)
  if key == 'F9' or key == 'playerToggle' then
    self:Toggle()
  end
end

DTNEXT_PLAYER_OVERLAY = P
return 'player_overlay v' .. P.VERSION
