-- Only local, explicitly selected Lua files are executable. Server entries are inert notices.
local M=assert(DTNEXT_MANAGER)
M.localPlugins={}
M.serverCatalog=nil
M.serverPublisher=nil

function M:StopLocalPlugins()
  for id,old in pairs(self.localPlugins) do
    local ok,err=pcall(old.instance.stop,old.instance)
    if not ok and dtnext.emit then dtnext.emit(id,'error',tostring(err)) end
    self.localPlugins[id]=nil
  end
end

local function base_id(id)
  return type(id)=='string' and #id>0 and #id<=48 and id:match('^[a-z][a-z0-9%-]*$')~=nil
end
local function local_id(id)
  if not base_id(id) or not id:match('^local%-') or #id<=6 then return false end
  for _,def in ipairs(M.catalog) do if def.id==id then return false end end
  return not (DTNEXT_PLUGINS or {})[id] and not M:Get(id)
end
local function run(plugin, method)
  local ok, result, reason=pcall(plugin[method],plugin)
  if not ok then return false,tostring(result) end
  if result==false then return false,tostring(reason or method..' refused') end
  return true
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

function M:ReloadLocal(id, source)
  if not local_id(id) or type(source)~='string' or #source>65536 then return false,'invalid local plugin' end
  -- Per-generation globals prevent accidental pollution. Trusted local code may
  -- still use the existing game SDK and owns cleanup of effects it created.
  local env=setmetatable({}, {__index=_G})
  env._G=env
  local factory,err=load(source,'=dtnext:'..id,'t',env)
  if not factory then return false,err end
  local ok,new=pcall(factory)
  if not ok then return false,tostring(new) end
  if type(new)~='table' or type(new.start)~='function' or type(new.stop)~='function'
    or (new.update~=nil and type(new.update)~='function') then
    return false,'local plugin must return a table with start and stop functions'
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
  self.localPlugins[id]={instance=new,nextRun=0}
  changed(self)
  return true
end

function M:UnloadLocal(id)
  local old=self.localPlugins[id]
  if not old then return false,'local plugin is not loaded' end
  local ok,err=run(old.instance,'stop')
  if not ok then return false,err end
  self.localPlugins[id]=nil
  changed(self)
  return true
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
    result.localPlugins[#result.localPlugins+1]={id=id,error=p.error}
  end
  table.sort(result.localPlugins,function(a,b) return a.id<b.id end)
  return result
end
