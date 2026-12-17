-- Versioned native adapter. Never installs a global patch or replaces a controller method.
local N={}
local function must(v,msg) if not v then error(msg,0) end;return v end
function N.gate()
  local b=DTNEXT_BATTLE;local s=(DTNEXT_PLUGINS or {})['local-service']
  if not b or not s or s.enabled~=true or s.ready~=true or s.synced~=true or s.localLicense~=true
    or type(s.endpoint)~='string' or not s.endpoint:match('^http://127%.0%.0%.1:%d+$')
    or b.get(b.get(s.owner,'networkConfig'),'gameServerUrl')~=s.endpoint then return nil end
  local c=b.context()
  if not c or b.get(c,'isPlaying')~=true or b.get(c,'isFinished')~=false or b.get(c,'isOnline')~=false
    or b.get(c,'isMultiActivePlayers')~=false or b.get(c,'isAutoReplayOn')~=false
    or b.enum(b.get(b.get(c,'gameMode'),'gameModeType'))~=0 then return nil end
  return c
end
local function alive(u) return u and DTNEXT_BATTLE.alive(u) and DTNEXT_BATTLE.get(u,'isAlive')==true end
local function side(u,want)
  local b=DTNEXT_BATTLE;local k=b.enum(b.get(CS.Torappu.Battle.SideType,want))
  return k~=nil and b.enum(b.get(u,'side'))==k
end
local function mine(u,c)
  local b=DTNEXT_BATTLE;local p=b.get(c,'playerSide')
  return alive(u) and p~=nil and b.get(u,'playerSide')==p and side(u,'ALLY') and b.get(b.get(u,'data'),'charId')~=nil
end
function N.actors(c,fn)
  local b=DTNEXT_BATTLE;local a=must(b.get(b.get(c,'unitManager'),'characters'),'operator list unavailable')
  local n=must(b.number(b.get(a,'count',b.get(a,'Count',b.get(a,'Length')))),'operator count unavailable')
  must(n>=0 and n<=512,'operator list exceeds budget')
  for i=0,n-1 do local u=b.get(a,i); if mine(u,c) then fn(u) end end
end
function N.matches(u,g)
  local b=DTNEXT_BATTLE;local sk=b.get(u,'skill')
  return b.get(b.get(u,'data'),'charId')==g.charId and b.get(b.get(sk,'data'),'skillId')==g.skillId
end
local function empty(list)
  if list==nil then return true end
  local b=DTNEXT_BATTLE; return b.number(b.get(list,'Count',b.get(list,'Length')))==0
end
function N.remove(r)
  local b=DTNEXT_BATTLE;local u=CS.UnityEngine
  -- Finish using the same skill pointer the cast began with. A noninterruptible cast
  -- must drain before a hot-reload can replace the old generation.
  if r.blank and b.alive(r.blank) and r.blank.isCasting then
    r.blank:InterruptIfNot();must(not r.blank.isCasting,'cast still draining')
  end
  -- Refuse to overwrite another plugin's later assignment. Never destroy a live referenced ability.
  if r.blank and b.alive(r.sk) and r.sk.ability==r.blank then
    r.sk.m_ability=r.old; must(r.sk.ability==r.old,'original ability not restored')
  end
  if r.blank and b.alive(r.blank) then
    r.blank.onCastStart=nil;r.blank.onCastFinish=nil
    if r.blank.isAttached then r.blank:Detach() end
  end
  if r.go and b.alive(r.go) then u.Object.Destroy(r.go) end
