-- Plugin catalog, validated persistent settings and interval scheduler.
local previous=DTNEXT_MANAGER
if previous and previous.StopLocalPlugins then previous:StopLocalPlugins() end
local M = { revision = 1, nextRun = {}, applied = {}, errors = {}, costs = {}, framePlugins={},frameFault={} }
local function clock()
  if CS and CS.UnityEngine and CS.UnityEngine.Time then return CS.UnityEngine.Time.realtimeSinceStartup end
  return os.clock()
end
local function option(key, label, kind, extra)
  local value = extra or {}; value.key, value.label, value.type = key, label, kind; return value
end
M.catalog = {
  { id = 'friend-login-time', name = '好友登录时间', description = '在好友卡片上显示最近登录的日期和精确时间，沿用游戏原生布局。',
    settings = { option('showSeconds', '显示秒数', 'bool'),
      option('dateFormat', '日期格式', 'enum', {options={{label='年-月-日',value='yyyy-MM-dd'},{label='月-日',value='MM-dd'}}}),
      option('scanIntervalMs', '发现新卡片', 'int', {min=500,max=10000,step=500,unit=' ms'}) } },
  { id = 'unity-log', name = '游戏日志', description = '收集 Unity 日志。默认只接收警告和错误，完整日志仅建议临时排查时启用。',
    settings = { option('level','收集级别','enum',{options={{label='仅错误',value='error'},{label='警告与错误',value='warning'},{label='全部日志',value='info'}}}) } },
  {id='frame-rate',name='帧率设置',description='设置 PC 客户端目标帧率。垂直同步可能限制实际帧率；停用时恢复插件接管前的值。',
    settings={option('targetFps','目标帧率','int',{min=30,max=360,step=30,unit=' FPS'}),option('disableVSync','关闭垂直同步','bool')}},
  {id='battle',name='战斗辅助',description='统一管理血量、战斗控制、训练、随机序列与数据采集。常规战斗快捷键在“快捷键设置”调整；顶部原生控制栏可打开设置。',settings={}},
  {id='postprocess',name='Bloom 后处理',description='调整当前场景的 HGMobileBloom。停用后恢复插件接管前的参数；无后处理场景不做处理。',
    settings={option('intensity','泛光强度','int',{min=1,max=10,step=1}),option('thresholdTenths','阈值 × 10','int',{min=1,max=20,step=1})}},
  {id='network-monitor',name='网络监控与抓包',description='观察 HTTP、HGSDK 原生 Qt 请求与客户端 TCP 消息。HTTP 正文脱敏；TCP 原始正文须单独开启。HGSDK 仅限当前进程，Qt 响应取完成时未读缓冲区。',
    settings={option('captureBodies','采集 HTTP 正文（脱敏）','bool'),
      option('captureTcp','采集 TCP 消息','bool'),
      option('captureTcpPayloads','采集 TCP 原始正文（不脱敏）','bool'),
      option('captureHgsdk','采集 HGSDK／Qt HTTP','bool'),
      option('capacity','保留记录数','int',{min=20,max=500,step=20,unit=' 条'}),
      option('bodyLimitKb','正文／TCP 前缀上限','int',{min=1,max=64,step=1,unit=' KiB'})}},
  {id='maa',name='MAA 集成',description='原生客户端接口：领取、公招、信用商店、仓库与干员数据、战斗作业。开启插件不会自动开始任务。',settings={
    option('copilotEnabled','启用 MAA 作业模块','bool'),
    option('maaIntervalMs','作业观察间隔','int',{min=25,max=250,step=25,unit=' ms'}),
    option('maaWaitTimeoutSeconds','单步等待上限（0 不限）','int',{min=0,max=3600,step=30,unit=' 秒'}),
    option('maaAutoSquad','自动开刷时按作业编队','bool'),
    option('maaSquadIndex','自动编队改写的队伍','int',{min=1,max=4,step=1,unit=' 队'}),
    option('maaRunCount','自动开刷次数','int',{min=1,max=999,step=1,unit=' 次'}),
    option('recruitOverlay','原生公招界面显示计算结果','bool'),
    option('fontSize','公招嵌入文字字号','int',{min=12,max=22,step=2,unit=' px'}),
    option('maxRows','公招最多推荐组合','int',{min=1,max=4,step=1,unit=' 组'}),
    option('showCandidates','公招显示候选干员','bool'),
    option('fightTimes','原生代理重复次数','int',{min=1,max=99,step=1,unit=' 次'}),
    option('maaFightStart','开始原生代理（当前关卡）','action'),
    option('maaFightSelect','按剪贴板关卡代码自动选关并开刷','action'),
    option('maaFightPauseForSanity','当前关卡开刷（理智不足时等待手动恢复）','action'),
    option('maaFightStop','停止原生代理（不打断当前战斗）','action'),
    option('maaFightCopyReport','复制本次原生代理战报 JSON','action'),
    option('maaAwardDaily','领取日常任务奖励','action'),
    option('maaAwardWeekly','领取周常任务奖励','action'),
    option('maaAwardMail','领取邮件（需打开邮件）','action'),
    option('maaAwardCheckIn','签到（需打开签到）','action'),
    option('maaRecruitPreview','预览当前公招配置','action'),
    option('maaRecruitBatchPreview','公招列表：预览空闲槽','action'),
    option('maaRecruitBatchStart','公招列表：开始招募（消耗许可）','action'),
    option('maaRecruitBatchStop','停止公招队列','action'),
    option('maaRecruitCopy','复制逐槽公招结果 JSON','action'),
    option('maaMallCopy','复制信用商店商品 JSON','action'),
    option('maaMallStop','停止信用采购队列','action'),
    option('maaCreditClaim','领取昨日信用（打开会客室）','action'),
    option('maaCreditVisit','访问好友基建（打开好友列表，最多 10 人）','action'),
    option('maaCreditStop','停止信用领取或好友访问','action'),
    option('maaInfrastProducts','基建待办：收取制造产物','action'),
    option('maaInfrastOrders','基建待办：交付贸易订单','action'),
    option('maaInfrastTrust','基建待办：收取信赖','action'),
    option('maaInfrastStop','停止基建任务','action'),
    option('maaCopyDepot','复制仓库物品 JSON','action'),
    option('maaCopyOperBox','复制干员列表 JSON','action'),
    option('maaCopyOperProgress','复制干员养成 JSON','action'),
  }},
  {id='stronghold-helper',name='卫戍协议辅助',description='查看回合、经济和当前交战估算。在本地服务会话中，还可预览当前和后续回合的出怪清单。',settings={
    option('autoRefresh','打开看板时自动刷新','bool'),
    option('refreshMs','快照刷新间隔','int',{min=500,max=5000,step=500,unit=' ms'}),
    option('horizonSeconds','简化交战时间上限','int',{min=30,max=300,step=30,unit=' 秒'}),
    option('predict','刷新卫戍看板（一次）','action'),option('copy','复制卫戍看板数据','action')}},
  {id='local-service',name='本地游戏服务',description='将游戏登录和业务请求接到本机 DoctorateNext，使用本地测试身份。资源更新保持原通道。开始登录后切换服务需正常退出客户端。',settings={option('port','本机服务端口','int',{min=1024,max=65535,step=1})}},
}
M.uiSettings = { option('openHome','打开面板时显示首页','bool'),
  option('refreshIntervalMs','界面刷新间隔','int',{min=100,max=1000,step=50,unit=' ms'}),
  option('scalePercent','界面缩放','int',{min=80,max=140,step=10,unit='%'}),
  option('opacityPercent','面板不透明度','int',{min=20,max=100,step=5,unit='%'}),
  option('logLimit','保留日志数量','int',{min=20,max=200,step=20,unit=' 条'}) }
