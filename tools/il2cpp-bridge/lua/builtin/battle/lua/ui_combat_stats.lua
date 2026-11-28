function DTNEXT_UI_COMBAT_STATS(M,U,C,pages)
  local perPage=8
  local function button(key,x,y,w,title,fn)
    return U.button(key,x,y,w,36,title,function()
      M.combatStatMessage=nil
      local ok,err=pcall(fn)
      if not ok then M.combatStatMessage=tostring(err) end
      M.dirty=true;M.nextRefresh=0
    end,{size=14})
  end
  local function meter()
    local p=(DTNEXT_PLUGINS or {})['battle-stats']
    if not p then error('战斗统计模块未加载',0) end
    return p
  end
  local function fmt(n)
    if n==nil then return '—' end
    if n>=10000000 then return string.format('%.2e',n) end
    return string.format(n>=1000 and '%.0f' or '%.1f',n)
  end
  local function reset()
    M.combatStatOffset=0;M.combatStatOrder='damage';M.combatStatMessage=nil
  end
  reset()
  pages:register('combat-stats',{
    name='输出统计',watermark='STATS',section='COMBAT  ·  战斗统计',full=true,reset=reset,
    modeDescription='统计原生生命值伤害和治疗。平均值按已观测战斗时间，峰值按滑动 1 秒。',
    fields={'combatStatSummary','combatStatBox','combatStatNames','combatStatDamage','combatStatHeal'},buttons={'combatStatButtons'},
    build=function(X,CW,_,A)
      local a=math.floor(CW*.25);local b=math.floor(CW*.38)
      M.combatStatSummary=U.label('CombatStatsSummary',X,245,CW,26,13,'muted',A.MiddleLeft)
      M.combatStatBox=U.box('CombatStatsBox',X,274,CW,232,'terminal')
      M.combatStatNames=U.label('CombatStatsNames',X+10,282,a-14,215,13,'text')
      M.combatStatDamage=U.label('CombatStatsDamage',X+a,282,b-6,215,13,'text')
      M.combatStatHeal=U.label('CombatStatsHeal',X+a+b,282,CW-a-b-10,215,13,'text')
      for _,l in ipairs({M.combatStatSummary,M.combatStatNames,M.combatStatDamage,M.combatStatHeal})do
        l.supportRichText=false;l.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      end
      M.combatStatButtons={
        button('CombatStatsEnable',X,525,109,'启用／停用',function()
          local mgr=C.manager()
          if not mgr then error('插件管理器未就绪',0) end
          local ok,err=mgr:SetOption('battle','statsEnabled',not meter().enabled)
          if not ok then error(err or '配置未保存',0) end
        end),
        button('CombatStatsSort',X+117,525,122,'切换排行',function()
          M.combatStatOrder=M.combatStatOrder=='damage' and 'healing' or 'damage';M.combatStatOffset=0
        end),
        button('CombatStatsPrev',X+247,525,83,'上一页',function()
          M.combatStatOffset=math.max(0,M.combatStatOffset-perPage)
        end),
        button('CombatStatsNext',X+338,525,83,'下一页',function()
          local data=meter():view(M.combatStatOrder,M.combatStatOffset,perPage)
          M.combatStatOffset=data.nextOffset or M.combatStatOffset
        end),
        button('CombatStatsCopy',X+429,525,141,'复制全部 JSON',function()
          local data=meter():view(M.combatStatOrder,0,256)
          CS.UnityEngine.GUIUtility.systemCopyBuffer=DTNEXT_BATTLE.json(data)
          M.combatStatMessage='已复制本局统计'
        end),
      }
    end,
    paint=function(show)
      for _,l in ipairs({M.combatStatSummary,M.combatStatBox,M.combatStatNames,M.combatStatDamage,M.combatStatHeal})do
        U.active(l.gameObject,show)
      end
      for _,b in ipairs(M.combatStatButtons)do U.active(b.go,show) end
      if not show then return end
      local p=(DTNEXT_PLUGINS or {})['battle-stats']
      local data=p and p:view(M.combatStatOrder,M.combatStatOffset,perPage) or {}
      if M.combatStatOffset>0 and #(data.rows or {})==0 then
        M.combatStatOffset=0
        if p then data=p:view(M.combatStatOrder,0,perPage) end
      end
      local summary=data.seconds and string.format('%s  |  %.1fs  |  总伤 %s  |  总治疗 %s  |  %d/%d 页%s',
        (data.status=='finished' and '上场 · ' or '')..(data.stageId or '本场战斗'),data.seconds,fmt(data.damage),fmt(data.healing),math.floor(M.combatStatOffset/perPage)+1,
        math.max(1,math.ceil(data.operators/perPage)),data.partial and '  |  数据不完整' or '')
        or (data.enabled and '等待战斗' or '统计默认关闭；请先启用战斗辅助和输出统计')
      U.text(M.combatStatSummary,C.compact(M.combatStatMessage or data.message or summary,125))
      local names,damage,healing={'干员'},{'伤害 / 占比 / 平均 DPS / 峰值'},{'治疗 / 平均 HPS / 峰值'}
      for _,row in ipairs(data.rows or {})do
        names[#names+1]=C.compact(row.name,16)..(row.token and ' [召]' or '')
        damage[#damage+1]=string.format('%s / %.1f%% / %s / %s',fmt(row.damage),row.damageShare*100,fmt(row.avgDps),fmt(row.peakDps))
        healing[#healing+1]=string.format('%s / %s / %s',fmt(row.healing),fmt(row.avgHps),fmt(row.peakHps))
      end
      U.text(M.combatStatNames,table.concat(names,'\n'));U.text(M.combatStatDamage,table.concat(damage,'\n'))
      U.text(M.combatStatHeal,table.concat(healing,'\n'))
    end,
  })
end
