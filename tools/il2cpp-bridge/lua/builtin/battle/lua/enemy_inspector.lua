local B=DTNEXT_BATTLE
local M={name='enemy-inspector',enabled=false,needsInput=true,options={},nextRefresh=0,expires=0}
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
  self.info=nil;self.nextRefresh=0
  local hud=DTNEXT_OVERLAY and DTNEXT_OVERLAY.inline
  if hud and hud.enemyUid then hud:clearEnemy() end
end
function M:summary(enemy)
  local value=self.summaryModel or {}; self.summaryModel=value
  value.position=self.options.inspectorPosition
  value.name=B.get(B.get(enemy,'data'),'name','敌方单位')
  for target,key in pairs({hp='hp',maxHp='maxHp',atk='atk',def='def',res='magicResistance',move='moveSpeed',weight='massLevel',block='blockVolume'}) do value[target]=B.number(B.get(enemy,key)) end
  return value
end
function M:configure(options)
  self.options=options
  if not options.highlight then self:unhighlight() end
  if not options.showRoute then self:stopRoute() end
end
function M:enable() self.enabled=true; self.error=nil end
function M:disable() self.enabled=false; self:clear() end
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
      self.info=self:summary(self.enemy)
    end
  end
end
return B.register(M)
