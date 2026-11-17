-- Read-only recruitment advice, confined to the native cost panel's free area.
local B=DTNEXT_BATTLE
local M={name='recruit-helper',enabled=false,intervalMs=500,options={fontSize=18,maxRows=3,showCandidates=true}}
local function get(o,k,d) return B.get(o,k,d) end
local function alive(o) return o~=nil and B.alive(o) end
local function colorKey(color)
  if not color then return 'default' end
  return table.concat({tostring(get(color,'r')),tostring(get(color,'g')),tostring(get(color,'b')),tostring(get(color,'a'))},':')
end
local function units(text)
  local total,index=0,1
  while index<=#text do
    local byte=text:byte(index)
    if byte<128 then total=total+(byte==32 and .3 or .56); index=index+1
    else total=total+1; index=index+(byte<224 and 2 or (byte<240 and 3 or 4)) end
  end
  return total
end
local function fit(text,limit)
  text=tostring(text or ''):gsub('[%c]',' ')
  if units(text)<=limit then return text end
  local index,total,last=1,0,0
  while index<=#text do
    local byte=text:byte(index); local length=byte<128 and 1 or (byte<224 and 2 or (byte<240 and 3 or 4))
    local width=byte<128 and (byte==32 and .3 or .56) or 1
    if total+width>math.max(0,limit-1) then break end
    total=total+width; last=index+length-1; index=index+length
  end
  return text:sub(1,last)..'…'
end
local function stars(row)
  if not row or not row.possible then return '无交集' end
  return tostring(row.minRarity)..'★'..(row.maxRarity>row.minRarity and '+' or '')
