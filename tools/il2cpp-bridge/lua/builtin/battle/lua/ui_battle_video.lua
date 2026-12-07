function DTNEXT_UI_BATTLE_VIDEO(M,U,C,pages)
  local errorText
  local function current()
    if not DTNEXT_BATTLE_VIDEO then return {error='请更新客户端桥'} end
    local ok,value=pcall(DTNEXT_BATTLE_VIDEO.status,DTNEXT_BATTLE_VIDEO)
    return ok and value or {error=tostring(value)}
  end
  pages:register('combat-video',{
    name='作战视频',watermark='VIDEO',section='COMBAT  ·  作战视频',full=true,
    description='录制当前战斗或正在播放的原生录像，直接生成可播放的视频。',
    fields={'videoTitle','videoDetail','videoPath'},buttons={'videoControls'},
    reset=function()errorText=nil end,
    build=function(X,W,_,A)
      M.videoTitle=U.label('VideoTitle',X,224,W,40,25,'text',A.MiddleLeft)
      M.videoDetail=U.label('VideoDetail',X,277,W,70,15,'muted',A.UpperLeft)
      M.videoPath=U.label('VideoPath',X,358,W,67,14,'muted',A.UpperLeft)
      M.videoPath.supportRichText=false
      M.videoDetail.supportRichText=false
      local function button(id,x,w,caption,fn)
        local b
        b=U.button('BattleVideo'..id,x,440,w,39,caption,function()
          if not b.ready then return end
          local ok,e=pcall(fn)
          errorText=not ok and tostring(e) or nil
          M.dirty=true; M.nextRefresh=0
        end)
        return b
      end
      M.videoControls={
        record=button('Record',X,186,'开始录制',function()
          local manager=C.manager()
          local battle=manager and manager:Get('battle')
          if battle and not battle.enabled then
            local ok,reason=manager:SetEnabled('battle',true)
            assert(ok,reason)
            return
          end
          local video=assert(DTNEXT_BATTLE_VIDEO,'请更新客户端桥')
          if video.session then video:stop('已停止录制') else video:start(); M:SetVisible(false) end
        end),
        copy=button('Copy',X+195,170,'复制视频路径',function()
          local state=current()
          assert(state.path,'视频尚未导出')
          CS.UnityEngine.GUIUtility.systemCopyBuffer=state.path
          U.text(M.videoDetail,'路径已复制')
        end),
      }
    end,
    paint=function(show)
      for _,field in ipairs({'videoTitle','videoDetail','videoPath'}) do U.active(M[field].gameObject,show) end
      local b=M.videoControls
      for _,button in pairs(b) do U.active(button.go,show) end
      if not show then return end
      local s=current()
      local manager=C.manager()
      local battle=manager and manager:Get('battle')
      local needsEnable=battle and not battle.enabled
      local title=s.recording and '正在录制' or (s.active and '正在保存视频…'
        or (s.path and '视频已导出' or '录制这场战斗'))
      local detail=errorText or s.error
      if not detail then
        if s.recording then detail='关闭插件面板后继续录制。退出本场会自动结束。'
        elseif s.path then
          local seconds=(s.frames or 0)/15
          detail=string.format('AVI · %.1f 秒 · 画面无声轨%s',seconds,s.capped and ' · 已达到容量上限' or '')
        elseif s.active then detail='正在写入视频索引，完成后可复制路径。'
        elseif needsEnable then detail='需要先启用战斗插件。'
        else detail='进入本机私服的单人战斗后开始录制。仅记录游戏画面，不录音。' end
      end
      if s.path and s.note and not errorText then detail=detail..'。'..s.note end
      U.text(M.videoTitle,title); U.text(M.videoDetail,detail); U.text(M.videoPath,s.path or '')
      b.record.ready=s.recording or s.canStart or (needsEnable and not s.active)
      U.text(b.record.label,s.recording and '停止并保存' or (needsEnable and '启用战斗插件' or '开始录制'))
      U.restyle(b.record,b.record.ready and 'primary' or 'off')
      b.copy.ready=s.path~=nil; U.restyle(b.copy,b.copy.ready and 'normal' or 'off')
    end,
  })
end
