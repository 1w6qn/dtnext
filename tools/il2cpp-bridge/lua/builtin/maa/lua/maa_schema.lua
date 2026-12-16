-- MAA Copilot data only. No code loading, I/O, network or game calls.
-- Format evidence: MaaAssistantArknights CopilotConfig.cpp and copilot-schema.
local S={}
local MAX=2147483647
local defaultSupported={Deploy=true,Skill=true,Retreat=true,SpeedUp=true,SkillUsage=true,
  Output=true,SkillDaemon=true,ResetStopwatch=true,SetUnitLocation=true,BulletTime=true,MoveCamera=true}
local types={deploy='Deploy',skill='Skill',retreat='Retreat',speedup='SpeedUp',bullettime='BulletTime',
  skillusage='SkillUsage',output='Output',skilldaemon='SkillDaemon',donothing='SkillDaemon',
  movecamera='MoveCamera',resetstopwatch='ResetStopwatch',setunitlocation='SetUnitLocation',
  click='Click',swipe='Swipe',drawcard='DrawCard',checkifstartover='CheckIfStartOver',
  ['部署']='Deploy',['技能']='Skill',['撤退']='Retreat',['二倍速']='SpeedUp',['子弹时间']='BulletTime',
  ['技能用法']='SkillUsage',['打印']='Output',['输出']='Output',['摆完挂机']='SkillDaemon',['开摆']='SkillDaemon',
  ['移动镜头']='MoveCamera',['重置全局计时器']='ResetStopwatch',['设置干员位置']='SetUnitLocation',
  ['点击']='Click',['滑动']='Swipe',['抽卡']='DrawCard',['抽牌']='DrawCard',['调配']='DrawCard',
  ['调配干员']='DrawCard',['检查重开']='CheckIfStartOver'}
local directions={left='Left',right='Right',up='Up',down='Down',none='None',
  ['左']='Left',['右']='Right',['上']='Up',['下']='Down',['无']='None'}
local roles={warrior='WARRIOR',guard='WARRIOR',sniper='SNIPER',tank='TANK',defender='TANK',
  medic='MEDIC',support='SUPPORT',supporter='SUPPORT',caster='CASTER',special='SPECIAL',
  specialist='SPECIAL',pioneer='PIONEER',vanguard='PIONEER',
  ['近卫']='WARRIOR',['近卫干员']='WARRIOR',['狙击']='SNIPER',['狙击干员']='SNIPER',
  ['重装']='TANK',['重装干员']='TANK',['医疗']='MEDIC',['医疗干员']='MEDIC',
  ['辅助']='SUPPORT',['辅助干员']='SUPPORT',['术师']='CASTER',['术师干员']='CASTER',
  ['特种']='SPECIAL',['特种干员']='SPECIAL',['先锋']='PIONEER',['先锋干员']='PIONEER'}
local function fail(message) error('MAA 作业：'..message,0) end
local function finite(value)
  return type(value)=='number' and value==value and value~=math.huge and value~=-math.huge
end
local function integer(value,min,max,label)
  if not finite(value) or value~=math.floor(value) or value<min or value>max then fail(label..'必须为 '..min..'～'..max..' 的整数') end
  return value
end
local function plain(value,label)
  if type(value)~='table' or getmetatable(value)~=nil then fail(label..'必须是普通数据对象') end
end
local function object(value,allowed,label)
  plain(value,label)
  for key in pairs(value) do
    if type(key)~='string' or not allowed[key] then fail(label..'含未知字段 '..tostring(key)) end
  end
end
local function dense(value,limit,label,minimum)
  plain(value,label)
  local count=0
  for key in pairs(value) do
    if not finite(key) or key~=math.floor(key) or key<1 or key>limit then fail(label..'不是合法的连续数组或超过上限') end
    count=count+1
  end
  if count>limit or count<(minimum or 0) then fail(label..'数量不符合范围') end
  for index=1,count do if value[index]==nil then fail(label..'不是连续数组') end end
  return count
end
local function stringValue(value,label,limit,empty,multiline)
  if type(value)~='string' or #value>(limit or 256) then fail(label..'必须是有界字符串') end
  if value:find('[%z\1-\8\11\12\14-\31\127]') then fail(label..'含控制字符') end
  if not multiline and value:find('[\9\10\13]') then fail(label..'必须为单行文本') end
  if not empty and (value=='' or value:match('^%s*$')) then fail(label..'不能为空') end
  return value
