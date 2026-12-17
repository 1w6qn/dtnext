-- Resolve the current instance on every lookup. A reload can replace it between frames.
local host=assert(DTNEXT_MANAGER)
local B=assert(DTNEXT_BATTLE)
local Context={}

function Context.plugin(id)
  if not host:Blocked(id) then return host:Instance(id) end
end

-- Competing jobs must still see a running instance while it is being stopped.
function Context.enabled(id)
  local plugin=host:Instance(id)
  return plugin~=nil and plugin.enabled==true
end

function Context.refreshFrames() host:RefreshFrames() end
function Context.settings(id) return host:Get(id) end
function Context.setOption(id,key,value) return host:SetOption(id,key,value) end
function Context.hotkey(key) return host:HotkeyLabel(key,true) end

function Context.syncedService()
  local service=Context.plugin('local-service')
  if service and service.enabled and service.ready and service.synced and service.endpoint
    and B.get(B.get(service.owner,'networkConfig'),'gameServerUrl')==service.endpoint then
    return service
  end
end

function Context.loopback()
  local service=Context.syncedService()
  if service and type(service.endpoint)=='string' and service.endpoint:match('^http://127%.0%.0%.1:%d+$') then
    return service
  end
end

function Context.localSession()
  local service=Context.loopback()
  if service and service.localLicense==true and service.phase=='synced' then return service end
end

function Context.competingBattleTask()
  local rng=host:Instance('battle-rng')
  return Context.enabled('battle-training') or Context.enabled('maa')
    or (rng and rng.enabled and B.get(rng.options,'rngAllowEdit'))
end

local function canTrain(controller)
  return controller~=nil and B.get(controller,'isPlaying')==true
    and B.get(controller,'isFinished')==false and B.get(controller,'isOnline')==false
    and B.get(controller,'isMultiActivePlayers')==false and B.get(controller,'isAutoReplayOn')==false
    and B.enum(B.get(B.get(controller,'gameMode'),'gameModeType'))==0
end
function Context.training(controller)
  local service=Context.loopback()
  return service and service.localLicense==true and canTrain(controller)
end

function Context.trainingController()
  local service=Context.loopback()
  if not service or service.localLicense~=true then return end
  local controller=B.context()
  if canTrain(controller) then return controller end
end
DTNEXT_CONTEXT=Context
return Context
