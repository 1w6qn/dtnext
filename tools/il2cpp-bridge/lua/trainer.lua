-- Owned, reversible training edits. No game update method is replaced.
local B=DTNEXT_BATTLE
local old=DTNEXT_TRAINER
if old and old.clear then old:clear() end
local T={adapters={},groups={},fpCache={},records=0,errors={}}
local function same(a,b)
  if a==b then return true end
  if a==nil or b==nil then return false end
  local ok,value=pcall(function() return a:Equals(b) end)
  if ok and type(value)=='boolean' then return value end
  local x,y=B.number(a),B.number(b)
  return x~=nil and y~=nil and x==y
end
T.same=same
function T:fp(value)
  if not self.fpCache[value] then self.fpCache[value]=CS.Torappu.FP.FromFloat(value) end
  return self.fpCache[value]
end
function T:group(name)
  local group=self.groups[name]
  if not group then group={fields={}}; self.groups[name]=group end
  return group
end
function T:set(name,object,key,value)
  if object==nil then error('缺少训练目标：'..key,0) end
  local current=B.get(object,key)
  if current==nil then error('当前客户端缺少属性：'..key,0) end
  local group=self:group(name); local row=group.fields[object]
  if not row then row={}; group.fields[object]=row end
  local edit=row[key]
  if not edit then
    if self.records>=16384 then error('训练属性记录达到上限，请停用后重试',0) end
    edit={before=current,applied=value}; row[key]=edit; self.records=self.records+1
  end
  if not same(current,value) then object[key]=value end
  edit.applied=object[key]
  if not same(edit.applied,value) then error('原生属性未接受修改：'..key,0) end
  return true
end
function T:restore(name)
  local group=self.groups[name]; if not group then return true end
  local failures={}
  for object,row in pairs(group.fields) do
    for key,edit in pairs(row) do
      local ok,err=pcall(function()
        if B.alive(object) and same(object[key],edit.applied) then
          object[key]=edit.before
          if not same(object[key],edit.before) then error('原生属性未接受还原：'..key,0) end
        end
      end)
      if ok then row[key]=nil; self.records=self.records-1 else failures[#failures+1]=tostring(err) end
    end
    if not next(row) then group.fields[object]=nil end
  end
  if not next(group.fields) then self.groups[name]=nil end
  if #failures>0 then error(table.concat(failures,'; '),0) end
  return true
end
function T:prune()
  for _,group in pairs(self.groups) do
    for object,row in pairs(group.fields) do
      if not B.alive(object) then
        for _ in pairs(row) do self.records=self.records-1 end
        group.fields[object]=nil
      end
    end
  end
end
local function each(list,limit,fn)
  local count=B.number(B.get(list,'count',B.get(list,'Count',B.get(list,'Length',0)))) or 0
  for i=0,math.min(count,limit)-1 do local value=B.get(list,i); if value then fn(value) end end
end
function T:allies(controller,fn)
  local seen={}; local manager=B.get(controller,'unitManager'); if not manager then return end
  local side=B.get(controller,'playerSide')
  local ally=B.get(B.get(CS.Torappu.Battle,'SideType'),'ALLY')
  each(B.get(manager,'characters'),512,function(unit)
    if not seen[unit] and B.get(B.get(unit,'data'),'charId') and B.get(unit,'isAlive',false)
      and (ally==nil or B.get(unit,'side')==ally) and B.get(unit,'playerSide')==side then
      seen[unit]=true; fn(unit)
    end
  end)
end
function T:cards(controller,fn)
  B.privateAccess(CS.Torappu.Battle.Deck)
  local deck=controller:GetDeck(controller.playerSide)
  each(B.get(deck,'cards'),512,fn)
end
function T:clearBattle()
  local failures={}
  for _,name in ipairs({'deploy','combat'}) do
    local adapter=self.adapters[name]
    if adapter and adapter.clear then local ok,err=pcall(adapter.clear,adapter,self); if not ok then failures[#failures+1]=tostring(err) end end
  end
  local names={}; for name in pairs(self.groups) do if name:sub(1,10)~='formation.' then names[#names+1]=name end end
  for _,name in ipairs(names) do local ok,err=pcall(self.restore,self,name); if not ok then failures[#failures+1]=tostring(err) end end
  self.controller=nil
  if #failures>0 then error(table.concat(failures,'; '),0) end
end
function T:clear()
  local failures={}
  local ok,err=pcall(self.clearBattle,self); if not ok then failures[#failures+1]=tostring(err) end
  local formation=self.adapters.formation
  if formation and formation.clearMenu then
    ok,err=pcall(formation.clearMenu,formation,self); if not ok then failures[#failures+1]=tostring(err) end
  end
  local names={}; for name in pairs(self.groups) do names[#names+1]=name end
  for _,name in ipairs(names) do ok,err=pcall(self.restore,self,name); if not ok then failures[#failures+1]=tostring(err) end end
  if #failures>0 then error(table.concat(failures,'; '),0) end
  self.errors={}
end
DTNEXT_TRAINER=T
return T
