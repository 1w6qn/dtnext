-- 玩家仪表板 v2 数据模型
-- 从用户日常工作流出发，而非功能分类
-- 自动按紧迫度、截止时间、优先级排序

local D = {
  items = {},
  dirty = true,
  revision = 0,
  nextRefresh = 0,
}

-- 分段定义：按用户视角的工作优先级
local SECTIONS = {
  {
    id = 'urgent',
    title = '紧急',
    description = '立即处理',
    color = 'caution',
    priority = 1,
    -- 内容：即将过期、截止在即、奖励即将取消
  },
  {
    id = 'routine',
    title = '日常',
    description = '定期处理',
    color = 'active',
    priority = 2,
    -- 内容：邮件、登录奖励、每日任务
  },
  {
    id = 'progress',
    title = '进度',
    description = '按需推进',
    color = 'text',
    priority = 3,
    -- 内容：晋升、技能、故事、收藏品
  },
  {
    id = 'resource',
    title = '资源',
    description = '管理消耗',
    color = 'dim',
    priority = 4,
    -- 内容：理智/体力恢复、建筑生产
  },
}

-- 项目模板工厂
local function create_item(action, icon, title, subtitle, section, count, urgency)
  return {
    action = action,
    icon = icon,
    title = title,
    subtitle = subtitle or '',
    section = section or 'routine',
    count = count or 0,
    urgency = urgency or 0,  -- 0=normal, 1=elevated, 2=critical
    timestamp = os.time(),
    -- UI 提示
    bgColor = (urgency == 2) and 'control' or 'surface',
    badgeColor = (urgency >= 1) and 'caution' or 'active',
  }
end

-- 示例：玩家状态到待办项的映射
-- 实际实现应从游戏状态拉取数据
function D:GetItems()
  local items = {}

  -- ===== 紧急：截止时间 < 2 小时 =====
  table.insert(items, create_item(
    'claim_mail',
    '✉',
    '领取邮件',
    '5 封待领 · 晶莹月卡 · 今日 24:00 截止',
    'urgent',
    5,
    2  -- critical
  ))

  table.insert(items, create_item(
    'recruit_expire',
    '◯',
    '公招即将过期',
    '剩余 1.5 小时 · 高星概率',
    'urgent',
    1,
    2
  ))

  table.insert(items, create_item(
    'event_end',
    '⏰',
    '活动末日',
    '掉落活动 · 剩余 12 小时',
    'urgent',
    0,
    1  -- elevated
  ))

  -- ===== 日常：常规待办 =====
  table.insert(items, create_item(
    'daily_mission',
    '✓',
    '每日任务',
    '还剩 3 个 · 获得 20 资质',
    'routine',
    3,
    0
  ))

  table.insert(items, create_item(
    'weekly_mission',
    '★',
    '周任务',
    '进度 5/7 · 明日重置',
    'routine',
    2,
    0
  ))

  table.insert(items, create_item(
    'login_reward',
    '🎁',
    '登录奖励',
    '连续 15 天 · 10 个源石即将到期',
    'routine',
    1,
    1  -- 源石快过期
  ))

  table.insert(items, create_item(
    'annihilation',
    '⚔',
    '日常消耗',
    '一周目 · 剩余 80 理智推荐',
    'routine',
    0,
    0
  ))

  -- ===== 进度：按需推进 =====
  table.insert(items, create_item(
    'promotion_queue',
    '↑',
    '待晋升干员',
    '阿米娅、红、克洛丝 · 各需 3 资质',
    'progress',
    3,
    0
  ))

  table.insert(items, create_item(
    'skill_unlock',
    '◆',
    '技能解锁',
    '德克萨斯 2 技能 · 需 5 火焰尾',
    'progress',
    1,
    0
  ))

  table.insert(items, create_item(
    'trust_up',
    '♥',
    '信赖未满干员',
    '32 名干员 · 每日获得信赖进度',
    'progress',
    32,
    0
  ))

  table.insert(items, create_item(
    'base_upgrade',
    '□',
    '基建升级可用',
    '宿舍 · 贸易站 · 还需要 1 天',
    'progress',
    2,
    0
  ))

  -- ===== 资源：被动生产 =====
  table.insert(items, create_item(
    'stamina_full',
    '⚡',
    '理智已满',
    '现有 135/135 · 自动回复已暂停',
    'resource',
    0,
    0
  ))

  table.insert(items, create_item(
    'ap_recovery',
    '🏃',
    '体力即将满',
    '现有 122/150 · 13 分钟后满',
    'resource',
    0,
    0
  ))

  table.insert(items, create_item(
    'base_production',
    '⚙',
    '基建产出待收',
    '贸易站 · 宿舍 · 加工站',
    'resource',
    3,
    0
  ))

  return items
