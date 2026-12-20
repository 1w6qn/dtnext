local Context=assert(DTNEXT_CONTEXT)
function DTNEXT_UI_BATTLE_BUFFS(M,U,C,pages)
  local perPage=8
  local groups={'all','global','card','unit'}
  local groupNames={'全部','全局／词条','编队卡牌','在场干员'}
  local labels={global='全局',rune='词条',deck='编队',card='卡牌',unit='在场'}
  local plugin=function() return Context.plugin('battle-buffs') end
  local function filtered()
    local p=plugin()
    local data=p and p.data
    local rows={}
    if data then
      local group=groups[M.buffFilter]
      for _,r in ipairs(data.rows) do if group=='all' or r.group==group then rows[#rows+1]=r end end
    end
    return rows,data,p
  end
  local function reset() M.buffFilter=1;M.buffOffset=0;M.buffMessage=nil end
  reset()
  pages:register('combat-buffs',{
    name='入场增益',full=true,reset=reset,
    modeDescription='首次进入战斗时采样：全局效果、词条、本方编队与已在场干员。未部署干员不显示在场效果。',
    fields={'buffSummary','buffBox','buffTargets','buffDetails'},buttons={'buffButtons'},
    build=function(X,W,_,A)
      local split=math.floor(W*.30)
      M.buffSummary=U.label('BuffSummary',X,245,W,26,13,'muted',A.MiddleLeft)
      M.buffBox=U.box('BuffBox',X,274,W,232,'terminal')
      M.buffTargets=U.label('BuffTargets',X+10,282,split-14,215,13,'text')
      M.buffDetails=U.label('BuffDetails',X+split,282,W-split-10,215,13,'text')
      for _,l in ipairs({M.buffSummary,M.buffTargets,M.buffDetails}) do
        l.supportRichText=false;l.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
        l.horizontalOverflow=CS.UnityEngine.HorizontalWrapMode.Overflow
      end
      local function button(key,offset,width,title,fn)
        return U.button('Buff'..key,X+offset,525,width,36,title,function()
          M.buffMessage=nil
          local ok,err=pcall(fn)
          if not ok then M.buffMessage=tostring(err) end
          M.dirty=true;M.nextRefresh=0
        end,{size=14})
      end
      M.buffButtons={
        button('Enable',0,109,'启用／停用',function()
          local mgr,p=C.manager(),plugin()
          if not mgr or not p then error('入场增益模块未就绪',0) end
          local cfg=mgr:Get('battle-buffs') or {}
          local ok,err=mgr:SetOption('battle','buffsEnabled',not cfg.enabled)
          if not ok then error(err or '配置未保存',0) end
        end),
        button('Filter',117,122,'切换范围',function()
          M.buffFilter=M.buffFilter%#groups+1;M.buffOffset=0
        end),
        button('Prev',247,83,'上一页',function() M.buffOffset=math.max(0,M.buffOffset-perPage) end),
        button('Next',338,83,'下一页',function()
          local rows=filtered()
          if M.buffOffset+perPage<#rows then M.buffOffset=M.buffOffset+perPage end
        end),
        button('Copy',429,141,'复制快照 JSON',function()
          local p=plugin()
          if not p or not p.data then error('还没有战斗快照',0) end
          CS.UnityEngine.GUIUtility.systemCopyBuffer=DTNEXT_BATTLE.json(p.data)
          M.buffMessage=p.data.live and '已复制本场增益采样' or '已复制全部入场效果'
        end),
      }
    end,
    paint=function(show)
      for _,l in ipairs({M.buffSummary,M.buffBox,M.buffTargets,M.buffDetails}) do U.active(l.gameObject,show) end
      for _,b in ipairs(M.buffButtons) do U.active(b.go,show) end
      if not show then return end
      local rows,data,p=filtered()
      local maxPage=math.max(1,math.ceil(#rows/perPage))
      M.buffOffset=math.min(M.buffOffset,(maxPage-1)*perPage)
      local summary
      if data then
        summary=string.format('%s | %s | %d 项 | %d/%d 页%s%s',((p and (not p.controller or not DTNEXT_BATTLE.get(p.controller,'isPlaying') or DTNEXT_BATTLE.get(p.controller,'isFinished'))) and '上次采样 · ' or '')..(data.live and ('R'..data.round..' 本场增益') or (data.stageId or '本场战斗')),
          groupNames[M.buffFilter],#rows,M.buffOffset/perPage+1,maxPage,
          not data.live and data.late and ' | 较晚采样' or '',#data.issues>0 and ' | 部分数据未读取' or '')
      elseif p and p.enabled then summary='等待进入战斗'
      else summary='请先启用战斗辅助和入场增益' end
      U.text(M.buffSummary,C.compact(M.buffMessage or (p and p.error) or summary,100))
      local targets,details={'范围／干员'},{'效果 ID  ·  层数、采样时剩余时间及来源（如有）'}
      for i=M.buffOffset+1,math.min(#rows,M.buffOffset+perPage) do
        local r=rows[i]
        targets[#targets+1]=C.compact(labels[r.kind]..(r.target and ' · '..r.target or ''),14)
        local extra=(r.stacks and (' ×'..r.stacks) or '')..
          (r.remaining and string.format(' %.1fs',r.remaining) or '')..
          (r.source and (' ← '..C.compact(r.source,9)) or '')
        details[#details+1]=C.compact(r.key or '无原生标识',32)..extra
      end
      U.text(M.buffTargets,table.concat(targets,'\n'));U.text(M.buffDetails,table.concat(details,'\n'))
    end,
  })
end
