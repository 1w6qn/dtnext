-- Exact, bounded state operations for the ordinary battle RNGs. This module
-- neither discovers a battle nor changes pause state; callers gate live writes.
local R={}
local SYSTEM='System.Random'
local LEGACY='Torappu.LegacyRandom'
local WRAPPER='Torappu.Battle.BattleRandomWrapper'
local MAX=2147483647
local privateReady=false

local function fail(message) error('战斗随机数：'..message,0) end
local function integer(value,min,max)
  return type(value)=='number' and value==value and value>=min and value<=max
    and value==math.floor(value)
end
local function plain(value,label)
  if type(value)~='table' or getmetatable(value)~=nil then fail(label..'必须是普通数据表') end
end
local function keys(value,allowed,label)
  plain(value,label)
  for key in pairs(value) do
    if type(key)~='string' then fail(label..'字段名必须为字符串') end
    if not allowed[key] then fail(label..'包含未知字段 '..tostring(key)) end
  end
end
local function native()
  if not privateReady then
    xlua.private_accessible(CS.System.Random)
    xlua.private_accessible(CS.Torappu.LegacyRandom)
    xlua.private_accessible(CS.Torappu.Battle.BattleRandomWrapper)
    privateReady=true
  end
end
local function exactType(value,label)
  if type(value)~='userdata' then fail(label..'不是原生对象') end
  local ok,name=pcall(function() return value:GetType().FullName end)
  if not ok or type(name)~='string' then fail(label..'类型不可读取') end
  return name
end
local function supportedKind(value)
  local name=exactType(value,'随机数生成器')
  if name~=SYSTEM and name~=LEGACY then fail('不支持生成器 '..name) end
  return name
end
local function wrapperRandom(wrapper)
  native()
  if exactType(wrapper,'随机数包装器')~=WRAPPER then fail('仅支持原生 BattleRandomWrapper') end
  local random=wrapper.m_random
  supportedKind(random)
  return random
end
local function validatePart(part,label)
  keys(part,{inext=true,inextp=true,seed=true},label)
  if not integer(part.inext,0,55) or not integer(part.inextp,0,55) then
    fail(label..'游标必须为 0–55 的整数')
  end
  plain(part.seed,label..'.seed')
  local count=0
  for key,value in pairs(part.seed) do
    if not integer(key,1,56) or not integer(value,0,MAX) then
      fail(label..'.seed 必须包含 56 个 0–2147483647 的整数')
    end
    count=count+1
  end
  if count~=56 then fail(label..'.seed 必须恰好包含 56 项') end
  for index=1,56 do
    if not integer(part.seed[index],0,MAX) then fail(label..'.seed 不是连续数组') end
  end
end
function R.validate(state)
  keys(state,{kind=true,base=true,legacy=true},'状态')
  if state.kind~=SYSTEM and state.kind~=LEGACY then fail('状态生成器类型不受支持') end
  validatePart(state.base,'base')
  if state.kind==LEGACY then
    validatePart(state.legacy,'legacy')
  elseif state.legacy~=nil then
    fail('System.Random 状态不得包含 legacy')
  end
  return true
end
local function readPart(random,cursor,partner,array)
  local source=random[array]
  if source==nil or tonumber(source.Length)~=56 then fail(array..'长度必须为 56') end
  local seed={}
  for index=1,56 do seed[index]=tonumber(source[index-1]) end
  return {inext=tonumber(random[cursor]),inextp=tonumber(random[partner]),seed=seed}
end
local function captureRandom(random)
  native()
  local kind=supportedKind(random)
  local state={kind=kind,base=readPart(random,'_inext','_inextp','_seedArray')}
  if kind==LEGACY then state.legacy=readPart(random,'inext','inextp','SeedArray') end
  R.validate(state)
  return state
end
function R.capture(wrapper) return captureRandom(wrapperRandom(wrapper)) end

