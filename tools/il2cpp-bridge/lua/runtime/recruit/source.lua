-- Read-only adapters for the client's public recruitment model and table data.
local B=DTNEXT_BATTLE
local D={readers={}}
local function get(o,k,default) return B.get(o,k,default) end
local function num(v) return B.number(v) or (B.enum and B.enum(v)) end
local function integer(v,min,max,label)
  local n=num(v)
  if not n or n~=math.floor(n) or n<min or n>max then error(label..'不可读取',0) end
  return n
end
local function each(list,limit,fn)
  if list==nil then error('缺少招募列表',0) end
  if type(list)=='table' and get(list,'Length')==nil and get(list,'Count')==nil then
    if #list>limit then error('招募列表超过上限',0) end
    for i,v in ipairs(list) do fn(v,i-1) end
    return
  end
  local n=integer(get(list,'Length',get(list,'Count')),0,limit,'招募列表长度')
  for i=0,n-1 do fn(list[i],i) end
end
local function pairsOf(dict,limit,fn)
  if dict==nil then error('缺少招募字典',0) end
  if type(dict)=='table' and get(dict,'GetEnumerator')==nil then
    local n=0; for k,v in pairs(dict) do n=n+1; if n>limit then error('招募字典超过上限',0) end; fn(k,v) end
    return
  end
  local iterator=dict:GetEnumerator()
  local ok,err=pcall(function()
    local count=0
    while iterator:MoveNext() do
      count=count+1; if count>limit then error('招募字典超过上限',0) end
      local pair=iterator.Current; fn(pair.Key,pair.Value)
    end
  end)
  pcall(function() iterator:Dispose() end)
  if not ok then error(err,0) end
end
local function name(v)
  if type(v)=='string' then return v end
  local ok,text=pcall(function() return v:ToString() end)
  return ok and tostring(text) or ''
end
local function trim(s) return s:match('^%s*(.-)%s*$') end
local function recruitNames(detail)
  if type(detail)~='string' or detail=='' or #detail>1024*1024 then error('当前招募名单不可读取',0) end
  local current,seen={},{}
  detail=detail:gsub('\\n','\n'):gsub('\r',''):gsub('<[^>]*>','')
  local rarity=nil
  for line in (detail..'\n'):gmatch('(.-)\n') do
    line=trim(line)
    local without,n=line:gsub('★','')
    if n>0 and trim(without)=='' then
      if n>6 then error('招募名单星级格式无效',0) end
      rarity=n
    elseif rarity and line~='' and not line:match('^%-+$') then
      for value in line:gmatch('[^/]+') do
        value=trim(value)
        if value~='' then
          if seen[value] and seen[value]~=rarity then error('招募名单存在同名星级冲突',0) end
          seen[value]=rarity; current[value]=rarity
        end
      end
    end
  end
  if not next(current) then error('招募说明未提供可核实的干员名单',0) end
  return current
