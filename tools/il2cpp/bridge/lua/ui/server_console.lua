local Context=assert(DTNEXT_CONTEXT)
-- Native UGUI console. Server capability gates this diagnostic UI only.
-- Local diagnostics plus explicitly authorized, scoped gold edits. No arbitrary eval.
function DTNEXT_UI_SERVER_CONSOLE(M,U,C,pages)
  local B=assert(DTNEXT_BATTLE)
  local origin,request,ready,nextProbe=nil,nil,false,0
  local output,history={},{}
  local historyAt=0
  local grant,editRequest,proposal,enteringCode=nil,nil,nil,false
  local startEdit,pollEdit
  local function route()
    local service=Context.plugin('local-service')
    local switching=DTNEXT_SERVER_SWITCH
    if not service or not service.enabled or not service.ready or not service.synced or
      (switching and switching.pending) then return nil end
    local endpoint=service.endpoint
    local port=type(endpoint)=='string' and endpoint:match('^http://127%.0%.0%.1:(%d+)$')
    if not port or #port>5 or tonumber(port)<1024 or tonumber(port)>65535 then return nil end
    local net=service:network()
    if not net or net~=service.owner or B.get(B.get(net,'networkConfig'),'gameServerUrl')~=endpoint then return nil end
    return endpoint
  end

  local function dispose(abort)
    local previous=request
    request=nil
    if not previous then return end
    if abort then pcall(function() previous:Abort() end) end
    pcall(function() previous:Dispose() end)
  end

  local function clearWrite()
    if editRequest then
      pcall(function() editRequest:Abort(); editRequest:Dispose() end)
    end
    grant,editRequest,proposal,enteringCode=nil,nil,nil,false
    if M.consoleInput then pcall(function()
      M.consoleInput.text=''
      M.consoleInput.contentType=CS.UnityEngine.UI.InputField.ContentType.Standard
    end) end
  end
  local function forget()
    clearWrite()
    output,history={},{}
    historyAt=0
    if M.consoleInput then pcall(function() M.consoleInput.text='' end) end
  end

  function M:ClearServerConsoleProbe()
    dispose(true)
    origin=nil; ready=false; nextProbe=0
    forget()
  end

  local function poll()
    if not M.visible then return false end
    local ok,current=pcall(route)
    if not ok then current=nil end
    if current~=origin then
      M:ClearServerConsoleProbe()
      origin=current
    end
    if not origin then return false end
    if request then
      local readable,done=pcall(function() return request.isDone end)
      if not readable or done then
        local checked,supported=pcall(function()
          return request.responseCode==204 and request:GetResponseHeader('X-DTNext-Lua-Console')=='1'
        end)
        dispose(not readable)
        ready=checked and supported==true
        if not ready then forget() end
      end
    end
    if not request and U.clock()>=nextProbe then
      local sent=pcall(function()
        request=CS.UnityEngine.Networking.UnityWebRequest.Head(origin..'/dtnext/client-lua-console/v1')
        request.timeout=3
        request.redirectLimit=0
        request:SendWebRequest()
      end)
      if not sent then ready=false; dispose(true); forget() end
      nextProbe=U.clock()+8
    end
    return ready
  end

  local function write(value)
    local count=0
    for line in tostring(value or ''):gmatch('[^\r\n]+') do
      output[#output+1]=C.compact(line,132)
      if #output>64 then table.remove(output,1) end
      count=count+1
      if count>=24 then break end
    end
  end

  local function playerUid()
    local service=Context.plugin('local-service')
    local net=service and service:network()
    local uid=net and B.get(net,'uid')
    if type(uid)=='string' and #uid<=64 and uid:match('^[A-Za-z0-9_.%-]+$') then return uid end
  end

  startEdit=function(number,expected)
    if editRequest then write('已有请求正在处理'); return end
    if not grant or grant.uid~=playerUid() or grant.origin~=origin then
      clearWrite(); write('请先使用 authorize 输入该 UID 的授权码'); return
    end
    local ok=pcall(function()
      local N=CS.UnityEngine.Networking
      local url='http://127.0.0.1:'..grant.port..'/admin/v1/players/'..grant.uid..'/lua-console-gold'
      local body=expected~=nil and string.format('{"gold":%d,"expected":%d}',number,expected)
        or string.format('{"gold":%d}',number)
      editRequest=N.UnityWebRequest(url,'POST')
      editRequest.uploadHandler=N.UploadHandlerRaw(CS.System.Text.Encoding.UTF8:GetBytes(body))
      editRequest.downloadHandler=N.DownloadHandlerBuffer()
      editRequest.timeout=5
      editRequest.redirectLimit=0
      editRequest:SetRequestHeader('Content-Type','application/json')
      editRequest:SetRequestHeader('Authorization','Bearer '..grant.token)
      editRequest:SendWebRequest()
    end)
    if not ok then clearWrite(); write('无法发送请求；请从管理台核实后重试') end
  end

  pollEdit=function()
    if not grant then return end
    if not poll() or grant and (grant.uid~=playerUid() or grant.origin~=origin) then
      clearWrite(); return
    end
    if not editRequest then return end
    local readable,done=pcall(function() return editRequest.isDone end)
    if readable and not done then return end
    local req=editRequest
    editRequest=nil
    local ok,data,status=pcall(function()
      local code=req.responseCode
      local body=req.downloadHandler.text
      if code~=200 or type(body)~='string' or #body>8192 then return nil,code end
      local response=dtnext.json_decode(body)
      return response and response.ok and response.data or nil,code
    end)
    pcall(function() req:Dispose() end)
    if not ok or not data or data.uid~=grant.uid then
      local msg=status==409 and '余额已变化，请重新授权并预览' or
        status==401 and '授权码无效、已使用或已过期' or '未收到有效回执，请先从管理台核实余额'
      clearWrite(); write(msg); return
    end
    if data.applied==true then
      local sent,requested=pcall(function() return Context.plugin('local-service'):requestSaveSync(data.uid,origin) end)
      write(string.format('UID %s 已保存：%d → %d 龙门币。%s',data.uid,data.before,data.after,
        sent and requested and '游戏已发起同步。' or '将在下次游戏数据同步时刷新。'))
      clearWrite()
    elseif type(data.before)=='number' and type(data.after)=='number' then
      proposal={before=data.before,after=data.after}
      write(string.format('预览 UID %s：%d → %d 龙门币。输入 confirm 提交，cancel 取消。',data.uid,data.before,data.after))
    else clearWrite(); write('无法验证返回的预览') end
  end

  local function pluginState(plugin)
    return plugin.error and '异常（详见游戏日志）' or (plugin.enabled and '已启用' or '已停用')
  end
  local commands={
    {'help','列出命令',function() end},
    {'status','当前服务和诊断台版本',function() return 'Lua 控制台 v1 · 已由本机服务器启用\n'..origin end},
    {'scene','当前游戏场景',function()
      return CS.UnityEngine.SceneManagement.SceneManager.GetActiveScene().name
    end},
    {'plugins','列出已登记的插件状态',function(_,snapshot)
      local lines={}
      for _,plugin in ipairs(snapshot and snapshot.plugins or {}) do
        lines[#lines+1]=plugin.id..' · '..pluginState(plugin)
      end
      return #lines==0 and '暂无插件' or table.concat(lines,'\n')
    end},
    {'plugin','查看单个插件：plugin <ID>',function(id,snapshot)
      for _,plugin in ipairs(snapshot and snapshot.plugins or {}) do
        if plugin.id==id then return plugin.id..' · '..pluginState(plugin) end
      end
      return '找不到该插件 ID'
    end},
    {'panel','查看本地插件面板：panel <ID>',function(id,_,manager)
      local panel=manager and manager:LocalPanel(id)
      if not panel then return '该插件没有已加载的本地面板' end
      return tostring(panel.title)..'\n'..table.concat(panel.lines or {},'\n')
    end},
    {'clear','清空控制台输出',function() output={} end},
    {'authorize','输入管理员发放的一次性授权码',function() end},
    {'gold','预览龙门币：gold <余额>',function() end},
    {'confirm','确认最近的余额预览',function() end},
    {'cancel','取消授权及预览',function() end},
  }
  local function run()
    if not M.consoleInput or M.selected~='server-console' or not poll() then return end
    local line=M.consoleInput.text
    if type(line)~='string' or #line>384 then return end
    if enteringCode then
      clearWrite()
      local gamePort,adminPort,token=line:match('^(%d+)%.(%d+)%.([a-f0-9]+)$')
      local uid=playerUid()
      local boundPort=origin and origin:match(':(%d+)$')
      if not gamePort or gamePort~=boundPort or #token~=32 or #adminPort>5
        or tonumber(adminPort)<1 or tonumber(adminPort)>65535 or not uid then
        write('授权码格式无效，或与当前私服不匹配')
      else
        grant={port=tonumber(adminPort),token=token,uid=uid,origin=origin}
        write('已录入授权码。输入 gold <余额> 由服务器验证并预览。')
      end
      M.dirty=true; M.nextRefresh=0
      return
    end
    -- Never echo a pasted bare grant or an authorization argument.
    if line:find('%d+%.%d+%.[a-f0-9]+') or line:match('^%s*authorize%s+%S') then
      M.consoleInput.text=''; write('请输入 authorize，再在密码模式输入授权码')
      M.dirty=true; return
    end
    line=line:match('^%s*(.-)%s*$')
    if not line or line=='' then return end
    M.consoleInput.text=''
    if history[#history]~=line then history[#history+1]=line end
    if #history>20 then table.remove(history,1) end
    historyAt=#history+1
    write('> '..line)
    local name,argument=line:match('^([a-z]+)%s+([a-z0-9%-]+)$')
    if not name then name,argument=line:match('^([a-z]+)$'),'' end
    if name=='authorize' and argument=='' then
      if editRequest then write('已有请求正在处理'); M.dirty=true; return end
      clearWrite(); enteringCode=true
      M.consoleInput.contentType=CS.UnityEngine.UI.InputField.ContentType.Password
      write('请粘贴一次性授权码并点击执行。')
      M.dirty=true; return
    elseif name=='gold' then
      local amount=tonumber(argument)
      if not argument:match('^%d+$') or not amount or amount>999999999 then
        write('余额必须为 0 到 999999999 的整数')
      elseif not editRequest then proposal=nil; startEdit(amount,nil)
      else write('已有请求正在处理') end
      M.dirty=true; return
    elseif name=='confirm' and argument=='' then
      if editRequest then write('已有请求正在处理')
      elseif proposal then local p=proposal; proposal=nil; startEdit(p.after,p.before)
      else write('请先预览余额变更') end
      M.dirty=true; return
    elseif name=='cancel' and argument=='' then
      if editRequest then write('请求处理中；请等待回执')
      else clearWrite(); write('已清除授权和预览') end
      M.dirty=true; return
    end
    local accepted=false
    for _,entry in ipairs(commands) do
      if entry[1]==name and ((name=='plugin' or name=='panel')==(argument~='')) then
        accepted=true
        if name=='help' then
          for _,row in ipairs(commands) do write(row[1]..' · '..row[2]) end
        else
          local ok,result=pcall(function()
            local manager=C.manager()
            return entry[3](argument,manager and manager:Snapshot(),manager)
          end)
          if not ok then write('命令执行失败，请检查插件是否就绪')
          elseif result~=nil then write(result) end
        end
        break
      end
    end
    if not accepted then write('无效命令或参数。输入 help 查看用法。') end
    M.dirty=true; M.nextRefresh=0
  end
  local function previous()
    if enteringCode or not poll() or #history==0 then return end
    historyAt=historyAt<=1 and #history or historyAt-1
    M.consoleInput.text=history[historyAt]
  end

  pages:register('server-console',{
    name='Lua 控制台',
    full=true,available=poll,description='当前服务器支持原生插件诊断。输入 help 查看命令。',
    fields={'consoleOutput','consoleInputBg','consoleInput','consoleRun','consoleHistory'},
    build=function(X,CW,W,A)
      M.consoleOutput=U.label('ServerConsoleOutput',X,208,CW,264,15,'text',A.UpperLeft)
      M.consoleOutput.supportRichText=false
      M.consoleOutput.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      local width=CW-216
      local image,rect=U.make_image('ServerConsoleInput',M.panel.transform,0,1,X,-495,width,38,U.tint('terminal'))
      image.raycastTarget=true
      M.consoleInputBg=image
      local inputField=CS.UnityEngine.UI.InputField
      local field=image.gameObject:AddComponent(typeof(inputField))
      local label=U.make_text('ServerConsoleInputText',image.gameObject.transform,0,1,10,0,width-20,38,15,U.tint('text'),A.MiddleLeft)
      label.supportRichText=false
      field.textComponent=label; field.targetGraphic=image
      field.characterLimit=128; field.lineType=inputField.LineType.SingleLine
      M.consoleInput=field
      M.controls[#M.controls+1]={go=image.gameObject,rect=rect,callback=function() field:ActivateInputField() end}
      M.consoleRun=U.button('ServerConsoleRun',X+width+8,495,98,38,'执行',run,{style='primary'})
      M.consoleHistory=U.button('ServerConsoleHistory',X+width+114,495,102,38,'上一条',previous)
    end,
    paint=function(show)
      local was=M.consoleOutput.gameObject.activeSelf
      U.active(M.consoleOutput.gameObject,show)
      U.active(M.consoleInputBg.gameObject,show)
      U.active(M.consoleRun.go,show)
      U.active(M.consoleHistory.go,show and #history>0)
      if was and not show and M.consoleInput then pcall(function() M.consoleInput:DeactivateInputField() end) end
      if show then
        pollEdit()
        U.active(M.consoleHistory.go,not enteringCode and #history>0)
        local lines={}
        for i=math.max(1,#output-11),#output do lines[#lines+1]=output[i] end
        U.text(M.consoleOutput,#lines>0 and table.concat(lines,'\n') or 'Lua 控制台已就绪。输入 help 查看命令。')
      end
    end,
  })
end