end

-- 计算紧迫度和排序键
local function sort_key(item)
  -- 返回元组 (section_priority, urgency_desc, timestamp_asc)
  -- 用于排序
  local section_priority = 0
  for i, sec in ipairs(SECTIONS) do
    if sec.id == item.section then
      section_priority = sec.priority
      break
    end
  end
  return {
    section_priority,
    -item.urgency,  -- 负数：urgency 高的排在前
    item.timestamp,
  }
end

function D:Snapshot()
  local items = self:GetItems()

  -- 按分段和紧迫度分组、排序
  local by_section = {}
  for _, sec in ipairs(SECTIONS) do
    by_section[sec.id] = { section = sec, items = {} }
  end

  for _, item in ipairs(items) do
    if by_section[item.section] then
      table.insert(by_section[item.section].items, item)
    end
  end

  -- 同分段内按紧迫度排序
  for _, sec_data in pairs(by_section) do
    table.sort(sec_data.items, function(a, b)
      local ka = sort_key(a)
      local kb = sort_key(b)
      for i = 1, #ka do
        if ka[i] ~= kb[i] then
          return ka[i] < kb[i]
        end
      end
      return false
    end)
  end

  -- 构建最终快照
  local result = {}
  for _, sec in ipairs(SECTIONS) do
    if by_section[sec.id] and #by_section[sec.id].items > 0 then
      table.insert(result, by_section[sec.id])
    end
  end

  -- 计算实时数据：理智、体力
  local stamina = { current = 135, max = 135, recovery_time = 0 }
  local ap = { current = 122, max = 150, recovery_time = 780 }  -- 13 分钟

  return {
    timestamp = os.time(),
    sections = result,
    totalCount = #items,
    lastUpdated = self.nextRefresh,
    stamina = stamina,
    ap = ap,
    statusLine = string.format('理智 %d/%d · 体力 %d/%d',
                               stamina.current, stamina.max,
                               ap.current, ap.max),
  }
end

function D:Update()
  local stamp = os.clock()
  if stamp >= (self.nextRefresh or 0) then
    self.dirty = true
    self.revision = self.revision + 1
    self.nextRefresh = stamp + 1  -- 每秒更新
  end
end

-- 玩家交互：点击待办项
function D:Toggle(action)
  -- 返回 { ok = true/false, title = '...', error = '...' }
  -- 实际实现应触发游戏逻辑或打开对应界面

  local actions = {
    claim_mail = { ok = true, title = '邮箱已打开', url = '/mail' },
    recruit_expire = { ok = true, title = '公招界面已打开', url = '/recruit' },
    daily_mission = { ok = true, title = '日常任务已打开', url = '/mission/daily' },
    promotion_queue = { ok = true, title = '干员界面已打开', url = '/operator' },
    stamina_full = { ok = false, error = '理智已满，请先消耗' },
  }

  if actions[action] then
    return actions[action]
  else
    return { ok = false, error = '未知操作: ' .. tostring(action) }
  end
end

return D
