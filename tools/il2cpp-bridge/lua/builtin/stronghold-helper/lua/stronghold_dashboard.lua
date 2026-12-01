-- Plain dashboard text, kept separate from native UI construction.
local D={waveRowsPerPage=7}
local function num(value,format) return type(value)=='number' and string.format(format or '%.0f',value) or '—' end
local function label(value,limit)
  value=tostring(value or '—'):gsub('[%c]',' ')
  -- Truncate on UTF-8 boundaries; the native Text also has bounded wrapping.
  local out,at={},1
  for _=1,limit or 22 do
    if at>#value then return table.concat(out) end
    local b=value:byte(at); local size=b<128 and 1 or (b<224 and 2 or (b<240 and 3 or 4))
    out[#out+1]=value:sub(at,at+size-1); at=at+size
  end
  return table.concat(out)..(at<=#value and '…' or '')
end
local sides={ally='我方',enemy='敌方',uncertain='假设敏感',timeout='超时未分胜负',mutual='同归于尽'}
function D.format(view)
  if not view or not view.available then
    return '卫戍协议辅助\n'..label(view and view.reason or '等待只读快照',42)..
      '\n\n进入自己的卫戍棋盘后启用。\n仅在交战中估算当前存活单位。',
      '预测边界\n简化普攻消耗战，不是原生战斗回放。\n不提供未经校准的胜率。\n不会自动操作、花费资源或修改随机数。',
      view and view.reason or '等待卫戍协议场景'
  end
  local snapshot=view.snapshot or {}; local economy=snapshot.economy or {}; local round=snapshot.roundStatus or {}
  local left={'回合 '..num(snapshot.round)..'  ·  '..label(snapshot.activityId,24),
    '生命 '..num(economy.hp)..'  ·  金币 '..num(economy.coins)..'  ·  商店 Lv.'..num(economy.shopLevel),
    '部署上限 '..num(economy.deploymentLimit)..'  ·  已漏 '..num(round.escaped)..'  ·  扣血 '..num(round.lostHp),
    '回合剩余敌人 '..num(round.remaining)..' / '..num(round.total),''}
  local counts={ally=0,enemy=0}; local shown=0
  for _,unit in ipairs(snapshot.units or {}) do counts[unit.side]=(counts[unit.side] or 0)+1 end
  left[#left+1]='当前存活  我方 '..counts.ally..' / 敌方 '..counts.enemy
  for _,unit in ipairs(snapshot.units or {}) do
    if shown<6 then
      left[#left+1]=(unit.side=='ally' and '友 ' or '敌 ')..label(unit.name,12)..'  HP '..num(unit.hp)
      shown=shown+1
    end
  end
  if #(snapshot.units or {})>shown then left[#left+1]='其余单位请复制快照查看' end
  local p=view.prediction or {}; local right={'当前交战结果估算（低可信度）'}
  if view.stale then right[#right+1]='快照已过期，请刷新后查看估算。'
  elseif not p.available then right[#right+1]=label(p.reason or '当前无法估算',38)
  else
    right[#right+1]=p.winner=='ally' and '各假设均偏向我方清除当前敌方'
      or (p.winner=='enemy' and '各假设均偏向敌方清除当前我方' or (sides[p.winner] or '无法判断'))
    local names={physical='未知全物理',arts='未知全法术',baseline='已知类型',unfavorable='我方不利假设',favorable='我方有利假设'}
    for _,scenario in ipairs(p.scenarios or {}) do
      right[#right+1]=(names[scenario.id] or label(scenario.name,10))..'：'..
        (sides[scenario.winner] or '未完成')..' '..num(scenario.elapsedSeconds,'%.1f')..'s'
    end
  end
  right[#right+1]=''; right[#right+1]='只估算已生成单位的普攻消耗。'
  right[#right+1]='未识别攻击 '..num(snapshot.unknownAttackCount)..' 个，分物／法假设。'
  right[#right+1]='技能倍率、技能释放、羁绊触发未覆盖。'
  right[#right+1]='不模拟位移、射程、阻挡、漏怪及后续波次。'
  right[#right+1]='不能据此断言卫戍回合的实际胜负。'
  local status='只读快照 '..num(view.ageSeconds,'%.1f')..' 秒前  ·  '..(snapshot.playing and '交战中' or '非交战阶段')
  if view.stale then status=status..'  ·  快照已过期，请刷新' end
  return table.concat(left,'\n'),table.concat(right,'\n'),status
end

function D.formatWaves(view,selectedRound,selectedPage)
  local waves=view and view.waves
  if not waves or not waves.available or view.stale or not waves.rounds or #waves.rounds==0 then
    local reason=view and view.stale and '清单已过期，请刷新。'
      or (waves and waves.reason) or (view and view.reason) or '等待本局敌波清单'
    return '出怪预览\n'..reason,'本地卫戍协议\n进入棋盘后读取本局已生成的敌波清单。',reason
  end
  local rounds=waves.rounds
  local index=1
  while index<#rounds and rounds[index].round<(selectedRound or waves.currentRound) do index=index+1 end
  local wave=rounds[index]
  local left={'普通回合出怪  ·  当前回合 '..num(waves.currentRound)}
  local start=math.max(1,math.min(index-4,#rounds-8))
  for i=start,math.min(start+8,#rounds) do
    local row=rounds[i]
    left[#left+1]=(i==index and '▶  ' or '     ')..'第 '..num(row.round)..' 回合   '..num(row.total)..' 个敌人'..(row.relation=='current' and '  当前' or '  后续')
  end

  local totals,groups={},{}
  for _,action in ipairs(wave.actions) do
    local group=totals[action.enemyKey]
    if not group then
      group={key=action.enemyKey,name=action.name,count=0}
      totals[action.enemyKey]=group; groups[#groups+1]=group
    end
    group.count=group.count+action.count
  end
  table.sort(groups,function(a,b)
    if a.count~=b.count then return a.count>b.count end
    return a.key<b.key
  end)
  local pageCount=math.max(1,math.ceil(#groups/D.waveRowsPerPage))
  local page=math.max(1,math.min(selectedPage or 1,pageCount))
  local rows={}
  for i=(page-1)*D.waveRowsPerPage+1,math.min(page*D.waveRowsPerPage,#groups) do
    rows[#rows+1]=groups[i]
  end
  return table.concat(left,'\n'),'第 '..num(wave.round)..' 回合  ·  '..num(wave.total)..' 个敌人',
    '本局已生成清单  ·  '..num(view.ageSeconds,'%.1f')..' 秒前',
    rounds[index-1] and rounds[index-1].round,rounds[index+1] and rounds[index+1].round,
    {round=wave.round,rows=rows,page=page,pageCount=pageCount}
end
function D.formatTeammates(view,selectedSeat)
  if not view or not view.players then
    return '队友状态\n'..label(view and view.reason or '等待队友监控',32),
      '只读监控\n仅使用客户端已同步的队友状态。','队友监控'
  end
  local index=1
  for i,p in ipairs(view.players) do if p.seat==selectedSeat then index=i; break end end
  local p=view.players[index]
  local left={'队友 '..num(p.seat)..'  ·  第 '..num(view.round)..' 回合',
    (p.connection or '连接状态未知')..'  /  '..(p.state or '进度未知'),
    '生命 '..num(p.hp)..'  /  商店等级 '..num(p.shopLevel)}
  if p.board then
    left[#left+1]='棋子 '..num(p.board.count)..'  /  已装装备 '..num(p.board.equipped)
    left[#left+1]='生效盟约 '..num(p.board.bonds)
  else
    left[#left+1]='整备详情：请在游戏中观战该队友。'
  end
  local t=p.totals
  left[#left+1]='已观察到的变化'
  left[#left+1]='准备 '..num(t.ready or 0)..'  /  商店等级 +'..num(t.level or 0)..'  /  连接 '..num(t.connection or 0)
  left[#left+1]='新增 '..num(t.added or 0)..'  /  移除 '..num(t.removed or 0)
  left[#left+1]='位置／朝向 '..num(t.moved or 0)..'  /  装备 '..num(t.gear or 0)
  local right={'最近的状态变化'}
  for _,event in ipairs(p.events) do
    right[#right+1]='R'..num(event.round)..'  '..event.label..(event.count>1 and ' ×'..num(event.count) or '')
  end
  if #right==1 then right[#right+1]='未观察到变化。' end
  local nextSeat=#view.players>1 and view.players[index%#view.players+1].seat or nil
  return table.concat(left,'\n'),table.concat(right,'\n'),
    '只统计本页打开后观察到的变化，不等同于完整操作日志。',nextSeat
end

DTNEXT_STRONGHOLD_DASHBOARD=D
return D
