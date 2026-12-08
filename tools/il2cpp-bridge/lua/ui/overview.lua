function DTNEXT_UI_OVERVIEW(M,U,C,pages)
  local box,make_image,make_text,label,button,tint,clock,text,active,restyle=U.box,U.make_image,U.make_text,U.label,U.button,U.tint,U.clock,U.text,U.active,U.restyle
  local automation,compact,fmtNumber,LOG_ROWS,manager=C.automation,C.compact,C.fmtNumber,C.logRows,C.manager
  local homeColors={}
  local function homeColor(field,token)
    if homeColors[field]==token then return end
    M[field].color=tint(token); homeColors[field]=token
  end
  function M:RefreshHome()
    if not M.visible or M.selected~='home' then return end
    local now=clock(); if now<(M.nextHome or 0) then return end
    M.nextHome=now+1
    local game=automation('game_state',{})
    local recruit=automation('recruit_state',{summary=true})
    local story=automation('story_state',{})
    local alert=automation('alert_state',{})
    if story then M.storyQuick=story.running==true and story.mode=='QUICK_PLAY' end
    local snapshot=manager() and manager():Snapshot()
    local battle=(game and game.battle) or {}
    local service=game and game.localService
    local scene=game and game.scene
    local phases={preparing='准备中',['local-identity']='本地身份',['logging-in']='登录中',syncing='同步中',
      synced='已同步',ready='就绪',['waiting-for-network']='等待网络',['waiting-for-routing']='等待路由',error='异常'}
    local serviceText='未启用'
    if service then
      if service.phase=='disabled' then serviceText='未启用'
      elseif service.phase then serviceText=phases[service.phase] or service.phase
      elseif service.enabled then serviceText='已启用' end
    end
    local enabled,errors,failed=0,0,{}
    for _,p in ipairs(snapshot and snapshot.plugins or {}) do
      if p.enabled then enabled=enabled+1 end
      if p.error then
        errors=errors+1
        failed[#failed+1]=p.name or p.id or '未知插件'
      end
    end
    local battleText='未进入'
    if battle.inBattle then
      if battle.finished then battleText='已结束'
      elseif battle.paused then battleText='已暂停'
      elseif battle.playing then battleText='进行中'
      else battleText='准备中' end
    end
    if M.pendingRecruit and now>=M.pendingRecruit.expiresAt then M.pendingRecruit=nil end
    local available=recruit and recruit.available==true
    local recruitText=available and
      ('已选 '..#(recruit.selectedTagIds or {})..' 个标签 · '..tostring(recruit.durationSeconds or '—')..' 秒') or
      compact(recruit and recruit.reason or '未打开',60)
    if M.pendingRecruit then recruitText=recruitText..' · 待确认' end
    local left={
      '场景  '..compact(scene and scene.name or '读取中',60),
      '战斗  '..battleText..'     剧情  '..(M.storyQuick and '快速播放' or '正常播放'),
      '公招  '..recruitText,
    }
    local run=M.runCurrent
    if run then
      left[#left+1]=string.format('局内  %s · HP %s/%s · 金币 %s · 层 %s%s',
        tostring(run.theme or '—'),tostring(run.hp and run.hp.current or '—'),
        tostring(run.hp and run.hp.max or '—'),tostring(run.gold or '—'),tostring(run.zone and run.zone.key or '—'),
        M.runStale and ' · 上次' or '')
    end
    text(M.homeLeft,table.concat(left,'\n'))
    local alertText='正在读取待办'
    local actionable=false
    if alert and alert.available then
      local parts={}; local rec=alert.recruit or {}
      if alert.canCheckIn then parts[#parts+1]='可签到'; actionable=true end
      if alert.apFull then parts[#parts+1]='理智已满'; actionable=true end
      if (rec.ready or 0)>0 then parts[#parts+1]='公招可收取 '..tostring(rec.ready); actionable=true end
      if (rec.busy or 0)>0 then parts[#parts+1]='公招进行中 '..tostring(rec.busy) end
      alertText=#parts>0 and table.concat(parts,'   ·   ') or '暂无待办'
    elseif alert then alertText=compact(alert.reason or '暂时无法读取',120) end
    text(M.homeAlert,alertText)
    homeColor('homeAlert',actionable and 'yellow' or 'text')
    text(M.homeService,'本地服务  '..compact(serviceText,30))
    local pluginText=string.format('插件  已启用 %d · 异常 %d',enabled,errors)
    if errors>0 then pluginText=pluginText..' · '..compact(table.concat(failed,'、'),24) end
    text(M.homePlugins,pluginText)
    homeColor('homePlugins',errors>0 and 'red' or 'text')
    local notice=snapshot and snapshot.serverNotices and snapshot.serverNotices[1]
    text(M.homeNotice,notice and ('公告  '..compact(notice.title..' · '..(notice.lines[1] or ''),64)) or '')
    local feedback=M.feedback
    if not feedback or now>(M.feedbackUntil or 0) then feedback=nil end
    text(M.homeFeedbackTitle,feedback and '操作反馈' or '操作提示')
    text(M.homeFeedback,feedback or '邮件、公招和签到需先打开对应界面。执行公招前会先预演，再次确认后提交。')
    local feedbackColor=feedback and (M.feedbackKind=='error' and 'red' or M.feedbackKind=='warn' and 'yellow' or 'blue') or 'muted'
    homeColor('homeFeedback',feedbackColor)
    for _,b in ipairs(M.homeButtons) do
      if b.action=='recruitApply' then
        local pending=M.pendingRecruit
        text(b.label,pending and '确认公招' or '执行公招')
        restyle(b,available and (pending and 'warn' or 'normal') or 'off')
      elseif b.action=='story' then
        text(b.label,M.storyQuick and '关闭剧情快进' or '开启剧情快进')
        restyle(b,M.storyQuick and 'primary' or 'normal')
      elseif b.action=='recruitPreview' then
        restyle(b,available and 'primary' or 'off')
      end
    end
  end
  function M:RefreshAccount()
    if not M.visible or M.selected~='player' then return end
    local now=clock(); if now<(M.nextAccount or 0) then return end
    M.nextAccount=now+2
    local result,err=automation('player_state',{limit=8})
    if not result then
      M.accountCache=nil; M.accountError=tostring(err or '无法读取账户状态')
      text(M.accountLeft,'账户状态暂不可用\n'..M.accountError)
      text(M.accountRight,'进入主界面并完成本地登录后，这里会显示博士状态、仓库与公招槽位。')
      M.accountText=''
      return
    end
    M.accountCache=result; M.accountError=nil
    local status=result.status or {}; local inventory=result.inventory or {}
    local troop=result.troop or {}; local recruit=result.recruit or {}
    local building=result.building or {}; local checkIn=result.checkIn or {}; local skins=result.skins or {}
    local dungeon=result.dungeon or {}
    local left={
      '博士  '..compact(status.nickName or '—',30)..'  ·  '..compact(status.serverName or '—',20),
      '等级  Lv '..tostring(status.level or '—')..'  ·  经验 '..fmtNumber(status.exp),
      '理智  '..fmtNumber(status.ap)..' / '..fmtNumber(status.maxAp),
      '龙门币  '..fmtNumber(status.gold),
      '合成玉  '..fmtNumber(status.diamondShard),
      '至纯源石  '..fmtNumber(status.diamond),
      '招聘许可  '..fmtNumber(status.recruitLicense)..'  ·  加急 '..fmtNumber(status.instantFinishTicket),
      '寻访凭证  '..fmtNumber(status.gachaTicket)..'  ·  十连 '..fmtNumber(status.tenGachaTicket),
      '采购凭证  高 '..fmtNumber(status.hggShard)..' · 普通 '..fmtNumber(status.lggShard)..
        ' · 中坚 '..fmtNumber(status.classicShard),
      '社交点  '..fmtNumber(status.socialPoint)..'  ·  演习券 '..fmtNumber(status.practiceTicket),
      '签到  '..(checkIn.canCheckIn==true and '今日可签到' or (checkIn.canCheckIn==false and '今日已签到' or '状态未知')),
    }
    local right={
      '仓库  '..tostring(inventory.unique or 0)..' 种  /  '..fmtNumber(inventory.total)..' 件',
      '干员  '..tostring(troop.characters or 0)..' / '..tostring(troop.capacity or 0)..
        '  ·  六星 '..tostring(troop.sixStars or 0),
      '编队  '..tostring(troop.squads or 0)..'  ·  皮肤 '..tostring(skins.count or 0),
      '基建  '..tostring(building.rooms or 0)..' 房间  ·  驻员 '..tostring(building.assigned or 0)..' 人',
      '制造 '..tostring(building.manufacture or 0)..'  ·  贸易 '..tostring(building.trading or 0)..
        '  ·  发电 '..tostring(building.power or 0)..'  ·  宿舍 '..tostring(building.dorm or 0),
      '关卡  '..tostring(dungeon.passed or 0)..' 通关 / '..tostring(dungeon.stages or 0)..
        ' 记录  ·  三星 '..tostring(dungeon.completed or 0),
      '公招  '..tostring(recruit.slots or 0)..' 槽  ·  进行中 '..tostring(recruit.busy or 0)..
        '  ·  可收取 '..tostring(recruit.ready or 0)..'  ·  空闲 '..tostring(recruit.idle or 0),
      '', '主要物品',
    }
    for _,item in ipairs(inventory.top or {}) do
      right[#right+1]='  '..compact(item.name or item.id,30)..'  '..fmtNumber(item.count)
    end
    text(M.accountLeft,table.concat(left,string.char(10)))
    text(M.accountRight,table.concat(right,string.char(10)))
    M.accountText=table.concat(left,string.char(10))..string.char(10)..string.char(10)..table.concat(right,string.char(10))
  end
  function M:CopyAccount()
    if not M.accountText or M.accountText=='' then M:Notify('账户摘要尚未就绪','warn'); return end
    local ok=pcall(function() CS.UnityEngine.GUIUtility.systemCopyBuffer=M.accountText end)
    M:Notify(ok and '账户摘要已复制到剪贴板' or '复制失败：剪贴板不可用',ok and 'status' or 'error')
  end
  function M:RefreshBlackstream()
    if not M.visible or M.selected~='blackstream' then return end
    local now=clock(); if now<(M.nextBlackstream or 0) then return end
    M.nextBlackstream=now+1
    local result,err=automation('blackstream_map',{})
    if not result then
      text(M.blackstreamGrid,'地图读取失败'..string.char(10)..tostring(err))
      text(M.blackstreamInfo,'进入黑流树海并打开地图后重试。')
      M.blackstreamText=''
      return
    end
    if not result.available then
      text(M.blackstreamGrid,tostring(result.reason or '当前不在黑流树海'))
      text(M.blackstreamInfo,'进入黑流树海并打开当前层地图后，这里会识别构造模板并标记节点。')
      M.blackstreamText=''
      return
    end
    text(M.blackstreamGrid,table.concat(result.grid or {},string.char(10)))
    local info={}; local template=result.template
    info[#info+1]='构造  '..(template and (template.id..' / '..tostring(template.source or '')..
      (template.approximate and ' （几何近似）' or '')) or '未匹配官方模板')
    if template then
      info[#info+1]=string.format('层 %d  ·  终点类型 %s',(template.layer or 0)+1,tostring(template.terminalType or '—'))
      local terminals=template.terminals or {}; local parts={}
      for _,t in ipairs(terminals) do parts[#parts+1]='('..t[1]..','..t[2]..')' end
      info[#info+1]='终点  '..(#parts>0 and table.concat(parts,' ') or '—')
      local fixed=template.fixed or {}; local fixedParts={}
      for _,f in ipairs(fixed) do fixedParts[#fixedParts+1]='('..f[1]..','..f[2]..')'..tostring(f[3]) end
      if #fixedParts>0 then info[#info+1]='固定  '..table.concat(fixedParts,' ') end
    end
    info[#info+1]='区域  '..tostring(result.zone and result.zone.key or '—')..
      '  ·  节点 '..tostring(result.nodeCount or 0)..'  ·  边 '..tostring(result.edgeCount or 0)
    if result.cursor and result.cursor.x then
      info[#info+1]='当前  ('..tostring(result.cursor.x)..','..tostring(result.cursor.y)..')'
    end
    info[#info+1]='S起点 @当前 F终点 B作战 E紧急 $商店 ?事件'
    info[#info+1]='小写=已访问 · d=距起点步数'
    info[#info+1]=''
    local rows=result.nodes or {}
    for i=1,math.min(#rows,12) do
      local row=rows[i]
      info[#info+1]=string.format('%s (%d,%d) %s%s%s',row.symbol or '?',row.x,row.y,row.typeName or '—',
        row.distance and ('  d'..tostring(row.distance)) or '',row.current and '  ←当前' or '')
    end
    text(M.blackstreamInfo,table.concat(info,string.char(10)))
    M.blackstreamText=result.text or ''
  end
  function M:CopyBlackstream()
    if not M.blackstreamText or M.blackstreamText=='' then M:Notify('地图标记尚未就绪','warn'); return end
    local ok=pcall(function() CS.UnityEngine.GUIUtility.systemCopyBuffer=M.blackstreamText end)
    M:Notify(ok and '地图标记已复制到剪贴板' or '复制失败：剪贴板不可用',ok and 'status' or 'error')
  end
  function M:SampleRun(force)
    local now=clock()
    if not force and now<(M.nextRunRecord or 0) then return end
    M.nextRunRecord=now+10
    local result=automation('run_state',{})
    if not result or not result.available then
      M.runReason=result and result.reason or '局内状态暂不可用'
      if not result or not tostring(M.runReason):find('没有进行中',1,true) then
        M.runStale=M.runCurrent~=nil
      else
        M.runCurrent=nil; M.runStale=false
      end
      if M.selected=='runjournal' then M.dirty=true; M.nextRefresh=0 end
      return nil
    end
    M.runCurrent=result; M.runReason=nil; M.runStale=false
    local state=result
    local zone=state.zone and state.zone.key or '—'
    local cursor=state.cursor or {}
    local template=state.template and state.template.id or '—'
    local function field(value) return value==nil and '—' or tostring(value) end
    local fingerprint=table.concat({field(state.theme),field(state.mode),field(state.modeGrade),field(state.start),field(zone),field(cursor.x),field(cursor.y),
      field(state.hp and state.hp.current),field(state.hp and state.hp.max),field(state.shield),field(state.gold),field(state.population and state.population.cost),
      field(state.level),field(state.inventory and state.inventory.relics),field(state.inventory and state.inventory.recruitTickets),
      field(state.module and state.module.stepRemain),field(state.module and state.module.weatherMain),
      field(state.map and state.map.nodes),field(state.map and state.map.edges),field(template)},'|')
    if force or fingerprint~=M.runFingerprint then
      M.runFingerprint=fingerprint
      local summary=string.format('%s · HP %s/%s · 金币 %s · 层 %s · 节点 %s · 藏品 %s',
        tostring(state.theme or '—'),tostring(state.hp and state.hp.current or '—'),
        tostring(state.hp and state.hp.max or '—'),tostring(state.gold or '—'),tostring(zone),
        tostring(state.map and state.map.nodes or '—'),tostring(state.inventory and state.inventory.relics or '—'))
      M.runLog[#M.runLog+1]={at=os.date('%H:%M:%S'),summary=summary,text=state.text or ''}
      while #M.runLog>100 do table.remove(M.runLog,1) end
      if M.selected=='runjournal' then M.dirty=true; M.nextRefresh=0 end
    end
    return result
  end
  function M:RefreshRunJournal()
    if not M.visible or M.selected~='runjournal' then return end
    if M.runCurrent then
      text(M.runSummary,(M.runStale and '（上次记录）' or '')..(M.runCurrent.text or ''))
    else
      text(M.runSummary,M.runReason or '进入集成战略后，这里会记录局内状态。')
    end
    local lines={}
    for i=#M.runLog,math.max(1,#M.runLog-5),-1 do
      local entry=M.runLog[i]
      lines[#lines+1]=entry.at..'  '..entry.summary
    end
    if #lines==0 then lines[1]='暂无记录；每 10 秒采样一次，状态变化时追加一条。' end
    text(M.runHistory,table.concat(lines,string.char(10)))
  end
  function M:CopyRunJournal()
    local lines={}
    if M.runCurrent and M.runCurrent.text then lines[#lines+1]=(M.runStale and '（上次记录）' or '')..M.runCurrent.text end
    if #M.runLog>0 then
      lines[#lines+1]='--- 历史 ---'
      for _,entry in ipairs(M.runLog) do lines[#lines+1]=entry.at..'  '..entry.summary end
    end
    if #lines==0 then M:Notify('局内记录尚未就绪','warn'); return end
    local value=table.concat(lines,string.char(10))
    local ok=pcall(function() CS.UnityEngine.GUIUtility.systemCopyBuffer=value end)
    M:Notify(ok and '局内记录已复制到剪贴板' or '复制失败：剪贴板不可用',ok and 'status' or 'error')
  end
  function M:RunHome(action)
    if action=='refresh' then
      M.nextHome=0; M.nextRefresh=0; M.dirty=true; M:Notify('正在刷新运行状态','status'); return
    end
    if action=='openBattle' then M:Select('battle'); return end
    if action=='openNetwork' then M:Select('network-monitor'); return end
    if action=='openRun' then M:Select('runjournal'); return end
    if action=='openAccount' then M:Select('player'); return end
    if action=='missionAll' then
      local results={}; local failed=false
      for _,kind in ipairs({'daily','weekly','main'}) do
        local result,err=automation('mission_claim',{kind=kind})
        if not result then failed=true end
        results[#results+1]=result and (kind..' 已提交') or (kind..' 失败：'..tostring(err))
      end
      M:Notify(table.concat(results,'；'),failed and 'warn' or 'status')
    elseif action=='mail' then
      local result,err=automation('mail_action',{action='receive_all'})
      M:Notify(result and '邮件全部领取已提交；请在邮箱确认' or ('邮件领取失败：'..tostring(err)),result and 'status' or 'error')
    elseif action=='checkin' then
      local result,err=automation('checkin_claim',{})
      M:Notify(result and '签到请求已提交；请在签到界面确认' or ('签到失败：'..tostring(err)),result and 'status' or 'error')
    elseif action=='recruitPreview' then
      local result,err=automation('recruit_auto',{dryRun=true,durationSeconds=32400,minRarity=4})
      if result then
        local tags=result.targetTagNames or {}
        local special=result.offeredSpecialTagIds or {}
        local label=#tags>0 and table.concat(tags,' + ') or '不带标签'
        local note=#special>0 and (' · '..tostring(#special)..' 个特殊标签需手动') or ''
        M.recruitPreview=result; M.pendingRecruit=nil
        M:Notify(string.format('公招预演：%s · 最低 %s 星 · 候选 %s%s',label,
          tostring(result.minRarity or '—'),tostring(result.candidateCount or 0),note),#special>0 and 'warn' or 'status')
      else M:Notify('公招预演失败：'..tostring(err),'error') end
    elseif action=='recruitApply' then
      local now=clock()
      if M.pendingRecruit and now<M.pendingRecruit.expiresAt then
        M.pendingRecruit=nil
        local result,err=automation('recruit_auto',{dryRun=false,durationSeconds=32400,minRarity=4})
        if result then
          M.recruitPreview=result
          M:Notify(result.started and '公招请求已提交；请回到游戏确认槽位' or '公招未提交，请检查提示','status')
        else M:Notify('执行公招失败：'..tostring(err),'error') end
      else
        local result,err=automation('recruit_auto',{dryRun=true,durationSeconds=32400,minRarity=4})
        if result then
          M.recruitPreview=result; M.pendingRecruit={expiresAt=now+6}
          M:Notify('预演完成；6 秒内再次点击“确认公招”才会消耗招聘许可','warn')
        else M:Notify('无法预演公招：'..tostring(err),'error') end
      end
    elseif action=='story' then
      local enabled=not M.storyQuick
      local result,err=automation('story_skip',{enabled=enabled})
      if result then
        M.storyQuick=result.enabled==true
        M:Notify(enabled and '剧情快速播放已开启' or '已恢复剧情播放模式','status')
      else M:Notify('剧情模式切换失败：'..tostring(err),'error') end
    else M:Notify('未知操作','error') end
    M.nextHome=0; M.nextRefresh=0; M.dirty=true
  end
  pages:register('logs',{name='日志记录',title='日志记录',full=true,
    description='默认收集警告与错误。完整日志可在「游戏日志」配置中临时开启。',
    fields={'logBox','bodyText','clearButton','olderButton','newerButton'},
    build=function(X,CW,W,A)
      M.clearButton=button('ClearLogs',X,532,168,38,'清空日志',function() M:Clear() end,{size=15})
      M.olderButton=button('OlderLogs',X+CW-336,532,164,38,'‹  较早记录',function() M.logOffset=math.min(math.max(0,#M.lines-LOG_ROWS),M.logOffset+LOG_ROWS); M.dirty=true end,{size=15})
      M.newerButton=button('NewerLogs',X+CW-164,532,164,38,'最新记录  ›',function() M.logOffset=0; M.dirty=true end,{size=15})
      M.logBox=U.terminal('LogBox',X,208,CW,312)
      M.bodyText=make_text('Logs',M.logBox.gameObject.transform,0,1,16,-12,CW-32,290,14,tint('text'))
      M.bodyText.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    end,
    paint=function(show)
      for _,b in ipairs({M.clearButton,M.olderButton,M.newerButton}) do active(b.go,show) end
      active(M.logBox.gameObject,show)
      if show then
        local logs={}; local last=math.max(0,#M.lines-M.logOffset)
        for i=math.max(1,last-LOG_ROWS+1),last do logs[#logs+1]=M.lines[i] end
        text(M.bodyText,#logs>0 and table.concat(logs,string.char(10)) or '<color=#5F5F5F>// 暂无日志</color>')
      end
    end,
  })
  pages:register('home',{name='今日速办',full=true,
    fields={'homeAlertBox','homeAlert','homeBox','homeLeft','homeService','homePlugins','homeNotice',
      'homeDailyTitle','homeShortcutsTitle','homeFeedbackBox','homeFeedbackTitle','homeFeedback'},
    buttons={'homeButtons'},
    build=function(X,CW,W,A)
      homeColors={}; M.nextHome=0
      local function cell(parent,name,x,y,w,h,size,token,align,caption)
        local target=make_text(name,parent.gameObject.transform,0,1,x,-y,w,h,size,tint(token),align)
        target.supportRichText=false; target.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
        target.lineSpacing=1.04
        if caption then text(target,caption) end
        return target
      end
      M.homeAlertBox=box('HomeAlertBox',X,158,CW,40,'surface')
      cell(M.homeAlertBox,'HomeAlertTitle',14,0,74,40,15,'white',A.MiddleLeft,'今日提醒')
      M.homeAlert=cell(M.homeAlertBox,'HomeAlert',100,0,CW-114,40,15,'text',A.MiddleLeft)

      M.homeBox=box('HomeStatusBox',X,210,CW,147,'terminal')
      local split=math.floor(CW*.54)
      local rightW=CW-split-30
      make_image('HomeStatusRule',M.homeBox.gameObject.transform,0,1,split,-12,1,123,tint('line'))
      cell(M.homeBox,'HomeGameTitle',14,8,split-28,23,15,'white',A.MiddleLeft,'游戏状态')
      cell(M.homeBox,'HomeServiceTitle',split+16,8,rightW,23,15,'white',A.MiddleLeft,'服务与插件')
      M.homeLeft=cell(M.homeBox,'HomeGameState',14,38,split-28,101,14,'text',A.UpperLeft)
      M.homeLeft.resizeTextForBestFit=true; M.homeLeft.resizeTextMinSize=12; M.homeLeft.resizeTextMaxSize=14
      M.homeService=cell(M.homeBox,'HomeService',split+16,38,rightW,22,14,'text',A.UpperLeft)
      M.homePlugins=cell(M.homeBox,'HomePlugins',split+16,62,rightW,39,14,'text',A.UpperLeft)
      M.homeNotice=cell(M.homeBox,'HomeNotice',split+16,103,rightW,40,13,'muted',A.UpperLeft)

      local gap=16
      local dailyW=math.floor((CW-gap)*.62)
      local shortcutsX=X+dailyW+gap
      M.homeDailyTitle=label('HomeDailyTitle',X,371,dailyW,24,16,'white',A.MiddleLeft)
      M.homeShortcutsTitle=label('HomeShortcutsTitle',shortcutsX,371,CW-dailyW-gap,24,15,'muted',A.MiddleLeft)
      text(M.homeDailyTitle,'日常操作'); text(M.homeShortcutsTitle,'常用页面')
      M.homeFeedbackBox=box('HomeFeedbackBox',X,515,CW,60,'surface')
      M.homeFeedbackTitle=cell(M.homeFeedbackBox,'HomeFeedbackTitle',14,0,74,60,14,'muted',A.MiddleLeft)
      M.homeFeedback=cell(M.homeFeedbackBox,'HomeFeedback',100,2,CW-114,56,14,'muted',A.MiddleLeft)
      M.homeButtons={}
      local function actions(specs,x,w,columns,style)
        local bw=math.floor((w-(columns-1)*8)/columns)
        for i,spec in ipairs(specs) do
          local col=(i-1)%columns; local row=math.floor((i-1)/columns); local action=spec[2]
          local b=button('HomeAction'..action,x+col*(bw+8),402+row*50,bw,44,spec[1],
            function() M:RunHome(action) end,{size=14,style=spec[3] or style})
          b.action=action; M.homeButtons[#M.homeButtons+1]=b
        end
      end
      actions({
        {'领取任务奖励','missionAll'},{'领取全部邮件','mail'},{'每日签到','checkin'},
        {'公招预演','recruitPreview','primary'},{'执行公招','recruitApply'},{'开启剧情快进','story'},
      },X,dailyW,3,'normal')
      actions({
        {'账户总览  ›','openAccount'},{'局内记录  ›','openRun'},
        {'战斗辅助  ›','openBattle'},{'网络记录  ›','openNetwork'},
      },shortcutsX,CW-dailyW-gap,2,'tab')
    end,
    paint=function(show)
      for _,b in ipairs(M.homeButtons) do active(b.go,show) end
      for _,widget in ipairs({M.homeAlertBox,M.homeBox,M.homeDailyTitle,M.homeShortcutsTitle,M.homeFeedbackBox}) do
        active(widget.gameObject,show)
      end
      if show then M:RefreshHome() end
    end,
  })
  pages:register('player',{name='账户总览',title='账户总览',full=true,
    description='只读账户仪表盘：博士状态、仓库摘要、干员/编队、公招槽位与签到状态；每 2 秒刷新。',
    fields={'accountBox','accountLeft','accountRight'}, buttons={'accountButtons'},
    build=function(X,CW,W,A)
      M.accountBox=U.terminal('AccountBox',X,208,CW,312)
      M.accountLeft=label('AccountLeft',X+16,220,CW/2-24,292,13,'text',A.UpperLeft)
      M.accountRight=label('AccountRight',X+CW/2+8,220,CW/2-24,292,13,'text',A.UpperLeft)
      for _,target in ipairs({M.accountLeft,M.accountRight}) do
        target.supportRichText=false; target.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      end
      M.accountButtons={}
      M.accountButtons[1]=button('AccountRefresh',X,532,168,38,'刷新账户状态',function()
        M.nextAccount=0; M:Notify('正在刷新账户状态','status'); M.dirty=true; M.nextRefresh=0
      end,{size=14})
      M.accountButtons[2]=button('AccountCopy',X+180,532,200,38,'复制账户摘要',function()
        M:CopyAccount()
      end,{size=14,style='light'})
    end,
    paint=function(show)
      for _,b in ipairs(M.accountButtons) do active(b.go,show) end
      for _,target in ipairs({M.accountBox.gameObject,M.accountLeft.gameObject,M.accountRight.gameObject}) do
        active(target,show)
      end
      if show then M:RefreshAccount() end
    end,
  })
  pages:register('blackstream',{name='黑流树海',title='黑流树海',full=true,
    description='只读地图助手：识别当前层构造模板，标记节点类型、当前坐标与距起点步数；不自动移动或开局。',
    fields={'blackstreamBox','blackstreamGrid','blackstreamInfo'}, buttons={'blackstreamButtons'},
    build=function(X,CW,W,A)
      M.blackstreamBox=box('BlackstreamBox',X,208,CW,312,'terminal')
      make_image('BlackstreamBoxMark',M.blackstreamBox.gameObject.transform,0,1,0,0,CW,2,tint('yellow'))
      M.blackstreamGrid=make_text('BlackstreamGrid',M.blackstreamBox.gameObject.transform,0,1,16,-12,400,288,14,tint('text'),A.UpperLeft,M.numberFont)
      M.blackstreamGrid.supportRichText=false; M.blackstreamGrid.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      M.blackstreamInfo=make_text('BlackstreamInfo',M.blackstreamBox.gameObject.transform,0,1,430,-12,CW-446,288,12,tint('text'),A.UpperLeft)
      M.blackstreamInfo.supportRichText=false; M.blackstreamInfo.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      M.blackstreamButtons={}
      M.blackstreamButtons[1]=button('BlackstreamRefresh',X,532,168,38,'刷新地图',function()
        M.nextBlackstream=0; M:Notify('正在刷新黑流树海地图','status'); M.dirty=true; M.nextRefresh=0
      end,{size=14})
      M.blackstreamButtons[2]=button('BlackstreamCopy',X+180,532,200,38,'复制地图标记',function()
        M:CopyBlackstream()
      end,{size=14,style='light'})
    end,
    paint=function(show)
      for _,b in ipairs(M.blackstreamButtons) do active(b.go,show) end
      for _,target in ipairs({M.blackstreamBox.gameObject,M.blackstreamGrid.gameObject,M.blackstreamInfo.gameObject}) do
        active(target,show)
      end
      if show then M:RefreshBlackstream() end
    end,
  })
  pages:register('runjournal',{name='局内记录',title='局内记录',full=true,
    description='局内状态每 10 秒采样，状态变化时追加历史；进入战斗后仍可按 F8 打开本页查看。',
    fields={'runBox','runSummary','runHistory'}, buttons={'runButtons'},
    build=function(X,CW,W,A)
      M.runBox=box('RunJournalBox',X,208,CW,312,'terminal')
      make_image('RunJournalMark',M.runBox.gameObject.transform,0,1,0,0,CW,2,tint('yellow'))
      M.runSummary=make_text('RunJournalSummary',M.runBox.gameObject.transform,0,1,16,-12,300,288,12,tint('text'),A.UpperLeft)
      M.runSummary.supportRichText=false; M.runSummary.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      M.runHistory=make_text('RunJournalHistory',M.runBox.gameObject.transform,0,1,330,-12,CW-346,288,12,tint('text'),A.UpperLeft)
      M.runHistory.supportRichText=false; M.runHistory.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      M.runButtons={}
      M.runButtons[1]=button('RunCapture',X,532,168,38,'记录当前状态',function()
        M.nextRunRecord=0; local captured=M:SampleRun(true)
        M:Notify(captured and '已记录当前局内状态' or (M.runReason or '当前没有可记录的局内状态'),captured and 'status' or 'warn')
        M.dirty=true; M.nextRefresh=0
      end,{size=14})
      M.runButtons[2]=button('RunClear',X+180,532,140,38,'清空记录',function()
        M.runLog={}; M.runFingerprint=nil; M.runText=''; M:Notify('局内记录已清空','status'); M.dirty=true; M.nextRefresh=0
      end,{size=14})
      M.runButtons[3]=button('RunCopy',X+332,532,200,38,'复制局内记录',function()
        M:CopyRunJournal()
      end,{size=14,style='light'})
    end,
    paint=function(show)
      for _,b in ipairs(M.runButtons) do active(b.go,show) end
      for _,target in ipairs({M.runBox.gameObject,M.runSummary.gameObject,M.runHistory.gameObject}) do
        active(target,show)
      end
      if show then M:RefreshRunJournal() end
    end,
  })
end
