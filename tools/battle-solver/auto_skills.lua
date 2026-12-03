-- Candidate generation only. The ordinary worker replays the resulting Journal independently.
return function(controller, selected, destination, flags, extraBudget, lastSecond, deployOnReady, redeploy,
    emergencySkills, notBefore, stanceSkills, reserves, guardEnemies, guardSkills, tokenTiles, owners, protectedTypes,
    relocateDeployments, nightLighting, deployAnyReady, stageTool, stageToolTiles, skillTargets)
  emergencySkills, notBefore, stanceSkills, reserves = emergencySkills or {}, notBefore or {}, stanceSkills or {}, reserves or {}
  guardEnemies, guardSkills = guardEnemies or {}, guardSkills or {}
  tokenTiles, owners = tokenTiles or {}, owners or {}
  stageToolTiles = stageToolTiles or {}
  skillTargets = skillTargets or {}
  local watchSkillTargets = next(skillTargets) ~= nil
  protectedTypes = protectedTypes or {}
  local watchProtected = next(protectedTypes) ~= nil
  local watchHealth = next(emergencySkills) ~= nil
  local firstSkillAt = math.huge
  for id in pairs(selected) do firstSkillAt = math.min(firstSkillAt, notBefore[id] or 0) end
  local lastProtected, hitCells, hitCellCount = {}, {}, 0
  local protectedSeen = {}
  local firstLifeLoss
  local visitCells, visitList, origins = {}, {}, {}
  local side = controller.playerSide
  local sent, declined, waiting = 0, 0, {}
  local skillTickets, skillRetryAt = {}, {}
  local replay = controller.replayController
  local pending = assert(replay:GetType():GetField('m_pendingLogs', flags)):GetValue(replay)
  local retry = assert(replay:GetType():GetField('m_readyLogs', flags)):GetValue(replay)
  local logType = pending:GetType():GetGenericArguments()[0]
  local json = CS.Newtonsoft.Json.JsonConvert
  local ordered, nextPlanned = {}, 1
  local templates, sequence, deployed, nextAttempt = {}, {}, {}, {}
  local replacements, reserveCount, rejected, inFlight = 0, 0, 0, nil
  local tokenCount, tokenCards, tokenEvidence = 0, {}, {}
  local stageDeployCount, stageCards, stageCardEvidence = 0, {}, {}
  local tokenRetreats = {}
  local relocatedDeploys = {}
  local recentHealth, stanceOwner = {}, {}
  local phaseState, phaseEvents, guardOrder, guardUntil = {}, {}, {}, -1
  for id in pairs(guardEnemies) do guardOrder[#guardOrder + 1] = id end
  table.sort(guardOrder)
  local refillEnabled = redeploy or #reserves > 0 or #tokenTiles > 0
  if refillEnabled then
    for _, spec in ipairs(reserves) do
      templates[spec.id], sequence[#sequence + 1] = spec, spec.id
    end
    local originals = pending:ToArray()
    for i = 0, originals.Length - 1 do
      local op = originals[i]
      if json.SerializeObject(op.op) == '0' then
        local id = op.signiture.charId
        if not templates[id] then sequence[#sequence + 1] = id end
        templates[id] = {id=id,key=op.signiture.uniqueId,row=op.pos.row,col=op.pos.col,
          direction=json.SerializeObject(op.direction)}
      end
    end
  end
  if deployOnReady then
    for i = 1, pending.Count do
      local op = pending:Dequeue()
      ordered[i] = {op=op, deployKey=json.SerializeObject(op.op) == '0' and op.signiture.uniqueId}
    end
  end
  local function size(list)
    return assert(list.Count or list.Length or list.count, 'native collection count unavailable')
  end
  local function write(path, data)
    assert(#data <= 2 * 1024 * 1024, 'solver observation too large')
    local f = assert(io.open(path .. '.partial', 'wb'))
    assert(f:write(data)); assert(f:close()); assert(os.rename(path .. '.partial', path))
  end
  local function extraCount() return sent + replacements + reserveCount + tokenCount + #tokenRetreats + stageDeployCount end
  local function witnessToken(key, id, host)
    if not tokenCards[key] then
      tokenCards[key] = true
      tokenEvidence[#tokenEvidence + 1] = string.format('{"charId":%s,"uniqueId":%u,"ownerCharId":%s,"ownerUniqueId":%u}',
        json.SerializeObject(id), key, json.SerializeObject(owners[host]), host)
    end
  end
  local function releaseBlockingToken(head, at, pos)
    if head.released or extraCount() >= extraBudget then return end
    local units, blocker = controller.unitManager.characters, nil
    for i = 0, size(units) - 1 do
      local unit = units[i]
      local cell = unit and unit.isAlive and (unit.gridPosition or unit.rootTile)
      if cell and cell.row == pos.row and cell.col == pos.col then
        local data = unit.data
        if blocker or unit.playerSide ~= side or not unit.manuallyWithdrawable or not data or not data.isToken
          or data.id:sub(1, 6) ~= 'token_' or data.uniqueId >= 2147483648
          or not owners[data.tokenOrHostUniqueId] or data.tokenOrHostKey ~= owners[data.tokenOrHostUniqueId] then return end
        blocker = data
      end
    end
    if not blocker then return end
    local row, col, key, id = pos.row, pos.col, blocker.uniqueId, blocker.id
    local raw = string.format('{"timestamp":%s,"op":1,"direction":0,"pos":{"row":%d,"col":%d},"signiture":{"uniqueId":%u,"charId":%s}}',
      json.SerializeObject(at), row, col, key, json.SerializeObject(id))
    pending:Enqueue(json.DeserializeObject(raw, logType))
    head.released = true
    witnessToken(key, id, blocker.tokenOrHostUniqueId)
    tokenRetreats[#tokenRetreats + 1] = string.format('{"at":%s,"row":%d,"col":%d,"uniqueId":%u}',
      json.SerializeObject(at), row, col, key)
  end
  local function nearestPlacement(card, pos)
    local map = controller.map
    local bestRow, bestCol, distance = nil, nil, math.huge
    for row = 0, math.min(map.height, 128) - 1 do
      for col = 0, math.min(map.width, 128) - 1 do
        local steps = math.abs(row - pos.row) + math.abs(col - pos.col)
        if steps < distance then
          local tile = map:GetTile(row, col)
          if tile and card:CheckBuildable(tile, true, true, false) then
            bestRow, bestCol, distance = row, col, steps
          end
        end
      end
    end
    return bestRow, bestCol, distance
  end
  local function relocateDeploy(at, op, row, col)
    local id = op.signiture.charId
    local raw = string.format('{"timestamp":%s,"op":0,"direction":%s,"pos":{"row":%d,"col":%d},"signiture":{"uniqueId":%u,"charId":%s}}',
      json.SerializeObject(at), json.SerializeObject(op.direction), row, col,
      op.signiture.uniqueId, json.SerializeObject(id))
    local template = templates[id]
    if template then template.row, template.col = row, col end
    relocatedDeploys[#relocatedDeploys + 1] = string.format('{"index":%d,"row":%d,"col":%d}',
      nextPlanned - 1, row, col)
    return json.DeserializeObject(raw, logType)
  end
  local spawn
  local function lightTile(at, cards, tile, pos, money)
    if not nightLighting or not tile or inFlight or extraCount() >= extraBudget then return false end
    local id = 'trap_049_candle'
    if at < (nextAttempt[id] or 0) then return false end
    for i = 0, size(cards) - 1 do
      local card = cards[i]
      local data = card and card.data
      if data and data.id == id and data.isToken and data.tokenOrHostUniqueId == 0
        and (not data.tokenOrHostKey or data.tokenOrHostKey == '') and card.uniqueId < 2147483648
        and card.readyToSpawn and card.cost <= money and card:CheckBuildable(tile, true, true, false) then
        local key = card.uniqueId
        if not stageCards[key] then
          stageCards[key] = true
          stageCardEvidence[#stageCardEvidence + 1] = string.format('{"charId":%s,"uniqueId":%u}',
            json.SerializeObject(id), key)
        end
        spawn(at, card, id, pos.row, pos.col, 0, 'stage')
        return true
      end
    end
    return false
  end
  local function readyOperation(head, at, cards, money)
    local op = head.op
    if head.deployKey then
      local ready = false
      for i = 0, size(cards) - 1 do
        local card = cards[i]
        if card and card.uniqueId == head.deployKey then
          -- Release an occupied square one DP ahead so the two player commands can run in order.
          if card.readyToSpawn or (card.readyToSpawnWithoutCheckCost and card.cost == money + 1) then
            local pos, map = op.pos, controller.map
            if pos.row >= 0 and pos.row < map.height and pos.col >= 0 and pos.col < map.width then
              local tile = map:GetTile(pos.row, pos.col)
              local buildable = tile ~= nil and card:CheckBuildable(tile, true, true, false)
              ready = buildable and card.readyToSpawn and card.cost <= money
              if tile and not buildable and not card.buildCondition:CanBuildOrOverlap(tile, card.data, true) then
                releaseBlockingToken(head, at, pos)
              end
              if relocateDeployments and not ready and pending.Count == 0 and card.readyToSpawn
                and card.cost <= money and at >= (head.nextPlacementScan or 0) then
                head.nextPlacementScan = at + 0.5
                local row, col, distance = nearestPlacement(card, pos)
                -- Save the limited lighting cards when a nearby square already works.
                if distance > 2 and lightTile(at, cards, tile, pos, money) then return end
                if row then op, ready = relocateDeploy(at, op, row, col), true end
              end
            end
          end
          break
        end
      end
      if not ready then return nil end
    elseif at < op.timestamp then
      return nil
    end
    return op
  end
  local function schedulePlanned(at)
    if not ordered[nextPlanned] or pending.Count ~= 0 or retry.Count ~= 0 then return end
    local cards, money = controller:GetDeck(side).cards, controller:GetCost(side)
    for i = nextPlanned, deployAnyReady and #ordered or nextPlanned do
      local head = ordered[i]
      local op = readyOperation(head, at, cards, money)
      if op then
        if i ~= nextPlanned then
          table.remove(ordered, i)
          table.insert(ordered, nextPlanned, head)
        end
        op.timestamp = at
        pending:Enqueue(op)
        nextPlanned = nextPlanned + 1
        return
      end
      if pending.Count ~= 0 then return end
    end
  end
  local function sameTicket(op)
    return op.signiture.uniqueId == inFlight.key and op.timestamp == inFlight.at
      and json.SerializeObject(op.op) == '0' and op.pos.row == inFlight.row and op.pos.col == inFlight.col
  end
  local function settleSkills(at)
    for i = retry.Count - 1, 0, -1 do
      local op = retry[i]
      local ticket = skillTickets[op.signiture.uniqueId]
      if ticket and op.timestamp == ticket.at and json.SerializeObject(op.op) == '2' then
        -- Retrying a transiently rejected candidate skill must not hold the deployment queue.
        if at > ticket.at + 0.12 then
          retry:RemoveAt(i)
          skillTickets[op.signiture.uniqueId] = nil
          waiting[ticket.id] = nil
          skillRetryAt[ticket.id] = at + 0.5
          sent, declined = sent - 1, declined + 1
        end
      end
    end
  end
  local function settleTicket(at)
    if not inFlight or at <= inFlight.at then return end
    -- Only withdraw our optional command if native replay deferred it. Scheduled player logs stay in order.
    local removed = false
    for i = retry.Count - 1, 0, -1 do
      if sameTicket(retry[i]) then retry:RemoveAt(i); removed = true end
    end
    for i = 1, pending.Count do
      local op = pending:Dequeue()
      if sameTicket(op) then removed = true else pending:Enqueue(op) end
    end
    if removed then
      if inFlight.kind == 'token' then tokenCount = tokenCount - 1
      elseif inFlight.kind == 'reserve' then reserveCount = reserveCount - 1
      elseif inFlight.kind == 'stage' then stageDeployCount = stageDeployCount - 1
      else replacements = replacements - 1 end
      rejected = rejected + 1
      nextAttempt[inFlight.id] = at + 2
    elseif inFlight.kind == 'reserve' then
      deployed[inFlight.id] = true
    end
    inFlight = nil
  end
  spawn = function(at, card, id, row, col, direction, kind)
    local raw = string.format('{"timestamp":%s,"op":0,"direction":%s,"pos":{"row":%d,"col":%d},"signiture":{"uniqueId":%u,"charId":%s}}',
      json.SerializeObject(at), direction, row, col, card.uniqueId, json.SerializeObject(id))
    local command = json.DeserializeObject(raw, logType)
    pending:Enqueue(command)
    inFlight = {at=command.timestamp, id=id, key=card.uniqueId, row=row, col=col, kind=kind}
    if kind == 'token' then tokenCount = tokenCount + 1
    elseif kind == 'reserve' then reserveCount = reserveCount + 1
    elseif kind == 'stage' then stageDeployCount = stageDeployCount + 1
    else replacements = replacements + 1 end
  end
  local function deployStageTool(at)
    if not stageTool or #stageToolTiles == 0 or nextPlanned == 1 or inFlight
      or pending.Count > 0 or retry.Count > 0 or extraCount() >= extraBudget
      or at < (nextAttempt[stageTool] or 0) then return end
    local active, wounded = 0, {}
    local units = controller.unitManager.characters
    for i = 0, size(units) - 1 do
      local unit = units[i]
      if unit and unit.isAlive and unit.playerSide == side and unit.data then
        if unit.data.id == stageTool then active = active + 1 end
        local pos = unit.gridPosition or unit.rootTile
        if stageTool == 'trap_087_allady' and pos and owners[unit.data.uniqueId] then
          local hp = unit.hpRatio
          if type(hp) ~= 'number' then hp = hp:AsFloat() end
          if hp < 0.85 then wounded[#wounded + 1] = pos end
        end
      end
    end
    if active >= (stageTool == 'trap_012_mine' and 2 or 1)
      or (stageTool == 'trap_087_allady' and #wounded == 0) then return end
    local cards, money = controller:GetDeck(side).cards, controller:GetCost(side)
    for i = 0, size(cards) - 1 do
      local card = cards[i]
      local data = card and card.data
      if data and data.id == stageTool and data.isToken and data.tokenOrHostUniqueId == 0
        and (not data.tokenOrHostKey or data.tokenOrHostKey == '') and card.uniqueId < 2147483648
        and card.readyToSpawn and card.cost <= money then
        for _, site in ipairs(stageToolTiles) do
          local near = stageTool ~= 'trap_087_allady'
          for _, pos in ipairs(wounded) do
            if math.abs(pos.row - site.row) + math.abs(pos.col - site.col) <= 1 then near = true; break end
          end
          local tile = near and controller.map:GetTile(site.row, site.col)
          if tile and card:CheckBuildable(tile, true, true, false) then
            local key = card.uniqueId
            if not stageCards[key] then
              stageCards[key] = true
              stageCardEvidence[#stageCardEvidence + 1] = string.format('{"charId":%s,"uniqueId":%u}',
                json.SerializeObject(stageTool), key)
            end
            spawn(at, card, stageTool, site.row, site.col, 0, 'stage')
            return
          end
        end
      end
    end
    nextAttempt[stageTool] = at + 0.5
  end
  local function tokenOwner(card, cards)
    local data = card.data
    local key = data.tokenOrHostUniqueId
    if owners[key] then return key end
    for i = 0, size(cards) - 1 do
      local host = cards[i]
      if host and owners[host.uniqueId] and host.data then
        if data.tokenOrHostKey == owners[host.uniqueId]
          or (host.data.tokenOrHostUniqueId == card.uniqueId and host.data.tokenOrHostKey == data.id) then
          return host.uniqueId
        end
      end
    end
  end
  local function refill(at, units)
    local live, occupied = {}, {}
    for i = 0, size(units) - 1 do
      local unit = units[i]
      if unit and unit.isAlive then
        local pos = unit.gridPosition or unit.rootTile
        if pos then occupied[pos.row .. ',' .. pos.col] = true end
        if unit.playerSide == side and unit.data then
          local id = unit.data.id
          if templates[id] and templates[id].key == unit.data.uniqueId then
            deployed[id], live[id] = true, true
          end
        end
      end
    end
    -- The original sequence owns its cards, tiles and DP until its final command is consumed.
    if inFlight or (nextPlanned <= #ordered and not deployAnyReady) or pending.Count > 0 or retry.Count > 0
      or extraCount() >= extraBudget or controller:GetRemainingAvailableCharacterCnt(side) <= 0 then return end
    local cards, money = controller:GetDeck(side).cards, controller:GetCost(side)
    for _, id in ipairs(sequence) do
      local original = templates[id]
      local row, col = original.row, original.col
      local reserve = original.reserve and not deployed[id]
      if nextPlanned > #ordered and (reserve or redeploy and deployed[id]) and not live[id] and row >= 0 and row < controller.map.height
        and col >= 0 and col < controller.map.width and not occupied[row .. ',' .. col] and at >= (nextAttempt[id] or 0) then
        local tile = controller.map:GetTile(row, col)
        for i = 0, size(cards) - 1 do
          local card = cards[i]
          if tile and card and card.uniqueId == original.key and card.readyToSpawn
            and card.cost <= money and card:CheckBuildable(tile, true, true, false) then
            spawn(at, card, id, row, col, original.direction, reserve and 'reserve' or 'redeploy')
            return
          end
        end
      end
    end
    if #tokenTiles == 0 then return end
    for i = 0, size(cards) - 1 do
      local card = cards[i]
      if card and card.data and card.data.isToken and card.uniqueId < 2147483648 and card.data.id:sub(1, 6) == 'token_' then
        local data, key, id = card.data, card.uniqueId, card.data.id
        local host = tokenOwner(card, cards)
        if host then witnessToken(key, id, host) end
        if host and card.readyToSpawn and card.cost <= money and at >= (nextAttempt[id] or 0) then
          for _, site in ipairs(tokenTiles) do
            local row, col = site.row, site.col
            if row < controller.map.height and col < controller.map.width and not occupied[row .. ',' .. col] then
              local tile = controller.map:GetTile(row,col)
              if tile and card:CheckBuildable(tile, true, true, false) then
                spawn(at, card, id, row, col, site.direction, 'token')
                return
              end
            end
          end
        end
      end
    end
  end
  local function emergency(at, units)
    local wounded, hitTogether, critical = 0, 0, false
    local current = {}
    for i = 0, size(units) - 1 do
      local unit = units[i]
      if unit and unit.isAlive and unit.playerSide == side and unit.data then
        local key, hp = unit.data.uniqueId, unit.hpRatio
        if type(hp) ~= 'number' then hp = hp:AsFloat() end
        critical = critical or hp < 0.65
        if hp < 0.82 then wounded = wounded + 1 end
        local previous = recentHealth[key]
        if not previous or previous.owner ~= unit or at - previous.start > 1 then
          previous = {owner=unit, start=at, high=hp}
        end
        previous.high = math.max(previous.high, hp)
        if previous.high - hp >= 0.12 then hitTogether = hitTogether + 1 end
        current[key] = previous
      end
    end
    recentHealth = current
    return critical or wounded >= 2 or hitTogether >= 3
  end
  local function phaseWindow(at)
    if not next(guardEnemies) then return false end
    local enemies, visible = controller.unitManager.allUnits, {}
    for i = 0, size(enemies) - 1 do
      local enemy = enemies[i]
      local id = enemy and tostring(enemy.id)
      if id and guardEnemies[id] then
        local hp = enemy.hpRatio
        if type(hp) ~= 'number' then hp = hp:AsFloat() end
        if hp >= 0 then visible[id] = math.min(visible[id] or 1, hp) end
      end
    end
    for _, id in ipairs(guardOrder) do
      local hp = visible[id]
      if hp then
        local phase = phaseState[id] or {min=1}
        local event
        if not phase.low and hp <= 0.12 then
          phase.low, event = true, 'low'
        elseif not phase.revived and phase.min <= 0.30 and hp >= 0.98 then
          phase.revived, event = true, 'recovered'
        end
        phase.min = math.min(phase.min, hp)
        phaseState[id] = phase
        if event then
          guardUntil = at + 25
          phaseEvents[#phaseEvents + 1] = string.format('{"enemy":%s,"event":%s,"at":%s}',
            json.SerializeObject(id), json.SerializeObject(event), json.SerializeObject(at))
        end
      end
    end
    return at <= guardUntil
  end
  local function protectHit(row, col, at, hp, disappeared)
    local cell = row .. ',' .. col
    local summary = hitCells[cell]
    if not summary and hitCellCount >= 96 then return end
    local hit = {row=row,col=col,at=at,hp=hp,disappeared=disappeared}
    if not summary then
      hitCells[cell] = {first=hit, lowest=hit, last=hit}
      hitCellCount = hitCellCount + 1
    else
      if hp < summary.lowest.hp then summary.lowest = hit end
      summary.last = hit
    end
  end
  local function observeProtected(at)
    if not firstLifeLoss and controller:GetLifePoint(side) < controller.maxLifePoint then firstLifeLoss = at end
    local current, present, enemies = {}, {}, controller.unitManager.allUnits
    for i = 0, size(enemies) - 1 do
      local enemy = enemies[i]
      if enemy and protectedTypes[tostring(enemy.id)] and enemy.rootTile then
        local tile, hp, key = enemy.rootTile, enemy.hpRatio, enemy.instanceUid
        if type(hp) ~= 'number' then hp = hp:AsFloat() end
        if hp >= 0 then
          present[key] = true
          protectedSeen[key] = math.min(protectedSeen[key] or 1, hp)
          local previous = lastProtected[key]
          if previous and hp < previous.hp - 0.00001 then protectHit(tile.row, tile.col, at, hp, false) end
          if enemy.isAlive then current[key] = {row=tile.row, col=tile.col, hp=hp} end
        end
      end
    end
    for enemy, last in pairs(lastProtected) do
      if not present[enemy] and last.hp <= 0.15 then protectHit(last.row, last.col, at, last.hp, true) end
    end
    lastProtected = current
  end
  local function protectedJson()
    local seen, items, values = {}, {}, {}
    for _, group in pairs(hitCells) do
      for _, tag in ipairs({'first','lowest','last'}) do
        local hit = group[tag]
        if not seen[hit] then seen[hit] = true; items[#items + 1] = hit end
      end
    end
    table.sort(items, function(a,b)
      if a.at ~= b.at then return a.at < b.at end
      if a.row ~= b.row then return a.row < b.row end
      if a.col ~= b.col then return a.col < b.col end
      if a.hp ~= b.hp then return a.hp > b.hp end
      return not a.disappeared and b.disappeared
    end)
    for _, h in ipairs(items) do
      values[#values + 1] = string.format('{"row":%d,"col":%d,"at":%s,"hp":%s%s}', h.row,h.col,
        json.SerializeObject(h.at),json.SerializeObject(h.hp),h.disappeared and ',"disappeared":true' or '')
    end
    return table.concat(values, ',')
  end
  local function observePaths(at)
    if not firstLifeLoss and controller:GetLifePoint(side) < controller.maxLifePoint then firstLifeLoss = at end
    local enemies = controller.unitManager.enemies
    for i=0,size(enemies)-1 do
      local e=enemies[i]
      local tile=e and e.isAlive and e.rootTile
      if tile then
        local id=tostring(e.id)
        local uid=e.instanceUid
        local origin=origins[uid]
        if not origin then origin={tile.row,tile.col}; origins[uid]=origin end
        local key=id..'/'..origin[1]..'/'..origin[2]..'/'..tile.row..'/'..tile.col
        local item=visitCells[key]
        if item then item[4]=item[4]+1
        elseif #visitList<4096 then
          item={id,tile.row,tile.col,1,origin[1],origin[2],at}; visitCells[key]=item; visitList[#visitList+1]=item
        end
      end
    end
  end
  local function step(tick)
    if tick % 3 ~= 0 then return end
    local at = CS.Torappu.Battle.BattleController.fixedPlayTime:AsFloat()
    if deployOnReady and (deployAnyReady or not watchProtected) and tick%60==0 then observePaths(at) end
    if refillEnabled or nightLighting or stageTool then settleTicket(at) end
    if deployAnyReady then settleSkills(at) end
    if watchProtected then observeProtected(at) end
    if at > lastSecond then return end
    if deployOnReady then schedulePlanned(at) end
    if tick % 15 == 0 then deployStageTool(at) end
    if not inFlight and extraCount() >= extraBudget then return end
    local units = (refillEnabled or watchHealth or at >= firstSkillAt) and controller.unitManager.characters
    if refillEnabled then refill(at, units) end
    if extraCount() >= extraBudget then return end
    local threatened = watchHealth and emergency(at, units)
    local guarding = phaseWindow(at)
    if at < firstSkillAt then return end
    local occupiedByEnemy = {}
    if watchSkillTargets then
      local enemies = controller.unitManager.enemies
      for i = 0, size(enemies) - 1 do
        local unit = enemies[i]
        local tile = unit and unit.isAlive and unit.rootTile
        if tile then occupiedByEnemy[tile.row * 128 + tile.col] = true end
      end
    end
    local currentStances = {}
    for i = 0, size(units) - 1 do
      local unit = units[i]
      if unit and unit.isAlive and unit.playerSide == side then
        local id = unit.data.id
        if stanceOwner[id] == unit then currentStances[id] = unit end
        if selected[id] and extraCount() < extraBudget and at >= (notBefore[id] or 0)
          and at >= (skillRetryAt[id] or 0)
          and (not guardSkills[id] or guarding)
          and (guardSkills[id] or not emergencySkills[id] or threatened)
          and (not stanceSkills[id] or stanceOwner[id] ~= unit) then
          local skill = unit.skill
          if skill and waiting[id] and (not skill.spEnough or skill.isAffecting or skill.triggerCnt ~= waiting[id]) then
            waiting[id] = nil
          end
          local inRange = not skillTargets[id]
          if not inRange then
            for tile in pairs(occupiedByEnemy) do
              if skillTargets[id][tile] then inRange = true; break end
            end
          end
          if inRange and skill and not waiting[id] and skill.spEnough and not skill.isAffecting and skill.owner then
            local ok, ready = pcall(function() return skill:IsOpTriggerable(side) end)
            if ok and ready == true then
              local pos = unit.gridPosition or unit.rootTile
              local raw = string.format('{"timestamp":%s,"op":2,"direction":0,"pos":{"row":%d,"col":%d},"signiture":{"uniqueId":%u,"charId":%s}}',
                json.SerializeObject(at), pos.row, pos.col, unit.data.uniqueId, json.SerializeObject(id))
              local command = json.DeserializeObject(raw, logType)
              -- Preserve equal-tick order. Native replay handles legality, cost and execution.
              local inserted = false
              for j = 1, pending.Count do
                local scheduled = pending:Dequeue()
                if not inserted and scheduled.timestamp > at then pending:Enqueue(command); inserted = true end
                pending:Enqueue(scheduled)
              end
              if not inserted then pending:Enqueue(command) end
              if deployAnyReady then
                skillTickets[unit.data.uniqueId] = {id=id, at=command.timestamp}
              end
              waiting[id] = skill.triggerCnt
              if stanceSkills[id] then currentStances[id] = unit end
              sent = sent + 1
            elseif not ok then
              declined = declined + 1
            end
          end
        end
      end
    end
    stanceOwner = currentStances
  end
  local function finish()
    local settings = typeof(CS.Torappu.PlayerDataRequestHandler):GetField('SERIALIZE_SETTINGS', flags):GetValue(nil)
    local serialize = CS.Newtonsoft.Json.JsonConvert.SerializeObject
    local sch = controller.scheduler
    local at = CS.Torappu.Battle.BattleController.fixedPlayTime:AsFloat()
    if refillEnabled or nightLighting or stageTool then settleTicket(at) end
    if deployAnyReady then settleSkills(math.huge) end
    if watchProtected then observeProtected(at) end
    local minimums = {}
    for _, id in ipairs(guardOrder) do
      if phaseState[id] then minimums[#minimums + 1] = serialize(id) .. ':' .. serialize(phaseState[id].min) end
    end
    local allies, cooldowns = {}, {}
    local units, cards = controller.unitManager.characters, controller:GetDeck(side).cards
    for i = 0, size(units) - 1 do
      local u = units[i]
      if u and u.isAlive and u.playerSide == side and u.data and owners[u.data.uniqueId] == u.data.id then
        local pos, hp = u.gridPosition or u.rootTile, u.hpRatio
        if pos and hp then
          if type(hp) ~= 'number' then hp = hp:AsFloat() end
          allies[#allies + 1] = string.format('{"id":%s,"row":%d,"col":%d,"hpFraction":%s}', serialize(u.data.id), pos.row, pos.col, serialize(hp))
        end
      end
    end
    for i = 0, size(cards) - 1 do
      local card = cards[i]
      if card and owners[card.uniqueId] then
        local cooling = card.respawnRemainingTime
        if type(cooling) ~= 'number' then cooling = cooling:AsFloat() end
        if cooling > 0 then cooldowns[#cooldowns + 1] = serialize(owners[card.uniqueId]) .. ':' .. serialize(cooling) end
      end
    end
    local observedCount, observedMin = 0, 1
    for _, hp in pairs(protectedSeen) do observedCount = observedCount + 1; observedMin = math.min(hp, observedMin) end
    local extra = string.format('"queuedRedeploys":%d,"queuedReserves":%d,"queuedTokens":%d,"declinedRedeploys":%d,"completeTime":%s,"maxLife":%d,"phaseEvents":[%s],"phaseMinHp":{%s},"activeAllies":[%s],"redeployCooldowns":{%s},"dp":%d,"tokenCards":[%s],"protectedSeen":%d,"protectedMinHp":%s,"protectedHits":[%s],',
      replacements, reserveCount, tokenCount, rejected, serialize(at), controller.maxLifePoint, table.concat(phaseEvents, ','), table.concat(minimums, ','),
      table.concat(allies, ','), table.concat(cooldowns, ','), controller:GetCost(side), table.concat(tokenEvidence, ','),
      observedCount, observedCount > 0 and serialize(observedMin) or 'null', watchProtected and protectedJson() or '')
    extra = extra .. '"tokenRetreats":[' .. table.concat(tokenRetreats, ',') .. '],'
    if #stageCardEvidence > 0 then
      extra = extra .. string.format('"queuedStageDeploys":%d,"stageCards":[%s],',
        stageDeployCount, table.concat(stageCardEvidence, ','))
    end
    if #relocatedDeploys > 0 then
      extra = extra .. '"relocatedDeploys":[' .. table.concat(relocatedDeploys, ',') .. '],'
    end
    if #visitList>0 then
      local visits={}
      for i,v in ipairs(visitList) do visits[i]=string.format('[%s,%d,%d,%d,%d,%d,%s]',serialize(v[1]),v[2],v[3],v[4],v[5],v[6],serialize(v[7])) end
      extra = extra .. '"enemyVisits":[' .. table.concat(visits, ',') .. '],'
    end
    if firstLifeLoss then extra = extra .. '"firstLifeLoss":' .. serialize(firstLifeLoss) .. ',' end
    local progress = string.format('{%s"queuedSkills":%d,"readinessErrors":%d,"remainingLife":%d,"killedEnemies":%d,"validKilledEnemies":%d,"missedEnemies":%d,"remainingEnemies":%d,"gameResult":%s}', extra,
      sent, declined, controller:GetLifePoint(side), sch.killedEnemiesCnt, sch.validKilledEnemiesCnt,
      sch.validMissedEnemiesCnt, controller.remainingEnemiesCnt, serialize(controller.gameResult))
    write(destination .. '.progress.json', progress)
    local stats = controller.logger:AchieveStats(controller)
    write(destination .. '.stats.json', serialize(stats, CS.Newtonsoft.Json.Formatting.None, settings))
    local saved = controller.logger:AchieveJournal(controller)
    local logs = serialize(saved.logs, CS.Newtonsoft.Json.Formatting.None, settings)
    local meta = saved.metadata
    local active, enemies = {}, controller.unitManager.enemies
    for i = 0, math.min(size(enemies), 2048) - 1 do
      local enemy = enemies[i]
      if enemy and enemy.isAlive then
        local tile = enemy.rootTile
        if tile then
          local hp = enemy.hpRatio
          local fraction = type(hp) == 'number' and hp or hp:AsFloat()
          active[#active + 1] = string.format('{"id":%s,"row":%d,"col":%d,"hpFraction":%s}',
            serialize(enemy.id), tile.row, tile.col, serialize(fraction))
        end
      end
    end
    local data = string.format('{%s"queuedSkills":%d,"readinessErrors":%d,"remainingLife":%d,"killedEnemies":%d,"validKilledEnemies":%d,"missedEnemies":%d,"remainingEnemies":%d,"gameResult":%s,"activeEnemies":[%s],"logs":%s}', extra,
      sent, declined, meta.remainingLifePoint, meta.killedEnemiesCnt, meta.validKilledEnemiesCnt,
      meta.missedEnemiesCnt, controller.remainingEnemiesCnt, serialize(meta.gameResult), table.concat(active, ','), logs)
    write(destination, data)
  end
  return {step = step, finish = finish}
end
