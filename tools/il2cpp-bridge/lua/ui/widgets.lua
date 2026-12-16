-- Shared UGUI widgets and terminal style tokens. Unity types are resolved only when used.
local function bind(M)
  local function color(r, g, b, a)
    return CS.UnityEngine.Color(r, g, b, a or 1)
  end

  local function alive(object)
    if object == nil then return false end
    local ok, value = pcall(function() return CS.UnityEngine.Object.op_Implicit(object) end)
    if ok then return value == true end
    ok, value = pcall(function() return not CS.UnityEngine.Object.op_Equality(object, nil) end)
    if ok then return value == true end
    -- 未导出 Unity 运算符时，name 仍会访问原生对象并拒绝已销毁的包装。
    ok, value = pcall(function() return object.name ~= nil end)
    return ok and value == true
  end

  local function make_go(name, parent)
    local go = CS.UnityEngine.GameObject(name)
    if M.nodes then M.nodes[#M.nodes+1]=go end
    local ok, rect = pcall(function()
      local result = go:AddComponent(typeof(CS.UnityEngine.RectTransform))
      if parent ~= nil then
        go.transform:SetParent(parent, false)
        if parent.gameObject.layer~=nil then go.layer=parent.gameObject.layer end
      end
      return result
    end)
    if not ok then
      pcall(function() go:SetActive(false) end)
      pcall(function() CS.UnityEngine.Object.Destroy(go) end)
      error(rect, 0)
    end
    return go, rect
  end

  local function place(rect, ax, ay, px, py, w, h, pivotx, pivoty)
    local anchor = CS.UnityEngine.Vector2(ax, ay)
    rect.anchorMin = anchor
    rect.anchorMax = anchor
    rect.pivot = CS.UnityEngine.Vector2(pivotx or 0, pivoty or 1)
    rect.anchoredPosition = CS.UnityEngine.Vector2(px, py)
    rect.sizeDelta = CS.UnityEngine.Vector2(w, h)
  end

  local function make_image(name, parent, ax, ay, px, py, w, h, tint)
    local go, rect = make_go(name, parent)
    place(rect, ax, ay, px, py, w, h)
    local image = go:AddComponent(typeof(CS.UnityEngine.UI.Image))
    image.color = tint
    image.raycastTarget = false
    return image, rect
  end

  local function make_text(name, parent, ax, ay, px, py, w, h, size, tint, align, font)
    local go, rect = make_go(name, parent)
    place(rect, ax, ay, px, py, w, h)
    local text = go:AddComponent(typeof(CS.UnityEngine.UI.Text))
    text.font = font or M.font
    text.fontSize = size
    text.color = tint
    text.supportRichText = true
    text.alignment = align or CS.UnityEngine.TextAnchor.UpperLeft
    text.horizontalOverflow = CS.UnityEngine.HorizontalWrapMode.Wrap
    text.verticalOverflow = CS.UnityEngine.VerticalWrapMode.Overflow
    text.lineSpacing = 1.18
    text.raycastTarget = false
    text.text = ""
    return text, rect
  end

  local function clock()
    local ok, value=pcall(function() return CS.UnityEngine.Time.realtimeSinceStartup end)
    return ok and value or M.tick/30
  end
  local function text(target,value)
    value=tostring(value or '')
    if target.text~=value then target.text=value; M.textWrites=M.textWrites+1 end
  end
  local function active(target,value)
    local show=not not value
    if target.activeSelf~=show then target:SetActive(show) end
  end
  local PALETTE={bg={.061,.078,.098,.965},header={.035,.048,.067,.99},sidebar={.073,.091,.115,.99},
    surface={.105,.138,.168,.96},terminal={.042,.061,.082,.95},control={.166,.216,.26,1},tab={.11,.14,.175,1},
    selection={.16,.23,.28,1},line={.18,.24,.29,1},edge={.30,.41,.47,1},white={.98,.99,1,1},
    text={.88,.92,.95,1},muted={.64,.72,.78,1},dim={.50,.585,.65,1},black={.04,.055,.07,1},
    paper={.88,.92,.94,1},ink={.13,.285,.35,1},ember={1,.58,.20,1},mint={.31,.93,.82,1},
    yellow={1,.815,.24,1},blue={.36,.81,1,1},blueFill={.08,.35,.49,1},blueEdge={.42,.85,1,1},
    red={1,.46,.41,1},clear={0,0,0,0}}
  local function tint(token)
    local c=PALETTE[token]; return color(c[1],c[2],c[3],c[4])
  end
  local STYLES={normal={'control','text','edge'},primary={'blueFill','white','blueEdge'},light={'white','black','yellow'},
    off={'tab','muted','clear'},warn={'yellow','black','black'},tab={'tab','text','clear'},tabOn={'selection','white','yellow'},
    nav={'clear','text','clear'},navOn={'paper','black','clear'},
    relay={'surface','white','clear'},recent={'selection','white','mint'},focus={'control','white','ember'},
    core={'paper','black','ember'},coreOn={'white','black','mint'}}
  local function restyle(b,style)
    if b.style==style then return end
    local s=STYLES[style]; b.style=style
    b.image.color=tint(s[1]); b.label.color=tint(s[2]); b.edge.color=tint(s[3])
  end
  local function box(name,x,y,w,h,token)
    return make_image(name,M.panel.transform,0,1,x,-y,w,h,tint(token))
  end
  local function terminal(name,x,y,w,h,accent)
    local image=box(name,x,y,w,h,'terminal')
    make_image(name..'Mark',image.gameObject.transform,0,1,0,0,w,2,tint(accent or 'yellow'))
    return image
  end
  local function label(name,x,y,w,h,size,token,align,font)
    return make_text(name,M.panel.transform,0,1,x,-y,w,h,size,tint(token),align,font)
  end
  local function button(name,x,y,w,h,caption,callback,opts)
    opts=opts or {}
    local image,rect=box(name,x,y,w,h,'control')
    local edge=make_image(name..'Edge',image.gameObject.transform,0,0,0,2,w,2,tint('edge'))
    local pad=opts.pad or 12
    local labelText=make_text(name..'Label',image.gameObject.transform,0,1,pad,0,w-2*pad,h,opts.size or 16,tint('text'),
      opts.align or CS.UnityEngine.TextAnchor.MiddleCenter,opts.font)
    text(labelText,caption)
    local result={rect=rect,image=image,label=labelText,edge=edge,go=image.gameObject,callback=callback}
    restyle(result,opts.style or 'normal')
    M.controls[#M.controls+1]=result; return result
  end
  return {color=color,alive=alive,make_go=make_go,place=place,make_image=make_image,make_text=make_text,clock=clock,text=text,active=active,tint=tint,restyle=restyle,box=box,terminal=terminal,label=label,button=button}
end
DTNEXT_UI_WIDGETS=bind
