local Context=assert(DTNEXT_CONTEXT)
function DTNEXT_UI_MAA(M,U,C,pages)
  local box,make_image,make_text,label,button,tint,clock,text,active,restyle,alive,make_go,place=U.box,U.make_image,U.make_text,U.label,U.button,U.tint,U.clock,U.text,U.active,U.restyle,U.alive,U.make_go,U.place
  local manager,compact,hotkeyAPI,discard=C.manager,C.compact,C.hotkeyAPI,C.discard
  local function maaAllowed(key,cache)
    if key=='module' then return true end
    if cache.enabled~=true then return false,'请先启用 MAA 作业模块' end
    local running,paused=cache.status=='running',cache.status=='paused'
    local executing=running or paused
    if key=='maaImport' or key=='maaFile' or key=='maaClear' or key=='maaCode' then
      if executing then return false,'请先停止执行，再导入或清除作业' end
      if cache.busy then return false,'作业模块正忙，请稍后重试' end
      if key=='maaClear' and not cache.loaded then return false,'尚未导入作业' end
    elseif key=='maaSearchStart' then
      if executing or cache.busy then return false,'请先结束当前作业操作' end
    elseif key=='maaStart' or key=='maaAutoStart' then
      if executing then return false,'已有作业在执行，请先停止' end
      if cache.busy then return false,'作业模块正忙，暂不能开始' end
      if not cache.loaded then return false,'请先导入并核对作业' end
      if cache.canStart==false then return false,cache.message or '当前战斗尚不满足开始条件' end
      if cache.status~='ready' and cache.status~='stopped' and cache.status~='completed' then return false,'当前作业状态不可开始，请检查错误或重新导入' end
    elseif key=='pause' then
      if not executing then return false,'当前没有正在执行或暂停的作业' end
    elseif key=='maaStop' then
      if not executing and not cache.searching then return false,'当前没有正在执行的作业' end
    else return false,'未知作业操作' end
    return true
  end
  function M:RefreshMaa()
    if not M.visible or M.selected~='maa' or clock()<M.nextMaa then return end
    M.nextMaa=clock()+1
    local plugin=Context.plugin('maa')
    if not plugin or type(plugin.view)~='function' then M.maaCache=nil; M.maaFeedback=nil; M.maaError='等待 MAA 作业插件加载'; return end
    local ok,result,err=pcall(plugin.view,plugin)
    if not ok or type(result)~='table' then
      M.maaCache=nil; M.maaFeedback=nil; M.maaError=tostring(not ok and result or err or '无法读取作业状态'); return
    end
    local old=M.maaCache
    if old and (old.status~=result.status or old.index~=result.index or old.loaded~=result.loaded
      or old.phase~=result.phase or old.campaignPhase~=result.campaignPhase or old.runIndex~=result.runIndex
      or old.completedRuns~=result.completedRuns or old.message~=result.message or old.error~=result.error) then M.maaFeedback=nil end
    M.maaCache=result; M.maaError=nil
  end
  function M:MaaAction(key)
    if not M.visible or M.selected~='maa' or M.maaSection~='copilot' then return end
    local cache=M.maaCache or {}
    local allowed,reason=maaAllowed(key,cache)
    if not allowed then M.maaFeedback=reason
    elseif key=='maaCode' then M:OpenMaaImport()
    else
      local mgr=manager()
      if not mgr then M.maaFeedback='等待插件管理器加载'
      else
        local ok,result,err
        if key=='module' then
          local read,cfg=pcall(function() return mgr:Get('maa') end)
          if not read then M.maaFeedback=tostring(cfg)
          elseif type(cfg)~='table' then M.maaFeedback='无法读取 MAA 配置'
          else ok,result,err=pcall(mgr.SetOption,mgr,'maa','copilotEnabled',cfg.copilotEnabled~=true) end
        else
          local action=key=='pause' and (cache.status=='paused' and 'maaResume' or 'maaPause') or key
          if type(mgr.Action)~='function' then M.maaFeedback='等待作业操作加载'
          else ok,result,err=pcall(mgr.Action,mgr,'maa',action) end
        end
        if ok~=nil then
          if not ok then M.maaFeedback=tostring(result)
          elseif result==false or result==nil then M.maaFeedback=tostring(err or '作业操作失败')
          else M.maaFeedback=tostring(err or mgr.message or '作业操作完成') end
        end
      end
    end
    M.nextMaa=0; M.dirty=true; M.nextRefresh=0
  end
  function M:PaintMaa(show,cfg)
    for _,target in ipairs({M.maaSummaryText,M.maaTitleText,M.maaLeftText,M.maaRightText,M.maaNotesText}) do active(target.gameObject,show) end
    active(M.maaDetailBox.gameObject,show)
    local cache=M.maaCache or {}
    active(M.maaCodeButton.go,show)
    restyle(M.maaCodeButton,maaAllowed('maaCode',cache) and 'normal' or 'off')
    for _,b in ipairs(M.maaButtons) do
      active(b.go,show)
      local allowed=maaAllowed(b.action,cache)
      restyle(b,allowed and ((b.action=='maaStart' or b.action=='maaAutoStart' or b.action=='maaSearchStart') and 'primary' or 'normal') or 'off')
      if b.action=='module' then
        local configured=cache.enabled==true
        if type(cfg and cfg.copilotEnabled)=='boolean' then configured=cfg.copilotEnabled end
        text(b.label,configured and '停用作业模块' or '启用作业模块')
      elseif b.action=='pause' then text(b.label,cache.status=='paused' and '继续执行' or '暂停执行') end
    end
    if not show then return end
    local names={searching='在线找作业',empty='尚未导入',ready='就绪',running='执行中',paused='已暂停',completed='已完成',stopped='已停止',error='执行异常'}
    local index=math.max(0,math.floor(tonumber(cache.index) or 0))
    local total=math.max(0,math.floor(tonumber(cache.total) or 0))
    -- The runner's cursor may point one step beyond the final action.
    index=math.min(index,total)
    local phases={navigate='选关',formation='编队',start='开战',battle='战斗',await_result='等待结算',settle='结算',loading='加载'}
    local currentPhase=cache.campaign and cache.campaignPhase or cache.phase
    local phase=compact(phases[currentPhase] or currentPhase or '',48):gsub('<','‹'):gsub('>','›')
    local progress=string.format('  ·  %d / %d',index,total)
    if cache.campaign then
      local runIndex=math.max(0,math.floor(tonumber(cache.runIndex) or 0))
      local runCount=math.max(0,math.floor(tonumber(cache.runCount) or 0))
      local completed=math.max(0,math.floor(tonumber(cache.completedRuns) or 0))
      progress=string.format('  ·  第 %d / %d 次 · 已完成 %d 次',runIndex,runCount,completed)..progress
    end
    text(M.detailStatus,(names[cache.status] or '等待作业插件')..progress..(phase~='' and '  ·  '..phase or ''))
    text(M.maaSummaryText,compact(M.maaFeedback or M.maaError or cache.error or cache.message or
      (cache.loaded and '可执行当前战斗，或按设置自动选关与编队' or '粘贴分享码、JSON，或到关卡预览页在线找作业'),150))
    local title=cache.loaded and ((cache.title and cache.title~='' and cache.title or 'MAA 作业')..'  ·  关卡 '..tostring(cache.stageName or '—')) or '尚未导入 MAA 作业'
    text(M.maaTitleText,compact(title,100))
    local left,right={},{}
    local rows=type(cache.rows)=='table' and cache.rows or {}
    for i=1,math.min(8,#rows) do
      local column=i<=4 and left or right
      column[#column+1]=compact(rows[i],48)
    end
    text(M.maaLeftText,table.concat(left,string.char(10))); text(M.maaRightText,table.concat(right,string.char(10)))
    local notes={}
    local requirements=type(cache.requirements)=='table' and cache.requirements or {}
    local warnings=type(cache.warnings)=='table' and cache.warnings or {}
    local logs=type(cache.logs)=='table' and cache.logs or {}
    if cache.source and cache.source:match('^MAA 作业 %d+$') then notes[#notes+1]='来源：maa://'..cache.source:match('%d+$') end
    if #requirements>0 then notes[#notes+1]=compact('编队：'..tostring(requirements[1])..(#requirements>1 and ('；另 '..(#requirements-1)..' 项') or ''),96) end
    if #warnings>0 then notes[#notes+1]=compact('提示：'..tostring(warnings[1]),96) end
    if #logs>0 then notes[#notes+1]=compact('最近：'..tostring(logs[#logs]),96) end
    text(M.maaNotesText,table.concat(notes,string.char(10)))
  end
  function M:CloseMaaImport()
    if not M.importOpen then return end
    if M.editor and alive(M.editor.field) then
      M.importDraft=M.editor.field.text
      pcall(function() M.editor.field:DeactivateInputField() end)
    end
    M.importOpen=false; hotkeyAPI('editing',{active=false})
    if M.editor and alive(M.editor.root) then active(M.editor.root,false) end
    M.drag=nil
  end
  function M:PasteMaaCode()
    local value=CS.UnityEngine.GUIUtility.systemCopyBuffer
    if type(value)~='string' or #value>512*1024 then
      text(M.editor.feedback,'剪贴板为空或超过 512 KiB，请缩短后重试'); return
    end
    M.editor.field.text=value; M.importDraft=value
    text(M.editor.feedback,'已粘贴；核对后点击“导入代码”，不会自动开始作业')
  end
  function M:SubmitMaaCode()
    if not M.importOpen or not M.editor then return end
    local value=M.editor.field.text
    if type(value)~='string' or value:match('^%s*$') or #value>512*1024 then
      text(M.editor.feedback,'请输入作业 JSON、分享码或官方链接（最大 512 KiB）'); return
    end
    local mgr=manager()
    if not mgr or not mgr.Action then text(M.editor.feedback,'等待作业管理器加载'); return end
    local ok,result,err=pcall(mgr.Action,mgr,'maa','maaImportText',value)
    if not ok or not result then text(M.editor.feedback,tostring(not ok and result or err or mgr.message or '导入失败')); return end
    self:CloseMaaImport(); M.maaFeedback=err or mgr.message or '正在导入作业代码'
    M.nextMaa=0; M.nextRefresh=0; M.dirty=true
  end
  function M:BuildMaaImport()
    if M.editor and alive(M.editor.root) then return end
    local U=CS.UnityEngine
    local root,rect=make_go('MaaCodeEditor',M.panel.transform)
    place(rect,0,1,0,0,M.panelWidth,M.panelHeight)
    local function image(name,x,y,w,h,token)
      return make_image(name,root.transform,0,1,x,-y,w,h,tint(token))
    end
    local function labelText(name,x,y,w,h,size,value)
      local target=make_text(name,root.transform,0,1,x,-y,w,h,size,tint('text'),U.TextAnchor.UpperLeft)
      target.supportRichText=false; text(target,value); return target
    end
    local background=image('CodeEditorBackground',0,73,M.panelWidth,M.panelHeight-109,'bg'); background.raycastTarget=true
    labelText('CodeEditorTitle',264,95,680,40,25,'粘贴 / 编辑 MAA 作业代码')
    labelText('CodeEditorHelp',264,142,688,44,14,'支持完整 JSON、分享码、官方链接或分享文案。可直接粘贴后编辑；点击导入只加载数据，不会开始战斗。')
    local fieldImage,fieldRect=image('CodeInput',264,197,712,247,'terminal')
    fieldImage.raycastTarget=true
    local field=fieldImage.gameObject:AddComponent(typeof(U.UI.InputField))
    local inputText=make_text('CodeInputText',fieldImage.gameObject.transform,0,1,12,-10,688,227,14,tint('text'),U.TextAnchor.UpperLeft)
    inputText.supportRichText=false; inputText.lineSpacing=1; inputText.verticalOverflow=U.VerticalWrapMode.Truncate
    field.textComponent=inputText; field.targetGraphic=fieldImage
    field.lineType=U.UI.InputField.LineType.MultiLineNewline; field.characterLimit=512*1024
    field.customCaretColor=true; field.caretColor=tint('white'); field.text=M.importDraft or ''
    M.controls[#M.controls+1]={go=fieldImage.gameObject,rect=fieldRect,modal=true,callback=function()
      field:ActivateInputField()
    end}
    local feedback=labelText('CodeEditorFeedback',264,456,712,53,13,'粘贴后核对代码，选择“导入代码”')
    local function action(name,x,w,caption,fn,style)
      local image,rect=image(name,x,527,w,38,'control')
      local edge=make_image(name..'Edge',image.gameObject.transform,0,0,0,2,w,2,tint('edge'))
      local label=make_text(name..'Label',image.gameObject.transform,0,1,4,0,w-8,38,15,tint('text'),U.TextAnchor.MiddleCenter)
      label.supportRichText=false; text(label,caption)
      local b={go=image.gameObject,rect=rect,image=image,edge=edge,label=label,modal=true,callback=fn}
      restyle(b,style or 'normal'); M.controls[#M.controls+1]=b; return b
    end
    M.editor={root=root,field=field,text=inputText,feedback=feedback}
    M.editor.paste=action('CodePaste',264,176,'粘贴剪贴板',function() M:PasteMaaCode() end)
    M.editor.clear=action('CodeClear',452,112,'清空',function() field.text=''; M.importDraft='' end)
    M.editor.submit=action('CodeSubmit',576,216,'导入代码',function() M:SubmitMaaCode() end,'primary')
    M.editor.cancel=action('CodeCancel',804,172,'取消',function() M:CloseMaaImport() end)
    active(root,false)
  end
  function M:OpenMaaImport()
    M:CancelHotkey()
    local ok,err=hotkeyAPI('editing',{active=true})
    if not ok then M.maaFeedback=err or '代码编辑暂不可用'; M.dirty=true; return end
    local built,buildError=pcall(M.BuildMaaImport,M)
    if not built then
      hotkeyAPI('editing',{active=false}); discard()
      M.maaFeedback='无法创建作业代码窗口：'..tostring(buildError); M.dirty=true; M.nextRefresh=0; return
    end
    M.importOpen=true; active(M.editor.root,true); M.drag=nil
  end
  local tabs={
    {id='battle',label='战斗',prefixes={'maaFight','maaRerun','maaParadox'},
      help='原生代理、复刻活动和悖论模拟。点击开始才会出战；默认不恢复理智。'},
    {id='copilot',label='作业',prefixes={},
      help='导入作业，或在关卡预览页找作业并开打。只用自有干员，不自动补理智。'},
    {id='daily',label='日常',prefixes={'maaAward','maaRecruit','maaCredit','maaMall'},
      help='任务奖励、公招和信用。涉及许可的操作先预览，再明确开始。'},
    {id='base',label='基建',prefixes={'maaInfrast','maaShift'},
      help='收取产物、订单与信赖；先预览排班，再应用。'},
    {id='tools',label='工具',prefixes={'maaTheme','maaClose','maaCopy'},
      help='主页主题、数据导出与安全退出。退出仍需再次确认。'},
    {id='settings',label='设置',prefixes={},
      help='作业观察、自动编队、原生代理次数和公招显示设置。'},
  }
  local byId={}
  for _,tab in ipairs(tabs) do byId[tab.id]=tab end
  local function current() return byId[M.maaSection] or tabs[1] end
  local function settingsFor(settings)
    local tab=current()
    local rows={}
    for _,row in ipairs(settings) do
      if row.type~='action' and tab.id=='settings' then rows[#rows+1]=row
      elseif row.type=='action' then
        for _,prefix in ipairs(tab.prefixes) do
          if row.key:sub(1,#prefix)==prefix then rows[#rows+1]=row; break end
        end
      end
    end
    return rows
  end
  local function reset()
    M.maaSection='battle'; M.maaCache=nil; M.maaError=nil; M.maaFeedback=nil; M.nextMaa=0
  end
  reset()
  local jobRows={
    {'rerun','复刻','battle'},{'paradox','悖论','battle'},{'fight','原生代理','battle'},
    {'recruit','公招','daily'},{'mall','信用商店','daily'},{'credit','信用','daily'},
    {'shift','基建换班','base'},{'infrast','基建','base'},
    {'theme','主题','tools'},{'close','退出','tools'},
  }
  local jobStatus={running='运行中',paused='已暂停',loading='处理中',queued='待执行',
    completed='已完成',partial='部分完成',error='异常',stopped='已停止',defeat='未获胜'}
  local function summary(row,job)
    local done=job.completed or job.processed
    local counter=type(done)=='number' and type(job.total)=='number' and (' '..done..'/'..job.total) or ''
    if row[1]=='rerun' then
      counter=string.format('  %d 场 · 领 %d 项',job.battles or 0,job.claimed or 0)
      if type(job.remaining)=='number' then counter=counter..' · 剩 '..job.remaining..' 项' end
    elseif row[1]=='paradox' and type(job.skipped)=='table' and #job.skipped>0 then counter=counter..' · 跳过 '..#job.skipped end
    local detail=compact(job.message or job.stageId or job.phase or '',76):gsub('<','‹'):gsub('>','›')
    return row[2]..' '..(jobStatus[job.status] or job.status)..counter..(detail~='' and '  ·  '..detail or '')
  end
  local function paintTaskStatus()
    local cache=M.maaCache
    if not cache then text(M.detailStatus,M.maaError or '等待读取 MAA 状态'); return end
    if cache.searching or cache.status=='running' or cache.status=='paused' then
      text(M.detailStatus,summary({'copilot','战斗作业'},cache));return
    end
    local fallback
    for _,row in ipairs(jobRows) do
      local job=cache[row[1]]
      if job and type(job.status)=='string' and job.status~='idle' then
        if job.status=='running' or job.status=='paused' or job.status=='queued' then text(M.detailStatus,summary(row,job));return end
        if not fallback and row[3]==M.maaSection then fallback=summary(row,job) end
      end
    end
    text(M.detailStatus,fallback or '当前没有运行中的 MAA 任务')
  end
  pages:register('maa',{
    reset=reset,plainFooter=true,descriptionFor=function() return current().help end,
    settingsFor=settingsFor,optionCaption=function() return current().label end,
    allowReset=function() return M.maaSection=='settings' end,
    fields={'maaSummaryText','maaTitleText','maaLeftText','maaRightText','maaNotesText','maaDetailBox','maaCodeButton'},
    buttons={'maaButtons','maaTabs'},
    active=function() return M.maaSection=='copilot' end,
    build=function(X,CW,W,A)
      M.maaTabs={}
      local start=X+156
      local separation=6
      local width=(W-190-start-(#tabs-1)*separation)/#tabs
      for index,tab in ipairs(tabs) do
        local b=button('MaaTab'..tab.id,start+(index-1)*(width+separation),112,width,40,tab.label,function()
          if M.selected~='maa' or M.maaSection==tab.id then return end
          if M.importOpen then M:CloseMaaImport() end
          M.maaSection=tab.id
          M.optionPage=0; M.nextMaa=0; M.maaFeedback=nil; M.feedback=nil; M.dirty=true; M.nextRefresh=0
        end,{size=14,pad=3})
        b.section=tab.id
        M.maaTabs[#M.maaTabs+1]=b
      end
      M.maaSummaryText=label('MaaSummary',X,250,CW-208,26,13,'muted',A.MiddleLeft)
      M.maaCodeButton=button('MaaCodeEditor',X+CW-198,248,198,30,'粘贴 / 编辑作业代码',function() M:MaaAction('maaCode') end,{size=13})
      M.maaDetailBox=box('MaaDetailBox',X,282,CW,180,'terminal')
      make_image('MaaDetailMark',M.maaDetailBox.gameObject.transform,0,1,0,0,CW,2,tint('blue'))
      M.maaTitleText=label('MaaTitle',X+16,289,CW-32,24,14,'text',A.MiddleLeft)
      M.maaLeftText=label('MaaLeft',X+16,319,(CW-48)/2,78,13,'text')
      M.maaRightText=label('MaaRight',X+CW/2+8,319,(CW-48)/2,78,13,'text')
      M.maaNotesText=label('MaaNotes',X+16,405,CW-32,50,12,'muted')
      for _,target in ipairs({M.maaSummaryText,M.maaTitleText,M.maaLeftText,M.maaRightText,M.maaNotesText}) do
        target.supportRichText=false; target.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      end
      M.maaButtons={}
      local function maaButton(key,caption,x,y,w)
        local b=button('Maa'..key,x,y,w,38,caption,function() M:MaaAction(key) end,{size=14})
        b.action=key; M.maaButtons[#M.maaButtons+1]=b; return b
      end
      maaButton('module','启用作业模块',X,475,149)
      maaButton('maaImport','导入分享码 / JSON',X+161,475,207)
      maaButton('maaFile','按剪贴板路径导入',X+380,475,195)
      maaButton('maaClear','清除作业',X+587,475,125)
      maaButton('maaStart','执行当前战斗',X,532,128)
      maaButton('maaAutoStart','自动选关开刷',X+138,532,128)
      maaButton('maaSearchStart','找作业并开打',X+276,532,150)
      maaButton('pause','暂停执行',X+436,532,128)
      maaButton('maaStop','停止',X+574,532,138)
    end,
    paint=function(show,cfg,selected)
      for _,b in ipairs(M.maaTabs) do
        active(b.go,selected)
        if selected then restyle(b,b.section==M.maaSection and 'primary' or 'normal') end
      end
      if selected then M:RefreshMaa() end
      M:PaintMaa(show,cfg)
      if selected and not show then paintTaskStatus() end
    end,
  })
end
