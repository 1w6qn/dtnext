-- Plugin catalog, validated persistent settings and interval scheduler.
local previous=DTNEXT_MANAGER
if previous and previous.StopLocalPlugins then previous:StopLocalPlugins() end
local M = { revision = 1, nextRun = {}, applied = {}, errors = {}, updateErrors = {}, costs = {}, framePlugins={},frameFault={} }
local function clock()
  if CS and CS.UnityEngine and CS.UnityEngine.Time then return CS.UnityEngine.Time.realtimeSinceStartup end
  return os.clock()
end
local function option(key,label,extra)
  local value=extra or {}; value.key,value.label=key,label; return value
end
local function action(key,label) return option(key,label,{type='action'}) end
M.catalog = {
  { id = 'friend-login-time', name = '好友登录时间', description = '在好友卡片上显示最近登录的日期和精确时间，沿用游戏原生布局。',
    settings = { option('showSeconds', '显示秒数'),
      option('dateFormat', '日期格式', {labels={['yyyy-MM-dd']='年-月-日',['MM-dd']='月-日'}}),
      option('scanIntervalMs', '发现新卡片', {unit=' ms'}) } },
  { id = 'unity-log', name = '游戏日志', description = '收集 Unity 日志。默认只接收警告和错误，完整日志仅建议临时排查时启用。',
    settings = { option('level','收集级别',{labels={['error']='仅错误',['warning']='警告与错误',['info']='全部日志'}}) } },
  {id='frame-rate',name='帧率设置',description='设置 PC 客户端目标帧率。垂直同步可能限制实际帧率；停用时恢复插件接管前的值。',
    settings={option('targetFps','目标帧率',{unit=' FPS'}),option('disableVSync','关闭垂直同步')}},
  {id='battle',name='战斗辅助',description='统一管理血量、战斗控制、训练、随机序列与数据采集。常规战斗快捷键在“快捷键设置”调整；战斗中在倍速区操作；完整设置在主页工具箱内。',settings={}},
  {id='postprocess',name='Bloom 后处理',description='调整当前场景的 HGMobileBloom。停用后恢复插件接管前的参数；无后处理场景不做处理。',
    settings={option('intensity','泛光强度'),option('thresholdTenths','阈值 × 10')}},
  {id='network-monitor',name='网络监控与抓包',description='观察 HTTP、HGSDK 原生 Qt 请求与客户端 TCP 消息。HTTP 正文脱敏；TCP 原始正文须单独开启。HGSDK 仅限当前进程，Qt 响应取完成时未读缓冲区。',
    settings={option('captureBodies','采集 HTTP 正文（脱敏）'),
      option('fullHttpBodies','完整 HTTP 正文（单侧最多 4 MiB，脱敏）'),
      option('captureTcp','采集 TCP 消息'),
      option('captureTcpPayloads','采集 TCP 原始正文（不脱敏）'),
      option('captureHgsdk','采集 HGSDK／Qt HTTP'),
      option('capacity','保留记录数',{unit=' 条'}),
      option('bodyLimitKb','正文／TCP 前缀上限',{unit=' KiB'})}},
  {id='maa',name='MAA 集成',description='原生客户端接口：领取、公招、信用商店、仓库与干员数据、战斗作业。开启插件不会自动开始任务。',settings={
    option('copilotEnabled','启用 MAA 作业模块'),
    option('maaIntervalMs','作业观察间隔',{unit=' ms'}),
    option('maaWaitTimeoutSeconds','单步等待上限（0 不限）',{unit=' 秒'}),
    option('maaAutoSquad','自动开刷时按作业编队'),
    option('maaSquadIndex','自动编队改写的队伍',{unit=' 队'}),
    option('maaRunCount','自动开刷次数',{unit=' 次'}),
    option('recruitOverlay','原生公招界面显示计算结果'),
    option('fontSize','公招嵌入文字字号',{unit=' px'}),
    option('maxRows','公招最多推荐组合',{unit=' 组'}),
    option('showCandidates','公招显示候选干员'),
    option('fightTimes','原生代理重复次数',{unit=' 次'}),
    action('maaFightStart','开始原生代理（当前关卡）'),
    action('maaFightSelect','按剪贴板关卡代码自动选关并开刷'),
    action('maaFightPauseForSanity','当前关卡开刷（理智不足时等待手动恢复）'),
    action('maaFightStop','停止原生代理（不打断当前战斗）'),
    action('maaFightCopyReport','复制本次原生代理战报 JSON'),
    action('maaParadoxInspect','查看未通关悖论模拟'),
    action('maaParadoxStart','自动清理悖论模拟（在线找作业）'),
    action('maaParadoxStatus','查看悖论队列进度'),
    action('maaParadoxStop','停止悖论队列'),
    action('maaRerunStart','自动检测并完成复刻任务（消耗现有理智）'),
    action('maaRerunStatus','查看复刻活动任务进度'),
    action('maaRerunStop','停止复刻活动任务'),
    action('maaAwardDaily','领取日常任务奖励'),
    action('maaAwardWeekly','领取周常任务奖励'),
    action('maaAwardMail','领取邮件（需打开邮件）'),
    action('maaAwardCheckIn','签到（需打开签到）'),
    action('maaRecruitPreview','预览当前公招配置'),
    action('maaRecruitBatchPreview','公招列表：预览空闲槽'),
    action('maaRecruitBatchStart','公招列表：开始招募（消耗许可）'),
    action('maaRecruitBatchStop','停止公招队列'),
    action('maaRecruitCopy','复制逐槽公招结果 JSON'),
    action('maaMallCopy','复制信用商店商品 JSON'),
    action('maaMallStop','停止信用采购队列'),
    action('maaCreditClaim','领取昨日信用（打开会客室）'),
    action('maaCreditVisit','访问好友基建（打开好友列表，最多 10 人）'),
    action('maaCreditStop','停止信用领取或好友访问'),
    action('maaInfrastProducts','基建待办：收取制造产物'),
    action('maaInfrastOrders','基建待办：交付贸易订单'),
    action('maaInfrastTrust','基建待办：收取信赖'),
    action('maaShiftPlan','预览基建换班（复制方案 JSON）'),
    action('maaShiftImport','从剪贴板读取 MAA 排班并预览第一班'),
    action('maaShiftApply','执行上次基建换班预览'),
    action('maaShiftStatus','查看基建换班进度'),
    action('maaShiftStop','停止后续基建换班'),
    action('maaInfrastStop','停止基建任务'),
    action('maaClosePrepare','准备退出游戏'),
    action('maaCloseConfirm','确认退出游戏（仅准备后 10 秒内）'),
    action('maaCloseStop','取消尚未提交的退出'),
    action('maaCloseStatus','查看游戏关停状态'),
    action('maaThemeSave','从剪贴板保存主题候选（每行一个，空白清除）'),
    action('maaThemeCopy','复制已打开的原生主题列表 JSON'),
    action('maaThemeStart','执行主页主题切换'),
    action('maaThemeStatus','查看主题切换结果'),
    action('maaThemeStop','停止主题切换后续操作'),
    action('maaCopyDepot','复制仓库物品 JSON'),
    action('maaCopyOperBox','复制干员列表 JSON'),
    action('maaCopyOperProgress','复制干员养成 JSON'),
  }},
  {id='stronghold-helper',name='卫戍协议辅助',description='查看回合、经济和当前交战估算。在本地服务会话中，还可预览当前和后续回合的出怪清单。',settings={
    option('autoRefresh','打开看板时自动刷新'),
    option('refreshMs','快照刷新间隔',{unit=' ms'}),
    option('trainingCapture','自动导出本机单人训练数据'),
    action('copyTrainingPath','复制训练数据路径'),
    option('horizonSeconds','简化交战时间上限',{unit=' 秒'}),
    action('predict','刷新卫戍看板（一次）'),action('copy','复制卫戍看板数据')}},
  {id='local-service',name='本地游戏服务',description='将游戏登录和业务请求接到本机 DoctorateNext，使用本地测试身份。资源更新默认保持原通道。历史资源模式只适用于已启动的本机漫游服务；修改后请正常退出再启动客户端。',settings={option('port','本机服务端口'),option('historyResources','使用本机历史资源')}},
}
M.uiSettings = { option('openHome','打开工具箱时显示首页'),
  option('refreshIntervalMs','界面刷新间隔',{unit=' ms'}),
  option('scalePercent','界面缩放',{unit='%'}),
  option('opacityPercent','面板不透明度',{unit='%'}),
  option('logLimit','保留日志数量',{unit=' 条'}) }
