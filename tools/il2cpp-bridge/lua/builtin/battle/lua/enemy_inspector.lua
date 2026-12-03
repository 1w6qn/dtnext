local B=DTNEXT_BATTLE
local M={name='enemy-inspector',enabled=false,needsInput=true,options={},nextRefresh=0,expires=0,
  panel=B.panel('EnemyInspector',24,-160,360,310)}
local function sameColor(a,b)
  return a and b and a.r==b.r and a.g==b.g and a.b==b.b and a.a==b.a
end
function M:unhighlight()
  if self.originalColor and self.enemy then
    pcall(function()
      if self.enemy.instanceUid==self.uid and sameColor(self.enemy.color,self.appliedColor) then self.enemy.color=self.originalColor end
    end)
  end
  self.originalColor,self.appliedColor=nil,nil
end
function M:stopRoute()
  if self.preview then
    pcall(function() if self.preview.instanceUid==self.previewUid then self.preview:DestroyMe() end end)
  end
  self.preview,self.previewUid=nil,nil
end
function M:clear()
  self:unhighlight(); self:stopRoute(); self.enemy,self.uid=nil,nil; self.expires=0
  if self.panel.view then self.panel.view:updateCard(nil,nil) else B.show(self.panel,nil) end
end
function M:summary(enemy)
  local value=self.summaryModel or {}; self.summaryModel=value
  value.position=self.panel.placement
  value.name=B.get(B.get(enemy,'data'),'name','敌方单位')
  for target,key in pairs({hp='hp',maxHp='maxHp',atk='atk',def='def',res='magicResistance',move='moveSpeed',weight='massLevel',block='blockVolume'}) do value[target]=B.number(B.get(enemy,key)) end
  return value
end
function M:configure(options)
  self.options=options
  self.panel.placement=options.inspectorPosition or 'right-top'
  if not options.highlight then self:unhighlight() end
  if not options.showRoute then self:stopRoute() end
end
function M:enable() self.enabled=true; self.error=nil end
function M:disable() self.enabled=false; self:clear(); B.destroy(self.panel) end
function M:select(controller,input)
  if not input.width or input.width<=0 or input.height<=0 then return end
  local U=CS.UnityEngine; local camera=U.Camera.main; if not B.alive(camera) then return end
  local point=U.Vector3(input.x*U.Screen.width/input.width,(input.height-input.y)*U.Screen.height/input.height,0)
  local ray=camera:ScreenPointToRay(point); local origin,dir=ray.origin,ray.direction
  if math.abs(dir.z)<.00001 then return end
  local selected,min=nil,.25
  B.enemies(controller,2048,function(enemy)
    pcall(function()
      if enemy.isAlive then
        local p=enemy.transform.position; local t=(p.z-origin.z)/dir.z
        if t>=0 then
          local dx,dy=origin.x+dir.x*t-p.x,origin.y+dir.y*t-p.y; local d=dx*dx+dy*dy
          if d<min then min,selected=d,enemy end
        end
      end
    end)
  end)
  self:clear(); if not selected then return end
  self.enemy,self.uid=selected,selected.instanceUid; self.expires=B.clock()+3
  if self.options.highlight then
    self.originalColor=selected.color; self.appliedColor=U.Color(0,1,1,1); selected.color=self.appliedColor
  end
  if self.options.showRoute then
    local ok,err=pcall(function()
      local cursor=selected.cursor; local route=cursor and cursor.route or selected.originRoute
      if not route then return end
      local preview=controller.factory:CreatePreviewCursor(route.motionMode)
      if not preview then return end
      self.preview,self.previewUid=preview,preview.instanceUid
      preview:Spawn(route,controller.scheduler:TakeSnapshot(),nil,nil)
    end)
    self.routeError=not ok and tostring(err) or nil
  end
end
function M:description(enemy)
  local data=B.get(enemy,'data'); local lines={}
  local function add(label,value) lines[#lines+1]=label..tostring(value or '—') end
  add('',B.get(data,'name','敌人')); add('ID  ',B.get(data,'key'))
  local function stat(key) local n=B.number(B.get(enemy,key)); return n and string.format('%.2f',n) or '—' end
  add('生命  ',stat('hp')..' / '..stat('maxHp'))
  add('攻击 / 防御 / 法抗  ',stat('atk')..' / '..stat('def')..' / '..stat('magicResistance'))
  local speed=B.number(B.get(enemy,'attackSpeed')); local attack=B.number(B.get(enemy,'baseAttackTime'))
  add('移动 / 攻击间隔  ',stat('moveSpeed')..' / '..(speed and speed>0 and attack and string.format('%.3f s',attack*100/speed) or '—'))
  add('阻挡体积 / 距离出口  ',stat('blockVolume')..' / '..stat('distToExit'))
  add('重量 / 目标生命扣减  ',stat('massLevel')..' / '..stat('lifePointReduce'))
  local pos=B.get(enemy,'footMapPosition'); add('位置  ',pos and tostring(pos) or '—')
  local blocker=B.get(enemy,'blocker'); add('阻挡者  ',blocker and B.get(B.get(blocker,'data'),'charId',B.get(blocker,'instanceUid')) or '无')
  local ability=B.get(enemy,'attackAbilityCasted'); add('当前攻击  ',B.get(ability,'searchName','无'))
  local targets={}; B.each(B.get(ability,'castTargets'),16,function(target) targets[#targets+1]=tostring(B.get(target,'instanceUid','?')) end)
  if #targets>0 then add('目标  ',table.concat(targets,', ')) end
  add('',B.get(data,'description',''))
  if self.routeError then add('路线不可用  ',self.routeError) end
  local mgr=DTNEXT_MANAGER
  add('','松开 '..(mgr and mgr.HotkeyLabel and mgr:HotkeyLabel('enemyInspect') or 'Z')..' 隐藏')
  return table.concat(lines,'\n')
end
function M:frame(input)
  if not self.enabled then return end
  local c=B.context()
  if c~=self.controller then self:clear(); self.controller=c end
  if not c or B.get(c,'isFinished',false) then self:clear(); return end
  if not input.focused or not input.Z or B.pointerBlocked or (DTNEXT_OVERLAY and DTNEXT_OVERLAY.visible) then self:clear(); self.held=false; return end
  local held=input.left
  if held and not self.held then self:select(c,input) end
  self.held=held
  if not held then self:unhighlight() elseif self.enemy then self.expires=B.clock()+3 end
  if self.enemy then
    if B.get(self.enemy,'instanceUid')~=self.uid or not B.get(self.enemy,'isAlive',false) or B.clock()>self.expires then self:clear(); return end
    if B.clock()>=self.nextRefresh then
      self.nextRefresh=B.clock()+(self.options.refreshMs or 100)/1000
      B.presentInspector(self.panel,self:summary(self.enemy),not DTNEXT_BATTLE_UI and self:description(self.enemy) or nil)
    end
  end
end
return B.register(M)
