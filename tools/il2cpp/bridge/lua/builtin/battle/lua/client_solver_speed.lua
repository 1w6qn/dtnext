-- A speed lease belongs to one controller and one solver phase.
local B=DTNEXT_BATTLE
local S={default=4}
local allowed={[2]=true,[4]=true,[8]=true,[16]=true,[32]=true}
function S.validate(value)
  if value==nil then return S.default end
  assert(type(value)=='number' and allowed[value],'speed must be 2, 4, 8, 16 or 32')
  return value
end
local function scale(c) return B.number(B.get(c,'timeScale')) end
function S.owns(owner,c)
  local lease=owner.solverSpeed
  return lease~=nil and lease.controller==c and B.get(c,'speedLevel')==lease.appliedLevel
    and scale(c)==lease.target
end
function S.ensure(owner,c,target)
  target=S.validate(target)
  local lease=owner.solverSpeed
  if lease then
    assert(lease.target==target and S.owns(owner,c),'battle speed changed outside solver')
    return target
  end
  local levels=CS.Torappu.Battle.SpeedLevel
  local standard,fast=levels.STANDARD,levels.FAST
  local level,value=B.get(c,'speedLevel'),scale(c)
  assert(standard~=nil and fast~=nil,'native battle speed levels are unavailable')
  assert((level==standard and value==1) or (level==fast and value==2),
    'disable custom battle speed before using the solver')
  lease={controller=c,beforeLevel=level,beforeScale=value,target=target,
    appliedLevel=target==2 and fast or level,changed=value~=target}
  owner.solverSpeed=lease
  if lease.changed then
    if target==2 then
      c.speedLevel=fast
    else
      -- Change only this battle's clock, never Unity's global time scale.
      c.timeScale=target
    end
    lease.writtenScale=scale(c)
  end
  assert(S.owns(owner,c),'native battle engine did not accept the requested speed')
  return target
end
function S.release(owner)
  local lease=owner.solverSpeed
  owner.solverSpeed=nil
  if not lease or not lease.changed then return end
  local c=lease.controller
  local ok,err=pcall(function()
    if not B.alive(c) or B.get(c,'speedLevel')~=lease.appliedLevel then return end
    local value=scale(c)
    local partial=lease.target==2 and lease.writtenScale==nil and value==lease.beforeScale
    if value==lease.target or (lease.writtenScale~=nil and value==lease.writtenScale) or partial then
      if lease.target==2 then c.speedLevel=lease.beforeLevel else c.timeScale=lease.beforeScale end
      assert(B.get(c,'speedLevel')==lease.beforeLevel and scale(c)==lease.beforeScale,'original speed not restored')
    end
  end)
  if not ok then return tostring(err) end
end
DTNEXT_CLIENT_SOLVER_SPEED=S
return S
