'use strict';
(()=>{
const $=id=>document.getElementById(id), mk=(tag,txt,cls)=>{const el=document.createElement(tag);if(txt!=null)el.textContent=txt;if(cls)el.className=cls;return el};
const {defs,template,shape,readProject,validate,emit}=SkillGraph;
const demoPos={start:[30,55],seq:[245,55],dmg:[505,30],heal:[505,230],enemy:[245,385],team:[30,400],power:[30,230]};
let w,pos,sel,wire,drag,serial=0,ports=new Map;
const desc={go:'执行',first:'先执行',second:'再执行',after:'完成后',body:'循环体',threshold:'阈值 %',yes:'是',no:'否',value:'数值',targets:'目标',amount:'数量',next:'然后',a:'A',b:'B'};
const names={damageType:'伤害类型',value:'常数',count:'重复次数',side:'目标阵营',limit:'最多目标',order:'目标排序',buffId:'Buff ID'};
const choices={damageType:[['PHYSICAL','物理'],['MAGICAL','法术'],['PURE','真实']],side:[['self','自身'],['allies','己方干员'],['enemies','敌人']],order:[['id','实例 ID'],['lowestHp','最低生命比']]};
const pkey=(id,d,p)=>[id,d,p].join('|');
const report=(msg,bad=false)=>{const s=$('status');s.textContent=msg;s.classList.toggle('bad',bad)};
let lastPreview;
const revision=()=>JSON.stringify({...w,enabled:false});
function clearTrace(){lastPreview=null;$('trace').replaceChildren()}
function summary(){if(lastPreview!==revision())clearTrace();try{const {steps,writes}=validate(w);report('校验通过 · '+w.nodes.length+' 个节点 · 每次施放最多 '+steps+' 步、'+writes+' 次效果写入'+(w.enabled?' · 已勾选本机单人替换':' · 默认不启用'))}catch(e){report('图未就绪：'+e.message,true)}}
function reset(){clearTrace();w=structuredClone(template);pos=Object.assign(Object.create(null),structuredClone(demoPos));sel='seq';wire=null;serial=0;render()}
function button(text,fn,cls){const el=mk('button',text,cls);el.type='button';el.onclick=fn;return el}
function dropNode(){if(!sel)return;w.nodes=w.nodes.filter(n=>n.id!==sel);w.links=w.links.filter(l=>l[0]!==sel&&l[2]!==sel);delete pos[sel];sel=null;wire=null;render()}
function select(id){sel=id;for(const e of $('nodes').children)e.classList.toggle('selected',e.dataset.id===id);inspector()}
function inspector(){const p=$('props');p.replaceChildren();const n=w.nodes.find(n=>n.id===sel);
 if(!n){p.append(mk('p','点击节点以编辑参数。'));return}
 p.append(mk('strong',defs[n.kind][0]),mk('p',n.id+' / '+n.kind));
 for(const k of Object.keys(defs[n.kind][3]||{})){const label=mk('label',names[k]);let e;
 if(choices[k]){e=mk('select');for(const [v,t] of choices[k]){const o=mk('option',t);o.value=v;e.append(o)}}
 else{e=mk('input');e.type=typeof n[k]==='number'?'number':'text';if(e.type==='number'){e.step='1';e.min=k==='value'?'0':'1';e.max=k==='count'?'8':k==='limit'?'12':'100000'}else e.maxLength=64}
 e.value=String(n[k]);e.onchange=()=>{n[k]=e.type==='number'?Number(e.value):e.value;if(k==='side'&&e.value==='self')n.limit=1;render()};label.append(e);p.append(label)}
 p.append(button('断开该节点所有连线',()=>{w.links=w.links.filter(l=>l[0]!==n.id&&l[2]!==n.id);wire=null;render()}),button('删除节点',dropNode,'danger'))}
function clickPin(id,d,p,t){if(d==='out'){wire={id,p,t};paint();report('请点击一个相同类型的输入端口。');return}
 if(!wire){report('请先点击输出端口。',true);return}
 if(wire.t!==t||wire.id===id){report('类型不符或不能连接到自身。',true);return}
 w.links=w.links.filter(l=>!(l[2]===id&&l[3]===p)&&!(wire.t==='e'&&l[0]===wire.id&&l[1]===wire.p));
 w.links.push([wire.id,wire.p,id,p]);wire=null;render()}
function paint(){const svg=$('wires'),rect=$('canvas').getBoundingClientRect();svg.replaceChildren();
 for(const [k,el] of ports)el.classList.toggle('pending',!!wire&&k===pkey(wire.id,'out',wire.p));
 for(const l of w.links){const a=ports.get(pkey(l[0],'out',l[1])),b=ports.get(pkey(l[2],'in',l[3]));if(!a||!b)continue;
 const ar=a.getBoundingClientRect(),br=b.getBoundingClientRect(),x=ar.right-rect.left-5,y=ar.top+ar.height/2-rect.top,X=br.left-rect.left+5,Y=br.top+br.height/2-rect.top,z=Math.max(30,Math.abs(X-x)*.5);
 const p=document.createElementNS('http://www.w3.org/2000/svg','path');p.setAttribute('d','M'+x+' '+y+' C'+(x+z)+' '+y+' '+(X-z)+' '+Y+' '+X+' '+Y);p.setAttribute('stroke',getComputedStyle(a).color);p.setAttribute('fill','none');p.setAttribute('stroke-width','2.5');svg.append(p)}}
function render(){const nodes=$('nodes');nodes.replaceChildren();ports=new Map;
 $('charId').value=w.charId;$('skillId').value=w.skillId;$('enabled').checked=w.enabled;
 for(const n of w.nodes){const card=mk('article',null,'node'+(n.id===sel?' selected':''));card.dataset.id=n.id;let [x,y]=pos[n.id];
 card.style.left=x+'px';card.style.top=y+'px';const [title,ins,outs,params={}]=defs[n.kind];const h=mk('h3',title);h.append(mk('small',n.id));h.tabIndex=0;h.onfocus=()=>select(n.id);
 h.onpointerdown=e=>{if(e.button!==0)return;e.preventDefault();select(n.id);h.setPointerCapture(e.pointerId);drag={x:e.clientX,y:e.clientY,left:x,top:y}};
 h.onpointermove=e=>{if(!drag||!h.hasPointerCapture(e.pointerId))return;x=Math.max(0,Math.min(3200,Math.round(drag.left+e.clientX-drag.x)));y=Math.max(0,Math.min(2000,Math.round(drag.top+e.clientY-drag.y)));pos[n.id]=[x,y];card.style.left=x+'px';card.style.top=y+'px';paint()};
 h.onpointerup=h.onpointercancel=()=>{drag=null};card.append(h);const pins=mk('div',null,'pins');
 for(const [d,group] of [['in',ins],['out',outs]]){const col=mk('div');for(const [p,t] of Object.entries(group)){const name=n.kind==='attack'&&p==='amount'?'攻击倍率 %':desc[p]||p;const el=button(d==='in'?'● '+name:name+' ●',()=>{select(n.id);clickPin(n.id,d,p,t)},'pin '+t);el.title=n.id+'.'+p+' / '+t;el.setAttribute('aria-label',title+' '+(d==='in'?'输入':'输出')+' '+name);el.oncontextmenu=e=>{e.preventDefault();w.links=w.links.filter(l=>d==='in'?!(l[2]===n.id&&l[3]===p):!(l[0]===n.id&&l[1]===p));wire=null;render()};ports.set(pkey(n.id,d,p),el);col.append(el)}pins.append(col)}card.append(pins);
 if(Object.keys(params).length)card.append(mk('div',Object.keys(params).map(k=>String(n[k])).join(' · '),'summary'));nodes.append(card)}
 inspector();paint();summary()}
for(const preset of Object.values(SkillGraph.presets))$('recipes').append(button(preset.title,()=>{
 if(!confirm('保留干员和技能 ID，替换当前画布并关闭启用开关？未保存的节点将丢失。'))return;
 w={...w,enabled:false,nodes:structuredClone(preset.nodes),links:structuredClone(preset.links)};
 pos=Object.assign(Object.create(null),structuredClone(preset.layout));sel=w.nodes[1].id;wire=null;
 $('viewport').scrollTo(0,0);clearTrace();render()
}));
$('hp').oninput=$('foes').oninput=clearTrace;
$('rehearse').onclick=()=>{
 clearTrace();
 try {
  const result=SkillGraph.rehearse(w,$('hp').valueAsNumber,$('foes').valueAsNumber);
  lastPreview=revision();
  $('trace').append(mk('strong',result.steps+' 步 · '+result.writes+' 次目标尝试'));
  if(!result.trace.length)$('trace').append(mk('p','该分支无后续效果。'));
  for(const event of result.trace)$('trace').append(button(event.text,()=>{
   select(event.id);const [x,y]=pos[event.id];$('viewport').scrollTo(Math.max(x-60,0),Math.max(y-60,0))
  }));
  report('模拟施放完成。点结果可定位节点；未执行原生效果。')
 }catch(e){report('不能演习：'+e.message,true)}
};
for(const [group,kinds] of Object.entries({'触发与流程':['cast','sequence','repeatN'],'条件与目标':['ifHp','units'],'效果':['attack','damage','heal','sp','buff'],'数值':['number','add','multiply']})){
 $('palette').append(mk('strong',group));
 for(const kind of kinds){
 const [title,,,defaults={}]=defs[kind];$('palette').append(button('+ '+title,()=>{
 if(w.nodes.length>=48){report('已达到 48 节点上限。',true);return}if(kind==='cast'&&w.nodes.some(n=>n.kind==='cast')){report('只允许一个施放入口。',true);return}
 let id;do{id=kind+(++serial)}while(w.nodes.some(n=>n.id===id));w.nodes.push({id,kind,...defaults});const vp=$('viewport');pos[id]=[Math.min(3200,vp.scrollLeft+45+(serial%5)*28),Math.min(2000,vp.scrollTop+40+(serial%4)*34)];sel=id;wire=null;render()}));
 }}
function download(data,name,type){const url=URL.createObjectURL(new Blob([data],{type}));const a=mk('a');a.href=url;a.download=name;document.body.append(a);a.click();a.remove();setTimeout(()=>URL.revokeObjectURL(url),3000)}
$('save').onclick=()=>{try{shape(w);download(JSON.stringify({editorFormat:1,workflow:w,layout:pos},null,2),'skill-graph.json','application/json');report('已导出可继续编辑的工程。')}catch(e){report(e.message,true)}};
$('export').onclick=()=>{try{
 if(w.enabled&&lastPreview!==revision())throw Error('请先对当前版本试放一次，或取消勾选启用。');
 download(emit(w),'workflow.lua','text/plain');report('已导出 workflow.lua。请保存到插件的 lua 目录后显式重载；未修改运行中的游戏。')}catch(e){report('不能导出：'+e.message,true)}};
$('open').onclick=()=>$('file').click();$('file').onchange=async e=>{try{const f=e.target.files[0];if(!f)return;if(f.size>65536)throw Error('工程超过 64 KiB');const parsed=readProject(await f.text());w=parsed.workflow;pos=parsed.layout;w.enabled=false;sel=null;wire=null;clearTrace();render();report('已导入；为避免误用，启用开关已关闭。')}catch(err){report('导入失败：'+err.message,true)}finally{e.target.value=''}};
$('new').onclick=()=>{if(confirm('用初始图替换当前画布？未保存的改动会丢失。'))reset()};
for(const k of ['charId','skillId'])$(k).oninput=e=>{w[k]=e.target.value;summary()};
$('enabled').onchange=e=>{w.enabled=e.target.checked;summary()};
document.addEventListener('keydown',e=>{if(e.key==='Escape'){wire=null;paint();summary()}});
window.addEventListener('resize',paint);reset();
})();