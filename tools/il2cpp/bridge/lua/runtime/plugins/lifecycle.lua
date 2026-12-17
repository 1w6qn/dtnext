-- Only explicitly selected, trusted local Lua packages are executable.
local M=assert(DTNEXT_MANAGER)
M.localPlugins=M.localPlugins or {}
M.serverCatalog=nil
M.serverPublisher=nil

-- Preparation and cleanup can both enter plugin code. Keep the registry stable
-- through the entire swap, including the gap between stop and start.
local function lifecycle(action,mode)
  return function(self,...)
    if self.inLifecycle or (self.callbackDepth or 0)>0 then return false,'plugin lifecycle in progress' end
    self.inLifecycle=mode or true
    local called,ok,err=pcall(action,self,...)
    if not called then err,ok=self:ErrorText(ok),false end
    self.inLifecycle=nil
    return ok,err
  end
end

local function dependant(self,id)
  local found
  for name,p in pairs(self.localPlugins) do
    local uses=p.dependencies[id] or (p.rollback and p.rollback.dependencies[id])
    if uses and (not found or name<found) then found=name end
  end
  return found
end

local function changed(self)
  self.revision=self.revision+1
end

local function available(p,forCleanup)
  return p and not p.busy and not p.cleanupPending and (forCleanup or not p.error)
end

-- Keep the instance and its dependency edges until stop has actually succeeded.
local function stopLocal(self,id)
  local p=self.localPlugins[id]
  if p.busy then return false,'local plugin lifecycle in progress: '..id end
  p.busy='stop'
  local ok,err=self:Invoke(p.instance,'stop')
  p.busy=nil
  if ok then
    self.localPlugins[id],self.polling[id]=nil,nil
    self.localOrder=nil
  else
    p.cleanupPending=true
    p.error=err
  end
  changed(self)
  return ok,err
end

-- A restarted instance may recreate its exports during start.
local function readExports(instance)
  local exports=instance.exports
  if exports~=nil and type(exports)~='table' then return false,'local plugin exports must be a table' end
  return exports or {}
end

local function startLocal(self,id,p)
  if self.localPlugins[id] then return false,'local plugin is still registered: '..id end
  self.localPlugins[id]=p
  self.localOrder=nil
  p.busy='start'
  local ok,result=self:Invoke(p.instance,'start')
  if ok then ok,result=self:Call(readExports,p.instance) end
  p.busy=nil
  if not ok then
    local cleaned,reason=stopLocal(self,id)
    if not cleaned then result=result..'; cleanup: '..reason end
    return false,result
  end
  p.exports=result
  p.nextRun=0
  p.error=nil
  p.rollback=nil
  changed(self)
  return true
end

local function stopLocalPlugins(self)
  while next(self.localPlugins) do
    local leaf
    for id in pairs(self.localPlugins) do
      if not dependant(self,id) and (not leaf or id<leaf) then leaf=id end
    end
    if not leaf then return false,'cyclic local plugin dependencies' end
    local ok,err=stopLocal(self,leaf)
    if not ok then return false,leaf..': '..err end
  end
  return true
end
M.StopLocalPlugins=lifecycle(stopLocalPlugins)

