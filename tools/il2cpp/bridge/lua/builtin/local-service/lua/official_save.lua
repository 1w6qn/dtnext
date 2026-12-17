-- Observe one successful native login sync. The official client owns authentication.
local B=assert(DTNEXT_BATTLE)
local service=assert(DTNEXT_MANAGER:Instance('local-service'))
local S={}
DTNEXT_OFFICIAL_SAVE=S

local function write(path,text)
  local file=io.open(path,'wb')
  if not file then return false end
  local written=file:write(text)
  local closed=file:close()
  return written~=nil and closed~=nil
end

local function officialRoute()
  if service.enabled or service.installed then return false end
  local net=service:network()
  local url=B.get(B.get(net,'networkConfig'),'gameServerUrl')
  return url=='https://ak-gs-gf.hypergryph.com' or url=='https://ak-gs-gf.hypergryph.com/'
end

function S:unhook()
  if not self.hook then return true end
  local ok,removed=pcall(dtnext.trace_unhook,self.hook)
  if not ok or removed==nil then return false end
  self.hook=nil
  return true
end

function S:finish(state)
  local attempt=self.attempt
  self.attempt=nil
  self:unhook()
  if attempt then write(attempt.path..'/state',state) end
end

function S:cancel(path)
  if self.attempt and (path==nil or self.attempt.path==path) then self:finish('cancelled') end
end

function S:update()
  if not self.attempt then self:unhook(); return end
  if B.clock()>=self.attempt.deadline then self:finish('timeout') end
end

function S:start(path,seconds,rosterOnly)
  local function report(state) write(path..'/state',state) end
  if self.attempt or not self:unhook() then report('busy'); return end
  local ok,ready=pcall(function()
    return officialRoute() and CS.UnityEngine.SceneManagement.SceneManager.GetActiveScene().name=='login'
  end)
  if not ok or not ready then report('login-required'); return end

  local attempt={path=path,deadline=B.clock()+seconds}
  local hooked,code=pcall(B.hook,'Torappu.UI.Login','LoginViewController','_SyncDataServiceSuccess',1,
    function(_,response)
      if self.attempt~=attempt or B.clock()>=attempt.deadline then return end
      if B.number(B.get(response,'result'))~=0 then return end
      local captured,result=pcall(function()
        if not officialRoute() then return 'cancelled' end
        local user=B.get(response,'user')
        if rosterOnly and user then user=user:SelectToken('troop.chars') end
        if user==nil then return 'missing-user' end
        -- The native contract exposes user as a JObject, retaining unknown fields.
        local J=CS.Newtonsoft.Json
        local json=J.JsonConvert.SerializeObject(user,J.Formatting.None)
        if type(json)~='string' or #json==0 then return 'missing-user' end
        if #json>8*1024*1024 then return 'too-large' end
        return write(path..'/save.json',json) and 'ready' or 'write-failed'
      end)
      self:finish(captured and result or 'read-failed')
    end)
  if not hooked then report('hook-failed'); return end
  self.hook=code
  self.attempt=attempt
  if not write(path..'/state','armed') then self:finish('write-failed') end
end


function S:startRoster(path,seconds)
  self:start(path,seconds,true)
end

local R={hooks={},pending={}}
DTNEXT_OFFICIAL_REPLAY=R
local function isReplay(req)
  local uri=B.get(req,'CurrentUri') or B.get(req,'Uri')
  return B.get(uri,'AbsoluteUri')=='https://ak-gs-gf.hypergryph.com/quest/getBattleReplay'
end
function R:unhook()
  for i=#self.hooks,1,-1 do
    local ok,removed=pcall(dtnext.trace_unhook,self.hooks[i])
    if ok and removed~=nil then table.remove(self.hooks,i) end
  end
  return #self.hooks==0
end
function R:finish(state)
  local attempt=self.attempt
  self.attempt=nil
  self.pending={}
  self:unhook()
  if attempt then write(attempt.path..'/state',state) end
end
function R:cancel(path)
  if self.attempt and (path==nil or self.attempt.path==path) then self:finish('cancelled') end
end
function R:update()
  if not self.attempt then self:unhook()
  elseif not officialRoute() then self:finish('cancelled')
  elseif B.clock()>=self.attempt.deadline then self:finish('timeout') end
end
function R:start(path,seconds)
  local function report(state) write(path..'/state',state) end
  if self.attempt or not self:unhook() then report('busy'); return end
  if not officialRoute() then report('official-required'); return end
  local attempt={path=path,deadline=B.clock()+seconds}
  local function add(class,method,n,callback)
    self.hooks[#self.hooks+1]=B.hook('BestHTTP',class,method,n,function(req)
      if self.attempt~=attempt or B.clock()>=attempt.deadline then return end
      local ok=pcall(callback,req)
      if not ok then self:finish('read-failed') end
    end)
  end
  local ok=pcall(function()
    local J=CS.Newtonsoft.Json
    add('HTTPManager','SendRequest',1,function(req)
      if not officialRoute() or not isReplay(req) then return end
      local bytes=B.get(req,'RawData')
      local length=B.number(B.get(bytes,'Length'))
      if not length or length<2 or length>4096 then return end
      local body=J.Linq.JObject.Parse(CS.System.Text.Encoding.UTF8:GetString(bytes))
      local value=body:SelectToken('stageId')
      local stage=value and value:ToString()
      if stage and #stage<=120 and stage:match('^[%w_.%-]+$') then self.pending={[req]=stage} end
    end)
    add('HTTPRequest','CallCallback',0,function(req)
      local stage=self.pending[req]
      if not stage then return end
      self.pending[req]=nil
      if not officialRoute() or not isReplay(req) then self:finish('cancelled'); return end
      local resp=B.get(req,'Response')
      if B.number(B.get(resp,'StatusCode'))~=200 then self:finish('request-failed'); return end
      local length=B.number(B.get(B.get(resp,'Data'),'Length'))
      if not length or length<2 then self:finish('missing-replay'); return end
      if length>12*1024*1024 then self:finish('too-large'); return end
      local json=J.Linq.JObject.Parse(B.get(resp,'DataAsText'))
      local value=json:SelectToken('battleReplay')
      local replay=value and tostring(value:ToString()) or ''
      if #replay==0 then self:finish('missing-replay'); return end
      if not replay:match('^[A-Za-z0-9+/=]+$') then self:finish('read-failed'); return end
      self:finish(write(path..'/stage',stage) and write(path..'/replay.b64',replay) and 'ready' or 'write-failed')
    end)
  end)
  if not ok then self:unhook(); report('hook-failed'); return end
  self.attempt=attempt
  if not write(path..'/state','armed') then self:finish('write-failed') end
end

return S