end
local function verifyEffects(g,unit)
  local b=DTNEXT_BATTLE;local t=CS.Torappu.Battle;local z=CS.System
  local methods=typeof(t.Entity):GetMethods(z.Enum.Parse(typeof(z.Reflection.BindingFlags),'Instance, Public, NonPublic'))
  local required={};local static={}
  for _,n in pairs(g.nodes) do
    if n.kind=='attack' or n.kind=='heal' or n.kind=='sp' then required['ApplyModifier/2']=true end
    if n.kind=='attack' then
      local enum=typeof(t.Modifier):GetNestedType('SourceAttackType')
      must(enum and b.get(unit,'allApplyWay')~=nil and b.get(t.DamageType,n.damageType)~=nil
        and type(b.get(t.BattleUtil,'CalculateDamageBySource'))=='function','native typed attack unavailable')
      static.normal=z.Enum.Parse(enum,'NORMAL')
    elseif n.kind=='heal' then must(type(b.get(t.Modifier,'NewHeal'))=='function','native heal unavailable')
    elseif n.kind=='sp' then must(type(b.get(t.Modifier,'NewSp'))=='function','native SP unavailable')
    elseif n.kind=='damage' then required['SetHpInternal/4']=true
    elseif n.kind=='buff' then required['AddBuffById/4']=true end
  end
  for i=0,methods.Length-1 do
    local m=methods[i];local name=tostring(m.Name)
    if name=='ApplyModifier' or name=='SetHpInternal' or name=='AddBuffById' then
      required[name..'/'..m:GetParameters().Length]=nil
    end
  end
  must(not next(required),'missing native effect signature: '..tostring(next(required)))
  return static
end
-- Rewrite only the one deployed classic CastSkill instance, never Character/Ability class metadata.
function N.install(r,c,g,onCast)
  local b=DTNEXT_BATTLE;local t=CS.Torappu.Battle;local unity=CS.UnityEngine
  local u=r.u;must(N.gate()==c and mine(u,c) and N.matches(u,g),'battle or binding changed')
  local sk=u.skill;r.sk=sk
  must(tostring(sk:GetType().FullName)=='Torappu.Battle.CastSkill','unsupported native skill class (need plain CastSkill)')
  b.privateAccess(t.BasicSkill);b.privateAccess(t.Ability);b.privateAccess(t.Entity)
  r.abi=verifyEffects(g,u)
  local bindingFlags=CS.System.Reflection.BindingFlags
  local flags=CS.System.Enum.Parse(typeof(bindingFlags),'Instance, NonPublic')
  local skType=typeof(t.BasicSkill)
  for _,key in ipairs({'m_ability','_extraAbilities','m_behaviours'}) do
    local f=must(skType:GetField(key,flags),'unknown CastSkill ABI: '..key)
    if key~='m_ability' then must(empty(f:GetValue(sk)),'extra skill behaviour / ability not replaceable') end
  end
  local old=sk.ability;r.old=old
  must(old and sk.m_ability==old and old.owner==u,'missing native ability binding')
  must(u.isInSkillState==false and old.isCasting==false and old.isAffecting==false,'WAIT_IDLE')
  must(old.isAttached==true and not (old.passiveBuffUids==nil) and empty(old.passiveBuffUids),'passive or unattached ability not replaceable')
  local start,finish=old.onCastStart,old.onCastFinish
  must(start~=nil and finish~=nil,'missing native cast callbacks')
  local go=unity.GameObject('DTNext.LocalSkillGraph');r.go=go;go.transform:SetParent(sk.transform,false)
  local blank=must(go:AddComponent(typeof(t.EmptyActiveAbility)),'EmptyActiveAbility unavailable');r.blank=blank
  blank:SetData(u,old.options)
  must(blank.owner==u,'native replacement has wrong owner')
  -- Casting, SP cost and skill state still belong to CastSkill. Compose a per-instance
  -- managed Action; never add a class-wide hook and never forward the old effect.
  blank.onCastStart=start+CS.System.Action(function()
    local ok,err=pcall(onCast,r);if not ok then r.fault=tostring(err) end
  end)
  blank.onCastFinish=finish
  must(blank.onCastStart and blank.onCastFinish,'native callback setup failed')
  blank:Attach(u);must(blank.isAttached==true,'native replacement failed attachment')
  must(N.gate()==c and sk.ability==old and not old.isCasting,'battle changed during bind')
  sk.m_ability=blank;must(sk.ability==blank,'native ability slot is read-only')
end
local function num(u,key)
  local b=DTNEXT_BATTLE;local v=b.number(b.get(u,key))
  return must(v~=nil and v==v and math.abs(v)<1e10 and v,key..' unavailable')
