-- Run with a Lua 5.3+ interpreter from the repository root.
local fakeScene,labels,logs={}, {}, {}
local function vector(x,y,z) return {x=x or 0,y=y or 0,z=z or 0} end
local function rect(go,parent,width,height)
  local o={gameObject=go,parent=parent,rect={width=width or 40,yMax=height or 4,center=vector(0,0)},sizeDelta=vector(0,0)}
  function o:SetParent(p) self.parent=p end
  function o:TransformPoint(p) return vector(p.x+(self.x or 0),p.y+(self.y or 0),p.z) end
  return o
end
local textType,sliderType={},{}
local function object(name,parent,width,height)
  local go={name=name,layer=2,activeSelf=true,activeInHierarchy=true}
  go.transform=rect(go,parent,width,height)
  function go:SetActive(on) self.activeSelf=on; self.activeInHierarchy=on end
  function go:AddComponent(ty)
    if ty~=textType then return self.transform end
    local v={gameObject=self,rectTransform=self.transform}
    labels[#labels+1]=v
    return v
  end
  return go
end
local function array(items)
  local a={Length=#items}
  for i,v in ipairs(items) do a[i-1]=v end
  return a
end
local anchor=object('NativeFollower').transform
local font={name='Native font'}
local fontTemplate={gameObject=object('NativeText'),font=font}
local enemy={hp=985,maxHp=985,isAlive=true}
local inner=object('NativeBar',anchor,30,4)
inner:SetActive(false)
local normal={m_enemy=enemy,_text=nil,_slider={gameObject=inner,transform=inner.transform}}
fakeScene={normal,normal}
local controller={isPlaying=true,isFinished=false,isAutoChessMode=false}
local ui={}
local center={modeId='mode_single_1',inBossRound=true,isMultiPlayerHelp=false,inObMode=false,
  selfPlayerIndex=0,playerViewIndex=0,battleStatus={battleFinished=false,bossHpRatio=1}}
local queriedInactive=false
_G.typeof=function(v) return v end
_G.CS={UnityEngine={
    GameObject=object, RectTransform={}, Vector2=vector, Color=vector,
    Vector3=setmetatable({one=vector(1,1,1)},{__call=function(_,...) return vector(...) end}),
    Quaternion={identity={}}, TextAnchor={MiddleCenter=4}, HorizontalWrapMode={Overflow=1},
    VerticalWrapMode={Truncate=0}, UI={Text=textType},
    Object={Destroy=function(o) o.destroyed=true end,
      FindObjectsOfType=function(kind,inactive) assert(kind==sliderType); queriedInactive=inactive; return array(fakeScene) end},
    Resources={FindObjectsOfTypeAll=function(kind) assert(kind==textType); return array({fontTemplate}) end}
  },Torappu={UI={UITextSlider={}},Battle={UI={UIHudEnemyHpSlider=sliderType,UIEnemyGiantBossInfoPanel={}}}}}
_G.dtnext={emit=function(...) logs[#logs+1]={...} end}
_G.DTNEXT_BATTLE={
  get=function(o,k) return o and o[k] end,
  number=tonumber,
  alive=function(o) return o~=nil and not o.destroyed end,
  context=function() return controller,ui end,
  clock=function() return 1 end,
  each=function(a,limit,f) for i=0,math.min(a.Length,limit)-1 do f(a[i],i) end end,
  privateAccess=function() end
}
local localMatch=true
_G.DTNEXT_CONTEXT={localSession=function() return localMatch end}
_G.DTNEXT_STRONGHOLD_SOURCE={context=function() return {center=center} end}
local module=dofile('tools/il2cpp/bridge/lua/builtin/battle/lua/enemy_hp.lua')
module:enable()
module:update()
assert(queriedInactive and #labels==1 and labels[1].text=='985/985')
assert(labels[1].gameObject.activeSelf and not inner.activeSelf and normal._text==nil)
assert(labels[1].rectTransform.parent==anchor and labels[1].fontSize<12)
enemy.hp=803
inner:SetActive(true)
module:frame()
assert(labels[1].text=='803/985' and #labels==1)
local at100=labels[1].fontSize
anchor.scaleFactor=1.75 -- CanvasScaler moves the health bar and text together.
module:update()
assert(labels[1].fontSize==at100)
inner.transform.rect.width=19
module:update()
assert(labels[1].fontSize<at100 and labels[1].rectTransform.sizeDelta.x<=30)
enemy.hp=0; enemy.isAlive=false
module:update()
assert(not labels[1].gameObject.activeSelf and labels[1].gameObject.destroyed)

controller.isAutoChessMode=true
local bar=object('NativeBossBar',anchor,120,9)
local bossValue={gameObject=bar,transform=bar.transform,value=35000,maxValue=35000}
local bossEnemy={hp=35000,maxHp=35000,isAlive=true}
local panel={gameObject=object('NativeBossPanel'),isAttached=true,_hpSlider={_slider=bossValue},
  m_ownerEntityPtr={isValid=true,obj=bossEnemy}}
ui.m_enemyBossInfo=panel
module:update()
assert(#labels==2 and labels[2].text=='35000/35000' and labels[2].fontSize<=13)
bossEnemy.hp=718; bossValue.value=718
module:update()
assert(labels[2].text=='718/35000')
panel.m_ownerEntityPtr=nil
bossValue.value=42; bossValue.maxValue=100; center.battleStatus.bossHpRatio=.42
module:update()
assert(labels[2].text=='42.0%')
bossValue.value=0; center.battleStatus.bossHpRatio=0
module:update()
assert(labels[2].gameObject.destroyed)
bossValue.value=1; center.battleStatus.bossHpRatio=1
center.isMultiPlayerHelp=true
module:update()
assert(#labels==2)
center.isMultiPlayerHelp=false
localMatch=false
module:update()
assert(#labels==2)
localMatch=true
module:update()
assert(#labels==3)
controller.isFinished=true
module:update()
assert(labels[3].gameObject.destroyed and #logs==0)
module:disable()
print('enemy HUD: full/inactive, damaged, resized/DPI, death, solo boss raw/ratio, no multiplayer')