end
local function display(value,label,limit)
  return stringValue(value,label,limit,true,true):gsub('<','‹'):gsub('>','›')
end
local function fieldInteger(value,key,min,max,default,label)
  if value[key]==nil then return default end
  return integer(value[key],min,max,label..'.'..key)
end
local function boundedInput(value)
  local active,nodes,bytes={},0,0
  local function visit(item,depth)
    nodes=nodes+1
    if nodes>100000 or depth>16 then fail('数据嵌套或节点数量超过上限') end
    local kind=type(item)
    if kind=='string' then
      if #item>65536 then fail('单个字符串超过 64 KiB') end
      bytes=bytes+#item; if bytes>512*1024 then fail('文本数据超过 512 KiB') end
    elseif kind=='number' then
      if not finite(item) then fail('数据含非有限数值') end
    elseif kind=='table' then
      plain(item,'数据')
      if active[item] then fail('数据含循环引用') end
      active[item]=true
      for key,child in pairs(item) do
        if type(key)~='string' and type(key)~='number' then fail('数据字段名类型无效') end
        visit(key,depth+1); visit(child,depth+1)
      end
      active[item]=nil
    elseif kind~='boolean' and kind~='nil' then fail('只接受 JSON 普通数据') end
  end
  visit(value,0)
end
local function point(value,label,fractional)
  if dense(value,2,label,2)~=2 then fail(label..'必须为二维坐标') end
  local out={}
  for index=1,2 do
    if fractional then
      if not finite(value[index]) or math.abs(value[index])>255 then fail(label..'必须为 -255～255 的有限坐标') end
      out[index]=value[index]
    else out[index]=integer(value[index],0,255,label..'['..index..']') end
  end
  return out
end
local requirementKeys={elite=true,level=true,skill_level=true,module=true,module_level=true,potential=true,potentiality=true}
local function requirements(value,label)
  if value==nil then return {elite=0,level=0,skill_level=0,module=-1} end
  object(value,requirementKeys,label)
  local function minimum(key,max)
    return math.max(0,fieldInteger(value,key,-1,max,0,label))
  end
  local out={elite=minimum('elite',2),level=minimum('level',90),skill_level=minimum('skill_level',10),
    module=fieldInteger(value,'module',-1,5,-1,label),module_level=minimum('module_level',3),
    potential=minimum('potential',6)}
  local alias=minimum('potentiality',6)
  if value.potential~=nil and value.potentiality~=nil and out.potential~=alias then
    fail(label..'.potential 与 potentiality 不一致')
  end
  if out.module==0 and out.module_level>0 then fail(label..' 不使用模组时不能要求模组等级') end
  out.potential=math.max(out.potential,alias)
  return out
end
local function usage(value,label)
  local result=integer(value,0,3,label)
  if result==3 then fail(label..'=3 的自动判断时机尚未实现') end
  return result
end
local operatorKeys={name=true,role=true,skill=true,skill_usage=true,skill_times=true,requirements=true}
local function operator(value,label)
  object(value,operatorKeys,label)
  local out={name=stringValue(value.name,label..'.name',256),skill=fieldInteger(value,'skill',0,3,0,label),
    skill_usage=usage(value.skill_usage==nil and 0 or value.skill_usage,label..'.skill_usage'),
    skill_times=fieldInteger(value,'skill_times',1,10000,1,label),requirements=requirements(value.requirements,label..'.requirements')}
  if value.role~=nil then
    local role=stringValue(value.role,label..'.role',64)
    out.role=roles[role:lower()]
    if not out.role then fail(label..'.role 职业未知') end
  end
  return out
end
local actionKeys={type=true,kills=true,costs=true,cost_changes=true,cooling=true,elapsed_time=true,time_elapsed=true,
  name=true,role=true,location=true,direction=true,skill_usage=true,skill_times=true,pre_delay=true,post_delay=true,
  rear_delay=true,timeout=true,skip_if_not_ready=true,distance=true,doc=true,doc_color=true,condition_type=true}
