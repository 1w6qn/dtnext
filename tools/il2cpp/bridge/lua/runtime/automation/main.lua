local Context=assert(DTNEXT_CONTEXT)
-- Structured, on-demand automation. Called by the native main-thread queue only.
-- No screen capture, coordinate guessing, background scans or Update hook.
local A={}
local handlers={}
local function fail(message) error(tostring(message),0) end
local function get(value,key,default)
  local ok,result=pcall(function() return value[key] end)
  if ok and result~=nil then return result end
  return default
end
local function alive(value)
  if value==nil then return false end
  local ok,result=pcall(function() return CS.UnityEngine.Object.op_Implicit(value) end)
  if ok then return result==true end
  return pcall(function() return value.name end)
end
local function array(value) return setmetatable(value or {},{__jsonArray=true}) end
local function integer(value,minimum,maximum,label,default)
  if value==nil then return default end
  if type(value)~='number' or value~=math.floor(value) or value<minimum or value>maximum then
    fail(label..' must be an integer in '..minimum..'..'..maximum)
  end
  return value
end
local function stringValue(value,label,maximum,optional)
  if optional and value==nil then return nil end
  if type(value)~='string' or #value>(maximum or 1024) or (not optional and value=='') then
    fail(label..' must be bounded text')
  end
  return value
end
local function bool(value,label,default)
  if value==nil then return default end
  if type(value)~='boolean' then fail(label..' must be boolean') end
  return value
end
local function fields(params,allowed)
  if type(params)~='table' then fail('parameters must be an object') end
  for key in pairs(params) do
    if type(key)~='string' or not allowed[key] then fail('unknown parameter: '..tostring(key)) end
  end
end
local function safeCall(label,fn,...)
  local ok,result,reason=pcall(fn,...)
  if not ok then fail(label..': '..tostring(result)) end
  return result,reason
end
local function manager()
  if not DTNEXT_MANAGER then fail('plugin manager is not ready') end
  return DTNEXT_MANAGER
end
local function plugin(id,method)
  local blocked=manager():Blocked(id)
  if blocked then fail(blocked) end
  local result=manager():Instance(id)
  if not result or (method and type(result[method])~='function') then fail(id..' is not available') end
  return result
end
-- Copy model data, excluding runtime references. Limits also reject cycles.
local function data(value,depth,budget,seen)
  depth=depth or 0; budget=budget or {left=30000}; seen=seen or {}
  budget.left=budget.left-1
  if depth>24 or budget.left<0 then fail('structured result limit exceeded') end
  local kind=type(value)
  if kind=='nil' or kind=='boolean' then return value end
  if kind=='string' then return #value<=65536 and value or value:sub(1,65536) end
  if kind=='number' then return value==value and value~=math.huge and value~=-math.huge and value or nil end
  if kind~='table' then return nil end
  if seen[value] then fail('cyclic structured result') end
  seen[value]=true
  local output={}
  local isArray=(getmetatable(value) or {}).__jsonArray or #value>0
  if isArray then
    setmetatable(output,{__jsonArray=true})
    for i=1,#value do output[i]=data(value[i],depth+1,budget,seen) end
  else
    for key,item in pairs(value) do
      if type(key)=='string' or type(key)=='number' then
        local converted=data(item,depth+1,budget,seen)
        if converted~=nil then output[tostring(key)]=converted end
      end
    end
  end
  seen[value]=nil
  return output
end
local function managedAction(key,payload,id)
  local mgr=manager()
  local ok,message=safeCall('plugin action',mgr.Action,mgr,id or 'battle',key,payload)
  if not ok then fail(message or mgr.message or 'plugin action failed') end
  return {accepted=true,message=message or mgr.message}
end
local function snapshot()
  local mgr=manager()
  local result=safeCall('plugin snapshot',mgr.Snapshot,mgr)
  if type(result)~='table' then fail('plugin snapshot is not available') end
  return result
end
