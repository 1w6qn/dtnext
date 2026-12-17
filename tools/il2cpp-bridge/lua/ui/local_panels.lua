-- Trusted, explicitly activated Lua packages may supply text for this standard view.
function DTNEXT_UI_LOCAL(M,U,C,pages)
  local current,rows,view,displayed=1,{},nil,nil
  local nextRefresh,details,feedback=0,false,nil
  local function sync(force)
    local now=U.clock()
    if not force and now<nextRefresh then return end
    nextRefresh=now+1
    local manager=C.manager()
    local id=rows[current] and rows[current].id
    rows=manager and manager:LocalPanelEntries() or {}
    current=math.max(1,math.min(current,#rows))
    if id then
      for i,row in ipairs(rows) do if row.id==id then current=i; break end end
    end
    local panel=rows[current]
    view=panel and not panel.review and not details and manager:LocalPanel(panel.id) or nil
  end
  local function move(delta)
    displayed=nil
    if delta~=0 then details=false;feedback=nil end
    current=math.max(1,math.min(#rows,current+delta))
    sync(true)
    M.dirty=true; M.nextRefresh=0
  end
  local function perform(action)
    local manager,row=C.manager(),rows[current]
    if not manager or not M.visible or M.selected~='local-panels' then return end
    if action~='safe' and displayed~=row then return end
    if not manager.SetLocalSafeMode then feedback='请更新本地插件运行时后重试';move(0);return end
    local ok,message
    if action=='safe' then
      ok,message=manager:SetLocalSafeMode(not manager.localSafe or next(manager.localPlugins)~=nil)
    elseif not row then return
    elseif action=='info' then
      details=not details;feedback=nil;move(0);return
    elseif row.review then
      if action=='primary' and (details or row.review.permitted) then return end
      ok,message=manager:ReviewLocal(row.id,row.review.digest,action=='primary')
    elseif action=='primary' then
      ok,message=manager:UnloadLocal(row.id,row.digest)
    else
      ok,message=manager:RollbackLocal(row.id,row.digest)
    end
    feedback=(ok and '' or '未完成：')..tostring(message or '已停用')
    details=false;move(0)
  end
  local function disclosure(row)
    local request=row.review
    local compare=request and row.access and details
    local a=request and not compare and request.access or row.access
    local lines={}
    if compare then
      lines[#lines+1]='正在查看当前版本的声明，返回新权限后才可允许。'
      lines[#lines+1]='当前版本：'..row.version
      lines[#lines+1]=row.digest
    elseif request then
      lines[#lines+1]=request.permitted and '仅允许这份摘要，请在 5 分钟内重新提交原包。'
        or '待确认 · 新代码尚未执行。请先核对发布者和完整摘要。'
      lines[#lines+1]='新版本：'..request.version..'　当前：'..row.version
      lines[#lines+1]=request.digest
    elseif row.digest then
      lines[#lines+1]=row.digest
    end
    if a then
      lines[#lines+1]='兼容：'..a.compatibility
      lines[#lines+1]='读取：'..a.reads
      lines[#lines+1]='写入：'..a.writes
      if request and row.access and not compare then
        local changed={}
        if row.access.compatibility~=a.compatibility then changed[#changed+1]='兼容版本' end
        if row.access.reads~=a.reads then changed[#changed+1]='读取' end
        if row.access.writes~=a.writes then changed[#changed+1]='写入' end
        if #changed>0 then lines[#lines+1]='声明已变更：'..table.concat(changed,'、')..'。可对照旧版。' end
      end
      lines[#lines+1]='以上为作者声明，不是沙箱限制。仅允许自己信任的本地代码。'
    end
    if row.error and not request then lines[#lines+1]='异常：'..row.error end
    return table.concat(lines,'\n')
  end
  pages:register('local-panels',{
    name='本地插件',full=true,
    description='安装与更新不会自动启用。安全模式停用全部本地包，不更改内置服务与存档。',
    fields={'localPanelBox','localPanelTitle','localPanelText'},buttons={'localPanelButtons'},
    build=function(X,CW,W,A)
      M.localPanelBox=U.terminal('LocalPanels',X,208,CW,312,'yellow')
      M.localPanelTitle=U.label('LocalPanelTitle',X+16,220,CW-32,32,16,'yellow',A.MiddleLeft)
      M.localPanelText=U.label('LocalPanelText',X+16,262,CW-32,248,14,'text',A.UpperLeft)
      local truncate=CS.UnityEngine.VerticalWrapMode.Truncate
      M.localPanelTitle.supportRichText=false; M.localPanelTitle.verticalOverflow=truncate
      M.localPanelText.supportRichText=false; M.localPanelText.verticalOverflow=truncate
      local w=math.floor((CW-40)/6)
      local function control(i,name,title,fn)
        return U.button('LocalPanels'..name,X+(i-1)*(w+8),532,w,38,title,fn,{size=14})
      end
      M.localPanelButtons={
        control(1,'Previous','‹ 上一个',function() move(-1) end),
        control(2,'Next','下一个 ›',function() move(1) end),
        control(3,'Details','权限与错误',function() perform('info') end),
        control(4,'Apply','停用',function() perform('primary') end),
        control(5,'Revert','回滚',function() perform('secondary') end),
        control(6,'Safe','安全模式',function() perform('safe') end),
      }
    end,
    paint=function(show)
      for _,widget in ipairs({M.localPanelBox,M.localPanelTitle,M.localPanelText}) do U.active(widget.gameObject,show) end
      for _,btn in ipairs(M.localPanelButtons) do U.active(btn.go,show) end
      if not show then nextRefresh=0;displayed=nil;return end
      sync(false)
      local panel=rows[current]
      local manager,buttons=C.manager(),M.localPanelButtons
      local request=panel and panel.review
      if request and not panel.access then details=false end
      displayed=panel
      U.active(buttons[1].go,current>1)
      U.active(buttons[2].go,current<#rows)
      U.active(buttons[3].go,panel~=nil and (not request or panel.access~=nil) and manager.SetLocalSafeMode~=nil)
      U.active(buttons[6].go,manager and manager.SetLocalSafeMode~=nil or false)
      U.active(buttons[4].go,panel~=nil and (request and not details and not request.permitted or (not request and panel.digest~=nil)))
      U.active(buttons[5].go,request~=nil or (panel and panel.rollback~=nil) or false)
      U.text(buttons[3].label,request and (details and '返回新权限' or '对照旧版')
        or (details and '插件面板' or '权限与错误'))
      U.text(buttons[4].label,request and '允许此包' or '停用')
      U.text(buttons[5].label,request and '拒绝' or '回滚上一版')
      U.text(buttons[6].label,manager and manager.localSafe and
        (next(manager.localPlugins) and '重试停用' or '退出安全模式') or '安全模式')
      local title=panel and string.format('%d/%d  %s · %s',current,#rows,panel.id,view and view.title or panel.version)
        or (manager and manager.localSafe and '安全模式 · 本地插件均已停用' or '暂无本地插件')
      local body=panel and (view and not panel.error and table.concat(view.lines,'\n') or disclosure(panel))
        or '手动提交本地包后，可在此进行权限确认、故障排查和回滚。'
      U.text(M.localPanelTitle,title)
      U.text(M.localPanelText,feedback and not request and (feedback..'\n'..body) or body)
    end,
  })
end
