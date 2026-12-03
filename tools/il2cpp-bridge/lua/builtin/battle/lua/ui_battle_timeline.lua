function DTNEXT_UI_BATTLE_TIMELINE(M,U,C,pages)
  local perPage=5
  local offset,selectedId,sessionId,feedback,failed=0,nil,nil,nil,false
  local function reset()
    offset,selectedId,sessionId,feedback,failed=0,nil,nil,nil,false
  end
  local function view()
    local plugin=(DTNEXT_PLUGINS or {})['battle-timeline']
    if not plugin then return {message='战斗时间线模块未就绪'} end
    local ok,data=pcall(plugin.view,plugin)
    if not ok then return {message='读取时间线失败：'..tostring(data)} end
    if type(data)~='table' then return {message='战斗时间线数据未就绪'} end
    if sessionId~=data.sessionId then
      reset()
      sessionId=data.sessionId
    end
    return data,plugin
  end
  local function pointById(data,id)
    if id==nil then return nil end
    for _,point in ipairs(data.points or {}) do
      if point.id==id then return point end
    end
  end
  local function canAct(data)
    return data.available and not data.busy and data.canAct~=false
  end
  local function action(kind)
    local data,plugin=view()
    if not canAct(data) then return end
    local pointId
    if kind~='save' then
      local point=pointById(data,selectedId)
      if not point then return end
      pointId=point.id
    end
    local ok,message=plugin:action(kind,pointId)
    if not ok then error(message or '时间线操作失败',0) end
    feedback=message
  end
  local function ready(button,enabled,style)
    button.ready=enabled
    U.restyle(button,enabled and (style or 'normal') or 'off')
  end
  local fields={'timelineSummary','timelineStatus','timelineList','timelineEmpty','timelinePage'}
  pages:register('combat-timeline',{
    name='战斗时间线',watermark='TIMELINE',section='COMBAT  ·  战斗时间线',full=true,reset=reset,
    description='暂停后可将当前帧保存为检查点。选中检查点可以穿梭，也可以从该帧新建分支。',
    fields=fields,buttons={'timelineRows','timelineControls'},
    build=function(X,W,_,A)
      M.timelineSummary=U.label('TimelineSummary',X,208,W,28,15,'text',A.MiddleLeft)
      M.timelineStatus=U.label('TimelineStatus',X,240,W,30,13,'muted',A.MiddleLeft)
      M.timelineList=U.box('TimelineList',X,274,W,214,'terminal')
      M.timelineEmpty=U.label('TimelineEmpty',X,274,W,214,15,'muted',A.MiddleCenter)
      M.timelinePage=U.label('TimelinePage',X,494,W-200,30,13,'muted',A.MiddleLeft)
      M.timelineStatus.supportRichText=false
      M.timelineStatus.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      U.text(M.timelineEmpty,'暂无检查点')

      local function button(id,x,y,w,h,label,fn,align)
        local control
        control=U.button('Timeline'..id,x,y,w,h,label,function()
          if not control.ready then return end
          feedback,failed=nil,false
          local ok,err=pcall(fn,control)
          if not ok then feedback,failed='操作失败：'..tostring(err),true end
          M.dirty=true
          M.nextRefresh=0
        end,{size=14,align=align})
        control.label.supportRichText=false
        return control
      end
      M.timelineRows={}
      for i=1,perPage do
        M.timelineRows[i]=button('Point'..i,X+10,285+(i-1)*39,W-20,34,'',function(row)
          local data=view()
          if pointById(data,row.pointId) then selectedId=row.pointId end
        end,A.MiddleLeft)
      end
      local width=math.floor((W-24)/4)
      local controls={}
      controls.toggle=button('Toggle',X,533,width,36,'启用时间线',function()
        local mgr=C.manager()
        local cfg=mgr and mgr:Get('battle-timeline')
        local data,plugin=view()
        if not cfg or not plugin or data.busy then return end
        local ok,message=mgr:SetOption('battle','timelineEnabled',not cfg.enabled)
        if not ok then error(message or '配置未保存',0) end
      end)
      controls.save=button('Save',X+width+8,533,width,36,'保存当前帧',function() action('save') end)
      controls.jump=button('Jump',X+2*(width+8),533,width,36,'穿梭到检查点',function() action('jump') end)
      controls.fork=button('Fork',X+3*(width+8),533,width,36,'新建分支并穿梭',function() action('fork') end)
      controls.prev=button('Prev',X+W-184,494,88,30,'上一页',function()
        offset=math.max(0,offset-perPage)
      end)
      controls.next=button('Next',X+W-88,494,88,30,'下一页',function()
        local data=view()
        if offset+perPage<#(data.points or {}) then offset=offset+perPage end
      end)
      M.timelineControls=controls
    end,
    paint=function(show)
      for _,key in ipairs(fields) do
        if key~='timelineEmpty' then U.active(M[key].gameObject,show) end
      end
      local controls,rows=M.timelineControls,M.timelineRows
      for _,button in pairs(controls) do U.active(button.go,show) end
      if not show then
        U.active(M.timelineEmpty.gameObject,false)
        for _,row in ipairs(rows) do U.active(row.go,false) end
        return
      end

      local data,plugin=view()
      local points=data.points or {}
      local pageCount=math.max(1,math.ceil(#points/perPage))
      offset=math.min(offset,(pageCount-1)*perPage)
      local selected=pointById(data,selectedId)
      if not selected then selectedId=nil end
      U.active(M.timelineEmpty.gameObject,#points==0)
      for i,row in ipairs(rows) do
        local point=points[offset+i]
        row.pointId=point and point.id
        U.active(row.go,point~=nil)
        ready(row,point~=nil,row.pointId==selectedId and 'light' or 'tab')
        if point then
          local elapsed=type(point.time)=='number' and string.format('    |    %.2f 秒',point.time) or ''
          U.text(row.label,string.format('检查点 %s    |    分支 %s    |    第 %s 帧%s',
            tostring(point.id),tostring(point.branchId),tostring(point.tick),elapsed))
        end
      end
      U.text(M.timelineSummary,string.format('当前分支 %s    |    当前帧 %s    |    %d 个检查点',
        tostring(data.branchId or '—'),tostring(data.tick or '—'),#points))
      U.text(M.timelinePage,string.format('第 %d / %d 页    |    %s',math.floor(offset/perPage)+1,pageCount,
        selected and ('选中检查点 '..tostring(selected.id)) or '未选中检查点'))

      local mgr=C.manager()
      local cfg=mgr and mgr:Get('battle-timeline')
      local status=data.busy and (data.message or '穿梭进行中…') or (failed and feedback) or data.message or feedback
      if not status then
        if not (cfg and cfg.enabled) then status='战斗时间线已停用'
        elseif not data.available then status='等待进入战斗'
        elseif data.canAct==false then status='请暂停战斗后操作' end
      end
      U.text(M.timelineStatus,C.compact(status,144))
      U.text(controls.toggle.label,cfg and cfg.enabled and '停用时间线' or '启用时间线')
      ready(controls.toggle,cfg and plugin and not data.busy,cfg and cfg.enabled and 'normal' or 'primary')
      ready(controls.save,canAct(data) and data.canSave~=false,'primary')
      ready(controls.jump,canAct(data) and selected~=nil)
      ready(controls.fork,canAct(data) and selected~=nil)
      ready(controls.prev,offset>0)
      ready(controls.next,offset+perPage<#points)
    end,
  })
end
