'use strict';

const $ = (s, el = document) => el.querySelector(s);
const $$ = (s, el = document) => [...el.querySelectorAll(s)];
const page = document.body.dataset.page;
const target = $('#content');
const modal = $('#modal');
const esc = v => String(v ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const dump = v => JSON.stringify(v, null, 2);
const checked = value => value ? ' checked' : '';
const names = {cn:'官服',bilibili:'B 服',jp:'日服',kr:'韩服',en:'国际服'};
const states = {ok:'完成',success:'完成',running:'运行中',failed:'失败',cancelled:'已取消',interrupted:'已中断',skipped:'跳过',not_run:'待执行'};
const modes = {full:'正式运行',dry:'演练',test:'登录检查'};
const triggers = {manual:'手动',schedule:'定时',live:'实时'};
const date = iso => iso ? new Date(iso).toLocaleString('zh-CN',{hour12:false}) : '—';
const badge = status => `<span class="tag ${esc(status)}">${esc(states[status] ?? status)}</span>`;
const field = (key, label, value = '', type = 'text', extra = '') =>
  `<label>${esc(label)}<input name="${key}" type="${type}" value="${esc(value)}" ${extra}></label>`;
const toggle = (key, label, value) =>
  `<label class="check"><input type="checkbox" name="${key}"${checked(value)}>${esc(label)}</label>`;
const choice = (id,label,small,name,yes,disabled=false) =>
  `<label class="choice check"><input type="checkbox" name="${name}" value="${esc(id)}"${checked(yes)}${disabled?' disabled':''}><span>${esc(label)}${small?`<small>${esc(small)}</small>`:''}</span></label>`;
const selected = (el,name) => $$(`input[name="${name}"]:checked:not(:disabled)`,el).map(x=>x.value);
const options = (map, current='') => Object.entries(map).map(([key,label])=>`<option value="${esc(key)}"${current===key?' selected':''}>${esc(label)}</option>`).join('');
const accountChoices = (rows,active,statuses={}) => rows.map(a=>
  choice(a.id,a.label,`${names[a.config.region]} · ${a.enabled ? states[statuses[a.id]?.status] || '已启用':'已停用'}`,'account',a.enabled&&active.includes(a.id),!a.enabled)).join('');
let timer, tasks=[], defaults={};

function toast(message,failed=false) {
  const el=$('#notice');
  el.textContent=message;
  el.hidden=false;
  el.classList.toggle('failure',failed);
  clearTimeout(timer);
  timer=setTimeout(()=>el.hidden=true,failed?7000:3000);
}
function fail(error) {
  const message=error.message || '操作未完成';
  const inline=modal.open && $('.form-error',modal);
  if(inline) inline.textContent=message;
  else toast(message,true);
}
async function api(path,body) {
  const init=body===undefined ? {} : {method:'POST',headers:{'Content-Type':'application/json','X-Requested-With':'checkin-webui'},body:JSON.stringify(body)};
  let r;
  try {r=await fetch('/api/'+path,init);}
  catch {throw Error('无法确认请求结果。请检查本机服务及运行记录后再试。');}
  const data=await r.json();
  if (r.status===401 && page!=='login') {location.replace('/login'); throw Error('会话已过期');}
  if (!r.ok) throw Error(data.error || '请求失败');
  return data;
}
async function busy(button,work){
  if(button?.disabled) return;
  if(button)button.disabled=true;
  try{await work();}
  catch(e){fail(e);}
  finally{if(button)button.disabled=false;}
}
function on(el,fn){
  if(el)el.onclick=()=>busy(el,fn);
}
function bindForm(form,fn){
  form.onsubmit=event=>{
    event.preventDefault();
    const submit=event.submitter||$('button:not([type])',form);
    busy(submit,()=>fn(form,new FormData(form)));
  };
}
function dialog(title,body,save,submit){
  modal.onclose=()=>modal.replaceChildren();
  modal.innerHTML=`<form class="stack"><div class="between"><h2>${esc(title)}</h2><button type="button" data-close aria-label="关闭">关闭</button></div>
    ${body}<div class="actions"><span role="alert" class="form-error"></span><button type="button" data-close>取消</button><button class="primary">${esc(save)}</button></div></form>`;
  for(const b of $$('[data-close]',modal))b.onclick=()=>modal.close();
  bindForm($('form',modal),async(form,f)=>{
    $('.form-error',modal).textContent='';
    await submit(form,f);
    modal.close();
  });
  modal.showModal();
  modal.scrollTop=0;
}
function auth(){
  bindForm($('#auth'),async(_,data)=>{
    const {username,password,repeat}=Object.fromEntries(data);
    if(page==='setup' && password!==repeat) throw Error('两次密码输入不一致');
    await api(page,{username,password});
    location.replace('/dashboard');
  });
}
async function catalog(){
  if(tasks.length)return;
  const result=await api('meta/tasks');
  tasks=result.tasks;
  defaults=result.defaults;
}
function selectAll(parent){
  for(const btn of $$('[data-all]',parent)){
    btn.onclick=()=>{
      const boxes=$$('input[type=checkbox]:not(:disabled)',btn.closest('section'));
      const set=!boxes.every(b=>b.checked);
      boxes.forEach(b=>b.checked=set);
    };
  }
}
function runList(runs){
  if(!runs.length)return '<div class="empty">还没有运行记录。</div>';
  return runs.map(run=>`<a class="line" href="/runs/${esc(run.id)}"><div><strong>${esc(modes[run.mode])} · ${esc(triggers[run.trigger])}</strong>
    <p>${esc(date(run.startedAt))}　${esc(run.accounts?.map(a=>a.label).join('、') || run.accountIds.length+' 个账号')}</p>
    ${run.error?`<small class="failed">${esc(run.error)}</small>`:''}</div><div class="row">${badge(run.status)}<span>查看 ›</span></div></a>`).join('');
}
async function dashboard(){
  const [d]=await Promise.all([api('dashboard'),catalog()]);
  const a=d.accounts.filter(a=>a.enabled);
  const next=d.schedule.nextRunAt ? '下次执行 '+date(d.schedule.nextRunAt) : '尚无自动计划';
  $('#toolbar').innerHTML=`<a href="/settings">${esc(next)} ›</a>`;
  target.innerHTML=`<div class="box stack">
    ${a.length?`<section class="stack"><div class="between"><h2>选择账号</h2><button data-all>全选 / 清空</button></div>
      <div class="choices">${accountChoices(d.accounts,a.length===1?[a[0].id]:[],d.accountStatus)}</div></section>
      <section class="stack"><div class="between"><h2>选择任务</h2><button data-all>全选 / 清空</button></div>
      <div class="task-list">${tasks.map(t=>choice(t.id,t.label,'','task',true)).join('')}</div>
      <p>只运行各账号已启用的任务，顺序和条件沿用账号编排。演练会登录和同步，可能使其他设备下线。</p></section>
      <div class="actions"><button id="dry">演练</button><button class="primary" id="full">正式运行</button></div>`:
      '<div class="empty">请先添加或启用外部账号。<br><a class="button primary" href="/accounts">管理账号</a></div>'}
    </div><div class="box"><div class="between"><h2>近期运行</h2><a href="/runs">全部记录 ›</a></div><div id="recent">${runList(d.runs)}</div></div>`;
  selectAll(target);
  for(const mode of ['dry','full']){
    on($('#'+mode),async()=>{
      const ids=selected(target,'account'),chosen=selected(target,'task');
      if(!ids.length || !chosen.length)throw Error('至少选择一个账号和一项任务');
      const labels=a.filter(r=>ids.includes(r.id)).map(r=>r.label).join('、');
      const risk=mode==='full'?'本次会修改游戏数据，可能消耗材料、理智、源石或信物。':'本次会登录外部账号并同步数据，不领取或消耗资源。';
      if(!confirm(`${modes[mode]} · ${labels}\n${tasks.filter(t=>chosen.includes(t.id)).map(t=>t.label).join('、')}\n\n${risk}确认继续？`))return;
      const r=await api('runs',{mode,accountIds:ids,tasks:chosen,confirm:true});
      location.assign('/runs/'+r.run.id);
    });
  }
  if(d.runningCount)poll(async()=>{
    const fresh=await api('dashboard');
    for(const k of ['done','failed','pending'])$('#'+k).textContent=fresh.counts[k];
    $('#running').textContent=fresh.runningCount;
    $('#recent').innerHTML=runList(fresh.runs);
    return fresh.runningCount>0;
  },3000);
}
function poll(action,ms=1600){
  const tick=async()=>{
    try{if(document.hidden || await action())setTimeout(tick,ms);}
    catch(e){fail(e);}
  };
  setTimeout(tick,ms);
}
function getPath(x,k){return k.split('.').reduce((obj,key)=>obj?.[key],x);}
function putPath(x,k,value){
  const parts=k.split('.');
  const last=parts.pop();
  const dst=parts.reduce((obj,key)=>obj[key]??={},x);
  if(value===undefined)delete dst[last];else dst[last]=value;
}
function pipelineText(rule){
  if(typeof rule==='string')return rule;
  if(!rule)return '';
  const order=[...new Set([...(rule.order||[]),...tasks.map(t=>t.id)])];
  return order.map(id=>{
    const s=rule.steps?.[id];
    return id+(s?.when?' when '+s.when:'')+(s?.onFailure==='stop'?' on-fail stop':'');
  }).join('\n');
}
function accountFields(config){
  const controls=[
    ['enableActivity','限时活动奖励'],['enableBatchBuilding','游戏内批量换班和休息'],['assignChars','基建换班'],
    ['recruit.useExpedite','使用加急许可'],['campaign.firstClear','有录像时补打剿灭'],
    ['battlePlan.growth.autoTraining.enabled','自动规划专精'],['roguelike.autoRun','集成战略自动探索'],
    ['tower.autoBattle','保全自动作战'],['skland.games.arknights','明日方舟签到'],['skland.games.endfield','终末地签到'],
    ['battlePlan.uploadDrops','上报掉落至企鹅物流']
  ];
  const switches=tasks.filter(t=>t.id!=='growth').map(t=>[t.configFlag,t.label]);
  const option=([k,name])=>choice(k,name,'','flag',getPath(config,k)===true);
  return `<details open><summary>任务开关</summary><div class="task-list">${switches.map(option).join('')}</div>
    <p class="subtle">养成规划根据目标或自动专精设置启用。开启执行和兑换类任务可能消耗不可恢复的资源。</p></details>
    <details><summary>子任务与资源用量</summary><div class="stack"><div class="task-list">${controls.map(option).join('')}</div>
    <div class="grid3">
    ${field('stages','刷取关卡 ID',config.battlePlan?.stages?.join(', '),'text','placeholder="main_01-07"')}
    ${field('reserve','保留理智',config.battlePlan?.retainAp??0,'number','min="0"')}
    ${field('max','每关次数上限',config.battlePlan?.maxTimesPerStage??'','number','min="1" placeholder="按剩余理智"')}
    ${field('potions','理智药上限',config.battlePlan?.useSanityPotion===true?'不限':config.battlePlan?.useSanityPotion||0)}
    ${field('stones','源石兑换上限',config.battlePlan?.useOriginium===true?'不限':config.battlePlan?.useOriginium||0)}
    ${field('shopReserve','保留信用点',config.shop?.reserve??0,'number','min="0"')}
    </div><small>多个关卡用逗号分隔。理智药和源石填 0 表示禁用，填“不限”允许用完额度。</small></div></details>`;
}
function budget(value){
  const text=value.trim();
  if(text==='不限')return true;
  if(!/^\d+$/.test(text)||!Number.isSafeInteger(+text))throw Error('资源上限需要非负整数或“不限”');
  return +text;
}
function formConfig(form,initial){
  const config=structuredClone(initial);
  const f=new FormData(form);
  config.region=f.get('region');
  for(const box of $$('input[name=flag]',form)){
    if(box.checked || getPath(config,box.value)!==undefined)putPath(config,box.value,box.checked);
  }
  const stages=f.get('stages').split(/[,，\s]+/).filter(Boolean);
  config.battlePlan.stages=stages;
  config.battleStages=stages;
  delete config.battleStage;
  config.battlePlan.retainAp=+f.get('reserve');
  putPath(config,'battlePlan.maxTimesPerStage',f.get('max') ? +f.get('max'):undefined);
  config.battlePlan.useSanityPotion=budget(f.get('potions'));
  config.battlePlan.useOriginium=budget(f.get('stones'));
  config.shop.reserve=+f.get('shopReserve');
  readPlanning(form,config);
  return config;
}


function accountEditor(a){
  const config=structuredClone(a?.config??defaults);
  let ticket='';
  const cfg=JSON.stringify(config,null,2);
  dialog(a?'编辑账号':'添加外部账号',`
    <div class="grid">${field('label','显示名称',a?.label,'text','required placeholder="例如 日常账号"')}
      <label>区服<select name="region">${options(names,config.region??'cn')}</select></label>
      ${field('phone','手机号、B 站账号或渠道 UID','','text',`autocomplete="off" placeholder="${esc(a?.phoneMasked||'外服可使用下方邮箱登录')}"`)}
      ${field('password','账号密码或渠道令牌','','password',`autocomplete="new-password" placeholder="${a?'留空保留当前密码':'只在本机加密保存'}"`)}
    </div>
    <div id="yostar" class="box stack" hidden><p>日服、韩服、国际服为实验性支持，游戏表来自国服。已有 UID 和令牌可直接填写，或通过邮箱获取。</p>
      <div class="grid">${field('email','YoStar 邮箱','','email') }${field('code','邮箱验证码','','text','autocomplete="one-time-code"')}</div>
      <div><button type="button" id="send-code">发送验证码</button></div></div>
    <div class="row">${toggle('enabled','启用此账号',a?.enabled??true)}</div>
    <fieldset id="simple" class="stack">${accountFields(config)}${planFields(config)}</fieldset>
    ${previewTools()}
    <details><summary>森空岛令牌</summary>
      ${field('sklandToken','鹰角通行证令牌','','password',`autocomplete="new-password" placeholder="${a?.hasSklandToken?'已配置，留空保持':'官服可自动获取'}"`)}
      ${field('sklandUid','只读同步的角色 UID',config.skland?.uid,'text','inputmode="numeric" placeholder="多角色时填写，留空按区服匹配"')}
      <small>角色 UID 只限制档案同步。森空岛签到仍按已选游戏处理全部绑定角色。</small>
      ${a?.hasSklandToken?toggle('clearToken','清除已保存的令牌',false):''}
    </details>
    <details><summary>任务顺序与条件</summary>
      <p>每行一个任务 ID。可写 <code>mission when sanity.ok || sanity.skipped on-fail stop</code>。未列出的任务按默认顺序补在后面。</p>
      <textarea name="pipeline" rows="9" spellcheck="false" placeholder="留空使用默认顺序">${esc(pipelineText(config.taskPipeline))}</textarea>
      <div class="row"><button type="button" id="fill">填入默认顺序</button><button type="button" id="validate">检查编排</button><span id="valid"></span></div>
    </details>
    <details id="advanced"><summary>完整账号配置 · JSON</summary><div class="stack">
      <p>可在 JSON 中填写固定换班表、作业内容和其他高级选项。启用后以此处的 JSON 为准，区服、任务编排和令牌仍使用上面的输入。</p>
      ${toggle('useJson','切换到 JSON',false)}
      <textarea name="config" rows="16" spellcheck="false" readonly>${esc(cfg)}</textarea>
    </div></details>`,
    '保存账号',async(form,f)=>{
      const data=f.get('useJson') ? JSON.parse(f.get('config')) : formConfig(form,config);
      data.region=f.get('region');
      if(!f.get('useJson')||f.get('sklandUid').trim()!==String(config.skland?.uid??'')){
        putPath(data,'skland.uid',f.get('sklandUid').trim()||undefined);
      }
      const body={label:f.get('label'),phone:f.get('phone'),password:f.get('password'),config:data,enabled:f.has('enabled'),
        sklandToken:f.has('clearToken')?null:f.get('sklandToken'),pipeline:f.get('pipeline')};
      if(ticket){
        if(!f.get('code'))throw Error('请填写邮箱验证码');
        Object.assign(body,{ticket,code:f.get('code')});
      }
      if(a && data.region!==a.config.region && !ticket && !body.password)throw Error('更换区服时请重新填写密码或令牌');
      await api(a?'accounts/'+a.id:'accounts',body);
      await accounts();
      toast('已保存账号');
    });
  const form=$('form',modal), f=form.elements;
  bindPlanning(form,a,config);
  const update=()=>{$('#yostar').hidden=!['en','jp','kr'].includes(f.region.value);ticket='';};
  update();
  f.region.onchange=update;
  f.email.oninput=()=>ticket='';
  on($('#send-code'),async()=>{
    if(!f.email.value||!f.email.checkValidity())throw Error('请填写有效的邮箱');
    if(!confirm('向 '+f.email.value+' 发送 YoStar 登录验证码？'))return;
    const result=await api('yostar/send',{region:f.region.value,email:f.email.value,confirm:true});
    ticket=result.ticket;
    $('#send-code').textContent='验证码已发送，重新发送';
    f.code.focus();
  });
  on($('#fill'),async()=>{
    if(!f.pipeline.value.trim()||confirm('用默认顺序覆盖当前编排？'))f.pipeline.value=tasks.map(t=>t.id).join('\n');
  });
  on($('#validate'),async()=>{
    $('#valid').textContent='';
    await api('pipeline',{text:f.pipeline.value});
    $('#valid').textContent='编排有效';
    $('.form-error',modal).textContent='';
  });
  f.useJson.onchange=()=>{
    const enabled=f.useJson.checked;
    try{
      if(enabled)f.config.value=dump(formConfig(form,config));
      else if(!confirm('回到表单将放弃刚才的 JSON 修改，是否继续？')){f.useJson.checked=true;return;}
      f.config.readOnly=!enabled;
      $('#simple').hidden=enabled;
      $('#simple').disabled=enabled;
    }catch(e){f.useJson.checked=false;fail(e);}
  };
}
async function accounts(){
  const [result]=await Promise.all([api('accounts'),catalog()]);
  const rows=result.accounts;
  $('#toolbar').innerHTML='<button id="add" class="primary">＋ 添加账号</button>';
  target.innerHTML=`<div class="box"><div class="between"><h2>全部账号</h2><span class="subtle">${rows.filter(a=>a.enabled).length} / ${rows.length} 已启用</span></div>
    ${rows.length?rows.map((a,i)=>`<div class="line"><div><strong>${esc(a.label)}</strong> <span class="tag">${names[a.config.region]}</span>
      <p>${esc(a.phoneMasked)}　${a.enabled?'已启用':'已停用'}　${a.config.taskPipeline?.order?.length?'自定义编排':'默认顺序'}</p></div>
      <div class="row">${a.config.region==='cn'||a.hasSklandToken?`<button data-skland="${i}">森空岛同步</button>`:''}<button data-test="${i}">检查登录</button><button data-edit="${i}">编辑</button><button class="danger" data-remove="${i}">删除</button></div><div class="hint sync-result" data-profile="${i}" aria-live="polite" hidden></div></div>`).join(''):'<div class="empty">暂无账号。可添加官服、B 服、日服、韩服或国际服账号。</div>'}
    </div><div class="box stack"><h2>任务目录</h2><div>${tasks.map(t=>`<div class="line"><div><strong>${esc(t.label)}</strong>　<span class="mono">${esc(t.id)}</span><p>${esc(t.description)}</p></div><small class="mono">${esc(t.configFlag)}</small></div>`).join('')}</div></div>`;
  on($('#add'),()=>accountEditor());
  for(const b of $$('[data-edit]'))on(b,()=>accountEditor(rows[b.dataset.edit]));
  for(const b of $$('[data-skland]'))on(b,async()=>{
    const i=b.dataset.skland, a=rows[i];
    if(!confirm(`从森空岛同步 ${a.label} 的理智、干员和基建数据，用于本机预览？\n将使用森空岛令牌或官服凭据，仅获取档案，不登录游戏或签到。`))return;
    const out=$(`[data-profile="${i}"]`,target);
    out.hidden=false;
    out.textContent='正在同步森空岛数据…';
    try{
      const r=await api('accounts/'+a.id+'/skland',{confirm:true});
      out.textContent=`森空岛 · ${date(r.syncedAt)}　等级 ${r.level}　理智 ${r.ap??'—'}/${r.maxAp??'—'}　干员 ${r.operators} 名。可在编辑页离线预览。${r.notes.join(' ')}`;
    }catch(e){out.textContent=e.message;throw e;}
  });
  for(const b of $$('[data-test]'))on(b,async()=>{
    const a=rows[b.dataset.test];
    if(!confirm('登录 '+a.label+' 并同步数据？这可能使其他设备下线。'))return;
    const r=await api('runs',{mode:'test',confirm:true,accountIds:[a.id]});
    location.assign('/runs/'+r.run.id);
  });
  for(const b of $$('[data-remove]'))on(b,async()=>{
    const a=rows[b.dataset.remove];
    if(!confirm('从控制台删除 '+a.label+' 的凭据和账号配置？外部游戏账号不会被删除。'))return;
    await api('accounts/'+a.id+'/delete',{confirm:true});
    await accounts();
  });
}
function nodeMap(preview){
  if(!preview?.nodes?.length)return '<div class="hint">地图尚未生成。可先处理当前事件，再同步状态。</div>';
  const nodes=preview.nodes;
  const unique=k=>[...new Set(nodes.map(n=>n[k]))].sort((a,b)=>a-b);
  const cols=unique('x'),rows=unique('y');
  const x=n=>cols.indexOf(n.x)*104+58;
  const y=n=>rows.indexOf(n.y)*68+39;
  const edges=(preview.edges||[]).filter(e=>x(e.from)>0&&x(e.to)>0&&y(e.from)>0&&y(e.to)>0);
  const label=n=>n.hidden?'未知':(n.isBank?'银行':n.isExit?'出口':n.label||n.typeLabel||'节点');
  const title=n=>`${label(n)} (${n.x}, ${n.y})`;
  const reachable=nodes.filter(n=>n.reachable);
  const node=n=>`<g transform="translate(${x(n)} ${y(n)})" class="node ${n.current?'current':n.reachable?'available':n.visited?'visited':''}">
    <title>${esc(title(n))}</title><rect x="-44" y="-23" width="88" height="46" rx="8"/>
    <text text-anchor="middle" y="-2">${esc(label(n).slice(0,6))}</text><text text-anchor="middle" y="15">${n.current?'当前位置':esc(n.x+', '+n.y)}</text></g>`;
  return `<div class="stack"><div class="between"><h3>${esc(preview.themeName)} · ${esc(preview.zoneName||'当前层')}</h3>
      <span class="subtle">${preview.constructAvailable?'已识别地图 · '+Math.round((preview.confidence||0)*100)+'%':'来自当前对局'}</span></div>
    <div class="map"><svg role="img" aria-label="集成战略节点地图" width="${cols.length*104+12}" height="${rows.length*68+12}">
      ${edges.map(e=>`<line x1="${x(e.from)}" y1="${y(e.from)}" x2="${x(e.to)}" y2="${y(e.to)}" stroke-dasharray="${e.hidden||e.key?'5 5':'none'}"/>`).join('')}
      ${nodes.map(node).join('')}</svg></div>
    ${reachable.length?`<div class="row"><strong>可前往</strong>${reachable.map(n=>`<button data-location="${esc(n.x)},${esc(n.y)}">${esc(title(n))}</button>`).join('')}</div>
        <small>选择节点后，点击“移动到目标”并确认。战斗节点可能直接开始战斗。</small>`:'<span class="subtle">当前没有可直接前往的节点。</span>'}
    </div>`;
}

function growthSummary(plan){
  if(!plan)return '';
  const gaps=plan.resources.filter(r=>r.missing>0);
  return `<div class="box stack"><div class="between"><h3>养成规划</h3><span class="tag">预计 ${esc(plan.estimated.ap)} 理智 · ${esc(plan.estimated.battles)} 场</span></div>
    <div class="row">${plan.goals.map(g=>`<span class="tag ${g.alreadyMet?'ok':''}">${esc(g.name)} · ${g.alreadyMet?'已完成':g.owned?'培养中':'未获得'}</span>`).join('')}</div>
    ${gaps.length?`<div class="table-wrap"><table><thead><tr><th>材料</th><th>已有</th><th>需要</th><th>缺少</th><th>推荐来源</th></tr></thead>
    <tbody>${gaps.map(item=>`<tr><td>${esc(item.name)}</td><td>${esc(item.owned)}</td><td>${esc(item.required)}</td>
      <td class="warning">${esc(item.missing)}</td><td>${esc(item.sources?.[0]?.stageLabel||item.note||'—')}</td></tr>`).join('')}</tbody></table></div>`:'<small>没有材料缺口。</small>'}
    </div>`;
}

function report(r){
  const changes=[['等级','level'],['理智','ap'],['龙门币','gold'],['合成玉','diamond'],['信用点','socialPoint'],['招募许可','recruitLicense']];
  const snapshot=r.before ? changes.filter(([,k])=>r.before[k]!=null).map(([n,k])=>`<span class="tag">${n}　${esc(r.before[k])} → ${esc(r.after?.[k])}</span>`).join('') : '';
  return `<section class="box stack"><h2>${esc(r.account)}</h2><div class="row">${snapshot}</div>
    ${r.highlights.map(t=>`<div class="hint">${esc(t)}</div>`).join('')}
    ${r.steps.map(s=>`<details${s.status==='failed'?' open':''}><summary>${esc(s.task)} ${badge(s.status)} <small>${esc(s.summary)} · ${esc(s.durationMs)} ms</small></summary>
      ${growthSummary(s.data?.growthPlan)}
      ${s.details.length?`<ul>${s.details.map(t=>`<li>${esc(t)}</li>`).join('')}</ul>`:''}
      ${s.data&&Object.keys(s.data).length?`<details><summary>结构化结果</summary><pre>${esc(dump(s.data))}</pre></details>`:''}</details>`).join('')}
    ${r.logs?.length?`<details><summary>执行日志</summary><pre>${esc(r.logs.join('\n'))}</pre></details>`:''}</section>`;
}
async function runs(){
  const id=location.pathname.split('/')[2];
  if(!id){
    const load=async()=>{
      const {runs}=await api('runs');
      target.innerHTML=`<div class="box">${runList(runs)}</div>`;
      return runs.some(r=>r.status==='running');
    };
    if(await load())poll(load,3000);
    return;
  }
  $('#toolbar').innerHTML='<a class="button" href="/runs">返回记录</a>';
  const load=async()=>{
    const {run:r}=await api('runs/'+id);
    const active=r.status==='running';
    const sessions=Object.entries(r.live||{});
    target.innerHTML=`<div class="box stack"><div class="between"><div class="row"><h2>${esc(modes[r.mode])} · ${esc(triggers[r.trigger])}</h2>${badge(r.status)}</div>
        ${active?'<button class="danger" id="cancel">停止运行</button>':'<button id="download">导出 JSON</button>'}</div>
        <p>${esc(date(r.startedAt))} — ${esc(date(r.finishedAt))}</p>
        ${r.error?`<div class="hint failed">${esc(r.error)}</div>`:''}
        ${r.mode==='dry'?'<p class="hint">演练报告。任务中的领取、换班与消耗均为预览。</p>':''}
        ${(r.notifications||[]).map(n=>`<p>${esc(n.channel)} · ${n.ok?'通知已发送':'通知发送失败'}</p>`).join('')}</div>
        ${sessions.map(([,s],i)=>`<section class="box stack"><h2>执行进度 ${i+1}</h2>${s.approval?`<div class="approved stack"><strong>等待本场作战审批</strong><pre>${esc(dump(s.approval.request))}</pre>
        <div class="row"><button data-refuse="${i}">拒绝</button><button class="primary" data-approve="${i}">批准本场作战</button></div></div>`:''}
        <pre>${esc(s.logs.slice(-50).join('\n') || '正在登录并同步账号…')}</pre></section>`).join('')}
        ${(r.reports||[]).map(report).join('')}`;
    on($('#cancel'),async()=>{
      if(confirm('停止剩余任务？已完成的游戏操作无法撤销。'))await api('runs/'+id+'/cancel',{});
    });
    for(const btn of $$('[data-approve],[data-refuse]'))on(btn,async()=>{
      const [accountId,s]=sessions[btn.dataset.approve??btn.dataset.refuse];
      await api('runs/'+id+'/approval',{accountId,id:s.approval.id,approve:btn.hasAttribute('data-approve')});
      toast('已提交决定');
    });
    on($('#download'),()=>{
      const url=URL.createObjectURL(new Blob([dump(r)],{type:'application/json'}));
      const link=document.createElement('a');
      link.href=url; link.download='checkin-'+id+'.json'; link.click();
      setTimeout(()=>URL.revokeObjectURL(url),5000);
    });
    return active;
  };
  if(await load())poll(load);
}


async function live(){
  const [info,{accounts}]=await Promise.all([api('live'),api('accounts'),catalog()]);
  const open=new Set(info.sessions.map(s=>s.id));
  const candidates=accounts.filter(a=>a.enabled && !open.has(a.id));
  const label=id=>accounts.find(a=>a.id===id)?.label||'已删除的账号';
  const session=(s,i)=>{
    const a=accounts.find(a=>a.id===s.id);
    const cfg=a?.config.roguelike||{};
    const status=s.status||{};
    return `<section class="box stack" data-session="${i}"><div class="between"><h2>${esc(label(s.id))}</h2>
        ${s.busy?'<a href="/runs">查看运行与审批 ›</a>':'<button data-close>关闭会话</button>'}</div>
      ${s.busy?'<p>正在执行操作。</p>':`<div class="row"><span class="tag">等级 ${esc(status.level)}</span><span class="tag">理智 ${esc(status.ap)} / ${esc(status.maxAp)}</span><span class="tag">合成玉 ${esc(status.diamond)}</span><span class="tag">龙门币 ${esc(status.gold)}</span></div>
      <div class="row"><button data-action="sync">同步状态</button><button data-action="all">运行日常</button>
      ${tasks.filter(t=>t.id!=='roguelike').map(t=>`<button data-action="${t.id}">${esc(t.label)}</button>`).join('')}</div>
      <details><summary>集成战略 · 自动与手动探索</summary><div class="stack">
        <div class="grid3">${field('theme','主题 ID',s.roguelike?.game?.theme || cfg.theme || 'rogue_6')}
          ${field('modeGrade','难度',cfg.modeGrade??0,'number','min="0"')}
          ${field('maxRuns','最多局数',cfg.maxRuns??1,'number','min="1" max="100"')}
          <label>目标<select name="playMode">${options({exp:'等级',investment:'投资',collectible:'刷开局',collapse:'坍缩范式',monthly:'月度小队',deep:'深入调查'},cfg.playMode)}</select></label>
          ${field('x','目标 X',0,'number') }${field('y','目标 Y',0,'number')}
        </div>
        <div class="row">${toggle('approve','每场战斗前审批',true)}${toggle('battleFree','无战斗路线',cfg.battleFree)}</div>
        <div class="row"><button class="primary" data-action="roguelike">自动探索</button>
        ${s.roguelike?'<button data-manual="advance">处理当前事件</button><button data-manual="move">移动到目标</button><button class="danger" data-manual="abandon">放弃本局</button>':'<button data-manual="start">手动开局</button>'}</div>
        ${s.roguelike?`${nodeMap(s.roguelike.preview)}<details><summary>对局数据</summary><pre>${esc(dump(s.roguelike))}</pre></details>`:'<small>当前没有进行中的对局。</small>'}
      </div></details>
      <details><summary>查询游戏数据</summary><div class="stack">
        <label>只读接口<select name="path">${['/account/syncData','/mail/getMetaInfoList','/shop/getSocialGoodList','/building/getClueFriendList','/quest/getBattleReplay'].map(p=>`<option>${p}</option>`).join('')}</select></label>
        <label>请求参数<textarea name="params" rows="3">{}</textarea></label>
        <div><button data-query>查询</button></div><pre hidden></pre></div></details>`}</section>`;
  };
  target.innerHTML=`<div class="box stack"><div class="between"><h2>实时会话 · ${info.sessions.length} / ${info.maxSessions}</h2><a href="/runs">运行与审批 ›</a></div>
    <p>空闲 ${info.idleMinutes} 分钟自动关闭。实时会话会占用该账号，请在定时任务开始前关闭。日常和单项任务按账号开关执行。</p>
    ${candidates.length?`<div class="row">${candidates.map((a,i)=>`<button class="primary" data-open="${i}">登录 ${esc(a.label)}</button>`).join('')}</div>`:
    !info.sessions.length?'<a href="/accounts">先添加并启用账号 ›</a>':''}</div>
    ${info.sessions.map(session).join('')}`;
  for(const b of $$('[data-open]'))on(b,async()=>{
    const a=candidates[b.dataset.open];
    if(!confirm('登录 '+a.label+' 的外部游戏账号？可能使其他设备下线。'))return;
    await api('live/open',{accountId:a.id,confirm:true});
    await live();
  });
  for(const el of $$('[data-session]')){
    const accountId=info.sessions[el.dataset.session].id;
    const val=name=>$(`[name="${name}"]`,el).value;
    on($('[data-close]',el),async()=>{await api('live/close',{accountId});await live();});
    for(const b of $$('[data-location]',el))on(b,()=>{
      const [x,y]=b.dataset.location.split(',');
      $('[name=x]',el).value=x;
      $('[name=y]',el).value=y;
      for(const btn of $$('[data-location]',el))btn.classList.toggle('primary',btn===b);
      $('[data-manual=move]',el).focus();
    });
    on($('[data-query]',el),async()=>{
      const result=await api('live/probe',{accountId,path:val('path'),body:JSON.parse(val('params'))});
      const out=$('[data-query]',el).closest('details').querySelector('pre');
      out.textContent=dump(result.result);out.hidden=false;
    });
    for(const btn of $$('[data-action],[data-manual]',el))on(btn,async()=>{
      const manual=btn.dataset.manual;
      const action=manual?'manual':btn.dataset.action;
      const body={accountId,mode:'full',action,confirm:true};
      if(manual)body.request={action:manual,theme:val('theme'),modeGrade:+val('modeGrade'),to:{x:+val('x'),y:+val('y')}};
      if(action==='roguelike'){
        body.options={autoRun:true,theme:val('theme'),modeGrade:+val('modeGrade'),maxRuns:+val('maxRuns'),
          playMode:val('playMode'),battleFree:$('[name=battleFree]',el).checked};
        body.approveBattles=$('[name=approve]',el).checked;
      }
      if(action!=='sync' && !confirm(`${label(accountId)} · ${btn.textContent}\n本次会实际操作游戏，可能消耗资源或改变当前对局。确认继续？`))return;
      const r=await api('live/run',body);
      location.assign('/runs/'+r.run.id);
    });
  }
}
async function settings(){
  const [s,{accounts}]=await Promise.all([api('settings'),api('accounts'),catalog()]);
  const sch=s.schedule;
  const secretLabels={serverChanKey:'Server 酱 SendKey',telegramBotToken:'Telegram Bot Token',telegramChatId:'Telegram Chat ID',barkKey:'Bark Key',webhook:'Webhook 地址'};
  const planRow=(plan={})=>{
    const value=plan.id||('p-'+crypto.randomUUID().slice(0,12));
    return `<div class="box stack" data-plan="${esc(value)}">
      <div class="between"><div class="row">${toggle('active','启用',plan.enabled!==false)}
      <input aria-label="执行时间" type="time" name="time" value="${esc(plan.time||'06:00')}" required></div>
      <button type="button" class="danger" data-delete>移除</button></div>
      <details><summary>选择账号 · 不选表示全部已启用账号</summary><div class="choices">
        ${accounts.map(a=>choice(a.id,a.label,a.enabled?'':'已停用','account',plan.accountIds?.includes(a.id))).join('')}</div></details>
      <details><summary>选择任务 · 不选表示全部已启用任务</summary><div class="task-list">
        ${tasks.map(t=>choice(t.id,t.label,'','task',plan.tasks?.includes(t.id))).join('')}</div></details></div>`;
  };
  target.innerHTML=`<form class="box stack" id="schedule"><div class="between"><h2>每日计划</h2>${toggle('enabled','定时执行',sch.enabled)}</div>
      <p class="hint">计划只在本机服务运行期间触发，执行的是正式任务。开启补跑后，会补做所选时区当天两小时内错过的计划。</p>
      <div class="grid3">${field('timezone','时区',sch.timezone,'text','required') }${field('timeout','每次最长分钟数',s.runTimeoutMinutes,'number','min="1" max="1440" required')}
        ${field('retention','保留记录数',s.retentionRuns,'number','min="1" max="1000" required')}</div>
      ${toggle('catchUp','服务恢复后补跑',sch.catchUp)}
      <div class="stack" id="plans">${(sch.plans?.length?sch.plans:[{id:'daily',time:sch.time}]).map(planRow).join('')}</div>
      <div class="between"><button type="button" id="new-plan">＋ 添加时段</button><button class="primary">保存计划</button></div></form>
    <form class="box stack" id="notify"><h2>运行通知</h2><p>只在正式任务结束后发送摘要。密钥留空保持不变，勾选清除可停用对应渠道。</p>
      ${toggle('onlyOnFailure','仅失败时通知',s.notify.onlyOnFailure)}
      <div class="grid">${Object.entries(secretLabels).map(([key,label])=>`<div>${field(key,label,'','password',`autocomplete="new-password" placeholder="${s.notify.configured[key]?'已配置':'未设置'}"`)}${s.notify.configured[key]?toggle('remove-'+key,'清除',false):''}</div>`).join('')}
        ${field('barkServer','Bark 服务地址',s.notify.barkServer || 'https://api.day.app','url')}</div>
      <div class="actions"><button class="primary">保存通知</button></div></form>
    <form class="box stack" id="password"><h2>修改管理密码 · ${esc(s.username)}</h2><div class="grid3">
      ${field('oldPassword','当前密码','','password','required autocomplete="current-password"')}
      ${field('password','新密码','','password','required minlength="8" autocomplete="new-password"')}
      ${field('repeat','再次输入新密码','','password','required minlength="8" autocomplete="new-password"')}</div>
      <div class="actions"><button>修改密码并退出其他会话</button></div></form>`;
  $('#new-plan').onclick=()=>$('#plans').insertAdjacentHTML('beforeend',planRow());
  $('#plans').onclick=e=>{if(e.target.matches('[data-delete]'))e.target.closest('[data-plan]').remove();};
  bindForm($('#schedule'),async(form,f)=>{
    const plans=$$('[data-plan]',form).map(el=>({id:el.dataset.plan,time:$('[name=time]',el).value,enabled:$('[name=active]',el).checked,
      accountIds:selected(el,'account'),tasks:selected(el,'task')}));
    if(f.has('enabled') && !plans.some(p=>p.enabled))throw Error('启用定时执行至少需要一个有效时段');
    if(f.has('enabled') && !confirm('计划会在指定时间登录外部账号，执行所选正式任务。确认启用？'))return;
    await api('settings',{schedule:{enabled:f.has('enabled'),plans,time:plans[0]?.time||'06:00',timezone:f.get('timezone').trim(),catchUp:f.has('catchUp')},
      retentionRuns:+f.get('retention'),runTimeoutMinutes:+f.get('timeout')});
    toast('已保存计划');
  });
  bindForm($('#notify'),async(form,f)=>{
    const notify={onlyOnFailure:f.has('onlyOnFailure'),barkServer:f.get('barkServer')||null};
    for(const k in secretLabels)notify[k]=f.has('remove-'+k)?null:f.get(k);
    await api('settings',{notify});
    await settings();toast('已保存通知');
  });
  bindForm($('#password'),async(form,f)=>{
    if(f.get('repeat')!==f.get('password'))throw Error('两次密码输入不一致');
    await api('password',Object.fromEntries(f));form.reset();toast('已更新密码');
  });
}
on($('#logout'),async()=>{await api('logout',{});location.replace('/login');});
if($('#auth'))auth();
else ({dashboard,accounts,live,runs,settings})[page]().catch(fail);
