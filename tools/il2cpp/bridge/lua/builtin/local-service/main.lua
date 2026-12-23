-- Opt-in loopback game service. Native trace replacements defer void login
-- methods to the existing main-thread queue; no xLua hotfix delegates or SDK
-- credentials are persisted. Asset routes are opt-in; other bootstrap routes remain unchanged.
local B=DTNEXT_BATTLE
local M={name='local-service',enabled=false,installed=false,options={port=8443},hooks={},intervalMs=500,phase='disabled'}
local configFields={'gameServerUrl','sdkServerUrl','u8ServerUrl','hotUpdateUrl','htUdtVerUrl',
  'remoteConfigUrl','announceUrl','preAnnounceUrl','serviceLicenseUrl','officialUrl',
  'packageDownloadUrlAndroid','packageDownloadUrlIOS','devsdk'}
local function signature(config)
  local values={}
  for _,key in ipairs(configFields) do
    local text=tostring(B.get(config,key)); values[#values+1]=#text..':'..text
  end
  return table.concat(values,'|')
end
local function invoke(action)
  -- xLua exposes System.Action as callable userdata, without an Invoke member.
  return action()
end
function M:network()
  local N=CS.Torappu.Network
  B.privateAccess(N.Networker)
  return B.get(N.Networker,'instance'),N
end
-- Only a dedicated process may opt in; a persisted JSON config cannot set a remote origin.
local function remoteOrigin()
  local ok,value=pcall(function() return CS.System.Environment.GetEnvironmentVariable('DTNEXT_REMOTE_SERVER_ORIGIN_V1') end)
  if not ok or value==nil or value=='' then return nil end
  local host,port=value:match('^https://([A-Za-z0-9%.%-]+):(%d+)$')
  if not host then host=value:match('^https://([A-Za-z0-9%.%-]+)$'); port='' end
  if not host or #host>253 or not host:find('%.') or host:find('%.%.') or host:match('^%d+%.%d+%.%d+%.%d+$')
    or host:lower():match('hypergryph%.com$') or host:lower():match('hycdn%.cn$')
    or port~='' and (tonumber(port)<1 or tonumber(port)>65535) then
    error('第三方连接地址不合法',0)
  end
  return value
end
local function localSdkHasCredentials(sdk)
  return (sdk.token and sdk.token~='') or (sdk.oauth2token and sdk.oauth2token~='')
    or (sdk.oauth2code and sdk.oauth2code~='') or (sdk.sessionToken and sdk.sessionToken~='')
end
function M:route()
  if self.remote and not self.loginStarted then
    local sdk=CS.U8.SDK.U8SDKInterface.Instance
    if sdk and localSdkHasCredentials(sdk) then error('检测到官服凭据，拒绝连接第三方服',0) end
  end
  local net,N=self:network()
  if not net then self.phase='waiting-for-network'; return false end
  if self.owner and self.owner~=net then
    if self.loginStarted then error('本地会话网络对象已变化，请重启客户端',0) end
    self.owner=nil
  end
  local map=B.get(net,'m_overrideNetworkConfigs')
  local priority=B.enum(N.NetworkConfigPriority.HIGHEST) or 5
  if not map then error('当前客户端缺少原生网络配置容器',0) end
  if not self.owner then
    local uid=B.get(net,'uid')
    if uid~=nil and uid~='' then error('已有登录会话，请重启客户端后连接本地服务',0) end
    if map:ContainsKey(priority) then error('最高优先级网络配置已被其他来源占用',0) end
    self.owner=net
  end
  if self.applied and (not map:ContainsKey(priority) or signature(map[priority])~=self.appliedSignature) then
    error('本地服务路由已被其他来源改写，停止本地登录',0)
  end
  local base
  for i=priority-1,0,-1 do if map:ContainsKey(i) then base=map[i]; break end end
  if not base then self.phase='waiting-for-routing'; self.ready=false; return false end
  local baseSignature=signature(base)
  if not self.applied or self.baseSignature~=baseSignature then
    -- OverrideNetworkOptions selects a whole struct, not a per-field merge.
    -- Preserve the complete lower-priority route and refresh when bootstrap
    -- replaces it; only the explicitly selected gameplay/asset URLs are overridden.
    local config=N.Networker.Configuration()
    for _,key in ipairs(configFields) do local value=B.get(base,key); if value~=nil then config[key]=value end end
    config.gameServerUrl=self.endpoint
    if self.options.historyResources then
      config.hotUpdateUrl=self.endpoint..'/assetbundle/official'
      config.htUdtVerUrl=self.endpoint..'/config/prod/official/{0}/version'
    end
    net:OverrideNetworkOptions(config,N.NetworkConfigPriority.HIGHEST)
    self.applied=true; self.baseSignature=baseSignature; self.appliedSignature=signature(config)
  end
  if B.get(B.get(net,'networkConfig'),'gameServerUrl')~=self.endpoint then
    error('原生网络配置没有接受本地服务地址',0)
  end
  if self.options.historyResources then
    local active=B.get(net,'networkConfig')
    if B.get(active,'hotUpdateUrl')~=self.endpoint..'/assetbundle/official'
      or B.get(active,'htUdtVerUrl')~=self.endpoint..'/config/prod/official/{0}/version' then
      error('原生网络配置没有接受本机历史资源地址',0)
    end
  end
  self.ready=true
  if not self.loginStarted then self.phase='ready' end
  return true
end
function M:guard(fn,...)
  if not self.enabled then return end
  local ok,err=pcall(fn,self,...)
  if not ok then self.error=tostring(err); self.phase='error'; self.ready=false end
end
function M:installHook(method,original,fn,class)
  local code,err=dtnext.trace_hook('Torappu.UI.Login',class or 'LoginViewController',method,1,original,
    function(...) self:guard(fn,...) end,true)
  if not code then error(err or ('无法挂接本地登录入口 '..method),0) end
  self.hooks[#self.hooks+1]=code; self.installed=true
end
function M:configure(options)
  local port=options.port or 8443
  if type(port)~='number' or port~=math.floor(port) or port<1024 or port>65535 then error('本地服务端口必须为 1024–65535 的整数',0) end
  local resourcesChanged=(options.historyResources==true)~=(self.options.historyResources==true)
  if self.loginStarted and (port~=self.options.port or resourcesChanged or options.enabled==false) then error('本地会话已开始；连接设置将在正常退出客户端后生效',0) end
  if self.enabled and (port~=self.options.port or resourcesChanged) then self:disable() end
  local external=remoteOrigin()
  if external and options.historyResources==true then error('第三方服不允许重定向资源热更新',0) end
  self.options=options; self.remote=external~=nil; self.endpoint=external or 'http://127.0.0.1:'..port
end
-- 纯本地登录没有官方 SDK uid，原生 HandleMessage 的通知队列会拒绝入队。
-- 保留原处理器，仅在同一已同步的本机档上借用原生绘制组件；不改 SDK 身份或发奖状态。
local medalScenes={home=true,building=true,battle_finish=true}
local function needsLocalMedalToast(self)
  if not self.enabled or not self.synced or not self.localLicense then return false end
  local sdkUid=CS.U8.SDK.U8SDKInterface.Instance.uid
  return sdkUid==nil or sdkUid==''
end
function M:receiveStoryMedalToasts(messages)
  if not needsLocalMedalToast(self) then return end
  if B.get(B.get(self.owner,'networkConfig'),'gameServerUrl')~=self.endpoint then return end
  for i=0, B.get(messages,'Count',0)-1 do
    local ids=B.get(messages[i],'idList')
    for j=0, B.get(ids,'Count',0)-1 do
      local id=ids[j]
      if type(id)=='string' and id:sub(1,12)=='medal_story_' and not self.storyMedalsShown[id] then
        self.storyMedalsPending[id]=self.storyMedalsPending[id] or B.clock()+45
      end
    end
  end
end
function M:drawStoryMedalToasts()
  if not self.storyMedalsPending or not next(self.storyMedalsPending) then return end
  if not needsLocalMedalToast(self) or not self.ready or
    B.get(B.get(self.owner,'networkConfig'),'gameServerUrl')~=self.endpoint then
    self.storyMedalsPending={}; return
  end
  local now=B.clock()
  local ids={}
  for id,deadline in pairs(self.storyMedalsPending) do
    if now>=deadline then self.storyMedalsPending[id]=nil else ids[#ids+1]=id end
  end
  local T=CS.Torappu
  if #ids==0 or not medalScenes[T.GameFlowController.currentScene] or
    T.GameFlowController.isTransiting or T.UI.UIPageController.isTransiting then return end
  table.sort(ids)
  local list=CS.System.Collections.Generic.List(T.MedalPerData)()
  local shown={}
  for _,id in ipairs(ids) do
    local def=T.MedalDB.instance:GetMedalDataById(id)
    if not def or def.template~='CharStoryUnlock' then self.storyMedalsPending[id]=nil
    elseif T.UI.MedalUtil.CheckIfMedalAchieved(id) then list:Add(def); shown[#shown+1]=id end
  end
  if list.Count==0 then return end
  T.UI.UINotification.MedalToast(list,0,5)
  for _,id in ipairs(shown) do self.storyMedalsPending[id]=nil; self.storyMedalsShown[id]=true end
end
function M:installStoryMedalHook()
  self.storyMedalsPending={}; self.storyMedalsShown={}
  local code,err=dtnext.trace_hook('Torappu.UI','MedalToastTrigger','HandleMessage',1,true,function(messages)
    local ok,failure=pcall(self.receiveStoryMedalToasts,self,messages)
    if not ok then self.storyMedalToastError=tostring(failure) end
  end,true)
  if code then self.hooks[#self.hooks+1]=code else self.storyMedalToastError=err end
end
function M:enable()
  if self.enabled then return end
  self.enabled=true; self.error=nil; self.phase='preparing'
  local ok,err=pcall(function()
    self:installHook('_SDKLoginImpl',false,function(self,controller,nextStep)
      if not self:route() then error('网络对象尚未就绪，请稍后重试',0) end
      if nextStep==nil then error('原生登录后续步骤缺失',0) end
      -- The native dispatcher has already deferred this beyond the caller's
      -- coroutine stack, retaining the managed Action until this call returns.
      -- The SDK continuation immediately plays a loading voice. Local identity
      -- can reach it before the lazy CharWordDB is initialized; initialize the
      -- official table rather than skipping native audio or the login state.
      local voices=CS.Torappu.CharWordDB.instance
      if not voices.inited and not CS.Torappu.DB.DBLoader.LoadTable(voices) then
        error('本地登录所需的语音数据表加载失败',0)
      end
      self.phase='local-identity'; self.loginStarted=true
      invoke(nextStep)
    end)
    self:installHook('_InvokeU8Auth',false,function(self,controller)
      if not self:route() then error('网络对象尚未就绪',0) end
      B.privateAccess(CS.Torappu.UI.Login.LoginViewController)
      if self.remote then
        local sdk=CS.U8.SDK.U8SDKInterface.Instance
        if sdk and localSdkHasCredentials(sdk) then error('检测到官服凭据，拒绝发送登录请求',0) end
      end
      self.loginStarted=true; self.phase='logging-in'
      controller:_UpdateSDKIdAndLogin('1','dtnext-local')
    end)
    self:installHook('_LoginServiceSuccess',true,function(self,_,response)
      if self.loginStarted then
        if B.number(B.get(response,'result'))==0 then self.phase='syncing'
        else self.error='本地服务拒绝登录'; self.phase='error' end
      end
    end)
    self:installHook('_SyncDataServiceSuccess',true,function(self,_,response)
      if self.loginStarted then
        if B.number(B.get(response,'result'))==0 then self.phase='synced'; self.synced=true
        else self.error='本地存档同步失败'; self.phase='error' end
      end
    end)
    self:installHook('InvokeLicense',false,function(self,_,callback)
      if not self.loginStarted or not self:route() then error('仅本地测试会话可以使用本地协议流程',0) end
      if callback==nil then error('原生本地协议回调缺失',0) end
      -- Local development has no official SDK session or agreement submission.
      -- Complete this game's local continuation without writing SDK consent.
      callback:NotifyRet(CS.Torappu.UI.Login.LoginNativeLicense.Failure.NONE)
      self.localLicense=true
    end,'LoginNativeLicense')
    self:route()
    local toastOk,toastError=pcall(self.installStoryMedalHook,self)
    if not toastOk then self.storyMedalToastError=tostring(toastError) end
  end)
  if not ok then
    self.enabled=false; self.error=tostring(err); self.phase='error'
    local cleaned,cleanupError=pcall(self.disable,self)
    if not cleaned then self.error=self.error..'; '..tostring(cleanupError) end
    error(self.error or err,0)
  end
end


-- Present a single UID to the native game after a successful loopback sync.
-- Do not create an SDK login, write cachedUid, or populate any credentials.
function M:releaseLocalIdentity()
  local lease=self.localIdentityLease
  if not lease then return end
  -- Do not undo a replacement SDK session or any official authentication.
  local status=lease.field:GetValue(lease.sdk)
  if not localSdkHasCredentials(lease.sdk) and lease.uidField:GetValue(status)==lease.uid then
    lease.uidField:SetValue(status,lease.original)
    lease.field:SetValue(lease.sdk,status)
  end
  self.localIdentityLease=nil
end
function M:refreshLocalIdentity()
  local net=self.owner
  local uid=net and B.get(net,'uid')
  local active=self.enabled and self.ready and self.loginStarted and self.synced and self.localLicense
    and self.phase=='synced'
    and type(self.endpoint)=='string' and self.endpoint:match('^http://127%.0%.0%.1:%d+$')
    and type(uid)=='string' and uid~=''
    and B.get(B.get(net,'networkConfig'),'gameServerUrl')==self.endpoint
  local sdk=active and CS.U8.SDK.U8SDKInterface.Instance
  local lease=self.localIdentityLease
  if lease then
    if sdk and sdk==lease.sdk and net==lease.net and uid==lease.uid and sdk.uid==uid
      and not localSdkHasCredentials(sdk) then return end
    self:releaseLocalIdentity()
  end
  if not sdk or (sdk.uid and sdk.uid~='') or localSdkHasCredentials(sdk) then return end
  local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),52)
  local typ=sdk:GetType()
  local field
  while typ do
    field=typ:GetField('m_authStatus',flags)
    if field then break end
    typ=typ.BaseType
  end
  if not field or not field.FieldType.IsValueType then error('native UID layout unavailable',0) end
  local uidField=field.FieldType:GetField('uid',flags)
  if not uidField or uidField.FieldType.FullName~='System.String' then error('native UID field unavailable',0) end
  local status=field:GetValue(sdk)
  local original=uidField:GetValue(status)
  if original and original~='' then return end
  uidField:SetValue(status,uid)
  field:SetValue(sdk,status)
  self.localIdentityLease={sdk=sdk,net=net,uid=uid,field=field,uidField=uidField,original=original}
  if sdk.uid~=uid or localSdkHasCredentials(sdk) then
    self:releaseLocalIdentity()
    error('native UID verification failed',0)
  end
end

function M:requestSaveSync(uid,endpoint)
  if not self.enabled or not self.ready or not self.synced or self.remote or self.endpoint~=endpoint
    or (DTNEXT_SERVER_SWITCH and DTNEXT_SERVER_SWITCH.pending) then return false end
  local net=self:network()
  if not net or net~=self.owner or B.get(net,'uid')~=uid
    or B.get(B.get(net,'networkConfig'),'gameServerUrl')~=endpoint then return false end
  -- 让游戏的请求队列接收并应用 playerDataDelta，避免控制台先消费增量。
  local sender=CS.Torappu.Lua.LuaSender
  local options=sender.Options()
  options.serviceCode='/account/syncStatus'
  options.body='{}'
  options.useInvisibleMask=true
  options.concurrentType=CS.Torappu.UI.UISender.ConcurrentType.ENQUEUE
  local id=sender.SendRequest(options)
  if not id or id=='' then error('游戏未接受同步请求',0) end
  return true
end

function M:update()
  if not self.enabled then return end
  self:guard(self.route)
  local identityOk,identityError=pcall(self.refreshLocalIdentity,self)
  self.localIdentityError=not identityOk and tostring(identityError) or nil
  local ok,err=pcall(self.drawStoryMedalToasts,self)
  if not ok then self.storyMedalsPending={}; self.storyMedalToastError=tostring(err) end
end
function M:checkRouteOwnership()
  if not self.applied then return true end
  local net,N=self:network()
  local map=B.get(net,'m_overrideNetworkConfigs')
  local priority=B.enum(N.NetworkConfigPriority.HIGHEST) or 5
  if not self.owner or net~=self.owner or not map or not map:ContainsKey(priority) or
    signature(map[priority])~=self.appliedSignature then
    error('本地服务路由已被其他来源改写，不能安全切换服务器',0)
  end
  return true
end
function M:checkCanDisable()
  if self.loginStarted then error('本地会话已开始；请正常退出客户端后切换服务，避免混用登录态',0) end
  self:checkRouteOwnership()
end
function M:disable()
  self:checkCanDisable()
  self.enabled=false; self.ready=false
  self:releaseLocalIdentity()
  self.storyMedalsPending=nil; self.storyMedalsShown=nil; self.storyMedalToastError=nil
  local errors={}
  for i=#self.hooks,1,-1 do
    local ok,result,err=pcall(dtnext.trace_unhook,self.hooks[i])
    if ok and result==true then table.remove(self.hooks,i) else errors[#errors+1]=tostring(err or result or '本地登录入口清理失败') end
  end
  if self.owner and self.applied then
    local ok,err=pcall(function()
      local _,N=self:network(); local map=self.owner.m_overrideNetworkConfigs
      local priority=B.enum(N.NetworkConfigPriority.HIGHEST) or 5
      if map:ContainsKey(priority) and signature(map[priority])==self.appliedSignature then
        self.owner:OverrideNetworkOptions(nil,N.NetworkConfigPriority.HIGHEST)
      end
    end)
    if not ok then errors[#errors+1]=tostring(err) else self.owner=nil; self.applied=nil; self.baseSignature=nil; self.appliedSignature=nil end
  end
  self.installed=#self.hooks>0 or self.applied==true
  if #errors>0 then self.error=table.concat(errors,'; '); error(self.error,0) end
  self.owner=nil; self.applied=nil; self.baseSignature=nil; self.appliedSignature=nil
  self.phase='disabled'
end
function M:state()
  return {enabled=self.enabled,installed=self.installed,ready=self.ready==true,phase=self.phase,
    endpoint=self.endpoint or 'http://127.0.0.1:8443',synced=self.synced==true,
    remote=self.remote==true,localIdentity=true,localLicense=self.localLicense==true,resourceRoutesChanged=self.applied==true and self.options.historyResources==true,error=self.error,
    localIdentityActive=self.localIdentityLease~=nil,localIdentityError=self.localIdentityError,
    storyMedalToastError=self.storyMedalToastError}
end
return M
