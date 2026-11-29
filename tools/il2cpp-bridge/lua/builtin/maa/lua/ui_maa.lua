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
    if not M.visible or M.selected~='maa' or not M.maaView or clock()<M.nextMaa then return end
    M.nextMaa=clock()+1
    local plugin=(DTNEXT_PLUGINS or {}).maa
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
    if not M.visible or M.selected~='maa' or not M.maaView then return end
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
    active(M.maaToggle.go,M.selected=='maa')
    text(M.maaToggle.label,show and '任务与设置' or 'MAA 作业')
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
      (cache.loaded and '可执行当前战斗，或按设置自动选关、编队并连续开刷' or '将分享码 / JSON 或文件路径复制到剪贴板后导入'),150))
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
  local function reset() M.maaView=false; M.maaCache=nil; M.maaError=nil; M.maaFeedback=nil; M.nextMaa=0 end
  reset()
  local function paintJobStatus()
    local maa=(DTNEXT_PLUGINS or {}).maa
    local job=maa and maa:fightView()
    local recruit=maa and maa:recruitStatus()
    local mall=maa and maa:mallStatus()
    local infrast=maa and maa:infrastStatus()
    if infrast and infrast.status~='idle' and ((not mall or mall.status~='running')
      and (not job or job.status~='running') and (not recruit or recruit.status~='running')) then
      local names={running='运行中',completed='已完成',error='已停止',stopped='已停止'}
      text(M.detailStatus,'基建 '..(names[infrast.status] or infrast.status)..'  ·  '..compact(infrast.message or infrast.kind or infrast.slotId or '',80))
    elseif mall and mall.status~='idle' and (not job or job.status~='running') and (not recruit or recruit.status~='running') then
      local names={running='运行中',completed='已完成',error='已停止',stopped='已停止'}
      text(M.detailStatus,string.format('%s %s  ·  %d/%d  %s',mall.mode=='visit' and '好友访问' or (mall.mode=='claim' and '信用领取' or '信用采购'),names[mall.status] or mall.status,
        mall.processed or 0,mall.total or 0,compact(mall.message or '',80)))
    elseif recruit and recruit.status~='idle' and (not job or job.status~='running') then
      local names={running='运行中',completed='已完成',error='已停止',stopped='已停止'}
      text(M.detailStatus,string.format('公招 %s  ·  %d/%d  %s',names[recruit.status] or recruit.status,
        recruit.processed or 0,recruit.total or 0,compact(recruit.message or '',80)))
    elseif job and job.status~='idle' then
      local names={running='运行中',completed='已完成',error='已停止',stopped='已停止'}
      local target=job.dropTargets and job.dropTargets[1]
      text(M.detailStatus,string.format('原生代理 %s  ·  %d/%d  %s',names[job.status] or job.status,
        job.completed or 0,job.total or 0,compact((target and ('掉落目标 '..(#job.dropTargets==1 and (target.obtained..'/'..target.count) or (#job.dropTargets..' 项'))..'  ') or '')
          ..(job.message or job.stageId or ''),80)))
    end
  end
  pages:register('maa',{
    reset=reset,plainFooter=true,modeDescription='点击自动选关开刷后，按设置改写指定队伍并连续执行，不补理智。支持子弹时间、移动镜头；关卡不符停止。导入不会自行开战。',
    fields={'maaSummaryText','maaTitleText','maaLeftText','maaRightText','maaNotesText','maaDetailBox'}, buttons={'maaButtons'},
    active=function() return M.maaView end,
    build=function(X,CW,W,A)
      M.maaToggle=button('MaaMode',W-516,112,152,40,'MAA 作业',function()
        M.maaView=not M.maaView; M.rngView=false; M.nextMaa=0; M.maaFeedback=nil; M.dirty=true; M.nextRefresh=0
      end,{size=16})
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
      if show then M:RefreshMaa() end
      M:PaintMaa(show,cfg)
      if selected and not show then paintJobStatus() end
    end,
  })
end
