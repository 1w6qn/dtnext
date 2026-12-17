-- Configuration, commands and public snapshots use the same live host.
local M=DTNEXT_PLUGIN_HOST.new()
local rules
M.config, M.message, rules = dtnext.config_get()
assert(type(rules)=='table' and rules.version==M.config.version,'配置规范与桥版本不一致')
M.reloadPolicies=assert(rules.reloadPolicies,'缺少插件重载策略')
M.message = M.message or '配置自动保存到 dtnext-plugins.json'
local hotkeyDefaults,actions=DTNEXT_PLUGIN_CATALOG(M,rules)

function M:ReloadPolicy(id) return self.reloadPolicies[id] end

function M:AcceptConfig(config)
  self.config=config
  self:Changed()
end

function M:BindController(id,controller,metadata)
  local r=assert(self.records[id],'插件尚未注册：'..id)
  assert(not r.controller,'控制器已注册：'..id)
  for _,def in ipairs(self.catalog) do
    if def.id==id then
      r.controller=controller
      def.name,def.description,def.settings=metadata.name,metadata.description,metadata.settings
      self:Changed()
      return
    end
  end
  error('插件未列入目录：'..id)
end

function M:IsBattleChild(id)
  return self.battleEnableKeys[id]~=nil
end
function M:Get(id)
  if id=='ui' then return self.config.ui end
  if id=='hotkeys' then return self.config.hotkeys or hotkeyDefaults end
  local controller=self:Controller(id)
  if controller then return controller:settings(self.config.plugins[id]) end
  if id~='battle' then return self.config.plugins[id] end
  local config={enabled=not self.config.plugins.battle or self.config.plugins.battle.enabled}
  for key,setting in pairs(self.battleMap) do if setting.type~='action' then config[key]=(self.config.plugins[setting.source] or {})[setting.sourceKey] end end
  return config
end
local shortKeys={Backspace='Bksp',PageUp='PgUp',PageDown='PgDn',Insert='Ins',Delete='Del',
  Semicolon=';',Equals='=',Comma=',',Minus='-',Period='.',Slash='/',Backquote='`',
  LeftBracket='[',RightBracket=']',Backslash='\\',Quote="'"}
function M:HotkeyLabel(key,compact)
  local value=self:Get('hotkeys')[key]
  if type(value)~='string' or value=='' then value=hotkeyDefaults[key] end
  if not value or value=='None' then return '未绑定' end
  -- Keep the editor and saved configuration canonical even for very long chords.
  if compact and #value>13 then
    local prefix,main=value:match('^(.*%+)([^+]+)$')
    if main then return prefix..(shortKeys[main] or main:gsub('^Numpad','Num')) end
  end
  return value
end
local function applySaved(self,id)
  if id=='ui' or id=='hotkeys' then return true end
  local ok,err=self:Apply(id)
  if not ok then
    self.message='配置已保存，应用失败：'..tostring(err)
    return false,self.message
  end
  return true
end

function M:SetOption(id,key,value)
  if self:Busy(id) or self.inLifecycle=='shutdown' then return false,'插件正在切换：'..id end
  local controller=self:Controller(id)
  if controller then return controller:change(key,value) end
  local setting=id=='battle' and self.battleMap[key]
  if actions[id] and actions[id][key] then return false,'一次性操作不能保存为配置' end
  local cfg=self:Get(id)
  if not cfg then return false,'未知插件' end
  if cfg[key]==value then
    if id=='ui' or id=='hotkeys' then return true end
    local owner=self:Owner(id)
    local state=self:RuntimeState(owner)
    local child=owner~=id and self:Instance(id)
    if state.applied and not state.error and not self:Blocked(id)
      and (owner==id or not state.running or (child and child.enabled==cfg.enabled))
      and state.running==self:Get(owner).enabled then return true end
    self.message='已重新应用配置'
    return applySaved(self,id)
  end
  local config,err=dtnext.config_set(setting and setting.source or id,setting and setting.sourceKey or key,value)
  if not config then self:Changed(err); return false,err end
  self:AcceptConfig(config)
  self.message='已保存配置'
  return applySaved(self,id)
end
function M:SetEnabled(id,value) return self:SetOption(id,'enabled',value) end
local function runAction(plugin,key,payload)
  local value,err=plugin:action(key,payload)
  if value==nil then return false,err or '操作失败' end
  return value,err
end

function M:HasAction(id,key)
  return actions[id]~=nil and actions[id][key]~=nil
end

function M:Action(id,key,payload)
  local blocked=self:Blocked(id)
  if blocked then return false,blocked end
  local controller=self:Controller(id)
  if controller then return controller:action(key,payload) end
  if not self:HasAction(id,key) then return false,'未知操作' end
  local setting=actions[id][key]
  local source=setting.source or id
  blocked=self:Blocked(source)
  if blocked then return false,blocked end
  local plugin=self:Instance(source)
  local enabled=plugin and plugin.enabled
  if id=='battle' then
    local cfg=self:Get(id)
    if not enabled or not cfg.enabled or not cfg[self.battleEnableKeys[source]] then
      self:Changed(source=='battle-rng' and '请先启用战斗辅助与随机序列查看' or '请先启用战斗辅助与战斗训练功能')
      return false,self.message
    end
  elseif id=='stronghold-helper' and (not enabled or not self:Get(id).enabled) then
    return false,'请先启用卫戍协议辅助'
  elseif not enabled then
    return false,'请先启用 MAA 集成'
  end
  local ok,value=self:Call(runAction,plugin,setting.sourceKey or key,payload)
  if ok and id=='battle' and type(value)=='number' then value='操作完成：'..tostring(value)..' 个' end
  self:Changed(self:ErrorText(value))
  if id=='battle' then
    local battle=self:Instance('battle')
    if battle and battle.refreshFrames then battle:refreshFrames() end
  end
  self:RefreshFrames()
  return ok,self.message
end
function M:Reset(id)
  if self:Busy(id) or self.inLifecycle=='shutdown' then return false,'插件正在切换：'..id end
  local controller=self:Controller(id)
  if controller then return controller:change(nil,nil,true) end
  local config, err = dtnext.config_reset(id)
  if not config then self:Changed(err); return false,err end
  self:AcceptConfig(config)
  self.message='已恢复默认配置'
  return applySaved(self,id)
end
local phaseLabels={cleanup='待清理',transition='切换中',error='运行异常',unloaded='等待加载',running='已启用',stopped='已停用'}
function M:Snapshot()
  local rows = {}
  for _, def in ipairs(self.catalog) do
    local row=self:RuntimeState(def.id)
    row.name,row.description,row.settings=def.name,def.description,def.settings
    row.config=self:Get(def.id) or {}
    row.enabled=row.config.enabled==true
    row.status=phaseLabels[row.phase]
    rows[#rows+1]=row
  end
  local result={plugins=rows,ui=self.config.ui,hotkeys=self:Get('hotkeys'),message=self.message,revision=self.revision,metrics=dtnext.metrics()}
  self:AppendLocalSnapshot(result)
  for _,row in ipairs(rows) do
    local controller=self:Controller(row.id)
    if controller then controller:describe(row,result) end
  end
  return result
end
DTNEXT_MANAGER=M
DTNEXT_MANAGER_READY=1
DTNEXT_UPDATE=function(deadline) M:Update(deadline) end
DTNEXT_FRAME=function() if DTNEXT_OVERLAY then DTNEXT_OVERLAY:Pulse() end end
DTNEXT_EVERY_FRAME=function() M:Frame() end
return M
