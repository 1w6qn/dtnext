-- Observe HTTP and the client's native TCP stack without changing network behavior.
local B=DTNEXT_BATTLE
local M={name='network-monitor',enabled=false,options={},hooks={},pending={},order={},intervalMs=250,lost=0}
function M:refreshAdapters()
  self.adapters={}; self.installErrors={}
  for _,name in ipairs(self.httpAdapters or {}) do self.adapters[#self.adapters+1]=name end
  for _,err in ipairs(self.httpInstallErrors or {}) do self.installErrors[#self.installErrors+1]=err end
  if self.tcpActive then self.adapters[#self.adapters+1]='TCP' end
  if self.tcpError then self.installErrors[#self.installErrors+1]='TCP: '..tostring(self.tcpError) end
  if self.hgsdkActive then self.adapters[#self.adapters+1]='HGSDK/QtNetwork' end
  if self.hgsdkError then self.installErrors[#self.installErrors+1]='HGSDK: '..tostring(self.hgsdkError) end
  self.installed=#self.hooks>0 or self.tcpTouched==true or self.hgsdkTouched==true
  local messages={}
  for _,err in ipairs(self.installErrors) do messages[#messages+1]=err end
  if self.storeError then messages[#messages+1]=self.storeError end
  self.error=#messages>0 and table.concat(messages,'; '):sub(1,1400) or nil
end
function M:tcpCommand(action)
  if type(dtnext.tcp_capture)~='function' then return nil,'需要更新桥 DLL 后使用 TCP 抓包，HTTP 采集继续可用' end
  local ok,result,err=pcall(dtnext.tcp_capture,action,B.json({
    capturePayloads=self.options.safeObservation==false and self.options.captureTcpPayloads==true,bodyLimitKb=self.options.bodyLimitKb or 16}))
  if not ok then return nil,tostring(result) end
  return result,err
end
function M:syncTcp()
  if self.options.captureTcp==false then
    if self.tcpTouched then
      local result,err=self:tcpCommand('stop')
      if not result then self.tcpError=tostring(err or 'TCP 停止失败，将保留清理记录'); self.cleanupPending=true; self:refreshAdapters(); return false end
      self.tcpState=result
    end
    self.tcpTouched=false; self.tcpActive=false; self.tcpError=nil
  else
    if type(dtnext.tcp_capture)=='function' then self.tcpTouched=true end
    local result,err=self:tcpCommand('start')
    if result and result.enabled~=false then
      self.tcpState=result; self.tcpActive=true; self.tcpError=nil
    else
      self.tcpActive=false; self.tcpError=tostring(err or 'TCP 采集未启用')
      if self.tcpTouched then
        local stopped,stopError=self:tcpCommand('stop')
        if stopped then self.tcpState=stopped; self.tcpTouched=false
        else self.cleanupPending=true; self.tcpError=self.tcpError..'; '..tostring(stopError or 'TCP 清理失败，将重试') end
      end
    end
  end
  self:refreshAdapters()
  return not self.cleanupPending
end
function M:hgsdkCommand(action)
  if type(dtnext.hgsdk_capture)~='function' then return nil,'需要更新桥 DLL 后使用 HGSDK 抓包' end
  local ok,result,err=pcall(dtnext.hgsdk_capture,action,B.json({captureBodies=self.options.safeObservation==false and self:wantsHttpBody(),bodyLimitKb=self:httpBodyLimitKb()}))
  if not ok then return nil,tostring(result) end
  return result,err
end
function M:syncHgsdk()
  if self.options.captureHgsdk==false then
    if self.hgsdkTouched then
      local result,err=self:hgsdkCommand('stop')
      if not result then self.hgsdkError=tostring(err or 'HGSDK 停止失败'); self.cleanupPending=true; self:refreshAdapters(); return false end
      self.hgsdkState=result
    end
    self.hgsdkTouched=false; self.hgsdkActive=false; self.hgsdkError=nil
  elseif type(dtnext.hgsdk_capture)=='function' then
    self.hgsdkTouched=true
    local result,err=self:hgsdkCommand('start'); self.hgsdkState=result
    self.hgsdkActive=result and result.installed==true or false
    self.hgsdkError=not self.hgsdkActive and not (result and result.waitingForModules) and tostring(err or (result and result.error) or 'HGSDK 采集入口不可用') or nil
  elseif self.options.captureHgsdk==true then self.hgsdkError='需要更新桥 DLL 后使用 HGSDK 抓包' end
  self:refreshAdapters(); return not self.cleanupPending
end
local function enumName(value)
  if value==nil then return '' end
  local ok,name=pcall(function() return value:ToString() end)
  return ok and name or tostring(value):match('^[%a_]+') or ''
end
local function dictionary(value)
  local result={}; if not value then return result end
  local iterator; local bytes,count=0,0
  pcall(function()
    iterator=value:GetEnumerator()
    while count<64 and iterator:MoveNext() do
      local pair=iterator.Current; local key=tostring(pair.Key); local raw=pair.Value
      local text=type(raw)=='string' and raw or B.get(raw,'Count',0)>0 and tostring(raw[0]) or ''
      count=count+1
      if #key<=256 and #text<=4096 and bytes+#key+#text<=8192 then result[key]=text; bytes=bytes+#key+#text end
    end
  end)
  if iterator then pcall(function() iterator:Dispose() end) end
  return result
end
function M:command(action,payload)
  if not dtnext.network then return nil,'需要更新桥 DLL 后使用网络监控' end
  local result,err=dtnext.network(action,B.json(payload or {}))
  self.storeError=not result and tostring(err or '网络记录失败') or nil
  if result and (action=='list' or action=='status') then
    if self.tcpTouched then
      local state,tcpError=self:tcpCommand('status')
      if state then
        self.tcpState=state
        if state.enabled==false or state.installed==false then
          self.tcpActive=false; self.tcpError='TCP 采集入口已停止，请重新启用网络插件'
        end
      elseif tcpError then self.tcpError=tostring(tcpError) end
    end
  end
  self:refreshAdapters()
  if result and (action=='list' or action=='status') then
    result.adapters=self.adapters or {}; result.observationErrors=self.lost
    if result.hgsdkCapture then self.hgsdkState=result.hgsdkCapture; self.hgsdkActive=result.hgsdkCapture.installed==true and result.hgsdkCapture.enabled==true; self:refreshAdapters() end
    result.installErrors=self.installErrors or {}; result.tcpCapture=self.tcpState; result.hgsdkCapture=self.hgsdkState
  end
  return result,err
end
function M:wantsHttpBody()
  return self.options.safeObservation~=false or self.options.captureBodies==true or self.options.fullHttpBodies==true
end
function M:httpBodyLimitKb()
  if self.options.safeObservation~=false then return 16 end
  return self.options.fullHttpBodies==true and 4096 or self.options.bodyLimitKb or 16
end
function M:body(record,bytes)
  local length=B.number(B.get(bytes,'Length')) or 0
  record.bodyBytesKnown=bytes~=nil
  record.bodyBytes=length
  if not self:wantsHttpBody() or length==0 then return end
  if length>self:httpBodyLimitKb()*1024 then record.bodyTruncated=true; return end
  local ok,text=pcall(function() return CS.System.Text.Encoding.UTF8:GetString(bytes) end)
  if ok and type(text)=='string' then record.body=text else record.bodyTruncated=true end
end
function M:write(action,payload)
  local result,err=self:command(action,payload)
  if not result then error(err or '网络记录失败',0) end
  return result
end
function M:request(request,kind,at)
  if not request or self.pending[request] then return end
  local url,method
  if kind=='besthttp' then
    local uri=B.get(request,'Uri') or B.get(request,'CurrentUri')
    url=B.get(uri,'AbsoluteUri'); method=enumName(B.get(request,'MethodType'))
  else
    url=B.get(request,'url'); method=B.get(request,'method','GET')
  end
  if type(url)~='string' or url=='' then self.lost=self.lost+1; return end
  method=method~='' and method:upper() or 'POST'
  local bodyAllowed=true
  local safe=self.options.safeObservation~=false
  if safe then
    local permit=dtnext.network('safe-allow',B.json({url=url,method=method}))
    if not permit or not permit.allowed then return end
    url=permit.url; bodyAllowed=permit.bodyAllowed==true
  end
  local headers,bytes={}
  if kind=='besthttp' then
    if not safe then headers=dictionary(B.get(request,'Headers')) end
    if bodyAllowed and self:wantsHttpBody() then bytes=B.get(request,'RawData') end
  elseif bodyAllowed and self:wantsHttpBody() then
    local upload=B.get(request,'uploadHandler'); bytes=B.get(upload,'data')
  end
  DTNEXT_NETWORK_SEQUENCE=(DTNEXT_NETWORK_SEQUENCE or 0)+1
  local id=tostring(at or 0)..'-'..tostring(DTNEXT_NETWORK_SEQUENCE)
  local record={id=id,url=url,method=method,headers=headers,atMs=at,transport=kind}
  if bodyAllowed then self:body(record,bytes) else record.bodyBytesKnown=false end
  local accepted=self:write('request',record)
  if accepted.accepted==false then return end
  local item={id=id,request=request,kind=kind,started=B.clock(),bodyAllowed=bodyAllowed,safe=safe}
  self.pending[request]=item; self.order[#self.order+1]=item
  while #self.order>(self.options.capacity or 200) do
    local evicted=table.remove(self.order,1)
    if self.pending[evicted.request]==evicted then self.pending[evicted.request]=nil end
  end
end
function M:finish(request,at)
  local item=self.pending[request]; if not item then return end
  if item.safe then
    local state=dtnext.network('safe-active','{}')
    if not state or not state.active then self.pending[request]=nil; return end
  end
  local record={id=item.id,atMs=at}
  if item.kind=='besthttp' then
    local state=enumName(B.get(request,'State'))
    if state~='Finished' and state~='Error' and state~='Aborted' and state~='ConnectionTimedOut' and state~='TimedOut' then return end
    local response=B.get(request,'Response')
    record.status=B.number(B.get(response,'StatusCode'))
    if not item.safe then record.headers=dictionary(B.get(response,'Headers')) end
    if item.bodyAllowed then self:body(record,B.get(response,'Data')) else record.bodyBytesKnown=false end
    if state~='Finished' or B.get(request,'Exception') or not response then record.error='transport_error' end
  else
    local done=B.get(request,'isDone')
    if done==false then return end
    record.timing='observed-poll'
    if done==nil then
      record.error='response_unavailable'
      self:write('response',record); self.pending[request]=nil; return
    end
    record.status=B.number(B.get(request,'responseCode'))
    if not item.safe then
      local ok,headers=pcall(function() return request:GetResponseHeaders() end)
      record.headers=ok and dictionary(headers) or {}
    end
    local handler=B.get(request,'downloadHandler'); local length=B.number(B.get(request,'downloadedBytes')) or 0
    record.bodyBytes=length
    record.bodyBytesKnown=true
    if item.bodyAllowed and self:wantsHttpBody() then
      if length>self:httpBodyLimitKb()*1024 then record.bodyTruncated=true
      else self:body(record,B.get(handler,'data'));record.bodyBytes=math.max(length,record.bodyBytes or 0);record.bodyBytesKnown=true end
    end
    if B.get(request,'error') then record.error='transport_error' end
  end
  self:write('response',record); self.pending[request]=nil
end
function M:install()
  self.httpAdapters={}; self.httpInstallErrors={}
  local function hook(namespace,class,method,argc,callback)
    local code,err=dtnext.trace_hook(namespace,class,method,argc,true,function(...)
      if not self.enabled then return end
      local ok=pcall(callback,...)
      if not ok then self.lost=self.lost+1 end
    end,true)
    if not code then error(err or ('无法挂接 '..class..'.'..method),0) end
    self.hooks[#self.hooks+1]=code
  end
  local function adapter(name,install)
    local count=#self.hooks
    local ok,err=pcall(install)
    if ok then self.httpAdapters[#self.httpAdapters+1]=name
    else
      for i=#self.hooks,count+1,-1 do
        local removed,result,removeError=pcall(dtnext.trace_unhook,self.hooks[i])
        if removed and result~=nil then table.remove(self.hooks,i)
        else err=tostring(err)..'; '..tostring(removeError or result or 'HTTP 清理失败'); self.cleanupPending=true end
      end
      self.httpInstallErrors[#self.httpInstallErrors+1]=name..': '..tostring(err)
    end
  end
  adapter('BestHTTP',function()
    B.privateAccess(CS.BestHTTP.HTTPRequest); B.privateAccess(CS.BestHTTP.HTTPResponse)
    hook('BestHTTP','HTTPManager','SendRequest',1,function(request,_,_,_,at) self:request(request,'besthttp',at) end)
    hook('BestHTTP','HTTPRequest','CallCallback',0,function(request,_,_,_,at) self:finish(request,at) end)
  end)
  adapter('UnityWebRequest',function()
    hook('UnityEngine.Networking','UnityWebRequest','SendWebRequest',0,function(request,_,_,_,at) self:request(request,'unity',at) end)
  end)
  self:syncTcp()
  self:syncHgsdk()
  if #self.adapters==0 then error(table.concat(self.installErrors,'; '),0) end
end
function M:configure(options)
  local wasEnabled=self.enabled and (self.options.safeObservation~=false)~=(options.safeObservation~=false)
  if wasEnabled then self:disable() end
  self.options=options
  if wasEnabled then self:enable(); return end
  if self.cleanupPending then self:disable() end
  if self.enabled then
    local clean=self:syncTcp()
    local sdkClean=self:syncHgsdk(); clean=clean and sdkClean
    self:startStore()
    if not clean then error(self.error or 'TCP 清理尚未完成',0) end
  end
end
function M:officialObservationReady()
  if self.options.safeObservation==false or #self.adapters==0 or not DTNEXT_MANAGER then return false end
  local ok,localService,remote=pcall(function()
    return DTNEXT_MANAGER:Get('local-service'), CS.System.Environment.GetEnvironmentVariable('DTNEXT_REMOTE_SERVER_ORIGIN_V1')
  end)
  return ok and type(localService)=='table' and localService.enabled==false and (remote==nil or remote=='')
end
function M:refreshSafePolicy(force)
  local safe=self.options.safeObservation~=false
  local ready=safe and self:officialObservationReady()
  if force or ready~=self.safeProducerReady then
    self:write('safe-policy',{enabled=safe,ready=ready,adapters=B.array(self.adapters)})
    self.safeProducerReady=ready
  end
end
function M:startStore()
  local safe=self.options.safeObservation~=false
  self:refreshSafePolicy(true)
  return self:write('start',{captureBodies=not safe and self.options.captureBodies==true,fullHttpBodies=not safe and self.options.fullHttpBodies==true,capacity=self.options.capacity or 200,
    captureTcp=self.options.captureTcp~=false,captureTcpPayloads=not safe and self.options.captureTcpPayloads==true,
    bodyLimitKb=self.options.bodyLimitKb or 16,adapters=B.array(self.adapters)})
end
function M:enable()
  if self.cleanupPending then self:disable() end
  if self.enabled then return end
  if not dtnext.network then error('需要更新桥 DLL 后使用网络监控',0) end
  self.error=nil; self.storeError=nil; self.lost=0
  local ok,err=pcall(function()
    self:write('safe-policy',{enabled=self.options.safeObservation~=false,ready=false})
    self:install(); self:startStore(); self.enabled=true
  end)
  if not ok then
    local cleaned,cleanupError=pcall(self.disable,self)
    error(tostring(err)..(not cleaned and ('; '..tostring(cleanupError)) or ''),0)
  end
end
function M:disable()
  self.enabled=false
  if dtnext.network and self.options.safeObservation~=false then pcall(self.write,self,'safe-policy',{enabled=true,ready=false}) end
  local failures={}
  if self.hgsdkTouched then
    local result,err=self:hgsdkCommand('stop')
    if result then self.hgsdkState=result; self.hgsdkTouched=false; self.hgsdkActive=false; self.hgsdkError=nil
    else self.hgsdkError=tostring(err or 'HGSDK 停止失败，将重试'); failures[#failures+1]=self.hgsdkError end
  end
  if self.tcpTouched then
    local result,err=self:tcpCommand('stop')
    if result then self.tcpState=result; self.tcpTouched=false; self.tcpActive=false; self.tcpError=nil
    else self.tcpError=tostring(err or 'TCP 停止失败，将重试'); failures[#failures+1]=self.tcpError end
  end
  for i=#self.hooks,1,-1 do
    local ok,result,err=pcall(dtnext.trace_unhook,self.hooks[i])
    if ok and result~=nil then table.remove(self.hooks,i)
    else failures[#failures+1]=tostring(err or result or 'HTTP 钩子清理失败，将重试') end
  end
  if dtnext.network then
    local ok,result,err=pcall(self.command,self,'stop')
    if not ok or not result then failures[#failures+1]=tostring(err or result or '网络仓库停止失败') end
  end
  self.cleanupPending=#failures>0
  if self.cleanupPending then
    self.installed=true; self.error='网络采集尚未完全停止：'..table.concat(failures,'; '); error(self.error,0)
  end
  self.hooks={}; self.pending={}; self.order={}; self.httpAdapters={}; self.httpInstallErrors={}
  self.tcpActive=false; self.tcpTouched=false; self.tcpError=nil; self.storeError=nil; self:refreshAdapters()
  if dtnext.network then self:write('safe-policy',{enabled=false,ready=false}) end
end
function M:update()
  if not self.enabled then return end
  if self.options.safeObservation~=false then self:refreshSafePolicy(false) end
  local retained={}; local now=B.clock()
  for _,item in ipairs(self.order) do
    if self.pending[item.request]==item then
      if item.kind=='unity' then
        local ok=pcall(self.finish,self,item.request)
        if not ok then self.lost=self.lost+1 end
      end
      if now-item.started>=60 then self.pending[item.request]=nil end
      if self.pending[item.request]==item then retained[#retained+1]=item end
    end
  end
  self.order=retained
  if self.options.captureHgsdk~=false and type(dtnext.hgsdk_capture)=='function' and now >= (self.nextHgsdk or 0) then
    self.nextHgsdk=now+2; local active=self.hgsdkActive; self:syncHgsdk(); if active~=self.hgsdkActive then self:startStore() end
  end
  self:command('status')
end
return M