function R.fingerprint(state)
  R.validate(state)
  -- Keep both rolling products below 2^53, including on double-only Lua.
  -- This is a compact display digest, never an equality/security decision.
  local a,b=1,7
  local function feed(value)
    a=(a*131+value+1)%2147483647
    b=(b*257+value+1)%2147483629
  end
  for index=1,#state.kind do feed(state.kind:byte(index)) end
  local function part(value)
    feed(value.inext);feed(value.inextp)
    for index=1,56 do feed(value.seed[index]) end
  end
  part(state.base)
  if state.legacy then part(state.legacy) end
  return (state.kind==LEGACY and 'legacy:' or 'system:')..string.format('%08x%08x',a,b)
end
local function partsEqual(a,b)
  if a.inext~=b.inext or a.inextp~=b.inextp then return false end
  for index=1,56 do if a.seed[index]~=b.seed[index] then return false end end
  return true
end
local function statesEqual(a,b)
  return a.kind==b.kind and partsEqual(a.base,b.base)
    and ((a.legacy==nil and b.legacy==nil)
      or (a.legacy~=nil and b.legacy~=nil and partsEqual(a.legacy,b.legacy)))
end
function R.equal(a,b)
  if not pcall(R.validate,a) or not pcall(R.validate,b) then return false end
  return statesEqual(a,b)
end
local function writePart(random,part,cursor,partner,array)
  random[cursor]=part.inext
  random[partner]=part.inextp
  -- This copy owns the array. Never assign an array from a live stream.
  local destination=random[array]
  if destination==nil or tonumber(destination.Length)~=56 then fail(array..'布局不受支持') end
  for index=1,56 do destination[index-1]=part.seed[index] end
end
local function allocateRandom(kind)
  local class=kind==LEGACY and CS.Torappu.LegacyRandom or CS.System.Random
  -- Legacy's normal constructor calls System.Random() and advances the global
  -- default-seed chain. Allocate the verified field-only objects directly and
  -- initialize every instance field, including the unused inherited state.
  local random=CS.System.Runtime.Serialization.FormatterServices.GetUninitializedObject(typeof(class))
  random._seedArray=CS.System.Array.CreateInstance(typeof(CS.System.Int32),56)
  if kind==LEGACY then random.SeedArray=CS.System.Array.CreateInstance(typeof(CS.System.Int32),56) end
  return random
end
function R.clone(state)
  R.validate(state)
  native()
  local random=allocateRandom(state.kind)
  if supportedKind(random)~=state.kind then fail('构造器返回了不同生成器类型') end
  writePart(random,state.base,'_inext','_inextp','_seedArray')
  if state.kind==LEGACY then writePart(random,state.legacy,'inext','inextp','SeedArray') end
  if not R.equal(captureRandom(random),state) then fail('副本状态读回不一致') end
  return random
end
function R.apply(wrapper,state)
  local original=wrapperRandom(wrapper)
  R.validate(state)
  if state.kind~=supportedKind(original) then fail('不能替换为不同类型的生成器') end
  -- Complete validation and allocation before the only live write.
  local replacement=R.clone(state)
  local expected=captureRandom(replacement)
  if expected.kind~=state.kind then fail('副本生成器类型不一致') end
  local ok,result=pcall(function()
    wrapper.m_random=replacement
    local current=R.capture(wrapper)
    if not R.equal(current,expected) then fail('应用后状态读回不一致') end
    return current
  end)
  if ok then return result end
  local restored,restoreError=pcall(function()
    wrapper.m_random=original
    if not CS.System.Object.ReferenceEquals(wrapper.m_random,original) then
      fail('恢复原生成器读回不一致')
    end
  end)
  if not restored then fail('应用失败：'..tostring(result)..'；恢复失败：'..tostring(restoreError)) end
  fail('应用失败，已恢复原生成器：'..tostring(result))
end
function R.seed(wrapper,seed)
  if not integer(seed,-2147483648,MAX) then fail('种子必须为 Int32 整数') end
  local kind=supportedKind(wrapperRandom(wrapper))
  local random=kind==LEGACY and CS.Torappu.LegacyRandom(seed) or CS.System.Random(seed)
  return R.apply(wrapper,captureRandom(random))
