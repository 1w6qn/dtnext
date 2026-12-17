-- Change sessions through the game's login reset and scene flow. Never rewrite
-- an authenticated connection in place or call the official SDK's logout API.
local B=DTNEXT_BATTLE
local mgr=assert(DTNEXT_MANAGER)
local service=assert(DTNEXT_PLUGINS['local-service'])
local S={phase='idle',sequence=0}
DTNEXT_SERVER_SWITCH=S

local function mode(enabled) return enabled and '私服' or '官服' end
local function notify(message)
  mgr.message=tostring(message); mgr.revision=mgr.revision+1
end
local restartMessage='已保存官服模式。请正常退出并重新启动游戏；本次进程仍使用原连接。'
local function copy(value)
  local out={}; for key,item in pairs(value) do out[key]=item end; return out
end
local function activeScene()
  return CS.UnityEngine.SceneManagement.SceneManager.GetActiveScene().name
end
function S:preflight()
  if self.pending then error('正在切换服务器，请等待资源更新完成',0) end
  local T=CS.Torappu
  B.privateAccess(T.GameFlowController)
  B.privateAccess(T.UI.Login.LoginViewController)
  local flow=T.GameFlowController.instance
  if not flow or B.get(T.GameFlowController,'isTransiting')~=false then error('正在切换场景，请稍后重试',0) end
  local scene=activeScene()
  if scene~='home' and scene~='login' then error('请在大厅或登录界面切换；资源更新时只支持保存官服并重启',0) end
  local net,N=service:network()
  if not net or B.get(net,'isBusy')~=false or T.UI.UISender.IsBusy() then
    error('仍有网络请求处理中，请稍后重试',0)
  end
  service:checkRouteOwnership()
  local priority=B.enum(N.NetworkConfigPriority.HIGHEST) or 5
  local map=B.get(net,'m_overrideNetworkConfigs')
  if not map or (not service.applied and map:ContainsKey(priority)) then
    error('最高优先级路由已被其他来源占用，不能安全切换服务器',0)
  end
  if not B.get(T.UI.Login.LoginViewController,'_ResetBeforeLoginStart') or
    not B.get(T.GameFlowController,'StartScene') then
    error('当前客户端缺少原生会话重置入口',0)
  end
  return net,N.Networker.LoginInfo(),T.PlayerData.instance.data
end
-- The downloader can retain URLs already resolved for this process. Persist
-- an escape route without touching its jobs, routes or authentication.
function S:saveOfficialForRestart(before)
  local config,err=dtnext.config_set('local-service','enabled',false)
  if not config then notify(err); return false,tostring(err) end
  self.restartFrom=before
  self.pending=nil
  self.resourceScene=nil
  self.oldPlayerModel=nil
  self.error=nil
  self.sequence=self.sequence+1
  self.sawHotUpdate=false; self.loginCleared=false; self.sequenceCleared=false; self.playerDataReplaced=false
  self.phase='restart-required'
  mgr.config=config
  notify(restartMessage); return true,mgr.message
