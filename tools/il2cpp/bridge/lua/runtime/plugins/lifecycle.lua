-- Only explicitly selected, trusted local Lua packages are executable.
local M=assert(DTNEXT_MANAGER)
-- Keep only one previous generation per package, never executable source in approval records.
M.localPrevious={}
M.localReview={}
M.localErrors={}
M.localSafe=false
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

local function localPackage(self,id)
  local r=self.records[id]
  if r and r.kind=='package' then return r end
end

local function localOrder(self)
  if not self.localOrder then
    local ids={}
    for id,r in pairs(self.records) do
      if r.kind=='package' then ids[#ids+1]=id end
    end
    table.sort(ids)
    self.localOrder=ids
  end
  return self.localOrder
end

function M:HasLocalPackages() return #localOrder(self)>0 end

local function failure(self,id,reason)
  local message=self:ErrorText(reason):gsub('%c',' ')
  if not utf8.len(message) then message='插件错误，文本编码无效'
  elseif utf8.len(message)>100 then message=message:sub(1,utf8.offset(message,101)-1)..'…' end
  if not self.localErrors[id] then
    local count=0
    for _ in pairs(self.localErrors) do count=count+1 end
    if count>=16 then self.localErrors[next(self.localErrors)]=nil end
  end
  self.localErrors[id]=message
  self:Changed()
end

local function dependant(self,id)
  for _,name in ipairs(localOrder(self)) do
    local p=self.records[name]
    if p.dependencies[id] or (p.rollback and p.rollback.dependencies[id]) then return name end
  end
end

local function available(p,forCleanup)
  return p and p.phase=='running' and (forCleanup or not p.updateError)
end

-- Keep the instance and its dependency edges until stop has actually succeeded.
local function stopLocal(self,id)
  local p=localPackage(self,id)
  if p:changing() then return false,'local plugin lifecycle in progress: '..id end
  p:begin('stopping')
  local ok,err=self:Invoke(p.instance,'stop')
  if ok then
    p:finish('stopped')
    self:DetachPackage(p)
  else
    p:finish('cleanup',err)
  end
  self:Changed()
  return ok,err
end

-- A restarted instance may recreate its exports during start.
local function readExports(instance)
  local exports=instance.exports
  if exports~=nil and type(exports)~='table' then return false,'local plugin exports must be a table' end
  return exports or {}
end

local function startLocal(self,id,p)
  if localPackage(self,id) then return false,'local plugin is still registered: '..id end
  self:Attach(p)
  p:begin('starting')
  local ok,result=self:Invoke(p.instance,'start')
  if ok then ok,result=self:Call(readExports,p.instance) end
  if not ok then
    p:finish('error',result)
    local cleaned,reason=stopLocal(self,id)
    if not cleaned then result=result..'; cleanup: '..reason end
    return false,result
  end
  p.exports=result
  p.panelFault=nil
  p.rollback=nil
  p:finish('running',nil,true)
  self:Changed()
  return true
end

local function stopLocalPlugins(self,isolate)
  local failed,first={}
  while self:HasLocalPackages() do
    local leaf
    for _,id in ipairs(localOrder(self)) do
      if not failed[id] and not dependant(self,id) then leaf=id; break end
    end
    if not leaf then return false,first or 'cyclic local plugin dependencies' end
    local ok,err=stopLocal(self,leaf)
    if not ok then
      if not isolate then return false,leaf..': '..err end
      -- Leave providers attached while still stopping unrelated packages.
      failed[leaf]=true
      first=first or (leaf..': '..err)
      failure(self,leaf,err)
    else
      self.localPrevious[leaf],self.localErrors[leaf],self.localReview[leaf]=nil,nil,nil
    end
  end
  return true
end
M.StopLocalPlugins=lifecycle(stopLocalPlugins)

local function shutdown(self)
  -- A refusal before cleanup must leave the live session and its polling intact.
  local service=self:Instance('local-service')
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
  return not M:Get(id) and (not M.records[id] or M.records[id].kind=='package')
end
M.ReloadBuiltin=lifecycle(function(self,id)
  if not base_id(id) then return false,'invalid plugin id' end
  -- A reload without a package can finish an interrupted local rollback.
  local pending=localPackage(self,id)
  if pending and pending:pending() and pending.rollback then
    if self.localSafe then return false,'安全模式下本地包不可加载' end
    local ok,err=stopLocal(self,id)
    if not ok then return false,err end
    local restored,reason=startLocal(self,id,pending.rollback)
    if restored then self.localErrors[id]=nil else failure(self,id,reason) end
    return restored,reason
  end
  local policy=self:ReloadPolicy(id)
  if policy=='session' then return false,'本地游戏服务需要重启客户端' end
  if not policy then return false,'插件不可热重启' end
  if policy=='group' then id=self:Owner(id) end
  local r=self.records[id]
  local plugin=r and (r.rollback or r.instance)
  local cfg=self:Get(id)
  if not plugin or not cfg or type(plugin.disable)~='function' then return false,'插件不可热重启' end
  local ok,err=self:StopBuiltin(id)
  if not ok then return false,err end
  return self:Apply(id)
end)

-- Entry files only construct an instance. Preparation must not mutate the live registry.
M.ReplaceBuiltin=lifecycle(function(self,id,source)
  if not self:Instance(id) or self:ReloadPolicy(id)~='entry' then
    return false,'该插件不支持替换入口'
  end
  local env=setmetatable({}, {__index=_G})
  env._G=env
  local factory,err=load(source,'=dtnext:'..id..'/main.lua','t',env)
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
  local r=self.records[id]
  local previous=r.instance
  r.instance=candidate
  ok,err=self:Apply(id)
  if ok then return true end
  r.rollback=previous
  if self:CleanupPending(id) then return false,err end
  local stopped,detail=self:StopBuiltin(id)
  if not stopped then return false,err..'；清理失败：'..detail end
  local restored,reason=self:Apply(id)
  return false,err..(restored and '；已恢复旧入口' or '；恢复失败：'..tostring(reason))
end)

local function accessText(text)
  return type(text)=='string' and #text<=200 and utf8.len(text) and utf8.len(text)<=50
    and text:find('%S') and not text:find('[%c<>]')
end

local function accessInfo(a)
  if a==nil then return {compatibility='未声明',reads='未声明，可能读取客户端数据',writes='未声明，可能写入客户端'} end
  if type(a)~='table' or not accessText(a.compatibility) or not accessText(a.reads) or not accessText(a.writes) then return end
  return {compatibility=a.compatibility,reads=a.reads,writes=a.writes}
end

-- A manifest is disclosure, not a sandbox. Compare the entire bundle hash, not just
-- permission wording or version numbers. Only an explicit repeat of the same reload
-- after approval can consume it. No code is loaded, even to query plugin metadata.
local function review(self,id,version,digest,access)
  local now,old,pending=os.time(),localPackage(self,id),self.localReview[id]
  if old and old.sha256==digest then self.localReview[id]=nil; return true end
  if pending and pending.digest==digest and now>=pending.created and now<pending.expires then
    if pending.permitted then self.localReview[id]=nil;return true end
  else
    local n=0
    for key,row in pairs(self.localReview) do
      if row.expires<=now or row.created>now then self.localReview[key]=nil else n=n+1 end
    end
    if n>=16 and not self.localReview[id] then return false,'待确认插件过多，请先处理现有请求' end
    self.localReview[id]={version=version,digest=digest,access=access,created=now,expires=now+300}
    self:Changed()
  end
  return false,'未执行：请在工具 → 本地插件核对权限与摘要，允许后 5 分钟内重新提交同一包'
end

function M:ReviewLocal(id,digest,allow)
  local row=self.localReview[id]
  if not row or row.digest~=digest or self.localSafe then return false,'申请已变化，请重新查看' end
  if not allow then
    self.localReview[id]=nil
  elseif os.time()>=row.expires or os.time()<row.created then
    self.localReview[id]=nil;self:Changed();return false,'确认已过期，请重新提交'
  else
    row.permitted=true
    row.created=os.time()
    row.expires=row.created+300
  end
  self:Changed()
  return true,allow and '仅允许本次摘要，请重新提交同一包' or '已拒绝，不改动当前插件'
end

M.SetLocalSafeMode=lifecycle(function(self,value)
  if type(value)~='boolean' then return false,'请选择安全模式状态' end
  if not value and self.localSafe and self:HasLocalPackages() then return false,'仍有插件未停用，请先重试停用' end
  self.localSafe=value
  self.localReview={};self.localPrevious={}
  self:Changed()
  if value then
    local ok,err=stopLocalPlugins(self,true)
    if not ok then return false,'已暂停刷新，停用未完成：'..err end
  end
  return true,value and '已进入安全模式，本地包均已停用' or '已退出安全模式，未自动启用任何包'
end)

local function reload(self,id, version, digest, source, modules, dependencies, access)
  if self.localSafe then return false,'安全模式下本地包不可加载' end
  if not local_id(id) or type(version)~='string' or not version:match('^%d+%.%d+%.%d+$')
    or type(digest)~='string' or #digest~=64 or not digest:match('^[a-f0-9]+$')
    or type(source)~='string' or #source>65536 or type(modules)~='table' then
    return false,'invalid local package'
  end
  local usedBy=dependant(self,id)
  if usedBy then return false,'local package '..id..' is in use by '..usedBy..'; unload the dependant first' end
  local previous=localPackage(self,id)
  if previous and previous:changing() then return false,'local plugin lifecycle in progress: '..id end
  if previous and previous:pending() and not previous.rollback then
    return false,id..' cleanup pending; unload the plugin first'
  end
  if dependencies==nil then dependencies={} end
  if type(dependencies)~='table' then return false,'invalid local package dependencies' end
  local required,providers,count={},{},0
  for name,want in pairs(dependencies) do
    count=count+1
    if count>8 or not local_id(name) or name==id or type(want)~='string' or #want>32
      or not want:match('^%d+%.%d+%.%d+$') then return false,'invalid local package dependency' end
    local p=localPackage(self,name)
    if not available(p) or p.version~=want then
      return false,id..' requires active '..name..' '..want
    end
    required[name],providers[name]=want,p
  end
  -- A generation owns its globals, module cache and lifecycle. This is not a
  -- security sandbox: explicitly trusted packages can still use the game SDK.
  local candidate=self:NewRecord(id,'package')
  candidate.version,candidate.sha256,candidate.dependencies=version,digest,required
  local env=setmetatable({}, {__index=_G})
  env._G=env
  env.dependency=function(name)
    local p=providers[name]
    if not p then error('undeclared local package dependency: '..tostring(name),2) end
    -- A failed update stops polling, but dependants may still need to unsubscribe.
    if localPackage(self,name)~=p or not available(p,candidate.phase=='stopping') then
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
  end
  local metadata=accessInfo(access)
  if not metadata then return false,'invalid local package access metadata' end
  local allowed,reason=review(self,id,version,digest,metadata)
  if not allowed then return false,reason end
  candidate.providers,candidate.access=providers,metadata
  for name,code in pairs(modules) do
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
  local remember=previous and not previous:pending() and not previous.updateError and previous.sha256~=digest
  if not previous then
    if #localOrder(self)>=16 then return false,'too many local plugins' end
  else
    local stopped,stopError=stopLocal(self,id)
    if not stopped then return false,stopError end
    previous=previous.rollback or previous
  end
  candidate.instance,candidate.rollback=new,previous
  local started,startError=startLocal(self,id,candidate)
  if not started and previous and not localPackage(self,id) then
    local restored,restoreError=startLocal(self,id,previous)
    if not restored then return false,startError..'; rollback: '..restoreError end
  end
  if started and remember then self.localPrevious[id]=previous end
  return started,startError
end

M.ReloadLocalPackage=lifecycle(function(self,id,...)
  local ok,reason=reload(self,id,...)
  if ok then self.localErrors[id]=nil
  elseif local_id(id) and not self.localReview[id] and not self.localSafe then
    if not localPackage(self,id) then self.localPrevious[id]=nil end
    failure(self,id,reason)
  end
  return ok,reason
end)

M.RollbackLocal=lifecycle(function(self,id,expected)
  local current,previous=localPackage(self,id),self.localPrevious[id]
  if self.localSafe or not current or not previous or current.sha256~=expected or current:pending() then
    return false,'没有匹配的上一版'
  end
  local used=dependant(self,id)
  if used then return false,'请先停用依赖方 '..used end
  for name,provider in pairs(previous.providers) do
    if localPackage(self,name)~=provider or not available(provider) then return false,'旧版依赖已变化：'..name end
  end
  local stopped,err=stopLocal(self,id)
  if not stopped then failure(self,id,err);return false,err end
  self.localPrevious[id]=nil
  previous.rollback=current
  local ok,reason=startLocal(self,id,previous)
  if not ok then
    if not localPackage(self,id) then
      previous.rollback=nil
      local restored,detail=startLocal(self,id,current)
      if not restored then reason=reason..'；恢复失败：'..detail end
    end
    failure(self,id,reason)
    return false,reason
  end
  self.localReview[id],self.localErrors[id]=nil,nil
  return true,'已退回 '..previous.version
end)

M.UnloadLocal=lifecycle(function(self,id,expected)
  local old=localPackage(self,id)
  if not old then return false,'local plugin is not loaded' end
  if expected and old.sha256~=expected then return false,'本地包已变化，请重新查看' end
  local usedBy=dependant(self,id)
  if usedBy then return false,'local package '..id..' is in use by '..usedBy end
  local ok,err=stopLocal(self,id)
  if not ok then failure(self,id,err);return false,err end
  self.localPrevious[id],self.localErrors[id],self.localReview[id]=nil,nil,nil
  return true
end)

function M:LocalPanelEntries()
  local entries,seen={},{}
  local function add(id)
    if seen[id] then return end
    seen[id]=true
    local p,r,previous=localPackage(self,id),self.localReview[id],self.localPrevious[id]
    entries[#entries+1]={id=id,version=p and p.version or '未启用',digest=p and p.sha256,
      access=p and p.access,review=r,rollback=previous and p and not p:pending() and previous.version or nil,error=self.localErrors[id]}
  end
  for _,id in ipairs(localOrder(self)) do add(id) end
  for id in pairs(self.localReview) do add(id) end
  for id in pairs(self.localErrors) do add(id) end
  table.sort(entries,function(a,b) return a.id<b.id end)
  return entries
end

local function panelText(s,limit)
  return type(s)=='string' and #s<=limit and utf8.len(s) and not s:find('%c')
end

function M:LocalPanel(id)
  local p=localPackage(self,id)
  if self.localSafe or not p or type(p.instance.panel)~='function' then return nil end
  local function fallback(reason) return {title=p.version,lines={reason}} end
  if p:pending() then
    return fallback(p.rollback and '插件清理失败，请重载以恢复旧版，或卸载插件。' or '插件清理失败，请重试卸载。')
  end
  if not available(p) or p.panelFault then return fallback('插件面板已停止刷新，请查看权限与错误。') end
  local ok,panel=self:Invoke(p.instance,'panel')
  if not ok then
    p.panelFault=true
    failure(self,id,'面板：'..panel)
    return fallback('插件面板读取失败。')
  end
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
  self:Changed()
  return true
end

function M:ServerNotices()
  local current=self.serverCatalog
  if not current or current.expires<=os.time() then return {} end
  return current.rows
end

function M:UpdateLocal(deadline)
  if self.localSafe or not self:HasLocalPackages() then self.localResume=nil; return true end
  local stamp=self:Now()
  -- Resume by ID so a load or unload between ticks cannot shift the cursor.
  for _,id in ipairs(localOrder(self)) do
    local p=localPackage(self,id)
    if (not self.localResume or id>=self.localResume) and available(p) and p.instance.update and p:ready(stamp) then
      if self:Due(deadline) then
        self.localResume=id
        return false
      end
      local interval=math.max(50,math.min(60000,tonumber(p.instance.intervalMs) or 500))
      local ok,err=self:Poll(id,interval)
      if not ok then failure(self,id,err) end
    end
  end
  self.localResume=nil
  return true
end

local function packageInfo(p,row)
  local dependencies={}
  for name,version in pairs(p.dependencies) do dependencies[name]=version end
  row=row or {}
  row.version,row.sha256,row.dependencies,row.access=p.version,p.sha256,dependencies,p.access
  return row
end

function M:AppendLocalSnapshot(result)
  result.serverNotices=self:ServerNotices()
  result.localSafe=self.localSafe
  result.localPlugins={}
  for _,id in ipairs(localOrder(self)) do
    local p=localPackage(self,id)
    local entry=packageInfo(p,self:RuntimeState(id))
    entry.format=1
    local previous=p.rollback or self.localPrevious[id]
    if previous then entry.rollback=packageInfo(previous) end
    result.localPlugins[#result.localPlugins+1]=entry
  end
end