-- Scene-owned widgets and the settings editor share named destinations.
M.quickPages={
  {key='quickBattle',id='battle',name='战斗辅助'},
  {key='quickStats',id='combat-stats',name='输出统计'},
  {key='quickBuffs',id='combat-buffs',name='入场增益'},
  {key='quickTimeline',id='combat-timeline',name='帧存档'},
  {key='quickVideo',id='combat-video',name='作战视频'},
  {key='quickMaa',id='maa',name='MAA 集成'},
  {key='quickStronghold',id='stronghold-helper',name='卫戍协议'},
  {key='quickJournal',id='runjournal',name='局内记录'},
  {key='quickDaily',id='home',name='今日速办'},
  {key='quickBindings',id='hotkeys',name='快捷键设置'},
}
M.hotkeySettings={
  option('overlayToggle','显示／隐藏原位 HUD'),
  option('battleNormal','恢复常规战斗模式'),
  option('battleSingle','选择单帧推进模式'),
  option('battleDouble','选择双帧推进模式'),
  option('battleHold','选择按住推进模式'),
  option('battleRelease','选择松开推进模式'),
  option('battleStep','推进／暂停战斗操作'),
  option('battleSpeed3','切换三倍速'),
  option('battleSpeed16','切换十六倍速'),
  option('enemyInspect','查看敌人（按住＋左键）')
}
for _,page in ipairs(M.quickPages) do
  M.hotkeySettings[#M.hotkeySettings+1]=option(page.key,'显示／收起 · '..page.name)
end
local hotkeyDefaults={}
local rules
M.config, M.message, rules = dtnext.config_get()
assert(type(rules)=='table' and rules.version==M.config.version,'配置规范与桥版本不一致')
M.message = M.message or '配置自动保存到 dtnext-plugins.json'
M.battleChildren={}
M.battleEnableKeys={}
for i,child in ipairs(rules.battleChildren) do
  M.battleChildren[i]=child.id
  M.battleEnableKeys[child.id]=child.enabledKey
end
M.battleMap={}
local function combat(key,label,source,sourceKey,extra)
  local setting=option(key,label,extra); setting.source=source; setting.sourceKey=sourceKey
  M.battleMap[key]=setting; return setting
end
local function battleToggle(source,label)
  return combat(M.battleEnableKeys[source],label,source,'enabled')
end
for _,def in ipairs(M.catalog) do if def.id=='battle' then def.settings={
  battleToggle('enemy-hp','显示敌方血量'),
  combat('fontSize','血量字号','enemy-hp','fontSize',{unit=' px'}),
  combat('scanIntervalMs','发现新血条','enemy-hp','scanIntervalMs',{unit=' ms'}),
  battleToggle('battle-tools','战斗快捷键'),
  combat('showTime','嵌入式作战计时','battle-tools','showTime'),
  combat('allow3x','允许三倍速快捷键','battle-tools','allow3x'),
  combat('allow16x','允许十六倍速快捷键','battle-tools','allow16x'),
  battleToggle('battle-camera','自由相机（F10 切换；Home 复位）'),
  combat('cameraSpeedPercent','自由相机灵敏度','battle-camera','cameraSpeedPercent',{unit='%'}),
  battleToggle('enemy-inspector','快捷键＋左键查看敌人'),
  combat('showRoute','预览移动路线','enemy-inspector','showRoute'),
  combat('highlight','青色标记选中敌人','enemy-inspector','highlight'),
  combat('refreshMs','敌人信息刷新','enemy-inspector','refreshMs',{unit=' ms'}),
  combat('inspectorPosition','选敌标注优先位置','enemy-inspector','position',{labels={['right-top']='上方／右',['left-top']='上方／左',['right-middle']='右侧',['left-middle']='左侧'}}),
  battleToggle('battle-stats','统计战斗伤害及治疗'),
  battleToggle('battle-buffs','显示入场增益和词条'),
  battleToggle('battle-timeline','启用帧存档'),
  battleToggle('battle-truth','采集战斗 JSONL'),
  combat('snapshots','采集单位快照','battle-truth','snapshots'),
  combat('tickInterval','快照间隔','battle-truth','tickInterval',{unit=' tick'}),
  combat('maxUnits','快照单位上限','battle-truth','maxUnits',{unit=' 个'}),
  battleToggle('battle-training','启用战斗训练功能'),
  combat('zeroCost','零费用','battle-training','zeroCost'),
  combat('zeroDeployCount','零部署数占用','battle-training','zeroDeployCount'),
  combat('deployAnywhere','随处部署','battle-training','deployAnywhere'),
  combat('zeroCooldown','零再部署冷却','battle-training','zeroCooldown'),
  combat('infiniteCost','无限费用','battle-training','infiniteCost'),
  combat('noSp','无需 SP','battle-training','noSp'),
  combat('autoSkill','自动释放技能','battle-training','autoSkill'),
  combat('godMode','干员无敌（训练）','battle-training','godMode'),
  combat('atkPercent','干员攻击力','battle-training','atkPercent',{unit='%'}),
  combat('attackSpeedPercent','干员攻击速度','battle-training','attackSpeedPercent',{unit='%'}),
  combat('retreatAll','全部撤退（执行一次）','battle-training','retreatAll',{type='action'}),
  combat('healAll','全体治疗（执行一次）','battle-training','healAll',{type='action'}),
  combat('buffUnit','给干员附加 Buff','battle-training','buffUnit',{type='action',button='输入参数',
    prompt='干员ID 或 #实例编号，空格，再填 Buff ID。输入不存在的目标可查看场上实例。'}),
  combat('spawnEnemy','召唤敌人','battle-training','spawnEnemy',{type='action',button='输入参数',
    prompt='敌人ID 起点行 起点列 终点行 终点列 [walk/fly]；行列从 0 开始，限本关已加载敌人。'}),
  combat('convertEnemy','策反敌人','battle-training','convertEnemy',{type='action',button='输入参数',
    prompt='输入目标 #实例编号。输入 #0 并执行，可查看场上可选敌人。'}),
  combat('infiniteAmmo','无限弹药','battle-training','infiniteAmmo'),
  combat('devourEnemies','吞噬敌人（持续清场）','battle-training','devourEnemies'),
  combat('globalRange','全局射程','battle-training','globalRange'),
  combat('airTargeting','对空','battle-training','airTargeting'),
  combat('trueAoe','真群体','battle-training','trueAoe'),
  combat('unlockCards','无禁用卡','battle-training','unlockCards'),
  combat('cloneSupport','克隆辅助（重复部署）','battle-training','cloneSupport'),
  combat('allowDuplicates','允许重复干员（含编队）','battle-training','allowDuplicates'),
  combat('formationSourceSlot','编队复制来源槽','battle-training','formationSourceSlot',{unit=' 号槽'}),
  combat('formationCopy','复制指定槽干员到空位','battle-training','formationCopy',{type='action'}),
  battleToggle('battle-rng','启用随机序列查看'),
  combat('rngStream','随机数流','battle-rng','rngStream',{labels={['important']='重要流',['trivial']='次要流'}}),
  combat('rngMode','序列预测调用方式','battle-rng','rngMode',{labels={['double']='原始 NextDouble',['value']='原生 Value',['dice']='原生 Dice 概率判定',['range']='整数区间 [下限,上限)'}}),
  combat('rngCount','连续预测调用次数','battle-rng','rngCount',{unit=' 次'}),
  combat('rngProbabilityPercent','Dice 概率','battle-rng','rngProbabilityPercent',{unit='%'}),
  combat('rngRangeMin','整数区间下限','battle-rng','rngRangeMin'),
  combat('rngRangeMax','整数区间上限（不含）','battle-rng','rngRangeMax'),
  combat('rngAdvanceCount','一次推进原始抽样数','battle-rng','rngAdvanceCount',{unit=' 次'}),
  combat('rngAllowEdit','允许修改随机状态（仍需暂停）','battle-rng','rngAllowEdit'),
} end end
-- Actions are transient and live in the sequence subview, never in saved settings.
for _,key in ipairs({'rngCheckpoint','rngRestore','rngAdvance','rngReseed','rngCopy','rngPaste'}) do
  combat(key,key,'battle-rng',key,{type='action'})
end
-- Keep the existing bridge schema as the source of defaults and ranges.
local statsSchema=rules.plugins['battle-stats'] or {}
for _,def in ipairs(M.catalog) do if def.id=='battle' then
  local function stat(field,key,label,options)
    if statsSchema[field] then
      def.settings[#def.settings+1]=combat(key,label,'battle-stats',field,options)
    end
  end
  stat('fontSize','statsFontSize','统计字号',{unit=' px'})
  stat('density','statsDensity','统计行距',{labels={compact='紧凑',normal='标准',relaxed='宽松'}})
  stat('align','statsAlign','统计对齐',{labels={left='左对齐',center='居中',right='右对齐'}})
  stat('position','statsPosition','击杀区停靠',{labels={['left-below']='下方靠左',['right-below']='下方靠右',left='左侧',right='右侧'}})
end end
local function bindSettings(id, settings)
  for _,row in ipairs(settings) do
    if row.type~='action' then
      local group=row.source or id
      local byKey=(group=='ui' or group=='hotkeys') and rules[group] or rules.plugins[group]
      local rule=assert(byKey and byKey[row.sourceKey or row.key], '缺少配置规范：'..group..'.'..row.key)
      row.type,row.default,row.required=rule.type,rule.default,rule.required
      row.min,row.max,row.step=rule.min,rule.max,rule.step
      if rule.type=='enum' then
        row.options={}
        for i,value in ipairs(rule.values) do
          row.options[i]={label=(row.labels or {})[value] or value,value=value}
        end
        row.labels=nil
      end
    end
  end
end
for _,def in ipairs(M.catalog) do bindSettings(def.id,def.settings) end
bindSettings('ui',M.uiSettings); bindSettings('hotkeys',M.hotkeySettings)
for _,row in ipairs(M.hotkeySettings) do hotkeyDefaults[row.key]=row.default end
local maaActions={maaImport=true,maaImportText=true,maaFile=true,maaStart=true,maaAutoStart=true,maaSearchStart=true,
  maaPause=true,maaResume=true,maaStop=true,maaClear=true,maaFightStart=true,maaFightSelect=true,maaFightPauseForSanity=true,maaFightStop=true,maaFightCopyReport=true,
  maaAwardDaily=true,maaAwardWeekly=true,maaAwardMail=true,maaAwardCheckIn=true,
  maaShiftPlan=true,maaShiftImport=true,maaShiftApply=true,maaShiftStatus=true,maaShiftStop=true,
  maaParadoxStart=true,maaParadoxStop=true,maaParadoxStatus=true,maaParadoxInspect=true,
  maaRerunStart=true,maaRerunStatus=true,maaRerunStop=true,
  maaClosePrepare=true,maaCloseConfirm=true,maaCloseStop=true,maaCloseStatus=true,
  maaThemeSave=true,maaThemeCopy=true,maaThemeStart=true,maaThemeStatus=true,maaThemeStop=true,
  maaRecruitPreview=true,maaRecruitBatchPreview=true,maaRecruitBatchStart=true,maaRecruitBatchStop=true,maaRecruitCopy=true,maaMallCopy=true,maaMallStop=true,maaCreditClaim=true,maaCreditVisit=true,maaCreditStop=true,maaInfrastProducts=true,maaInfrastOrders=true,maaInfrastTrust=true,maaInfrastStop=true,maaCopyDepot=true,maaCopyOperBox=true,maaCopyOperProgress=true}
function M:IsBattleChild(id)
  return self.battleEnableKeys[id]~=nil
end
function M:Get(id)
  if id=='ui' then return self.config.ui end
  if id=='hotkeys' then return self.config.hotkeys or hotkeyDefaults end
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
function M:RefreshFrames()
  self.framePlugins={}; self.needsInput=false
  for _,def in ipairs(self.catalog) do
    local plugin=(DTNEXT_PLUGINS or {})[def.id]
    local cfg=self:Get(def.id)
    if cfg and cfg.enabled and plugin and plugin.enabled and plugin.frame and not self.frameFault[def.id]
      and not self.errors[def.id] and not self.updateErrors[def.id] then
      local ok,wants=true,true
      if plugin.wantsFrame then ok,wants=pcall(plugin.wantsFrame,plugin) end
      if not ok then
        self.frameFault[def.id]=true;self.errors[def.id]=tostring(wants)
        self.revision=self.revision+1
        if def.id~='local-service' and type(plugin.disable)=='function' then pcall(plugin.disable,plugin) end
      elseif wants then
        self.framePlugins[#self.framePlugins+1]=plugin
        self.needsInput=self.needsInput or plugin.needsInput==true
      end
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
  if not ok and id~='local-service' and type(plugin.disable)=='function' then pcall(plugin.disable,plugin) end
  self.applied[id] = true; self.errors[id] = not ok and tostring(err) or nil
  self.updateErrors[id]=nil
  self.frameFault[id]=nil; self:RefreshFrames()
  self.nextRun[id] = 0; self.revision = self.revision + 1
  return ok and not self.errors[id]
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
  local enabled=cfg[self.battleEnableKeys[setting.source]]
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
      if cfg and cfg.enabled and plugin.enabled and not self.errors[id] and not self.updateErrors[id]
        and type(plugin.update)=='function' and stamp >= (self.nextRun[id] or 0) then
        local interval=tonumber(plugin.intervalMs or cfg.scanIntervalMs)
        if not interval or interval<0 or interval~=interval or interval==math.huge then interval=2000 end
        self.nextRun[id] = stamp + interval / 1000
        local started = clock()
        local ok, err = pcall(plugin.update, plugin)
        self.costs[id] = (clock()-started)*1000
        local nextError = not ok and tostring(err) or nil
        if self.updateErrors[id] ~= nextError then
          self.updateErrors[id] = nextError
          if nextError then
            -- Quarantine only the failing worker. Never change a live service route.
            if id~='local-service' and type(plugin.disable)=='function' then pcall(plugin.disable,plugin) end
            self:RefreshFrames()
          end
          self.revision = self.revision + 1
        end
      end
    end
  end
end
function M:Snapshot()
  local rows = {}
  for _, def in ipairs(self.catalog) do
    local plugin = (DTNEXT_PLUGINS or {})[def.id]
    local cfg = self:Get(def.id)
    local err=self.errors[def.id] or (plugin and plugin.error) or self.updateErrors[def.id]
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
