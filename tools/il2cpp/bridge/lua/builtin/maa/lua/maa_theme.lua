-- SwitchTheme uses the native home editor, never screenshots or a raw network request.
local B,S=DTNEXT_BATTLE,DTNEXT_MAA_MALL
local T={}
local get=B.get
local function fail(msg) error(msg,0) end
local function call(o,name,...)
  local fn=get(o,name)
  if type(fn)~='function' then fail('缺少原生主题接口：'..name) end
  return fn(o,...)
end
local function validText(v)
  return type(v)=='string' and #v>0 and #v<=128 and not v:find('[%z\1-\31\127]')
end
function T.candidates(raw)
  local items={}
  if type(raw)=='string' then
    if #raw>2048 then fail('候选主题文本太长') end
    for line in raw:gmatch('[^\r\n]+') do
      local s=line:match('^%s*(.-)%s*$')
      if s~='' then items[#items+1]=s end
    end
  elseif type(raw)=='table' then
    local n=#raw
    for k in pairs(raw) do
      if type(k)~='number' or k%1~=0 or k<1 or k>n then fail('themes 必须是数组') end
    end
    for i=1,n do
      if raw[i]==nil then fail('themes 必须是连续数组') end
      items[i]=raw[i]
    end
  elseif raw~=nil then fail('无效的主题候选') end
  if #items>16 then fail('最多支持 16 个主题候选') end
  local seen={}
  for _,v in ipairs(items) do
    if not validText(v) or seen[v] then fail('主题名称／ID 必须非空且不重复') end
    seen[v]=true
  end
  return items
end

local safePage={stage=true,shop=true,friend=true,mission=true,item_repo=true,character_repo=true}
local function native()
  local U=CS.Torappu.UI
  local P=U.UIPageController
  if get(P,'isTransiting')~=false or S.blocked() then return nil,nil,'busy' end
  local name=get(P,'activePageName')
  if name~='home' then
    if safePage[name] and P.CheckIfPageInStack('home')==true then return nil,nil,'away' end
    return nil,nil,'outside'
  end
  B.privateAccess(U.StateEnginePage)
  local page=get(P,'activePage')
  if not B.alive(page) then return nil,nil,'busy' end
  local args=call(page,'GetArguments')
  if args and get(args,'isPreview')~=false then return nil,nil,'preview' end
  local engine=get(page,'stateEngine')
  if not engine or call(engine,'IsTransitting')~=false then return page,nil,'busy' end
  local state=call(engine,'GetFrontState')
  if not B.alive(state) then return page,nil,'busy' end
  local kind=call(state,'GetType')
  local Home=U.Home
  if kind==typeof(Home.HomeMainState) then return page,state,'home' end
  if kind==typeof(Home.HomeCharRotationState) then
    B.privateAccess(Home.HomeCharRotationState)
    return page,state,'rotation'
  end
  if kind==typeof(Home.HomeThemeChangeState) then return page,state,'theme' end
  return page,nil,'outside'
end
local function rotation()
  local root=get(get(CS.Torappu.PlayerData,'instance'),'data')
  local data=get(root,'charRotation')
  local preset=get(data,'currentPresetId')
  return root,data,type(preset)=='string' and preset or ''
end
local function current()
  local root,data,preset=rotation()
  if not root then fail('等待玩家数据同步') end
  local id
  if preset~='' then
    local entry=get(get(data,'presets'),preset)
    id=get(entry,'homeTheme')
  else id=get(get(root,'playerHomeTheme'),'selectedId') end
  if type(id)~='string' then fail('无法核对当前主页主题') end
  if id=='' then id='tm_rhodes_day' end
  return id,preset
end
local function model(state)
  local bean=call(state,'GetCacheBean')
  local view=call(get(bean,'themeChangeProperty'),'GetValueNotNull')
  local _,preset=current()
  if (get(bean,'presetInstId') or '')~=preset then fail('主题页不属于当前助理预设') end
  return bean,view
end
local function rows(view)
  local list=get(view,'itemViewModelList')
  local len=tonumber(get(list,'Count'))
  if not len or len<1 or len>256 or len%1~=0 then fail('主题目录尚未就绪或超出上限') end
  local out=B.array()
  for i=0,len-1 do
    local item=get(list,i)
    local data=get(item,'data')
    local id,name=get(data,'id'),get(data,'tmName')
    if get(item,'hideFlag')==false and validText(id) and validText(name) then
      out[#out+1]={id=id,name=name,available=get(item,'isUnlocked')==true,selected=get(item,'isPlayerSelected')==true}
    end
  end
  return out
end
function T.list()
  local _,state,screen=native()
  if screen~='theme' then fail('请先打开游戏的更换主题面板') end
  local _,view=model(state)
  local id,preset=current()
  return {currentId=id,presetId=preset,themes=rows(view)}
end
function T.view(job)
  if not job then return {status='idle'} end
  return {status=job.status,phase=job.phase,message=job.message,requested=job.requested,
    themeId=job.themeId,submitted=job.submitted==true,applied=job.applied==true}
end
function T.pending(job) return job and job.status=='running' end
function T.stop(job)
  if T.pending(job) then
    job.status='stopped'
    job.message=job.submitted and '已停止后续操作；原生提交不能撤回，请查看游戏结果' or '已停止，未提交主题切换'
  end
end
function T.start(raw)
  local names=T.candidates(raw)
  if #names==0 then return {status='skipped',message='未配置主题候选，已跳过'} end
  local page,_,screen=native()
  if screen~='home' and screen~='rotation' and screen~='theme' and screen~='away' then
    fail('请返回主页，并关闭弹窗或预览后再切换主题')
  end
  local _,preset=current()
  return {status='running',phase='open',page=page,requested=names[math.random(#names)],
    preset=preset,deadline=B.clock()+25,navigation={}}
end

local function once(j,key,fn)
  if j.navigation[key] then return end
  j.navigation[key]=true
  fn()
end
local function step(j)
  if B.clock()>=j.deadline then
    fail(j.submitted and '等待原生回执或返回主页超时；未重复提交' or '等待原生主题面板超时；未提交')
  end
  local id,preset=current()
  if preset~=j.preset then fail('助理预设已变化，停止主题任务') end
  local page,state,screen=native()
  if screen=='busy' then return end
  if page then
    if j.page and page~=j.page then fail('主页实例变化，停止主题任务') end
    j.page=page
  end
  if j.phase=='open' then
    if screen=='away' and not j.page then
      once(j,'home',function()
        local U=CS.Torappu.UI
        U.UIPageController.OpenPage('home',U.UIPageOpenType.SINGLE_INST)
      end)
    elseif screen=='home' then
      once(j,'rotation',function() call(state,'EventOnHomeIllustClick') end)
    elseif screen=='rotation' then
      once(j,'theme',function() call(state,'_OpenChangeThemeState') end)
    elseif screen=='theme' then
      local bean,view=model(state)
      local ids,names={},{}
      for _,row in ipairs(rows(view)) do
        if row.id==j.requested then ids[#ids+1]=row end
        if row.name==j.requested then names[#names+1]=row end
      end
      local matches=#ids>0 and ids or names
      if #matches~=1 or not matches[1].available then
        j.message=#matches==0 and '找不到指定主题' or (#matches>1 and '主题名称不唯一，请指定 ID' or '指定主题尚未解锁')
        j.failed=true; j.phase='exit'; return
      end
      j.themeId=matches[1].id
      if id==j.themeId then j.applied=true; j.phase='exit'; return end
      j.previousId=id
      local selected=get(view,'selectedTheme')
      if get(get(selected,'data'),'id')~=j.themeId then call(bean,'ApplySelectTheme',j.themeId) end
      j.phase='confirm'
    else fail('已经离开主题切换页面') end
  elseif j.phase=='confirm' then
    if screen~='theme' or id~=j.previousId then fail('主题或页面已变化，未执行确认') end
    local _,view=model(state)
    local item=get(view,'selectedTheme')
    if get(get(item,'data'),'id')~=j.themeId or get(item,'isUnlocked')~=true then
      fail('原生选中项与指定主题不一致，未执行确认')
    end
    j.submitted=true
    j.phase='receipt'
    j.deadline=B.clock()+35
    call(state,'EventOnConfirmChangeClicked')
  elseif j.phase=='receipt' then
    if screen~='theme' and screen~='rotation' and screen~='home' then fail('离开主页，无法确认主题回执') end
    if id==j.themeId then
      j.applied=true; j.phase='exit'; j.deadline=B.clock()+20
    elseif id~=j.previousId then fail('实际应用了其它主题，未重复提交') end
  elseif j.phase=='exit' then
    if screen=='theme' then once(j,'closeTheme',function() call(state,'CancelClick') end)
    elseif screen=='rotation' then once(j,'closeRotation',function() call(state,'OnBtnBackClicked') end)
    elseif screen=='home' then
      if not j.failed and id~=j.themeId then fail('返回主页后无法核对目标主题') end
      j.status=j.failed and 'error' or 'completed'
      j.message=j.message or (j.submitted and '已切换并返回主页' or '已是目标主题，未重复提交')
      j.phase='done'
    else fail('未能确认返回主页') end
  end
end
function T.tick(job)
  if not T.pending(job) then return end
  local ok,err=pcall(step,job)
  if not ok then
    job.status='error'; job.message=tostring(err)
  end
end
DTNEXT_MAA_THEME=T
return 'MAA native SwitchTheme'
