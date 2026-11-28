-- Trusted, explicitly activated Lua packages may supply text for this standard view.
function DTNEXT_UI_LOCAL(M,U,C,pages)
  local current,rows,view=1,{},nil
  local nextRefresh=0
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
    view=panel and manager:LocalPanel(panel.id) or nil
  end
  local function move(delta)
    current=math.max(1,math.min(#rows,current+delta))
    sync(true)
    M.dirty=true; M.nextRefresh=0
  end
  pages:register('local-panels',{
    name='本地插件',watermark='LOCAL',section='PLUGINS  ·  本地插件',full=true,
    description='查看已显式加载的本地插件面板。安装或更新不会自动启用代码。',
    fields={'localPanelBox','localPanelTitle','localPanelText'},buttons={'localPanelButtons'},
    build=function(X,CW,W,A)
      M.localPanelBox=U.terminal('LocalPanels',X,208,CW,312,'yellow')
      M.localPanelTitle=U.label('LocalPanelTitle',X+16,220,CW-32,32,16,'yellow',A.MiddleLeft)
      M.localPanelText=U.label('LocalPanelText',X+16,262,CW-32,248,14,'text',A.UpperLeft)
      local truncate=CS.UnityEngine.VerticalWrapMode.Truncate
      M.localPanelTitle.supportRichText=false; M.localPanelTitle.verticalOverflow=truncate
      M.localPanelText.supportRichText=false; M.localPanelText.verticalOverflow=truncate
      M.localPanelButtons={
        U.button('LocalPanelsPrevious',X,532,160,38,'‹  上一个插件',function() move(-1) end),
        U.button('LocalPanelsNext',X+172,532,160,38,'下一个插件  ›',function() move(1) end),
        U.button('LocalPanelsRead',X+344,532,160,38,'刷新面板',function() move(0) end,{style='light'}),
      }
    end,
    paint=function(show)
      for _,widget in ipairs({M.localPanelBox,M.localPanelTitle,M.localPanelText}) do U.active(widget.gameObject,show) end
      for _,btn in ipairs(M.localPanelButtons) do U.active(btn.go,show) end
      if not show then nextRefresh=0; return end
      sync(false)
      local panel=rows[current]
      U.active(M.localPanelButtons[1].go,current>1)
      U.active(M.localPanelButtons[2].go,current<#rows)
      U.text(M.localPanelTitle,panel and (string.format('%d/%d  %s · %s',current,#rows,panel.id,view and view.title or panel.version)) or '暂无本地插件面板')
      U.text(M.localPanelText,view and table.concat(view.lines,'\n') or '显式加载提供 panel() 的本地 Lua 包后，面板会显示在这里。')
    end,
  })
end