end
local professionTags={WARRIOR=1,SNIPER=2,TANK=3,MEDIC=4,SUPPORT=5,CASTER=6,SPECIAL=7,PIONEER=8}
function D.normalize(gacha,characters)
  local ok,result=pcall(function()
    if not gacha or not characters then error('客户端招募表尚未就绪',0) end
    local out={tags={},pool={},timeRules={},specialRules={},topTagId=11,source='client-gacha-data'}
    local name2id={}
    each(gacha.gachaTags,128,function(tag)
      local id=integer(get(tag,'tagId'),1,2147483647,'招募标签 ID')
      local text=get(tag,'tagName')
      if type(text)~='string' or text=='' or #text>256 then error('招募标签名称不可读取',0) end
      if out.tags[id] and out.tags[id]~=text then error('招募标签 ID 重复',0) end
      out.tags[id]=text; name2id[text]=id
    end)
    if not out.tags[11] or not out.tags[14] then error('缺少高级／资深标签合同',0) end
    local listed=recruitNames(gacha.recruitDetail)
    local matched={}
    pairsOf(characters,4096,function(id,data)
      -- CharacterDB also contains trap_/token_ combat entities that can reuse
      -- an operator's localized name. Only operator records can be recruited.
      if type(id)~='string' or not id:match('^char_') then return end
      local display=get(data,'name'); local alias=get(data,'appellation')
      local listedRarity=listed[display] or listed[alias]
      if listedRarity then
        if type(id)~='string' or id=='' or type(display)~='string' or display=='' then error('招募干员标识不可读取',0) end
        local rarity=integer(get(data,'rarity'),0,5,'招募干员星级')+1
        if rarity~=listedRarity then error('招募名单与角色表星级不一致：'..display,0) end
        local tags={}
        each(get(data,'tagList'),128,function(text)
          local tag=name2id[text]; if tag then tags[tag]=true end
        end)
        local profession=professionTags[name(get(data,'profession'))]
        if not profession or not out.tags[profession] then error('招募职业映射不可读取：'..display,0) end
        tags[profession]=true
        local position=integer(get(data,'position'),1,3,'招募部署类型')
        if position==1 or position==3 then
          if not out.tags[9] then error('缺少近战标签',0) end; tags[9]=true
        end
        if position==2 or position==3 then
          if not out.tags[10] then error('缺少远程标签',0) end; tags[10]=true
        end
        if rarity==6 then tags[11]=true elseif rarity==5 then tags[14]=true end
        out.pool[#out.pool+1]={id=id,name=display,rarity=rarity,tags=tags}
        if listed[display] then matched[display]=true end
        if listed[alias] then matched[alias]=true end
      end
    end)
    for text in pairs(listed) do if not matched[text] then error('当前角色表缺少招募名单干员：'..text,0) end end
    if #out.pool==0 or #out.pool>2048 then error('当前招募池为空或超过上限',0) end
    table.sort(out.pool,function(a,b) return a.id<b.id end)
    local minimum,maximum=nil,nil
    pairsOf(gacha.recruitRarityTable,1024,function(minutes,range)
      local seconds=integer(minutes,1,1440,'招募时间')*60
      local low=integer(get(range,'rarityStart'),0,5,'招募最低星级')
      local high=integer(get(range,'rarityEnd'),low,5,'招募最高星级')
      out.timeRules[#out.timeRules+1]={minSeconds=seconds,maxSeconds=seconds,minRarity=low+1,maxRarity=high+1}
      minimum=math.min(minimum or seconds,seconds); maximum=math.max(maximum or seconds,seconds)
    end)
    if not minimum then error('缺少当前客户端招募时间表',0) end
    table.sort(out.timeRules,function(a,b) return a.minSeconds<b.minSeconds end)
    pairsOf(gacha.specialTagRarityTable,128,function(tag,values)
      local id=integer(tag,1,2147483647,'特殊招募标签')
      if not out.tags[id] then error('特殊招募标签不在当前标签表',0) end
      local rarities={}
      each(values,6,function(value) rarities[#rarities+1]=integer(value,0,5,'特殊招募星级')+1 end)
      if #rarities==0 then error('特殊招募星级为空',0) end
      -- Native BuildConfigRarityViewModel.InitData adds selected special-tag
      -- rarities independently of time. This is conditional on retaining tags,
      -- not the 9-hour guarantee described by the game's recruitment notice.
      out.specialRules[id]={minSeconds=minimum,maxSeconds=maximum,rarities=rarities,mode='override',rejectOutsideRange=true}
    end)
    if not out.specialRules[11] or not out.specialRules[14] then error('缺少高级／资深招募星级表',0) end
    out.minSeconds=minimum; out.maxSeconds=maximum
    out.specialRecommendedSeconds=maximum; out.recommendedSpecialTags={}
    for id in pairs(out.specialRules) do out.recommendedSpecialTags[id]=true end
    out.recruitNotice=trim((gacha.recruitDetail:match('^(.-)★') or ''):gsub('<[^>]*>',''):gsub('\\n','\n'))
    return out
  end)
  if ok then return result end
  return nil,tostring(result)
end
-- Some generated xLua bindings silently return nil for the inherited generic
-- CharacterDB.data property even after the native table is initialized.
-- Reflection invokes that exact read-only getter; never initialize or replace
-- the table, and never substitute a separately maintained recruitment pool.
local function readData(self,class,target,isStatic,label)
  local directOk,value=pcall(function()
    if isStatic then return class.data end
    return target.data
  end)
  if directOk and value~=nil then return value end
  local directReason=directOk and 'data 为空' or tostring(value)
  local reflectedOk,reflected=pcall(function()
    local reader=self.readers[label]
    if not reader or reader.class~=class then
      local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
      local kind=typeof(class)
      local property=nil
      for _=1,8 do
        if not kind then break end
        local candidate=kind:GetProperty('data',flags)
        if candidate then
          local getter=candidate:GetGetMethod(true)
          if getter and getter.IsStatic==isStatic then property=candidate; break end
        end
        kind=kind.BaseType
      end
      if not property then error('未找到符合静态／实例契约的 data 属性',0) end
      reader={class=class,property=property}; self.readers[label]=reader
    end
    if isStatic then return reader.property:GetValue(nil,nil) end
    return reader.property:GetValue(target,nil)
  end)
  if reflectedOk and reflected~=nil then return reflected end
  local reflectedReason=reflectedOk and 'data 为空' or tostring(reflected)
  return nil,label..'尚未就绪：直接访问 '..directReason..'；原生属性 '..reflectedReason
end
function D:load()
  local ok,gacha,characters,reason=pcall(function()
    local T=CS.Torappu
    local gacha,gachaError=readData(self,T.GachaDB,nil,true,'客户端公招表')
    if not gacha then return nil,nil,gachaError end
    local instance=T.CharacterDB.instance
    if instance==nil then return gacha,nil,'客户端角色表单例尚未就绪' end
    local characters,characterError=readData(self,T.CharacterDB,instance,false,'客户端角色表')
    return gacha,characters,characterError
  end)
  if not ok then return nil,'客户端公招数据读取失败：'..tostring(gacha) end
  if not gacha or not characters then return nil,reason or '客户端公招／角色表尚未就绪' end
  if self.gacha==gacha and self.characters==characters and self.data then return self.data end
  local data,reason=self.normalize(gacha,characters)
  if not data then return nil,reason end
  self.gacha,self.characters,self.data=gacha,characters,data
  return data
end
local function active(owner)
  return B.alive(owner) and get(owner,'isResumed')==true
    and get(get(owner,'gameObject'),'activeInHierarchy',false)==true
end
local function component(owner,kind)
  local ok,list=pcall(function() return owner:GetComponentsInChildren(typeof(kind),true) end)
  if ok and list then
    local found=nil
    each(list,128,function(item) if not found and B.alive(item) and get(get(item,'gameObject'),'activeInHierarchy',false) then found=item end end)
    return found
  end
end
local function prepare()
  local R=CS.Torappu.UI.Recruit
  for _,t in ipairs({CS.Torappu.UI.State,R.RecruitBuildConfigState,R.RecruitBuildConfigStateBean,R.BuildConfigTimeViewModel,
    R.BuildConfigTagGroupViewModel,R.BuildConfigTagViewModel,R.RecruitBuildConfigCostView}) do B.privateAccess(t) end
  return R
end
function D:context()
  local ok,result,reason=pcall(function()
    local R=prepare()
    local owner=active(self.owner) and self.owner or nil
    if not owner then
      local list=CS.UnityEngine.Object.FindObjectsOfType(typeof(R.RecruitBuildConfigState))
      each(list,16,function(candidate) if not owner and active(candidate) then owner=candidate end end)
    end
    self.owner=owner
    if not owner then return nil end
    local bean=get(owner,'_stateBean')
    local group=get(get(bean,'_tagGroupProperty'),'Value')
    local time=get(get(bean,'_timeProperty'),'Value')
    if not bean or not group or not time then return nil,'公招界面模型尚未就绪' end
    local millis=integer(get(time,'buildTimeMillsec',get(time,'m_buildTimeMillsec')),0,86400000,'当前招募时长')
    if millis%1000~=0 then return nil,'当前招募时长不是整秒' end
    local cost=component(owner,R.RecruitBuildConfigCostView)
    local anchor=get(cost,'transform')
    local root=get(owner,'transform')
    if not B.alive(root) or not B.alive(anchor) then return nil,'原生公招预算区域尚未就绪' end
    local template=get(owner,'_detailText')
    if not B.alive(template) then template=get(cost,'_specialTagText') end
    if not B.alive(template) then template=component(cost,CS.UnityEngine.UI.Text) end
    local tags,selected={},{}
    local views={}
    each(get(group,'tags'),6,function(tag,position)
      if get(tag,'isActive')==true then
        local id=integer(get(tag,'tagId'),1,2147483647,'当前公招标签')
        local index=get(tag,'index',position)
        if type(index)~='number' or index~=math.floor(index) or index<0 or index>63 then
          return nil,'当前公招标签索引不可核实'
        end
        tags[#tags+1]=id
        local isSelected=get(tag,'isSelected')==true
        if isSelected then selected[#selected+1]=id end
        views[#views+1]={tagId=id,index=index,selected=isSelected}
      end
    end)
    if #tags<1 or #tags>5 or #selected>3 then return nil,'当前公招标签数量不可核实' end
    local output={owner=owner,root=root,anchor=anchor,font=get(template,'font'),template=template,
      tagIds=tags,selectedTagIds=selected,durationSeconds=millis/1000,
      slotId=get(bean,'editingSlotIndex'),costView=cost,licenseCard=get(cost,'m_itemRecruitLicense'),
      bean=bean,tagGroup=group,timeModel=time,tagViews=views}
    local special=get(group,'specialTag')
    if special and get(special,'isActive',false) then output.unsupportedReason='特殊招募池暂不支持普通公招计算' end
    return output
  end)
  if ok then return result,reason end
  self.owner=nil
  return nil,'公招界面读取失败：'..tostring(result)
end
function D:clear() self.owner=nil; self.gacha=nil; self.characters=nil; self.data=nil; self.readers={} end
DTNEXT_RECRUIT_SOURCE=D
return D
