-- Only explicitly selected, trusted local Lua packages are executable.
local M=assert(DTNEXT_MANAGER)
M.localPlugins={}
-- Keep only one previous generation per package, never executable source in approval records.
M.localPrevious={}
M.localReview={}
M.localErrors={}
M.localSafe=false
M.serverCatalog=nil
M.serverPublisher=nil

local function dependant(self,id)
  local found
  for name,p in pairs(self.localPlugins) do
    if p.dependencies and p.dependencies[id] and (not found or name<found) then found=name end
  end
  return found
end

local failure
local function run(plugin, method)
  local ok, result, reason=pcall(function() return plugin[method](plugin) end)
  if not ok then return false,tostring(result) end
  if result==false then return false,tostring(reason or method..' refused') end
  return true
end

function M:StopLocalPlugins(strict,isolate)
  local failed,first={},nil
  while next(self.localPlugins) do
    local leaf
    for id in pairs(self.localPlugins) do
      if not failed[id] and not dependant(self,id) and (not leaf or id<leaf) then leaf=id end
    end
    -- A failing package retains its providers. In safe mode still shut down
    -- unrelated leaves instead of letting the first error keep all packages live.
    if not leaf and isolate then return false,first or '本地插件依赖异常，请退出客户端后检查' end
    leaf=leaf or next(self.localPlugins)
    local old=self.localPlugins[leaf]
    local ok,err=run(old.instance,'stop')
    if not ok and isolate then
      failed[leaf]=true;first=first or (leaf..': '..err)
      failure(self,leaf,err)
    else
      if not ok then
        if strict then return false,leaf..': '..err end
        if dtnext.emit then dtnext.emit(leaf,'error',err) end
      end
      self.localPlugins[leaf]=nil
      self.revision=self.revision+1
    end
  end
  return true
end

