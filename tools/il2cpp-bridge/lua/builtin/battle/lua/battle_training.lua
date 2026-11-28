local B,T=DTNEXT_BATTLE,DTNEXT_TRAINER
local M={name='battle-training',enabled=false,intervalMs=200,options={}}
local function summarize(errors)
  local lines={}; for key,value in pairs(errors) do if value then lines[#lines+1]=key..': '..tostring(value) end end
  table.sort(lines); return #lines>0 and table.concat(lines,'; '):sub(1,1400) or nil
end
function M:configure(options)
  self.options=options; T.options=options
  if self.cleanupPending then self:disable() end
  if self.enabled then self:update() end
end
function M:enable()
  if self.cleanupPending then self:disable() end
  self.enabled=true; self.installed=true; self.error=nil; self:update()
end
function M:disable()
  self.enabled=false
  local ok,err=pcall(T.clear,T)
  self.cleanupPending=not ok; self.installed=not ok
  if not ok then self.error='训练修改尚未完全还原：'..tostring(err); error(self.error,0) end
  self.error=nil; self.syncError=nil
end
function M:wantsFrame() return self.options.noSp or self.options.infiniteAmmo or self.options.autoSkill end
function M:update()
  if not self.enabled then return end
  local errors={}; local formation=T.adapters.formation
  if formation and formation.menuSync then
    local ok,err=pcall(formation.menuSync,formation,T,self.options); if not ok then errors.formation=err end
  end
  local c=B.context()
  if c~=T.controller then
    local ok,err=pcall(T.clearBattle,T)
    if not ok then
      errors.restore=err; self.installed=true; self.syncError=summarize(errors); self.error=self.syncError; return
    end
    T.controller=c
  end
  if c and not B.get(c,'isFinished',false) and B.get(c,'isPlaying',false) then
    for _,name in ipairs({'deploy','combat'}) do
      local adapter=T.adapters[name]
      if adapter and adapter.sync then
        local ok,err=pcall(adapter.sync,adapter,T,c,self.options); if not ok then errors[name]=err end
        for key,value in pairs(adapter.errors or {}) do errors[key]=value end
      end
    end
  elseif T.controller then
    local ok,err=pcall(T.clearBattle,T); if not ok then errors.restore=err end
  end
  T:prune(); self.syncError=summarize(errors); self.error=self.syncError
end
function M:frame()
  if not self.enabled then return end
  local c=B.context()
  if c~=T.controller then return end
  local adapter=T.adapters.combat
  if c and adapter and adapter.frame then
    adapter:frame(T,c,self.options)
    local frameError=summarize(adapter.errors or {})
    self.error=self.syncError and (self.syncError..(frameError and '; '..frameError or '')) or frameError
  end
end
function M:action(id)
  if not self.enabled then return nil,'请先启用战斗训练功能' end
  local c=B.context(); local adapter=T.adapters.combat
  if id=='formationCopy' then adapter=T.adapters.formation end
  if not adapter or not adapter.action then return nil,'当前操作尚不可用' end
  return adapter:action(T,c,id)
end
return B.register(M)