end

local previewHooks={
  double={'__Hotfix0_NextDouble'}, value={'__Hotfix0_Value'},
  dice={'__Hotfix0_Dice'}, range={'__Hotfix0_Range'}, next={'__Hotfix0_Next'},
}
local extensionDelegates
local function guardExtensions(mode)
  if mode=='double' or mode=='next' then return end
  if not extensionDelegates then
    extensionDelegates={}
    local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),56)
    local fields=typeof(CS.Torappu.RandomExtensions):GetFields(flags)
    if fields.Length>128 then fail('RandomExtensions 静态字段布局不受支持') end
    local delegate=typeof(CS.System.Delegate)
    for index=0,fields.Length-1 do
      local field=fields[index]
      if field.Name:find('Hotfix',1,true) or delegate:IsAssignableFrom(field.FieldType) then
        extensionDelegates[#extensionDelegates+1]=field
      end
    end
  end
  for _,field in ipairs(extensionDelegates) do
    if field:GetValue(nil)~=nil then fail('RandomExtensions 已被热更新，无法安全预测') end
  end
end
local function ownedWrapper(random,mode)
  native()
  local class=CS.Torappu.Battle.BattleRandomWrapper
  -- A changed constructor/method may use unrelated global state. Predictions
  -- intentionally cover the verified native semantics only.
  for _,field in ipairs({'_c__Hotfix0_ctor','_c__Hotfix1_ctor'}) do
    if class[field]~=nil then fail('包装器构造器已被热更新，无法安全预测') end
  end
  for _,field in ipairs(previewHooks[mode] or {}) do
    if class[field]~=nil then fail('所选随机方法已被热更新，无法安全预测') end
  end
  guardExtensions(mode)
  -- Its verified only instance field is m_random. Skip the constructor because
  -- it would create a throwaway LegacyRandom and consume the default seed chain.
  local wrapper=CS.System.Runtime.Serialization.FormatterServices.GetUninitializedObject(typeof(class))
  if exactType(wrapper,'预测包装器')~=WRAPPER then fail('预测包装器类型不受支持') end
  wrapper.m_random=random
  return wrapper
end
function R.preview(state,options)
  if options==nil then options={} end
  keys(options,{mode=true,count=true,probability=true,min=true,max=true},'预测选项')
  local mode=options.mode==nil and 'double' or options.mode
  if not previewHooks[mode] then fail('不支持的预测方法') end
  local count=options.count==nil and 1 or options.count
  if not integer(count,1,32) then fail('预测次数必须为 1–32 的整数') end
  if mode=='dice' and (type(options.probability)~='number'
    or options.probability~=options.probability or options.probability<0 or options.probability>1) then
    fail('概率必须为 0–1 的数值')
  end
  if mode=='range' and (not integer(options.min,-2147483648,MAX)
    or not integer(options.max,-2147483648,MAX) or options.min>options.max) then
    fail('整数区间必须为有效 Int32 范围')
  end
  local wrapper=ownedWrapper(R.clone(state),mode)
  local rows={}
  -- clone verified the complete input state. Carry each exact readback to the
  -- next row instead of reading every native seed array twice per row.
  local previous=state
  for index=1,count do
    local value
    if mode=='double' then value=wrapper:NextDouble()
    elseif mode=='value' then value=wrapper:Value()
    elseif mode=='dice' then value=wrapper:Dice(options.probability)
    elseif mode=='range' then value=wrapper:Range(options.min,options.max)
    else value=wrapper:Next() end
    local current=captureRandom(wrapper.m_random)
    rows[index]={index=index,value=value,consumed=not statesEqual(previous,current)}
    previous=current
  end
  return rows
end
function R.advance(state,count)
  if not integer(count,0,10000) then fail('推进次数必须为 0–10000 的整数') end
  local random=R.clone(state)
  for _=1,count do random:NextDouble() end
  return captureRandom(random)
end

DTNEXT_RNG=R
return R