M.hotkeySettings={
  option('overlayToggle','显示／收起插件面板','hotkey',{default='F8',required=true}),
  option('battleNormal','恢复常规战斗模式','hotkey',{default='C'}),
  option('battleSingle','选择单帧推进模式','hotkey',{default='1'}),
  option('battleDouble','选择双帧推进模式','hotkey',{default='2'}),
  option('battleHold','选择按住推进模式','hotkey',{default='F'}),
  option('battleRelease','选择松开推进模式','hotkey',{default='R'}),
  option('battleStep','推进／暂停战斗操作','hotkey',{default='X'}),
  option('battleSpeed3','切换三倍速','hotkey',{default='3'}),
  option('battleSpeed16','切换十六倍速','hotkey',{default='4'}),
  option('enemyInspect','查看敌人（按住＋左键）','hotkey',{default='Z'})
}
local hotkeyDefaults={}
for _,setting in ipairs(M.hotkeySettings) do hotkeyDefaults[setting.key]=setting.default end
M.config, M.message = dtnext.config_get()
M.message = M.message or '配置自动保存到 dtnext-plugins.json'
M.battleChildren={'enemy-hp','battle-tools','enemy-inspector','battle-truth','battle-training','battle-rng','battle-camera'}
M.battleMap={}
local function combat(key,label,kind,source,sourceKey,extra)
  local setting=option(key,label,kind,extra); setting.source=source; setting.sourceKey=sourceKey
  M.battleMap[key]=setting; return setting
