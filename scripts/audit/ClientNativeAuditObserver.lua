-- Hand-operated native request observer. This chunk returns an installer;
-- it does not install anything until the caller invokes that function at home.
return function(owner)
  local globalName = 'DTNEXT_NATIVE_AUDIT'
  local function json(value) return DTNEXT_BATTLE.json(value) end
  local service = (DTNEXT_PLUGINS or {})['local-service']
  local scene = CS.UnityEngine.SceneManagement.SceneManager.GetActiveScene()
  local state = service and type(service.state) == 'function' and service:state() or nil
  if scene.name ~= 'home' or not state or state.synced ~= true then
    return {installed=false, status='home_and_sync_required'}
  end
  if not DTNEXT_BATTLE or type(DTNEXT_BATTLE.json) ~= 'function' then
    return {installed=false, status='json_encoder_unavailable'}
  end

  local sender = CS.Torappu.Lua.LuaSender.instance
  local field = sender:GetType():GetField('m_luaCallback', 36)
  if field == nil then return {installed=false, status='callback_field_unavailable'} end
  local function same(left, right)
    -- xLua unwraps interface implementations back to their original Lua table.
    -- Passing those tables through object parameters creates different wrappers.
    if rawequal(left, right) then return true end
    if type(left) == 'table' or type(right) == 'table' then return false end
    return CS.System.Object.ReferenceEquals(left, right)
  end
  local existing = rawget(_G, globalName)
  if existing ~= nil then
    if existing.version ~= 1 or not existing.active then
      return {installed=false, status='observer_global_conflict'}
    end
    if not same(field:GetValue(sender), existing.installedCallback) then
      return {installed=false, status='callback_changed_close_required'}
    end
    return {installed=true, existing=true, owner=existing.owner, version=1}
  end

  local audit = {
    version=1, owner=owner, active=false, sender=sender, field=field,
    previous=field:GetValue(sender), cases={}, requests={}, forwardErrors=0,
  }
  local callbacks = {}
  local arrayFields = {items=true, pushMessage=true, stories=true, trailRewards=true}
  local nameCardArrayFields = {'assistCharList', 'board', 'clueReceiveFromMe', 'magazineBoard'}
  local friendResponseFields = {
    ['/social/getFriendList'] = {cards='friends', arrays={'friendAlias', 'resultIdList'}},
    ['/social/getFriendRequestList'] = {cards='requestList', arrays={'resultIdList'}},
    ['/social/searchPlayer'] = {cards='players', arrays={'friendStatusList', 'resultIdList'}},
  }
  local credentialFields = {
    secret=true, token=true, accesstoken=true, refreshtoken=true,
    password=true, authorization=true, credential=true, credentials=true,
  }
  local function plain(value, key, seen, depth, budget, redact)
    depth = depth or 0
    budget = budget or {left=30000}
    seen = seen or {}
    budget.left = budget.left - 1
    if depth > 24 or budget.left < 0 then error('response_copy_limit') end
    local kind = type(value)
    if kind == 'nil' or kind == 'boolean' or kind == 'number' or kind == 'string' then
      return value
    end
    if kind ~= 'table' then error('response_not_plain_data') end
    if seen[value] then error('response_cycle') end
    seen[value] = true
    local copy, count = {}, 0
    for name, item in pairs(value) do
      count = count + 1
      if type(name) ~= 'string' and type(name) ~= 'number' then error('response_key_type') end
      if redact and type(name) == 'string' and credentialFields[name:lower()] then
        copy[name] = '<REDACTED>'
      else
        copy[name] = plain(item, name, seen, depth+1, budget, redact)
      end
    end
    local mt = getmetatable(value)
    if #value > 0 or (type(mt) == 'table' and mt.__jsonArray == true)
      or (count == 0 and arrayFields[key]) then
      setmetatable(copy, {__jsonArray=true})
    end
    seen[value] = nil
    return copy
  end
  local function restoreEmptyArray(value)
    if type(value) == 'table' and next(value) == nil then
      setmetatable(value, {__jsonArray=true})
    end
  end
  local function restoreNameCardArrays(card)
    if type(card) ~= 'table' then return end
    for _, name in ipairs(nameCardArrayFields) do restoreEmptyArray(card[name]) end
  end
  local function current()
    return audit.active and same(audit.field:GetValue(audit.sender), audit.installedCallback)
  end
  local function arguments(first, second, third)
    -- ILuaServiceCallback's xLua bridge passes its Lua self before requestId.
    if type(first) == 'string' then return first, second end
    return second, third
  end
  local function forward(method, id, payload)
    if audit.previous == nil then return false end
    local ok, result = pcall(function()
      if method == 'ExportOnProceed' then return audit.previous:ExportOnProceed(id, payload) end
      if method == 'ExportOnBlock' then return audit.previous:ExportOnBlock(id, payload) end
      if method == 'ExportOnFinal' then return audit.previous:ExportOnFinal(id) end
      if method == 'ExportRemoveRequest' then return audit.previous:ExportRemoveRequest(id) end
      return audit.previous:ExportResetNetwork()
    end)
    if not ok then audit.forwardErrors = audit.forwardErrors + 1 end
    return ok and result or false
  end
  local function facts(entry, duplicate)
    return {
      caseId=entry.caseId, path=entry.path, responseType=entry.responseType,
      requestId=entry.requestId, status=entry.status, callback=entry.callback,
      submitted=entry.submitted == true, sendAttempted=entry.sendAttempted == true,
      terminal=entry.terminal == true, parsed=entry.parsed == true,
      blocked=entry.blocked == true, finalized=entry.finalized == true,
      removed=entry.removed == true, duplicate=duplicate == true,
      response=entry.response, error=entry.error, errorStage=entry.errorStage,
      forwardErrors=audit.forwardErrors, resendAllowed=false,
    }
  end
  function callbacks.ExportOnProceed(first, second, third)
    local id, body = arguments(first, second, third)
    local entry = audit.requests[id]
    if not entry then return forward('ExportOnProceed', id, body) end
    entry.callback, entry.status, entry.terminal = 'proceed', 'proceed', true
    -- The native LuaSender has already applied the common player delta.
    local stage = 'copy'
    local ok = pcall(function()
      local copy = plain(body)
      -- PopulateLuaTable loses the distinction between empty objects and arrays.
      restoreNameCardArrays(copy.nameCard)
      local fields = friendResponseFields[entry.path]
      if fields then
        local cards = copy[fields.cards]
        if type(cards) == 'table' then
          restoreEmptyArray(cards)
          for _, card in ipairs(cards) do restoreNameCardArrays(card) end
        end
        for _, name in ipairs(fields.arrays) do restoreEmptyArray(copy[name]) end
      end
      stage = 'serialize'
      local encoded = json(copy)
      stage = 'deserialize'
      local settings = CS.Torappu.Network.Networker.instance.serializeSetting
      CS.Newtonsoft.Json.JsonConvert.DeserializeObject(encoded, entry.nativeResponseType, settings)
      entry.parsed = true
      stage = 'public_copy'
      entry.response = plain(copy, nil, nil, nil, nil, true)
    end)
    if not ok then
      entry.status, entry.errorStage = 'observation_error', stage
      entry.error = 'business_response_observation_failed'
    end
  end
  function callbacks.ExportOnBlock(first, second, third)
    local id, value = arguments(first, second, third)
    local entry = audit.requests[id]
    if not entry then return forward('ExportOnBlock', id, value) end
    entry.callback, entry.status, entry.terminal, entry.blocked = 'block', 'blocked', true, true
    entry.error = {
      code=tonumber(value.code), error=tostring(value.error or ''),
      isTimeout=value.isTimeout == true, isCanceled=value.isCanceled == true,
    }
    return true
  end
  function callbacks.ExportOnFinal(first, second, third)
    local id = arguments(first, second, third)
    local entry = audit.requests[id]
    if not entry then return forward('ExportOnFinal', id) end
    entry.finalized = true
    if not entry.terminal then
      entry.status, entry.error, entry.terminal = 'observation_error', 'final_without_business_callback', true
    end
  end
  function callbacks.ExportRemoveRequest(first, second, third)
    local id = arguments(first, second, third)
    local entry = audit.requests[id]
    if not entry then return forward('ExportRemoveRequest', id) end
    entry.removed = true
    if not entry.terminal then
      entry.status, entry.error, entry.terminal = 'observation_error', 'removed_without_business_callback', true
    end
  end
  function callbacks.ExportResetNetwork()
    for _, entry in pairs(audit.cases) do
      if not entry.terminal then
        entry.callback, entry.status, entry.blocked, entry.terminal = 'reset', 'blocked', true, true
        entry.error = 'network_reset'
      end
    end
    return forward('ExportResetNetwork')
  end
  function audit.submit(caseId, path, bodyJson, responseType, bodyHash)
    local entry = audit.cases[caseId]
    if entry then
      local result = facts(entry, true)
      result.requestMismatch = entry.path ~= path or entry.responseType ~= responseType or entry.bodyHash ~= bodyHash
      return result
    end
    if not current() then return {caseId=caseId, status='observer_not_current', terminal=true, resendAllowed=false} end
    entry = {
      caseId=caseId, path=path, responseType=responseType, bodyHash=bodyHash,
      status='preparing', submitted=false, sendAttempted=false, parsed=false, blocked=false,
    }
    -- Record the case before invoking native code. Even a throwing send is never retried.
    audit.cases[caseId] = entry
    local stage = 'response_type'
    local ok = pcall(function()
      local nativeType = CS.Torappu
      local relativeType = string.gsub(responseType, '^Torappu%.', '')
      for segment in string.gmatch(relativeType, '[^%.]+') do nativeType = nativeType[segment] end
      entry.nativeResponseType = typeof(nativeType)
      stage = 'options'
      local options = CS.Torappu.Lua.LuaSender.Options()
      options.serviceCode, options.body = path, bodyJson
      options.useInvisibleMask, options.concurrentType = true, 0
      stage = 'send'
      entry.sendAttempted = true
      local id = CS.Torappu.Lua.LuaSender.SendRequest(options)
      if id == nil or tostring(id) == '' then error('request_id_missing') end
      entry.requestId, entry.submitted, entry.status = tostring(id), true, 'pending'
      audit.requests[entry.requestId] = entry
    end)
    if not ok then
      entry.status, entry.terminal, entry.errorStage = 'submission_error', true, stage
      entry.error = 'native_submission_not_confirmed_no_retry'
    end
    return facts(entry)
  end
  function audit.poll(caseId)
    local entry = audit.cases[caseId]
    if not entry then return {caseId=caseId, status='case_not_observed', terminal=false, resendAllowed=false} end
    if not current() and not entry.terminal then
      entry.status, entry.error, entry.terminal = 'observation_error', 'native_callback_changed', true
    end
    return facts(entry, true)
  end
  function audit.close()
    local owned = current()
    if owned then CS.Torappu.Lua.LuaSender.LuaOnlyBindCallback(audit.previous) end
    audit.active = false
    if rawget(_G, globalName) == audit then rawset(_G, globalName, nil) end
    return {closed=true, restored=owned, status=owned and 'closed' or 'callback_already_changed'}
  end
  audit.callbacks = callbacks -- Keep the Lua implementation alive until explicit Close/game exit.
  rawset(_G, globalName, audit)
  local ok = pcall(function()
    CS.Torappu.Lua.LuaSender.LuaOnlyBindCallback(callbacks)
    audit.installedCallback = field:GetValue(sender)
    audit.active = audit.installedCallback ~= nil
  end)
  if not ok or not audit.active then
    pcall(function() CS.Torappu.Lua.LuaSender.LuaOnlyBindCallback(audit.previous) end)
    rawset(_G, globalName, nil)
    return {installed=false, status='callback_installation_failed'}
  end
  return {installed=true, existing=false, owner=owner, version=1}
end