end
local function ratio(u)
  local max=num(u,'maxHp');must(max>0,'invalid maxHp');return math.max(0,math.min(100,100*num(u,'hp')/max))
end
function N.context(c,owner)
  local b=DTNEXT_BATTLE
  return {hp=function() return ratio(owner) end,select=function(s)
    if s.side=='self' then return {owner} end
    local rows,seen={},{}
    local function add(u)
      if not alive(u) or (s.side=='enemies' and not side(u,'ENEMY')) then return end
      local id=b.number(b.get(u,'instanceUid')) or b.number(b.get(u,'uniqueId'))
      must(id~=nil,'unit ordering unavailable')
      if not seen[id] then seen[id]=true;rows[#rows+1]={id=id,u=u,hp=s.order=='lowestHp' and ratio(u) or 0} end
    end
    if s.side=='allies' then N.actors(c,add)
    else
      local sched=must(b.get(c,'scheduler'),'native enemy scheduler unavailable')
      b.privateAccess(CS.Torappu.Battle.Scheduler)
      for _,k in ipairs({'m_managedFinalEnemies','m_managedWaveEnemies'}) do
        local a=must(b.get(sched,k),'native enemy list unavailable')
        local n=must(b.number(b.get(a,'Count',b.get(a,'Length'))),'native enemy count unavailable')
        must(n>=0 and n<=512,'enemy list exceeds budget')
        for j=0,n-1 do local u=b.get(a,j);if u then add(u) end end
      end
    end
    table.sort(rows,function(x,y) if x.hp~=y.hp then return x.hp<y.hp end;return x.id<y.id end)
    local targets={};for i=1,math.min(s.limit,#rows) do targets[i]=rows[i].u end;return targets
  end}
end
local methods={damage='SetHpInternal',attack='ApplyModifier',heal='ApplyModifier',sp='ApplyModifier',buff='AddBuffById'}
function N.check(c,p,source,abi)
  local b=DTNEXT_BATTLE;local u=p.target
  local offensive=p.kind=='damage' or p.kind=='attack'
  must(alive(u) and (offensive and side(u,'ENEMY') or not offensive and
    (mine(u,c) or p.kind=='buff' and side(u,'ENEMY'))),'target no longer eligible')
  must(type(b.get(u,methods[p.kind]))=='function','missing native API '..methods[p.kind])
  local t=CS.Torappu.Battle
  if p.kind=='damage' then num(u,'hp')
  elseif p.kind=='attack' then
    must(type(b.get(t.BattleUtil,'CalculateDamageBySource'))=='function' and b.get(t.DamageType,p.damageType)~=nil
      and b.get(source,'allApplyWay')~=nil and abi and abi.normal~=nil,'native damage formula unavailable')
  elseif p.kind=='heal' then must(type(b.get(t.Modifier,'NewHeal'))=='function','native heal unavailable')
  elseif p.kind=='sp' then must(type(b.get(t.Modifier,'NewSp'))=='function' and num(u,'maxSp')>0,'SP modifier or target SP unavailable') end
end
function N.apply(c,source,p,abi)
  must(N.gate()==c and mine(source,c),'battle gate closed')
  if not alive(p.target) then return false end -- a prior node may have killed this target
  N.check(c,p,source,abi);local u=p.target;local v=p.value;local fp=CS.Torappu.FP.FromFloat;local t=CS.Torappu.Battle
  if p.kind=='damage' then u:SetHpInternal(fp(math.max(0,num(u,'hp')-v)),true,true,false)
  elseif p.kind=='attack' then
    local hit=t.BattleUtil.CalculateDamageBySource(source,u,t.DamageType[p.damageType],source.allApplyWay,fp(v/100),abi.normal)
    return u:ApplyModifier(hit,false)==true
  elseif p.kind=='heal' then return u:ApplyModifier(t.Modifier.NewHeal(fp(v),source,u,false),false)==true
  elseif p.kind=='sp' then return u:ApplyModifier(t.Modifier.NewSp(fp(v),source,u),false)==true
  else must(u:AddBuffById(v,source,nil,nil),'native engine refused buff '..v) end
  return true
end
return N