local function aliases(value,a,b,default,label)
  if value[a]~=nil and value[b]~=nil and value[a]~=value[b] then fail(label..'的 '..a..' 与 '..b..' 冲突') end
  local out=value[a]
  if out==nil then out=value[b] end
  if out==nil then out=default end
  return integer(out,0,MAX,label..'.'..a)
end
local function compile(input,supported)
  boundedInput(input)
  plain(input,'作业')
  if input.type~=nil and input.type~='Copilot' then fail('仅支持普通战斗作业，不支持此作业类型：'..tostring(input.type)) end
  if input.stages~=nil then fail('不支持保全派驻或多关卡作业集') end
  if supported~=nil then plain(supported,'支持的动作集合') end
  supported=supported or defaultSupported
  local plan={stage_name=stringValue(input.stage_name,'stage_name',512),difficulty=fieldInteger(input,'difficulty',0,3,0,'作业'),
    opers={},groups={},actions={},warnings={},referenced_names={},doc={title='',details=''}}
  local function warn(message) if #plan.warnings<128 then plan.warnings[#plan.warnings+1]=message end end
  if input.minimum_required==nil then warn('旧作业未声明 minimum_required；按已支持的字段检查')
  else plan.minimum_required=stringValue(input.minimum_required,'minimum_required',64) end
  if input.doc~=nil then
    object(input.doc,{title=true,details=true,title_color=true,details_color=true},'doc')
    if input.doc.title~=nil then plan.doc.title=display(input.doc.title,'doc.title',512) end
    if input.doc.details~=nil then plan.doc.details=display(input.doc.details,'doc.details',16384) end
    for _,key in ipairs({'title_color','details_color'}) do
      if input.doc[key]~=nil then plan.doc[key]=stringValue(input.doc[key],'doc.'..key,64,true) end
    end
  end
  local names={}
  local rootOpers=input.opers==nil and {} or input.opers
  for index=1,dense(rootOpers,64,'opers') do
    local value=operator(rootOpers[index],'opers['..index..']')
    if names[value.name] then fail('重复的干员／群组标识：'..value.name) end
    names[value.name]='operator'; plan.opers[#plan.opers+1]=value
  end
  local groups=input.groups==nil and {} or input.groups
  for index=1,dense(groups,64,'groups') do
    local group=groups[index]; local label='groups['..index..']'
    object(group,{name=true,opers=true},label)
    local groupName=stringValue(group.name,label..'.name',256)
    if names[groupName] then fail('重复的干员／群组标识：'..groupName) end
    names[groupName]='group'
    local normalized={name=groupName,opers={}}; local candidates={}
    for candidate=1,dense(group.opers,32,label..'.opers',1) do
      local value=operator(group.opers[candidate],label..'.opers['..candidate..']')
      if value.name==groupName or candidates[value.name] then fail(label..'含重复或自引用候选：'..value.name) end
      candidates[value.name]=true; normalized.opers[#normalized.opers+1]=value
    end
    plan.groups[#plan.groups+1]=normalized
  end
  local referenced,stopwatch,daemon={},false,false
  for index=1,dense(input.actions,4096,'actions') do
    local original=input.actions[index]; local label='步骤 '..index
    object(original,actionKeys,label)
    local rawType=original.type==nil and 'Deploy' or stringValue(original.type,label..'.type',64)
    local kind=types[rawType:lower()]
    if not kind then fail(label..'未知动作类型：'..rawType) end
    if not supported[kind] then fail(label..'动作 '..kind..' 当前尚未适配，未导入任何步骤') end
    if original.condition_type~=nil and integer(original.condition_type,0,MAX,label..'.condition_type')~=0 then fail(label..'仅支持且关系 condition_type=0') end
    local action={type=kind,kills=fieldInteger(original,'kills',0,MAX,0,label),costs=fieldInteger(original,'costs',0,MAX,0,label),
      cost_changes=fieldInteger(original,'cost_changes',-MAX-1,MAX,0,label),cooling=fieldInteger(original,'cooling',-1,128,-1,label),
      pre_delay=fieldInteger(original,'pre_delay',0,MAX,0,label),post_delay=aliases(original,'post_delay','rear_delay',0,label),
      timeout=fieldInteger(original,'timeout',-1,MAX,MAX,label),
      elapsed_time=aliases(original,'elapsed_time','time_elapsed',0,label),
      doc=original.doc==nil and '' or display(original.doc,label..'.doc',2048)}
    action.time_elapsed=action.elapsed_time
    if daemon then warn(label..'位于 SkillDaemon 之后，战斗结束前不会执行') end
    if action.elapsed_time>0 and not stopwatch then fail(label..'使用全局计时前必须先有 ResetStopwatch') end
    if original.rear_delay~=nil then warn(label..'使用旧 rear_delay，已规范为 post_delay') end
    if original.time_elapsed~=nil then warn(label..'使用文档拼写 time_elapsed，与源码 elapsed_time 按同值兼容') end
    if original.name~=nil then
      action.name=stringValue(original.name,label..'.name',256)
      if not referenced[action.name] then
        referenced[action.name]=true; plan.referenced_names[#plan.referenced_names+1]=action.name
      end
    end
    if original.role~=nil then
      local role=stringValue(original.role,label..'.role',64); action.role=roles[role:lower()]
      if not action.role then fail(label..'.role 职业未知') end
    end
    if original.location~=nil then action.location=point(original.location,label..'.location',false) end
    if original.direction~=nil then
      local direction=stringValue(original.direction,label..'.direction',32)
      action.direction=directions[direction:lower()]
      if not action.direction then fail(label..'未知部署朝向：'..direction) end
    end
    if original.doc_color~=nil then action.doc_color=stringValue(original.doc_color,label..'.doc_color',64,true) end
    if original.skip_if_not_ready~=nil then
      if type(original.skip_if_not_ready)~='boolean' then fail(label..'.skip_if_not_ready 必须为布尔值') end
      if kind~='Skill' then fail(label..'.skip_if_not_ready 仅适用于 Skill') end
      action.skip_if_not_ready=original.skip_if_not_ready
      if action.skip_if_not_ready then
        if original.timeout~=nil and original.timeout~=0 then fail(label..'.skip_if_not_ready 与非零 timeout 冲突') end
        action.timeout=0; warn(label..'skip_if_not_ready 已规范为零等待技能尝试')
      end
    end
    if original.skill_usage~=nil then action.skill_usage=usage(original.skill_usage,label..'.skill_usage') end
    if original.skill_times~=nil then action.skill_times=integer(original.skill_times,1,10000,label..'.skill_times') end
    if kind=='Deploy' then
      if not action.name or not action.location then fail(label..'部署必须指定 name 和 location') end
      if not action.direction then action.direction='Right'; warn(label..'省略朝向按 MAA 默认向右') end
    elseif kind=='Skill' or kind=='Retreat' or kind=='BulletTime' or kind=='SkillUsage' or kind=='SetUnitLocation' then
      if not action.name and not action.location then fail(label..kind..' 必须指定 name 或 location') end
      if kind=='SkillUsage' and action.name and action.location then fail(label..'SkillUsage 不能同时指定 name 和 location') end
      if kind=='SetUnitLocation' and (not action.name or not action.location) then fail(label..'SetUnitLocation 必须同时指定 name 和 location') end
    end
    if kind=='SkillUsage' then
      if action.skill_usage==nil then fail(label..'SkillUsage 缺少 skill_usage') end
      action.skill_times=action.skill_times or 1
    elseif original.skill_usage~=nil or original.skill_times~=nil then fail(label..'技能用法字段仅适用于 SkillUsage') end
    if kind=='MoveCamera' then action.distance=point(original.distance,label..'.distance',true)
    elseif original.distance~=nil then fail(label..'.distance 仅适用于 MoveCamera') end
    if kind=='Click' or kind=='Swipe' or kind=='DrawCard' or kind=='CheckIfStartOver' then
      fail(label..kind..' 缺少已核实的执行字段契约，当前不支持')
    end
    if kind=='ResetStopwatch' then stopwatch=true end
    if kind=='SkillDaemon' then daemon=true end
    plan.actions[#plan.actions+1]=action
  end
  if #plan.actions==0 then warn('作业没有动作；不会自动部署或开启技能') end
  return plan
end
function S.compile(input,supported)
  local ok,result=pcall(compile,input,supported)
  if ok then return result end
  return nil,tostring(result)
end
DTNEXT_MAA_SCHEMA=S
return S
