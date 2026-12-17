-- Pages declare their navigation, owned widgets and render hook without owning the host canvas.
local P={}
P.__index=P

function P.new(state,alive)
  return setmetatable({state=state,alive=alive,order={},byId={},navEntries={}},P)
end

function P:register(id,page)
  assert(type(id)=='string' and id:match('^[a-z][a-z0-9%-]*$') and not self.byId[id],'invalid or duplicate UI page')
  assert(type(page)=='table','page descriptor must be a table')
  self.order[#self.order+1]=id
  self.byId[id]=page
  self.navEntries[id]={id=id}
end

function P:resetSelection()
  for _,id in ipairs(self.order) do
    local page=self.byId[id]
    if page.reset then page.reset() end
  end
end

function P:get(id)
  return self.byId[id]
end

function P:fillNavigation(entries)
  for _,id in ipairs(self.order) do
    local page=self.byId[id]
    if page.name and (not page.available or page.available()) then
      local entry=self.navEntries[id]
      entry.name=page.name
      entries[id]=entry
    end
  end
end

function P:active(id)
  local page=self.byId[id]
  if not page then return false end
  if page.active then return page.active()==true end
  return page.full==true
end

function P:build(...)
  for _,id in ipairs(self.order) do
    local page=self.byId[id]
    if page.build then page.build(...) end
  end
end

function P:built()
  for _,id in ipairs(self.order) do
    local page=self.byId[id]
    if page.built and not page.built() then return false end
    for _,key in ipairs(page.fields or {}) do
      local widget=self.state[key]
      -- Buttons are Lua wrappers; Unity liveness applies to their GameObject.
      if type(widget)=='table' and widget.go then widget=widget.go end
      if not self.alive(widget) then return false end
    end
    for _,key in ipairs(page.buttons or {}) do
      local buttons=self.state[key]
      if not buttons or next(buttons)==nil then return false end
      for _,button in pairs(buttons) do
        if not self.alive(button.go) then return false end
      end
    end
  end
  return true
end

function P:clear()
  for _,id in ipairs(self.order) do
    local page=self.byId[id]
    for _,key in ipairs(page.fields or {}) do self.state[key]=nil end
    for _,key in ipairs(page.buttons or {}) do self.state[key]=nil end
  end
end

function P:paint(selected,cfg,plugins)
  for _,id in ipairs(self.order) do
    local page=self.byId[id]
    if page.paint then page.paint(id==selected and self:active(id),cfg,id==selected,plugins) end
  end
end

DTNEXT_UI_PAGES=P
