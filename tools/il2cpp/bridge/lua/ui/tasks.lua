-- Task review belongs to the existing settings content area. Only these local
-- callbacks can approve a proposal or acknowledge the result of a prior action.
function DTNEXT_UI_TASKS(M,U,C,pages)
  local T=DTNEXT_TASKS
  local ticket,pick,showCatalog,displayed,notice=nil,1,false,nil,nil
  local labels={proposed='提议',queued='排队',submitted='已提交',executing='客户端执行',
    awaiting='待核对',confirmed='最终确认',unconfirmed='未能确认',stopping='取消中',
    cancelled='已取消',expired='已过期',failed='未完成',handoff='转人工'}
  local function refresh(text)
    notice=text;M.dirty=true;M.nextRefresh=0
  end
  local function select(delta)
    displayed=nil
    local list=T.receipts().rows
    local at=#list
    for i,row in ipairs(list) do if row.ticket==ticket then at=i;break end end
    if showCatalog then
      local n=#T.catalog().actions
      pick=(pick-1+delta)%n+1
    elseif #list>0 then ticket=list[(at-1+delta)%#list+1].ticket end
    refresh()
  end
  local function act(cancel)
    if M.selected~='task-queue' or not M.visible or not displayed then return end
    if showCatalog then
      if cancel then return end
      local row,why=T.propose(displayed.id)
      if row then ticket=row.ticket;showCatalog=false end
      displayed=nil
      return refresh(why)
    end
    local current=T.receipts(displayed.ticket).rows[1]
    if not current or current.status~=displayed.status then return refresh('状态已改变，请重新核对') end
    local ok,why
    if current.status=='awaiting' or cancel then ok,why=T.review(current.ticket,not cancel)
    else ok,why=T.confirm(current.ticket) end
    displayed=nil
    refresh(why)
  end
  local function takeover()
    if M.selected~='task-queue' or not M.visible then return end
    local ok,why
    if T.manual and not T.receipts().busy then ok,why=T.allowDrafts() else ok,why=T.takeover() end
    refresh(why)
  end
  pages:register('task-queue',{
    name='任务队列',full=true,
    description='手动与 AI 共用动作目录。点击确认才提交；提交不等于成功，切档仍由你在桌面完成。',
    fields={'queueSurface','queueHeading','queueBody','queueNotice'},buttons={'queueControls'},
    build=function(X,CW,W,A)
      M.queueSurface=U.terminal('PlayerTasks',X,208,CW,312,'yellow')
      M.queueHeading=U.label('TaskTitle',X+16,218,CW-32,32,17,'yellow',A.MiddleLeft)
      M.queueBody=U.label('TaskBody',X+16,260,CW-32,198,15,'text',A.UpperLeft)
      M.queueNotice=U.label('TaskNotice',X+16,466,CW-32,45,14,'muted',A.UpperLeft)
      for _,el in ipairs({M.queueHeading,M.queueBody,M.queueNotice}) do
        el.supportRichText=false;el.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      end
      local width=math.floor((CW-40)/6)
      local function button(i,title,fn)
        return U.button('PlayerTaskAction'..i,X+(i-1)*(width+8),532,width,38,title,fn,{size=14,pad=4})
      end
      M.queueControls={
        button(1,'‹ 上一项',function()select(-1)end),
        button(2,'下一项 ›',function()select(1)end),
        button(3,'动作目录',function()showCatalog=not showCatalog;displayed=nil;refresh()end),
        button(4,'确认提交',function()act(false)end),
        button(5,'取消',function()act(true)end),
        button(6,'人工接管',takeover)}
    end,
    paint=function(show)
      for _,el in ipairs({M.queueSurface,M.queueHeading,M.queueBody,M.queueNotice}) do U.active(el.gameObject,show) end
      local btn=M.queueControls
      for _,b in ipairs(btn) do U.active(b.go,show) end
      if not show then displayed=nil;notice=nil;return end
      if M.openTaskTicket then
        ticket=M.openTaskTicket;M.openTaskTicket=nil;showCatalog=false;notice=nil
      end
      local result=T.receipts()
      local rows=result.rows
      local list=showCatalog and T.catalog().actions or rows
      local at=showCatalog and pick or #rows
      if not showCatalog then
        for i,row in ipairs(rows) do if row.ticket==ticket then at=i;break end end
      end
      local r=list[at]
      displayed=r
      if not showCatalog then ticket=r and r.ticket end
      U.text(btn[3].label,showCatalog and '返回队列' or '动作目录')
      U.text(btn[6].label,result.manual and not result.busy and '允许新草案' or '人工接管')
      for i=1,2 do U.active(btn[i].go,#list>1) end
      local pending=r and (r.status=='proposed' or r.status=='queued')
      local awaiting=r and r.status=='awaiting'
      U.active(btn[4].go,(showCatalog or pending or awaiting) and true or false)
      U.active(btn[5].go,(pending or awaiting) and true or false)
      U.text(btn[4].label,showCatalog and '生成草案' or awaiting and '已核对结果'
        or (r and r.kind=='handoff') and '查看下一步' or (r and r.id=='recruit') and '原生页确认' or '确认提交')
      U.text(btn[5].label,awaiting and '无法核对' or '取消')
      if r then
        local source=showCatalog and '动作目录' or ('#'..r.ticket..'  '..r.source..' / '..(labels[r.status] or r.status))
        U.text(M.queueHeading,string.format('%d/%d    %s    ·    %s  /  %s',at,#list,source,r.area,r.title))
        local lines={'前置  '..r.prerequisite,'影响  '..(r.preview or r.impact),'手动  '..r.nextStep}
        if not showCatalog then
          local history={}
          for _,step in ipairs(r.history) do history[#history+1]=labels[step.status] or step.status end
          lines[#lines+1]='回执  '..table.concat(history,' → ')
          lines[#lines+1]=r.note
        end
        U.text(M.queueBody,table.concat(lines,'\n'))
      else
        U.text(M.queueHeading,'尚无任务')
        U.text(M.queueBody,'打开「动作目录」可手动生成同一份预览，无需连接 AI。\n人工接管会取消未提交的草案，并请求停止当前运行任务。')
      end
      U.text(M.queueNotice,notice or (result.busy and ('当前占用：'..result.busy..'。结束后仍需你确认，不自动重放。'))
        or (result.manual and '人工接管中，不接受 AI 新提议。') or '只保留本次会话最近 32 条记录。过期或失败后不重试。')
    end,
  })
end
