-- From repository root: lua tools/il2cpp-bridge/tests/enemy_card_position.lua
local B=dofile('tools/il2cpp-bridge/lua/runtime/battle/core.lua')
local function check(mode,w,h,ax,ay,dx,dy)
  local x,y,px,py,s=B.enemyCardLayout(mode,w,h)
  assert(x==ax and y==ay and px==dx and py==dy)
  assert(s>0 and s<=1 and 430*s<=w-47 and 310*s<=h+(y==1 and py or 0))
end
check(nil,1280,720,1,1,-24,-158)
check('right-top',355,210,1,1,-24,-158)
check('left-top',480,270,0,1,24,-158)
check('right-middle',800,450,1,.5,-24,0)
check('left-middle',320,192,0,.5,24,0)
local function v(x,y,z) return {x=x,y=y,z=z} end
CS={UnityEngine={Vector2=v,Vector3=v}}
local r={parent={rect={width=1280,height=720}},anchorMin=v(0,1),anchorMax=v(0,1),
  pivot=v(0,1),anchoredPosition=v(24,-230),localScale=v(1,1,1)}
B.placeEnemyCard({transform=r},'right-top')
assert(r.anchorMin.x==1 and r.pivot.x==1 and r.anchoredPosition.x==-24)
local last=r.anchoredPosition
B.placeEnemyCard({transform=r},'right-top');assert(r.anchoredPosition==last)
r.parent.rect.width=320
B.placeEnemyCard({transform=r},'left-middle')
assert(r.anchorMin.y==.5 and r.anchoredPosition.x==24 and r.localScale.x<1)
print('enemy card position regression passed')
