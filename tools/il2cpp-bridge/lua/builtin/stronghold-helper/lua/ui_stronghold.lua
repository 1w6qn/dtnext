function DTNEXT_UI_STRONGHOLD(M,U,C,pages)
  local box,label,button,text,active=U.box,U.label,U.button,U.text,U.active
  local manager=C.manager
  pages:register('stronghold-helper',{
    fields={'strongholdBox','strongholdLeft','strongholdRight'}, buttons={'strongholdButtons','strongholdWaveButtons'},
    active=function() return not M.strongholdSettings end,
    build=function(X,CW,W,A)
      M.strongholdBox=box('StrongholdBox',X,250,CW,270,'terminal')
      M.strongholdLeft=label('StrongholdRoster',X+12,258,CW/2-20,254,14,'text')
      M.strongholdRight=label('StrongholdForecast',X+CW/2+4,258,CW/2-16,254,14,'text')
      M.strongholdLeft.supportRichText=false; M.strongholdRight.supportRichText=false
      M.strongholdButtons={}
      local strongholdWidth=CW/4
      for i,spec in ipairs({{'predict','刷新看板'},{'copy','复制看板数据'},{'waves','出怪预览'},{'settings','插件设置'}}) do
        local key=spec[1]
        M.strongholdButtons[key]=button('Stronghold-'..key,X+(i-1)*strongholdWidth,532,strongholdWidth-8,38,spec[2],function()
          if key=='settings' then M.strongholdSettings=not M.strongholdSettings; M.optionPage=0
          elseif key=='waves' then M.strongholdWaves=true; M.strongholdWaveRound=nil
          elseif manager() then manager():Action('stronghold-helper',key) end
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
      for key,b in pairs(M.strongholdButtons) do
        active(b.go,(show and not strongholdWaves) or (selected and key=='settings' and M.strongholdSettings==true))
      end
      text(M.strongholdButtons.settings.label,M.strongholdSettings and '返回辅助看板' or '插件设置')
      if show then
        local helper=(DTNEXT_PLUGINS or {})['stronghold-helper']
        local ok,view=pcall(function() return helper and helper:view() end)
        if not ok then view={reason=tostring(view)} end
        local left,right,status
        if strongholdWaves then
          if not (view and view.waves and view.waves.available) then M.strongholdWaveRound=nil end
          left,right,status,M.strongholdPreviousRound,M.strongholdNextRound=
            DTNEXT_STRONGHOLD_DASHBOARD.formatWaves(view,M.strongholdWaveRound)
        else
          left,right,status=DTNEXT_STRONGHOLD_DASHBOARD.format(view)
        end
        text(M.strongholdLeft,left); text(M.strongholdRight,right)
        text(M.detailStatus,status)
      end
      for key,b in pairs(M.strongholdWaveButtons) do
        active(b.go,strongholdWaves and (key~='previous' or M.strongholdPreviousRound~=nil)
          and (key~='next' or M.strongholdNextRound~=nil))
      end
    end,
  })
end
