-- Pure public-recruitment intersections. The caller supplies the current pool
-- and time/special-tag tables; no operator roster or time boundary lives here.
local R={}
local CONDITION='按所选标签全部保留计算，实际标签可能脱落'
local function integer(value,min,max)
  return type(value)=='number' and value==math.floor(value) and value>=min and value<=max
end
local function tagKey(value)
  local n=tonumber(value)
  if not n or n~=math.floor(n) or n<=0 or n>2147483647 then error('标签 ID 无效',0) end
  return tostring(math.floor(n))
end
local function idLess(a,b)
  local x,y=tonumber(a),tonumber(b)
  if x and y and x~=y then return x<y end
  return a<b
end
local function dense(value,maximum,label)
  if type(value)~='table' or #value>maximum then error(label..'不可读取或超过上限',0) end
  local count=0
  for index in pairs(value) do
    if not integer(index,1,#value) then error(label..'不是连续数组',0) end
    count=count+1
  end
  if count~=#value then error(label..'不是连续数组',0) end
end
local function array(value,maximum,label)
  dense(value,maximum,label)
  local result,seen={},{}
  for _,id in ipairs(value) do
    local key=tagKey(id)
    if not seen[key] then result[#result+1]=key; seen[key]=true end
  end
  table.sort(result,idLess)
  return result,seen
end
local function raritySet(rule)
  if type(rule)~='table' then error('稀有度规则不可读取',0) end
  local set={}
  if rule.rarities~=nil then
    dense(rule.rarities,6,'稀有度集合')
    if #rule.rarities==0 then error('稀有度集合无效',0) end
    for _,n in ipairs(rule.rarities) do
      if not integer(n,1,6) then error('稀有度必须归一化为 1–6 星',0) end
      set[n]=true
    end
  else
    if not integer(rule.minRarity,1,6) or not integer(rule.maxRarity,1,6)
      or rule.minRarity>rule.maxRarity then error('稀有度范围无效',0) end
    for n=rule.minRarity,rule.maxRarity do set[n]=true end
  end
  return set
end
local function timeRange(rule,optional)
  local low=rule.minSeconds
  local high=rule.maxSeconds
  if optional then low=low or 0; high=high or 86400 end
  if not integer(low,0,86400) or not integer(high,0,86400) or low>high then
    error('招募时间规则无效',0)
  end
  return low,high
end
local function normalize(data)
  if type(data)~='table' or type(data.tags)~='table' or type(data.pool)~='table'
    or #data.pool==0 or #data.pool>2048 or type(data.timeRules)~='table'
    or #data.timeRules==0 or #data.timeRules>1024 then error('缺少当前招募池或时间规则',0) end
  dense(data.pool,2048,'招募池')
  dense(data.timeRules,1024,'招募时间规则')
  local tags={}
  for id,value in pairs(data.tags) do
    local name=type(value)=='table' and value.name or value
    if type(name)~='string' or name=='' or #name>256 then error('招募标签名称不可读取',0) end
    tags[tagKey(id)]=name
  end
  local topTag=tagKey(data.topTagId or 11)
  if not tags[topTag] then error('缺少高级资深标签规则',0) end
  local pool,seen={},{}
  for _,entry in ipairs(data.pool) do
    if type(entry)~='table' or type(entry.id)~='string' or entry.id==''
      or #entry.id>256 or type(entry.name)~='string' or entry.name=='' or #entry.name>256
      or not integer(entry.rarity,1,6) or type(entry.tags)~='table' then error('招募干员数据不完整',0) end
    if seen[entry.id] then error('招募池包含重复干员 ID',0) end
    seen[entry.id]=true
    local memberTags={}
    for id,enabled in pairs(entry.tags) do
      if enabled==true then
        local key=tagKey(id)
        if not tags[key] then error('干员引用了未知招募标签',0) end
        memberTags[key]=true
      elseif enabled~=false then error('干员标签必须是 ID → boolean 集合',0) end
    end
    pool[#pool+1]={id=entry.id,name=entry.name,rarity=entry.rarity,tags=memberTags}
  end
  table.sort(pool,function(a,b) if a.rarity~=b.rarity then return a.rarity>b.rarity end; return a.id<b.id end)
  local times={}
  for _,rule in ipairs(data.timeRules) do
    local low,high=timeRange(rule,false)
    times[#times+1]={low=low,high=high,rarities=raritySet(rule)}
  end
  table.sort(times,function(a,b) return a.low<b.low end)
  for index=2,#times do if times[index].low<=times[index-1].high then error('招募时间规则重叠，无法确认范围',0) end end
  local special={}
  if data.specialRules~=nil and type(data.specialRules)~='table' then error('特殊标签规则无效',0) end
  for id,rule in pairs(data.specialRules or {}) do
    local key=tagKey(id)
    if not tags[key] then error('特殊标签不在当前标签表中',0) end
    local low,high=timeRange(rule,true)
    special[key]={low=low,high=high,rarities=raritySet(rule),mode=rule.mode or 'override',
      rejectOutsideRange=rule.rejectOutsideRange~=false}
    if special[key].mode~='override' and special[key].mode~='intersect' then error('特殊标签稀有度模式无效',0) end
  end
  return {tags=tags,pool=pool,times=times,special=special,topTag=topTag}
end
local function cloneSet(value)
  local copy={}; for k,v in pairs(value) do copy[k]=v end; return copy
end
local function intersect(a,b)
  local result={}
  for n in pairs(a) do if b[n] then result[n]=true end end
  return result
end
local function tagNames(data,ids)
  local names={}; for _,id in ipairs(ids) do names[#names+1]=data.tags[id] end; return names
end
local function evaluate(data,ids,duration,range)
  local row={key=table.concat(ids,'+'),tagIds=ids,tagNames=tagNames(data,ids),candidates={},
    count=0,possible=false,conditional=true,condition=CONDITION}
  local allowed=cloneSet(range); local override=nil
  for _,id in ipairs(ids) do
    local rule=data.special[id]
    if rule then
      if duration<rule.low or duration>rule.high then
        if rule.rejectOutsideRange then row.reason='特殊标签在当前招募时长下不生效'; return row end
      elseif rule.mode=='intersect' then allowed=intersect(allowed,rule.rarities)
      else override=override and intersect(override,rule.rarities) or cloneSet(rule.rarities) end
    end
  end
  if override then
    allowed=override
    -- Intersect rules remain restrictions even if another tag overrides the base.
    for _,id in ipairs(ids) do
      local rule=data.special[id]
      if rule and rule.mode=='intersect' and duration>=rule.low and duration<=rule.high then
        allowed=intersect(allowed,rule.rarities)
      end
    end
  end
  local hasTop=false; for _,id in ipairs(ids) do if id==data.topTag then hasTop=true end end
  for _,member in ipairs(data.pool) do
    local matches=allowed[member.rarity] and (member.rarity~=6 or hasTop)
    if matches then for _,id in ipairs(ids) do if not member.tags[id] then matches=false; break end end end
    if matches then
      row.candidates[#row.candidates+1]={id=member.id,name=member.name,rarity=member.rarity}
      row.minRarity=math.min(row.minRarity or 6,member.rarity)
      row.maxRarity=math.max(row.maxRarity or 1,member.rarity)
    end
  end
  row.count=#row.candidates; row.possible=row.count>0
  if not row.possible then row.reason='当前招募池与时长下没有同时符合全部标签的干员' end
  return row
end
local function less(a,b)
  if a.minRarity~=b.minRarity then return a.minRarity>b.minRarity end
  if a.count~=b.count then return a.count<b.count end
  if #a.tagIds~=#b.tagIds then return #a.tagIds<#b.tagIds end
  return a.key<b.key
end
local function candidateKey(row)
  local ids={}
  for _,member in ipairs(row.candidates) do ids[#ids+1]=member.id end
  table.sort(ids)
  local encoded={}; for _,id in ipairs(ids) do encoded[#encoded+1]=tostring(#id)..':'..id end
  return table.concat(encoded,'|')
end
function R.calculate(data,input)
  local ok,result=pcall(function()
    local normalized=normalize(data)
    if type(input)~='table' or not integer(input.durationSeconds,0,86400) then error('当前招募时长不可读取',0) end
    local duration=input.durationSeconds
    local offered,offeredSet=array(input.tagIds,5,'当前招募标签')
    for _,id in ipairs(offered) do if not normalized.tags[id] then error('界面包含未知招募标签',0) end end
    local selected=array(input.selectedTagIds or {},3,'已选标签')
    for _,id in ipairs(selected) do if not offeredSet[id] then error('已选标签不属于当前招募位',0) end end
    local range=nil
    for _,rule in ipairs(normalized.times) do if duration>=rule.low and duration<=rule.high then range=rule.rarities; break end end
    if not range then error('当前时长没有可核实的招募稀有度规则',0) end
    local out={available=true,rows={},allRows={},durationSeconds=duration,tagIds=offered,tagNames=tagNames(normalized,offered),
      selectedTagIds=selected,condition=CONDITION,poolCount=#normalized.pool}
    out.baseline=evaluate(normalized,{},duration,range)
    out.selected=evaluate(normalized,selected,duration,range)
    local function visit(start,chosen)
      if #chosen>0 then
        local ids={}; for i,id in ipairs(chosen) do ids[i]=id end
        local row=evaluate(normalized,ids,duration,range)
        out.allRows[#out.allRows+1]=row
        if row.possible then out.rows[#out.rows+1]=row end
      end
      if #chosen==3 then return end
      for index=start,#offered do chosen[#chosen+1]=offered[index]; visit(index+1,chosen); chosen[#chosen]=nil end
    end
    visit(1,{})
    table.sort(out.rows,less)
    local kept,unique={},{}
    for _,row in ipairs(out.rows) do
      local key=candidateKey(row); local previous=unique[key]
      if previous then
        previous.equivalentTagSets=previous.equivalentTagSets or {}
        previous.equivalentTagSets[#previous.equivalentTagSets+1]={tagIds=row.tagIds,tagNames=row.tagNames,key=row.key}
      else unique[key]=row; kept[#kept+1]=row end
    end
    out.rows=kept
    return out
  end)
  if ok then return result end
  return {available=false,reason=tostring(result),rows={},allRows={},condition=CONDITION}
end
DTNEXT_RECRUIT_CALCULATOR=R
return R
