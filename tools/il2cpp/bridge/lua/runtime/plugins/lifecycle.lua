-- Only explicitly selected, trusted local Lua packages are executable.
local M=assert(DTNEXT_MANAGER)
M.localPlugins={}
M.serverCatalog=nil
M.serverPublisher=nil

local function dependant(self,id)
  local found
  for name,p in pairs(self.localPlugins) do
    if p.dependencies and p.dependencies[id] and (not found or name<found) then found=name end
  end
  return found
end

local function run(plugin, method)
  local ok, result, reason=pcall(plugin[method],plugin)
  if not ok then return false,tostring(result) end
  if result==false then return false,tostring(reason or method..' refused') end
  return true
end

function M:StopLocalPlugins(strict)
  while next(self.localPlugins) do
    local leaf
    for id in pairs(self.localPlugins) do
      if not dependant(self,id) and (not leaf or id<leaf) then leaf=id end
    end
    -- The normal load path cannot create a cycle. Do not loop if trusted code altered the registry.
    leaf=leaf or next(self.localPlugins)
    local old=self.localPlugins[leaf]
    local ok,err=run(old.instance,'stop')
    if not ok then
      if strict then return false,leaf..': '..err end
      if dtnext.emit then dtnext.emit(leaf,'error',err) end
    end
    self.localPlugins[leaf]=nil
    self.revision=self.revision+1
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

function M:ReloadLocalPackage(id, version, digest, source, modules, dependencies)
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
      self.localPlugins[id]=nil
      changed(self)
      return false,startError..'; candidate cleanup: '..cleanupError
    end
    if previous then
      local restored,restoreError=run(previous.instance,'start')
      if not restored then
        run(previous.instance,'stop')
        self.localPlugins[id]=nil
        changed(self)
        return false,startError..'; rollback: '..restoreError
      end
      previous.error=nil
    end
    changed(self)
    return false,startError
  end
  self.localPlugins[id]={instance=new,version=version,sha256=digest,nextRun=0,
    dependencies=required,exports=new.exports or {}}
  changed(self)
  return true
end

function M:UnloadLocal(id)
  local old=self.localPlugins[id]
  if not old then return false,'local plugin is not loaded' end
  local usedBy=dependant(self,id)
  if usedBy then return false,'local package '..id..' is in use by '..usedBy end
  local ok,err=run(old.instance,'stop')
  if not ok then return false,err end
  self.localPlugins[id]=nil
  changed(self)
  return true
end

function M:LocalPanelEntries()
  local entries={}
  for id,p in pairs(self.localPlugins) do
    if type(p.instance.panel)=='function' then entries[#entries+1]={id=id,version=p.version} end
  end
  table.sort(entries,function(a,b) return a.id<b.id end)
  return entries
end

local function panelText(s,limit)
  return type(s)=='string' and #s<=limit and utf8.len(s) and not s:find('%c')
end

function M:LocalPanel(id)
  local p=self.localPlugins[id]
  if not p or type(p.instance.panel)~='function' then return nil end
  local function fallback(reason) return {title=p.version,lines={reason}} end
  if p.error then return fallback('插件已停止刷新，请检查 Lua 日志。') end
  local ok,panel=pcall(p.instance.panel,p.instance)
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

local update=M.Update
function M:Update()
  update(self)
  local stamp=os.clock()
  if CS and CS.UnityEngine and CS.UnityEngine.Time then stamp=CS.UnityEngine.Time.realtimeSinceStartup end
  for _,p in pairs(self.localPlugins) do
    if not p.error and p.instance.update and stamp>=p.nextRun then
      p.nextRun=stamp+math.max(0.05,math.min(60,(tonumber(p.instance.intervalMs) or 500)/1000))
      local ok,err=run(p.instance,'update')
      if not ok then
        p.error=err
        changed(self)
      end
    end
  end
end

local snapshot=M.Snapshot
function M:Snapshot()
  local result=snapshot(self)
  result.serverNotices=self:ServerNotices()
  result.localPlugins={}
  for id,p in pairs(self.localPlugins) do
    local dependencies={}
    for name,version in pairs(p.dependencies) do dependencies[name]=version end
    result.localPlugins[#result.localPlugins+1]={id=id,format=1,version=p.version,sha256=p.sha256,
      dependencies=dependencies,error=p.error}
  end
  table.sort(result.localPlugins,function(a,b) return a.id<b.id end)
  return result
end