function M:Shutdown()
  local plugins=DTNEXT_PLUGINS or {}
  local failures=self.shutdownFailures or {}
  self.shutdownFailures=failures
  local function disable(id)
    local plugin=plugins[id]
    if not plugin or not (plugin.enabled or plugin.installed or failures[id]) then return true end
    local ok,err=run(plugin,'disable')
    failures[id]=not ok or nil
    if not ok then return false,id..': '..err end
    return true
  end
  -- A local session cannot safely switch its routes after login starts.
  local ok,err=disable('local-service')
  if not ok then return false,err end
  ok,err=self:StopLocalPlugins(true)
  if not ok then return false,err end
  local errors={}
  for _,def in ipairs(self.catalog) do
    if def.id~='local-service' then
      ok,err=disable(def.id)
      if not ok then errors[#errors+1]=err end
    end
  end
  self:RefreshFrames()
  if #errors>0 then return false,table.concat(errors,'; ') end
  return true
end

local function base_id(id)
  return type(id)=='string' and #id>0 and #id<=48 and id:match('^[a-z][a-z0-9%-]*$')~=nil
end
local function local_id(id)
  if not base_id(id) or not id:match('^local%-') or #id<=6 then return false end
  for _,def in ipairs(M.catalog) do if def.id==id then return false end end
  return not (DTNEXT_PLUGINS or {})[id] and not M:Get(id)
end
local function changed(self)
  self.revision=self.revision+1
end

function M:ReloadBuiltin(id)
  if not base_id(id) then return false,'invalid plugin id' end
  if self:IsBattleChild(id) then id='battle' end
  if id=='local-service' then return false,'本地游戏服务需要重启客户端' end
  local plugin=(DTNEXT_PLUGINS or {})[id]
  local cfg=self:Get(id)
  if not plugin or not cfg or type(plugin.disable)~='function' then return false,'插件不可热重启' end
  if plugin.enabled or plugin.installed then
    local ok,err=run(plugin,'disable')
    if not ok then return false,err end
  end
  if not self:Apply(id) then return false,self.errors[id] end
  return true
end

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
  local now,old,pending=os.time(),self.localPlugins[id],self.localReview[id]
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
    changed(self)
  end
  return false,'未执行：请在工具 → 本地插件核对权限与摘要，允许后 5 分钟内重新提交同一包'
end

function M:ReviewLocal(id,digest,allow)
  local row=self.localReview[id]
  if not row or row.digest~=digest or self.localSafe then return false,'申请已变化，请重新查看' end
  if not allow then
    self.localReview[id]=nil
  elseif os.time()>=row.expires or os.time()<row.created then
    self.localReview[id]=nil;changed(self);return false,'确认已过期，请重新提交'
  else
    row.permitted=true
    row.created=os.time()
    row.expires=row.created+300
  end
  changed(self)
  return true,allow and '仅允许本次摘要，请重新提交同一包' or '已拒绝，不改动当前插件'
end

function M:SetLocalSafeMode(value)
  if type(value)~='boolean' then return false,'请选择安全模式状态' end
  if not value and self.localSafe and next(self.localPlugins) then return false,'仍有插件未停用，请先重试停用' end
  self.localSafe=value
  self.localReview={};self.localPrevious={}
  changed(self)
  if value then
    local ok,err=self:StopLocalPlugins(true,true)
    if not ok then return false,'已暂停刷新，停用未完成：'..err end
  end
  return true,value and '已进入安全模式，本地包均已停用' or '已退出安全模式，未自动启用任何包'
end

local function reload(self,id, version, digest, source, modules, dependencies, access)
  if self.localSafe then return false,'安全模式下本地包不可加载' end
  if not local_id(id) or type(version)~='string' or not version:match('^%d+%.%d+%.%d+$')
    or type(digest)~='string' or #digest~=64 or not digest:match('^[a-f0-9]+$')
    or type(source)~='string' or #source>65536 or type(modules)~='table' then
    return false,'invalid local package'
  end
  local usedBy=dependant(self,id)
  if usedBy then return false,'local package '..id..' is in use by '..usedBy..'; unload the dependant first' end
  if dependencies==nil then dependencies={} end
  if type(dependencies)~='table' then return false,'invalid local package dependencies' end
  local required,providers,count={},{},0
  for name,want in pairs(dependencies) do
    count=count+1
    if count>8 or not local_id(name) or name==id or type(want)~='string' or #want>32
      or not want:match('^%d+%.%d+%.%d+$') then return false,'invalid local package dependency' end
    local p=self.localPlugins[name]
    if not p or p.version~=want or p.error then
      return false,id..' requires active '..name..' '..want
    end
    required[name],providers[name]=want,p
  end
  -- A generation owns its globals, module cache and lifecycle. This is not a
  -- security sandbox: explicitly trusted packages can still use the game SDK.
  local env=setmetatable({}, {__index=_G})
  env._G=env
  env.dependency=function(name)
    local p=providers[name]
    if not p then error('undeclared local package dependency: '..tostring(name),2) end
    if self.localPlugins[name]~=p or p.error then error('local package dependency is unavailable: '..name,2) end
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
  for name,code in pairs(modules) do
    local chunk,err=load(code,'=dtnext:'..id..'/lua/'..name..'.lua','t',env)
    if not chunk then return false,err end
    compiled[name]=chunk
  end
  local factory,err=load(source,'=dtnext:'..id..'/main.lua','t',env)
  if not factory then return false,err end
  local ok,new=pcall(factory)
  if not ok then return false,tostring(new) end
  if type(new)~='table' or type(new.start)~='function' or type(new.stop)~='function'
    or (new.update~=nil and type(new.update)~='function') or (new.panel~=nil and type(new.panel)~='function')
    or (new.exports~=nil and type(new.exports)~='table') then
    return false,'local plugin must return start/stop functions and optional update/panel functions'
  end
  local previous=self.localPlugins[id]
  if not previous then
    local count=0
    for _ in pairs(self.localPlugins) do count=count+1 end
    if count>=16 then return false,'too many local plugins' end
  else
    local stopped,stopError=run(previous.instance,'stop')
    if not stopped then return false,stopError end
  end
  local started,startError=run(new,'start')
  if not started then
    local cleaned,cleanupError=run(new,'stop')
    if not cleaned then
      self.localPlugins[id]=nil;self.localPrevious[id]=nil
      changed(self)
      return false,startError..'; candidate cleanup: '..cleanupError
    end
    if previous then
      local restored,restoreError=run(previous.instance,'start')
      if not restored then
        run(previous.instance,'stop')
        self.localPlugins[id]=nil;self.localPrevious[id]=nil
        changed(self)
        return false,startError..'; rollback: '..restoreError
      end
      previous.error=nil
    end
    changed(self)
    return false,startError
  end
  if previous and previous.sha256~=digest and not previous.error then self.localPrevious[id]=previous end
  self.localPlugins[id]={instance=new,version=version,sha256=digest,nextRun=0,
    dependencies=required,providers=providers,access=metadata,exports=new.exports or {}}
  changed(self)
  return true
end

failure=function(self,id,reason)
  local message=tostring(reason):gsub('%c',' ')
  if not utf8.len(message) then message='插件错误，文本编码无效'
  elseif utf8.len(message)>100 then message=message:sub(1,utf8.offset(message,101)-1)..'…' end
  if not self.localErrors[id] then
    local count=0
    for _ in pairs(self.localErrors) do count=count+1 end
    if count>=16 then self.localErrors[next(self.localErrors)]=nil end
  end
  self.localErrors[id]=message
  changed(self)
end

function M:ReloadLocalPackage(id,...)
  local ok,reason=reload(self,id,...)
  if ok then self.localErrors[id]=nil
  elseif local_id(id) and not self.localReview[id] and not self.localSafe then failure(self,id,reason) end
  return ok,reason
end

function M:RollbackLocal(id,expected)
  local current,previous=self.localPlugins[id],self.localPrevious[id]
  if self.localSafe or not current or not previous or current.sha256~=expected then return false,'没有匹配的上一版' end
  local used=dependant(self,id)
  if used then return false,'请先停用依赖方 '..used end
  for name,provider in pairs(previous.providers or {}) do
    if self.localPlugins[name]~=provider or provider.error then return false,'旧版依赖已变化：'..name end
  end
  local stopped,err=run(current.instance,'stop')
  if not stopped then failure(self,id,err);return false,err end
  local ok,reason=run(previous.instance,'start')
  if not ok then
    local clean,stopError=run(previous.instance,'stop')
    local restored,restoreError
    if clean and not current.error then restored,restoreError=run(current.instance,'start') end
    if not restored then
      if clean then run(current.instance,'stop') end
      self.localPlugins[id]=nil;self.localPrevious[id]=nil
    end
    local detail=reason..(stopError and ('；清理失败：'..stopError) or '')..(restoreError and ('；恢复失败：'..restoreError) or '')
    failure(self,id,detail)
    return false,detail
  end
  previous.error=nil;previous.nextRun=0
  self.localPlugins[id]=previous;self.localPrevious[id]=nil;self.localReview[id]=nil
  self.localErrors[id]=nil;changed(self)
  return true,'已退回 '..previous.version
end

function M:UnloadLocal(id,expected)
  local old=self.localPlugins[id]
  if not old then return false,'local plugin is not loaded' end
  if expected and old.sha256~=expected then return false,'本地包已变化，请重新查看' end
  local usedBy=dependant(self,id)
  if usedBy then return false,'local package '..id..' is in use by '..usedBy end
  local ok,err=run(old.instance,'stop')
  if not ok then return false,err end
  self.localPlugins[id]=nil;self.localPrevious[id]=nil;self.localReview[id]=nil;self.localErrors[id]=nil
  changed(self)
  return true
end

function M:LocalPanelEntries()
  local entries,seen={},{}
  local function add(id)
    if seen[id] then return end
    seen[id]=true
    local p,r,previous=self.localPlugins[id],self.localReview[id],self.localPrevious[id]
    entries[#entries+1]={id=id,version=p and p.version or '未启用',digest=p and p.sha256,
      access=p and p.access,review=r,rollback=previous and previous.version,error=self.localErrors[id]}
  end
  for id in pairs(self.localPlugins) do add(id) end
  for id in pairs(self.localReview) do add(id) end
  for id in pairs(self.localErrors) do add(id) end
  table.sort(entries,function(a,b) return a.id<b.id end)
  return entries
end

local function panelText(s,limit)
  return type(s)=='string' and #s<=limit and utf8.len(s) and not s:find('%c')
end

function M:LocalPanel(id)
  local p=self.localPlugins[id]
  if self.localSafe or not p or type(p.instance.panel)~='function' then return nil end
  local function fallback(reason) return {title=p.version,lines={reason}} end
  if p.error or p.panelFault then return fallback('插件面板已停止刷新，请查看权限与错误。') end
  local ok,panel=pcall(p.instance.panel,p.instance)
  if not ok then
    if not p.panelFault then p.panelFault=true;failure(self,id,'面板：'..tostring(panel)) end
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
  changed(self)
  return true
end

function M:ServerNotices()
  local current=self.serverCatalog
  if not current or current.expires<=os.time() then return {} end
  return current.rows
end

local update=M.Update
function M:Update()
  update(self)
  if self.localSafe then return end
  local stamp=os.clock()
  if CS and CS.UnityEngine and CS.UnityEngine.Time then stamp=CS.UnityEngine.Time.realtimeSinceStartup end
  for id,p in pairs(self.localPlugins) do
    if not p.error and p.instance.update and stamp>=p.nextRun then
      p.nextRun=stamp+math.max(0.05,math.min(60,(tonumber(p.instance.intervalMs) or 500)/1000))
      local ok,err=run(p.instance,'update')
      if not ok then
        p.error=err
        failure(self,id,err)
      end
    end
  end
end

local snapshot=M.Snapshot
function M:Snapshot()
  local result=snapshot(self)
  result.serverNotices=self:ServerNotices()
  result.localSafe=self.localSafe
  result.localPlugins={}
  for id,p in pairs(self.localPlugins) do
    local dependencies={}
    for name,version in pairs(p.dependencies) do dependencies[name]=version end
    result.localPlugins[#result.localPlugins+1]={id=id,format=1,version=p.version,sha256=p.sha256,
      dependencies=dependencies,error=p.error,access=p.access,rollback=self.localPrevious[id] and self.localPrevious[id].version}
  end
  table.sort(result.localPlugins,function(a,b) return a.id<b.id end)
  return result
end