end
for _,def in ipairs(M.catalog) do if def.id=='battle' then def.settings={
  combat('hpEnabled','显示敌方血量','bool','enemy-hp','enabled'),
  combat('fontSize','血量字号','int','enemy-hp','fontSize',{min=12,max=28,step=2,unit=' px'}),
  combat('scanIntervalMs','发现新血条','int','enemy-hp','scanIntervalMs',{min=500,max=10000,step=500,unit=' ms'}),
  combat('controlsEnabled','战斗快捷键','bool','battle-tools','enabled'),
  combat('showTime','嵌入式计时与控制栏','bool','battle-tools','showTime'),
  combat('allow3x','允许三倍速快捷键','bool','battle-tools','allow3x'),
  combat('allow16x','允许十六倍速快捷键','bool','battle-tools','allow16x'),
  combat('cameraEnabled','自由相机（F10 切换；Home 复位）','bool','battle-camera','enabled'),
  combat('cameraSpeedPercent','自由相机灵敏度','int','battle-camera','cameraSpeedPercent',{min=25,max=300,step=25,unit='%'}),
  combat('inspectorEnabled','快捷键＋左键查看敌人','bool','enemy-inspector','enabled'),
  combat('showRoute','预览移动路线','bool','enemy-inspector','showRoute'),
  combat('highlight','青色标记选中敌人','bool','enemy-inspector','highlight'),
  combat('refreshMs','敌人信息刷新','int','enemy-inspector','refreshMs',{min=50,max=500,step=50,unit=' ms'}),
  combat('recordingEnabled','采集战斗 JSONL','bool','battle-truth','enabled'),
  combat('snapshots','采集单位快照','bool','battle-truth','snapshots'),
  combat('tickInterval','快照间隔','int','battle-truth','tickInterval',{min=10,max=300,step=10,unit=' tick'}),
  combat('maxUnits','快照单位上限','int','battle-truth','maxUnits',{min=64,max=1024,step=64,unit=' 个'}),
  combat('trainingEnabled','启用战斗训练功能','bool','battle-training','enabled'),
  combat('zeroCost','零费用','bool','battle-training','zeroCost'),
  combat('zeroDeployCount','零部署数占用','bool','battle-training','zeroDeployCount'),
  combat('deployAnywhere','随处部署','bool','battle-training','deployAnywhere'),
  combat('zeroCooldown','零再部署冷却','bool','battle-training','zeroCooldown'),
  combat('infiniteCost','无限费用','bool','battle-training','infiniteCost'),
  combat('noSp','无需 SP','bool','battle-training','noSp'),
  combat('autoSkill','自动释放技能','bool','battle-training','autoSkill'),
  combat('godMode','干员无敌（训练）','bool','battle-training','godMode'),
  combat('atkPercent','干员攻击力','int','battle-training','atkPercent',{min=100,max=1000,step=50,unit='%'}),
  combat('attackSpeedPercent','干员攻击速度','int','battle-training','attackSpeedPercent',{min=100,max=1000,step=50,unit='%'}),
  combat('retreatAll','全部撤退（执行一次）','action','battle-training','retreatAll'),
  combat('healAll','全体治疗（执行一次）','action','battle-training','healAll'),
  combat('infiniteAmmo','无限弹药','bool','battle-training','infiniteAmmo'),
  combat('devourEnemies','吞噬敌人（持续清场）','bool','battle-training','devourEnemies'),
  combat('globalRange','全局射程','bool','battle-training','globalRange'),
  combat('airTargeting','对空','bool','battle-training','airTargeting'),
  combat('trueAoe','真群体','bool','battle-training','trueAoe'),
  combat('unlockCards','无禁用卡','bool','battle-training','unlockCards'),
  combat('cloneSupport','克隆辅助（重复部署）','bool','battle-training','cloneSupport'),
  combat('allowDuplicates','允许重复干员（含编队）','bool','battle-training','allowDuplicates'),
  combat('formationSourceSlot','编队复制来源槽','int','battle-training','formationSourceSlot',{min=1,max=12,step=1,unit=' 号槽'}),
  combat('formationCopy','复制指定槽干员到空位','action','battle-training','formationCopy'),
  combat('rngEnabled','启用随机序列查看','bool','battle-rng','enabled'),
  combat('rngStream','随机数流','enum','battle-rng','rngStream',{options={{label='重要流',value='important'},{label='次要流',value='trivial'}}}),
  combat('rngMode','序列预测调用方式','enum','battle-rng','rngMode',{options={{label='原始 NextDouble',value='double'},{label='原生 Value',value='value'},{label='原生 Dice 概率判定',value='dice'},{label='整数区间 [下限,上限)',value='range'}}}),
  combat('rngCount','连续预测调用次数','int','battle-rng','rngCount',{min=1,max=12,step=1,unit=' 次'}),
  combat('rngProbabilityPercent','Dice 概率','int','battle-rng','rngProbabilityPercent',{min=0,max=100,step=1,unit='%'}),
  combat('rngRangeMin','整数区间下限','int','battle-rng','rngRangeMin',{min=-2147483648,max=2147483647,step=1}),
  combat('rngRangeMax','整数区间上限（不含）','int','battle-rng','rngRangeMax',{min=-2147483648,max=2147483647,step=1}),
  combat('rngAdvanceCount','一次推进原始抽样数','int','battle-rng','rngAdvanceCount',{min=1,max=10000,step=1,unit=' 次'}),
  combat('rngAllowEdit','允许修改随机状态（仍需暂停）','bool','battle-rng','rngAllowEdit'),
} end end
-- Actions are transient and live in the sequence subview, never in saved settings.
for _,key in ipairs({'rngCheckpoint','rngRestore','rngAdvance','rngReseed','rngCopy','rngPaste'}) do
  combat(key,key,'action','battle-rng',key)
