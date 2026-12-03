-- 只查询已加载的 Torappu DB。字段名来自 PC 2.8.01 的客户端元数据。
local bindings = {
  character_table = {db = 'CharacterDB', containers = {Characters = false}},
  skill_table = {db = 'SkillDB', containers = {Skills = false}},
  skin_table = {db = 'SkinDB', containers = {CharSkins = 'charSkins'}},
  stage_table = {db = 'StageDB', containers = {
    Stages = 'stages', StageValidInfo = 'stageValidInfo', StageStartConds = 'stageStartConds',
  }},
  zone_table = {db = 'ZoneDB', containers = {Zones = 'zones'}},
  story_table = {db = 'StoryDB', containers = {Stories = false}},
  story_review_table = {db = 'StoryReviewDB', containers = {StoryReviews = false}},
}

local function fieldValue(kind, name, target, flags)
  for _ = 1, 8 do
    if kind == nil then break end
    local field = kind:GetField(name, flags)
    if field ~= nil then return field:GetValue(target) end
    kind = kind.BaseType
  end
  error('missing field ' .. name)
end

local function dictionary(binding, member)
  local flags = CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags), 60)
  local kind = assert(typeof(CS.Torappu[binding.db]))
  -- 读 SingletonAbstractTable、ConstTable 和 SimpleKVTable 的现有字段，避免触发加载器。
  local instance = fieldValue(kind, 's_instance', nil, flags)
  if instance == nil or fieldValue(kind, 'm_inited', instance, flags) ~= true then
    return nil
  end
  if member == false then
    return fieldValue(kind, 'm_dataMap', instance, flags)
  end
  local data = fieldValue(kind, 'm_data', instance, flags)
  if data ~= nil then return fieldValue(data:GetType(), member, data, flags) end
end

local cache = {}
local function inspect(record)
  local tableName, container, id = record[1], record[2], record[3]
  local binding = bindings[tableName]
  local member = binding and binding.containers[container]
  if member == nil then return 'U' end

  local key = tableName .. '.' .. container
  local cached = cache[key]
  if cached == nil then
    local ok, dict = pcall(dictionary, binding, member)
    if not ok then cached = 'U'
    elseif dict == nil then cached = 'N'
    else cached = dict end
    cache[key] = cached
  end
  if type(cached) == 'string' then return cached end

  local ok, found = pcall(function() return cached:ContainsKey(id) end)
  if not ok or type(found) ~= 'boolean' then return 'U' end
  return found and 'P' or 'M'
end

local function label(record)
  return ('%s.%s[%s]'):format(record[1], record[2], record[3])
end

local names = {P = 'present', M = 'missing', U = 'unsupported', N = 'uninitialized'}
local counts = {P = 0, M = 0, U = 0, N = 0}
local statuses, details = {}, {}
for ordinal, record in ipairs(records) do
  local status = inspect(record)
  counts[status] = counts[status] + 1
  statuses[ordinal] = status
  details[ordinal] = ('%d %s %s'):format(ordinal, names[status], label(record))
end

local report = ('custom-content-native v1 first=%s checked=%d present=%d missing=%d unsupported=%d uninitialized=%d status=%s')
  :format(records[1] and label(records[1]) or '-', #records, counts.P, counts.M, counts.U, counts.N, table.concat(statuses))
local lines = table.concat(details, '\n')
-- 桥的事件上限为 4000 字节。紧凑状态始终覆盖整页。
if #report + #lines < 3800 and #lines > 0 then return report .. '\n' .. lines end
return report