end
function S:change(key,value,reset)
  if self.restartFrom then
    notify(restartMessage)
    return not reset and key=='enabled' and value==false,mgr.message
  end
  local before=copy(mgr:Get('local-service'))
  local target=copy(before)
  if reset then target={enabled=false,port=8443}
  elseif key=='enabled' then
    if type(value)~='boolean' then return false,'服务器模式必须为布尔值' end
    target.enabled=value
  elseif key=='port' then
    if type(value)~='number' or value~=math.floor(value) or value<1024 or value>65535 then
      return false,'本机服务端口必须为 1024–65535 的整数'
    end
    target.port=value
  else return false,'未知连接设置' end
  if not reset and key=='enabled' and not target.enabled and before.enabled
    and (not self.pending or self.phase=='error') then
    local ok,scene=pcall(activeScene)
    if ok and scene=='hot_update' then return self:saveOfficialForRestart(before) end
  end
  if self.pending then return false,'正在切换服务器，请等待资源更新完成' end
  if target.enabled==before.enabled and target.port==before.port then
    notify('当前已选择'..mode(target.enabled)); return true,mgr.message
  end
  -- An inactive local port can be saved without ending the official session.
  if key=='port' and not target.enabled then
    local config,err=dtnext.config_set('local-service',key,value)
    if not config then return false,tostring(err) end
    mgr.config=config; service:configure(target); notify('已保存私服端口'); return true,mgr.message
  end
  local ok,net,empty,playerModel=pcall(self.preflight,self)
  if not ok then notify(net); return false,tostring(net) end
  local config,err
  if reset then config,err=dtnext.config_reset('local-service')
  else config,err=dtnext.config_set('local-service',key,value) end
  if not config then notify(err); return false,tostring(err) end
  if DTNEXT_OFFICIAL_SAVE then DTNEXT_OFFICIAL_SAVE:cancel() end
  if DTNEXT_OFFICIAL_REPLAY then DTNEXT_OFFICIAL_REPLAY:cancel() end
  mgr.config=config
  self.sequence=self.sequence+1
  self.pending={target=copy(config.plugins['local-service']),started=B.clock(),from=mode(before.enabled)}
  self.phase='resetting'; self.error=nil; self.sawHotUpdate=false; self.resourceScene=nil
  self.loginCleared=false; self.sequenceCleared=false; self.playerDataReplaced=false
  self.oldPlayerModel=playerModel
  -- Block old login callbacks while the native reset clears UI/Lua senders,
  -- login-scoped models and battle-in/out state. InitLoginInfo clears only
  -- credentials; reset the idle networker's counters to their constructor
  -- values explicitly. Keep PlayerData and its Lua listener bound until the
  -- next native syncData replaces the model, as in the native relogin flow.
  service.enabled=false
  local switched,reason=pcall(function()
    CS.Torappu.UI.Login.LoginViewController._ResetBeforeLoginStart()
    net:InitLoginInfo(empty)
    local info=B.get(net,'loginInfo')
    if not info or not info:IsEmpty() then error('旧游戏登录态未清空，停止切换',0) end
    self.loginCleared=true
    net.m_seqNum=0; net.m_latestSucceedSeqNum=0
    net.m_lastSeqNumFailed=false; net.m_serviceCount=0
    self.sequenceCleared=net.m_seqNum==0 and net.m_latestSucceedSeqNum==0 and
      not net.m_lastSeqNumFailed and net.m_serviceCount==0
    if not self.sequenceCleared then error('旧网络序列未清空，停止切换',0) end
    service.loginStarted=false
    service:disable()
    local _,N=service:network()
    local map=B.get(net,'m_overrideNetworkConfigs')
    local priority=B.enum(N.NetworkConfigPriority.HIGHEST) or 5
    if not map or map:ContainsKey(priority) then error('旧游戏服务路由未撤销，停止切换',0) end
    service.synced=false; service.localLicense=false; service.error=nil
    if not CS.Torappu.GameFlowController.StartScene('hot_update') then
      error('客户端拒绝进入资源更新阶段',0)
    end
    self.phase='waiting-for-hot-update'
  end)
  if not switched then
    -- Reset may already have changed native state. Keep routing disabled and
    -- expose the failure rather than reviving the previous authenticated route.
    self.error='目标连接已保存；切换失败，请重启客户端：'..tostring(reason)
    self.phase='error'; notify(self.error)
    return false,self.error
  end
  notify('正在切换到'..mode(target.enabled)..'，返回资源更新阶段')
  return true,mgr.message
