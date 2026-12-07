-- One proposal on the battle thread. The live port returns data; only the legacy port writes its own queue.
local function newPolicy(controller, level, flags, limits, live)
  local side, map = controller.playerSide, controller.map
  local clock, time = CS.Torappu.Battle.BattleController, CS.UnityEngine.Time
  local json = CS.Newtonsoft.Json.JsonConvert
  local pending, retry, logType
  if not live then
    local replay = controller.replayController
    pending = replay:GetType():GetField('m_pendingLogs', flags):GetValue(replay)
    retry = replay:GetType():GetField('m_readyLogs', flags):GetValue(replay)
    logType = pending:GetType():GetGenericArguments()[0]
    assert(clock.fixedFrameCnt == 0 and pending.Count == 0 and retry.Count == 0, 'policy needs an empty tick-zero queue')
  end
  local function size(xs) return assert(xs.Count or xs.Length or xs.count, 'native collection count unavailable') end
  local function now() return time.realtimeSinceStartupAsDouble * 1000000 end
  local function direction(dr, dc)
    if math.abs(dc) >= math.abs(dr) then return dc >= 0 and 1 or 3 end
    return dr >= 0 and 2 or 0
  end

  -- Static defensive squares use only the native map and route endpoints. No wave times or commands.
  local goals, seen, groundExits = {}, {}, {}
  local walk = CS.Torappu.MotionMode.WALK
  for i = 0, math.min(size(level.routes), 128) - 1 do
    local route = level.routes[i]
    if route then
      local start, goal = route.startPosition, route.endPosition
      local dr, dc = start.row - goal.row, start.col - goal.col
      local key = goal.row * 128 + goal.col
      if (dr ~= 0 or dc ~= 0) and not seen[key] and #goals < 12 then
        seen[key] = #goals + 1
        goals[#goals + 1] = {row=goal.row, col=goal.col, dr=dr, dc=dc}
      end
      if seen[key] and route.motionMode == walk then groundExits[key] = seen[key] end
    end
  end
  local splitLanes = false
  for _, a in ipairs(goals) do
    for _, b in ipairs(goals) do
      if groundExits[a.row * 128 + a.col] and groundExits[b.row * 128 + b.col]
        and math.abs(a.row-b.row) + math.abs(a.col-b.col) >= 3 then splitLanes = true end
    end
  end
  assert(#goals > 0, 'no native defensive route endpoint')
  local sites = {}
  for _, goal in ipairs(goals) do
    local ranked = {}
    for dr = -3, 3 do
      for dc = -3, 3 do
        local d = math.abs(dr) + math.abs(dc)
        local row, col = goal.row + dr, goal.col + dc
        if d > 0 and d <= 4 and row >= 0 and col >= 0 and row < map.height and col < map.width then
          local tile = map:GetTile(row, col)
          if tile then
            local dot = dr * goal.dr + dc * goal.dc
            local score = d * 32 - dot / (math.abs(goal.dr) + math.abs(goal.dc))
            ranked[#ranked + 1] = {tile=tile, row=row, col=col, score=score, facing=direction(goal.dr, goal.dc)}
          end
        end
      end
    end
    table.sort(ranked, function(a,b)
      if a.score ~= b.score then return a.score < b.score end
      if a.row ~= b.row then return a.row < b.row end
      return a.col < b.col
    end)
    sites[#sites + 1] = ranked
  end

  local decisions, wholeSkipped, idle, timedOut, depleted, faults = 0, 0, 0, 0, 0, 0
  local submitted, firstIdle, firstError = {}, nil, nil
  local issuedSkills, inFlight = {}, nil
  local reserveCards, previousCost, costChangedAt = {}, nil, 0
  local function isReserve(card)
    local key = card.uniqueId
    if reserveCards[key] == nil then
      local branch = card.data.subProfessionData
      local id = branch and branch.subProfessionId
      reserveCards[key] = id == 'merchant' or id == 'executor'
    end
    return reserveCards[key]
  end
  local workStop, timeStop = {}, {}
  local deadline, remaining, totalUs, maxUs = 0, 0, 0, 0
  local buckets, edges = {}, {10,25,50,100,250,500,1000,2000,4000,8000,16000,32000}
  local function check()
    remaining = remaining - 1
    if remaining < 0 then error(workStop, 0) end
    if now() >= deadline then error(timeStop, 0) end
  end
  local function make(tick, op, data, row, col, facing, dp, cost)
    check()
    if live then
      return {tick=tick,op=op,uid=data.uniqueId,charId=data.id,row=row,col=col,facing=facing,
        dp=dp,cost=cost}
    end
    local at = clock.fixedPlayTime:AsFloat()
    local raw = string.format('{"timestamp":%s,"op":%d,"direction":%d,"pos":{"row":%d,"col":%d},"signiture":{"uniqueId":%u,"charId":%s}}',
      json.SerializeObject(at), op, facing, row, col, data.uniqueId, json.SerializeObject(data.id))
    local command = json.DeserializeObject(raw, logType)
    local witness = string.format('{"sequence":%d,"decisionTick":%d,"dp":%d,"cost":%d,"ready":true,"proposal":%s}',
      #submitted + 1, tick, dp, cost, raw)
    return command, witness
  end
  -- Allocate the next ground defender using only live units and their current routes.
  local lowland = CS.Torappu.TileData.HeightType.LOWLAND
  local roles = CS.Torappu.ProfessionCategory
  local function guardExit(units, enemies, target)
    local guarded, distance, approaching = {}, {}, {}
    for i = 0, size(units) - 1 do
      check()
      local u = units[i]
      if u and u.isAlive and u.playerSide == side and u.blockCnt > 0 then
        local pos = u.rootTile
        if pos and pos.heightType == lowland then
          for j, goal in ipairs(goals) do
            check()
            if math.abs(pos.row-goal.row) + math.abs(pos.col-goal.col) <= 2 then guarded[j] = true end
          end
        end
      end
    end
    if not next(guarded) then return target end
    for i = 0, math.min(size(enemies), 32) - 1 do
      check()
      local enemy = enemies[i]
      local pos = enemy and enemy.isAlive and enemy.rootTile
      if pos then
        local cursor = enemy.cursor
        local route = (cursor and cursor.route) or enemy.originRoute
        if route and route.motionMode == walk then
          local goal = route.data.endPosition
          local j = groundExits[goal.row * 128 + goal.col]
          local d = math.abs(pos.row-goal.row) + math.abs(pos.col-goal.col)
          if j and d < (distance[j] or math.huge) then distance[j], approaching[j] = d, pos end
        end
      end
    end
    local best, score = target, math.huge
    for offset = 0, #goals - 1 do
      check()
      local j = 1 + (target-1+offset) % #goals
      local g = goals[j]
      if groundExits[g.row * 128 + g.col] then
        -- A covered exit with an enemy one tile away can still outrank a quiet opening.
        local priority = math.min(distance[j] or 6, 6) + (guarded[j] and 4 or 0)
        if priority < score then best, score = j, priority end
      end
    end
    return best, approaching[best]
  end
  local function choose(tick)
    check()
    if not live and (pending.Count ~= 0 or retry.Count ~= 0) then return nil end
    local money = controller:GetCost(side)
    if money ~= previousCost then previousCost, costChangedAt = money, tick end
    local units, hasReadySkill = controller.unitManager.characters, false
    for i = 0, size(units) - 1 do
      check()
      local u = units[i]
      if u and u.isAlive and u.playerSide == side and u.data and u.data.uniqueId >= 2147483648 then
        local skill = u.skill
        local uid = u.data.uniqueId
        if skill and skill.spEnough and not skill.isAffecting and skill.owner and skill:IsOpTriggerable(side) then
          hasReadySkill = true
          if issuedSkills[uid] ~= u then
            local pos = u.gridPosition or u.rootTile
            local command, witness = make(tick, 2, u.data, pos.row, pos.col, 0, money, 0)
            return command, witness, u
          end
        else
          issuedSkills[uid] = nil
        end
      end
    end
    local cards, available, reserves = controller:GetDeck(side).cards, {}, {}
    for i = 0, size(cards) - 1 do
      check()
      local card = cards[i]
      if card and card.uniqueId >= 2147483648 and card.readyToSpawn and card.cost <= money then
        local group = isReserve(card) and reserves or available
        group[#group + 1] = card
      end
    end
    if #available == 0 and #reserves == 0 then return nil, not hasReadySkill and money end
    -- Follow the enemy closest to an exit. Native readiness and placement are checked again on this tick.
    local enemies, closest, target, threat = controller.unitManager.enemies, math.huge, 1, nil
    for i = 0, math.min(size(enemies), 32) - 1 do
      check()
      local enemy = enemies[i]
      local pos = enemy and enemy.isAlive and enemy.rootTile
      if pos then
        for j, goal in ipairs(goals) do
          check()
          local dist = math.abs(pos.row-goal.row) + math.abs(pos.col-goal.col)
          if dist < closest then closest, target, threat = dist, j, pos end
        end
      end
    end
    -- A merchant consumes future DP, and an executor may need redeploying. Preserve a
    -- near-affordable standing unit unless an enemy is at the exit or income has stalled.
    local gap = math.huge
    if #reserves > 0 and closest > 1 and tick - costChangedAt < 90 then
      for i = 0, size(cards) - 1 do
        check()
        local card = cards[i]
        if card and card.uniqueId >= 2147483648 and card.cost > money
          and card.readyToSpawnWithoutCheckCost and not isReserve(card) then
          gap = math.min(gap, card.cost - money)
        end
      end
    end
    for _, card in ipairs(reserves) do
      if gap > card.cost then available[#available + 1] = card end
    end
    local guardTarget, guardThreat
    for _, card in ipairs(available) do
      local chosen, incoming = target, threat
      if splitLanes then
        local role = card.data.profession
        if role == roles.PIONEER or role == roles.WARRIOR or role == roles.TANK or role == roles.SPECIAL then
          if not guardTarget then guardTarget, guardThreat = guardExit(units, enemies, target) end
          chosen = guardTarget
          if chosen ~= target or guardThreat then incoming = guardThreat end
        end
      end
      for offset = 0, #goals - 1 do
        for _, site in ipairs(sites[1+(chosen-1+offset)%#goals]) do
          check()
          if card:CheckBuildable(site.tile, true, true, false) then
            local facing = site.facing
            if incoming and (incoming.row ~= site.row or incoming.col ~= site.col) then
              facing = direction(incoming.row-site.row, incoming.col-site.col)
            end
            return make(tick, 0, card.data, site.row, site.col, facing, money, card.cost)
          end
        end
      end
    end
  end
  local liveActions=0
  local function step(tick)
    if decisions >= limits.decisions or #submitted + liveActions >= limits.actions or firstError then
      wholeSkipped = wholeSkipped + 1
      return
    end
    local start = now()
    decisions = decisions + 1
    deadline, remaining = start + limits.tickUs, limits.work
    local ok, cmd, detail, skillOwner = pcall(choose, tick)
    local elapsed = now() - start
    if not ok and cmd ~= workStop and cmd ~= timeStop then
      faults, firstError = faults + 1, tostring(cmd):sub(1,256)
    elseif elapsed >= limits.tickUs or (not ok and cmd == timeStop) then
      timedOut = timedOut + 1
    elseif not ok then
      depleted = depleted + 1
    elseif cmd and live then
      liveActions=liveActions+1
      if skillOwner then issuedSkills[cmd.uid]=skillOwner end
    elseif cmd then
      pending:Enqueue(cmd)
      submitted[#submitted + 1] = detail
      inFlight = cmd
      if skillOwner then issuedSkills[cmd.signiture.uniqueId] = skillOwner end
    else
      idle = idle + 1
      if detail and not firstIdle then
        firstIdle = string.format('{"tick":%d,"dp":%d,"affordableReadyCards":0,"triggerableSkills":0}', tick, detail)
      end
    end
    elapsed = now() - start
    totalUs, maxUs = totalUs + elapsed, math.max(maxUs,elapsed)
    local i=1
    while edges[i] and elapsed>edges[i] do i=i+1 end
    buckets[i]=(buckets[i] or 0)+1
    if live then
      if firstError then return nil,firstError end
      if ok and elapsed<limits.tickUs then return cmd end
    end
  end
  -- A deferred replay command belongs to the old observation. Consume only our own ticket.
  local function receipt(tick)
    if not inFlight then return end
    local queued = pending.Count + retry.Count
    assert(queued <= 1, 'unexpected native commands during realtime decision')
    if queued == 1 then
      local op = pending.Count == 1 and pending:Peek() or retry[0]
      assert(op.timestamp == inFlight.timestamp and op.signiture.uniqueId == inFlight.signiture.uniqueId
        and op.op == inFlight.op and op.pos.row == inFlight.pos.row and op.pos.col == inFlight.pos.col,
        'deferred command does not match realtime ticket')
      if pending.Count == 1 then pending:Dequeue() else retry:RemoveAt(0) end
    end
    -- Preserve the opening budget on the first deployment. A card returning after
    -- a confirmed deployment can reinforce again through the ordinary deck order.
    local uid = inFlight.signiture.uniqueId
    if queued == 0 and reserveCards[uid] and json.SerializeObject(inFlight.op) == '0' then
      reserveCards[uid] = false
    end
    submitted[#submitted] = submitted[#submitted]:sub(1,-2)..string.format(',"receiptTick":%d,"accepted":%s}', tick, tostring(queued==0))
    inFlight = nil
  end
  local function report()
    local counts={}
    for i=1,#edges+1 do counts[i]=buckets[i] or 0 end
    return string.format('{"decisions":%d,"wholeSkipped":%d,"noProposal":%d,"wallTimeout":%d,"workExhausted":%d,"errors":%d,"firstError":%s,"noReadyWitness":%s,"elapsedTotalUs":%.3f,"maxUs":%.3f,"bucketUpperUs":[%s],"bucketCounts":[%s],"submitted":[%s]}',
      decisions,wholeSkipped,idle,timedOut,depleted,faults,firstError and json.SerializeObject(firstError) or 'null',
      firstIdle or 'null',totalUs,maxUs,table.concat(edges,','),table.concat(counts,','),table.concat(submitted,','))
  end
  if live then
    return {step=step, confirm=function(cmd)
      if cmd.op==0 and reserveCards[cmd.uid] then reserveCards[cmd.uid]=false end
    end}
  end
  return {step=step, receipt=receipt, report=report}
end

if DTNEXT_BATTLE then DTNEXT_TICK_POLICY=newPolicy end
return newPolicy