end
function M.format(result,options,width,height,lineHeight)
  options=options or {}
  local size=tonumber(options.fontSize) or 18
  local columns=math.max(8,math.floor(width/size)-1)
  local lineLimit=math.max(3,math.floor(height/(lineHeight or size*1.18)))
  local seconds=result and result.durationSeconds or 0
  local lines={fit(string.format('公招参考  %02d:%02d',math.floor(seconds/3600),math.floor(seconds/60)%60),columns)}
  if not result or result.available~=true then
    lines[#lines+1]=fit(result and result.reason or '等待客户端招募数据',columns)
  else
    if result.specialTimeHint then lines[#lines+1]=fit(result.specialTimeHint,columns) end
    local selected=result.selected or {}
    if #(result.selectedTagIds or {})>0 and #lines<lineLimit-1 then
      lines[#lines+1]=fit(selected.possible and ('已选 '..stars(selected)..' · '..tostring(selected.count)..' 名候选')
        or '已选标签：当前时长下无交集',columns)
    end
    local count=math.min(options.maxRows or 3,#(result.rows or {}),math.max(0,lineLimit-#lines-1))
    for index=1,count do
      local row=result.rows[index]
      local label=stars(row)..' '..table.concat(row.tagNames or {},'+')
      if options.showCandidates~=false and columns-units(label)>4 then
        local names={}
        for i=1,math.min(4,#row.candidates) do names[#names+1]=row.candidates[i].name end
        local suffix=row.count>#names and (' 等'..tostring(row.count)..'人') or ''
        local remaining=columns-units(label)-units(suffix)-1.5
        if remaining>=2 then label=label..' · '..fit(table.concat(names,'/'),remaining)..suffix end
      end
      lines[#lines+1]=fit(label,columns)
    end
    if #(result.rows or {})==0 and #lines<lineLimit-1 then lines[#lines+1]=fit('当前没有有效标签组合',columns) end
  end
  lines[#lines+1]=fit('仅标签保留时成立，可能脱落',columns)
  return table.concat(lines,string.char(10))
end
function M:clear()
  if self.root then pcall(function() self.root:SetActive(false); CS.UnityEngine.Object.Destroy(self.root) end) end
  self.root,self.text,self.owner,self.anchor,self.layoutKey,self.key,self.font,self.colorKey=nil,nil,nil,nil,nil,nil,nil,nil
  self.width,self.height,self.layoutElement,self.lineHeight,self.metricsSize=nil,nil,nil,nil,nil
end
local layoutCorners
local function freeArea(context,width)
  if not context.costView then return width*.52 end
  -- The cost view is a GridLayoutGroup, not a free-form panel. Reserve all
  -- active native cards, including additional currencies, in the anchor's
  -- coordinate system. Own Text nodes are not cost-card components.
  local U=CS.UnityEngine
  local cards=context.costView:GetComponentsInChildren(typeof(CS.Torappu.UI.Recruit.RecruitBuildConfigCostCard),true)
  local count=tonumber(get(cards,'Length'))
  if not count or count>16 then error('原生公招费用卡布局不可核实',0) end
  local corners=layoutCorners or CS.System.Array.CreateInstance(typeof(U.Vector3),4)
  layoutCorners=corners
  local origin=-width*get(get(context.anchor,'pivot'),'x',0)
  local right=0
  for index=0,count-1 do
    local card=cards[index]
    if alive(card) and get(get(card,'gameObject'),'activeInHierarchy',false) then
      card.transform:GetWorldCorners(corners)
      for point=0,3 do right=math.max(right,context.anchor:InverseTransformPoint(corners[point]).x-origin) end
    end
  end
  return math.max(width*.08,right+16)
end
function M:measureLineHeight()
  local size=self.options.fontSize or 18
  if self.metricsSize==size and self.lineHeight then return self.lineHeight end
  local ok,height=pcall(function()
    local t=self.text
    local settings=t:GetGenerationSettings(CS.UnityEngine.Vector2(self.width,self.height))
    local scale=tonumber(t.pixelsPerUnit) or 1
    if scale<=0 then return nil end
    local first=t.cachedTextGeneratorForLayout:GetPreferredHeight('招募',settings)/scale
    local second=t.cachedTextGeneratorForLayout:GetPreferredHeight('招募'..string.char(10)..'招募',settings)/scale
    return math.max(first,second-first)
  end)
  self.lineHeight=ok and type(height)=='number' and height>0 and height or size*1.18
  self.metricsSize=size
  return self.lineHeight
end
function M:build(context)
  local anchor=context.anchor
  if not alive(anchor) or not alive(context.font) then return false,'等待公招原生布局或字体' end
  local rect=get(anchor,'rect')
  local width,height=tonumber(get(rect,'width')),tonumber(get(rect,'height'))
  if not width or not height or width<500 or height<90 or height*.87<(self.options.fontSize or 18)*1.18*3+4 then
    return false,'原生招募预算区域不足，未覆盖游戏控件'
  end
  local placed,left=pcall(freeArea,context,width)
  if not placed then return false,tostring(left) end
  local available=width*.985-left
  if available<(self.options.fontSize or 18)*8 then return false,'原生费用卡占满预算区域，未覆盖游戏控件' end
  local sizeKey=string.format('%.1f:%.1f:%.1f',width,height,left)
  local tintKey=colorKey(context.textColor)
  if alive(self.root) and alive(self.text) and alive(self.layoutElement) and self.owner==context.owner and self.anchor==anchor and self.font==context.font and self.layoutKey==sizeKey then
    if self.colorKey~=tintKey then
      self.text.color=context.textColor or CS.UnityEngine.Color(.12,.12,.12,1); self.colorKey=tintKey
    end
    if self.height<self:measureLineHeight()*3 then return false,'预算区域不足三行原生字体，未覆盖游戏控件' end
    return true
  end
  self:clear()
  local U=CS.UnityEngine; local root=U.GameObject('DTNext-RecruitAdvice')
  local ok,err=pcall(function()
    root.layer=anchor.gameObject.layer
    local r=root:AddComponent(typeof(U.RectTransform))
    local layout=root:AddComponent(typeof(U.UI.LayoutElement)); layout.ignoreLayout=true
    r:SetParent(anchor,false)
    r.anchorMin=U.Vector2(left/width,.07); r.anchorMax=U.Vector2(.985,.94)
    r.offsetMin=U.Vector2(0,0); r.offsetMax=U.Vector2(0,0)
    r.localScale=U.Vector3.one; r.localRotation=U.Quaternion.identity
    local text=root:AddComponent(typeof(U.UI.Text))
    text.font=context.font; text.color=context.textColor or U.Color(.12,.12,.12,1)
    text.fontSize=self.options.fontSize or 18; text.lineSpacing=1.05
    text.alignment=U.TextAnchor.UpperLeft; text.raycastTarget=false
    text.supportRichText=false; text.resizeTextForBestFit=false
    text.horizontalOverflow=U.HorizontalWrapMode.Wrap; text.verticalOverflow=U.VerticalWrapMode.Truncate
    text.text=''
    self.root,self.text,self.owner,self.anchor,self.font=root,text,context.owner,anchor,context.font
    self.colorKey=tintKey
    self.layoutElement=layout
    self.layoutKey=sizeKey; self.width=available; self.height=height*.87
    self:measureLineHeight()
  end)
  if not ok then pcall(function() root:SetActive(false); U.Object.Destroy(root) end); error(err,0) end
  if self.height<self.lineHeight*3 then self:clear(); return false,'预算区域不足三行原生字体，未覆盖游戏控件' end
  return true
end
function M:configure(options)
  options=options or {}
  self.options={fontSize=options.fontSize or 18,maxRows=options.maxRows or 3,showCandidates=options.showCandidates~=false}
  self.key=nil; self.metricsSize=nil
  if alive(self.text) then self.text.fontSize=self.options.fontSize end
  if self.enabled then self:update() end
end
function M:enable() self.enabled=true; self.error=nil; self:update() end
function M:disable() self.enabled=false; self:clear(); self.result=nil; self.error=nil end
function M:update()
  if not self.enabled then return end
  local source,calculator=DTNEXT_RECRUIT_SOURCE,DTNEXT_RECRUIT_CALCULATOR
  if not source or not calculator then self:clear(); self.error='公招辅助模块尚未加载'; return end
  local ok,context,reason=pcall(source.context,source)
  if not ok then self:clear(); self.error=tostring(context); return end
  if not context then self:clear(); self.result=nil; self.error=nil; self.waitReason=reason; return end
  self.waitReason=nil
  local built,layoutError=self:build(context)
  if not built then self:clear(); self.error=layoutError; return end
  local loaded,data,dataError
  if context.unsupportedReason then loaded,data,dataError=true,nil,context.unsupportedReason
  else loaded,data,dataError=pcall(source.load,source) end
  if not loaded then dataError=data; data=nil end
  local tags,selected={},{}
  for _,id in ipairs(context.tagIds or {}) do tags[#tags+1]=tostring(id) end
  for _,id in ipairs(context.selectedTagIds or {}) do selected[#selected+1]=tostring(id) end
  table.sort(tags); table.sort(selected)
  local key=table.concat(tags,',')..':'..table.concat(selected,',')..':'..tostring(context.durationSeconds)
    ..':'..tostring(data)..':'..tostring(dataError)..':'..tostring(self.layoutKey)
  if key==self.key then return end
  local calculated,result=false,nil
  if data then calculated,result=pcall(calculator.calculate,data,context) end
  if not calculated or type(result)~='table' then
    local failure=data and (result or '公招计算没有返回有效结果') or dataError or '等待客户端招募数据'
    result={available=false,reason=tostring(failure),durationSeconds=context.durationSeconds}
  end
  if result.available and data.specialRecommendedSeconds and context.durationSeconds<data.specialRecommendedSeconds then
    for _,id in ipairs(context.tagIds or {}) do
      local recommended=data.recommendedSpecialTags or {}
      if recommended[id] or recommended[tostring(id)] then
        local seconds=data.specialRecommendedSeconds
        result.specialTimeHint=string.format('稀有词建议%02d:%02d，短时可能掉词',math.floor(seconds/3600),math.floor(seconds/60)%60)
        break
      end
    end
  end
  local painted,value=pcall(M.format,result,self.options,self.width,self.height,self.lineHeight)
  if not painted then
    result={available=false,reason='公招结果暂不可用：'..tostring(value),durationSeconds=context.durationSeconds}
    value=M.format(result,self.options,self.width,self.height,self.lineHeight)
  end
  self.key=result.available and key or nil
  self.result=result
  self.error=result.available and nil or result.reason
  if self.text.text~=value then self.text.text=value end
end
return B.register(M)