local function shutdown(self)
  -- A refusal before cleanup must leave the live session and its polling intact.
  local service=self.instances['local-service']
  if service then
    local allowed,reason=self:Invoke(service,'checkCanDisable')
    if not allowed then return false,'local-service: '..reason end
  end
  local ok,err=self:StopBuiltin('local-service')
  if not ok then return false,'local-service: '..err end
  ok,err=stopLocalPlugins(self)
  if not ok then return false,err end
  local errors={}
  for _,def in ipairs(self.catalog) do
    if def.id~='local-service' then
      ok,err=self:StopBuiltin(def.id)
      if not ok then errors[#errors+1]=def.id..': '..err end
    end
  end
  self:RefreshFrames()
  if #errors>0 then return false,table.concat(errors,'; ') end
  return true
end
M.Shutdown=lifecycle(shutdown,'shutdown')

local function base_id(id)
  return type(id)=='string' and #id>0 and #id<=48 and id:match('^[a-z][a-z0-9%-]*$')~=nil
end
local function local_id(id)
  if not base_id(id) or not id:match('^local%-') or #id<=6 then return false end
  for _,def in ipairs(M.catalog) do if def.id==id then return false end end
  return not (DTNEXT_PLUGINS or {})[id] and not M:Get(id)
end
M.ReloadBuiltin=lifecycle(function(self,id)
  if not base_id(id) then return false,'invalid plugin id' end
  -- A reload without a package can finish an interrupted local rollback.
  local pending=self.localPlugins[id]
  if pending and pending.cleanupPending and pending.rollback then
    local ok,err=stopLocal(self,id)
    if not ok then return false,err end
    return startLocal(self,id,pending.rollback)
  end
  if self:IsBattleChild(id) then id='battle' end
  if id=='local-service' then return false,'本地游戏服务需要重启客户端' end
  local plugin=self.rollback[id] or self.instances[id]
  local cfg=self:Get(id)
  if not plugin or not cfg or type(plugin.disable)~='function' then return false,'插件不可热重启' end
  local ok,err=self:StopBuiltin(id)
  if not ok then return false,err end
  return self:Apply(id)
end)

-- Entry files only construct an instance. Preparation must not mutate the live registry.
M.ReplaceBuiltin=lifecycle(function(self,id,source)
  if not self.instances[id] or self:IsBattleChild(id) or id=='local-service' then
    return false,'该插件不支持替换入口'
  end
  local factory,err=load(source,'=dtnext:'..id..'/main.lua','t')
  if not factory then return false,err end
  local ok,candidate=self:Call(factory)
  if not ok then return false,candidate end
  if type(candidate)~='table' or candidate.name~=id or candidate.enabled or candidate.installed
    or type(candidate.enable)~='function' or type(candidate.disable)~='function' then
    return false,'入口必须返回对应的未启动插件'
  end
  for _,method in ipairs({'configure','update','frame','wantsFrame','action'}) do
    if candidate[method]~=nil and type(candidate[method])~='function' then
      return false,'无效的插件方法：'..method
    end
  end
  ok,err=self:StopBuiltin(id)
  if not ok then return false,err end
  -- A previous failed swap can still own cleanup until StopBuiltin succeeds.
  local previous=self.instances[id]
  self.instances[id]=candidate
  ok,err=self:Apply(id)
  if ok then return true end
  self.rollback[id]=previous
  if self:CleanupPending(id) then return false,err end
  local stopped,detail=self:StopBuiltin(id)
  if not stopped then return false,err..'；清理失败：'..detail end
  local restored,reason=self:Apply(id)
  return false,err..(restored and '；已恢复旧入口' or '；恢复失败：'..tostring(reason))
end)

M.ReloadLocalPackage=lifecycle(function(self,id,version,digest,source,modules,dependencies)
  if not local_id(id) or type(version)~='string' or not version:match('^%d+%.%d+%.%d+$')
    or type(digest)~='string' or #digest~=64 or not digest:match('^[a-f0-9]+$')
    or type(source)~='string' or #source>65536 or type(modules)~='table' then
    return false,'invalid local package'
  end
  local usedBy=dependant(self,id)
  if usedBy then return false,'local package '..id..' is in use by '..usedBy..'; unload the dependant first' end
  local previous=self.localPlugins[id]
  if previous and previous.busy then return false,'local plugin lifecycle in progress: '..id end
  if previous and previous.cleanupPending and not previous.rollback then
    return false,id..' cleanup pending; unload the plugin first'
  end
  if dependencies==nil then dependencies={} end
  if type(dependencies)~='table' then return false,'invalid local package dependencies' end
  local required,providers,count={},{},0
  for name,want in pairs(dependencies) do
    count=count+1
    if count>8 or not local_id(name) or name==id or type(want)~='string' or #want>32
      or not want:match('^%d+%.%d+%.%d+$') then return false,'invalid local package dependency' end
    local p=self.localPlugins[name]
    if not available(p) or p.version~=want then
      return false,id..' requires active '..name..' '..want
    end
    required[name],providers[name]=want,p
  end
  -- A generation owns its globals, module cache and lifecycle. This is not a
  -- security sandbox: explicitly trusted packages can still use the game SDK.
  local candidate={version=version,sha256=digest,dependencies=required}
  local env=setmetatable({}, {__index=_G})
  env._G=env
  env.dependency=function(name)
    local p=providers[name]
    if not p then error('undeclared local package dependency: '..tostring(name),2) end
    -- A failed update stops polling, but dependants may still need to unsubscribe.
    if self.localPlugins[name]~=p or not available(p,candidate.busy=='stop') then
      error('local package dependency is unavailable: '..name,2)
    end
    return p.exports
  end
  local compiled,loaded,busy={},{},{}
  env.require=function(name)
    if type(name)~='string' or not compiled[name] then error('undeclared local Lua module: '..tostring(name),2) end
    if busy[name] then error('cyclic local Lua module: '..name,2) end
    if loaded[name]~=nil then return loaded[name] end
    busy[name]=true
    local ok,value=pcall(compiled[name])
    busy[name]=nil
    if not ok then error(value,2) end
    if value==nil then error('local Lua module must return a value: '..name,2) end
    loaded[name]=value
    return value
  end
  local count,bytes=0,#source
  for name,code in pairs(modules) do
    count=count+1
    if count>16 or type(name)~='string' or #name>32 or not name:match('^[a-z][a-z0-9_]*$')
      or type(code)~='string' then return false,'invalid local module' end
    bytes=bytes+#code
    if bytes>65536 then return false,'local package exceeds source limit' end
    local chunk,err=load(code,'=dtnext:'..id..'/lua/'..name..'.lua','t',env)
    if not chunk then return false,err end
    compiled[name]=chunk
  end
  local factory,err=load(source,'=dtnext:'..id..'/main.lua','t',env)
  if not factory then return false,err end
  local ok,new=self:Call(factory)
  if not ok then return false,new end
  if type(new)~='table' or type(new.start)~='function' or type(new.stop)~='function'
    or (new.update~=nil and type(new.update)~='function') or (new.panel~=nil and type(new.panel)~='function')
    or (new.exports~=nil and type(new.exports)~='table') then
    return false,'local plugin must return start/stop functions and optional update/panel functions'
  end
  if not previous then
    local count=0
    for _ in pairs(self.localPlugins) do count=count+1 end
    if count>=16 then return false,'too many local plugins' end
  else
    local stopped,stopError=stopLocal(self,id)
    if not stopped then return false,stopError end
    previous=previous.rollback or previous
  end
  candidate.instance,candidate.rollback=new,previous
  local started,startError=startLocal(self,id,candidate)
  if not started and previous and not self.localPlugins[id] then
    local restored,restoreError=startLocal(self,id,previous)
    if not restored then return false,startError..'; rollback: '..restoreError end
  end
  return started,startError
end)

M.UnloadLocal=lifecycle(function(self,id)
  local old=self.localPlugins[id]
  if not old then return false,'local plugin is not loaded' end
  local usedBy=dependant(self,id)
  if usedBy then return false,'local package '..id..' is in use by '..usedBy end
  return stopLocal(self,id)
end)

local function localOrder(self)
  if not self.localOrder then
    local ids={}
    for id in pairs(self.localPlugins) do ids[#ids+1]=id end
    table.sort(ids)
    self.localOrder=ids
  end
  return self.localOrder
end

function M:LocalPanelEntries()
  local entries={}
  for _,id in ipairs(localOrder(self)) do
    local p=self.localPlugins[id]
    if type(p.instance.panel)=='function' then entries[#entries+1]={id=id,version=p.version} end
  end
  return entries
end

local function panelText(s,limit)
  return type(s)=='string' and #s<=limit and utf8.len(s) and not s:find('%c')
end

function M:LocalPanel(id)
  local p=self.localPlugins[id]
  if not p or type(p.instance.panel)~='function' then return nil end
  local function fallback(reason) return {title=p.version,lines={reason}} end
  if p.cleanupPending then
    return fallback(p.rollback and '插件清理失败，请重载以恢复旧版，或卸载插件。' or '插件清理失败，请重试卸载。')
  end
  if not available(p) then return fallback('插件已停止刷新，请检查 Lua 日志。') end
  local ok,panel=self:Invoke(p.instance,'panel')
  if not ok then return fallback('插件面板读取失败。') end
  if type(panel)~='table' then return fallback('插件面板数据不符合规范。') end
  local title,raw=rawget(panel,'title'),rawget(panel,'lines')
  if not panelText(title,96) or title=='' or type(raw)~='table' or rawlen(raw)>10 then
    return fallback('插件面板数据不符合规范。')
  end
  local lines={}
  for i=1,rawlen(raw) do
    local line=rawget(raw,i)
    if not panelText(line,240) then return fallback('插件面板数据不符合规范。') end
    lines[i]=line
  end
  return {title=title,lines=lines}
end

function M:InstallServerCatalog(publisher, generation, expires, digest, rows)
  if expires<=os.time() then return false,'server catalog expired' end
  if self.serverPublisher and self.serverPublisher~=publisher then
    return false,'publisher changed; restart client to pin another publisher'
  end
  local old=self.serverCatalog
  if old and generation<=old.generation then
    if generation==old.generation and digest==old.digest then return true end
    return false,'server catalog generation is not newer'
  end
  self.serverPublisher=publisher
  self.serverCatalog={generation=generation,expires=expires,digest=digest,rows=rows}
  changed(self)
  return true
end

function M:ServerNotices()
  local current=self.serverCatalog
  if not current or current.expires<=os.time() then return {} end
  return current.rows
end

function M:UpdateLocal(deadline)
  if not next(self.localPlugins) then self.localResume=nil; return true end
  local stamp=self:Now()
  -- Resume by ID so a load or unload between ticks cannot shift the cursor.
  for _,id in ipairs(localOrder(self)) do
    local p=self.localPlugins[id]
    if (not self.localResume or id>=self.localResume) and available(p) and p.instance.update and stamp>=p.nextRun then
      if self:Due(deadline) then
        self.localResume=id
        return false
      end
      local interval=math.max(50,math.min(60000,tonumber(p.instance.intervalMs) or 500))
      local ok,err,delay=self:Poll(id,p.instance,interval)
      p.nextRun=stamp+delay
      if not ok then
        p.error=err
        changed(self)
      end
    end
  end
  self.localResume=nil
  return true
end

local function packageInfo(p)
  local dependencies={}
  for name,version in pairs(p.dependencies) do dependencies[name]=version end
  return {version=p.version,sha256=p.sha256,dependencies=dependencies}
end

function M:AppendLocalSnapshot(result)
  result.serverNotices=self:ServerNotices()
  result.localPlugins={}
  for _,id in ipairs(localOrder(self)) do
    local p=self.localPlugins[id]
    local entry=self:DescribePoll(id,packageInfo(p))
    entry.phase=p.cleanupPending and 'cleanup' or p.busy and 'transition' or p.error and 'error' or 'running'
    entry.id,entry.format=id,1
    entry.error,entry.cleanupPending=p.error,p.cleanupPending
    if p.rollback then entry.rollback=packageInfo(p.rollback) end
    result.localPlugins[#result.localPlugins+1]=entry
  end
end
