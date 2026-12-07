-- A speed change belongs to one controller and one solver phase.
local B=DTNEXT_BATTLE
local S={}
local function scale(c) return B.number(B.get(c,'timeScale')) end
function S.ensure(owner,c)
  local levels=CS.Torappu.Battle.SpeedLevel
  local standard,fast=levels.STANDARD,levels.FAST
  assert(standard~=nil and fast~=nil,'native 2× speed unavailable')
  local level,value=B.get(c,'speedLevel'),scale(c)
  local lease=owner.solverSpeed
  if lease then
    assert(lease.controller==c and level==fast and value==2,'battle speed changed outside solver')
    return
  end
  assert((level==standard and value==1) or (level==fast and value==2),
    'disable custom battle speed before using the solver')
  lease={controller=c,before=level,fast=fast,changed=level~=fast}
  owner.solverSpeed=lease
  if lease.changed then
    lease.applying=true
    c.speedLevel=fast
  end
  assert(B.get(c,'speedLevel')==fast and scale(c)==2,'native 2× speed was not applied')
  lease.applying=false
end
function S.release(owner)
  local lease=owner.solverSpeed
  owner.solverSpeed=nil
  if not lease or not lease.changed then return end
  local c=lease.controller
  local ok,err=pcall(function()
    if not B.alive(c) then return end
    local value=scale(c)
    if B.get(c,'speedLevel')==lease.fast and (value==2 or (lease.applying and value==1)) then
      c.speedLevel=lease.before
      assert(B.get(c,'speedLevel')==lease.before and scale(c)==1,'original speed not restored')
    end
  end)
  if not ok then return tostring(err) end
end
DTNEXT_CLIENT_SOLVER_SPEED=S
return S
