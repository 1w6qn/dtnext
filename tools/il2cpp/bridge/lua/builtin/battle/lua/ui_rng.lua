local Context=assert(DTNEXT_CONTEXT)
function DTNEXT_UI_BATTLE(M,U,C,pages)
  local box,make_image,label,button,tint,clock,text,active,restyle=U.box,U.make_image,U.label,U.button,U.tint,U.clock,U.text,U.active,U.restyle
  local manager,compact=C.manager,C.compact
  local groups={
    {id='control',label='战斗控制与相机',sources={'battle-tools','battle-camera'}},
    {id='enemy',label='敌方血量与详情',sources={'enemy-hp','enemy-inspector'}},
    {id='records',label='统计、存档与采集',sources={'battle-stats','battle-buffs','battle-timeline','battle-truth'}},
    {id='rng',label='随机序列设置',sources={'battle-rng'}},
    {id='deploy',label='训练 · 费用与部署',sources={'battle-training'},training=true},
    {id='formation',label='训练 · 重复部署与编队',training=true,
      keys={'cloneSupport','allowDuplicates','formationSourceSlot','formationCopy'}},
    {id='operators',label='训练 · 干员与技能',training=true,
      keys={'noSp','autoSkill','godMode','atkPercent','attackSpeedPercent','infiniteAmmo'}},
    {id='targeting',label='训练 · 索敌与清场',training=true,
      keys={'devourEnemies','globalRange','airTargeting','trueAoe'}},
    {id='actions',label='训练 · 战场操作',training=true,
      keys={'retreatAll','healAll','buffUnit','spawnEnemy','convertEnemy'}},
  }
  local hud=DTNEXT_UI_HUD_LAYOUT
  local initial=manager()
  local hasStyle=hud and hud.statsSlots and initial and initial.battleMap and initial.battleMap.statsFontSize
  if hasStyle then groups[#groups+1]={id='stats',label='输出统计 · 原位预览'} end
  local sourceGroup,trainingGroup={},{}
  for _,group in ipairs(groups) do
    for _,source in ipairs(group.sources or {}) do sourceGroup[source]=group.id end
    for _,key in ipairs(group.keys or {}) do trainingGroup[key]=group.id end
  end
  local function settingsFor(settings)
    local rows,group={},M.battleGroup
    if not group then return rows end
    for _,row in ipairs(settings) do
      local training=row.source=='battle-training'
      local id=(training and trainingGroup[row.sourceKey]) or sourceGroup[row.source] or 'control'
      if id==group.id or (training and row.sourceKey=='enabled' and group.training) then
        rows[#rows+1]=row
      end
    end
    return rows
  end
  local function selectGroup(group)
    M.battleGroup=group; M.optionPage=0; M.feedback=nil; M.dirty=true; M.nextRefresh=0
  end
  local styleKeys={'statsEnabled','statsFontSize','statsDensity','statsAlign','statsPosition'}
  local styleNames={'统计','字号','行距','对齐','停靠'}
  local function nextStyle(key)
    local mgr=manager()
    if not mgr then return end
    local rule=mgr.battleMap[key]
    if not rule then return end
    local value=mgr:Get('battle')[key]
    if rule.type=='bool' then value=not value
    elseif rule.type=='int' then value=value>=rule.max and rule.min or value+rule.step
    else
      for i,opt in ipairs(rule.options) do
        if opt.value==value then value=rule.options[i%#rule.options+1].value;break end
      end
    end
    local ok,why=mgr:SetOption('battle',key,value)
    if not ok then M:Notify(why,'error') end
    M.dirty=true;M.nextRefresh=0
  end
  local previewFields={'statsSurface','statsAnchor','statsTotal','statsLine'}
  local function preview(show,cfg)
    if not hasStyle then return end
    for _,name in ipairs(previewFields) do active(M[name].gameObject,show) end
    for _,b in ipairs(M.statsControls) do active(b.go,show) end
    if not show then return end
    local mgr=manager()
    local style=mgr:Get('battle-stats') or {}
    local font,line=hud.typography(style)
    local anchor={296,104,416,138}
    local area=hud.place(anchor,{0,0,712,174},{anchor},290,line*2+2,hud.statsSlots(style.position))
    local a=CS.UnityEngine.TextAnchor
    for i,t in ipairs({M.statsTotal,M.statsLine}) do
      active(t.gameObject,area~=nil)
      if area then
        U.place(t.rectTransform,0,1,264+area[1]+2,-(256+174-area[4]+(i-1)*line+2),286,line)
        t.fontSize=font-(i-1)*2
        t.alignment=style.align=='center' and a.MiddleCenter or style.align=='right' and a.MiddleRight or a.MiddleLeft
        t.resizeTextForBestFit=true;t.resizeTextMaxSize=t.fontSize;t.resizeTextMinSize=10
      end
    end
    text(M.detailStatus,'示例数据 · 点击下方选项切换。空间不足时自动避让，不移动原生按钮。')
    for i,key in ipairs(styleKeys) do
      local value=cfg[key]
      local rule=mgr.battleMap[key]
      if rule.type=='bool' then value=value and '开启' or '关闭'
      elseif rule.type=='enum' then
        for _,opt in ipairs(rule.options) do if value==opt.value then value=opt.label;break end end
      end
      text(M.statsControls[i].label,styleNames[i]..' · '..tostring(value))
    end
  end
  function M:RefreshRng()
    if not M.visible or M.selected~='battle' or not M.rngView or clock()<M.nextRng then return end
    M.nextRng=clock()+1
    local plugin=Context.plugin('battle-rng')
    if not plugin or type(plugin.view)~='function' then
      M.rngCache=nil; M.rngError='等待随机序列插件加载'; return
    end
    local ok,result,err=pcall(plugin.view,plugin)
    if not ok or type(result)~='table' then
      M.rngCache=nil; M.rngError=tostring(not ok and result or err or '无法读取随机序列'); return
    end
    M.rngCache=result; M.rngError=nil
  end
  function M:RngAction(key)
    if not M.visible or M.selected~='battle' or not M.rngView then return end
    if key=='refresh' then
      M.rngFeedback=nil; M.nextRng=0; M.dirty=true; M.nextRefresh=0; return
    end
    local cache=M.rngCache or {}
    local write=key=='rngRestore' or key=='rngAdvance' or key=='rngReseed' or key=='rngPaste'
    if not cache.available then M.rngFeedback=cache.message or M.rngError or '当前没有可用的战斗随机序列'
    elseif write and not cache.canEdit then M.rngFeedback='请先暂停战斗，并在战斗设置中允许修改随机序列'
    elseif key=='rngRestore' and not cache.checkpoint then M.rngFeedback='请先保存当前流的检查点'
    else
      local mgr=manager()
      if not mgr or type(mgr.Action)~='function' then M.rngFeedback='等待插件管理器加载'
      else
        local ok,result,err=pcall(mgr.Action,mgr,'battle',key)
        M.rngFeedback=not ok and tostring(result) or tostring(mgr.message or err or (result and '操作完成' or '操作失败'))
      end
    end
    M.nextRng=0; M.dirty=true; M.nextRefresh=0
  end
  function M:PaintRng(show)
    local group=M.battleGroup
    active(M.rngToggle.go,M.selected=='battle' and (not group or group.id=='rng'))
    text(M.rngToggle.label,show and (group and '‹  随机序列设置' or '‹  设置分组') or '随机序列')
    for _,target in ipairs({M.rngSummaryText,M.rngStateText,M.rngLeftText,M.rngRightText}) do active(target.gameObject,show) end
    active(M.rngDetailBox.gameObject,show)
    local cache=M.rngCache or {}
    for _,b in ipairs(M.rngButtons) do
      active(b.go,show)
      local allowed=cache.available and (not b.write or cache.canEdit) and (b.action~='rngRestore' or cache.checkpoint)
      restyle(b,b.action=='refresh' and 'light' or (allowed and 'normal' or 'off'))
    end
    if not show then return end
    local stream=cache.stream=='trivial' and '次要流' or '重要流'
    local modes={double='NextDouble',value='Value（float）',dice='Dice',range='Range（整数）'}
    local operation=modes[cache.mode] or tostring(cache.mode or '调用')
    if cache.mode=='dice' and type(cache.probability)=='number' then operation=operation..string.format(' %.5g%%',cache.probability*100)
    elseif cache.mode=='range' then operation=operation..' ['..tostring(cache.min)..', '..tostring(cache.max)..')' end
    text(M.detailStatus,cache.available and (stream..'  ·  '..(cache.paused and '战斗已暂停' or '战斗进行中')..
      '  ·  '..(cache.canEdit and '允许修改' or '只读')) or '随机序列不可用')
    text(M.rngSummaryText,compact(M.rngError or M.rngFeedback or cache.message or
      ('连续 '..tostring(#(cache.rows or {}))..' 次 '..operation..'；推进按钮 = '..tostring(cache.advanceCount or '—')..' 次 NextDouble'),150))
    text(M.rngStateText,cache.available and compact(tostring(cache.kind or '')..'  ·  游标 '..tostring(cache.cursor or '—')..' / '..
      tostring(cache.cursorP or '—')..'  ·  状态 '..tostring(cache.fingerprint or '—'),170)..string.char(10)..
      string.format('采样时间 %s s  ·  帧 %s  ·  检查点%s',cache.time and string.format('%.3f',cache.time) or '—',
        tostring(cache.frame or '—'),cache.checkpoint and '已保存' or '未保存') or '')
    local left,right={},{}
    if cache.available then
      for i,row in ipairs(cache.rows or {}) do
        if i>12 then break end
        local value=type(row.value)=='boolean' and (row.value and '成功' or '失败') or tostring(row.value)
        local line=string.format('%02d   %s%s',row.index or i,value,row.consumed==false and '  [不消耗]' or '')
        local column=i<=6 and left or right; column[#column+1]=compact(line,95)
      end
    else left[1]=compact(M.rngError or cache.message or '请启用战斗辅助与随机序列查看。',180) end
    text(M.rngLeftText,table.concat(left,string.char(10))); text(M.rngRightText,table.concat(right,string.char(10)))
  end
  local function reset() M.battleGroup=nil; M.rngView=false; M.rngCache=nil; M.rngError=nil; M.rngFeedback=nil; M.nextRng=0 end
  reset()
  local owned={'rngSummaryText','rngStateText','rngLeftText','rngRightText','rngDetailBox','rngToggle','battleGroupBack'}
  local controls={'rngButtons','battleGroupButtons'}
  if hasStyle then
    for _,name in ipairs(previewFields) do owned[#owned+1]=name end
    controls[#controls+1]='statsControls'
  end
  pages:register('battle',{
    reset=reset,
    settingsFor=settingsFor,allowReset=function() return not M.battleGroup end,
    optionCaption=function() return '本组' end,
    descriptionFor=function()
      local group=M.battleGroup
      if M.rngView then return '假定后续使用同一流、同一方法；回退随机流不会回退战场。' end
      if not group then return '选择要调整的设置分组。' end
      if group.training then return group.label..'　·　各训练分组共用「启用战斗训练功能」开关。' end
      if group.id=='control' then return group.label..'　·　按键绑定可在「快捷键设置」中更改。' end
      return group.label
    end,
    fields=owned,buttons=controls,
    active=function() return M.rngView or (M.battleGroup and M.battleGroup.id=='stats') end,
    build=function(X,CW,W,A)
      if hasStyle then
        M.statsSurface=box('StatsSurface',X,256,CW,174,'terminal')
        M.statsAnchor=label('StatsAnchor',X+296,292,120,34,16,'yellow',A.MiddleCenter)
        M.statsTotal=label('StatsTotal',X,340,286,24,18,'white',A.MiddleLeft)
        M.statsLine=label('StatsLine',X,370,286,24,16,'text',A.MiddleLeft)
        text(M.statsAnchor,'击杀  8 / 32')
        text(M.statsTotal,'总伤 2.6k  /  总治疗 420')
        text(M.statsLine,'DPS 80  ·  HPS 12')
        M.statsControls={}
        for i,key in ipairs(styleKeys) do
          M.statsControls[i]=button('StatsStyle'..i,X+(i-1)*144,452,136,44,'',
            function() nextStyle(key) end,{size=14,pad=4})
        end
      end
      M.battleGroupButtons={}
      local width=(CW-12)/2
      for i,group in ipairs(groups) do
        local column=(i-1)%2
        local y=256+math.floor((i-1)/2)*54
        M.battleGroupButtons[i]=button('BattleGroup'..group.id,X+column*(width+12),y,width,46,group.label,
          function() selectGroup(group) end,{align=A.MiddleLeft,pad=18})
      end
      M.battleGroupBack=button('BattleGroupBack',X,532,168,38,'‹  设置分组',function() selectGroup(nil) end,{size=15})
      M.rngToggle=button('RngMode',W-352,112,160,40,'随机序列',function()
        M.rngView=not M.rngView; M.nextRng=0; M.rngFeedback=nil; M.feedback=nil; M.dirty=true; M.nextRefresh=0
      end,{size=16})
      M.rngSummaryText=label('RngSummary',X,250,CW,26,13,'muted',A.MiddleLeft)
      M.rngDetailBox=box('RngDetailBox',X,282,CW,180,'terminal')
      make_image('RngDetailMark',M.rngDetailBox.gameObject.transform,0,1,0,0,CW,2,tint('blue'))
      M.rngStateText=label('RngState',X+16,290,CW-32,36,13,'muted')
      M.rngLeftText=label('RngLeft',X+16,332,(CW-48)/2,122,14,'text')
      M.rngRightText=label('RngRight',X+CW/2+8,332,(CW-48)/2,122,14,'text')
      for _,target in ipairs({M.rngSummaryText,M.rngStateText,M.rngLeftText,M.rngRightText}) do
        target.supportRichText=false; target.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      end
      M.rngButtons={}
      local function rngButton(key,caption,x,y,w,write)
        local b=button('Rng'..key,x,y,w,38,caption,function() M:RngAction(key) end,{size=14})
        b.action=key; b.write=write; M.rngButtons[#M.rngButtons+1]=b; return b
      end
      rngButton('refresh','刷新序列',X,475,169)
      rngButton('rngCheckpoint','保存检查点',X+181,475,169)
      rngButton('rngRestore','恢复检查点',X+362,475,169,true)
      rngButton('rngAdvance','推进原始抽样',X+543,475,169,true)
      rngButton('rngCopy','复制完整状态',X,532,228)
      rngButton('rngReseed','按剪贴板种子重置',X+240,532,230,true)
      rngButton('rngPaste','导入剪贴板状态',X+482,532,230,true)
    end,
    paint=function(show,cfg,selected)
      local group=M.battleGroup
      for _,b in ipairs(M.battleGroupButtons) do active(b.go,selected and not show and not group) end
      local stats=show and group and group.id=='stats' or false
      active(M.battleGroupBack.go,selected and (not show or stats) and group~=nil)
      if show and not stats then M:RefreshRng() end
      M:PaintRng(show and not stats)
      preview(stats,cfg)
    end,
  })
end
