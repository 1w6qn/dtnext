function DTNEXT_UI_BATTLE_TIMELINE(M,U,C,pages)
  local perPage=5
  local offset,selectedId,sessionId,feedback,failed,confirmId=0,nil,nil,nil,false,nil
  local function reset()
    offset,selectedId,sessionId,feedback,failed,confirmId=0,nil,nil,nil,false,nil
  end
  local function view()
    local plugin=(DTNEXT_PLUGINS or {})['battle-timeline']
    if not plugin then return {message='帧存档模块未就绪'} end
    local ok,data=pcall(plugin.view,plugin)
    if not ok then return {message='帧存档读取失败：'..tostring(data)} end
    if sessionId~=data.sessionId then
      reset()
      sessionId=data.sessionId
    end
    return data,plugin
  end
  local function pointById(data,id)
    for i,point in ipairs(data.points or {}) do
      if point.id==id then return point,i end
    end
  end
  local function ready(button,enabled,style)
    button.ready=enabled
    U.restyle(button,enabled and (style or 'normal') or 'off')
  end
  local function action(kind)
    local data,plugin=view()
    if not plugin or data.busy or data.capturing then return end
    if kind=='pause' then
      if not data.canPause then return end
    elseif not data.canAct then return end
    local id
    if kind=='save' then
      if not data.canSave then return end
    elseif kind~='pause' then
      local point=pointById(data,selectedId)
      if not point then return end
      id=point.id
    end
    if kind=='delete' and confirmId~=id then confirmId=id; return end
    confirmId=nil
    local ok,message=plugin:action(kind,id)
    if not ok then error(message or '存档操作失败',0) end
    if kind=='save' then
      local saved=plugin.points[#plugin.points]
      if saved then selectedId=saved.id; offset=math.floor((#plugin.points-1)/perPage)*perPage end
    elseif kind=='delete' then selectedId=nil end
    feedback=message
  end

  local fields={'frameSummary','frameStatus','frameList','frameEmpty','framePage','framePreviewBox',
    'framePreviewText','frameCaption'}
  pages:register('combat-timeline',{
    name='帧存档',watermark='FRAME SAVE',section='COMBAT  ·  帧存档',full=true,reset=reset,
    description='本机单人演习内保存和读取指定帧。离开本场后不保留。',
    fields=fields,buttons={'frameRows','frameControls'},
    build=function(X,W,_,A)
      local listWidth=math.floor(W*.44)
      local imageX,imageW=X+listWidth+12,W-listWidth-12
      local previewY,previewH=274,214
      M.frameSummary=U.label('FrameSummary',X,208,W,28,15,'text',A.MiddleLeft)
      M.frameStatus=U.label('FrameStatus',X,240,W,30,13,'muted',A.MiddleLeft)
      M.frameList=U.box('FrameList',X,previewY,listWidth,previewH,'terminal')
      M.frameEmpty=U.label('FrameEmpty',X,previewY,listWidth,previewH,15,'muted',A.MiddleCenter)
      M.framePreviewBox=U.box('FramePreviewBox',imageX,previewY,imageW,previewH,'terminal')
      M.framePreviewText=U.label('FramePreviewText',imageX,previewY,imageW,previewH,15,'muted',A.MiddleCenter)
      M.framePage=U.label('FramePage',X,494,listWidth-138,30,13,'muted',A.MiddleLeft)
      M.frameCaption=U.label('FrameCaption',imageX,494,imageW,30,13,'text',A.MiddleCenter)
      M.frameStatus.supportRichText=false
      M.frameStatus.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      U.text(M.frameEmpty,'还没有帧存档')

      local ok,raw=pcall(function()
        local go,rect=U.make_go('FramePreview',M.framePreviewBox.gameObject.transform)
        U.place(rect,.5,.5,0,0,1,1,.5,.5)
        local result=go:AddComponent(typeof(CS.UnityEngine.UI.RawImage))
        result.raycastTarget=false
        return result
      end)
      M.framePreview=ok and raw or nil
      local function button(id,x,y,w,h,label,fn,align)
        local control
        control=U.button('FrameSave'..id,x,y,w,h,label,function()
          if not control.ready then return end
          feedback,failed=nil,false
          local passed,err=pcall(fn,control)
          if not passed then feedback,failed='操作失败：'..tostring(err),true end
          M.dirty=true; M.nextRefresh=0
        end,{size=14,align=align})
        control.label.supportRichText=false
        return control
      end
      M.frameRows={}
      for i=1,perPage do
        M.frameRows[i]=button('Point'..i,X+8,285+(i-1)*39,listWidth-16,34,'',function(row)
          local data=view()
          if pointById(data,row.pointId) then selectedId,confirmId=row.pointId,nil end
        end,A.MiddleLeft)
      end
      local width=math.floor((W-32)/5)
      local controls={}
      controls.toggle=button('Toggle',X,533,width,36,'启用帧存档',function()
        local mgr=C.manager()
        local cfg=mgr and mgr:Get('battle-timeline')
        local data,plugin=view()
        if not cfg or not plugin or data.busy or data.capturing then return end
        if not cfg.enabled and not mgr:Get('battle').enabled then
          local ok,message=mgr:SetEnabled('battle',true)
          if not ok then error(message or '无法启用战斗插件',0) end
        end
        local ok,message=mgr:SetOption('battle','timelineEnabled',not cfg.enabled)
        if not ok then error(message or '配置未保存',0) end
      end)
      controls.save=button('Save',X+width+8,533,width,36,'保存当前帧',function()
        local data=view()
        action(data.canPause and 'pause' or 'save')
      end)
      controls.jump=button('Jump',X+2*(width+8),533,width,36,'读取选中帧',function() action('jump') end)
      controls.fork=button('Fork',X+3*(width+8),533,width,36,'读档并开分支',function() action('fork') end)
      controls.delete=button('Delete',X+4*(width+8),533,width,36,'删除',function() action('delete') end)
      controls.prev=button('Prev',X+listWidth-132,494,62,30,'上页',function()
        offset=math.max(0,offset-perPage); confirmId=nil
      end)
      controls.next=button('Next',X+listWidth-62,494,62,30,'下页',function()
        local data=view()
        if offset+perPage<#(data.points or {}) then offset=offset+perPage; confirmId=nil end
      end)
      M.frameControls=controls
      M.framePreviewSize={w=imageW-12,h=previewH-12}
    end,
    paint=function(show)
      for _,key in ipairs(fields) do
        if M[key] and (not show or (key~='framePreviewText' and key~='frameEmpty')) then
          U.active(M[key].gameObject,show)
        end
      end
      local controls,rows=M.frameControls,M.frameRows
      for _,button in pairs(controls) do U.active(button.go,show) end
      local raw=M.framePreview
      if not show then
        if raw then
          U.active(raw.gameObject,false)
          if raw.texture~=nil then raw.texture=nil end
        end
        for _,row in ipairs(rows) do U.active(row.go,false) end
        return
      end

      local data,plugin=view()
      local points=data.points or {}
      local pageCount=math.max(1,math.ceil(#points/perPage))
      offset=math.min(offset,(pageCount-1)*perPage)
      local selected=pointById(data,selectedId)
      if not selected then selectedId,confirmId=nil,nil end
      U.active(M.frameEmpty.gameObject,#points==0)
      for i,row in ipairs(rows) do
        local point=points[offset+i]
        row.pointId=point and point.id
        U.active(row.go,point~=nil)
        ready(row,point~=nil,row.pointId==selectedId and 'light' or 'tab')
        if point then
          U.text(row.label,string.format('第 %d 帧  ·  %.2f 秒  ·  分支 %d',point.tick,point.time,point.branchId))
        end
      end
      local texture,w,h,preview
      if selected and plugin and raw then texture,w,h,preview=plugin:thumbnail(selected.id) end
      if raw then
        if raw.texture~=texture then
          raw.texture=texture
          if texture then
            local space=M.framePreviewSize
            local ratio=math.min(space.w/w,space.h/h)
            raw.rectTransform.sizeDelta=CS.UnityEngine.Vector2(w*ratio,h*ratio)
          end
        end
        U.active(raw.gameObject,texture~=nil)
      end
      U.active(M.framePreviewText.gameObject,not texture)
      U.text(M.framePreviewText,not selected and '选中一条存档查看画面'
        or (preview=='pending' and '正在截取该帧…' or '此存档没有可用画面，仍可读档'))
      U.text(M.frameCaption,selected and ('第 '..selected.tick..' 帧 · 分支 '..selected.branchId) or '存档画面')
      U.text(M.frameSummary,string.format('当前 %s 帧  ·  分支 %s  ·  存档 %d / %d',
        tostring(data.tick or '—'),tostring(data.branchId or '—'),#points,data.limit or 24))
      U.text(M.framePage,string.format('%d / %d 页',math.floor(offset/perPage)+1,pageCount))

      local mgr=C.manager()
      local cfg=mgr and mgr:Get('battle-timeline')
      local hub=mgr and mgr:Get('battle')
      local enabled=cfg and cfg.enabled and hub and hub.enabled
      local canAct=data.canAct and not data.busy and not data.capturing
      local status=(data.busy and data.message) or (data.capturing and '已保存，正在获取同一帧画面…')
        or (failed and feedback) or (confirmId and selected and ('再次点击确认删除第 '..selected.tick..' 帧'))
        or data.message or feedback
      if not status then
        if not enabled then status='帧存档已停用'
        elseif not data.available then status='请进入本机单人演习'
        elseif data.canPause then status='暂停后可存档和读档'
        elseif #points>=(data.limit or 24) then status='存档已满，删除一条后可以继续保存' end
      end
      U.text(M.frameStatus,C.compact(status,144))
      U.text(controls.toggle.label,enabled and '停用' or '启用帧存档')
      U.text(controls.save.label,data.canPause and '暂停战斗' or '保存当前帧')
      U.text(controls.delete.label,confirmId and '确认删除' or '删除')
      ready(controls.toggle,cfg and plugin and not data.busy and not data.capturing)
      ready(controls.save,not data.busy and not data.capturing and (data.canSave or data.canPause),'primary')
      ready(controls.jump,canAct and selected~=nil)
      ready(controls.fork,canAct and selected~=nil)
      ready(controls.delete,canAct and selected~=nil,confirmId and 'warn' or nil)
      ready(controls.prev,offset>0)
      ready(controls.next,offset+perPage<#points)
    end,
  })
end