end
local maaActions={maaImport=true,maaImportText=true,maaFile=true,maaStart=true,maaAutoStart=true,
  maaPause=true,maaResume=true,maaStop=true,maaClear=true,maaFightStart=true,maaFightSelect=true,maaFightPauseForSanity=true,maaFightStop=true,maaFightCopyReport=true,
  maaAwardDaily=true,maaAwardWeekly=true,maaAwardMail=true,maaAwardCheckIn=true,
  maaRecruitPreview=true,maaRecruitBatchPreview=true,maaRecruitBatchStart=true,maaRecruitBatchStop=true,maaRecruitCopy=true,maaMallCopy=true,maaMallStop=true,maaCreditClaim=true,maaCreditVisit=true,maaCreditStop=true,maaInfrastProducts=true,maaInfrastOrders=true,maaInfrastTrust=true,maaInfrastStop=true,maaCopyDepot=true,maaCopyOperBox=true,maaCopyOperProgress=true}
function M:IsBattleChild(id)
  for _,child in ipairs(self.battleChildren) do if child==id then return true end end
  return false
end
function M:Get(id)
  if id=='ui' then return self.config.ui end
  if id=='hotkeys' then return self.config.hotkeys or hotkeyDefaults end
  if id~='battle' then return self.config.plugins[id] end
  local config={enabled=not self.config.plugins.battle or self.config.plugins.battle.enabled}
  for key,setting in pairs(self.battleMap) do if setting.type~='action' then config[key]=(self.config.plugins[setting.source] or {})[setting.sourceKey] end end
  return config
