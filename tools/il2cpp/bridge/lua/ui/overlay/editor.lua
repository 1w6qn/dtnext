local function bindingLabel(key)
  local mgr=manager()
  if mgr and mgr.HotkeyLabel then return mgr:HotkeyLabel(key,true) end
  return key=='overlayToggle' and 'F8' or key
end
function M:CloseBattleEdit()
  if not M.battleEdit then return end
  M.battleEdit=nil; M.drag=nil
  local e=M.battleEditor
  if e and alive(e.field) then pcall(function() e.field:DeactivateInputField() end) end
  if e and alive(e.root) then active(e.root,false) end
  hotkeyAPI('editing',{active=false})
end
function M:BuildBattleEditor()
  if M.battleEditor and alive(M.battleEditor.root) then return end
  local u=CS.UnityEngine
  local root,rect=make_go('BattleTrainingEditor',M.panel.transform)
  place(rect,0,1,0,0,M.panelWidth,M.panelHeight)
  local function img(name,x,y,w,h,token)
    return make_image(name,root.transform,0,1,x,-y,w,h,tint(token))
  end
  local function caption(name,x,y,w,h,size)
    local value=make_text(name,root.transform,0,1,x,-y,w,h,size,tint('text'),u.TextAnchor.UpperLeft)
    value.supportRichText=false; return value
  end
  local bg=img('TrainingModalBackground',0,73,M.panelWidth,M.panelHeight-109,'bg')
  bg.raycastTarget=true
  local e={root=root}; M.battleEditor=e
  e.title=caption('TrainingModalTitle',264,104,680,42,25)
  e.help=caption('TrainingModalHelp',264,157,680,70,15)
  e.feedback=caption('TrainingModalFeedback',264,305,680,145,15)
  local input,inputRect=img('TrainingInput',264,242,680,47,'terminal')
  input.raycastTarget=true
  local field=input.gameObject:AddComponent(typeof(u.UI.InputField))
  local value=make_text('TrainingInputText',input.gameObject.transform,0,1,10,0,660,47,16,tint('text'),u.TextAnchor.MiddleLeft)
  value.supportRichText=false
  field.textComponent=value; field.targetGraphic=input
  field.lineType=u.UI.InputField.LineType.SingleLine; field.characterLimit=256; e.field=field
  local function control(go,rect,callback)
    M.controls[#M.controls+1]={go=go,rect=rect,battleModal=true,callback=callback}
  end
  control(input.gameObject,inputRect,function() field:ActivateInputField() end)
  local function act(name,x,title,callback)
    local image,r=img(name,x,477,158,42,'control')
    local l=make_text(name..'Label',image.gameObject.transform,0,1,0,0,158,42,16,tint('text'),u.TextAnchor.MiddleCenter)
    text(l,title); control(image.gameObject,r,callback)
  end
  act('TrainingRun',264,'执行一次',function()
    local edit,mgr=M.battleEdit,manager()
    if not edit or not mgr then return end
    local c=DTNEXT_BATTLE and DTNEXT_BATTLE.context()
    if c~=edit.controller then text(e.feedback,'战斗已切换，请关闭后重开。'); return end
    local ok,success,message=pcall(mgr.Action,mgr,'battle',edit.key,field.text)
    text(e.feedback,tostring(ok and (message or mgr.message) or success))
    M.dirty=true; M.nextRefresh=0
  end)
  act('TrainingClose',438,'关闭',function() M:CloseBattleEdit() end)
  active(root,false)
end
function M:OpenBattleEdit(setting)
  if M.importOpen then return end
  M:CancelHotkey()
  local editing,reason=hotkeyAPI('editing',{active=true})
  local mgr=manager()
  if not editing then
    if mgr then mgr.message=reason or '当前无法输入参数' end
    M.dirty=true; return
  end
  local ok,err=pcall(M.BuildBattleEditor,M)
  if not ok then
    hotkeyAPI('editing',{active=false}); discard()
    if mgr then mgr.message=tostring(err) end
    M.dirty=true; return
  end
  M.battleEdit={key=setting.key,controller=DTNEXT_BATTLE and DTNEXT_BATTLE.context()}
  local e=M.battleEditor
  text(e.title,setting.label); text(e.help,setting.prompt)
  text(e.feedback,'仅本机私服的普通单人战斗。操作只影响当前战斗，关闭窗口不会撤销。')
  e.field.text=''; active(e.root,true); M.drag=nil
end
function M:Adjust(index,direction,control)
  local row=M.rows[index]; local setting=row and row.setting; local mgr=manager()
  if not setting then return end
  if setting.type=='reference' then
    M.hotkeyFeedback='此行只供对照，游戏原键请在原生按键页修改';M.dirty=true;return
  end
  if M.selected=='window' and WINDOW then
    local ok,value,err=pcall(WINDOW.action,M.windowSession,setting.key,clock())
    M.windowSession.message=tostring(ok and (value or err) or value)
    M.dirty=true; M.nextRefresh=0; return
  end
  if not mgr then return end
  if setting.type=='hotkey' then
    M:CancelHotkey()
    if control=='minus' or control=='plus' then
      if control=='minus' and setting.required then M.hotkeyFeedback='插件入口快捷键不能禁用'
      else
        local ok,value,err=pcall(M.SaveBinding,M,mgr,setting.key,control=='minus' and 'None' or setting.default)
        M.hotkeyFeedback=ok and value and '快捷键已保存' or tostring(not ok and value or err or mgr.message or '保存失败')
      end
    else
      local result,err=hotkeyAPI('capture',{key=setting.key})
      if result then M.capture={id=result.id,key=setting.key}; M.nextCapturePoll=0; M.hotkeyFeedback=nil
      else M.hotkeyFeedback=tostring(err or '无法开始录制') end
    end
    M.dirty=true; M.nextRefresh=0; return
  end
  if setting.type=='action' then
    if setting.prompt then M:OpenBattleEdit(setting) else mgr:Action(M.selected,setting.key) end
    M.dirty=true; return
  end
  local current=mgr:Get(M.selected)[setting.key]; local value=current
  if setting.type=='bool' then value=not current
  elseif setting.type=='int' then value=math.max(setting.min,math.min(setting.max,current+direction*setting.step))
  elseif setting.type=='enum' then
    local at=1; for i,o in ipairs(setting.options) do if o.value==current then at=i end end
    value=setting.options[((at-1+direction)%#setting.options)+1].value
  end
  local ok,err=mgr:SetOption(M.selected,setting.key,value)
  if not ok then M:Notify(err,'error') end
  M.dirty=true
end
local context={automation=automation,compact=compact,fmtNumber=fmtNumber,logRows=LOG_ROWS,
  networkRows=NETWORK_ROWS,optionRows=OPTION_ROWS,manager=manager,hotkeyAPI=hotkeyAPI,discard=discard}
assert(DTNEXT_BATTLE_UI and DTNEXT_BATTLE_UI.inlineHud,'请先更新客户端桥，再重载原位界面')
DTNEXT_UI_SHORTCUTS(M,U,context)
M.inline=DTNEXT_UI_INLINE_HUD.new(M,DTNEXT_UI_WIDGETS({textWrites=0}),context)
DTNEXT_UI_OVERVIEW(M,U,context,pages)
DTNEXT_UI_NETWORK(M,U,context,pages)
DTNEXT_UI_BATTLE(M,U,context,pages)
DTNEXT_UI_COMBAT_STATS(M,U,context,pages)
DTNEXT_UI_BATTLE_BUFFS(M,U,context,pages)
DTNEXT_UI_BATTLE_TIMELINE(M,U,context,pages)
DTNEXT_UI_BATTLE_VIDEO(M,U,context,pages)
DTNEXT_UI_MAA(M,U,context,pages)
DTNEXT_UI_STRONGHOLD(M,U,context,pages)
DTNEXT_UI_LOCAL(M,U,context,pages)
if DTNEXT_UI_TASKS and DTNEXT_TASKS then DTNEXT_UI_TASKS(M,U,context,pages) end
DTNEXT_UI_SERVER_CONSOLE(M,U,context,pages)
pages:register('ui',{name='界面设置',
  description=TOUCH and '工具箱嵌入「其他」设置。触屏端通过场景按钮操作，不提供键位录制和窗口调整。'
    or '工具箱嵌入「按键」设置。可调整显示比例、不透明度、刷新间隔和入口页。'})
if WINDOW then pages:register('window',{name='游戏窗口',
  description='仅调整当前游戏。无需重启；全屏时请先在游戏设置切换到窗口模式。'}) end
if not TOUCH then pages:register('hotkeys',{name='快捷键设置',
  settingsFor=function(settings) return M:BindingRows(settings) end,
  optionCaption=function()
    if M.optionPage>=(M.nativeKeyPage or math.huge) then return '原键对照' end
    return M.optionPage>=(M.directKeyPage or math.huge) and '插件直达' or '通用与战斗'
  end,
  descriptionFor=function()
    return string.format('点击录制，Esc 取消。末页对照当前可识别的 %d 个游戏键与固定相机键；原生设置不由插件改写。',#M.nativeKeys)
  end}) end
