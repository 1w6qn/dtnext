-- Native UGUI console. Server capability gates this diagnostic UI only.
-- Commands are local, explicit and read-only; no eval, arbitrary calls or remote commands.
function DTNEXT_UI_SERVER_CONSOLE(M,U,C,pages)
  local B=assert(DTNEXT_BATTLE)
  local origin,request,ready,nextProbe=nil,nil,false,0
  local output,history={},{}
  local historyAt=0
  local function route()
    local service=DTNEXT_PLUGINS and DTNEXT_PLUGINS['local-service']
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

  local function forget()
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
  }
  local function run()
    if not M.consoleInput or M.selected~='server-console' or not poll() then return end
    local line=M.consoleInput.text
    if type(line)~='string' or #line>384 then return end
    line=line:match('^%s*(.-)%s*$')
    if not line or line=='' then return end
    M.consoleInput.text=''
    if history[#history]~=line then history[#history+1]=line end
    if #history>20 then table.remove(history,1) end
    historyAt=#history+1
    write('> '..line)
    local name,argument=line:match('^([a-z]+)%s+([a-z0-9%-]+)$')
    if not name then name,argument=line:match('^([a-z]+)$'),'' end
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
    if not poll() or #history==0 then return end
    historyAt=historyAt<=1 and #history or historyAt-1
    M.consoleInput.text=history[historyAt]
  end

  pages:register('server-console',{
    name='Lua 控制台',watermark='CONSOLE',section='OPERATIONS  ·  Lua 控制台',
    full=true,available=poll,description='当前服务器支持原生插件诊断。输入 help 查看命令。',
    fields={'consoleOutput','consoleInputBg','consoleRun','consoleHistory'},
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
        local lines={}
        for i=math.max(1,#output-11),#output do lines[#lines+1]=output[i] end
        U.text(M.consoleOutput,#lines>0 and table.concat(lines,'\n') or 'Lua 控制台已就绪。输入 help 查看命令。')
      end
    end,
  })
end