end
function S:update()
  if not self.pending and self.phase=='resource-update' then
    local scene=activeScene()
    if scene=='home' then
      self.playerDataReplaced=CS.Torappu.PlayerData.instance.data~=self.oldPlayerModel
      self.oldPlayerModel=nil
      self.phase=self.playerDataReplaced and 'complete' or 'error'
      self.resourceScene=nil
      if not self.playerDataReplaced then self.error='新登录尚未替换玩家数据' end
      notify(self.error or ('已完成切换：'..mode(mgr:Get('local-service').enabled)))
    elseif scene~=self.resourceScene then
      self.resourceScene=scene
      mgr.revision=mgr.revision+1
    end
    return
  end
  if not self.pending or self.phase=='error' then return end
  local scene=activeScene()
  if scene=='hot_update' then
    self.sawHotUpdate=true
    local target=self.pending.target
    service:configure(target)
    if target.enabled then service:enable() end
    self.phase='resource-update'; self.pending=nil; self.resourceScene=scene
    mgr.applied['local-service']=true; mgr.errors['local-service']=nil
    notify('已切换到'..mode(target.enabled)..'，正在检查资源更新')
  elseif B.clock()-self.pending.started>45 then
    self.error='未能进入资源更新阶段；连接保持停用，请重启客户端后重试'
    self.phase='error'; notify(self.error)
  end
end
function S:state()
  return {phase=self.phase,sequence=self.sequence,pending=self.pending~=nil,
    working=self.phase~='error' and (self.pending~=nil or self.phase=='resource-update'),
    target=self.restartFrom and mode(false) or (self.pending and mode(self.pending.target.enabled) or mode(mgr:Get('local-service').enabled)),
    sawHotUpdate=self.sawHotUpdate==true,loginCleared=self.loginCleared==true,
    sequenceCleared=self.sequenceCleared==true,playerDataReplaced=self.playerDataReplaced==true,error=self.error}
end

-- Keep the existing manager/UI/MCP entry points on a single guarded path.
local setOption,reset,action,apply,update,snapshot,get=mgr.SetOption,mgr.Reset,mgr.Action,mgr.Apply,mgr.Update,mgr.Snapshot,mgr.Get
function mgr:Get(id)
  -- Other settings may refresh mgr.config from disk before the restart.
  if id=='local-service' and S.restartFrom then return S.restartFrom end
  return get(self,id)
end
function mgr:SetOption(id,key,value)
  if id=='local-service' then return S:change(key,value) end
  return setOption(self,id,key,value)
end
function mgr:Reset(id)
  if id=='local-service' then return S:change(nil,nil,true) end
  return reset(self,id)
end
function mgr:Action(id,key,payload)
  if id=='local-service' then
    if key=='official' then return S:change('enabled',false) end
    if key=='private' then return S:change('enabled',true) end
    return false,'未知服务器操作'
  end
  return action(self,id,key,payload)
end
function mgr:Apply(id)
  if id=='local-service' and (S.pending or S.restartFrom) then return true end
  return apply(self,id)
end
function mgr:Update()
  if DTNEXT_OFFICIAL_SAVE then DTNEXT_OFFICIAL_SAVE:update() end
  if DTNEXT_OFFICIAL_REPLAY then DTNEXT_OFFICIAL_REPLAY:update() end
  local ok,err=pcall(S.update,S)
  if not ok then S.phase='error'; S.error=tostring(err); notify(S.error) end
  return update(self)
end
function mgr:Snapshot()
  local result=snapshot(self)
  result.serverSwitch=S:state()
  for _,row in ipairs(result.plugins) do if row.id=='local-service' then
    if S.restartFrom then row.status='官服模式已保存，重启后生效'
    elseif S.error then row.status='切换失败：'..S.error
    elseif S.pending then row.status='正在返回资源更新'
    elseif S.phase=='resource-update' then
      row.status=S.resourceScene=='login' and '等待登录完成' or '正在进行资源更新'
    else row.status='当前：'..mode(row.enabled) end
    row.error=S.error or row.error
  end end
  return result
end
for _,def in ipairs(mgr.catalog) do if def.id=='local-service' then
  def.name='官服／私服切换'
  def.description='大厅或登录界面可直接切换。资源更新时可保存官服模式，重启游戏后生效。私服须事先启动。'
  def.settings={
    {key='port',label='本机私服端口',type='int',min=1024,max=65535,step=1},
    {key='official',label='切换到官服并检查资源',type='action'},
    {key='private',label='切换到私服并检查资源',type='action'}}
end end
return S