end
function M:HotkeyLabel(key)
  local value=self:Get('hotkeys')[key]
  if type(value)~='string' or value=='' then value=hotkeyDefaults[key] end
  return value=='None' and '未绑定' or value or '未绑定'
end
function M:RefreshFrames()
  self.framePlugins={}; self.needsInput=false
  for _,def in ipairs(self.catalog) do
    local plugin=(DTNEXT_PLUGINS or {})[def.id]
    local cfg=self:Get(def.id)
    if cfg and cfg.enabled and plugin and plugin.enabled and plugin.frame and not self.frameFault[def.id]
      and (not plugin.wantsFrame or plugin:wantsFrame()) then
      self.framePlugins[#self.framePlugins+1]=plugin
      self.needsInput=self.needsInput or plugin.needsInput==true
    end
  end
  if dtnext.frame_enabled then dtnext.frame_enabled(#self.framePlugins>0) end
end
function M:Apply(id)
  if self:IsBattleChild(id) then id='battle' end
  local plugin = (DTNEXT_PLUGINS or {})[id]
  local settings = self:Get(id)
  if not plugin or not settings then return false end
  local ok, err = pcall(function()
    if plugin.configure then plugin:configure(settings) end
    if settings.enabled then
      if not plugin.enabled then plugin:enable() end
    elseif plugin.enabled or plugin.installed then plugin:disable() end
  end)
  self.applied[id] = true; self.errors[id] = not ok and tostring(err) or plugin.error
  self.frameFault[id]=nil; self:RefreshFrames()
  self.nextRun[id] = 0; self.revision = self.revision + 1
  return ok
end
function M:SetOption(id,key,value)
  if id=='battle' and self.battleMap[key] and self.battleMap[key].type=='action' then return false,'一次性操作不能保存为配置' end
  if not self:Get(id) then return false, '未知插件' end
  if self:Get(id)[key]==value then return true end
  local setting=id=='battle' and self.battleMap[key]
  local config, err = dtnext.config_set(setting and setting.source or id,setting and setting.sourceKey or key,value)
  if not config then self.message = tostring(err); self.revision = self.revision + 1; return false, err end
  self.config = config; self.message = '已保存配置'; self.revision = self.revision + 1
  if id ~= 'ui' and id ~= 'hotkeys' then self:Apply(id) end
  return true
end
function M:SetEnabled(id,value) return self:SetOption(id,'enabled',value) end
function M:Action(id,key,payload)
  if id=='maa' then
    if not maaActions[key] then return false,'未知 MAA 操作' end
    local item=(DTNEXT_PLUGINS or {}).maa
    if not item or not item.enabled then return false,'请先启用 MAA 集成' end
    local ok,result,err=pcall(item.action,item,key,payload)
    local success=ok and result~=nil and result~=false
    self.message=tostring(success and result or (err or result or '操作失败'))
    self.revision=self.revision+1
    self:RefreshFrames()
    return success,self.message
  end
  local setting=id=='battle' and self.battleMap[key]
  if id=='stronghold-helper' then
    for _,def in ipairs(self.catalog) do if def.id==id then
      for _,candidate in ipairs(def.settings) do if candidate.key==key and candidate.type=='action' then
        setting={type='action',source=id,sourceKey=key}
      end end
    end end
  end
  if not setting or setting.type~='action' then return false,'未知操作' end
  local plugin=(DTNEXT_PLUGINS or {})[setting.source]
  if id=='stronghold-helper' then
    if not plugin or not plugin.enabled or not (self:Get(id) or {}).enabled then return false,'请先启用卫戍协议辅助' end
    local ok,result,err=pcall(plugin.action,plugin,key,payload)
    local success=ok and result~=nil and result~=false
    self.message=tostring(success and result or (err or result or '操作失败')); self.revision=self.revision+1
    return success,self.message
  end
  local cfg=self:Get('battle')
  local enableKeys={['battle-rng']='rngEnabled',['battle-training']='trainingEnabled'}
  local enabled=cfg[enableKeys[setting.source] or '']
  if not cfg.enabled or not enabled or not plugin or not plugin.enabled then
    self.message=setting.source=='battle-rng' and '请先启用战斗辅助与随机序列查看'
      or '请先启用战斗辅助与战斗训练功能'
    self.revision=self.revision+1; return false,self.message
  end
  local ok,count,err=pcall(plugin.action,plugin,setting.sourceKey,payload)
  local success=ok and count~=nil and count~=false
  self.message=success and (type(count)=='number' and ('操作完成：'..tostring(count)..' 个') or tostring(count)) or tostring(err or count or '操作失败')
  self.revision=self.revision+1
  local battle=(DTNEXT_PLUGINS or {}).battle
  if battle and battle.refreshFrames then battle:refreshFrames() end
  self:RefreshFrames()
  return success,self.message
end
function M:Reset(id)
  local config, err = dtnext.config_reset(id)
  if not config then self.message = tostring(err); self.revision = self.revision + 1; return false, err end
  self.config = config; self.message = '已恢复默认配置'; self.revision = self.revision + 1
  if id ~= 'ui' and id ~= 'hotkeys' then self:Apply(id) end
  return true
end
function M:Update()
  local stamp = clock()
  for _, def in ipairs(self.catalog) do
    local id, plugin = def.id, (DTNEXT_PLUGINS or {})[def.id]
    if plugin then
      if not self.applied[id] then self:Apply(id) end
      local cfg = self:Get(id)
      if cfg.enabled and plugin.enabled and type(plugin.update)=='function' and stamp >= (self.nextRun[id] or 0) then
        self.nextRun[id] = stamp + (plugin.intervalMs or cfg.scanIntervalMs or 2000) / 1000
        local started = clock()
        local ok, err = pcall(plugin.update, plugin)
        self.costs[id] = (clock()-started)*1000
        if not ok then self.errors[id] = tostring(err) end
      end
    end
  end
end
function M:Snapshot()
  local rows = {}
  for _, def in ipairs(self.catalog) do
    local plugin = (DTNEXT_PLUGINS or {})[def.id]
    local cfg = self:Get(def.id)
    local err=self.errors[def.id] or (plugin and plugin.error)
    rows[#rows+1] = {id=def.id,name=def.name,description=def.description,enabled=cfg and cfg.enabled or false,settings=def.settings,
      status=err and '运行异常' or (plugin and (plugin.enabled and '已启用' or '已停用') or '等待加载'),
      error=err,config=cfg or {},costMs=self.costs[def.id] or 0}
  end
  return {plugins=rows,ui=self.config.ui,hotkeys=self:Get('hotkeys'),message=self.message,revision=self.revision,metrics=dtnext.metrics()}
end
function M:Frame()
  local ok,frame=pcall(function() return CS.UnityEngine.Time.frameCount end)
  if ok and frame~=nil then if frame==self.lastFrame then return end; self.lastFrame=frame end
  local input=self.needsInput and dtnext.input() or {}
  local changed=false
  for _,plugin in ipairs(self.framePlugins) do
    if not self.frameFault[plugin.name] then
      local success,err=pcall(plugin.frame,plugin,input)
      if not success then
        self.frameFault[plugin.name]=true; self.errors[plugin.name]=tostring(err); self.revision=self.revision+1
        pcall(plugin.disable,plugin)
        changed=true
      end
    end
  end
  if changed then self:RefreshFrames() end
end
DTNEXT_MANAGER = M
DTNEXT_MANAGER_READY = 1
DTNEXT_UPDATE = function() M:Update() end
DTNEXT_FRAME = function() if DTNEXT_OVERLAY then DTNEXT_OVERLAY:Pulse() end end
DTNEXT_EVERY_FRAME = function() M:Frame() end
return M
