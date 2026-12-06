local G,N=require('graph'),require('native')
local M={intervalMs=100}
local function text(e) return tostring(e):gsub('[%c]+',' '):sub(1,180) end
function M:clear()
  self.accept=false
  if self.record then N.remove(self.record);self.record=nil end
end
function M:start()
  self.g=G.compile(require('workflow'))
  self.c=nil;self.budgetBattle=nil;self.record=nil;self.reject=nil;self.casts=0;self.writes=0;self.accept=false
  self.note=self.g.enabled and 'Waiting for local solo training.' or 'Disabled. Export an enabled workflow to arm.'
end
function M:stop() self:clear();self.c=nil;self.budgetBattle=nil;self.reject=nil;self.note='Stopped.' end
function M:cast(r)
  local c=self.c
  if not self.accept or r~=self.record or r.fault or c==nil or N.gate()~=c or not N.matches(r.u,self.g)
    or r.sk.ability~=r.blank then return end
  if self.busy then return end
  self.busy=true
  local ok,msg=pcall(function()
    assert(self.casts<256 and self.writes+self.g.writes<=2048,'battle effect budget exhausted')
    local plan=G.plan(self.g,N.context(c,r.u))
    for _,p in ipairs(plan) do N.check(c,p,r.u,r.abi) end
    self.casts=self.casts+1
    for _,p in ipairs(plan) do
      if N.apply(c,r.u,p,r.abi) then self.writes=self.writes+1 end
    end
  end)
  self.busy=false
  if ok then self.note='Replacement executed.'
  else self.accept=false;r.fault=text(msg);self.note='Disabled after effect error: '..r.fault end
end
function M:update()
  if not self.g.enabled then return end
  local c=N.gate()
  if c~=self.c then
    self:clear();self.c=c;self.reject=nil
    if c and c~=self.budgetBattle then self.budgetBattle=c;self.casts=0;self.writes=0 end
    self.note=c and 'Waiting for selected operator and skill.' or 'Locked: only verified loopback ordinary solo is allowed.'
  end
  if not c then self.note='Locked: only verified loopback ordinary solo is allowed.';return end
  local r=self.record
  if r then
    if r.fault then
      self.reject=r.u;self.note='Blocked: '..text(r.fault);self:clear()
    elseif DTNEXT_BATTLE.alive(r.u) and DTNEXT_BATTLE.get(r.u,'isAlive')==true and N.matches(r.u,self.g)
      and DTNEXT_BATTLE.get(r.sk,'ability')==r.blank then return
    else self:clear();self.note='Waiting for redeployment.' end
  end
  local found,n=nil,0
  N.actors(c,function(u) if N.matches(u,self.g) then found=u;n=n+1 end end)
  if n~=1 then
    if n>1 then self.note='Ambiguous selection: multiple deployed instances.' end
    if n==0 then self.reject=nil end
    return
  end
  if found==self.reject then return end
  if self.casts>=256 or self.writes+self.g.writes>2048 then self.note='Battle budget exhausted; original skill retained.';return end
  r={u=found};self.record=r
  local ok,err=pcall(N.install,r,c,self.g,function(item) self:cast(item) end)
  if not ok then
    if tostring(err)~='WAIT_IDLE' then self.reject=found end
    self.note='Original skill retained: '..text(err);self:clear()
  else self.accept=true;self.note='Armed on one deployed operator.' end
end
function M:panel()
  return {title='Skill Graph / 技能工坊',lines={self.g.charId..' / '..self.g.skillId,self.note or 'Off',
    ('Casts: %d   Effect writes: %d'):format(self.casts,self.writes),
    ('Worst case/cast: %d steps, %d writes'):format(self.g.steps,self.g.writes)}}
end
return M
