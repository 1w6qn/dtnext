-- One Lua binding per native entry; recorder and meter may coexist.
local B=DTNEXT_BATTLE
local F={hooks={},listeners={}}
local entries={start={'BattleController','StartGame',0},finish={'BattleController','OnDestroy',0},
  modifier={'BattleLogger','LogModifier',1},
  skillStart={'Character','OnSkillStart',0},skillStop={'Character','OnSkillFinish',0},
  skillToggle={'Character','OnToggleSkillStart',0},skillRetrigger={'Character','OnSkillRetriggered',0},
  skillLeave={'Character','OnFinish',1},skillKill={'Entity','OnTargetKilled',1}}
function F.on(owner,kind,callback)
  local def=assert(entries[kind],'unknown combat feed')
  local listeners=F.listeners[kind]
  if not listeners then listeners={};F.listeners[kind]=listeners end
  if not F.hooks[kind] then
    F.hooks[kind]=B.hook('Torappu.Battle',def[1],def[2],def[3],function(...)
      for sink,fn in pairs(listeners) do
        local ok,err=pcall(fn,...)
        if not ok then
          sink.error=tostring(err)
          sink.lost=(sink.lost or 0)+1
        end
      end
    end)
  end
  listeners[owner]=callback
end
function F.off(owner,only)
  for kind,listeners in pairs(F.listeners) do
    if not only or kind==only then
      listeners[owner]=nil
      if next(listeners)==nil and F.hooks[kind] then
        dtnext.trace_unhook(F.hooks[kind])
        F.hooks[kind]=nil
      end
    end
  end
end
DTNEXT_COMBAT_FEED=F
return F
