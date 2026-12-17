local Context=assert(DTNEXT_CONTEXT)
function DTNEXT_UI_STRONGHOLD(M,U,C,pages)
  local box,label,button,text,active=U.box,U.label,U.button,U.text,U.active
  local manager=C.manager
  local dashboard=DTNEXT_STRONGHOLD_DASHBOARD
  local rows,pageControls={},{}
  local waveRound,wavePage
  local peerSeat,nextPeer,refreshPeers
  function M:ResetStrongholdView()
    self.strongholdWaves=nil; self.strongholdTeammates=nil; self.strongholdSettings=nil
    self.strongholdWaveRound=nil; self.strongholdPreviousRound=nil; self.strongholdNextRound=nil
    waveRound,wavePage=nil,nil
    peerSeat,nextPeer,refreshPeers=nil,nil,nil
  end
  local function enemyName(key)
    local ok,name=pcall(function() return CS.Torappu.EnemyDB.instance:GetEnemyName(key) end)
    if ok and type(name)=='string' and name~='' then return name:gsub('[%c]',' ') end
  end
  local function enemyIcon(key)
    local ok,sprite=pcall(function() return CS.Torappu.DataConvertUtil.LoadEnemyIcon(key) end)
    if ok and U.alive(sprite) then return sprite end
  end
  local function paintRows(detail)
    for i,row in ipairs(rows) do
      local enemy=detail and detail.rows[i]
      local key=enemy and enemy.key
      if row.key~=key then
        row.key=key
        row.icon.sprite=key and enemyIcon(key) or nil
        row.icon.enabled=row.icon.sprite~=nil
        row.fallbackName=key and not enemy.name and enemyName(key) or nil
      end
      if enemy then
        text(row.name,enemy.name or row.fallbackName or key)
        text(row.count,'×'..enemy.count)
      end
      active(row.go,enemy~=nil)
    end
    local paged=detail and detail.pageCount>1
    active(pageControls.caption.gameObject,paged)
    active(pageControls.previous.go,paged and detail.page>1)
    active(pageControls.next.go,paged and detail.page<detail.pageCount)
    if paged then text(pageControls.caption,detail.page..' / '..detail.pageCount) end
  end
  pages:register('stronghold-helper',{
    fields={'strongholdBox','strongholdLeft','strongholdRight'}, buttons={'strongholdButtons','strongholdWaveButtons','strongholdEnemyRows','strongholdEnemyPageButtons','strongholdTeammateButtons'},
    active=function() return not M.strongholdSettings end,
    build=function(X,CW,W,A)
      M.strongholdBox=box('StrongholdBox',X,250,CW,270,'terminal')
      M.strongholdLeft=label('StrongholdRoster',X+12,258,CW/2-20,254,14,'text')
      M.strongholdRight=label('StrongholdForecast',X+CW/2+4,258,CW/2-16,254,14,'text')
      M.strongholdLeft.supportRichText=false; M.strongholdRight.supportRichText=false
      local rx,rw=X+CW/2+4,CW/2-16
      M.strongholdEnemyRows=rows
      for i=1,dashboard.waveRowsPerPage do
        local y=282+(i-1)*27
        local plate=box('StrongholdEnemyRow'..i,rx,y,rw,25,i%2==0 and 'surface' or 'terminal')
        local parent=plate.gameObject.transform
        local icon=U.make_image('EnemyPortrait',parent,0,1,2,-1,24,24,U.tint('white'))
        icon.preserveAspect=true
        local align=CS.UnityEngine.TextAnchor
        local _,mask=U.make_go('EnemyNameClip',parent)
        U.place(mask,0,1,31,0,rw-81,25)
        mask.gameObject:AddComponent(typeof(CS.UnityEngine.UI.RectMask2D))
        local name=U.make_text('EnemyName',mask,0,1,0,0,rw-81,25,14,U.tint('text'),align.MiddleLeft)
        name.supportRichText=false
        name.horizontalOverflow=CS.UnityEngine.HorizontalWrapMode.Overflow
        local count=U.make_text('EnemyCount',parent,0,1,rw-48,0,44,25,14,U.tint('yellow'),align.MiddleRight)
        rows[i]={go=plate.gameObject,icon=icon,name=name,count=count}
      end
      pageControls.caption=label('StrongholdEnemyPage',rx+68,480,rw-136,28,13,'muted',CS.UnityEngine.TextAnchor.MiddleCenter)
      pageControls.previous=button('StrongholdEnemyPagePrev',rx,480,64,28,'前一页',function()
        wavePage=math.max(1,(wavePage or 1)-1); M.dirty=true; M.nextRefresh=0
      end,{size=13,pad=4})
      pageControls.next=button('StrongholdEnemyPageNext',rx+rw-64,480,64,28,'后一页',function()
        wavePage=(wavePage or 1)+1; M.dirty=true; M.nextRefresh=0
      end,{size=13,pad=4})
      M.strongholdEnemyPageButtons={pageControls.previous,pageControls.next}
      M.strongholdButtons={}
      local strongholdWidth=CW/5
      for i,spec in ipairs({{'predict','刷新看板'},{'copy','复制看板数据'},{'waves','出怪预览'},{'teammates','队友监控'},{'settings','插件设置'}}) do
        local key=spec[1]
        M.strongholdButtons[key]=button('Stronghold-'..key,X+(i-1)*strongholdWidth,532,strongholdWidth-8,38,spec[2],function()
          if key=='settings' then M.strongholdSettings=not M.strongholdSettings; M.optionPage=0
          elseif key=='teammates' then M.strongholdTeammates=true; peerSeat,nextPeer,refreshPeers=nil,nil,true
          elseif key=='waves' then M.strongholdWaves=true; M.strongholdWaveRound=nil; waveRound,wavePage=nil,nil
          elseif manager() then manager():Action('stronghold-helper',key) end
          M.dirty=true; M.nextRefresh=0
        end,{size=15})
      end
      M.strongholdTeammateButtons={}
      local peerWidth=CW/3
      for i,spec in ipairs({{'back','返回交战估算'},{'next','切换队友'},{'refresh','刷新队友数据'}}) do
        local key=spec[1]
        M.strongholdTeammateButtons[key]=button('Stronghold-Teammates-'..key,X+(i-1)*peerWidth,532,peerWidth-8,38,spec[2],function()
          if key=='back' then M.strongholdTeammates=false
          elseif key=='next' then peerSeat=nextPeer
          else refreshPeers=true end
          M.dirty=true; M.nextRefresh=0
        end,{size=15})
      end
      M.strongholdWaveButtons={}
      local waveWidth=CW/5
      for i,spec in ipairs({{'back','返回交战估算'},{'previous','上一回合'},{'next','下一回合'},
        {'predict','刷新清单'},{'copy','复制看板数据'}}) do
        local key=spec[1]
        M.strongholdWaveButtons[key]=button('Stronghold-Waves-'..key,X+(i-1)*waveWidth,532,waveWidth-8,38,spec[2],function()
          if key=='back' then M.strongholdWaves=false
          elseif key=='previous' then M.strongholdWaveRound=M.strongholdPreviousRound
          elseif key=='next' then M.strongholdWaveRound=M.strongholdNextRound
          elseif manager() then manager():Action('stronghold-helper',key) end
          M.dirty=true; M.nextRefresh=0
        end,{size=15})
      end
    end,
    paint=function(show,cfg,selected)
      active(M.strongholdBox.gameObject,show)
      active(M.strongholdLeft.gameObject,show); active(M.strongholdRight.gameObject,show)
      local strongholdWaves=show and M.strongholdWaves==true
      local teammates=show and M.strongholdTeammates==true
      for key,b in pairs(M.strongholdButtons) do
        active(b.go,(show and not strongholdWaves and not teammates) or (selected and key=='settings' and M.strongholdSettings==true))
      end
      text(M.strongholdButtons.settings.label,M.strongholdSettings and '返回辅助看板' or '插件设置')
      local detail
      if show then
        local helper=Context.plugin('stronghold-helper')
        local ok,view=pcall(function()
          if not helper then return {reason='等待卫戍协议辅助加载'} end
          if teammates then
            if not helper.teammates then return {reason='请先更新客户端桥'} end
            return helper:teammates(refreshPeers)
          end
          return helper:view()
        end)
        refreshPeers=nil
        if not ok then view={reason=tostring(view)} end
        local left,right,status
        if teammates then
          left,right,status,nextPeer=dashboard.formatTeammates(view,peerSeat)
        elseif strongholdWaves then
          if not (view and not view.stale and view.waves and view.waves.available) then
            M.strongholdWaveRound=nil; waveRound,wavePage=nil,nil
          end
          left,right,status,M.strongholdPreviousRound,M.strongholdNextRound,detail=
            dashboard.formatWaves(view,M.strongholdWaveRound,wavePage)
          if detail and waveRound~=detail.round and (wavePage or 1)~=1 then
            left,right,status,M.strongholdPreviousRound,M.strongholdNextRound,detail=
              dashboard.formatWaves(view,M.strongholdWaveRound,1)
          end
          waveRound,wavePage=detail and detail.round,detail and detail.page
        else
          left,right,status=dashboard.format(view)
        end
        text(M.strongholdLeft,left); text(M.strongholdRight,right)
        text(M.detailStatus,status)
      end
      paintRows(detail)
      for key,b in pairs(M.strongholdTeammateButtons) do
        active(b.go,teammates and (key~='next' or nextPeer~=nil))
      end
      for key,b in pairs(M.strongholdWaveButtons) do
        active(b.go,strongholdWaves and (key~='previous' or M.strongholdPreviousRound~=nil)
          and (key~='next' or M.strongholdNextRound~=nil))
      end
    end,
  })
end
