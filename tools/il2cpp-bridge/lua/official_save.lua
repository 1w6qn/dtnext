-- Observe one successful native login sync. The official client owns authentication.
local B=assert(DTNEXT_BATTLE)
local service=assert(DTNEXT_PLUGINS['local-service'])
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

function S:start(path,seconds)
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

return S
