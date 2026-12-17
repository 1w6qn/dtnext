/* Offline editor model; no eval, network access or filesystem enumeration. */
'use strict';
const SkillGraph=(()=>{
const defs={
cast:['施放时',{}, {go:'e'}],sequence:['顺序执行',{go:'e'},{first:'e',second:'e'}],repeatN:['有界重复',{go:'e'},{body:'e',after:'e'},{count:2}],ifHp:['施放者生命低于',{go:'e',threshold:'n'},{yes:'e',no:'e'}],
number:['常数',{}, {value:'n'},{value:100}],add:['相加',{a:'n',b:'n'},{value:'n'}],multiply:['相乘',{a:'n',b:'n'},{value:'n'}],units:['选择目标',{}, {targets:'u'},{side:'self',limit:1,order:'id'}],
attack:['原生技能伤害',{go:'e',targets:'u',amount:'n'},{next:'e'},{damageType:'MAGICAL'}],damage:['直接扣除生命',{go:'e',targets:'u',amount:'n'},{next:'e'}],heal:['恢复干员生命',{go:'e',targets:'u',amount:'n'},{next:'e'}],sp:['补充技力',{go:'e',targets:'u',amount:'n'},{next:'e'}],buff:['附加原生 Buff',{go:'e',targets:'u'},{next:'e'},{buffId:'buff_id'}]};
const template={"format":1,"enabled":false,"charId":"char_123_fang","skillId":"skcom_charge_cost[1]","nodes":[{"id":"start","kind":"cast"},{"id":"seq","kind":"sequence"},{"id":"enemy","kind":"units","side":"enemies","limit":3,"order":"id"},{"id":"team","kind":"units","side":"allies","limit":2,"order":"lowestHp"},{"id":"power","kind":"number","value":180},{"id":"dmg","kind":"attack","damageType":"MAGICAL"},{"id":"heal","kind":"heal"}],"links":[["start","go","seq","go"],["seq","first","dmg","go"],["seq","second","heal","go"],["enemy","targets","dmg","targets"],["team","targets","heal","targets"],["power","value","dmg","amount"],["power","value","heal","amount"]]};
const id=/^[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,63}$/;
const check=(ok,msg)=>{if(!ok)throw Error(msg)};
const obj=v=>v!==null&&typeof v==='object'&&!Array.isArray(v);
const own=(o,k)=>Object.prototype.hasOwnProperty.call(o,k);
const int=(v,lo,hi)=>Number.isSafeInteger(v)&&v>=lo&&v<=hi;
const exact=(o,allowed)=>{check(obj(o),'需要对象');for(const k of Object.keys(o))check(allowed.includes(k),'未知字段：'+k)};
function shape(w) {
 exact(w,['format','enabled','charId','skillId','nodes','links']);
 check(w.format===1&&typeof w.enabled==='boolean','版本或启用开关不正确');
 check(typeof w.charId==='string'&&id.test(w.charId)&&w.charId.startsWith('char_')&&typeof w.skillId==='string'&&/^[a-zA-Z0-9_.\[\]-]{1,96}$/.test(w.skillId),'请填写准确的干员、技能 ID');
 check(Array.isArray(w.nodes)&&w.nodes.length<=48&&Array.isArray(w.links)&&w.links.length<=96,'最多 48 个节点、96 条连线');
 const map=new Map;for(const n of w.nodes){check(obj(n)&&typeof n.id==='string'&&id.test(n.id)&&!map.has(n.id),'节点 ID 无效或重复');check(typeof n.kind==='string'&&own(defs,n.kind),'未知节点');
 const [,,,params={}]=defs[n.kind];exact(n,['id','kind',...Object.keys(params)]);
 for(const k of Object.keys(params))check(own(n,k),n.id+' 缺少 '+k);
 if(n.kind==='number') check(int(n.value,0,100000),'常数须为 0–100000 的整数');
 if(n.kind==='units') check(['self','allies','enemies'].includes(n.side)&&['id','lowestHp'].includes(n.order)&&int(n.limit,1,12)&&(n.side!=='self'||n.limit===1),'目标数 1–12，自身只能为 1');
 if(n.kind==='repeatN') check(int(n.count,1,8),'重复次数须在 1–8 之间');
 if(n.kind==='attack') check(['PHYSICAL','MAGICAL','PURE'].includes(n.damageType),'未知伤害类型');
 if(n.kind==='buff') check(typeof n.buffId==='string'&&id.test(n.buffId),'Buff ID 无效');
 map.set(n.id,n)}
 for(const l of w.links){check(Array.isArray(l)&&l.length===4&&l.every(s=>typeof s==='string'),'连线格式无效');
 const [a,o,b,i]=l;check(map.has(a)&&map.has(b)&&own(defs[map.get(a).kind][2],o)&&own(defs[map.get(b).kind][1],i)&&defs[map.get(a).kind][2][o]===defs[map.get(b).kind][1][i],'连线端口或类型不匹配')}
 return map
}
function validate(w){
 const m=shape(w),ins=new Map,outs=new Map,nums=new Map,costs=new Map,active=new Set;
 const key=(id,p)=>id+'|'+p;
 for(const [a,o,b,i] of w.links){const t=defs[m.get(a).kind][2][o],ki=key(b,i),ko=key(a,o);check(!ins.has(ki),'输入重复接线');ins.set(ki,a);if(t==='e'){check(!outs.has(ko),'执行分支请使用顺序节点');outs.set(ko,b)}}
 let roots=[...m.values()].filter(n=>n.kind==='cast');check(roots.length===1,'必须恰有一个施放入口');
 function visit(id){if(!id)return [0,0];check(!active.has(id),'节点存在环：'+id);if(costs.has(id))return costs.get(id);
 active.add(id);const n=m.get(id),k=n.kind,src=p=>ins.get(key(id,p)),to=p=>outs.get(key(id,p));let s=1,h=0;
 for(const [p,t] of Object.entries(defs[k][1])){check(src(p),id+' 缺少输入 '+p);if(t!=='e')visit(src(p))}
 function child(p,rep=1){let [a,b]=visit(to(p));s+=rep*a;h+=rep*b}
 if(k==='cast'){check(to('go'),'入口未接线');child('go')}
 else if(k==='sequence'){check(to('first')&&to('second'),'顺序节点需要两条分支');child('first');child('second')}
 else if(k==='repeatN'){check(to('body'),'重复节点没有循环体');child('body',n.count);child('after')}
 else if(k==='ifHp'){check(to('yes')||to('no'),'条件没有输出');check(nums.get(src('threshold'))<=100,'HP 阈值不可超过 100%');const [a,b]=visit(to('yes')),[c,d]=visit(to('no'));s+=Math.max(a,c);h+=Math.max(b,d)}
 else if(k==='number')nums.set(id,n.value);
 else if(k==='add'||k==='multiply'){const a=nums.get(src('a')),b=nums.get(src('b')),v=k==='add'?a+b:a*b;check(int(v,0,100000),'运算结果超出范围');nums.set(id,v)}
 else if(k!=='units'){const t=m.get(src('targets'));check(!['attack','damage'].includes(k)||t.side==='enemies','攻击只能选敌人');if(k==='attack')check(nums.get(src('amount'))<=1000,'攻击倍率最多 1000%');check(!['heal','sp'].includes(k)||t.side!=='enemies','恢复生命/技力只能选己方');h=t.limit;child('next')}
 check(s<=128&&h<=64,'单次施放超过 128 步或 64 次写入');active.delete(id);costs.set(id,[s,h]);return [s,h]}
 const [steps,writes]=visit(roots[0].id);check(writes>0,'技能图没有效果');check(costs.size===m.size,'有未接入的节点');return {steps,writes}
}
function emit(w){validate(w);const code=v=>Array.isArray(v)?'{'+v.map(code).join(',')+'}':obj(v)?'{'+Object.entries(v).map(([k,x])=>'['+code(k)+']='+code(x)).join(',')+'}':JSON.stringify(v);
 // All schema strings have already been restricted to identifier / port alphabets.
 return '-- Generated by the local DTNext Skill Graph editor. Data only.\nreturn '+code(w)+'\n'}
function readProject(raw){check(typeof raw==='string'&&raw.length<=65536,'工程超过 64 KiB');const p=JSON.parse(raw);
 const isProject=obj(p)&&own(p,'workflow');if(isProject){exact(p,['workflow','layout','editorFormat']);check(p.editorFormat===1&&obj(p.layout),'不支持的工程版本')}
 const w=isProject?p.workflow:p;const m=shape(w),layout=Object.create(null);
 for(const [i,k] of [...m.keys()].entries()){const v=isProject&&own(p.layout,k)?p.layout[k]:null;layout[k]=Array.isArray(v)&&v.length===2&&int(v[0],0,3200)&&int(v[1],0,2000)?v:[50+(i%4)*245,50+Math.floor(i/4)*185]}
 return {workflow:w,layout}
}
// Derive the trace from the exact graph accepted by the exporter. This is a dry run:
// target selection uses a miniature snapshot; native effects are never evaluated.
const presets={
 recovery:{title:'低血自疗，否则回技', nodes:[
   {id:'start',kind:'cast'}, {id:'check',kind:'ifHp'}, {id:'threshold',kind:'number',value:40},
   {id:'self',kind:'units',side:'self',limit:1,order:'id'}, {id:'hp',kind:'number',value:300},
   {id:'energy',kind:'number',value:5}, {id:'heal',kind:'heal'}, {id:'sp',kind:'sp'}],
   links:[['start','go','check','go'],['threshold','value','check','threshold'],
    ['check','yes','heal','go'],['check','no','sp','go'],['hp','value','heal','amount'],
    ['energy','value','sp','amount'],['self','targets','heal','targets'],['self','targets','sp','targets']],
   layout:{start:[25,28],check:[240,28],threshold:[25,210],self:[240,210],hp:[25,385],
    energy:[240,385],heal:[455,28],sp:[455,210]}},
 burst:{title:'连续两次群攻',nodes:[
   {id:'start',kind:'cast'}, {id:'twice',kind:'repeatN',count:2}, {id:'power',kind:'number',value:120},
   {id:'targets',kind:'units',side:'enemies',limit:3,order:'lowestHp'}, {id:'hit',kind:'attack',damageType:'PHYSICAL'}],
   links:[['start','go','twice','go'],['twice','body','hit','go'],['power','value','hit','amount'],['targets','targets','hit','targets']],
   layout:{start:[25,28],twice:[240,28],power:[25,210],targets:[240,210],hit:[455,28]}}
};
function rehearse(w,hp=35,enemies=3){
 const bounds=validate(w);
 check(int(hp,1,100)&&int(enemies,0,12),'施放者 HP 为 1–100%，敌人数为 0–12');
 const nodes=new Map(w.nodes.map(n=>[n.id,n])),ins=new Map,outs=new Map,trace=[];
 const key=(a,b)=>a+'|'+b;
 for(const [a,o,b,i] of w.links){ins.set(key(b,i),a);outs.set(key(a,o),b)}
 const src=(n,p)=>nodes.get(ins.get(key(n.id,p))),cache=new Map;
 function num(n){
   if(!cache.has(n.id))cache.set(n.id,n.kind==='number'?n.value:
     n.kind==='add'?num(src(n,'a'))+num(src(n,'b')):num(src(n,'a'))*num(src(n,'b')));
   return cache.get(n.id)
 }
 const self={id:1,label:'自己',hp},allies=[self,{id:2,label:'友 A',hp:60},{id:3,label:'友 B',hp:20}];
 const foes=Array.from({length:enemies},(_,i)=>({id:i+1,label:'敌 '+(i+1),hp:100-6*i}));
 let steps=0,writes=0;
 function run(id){
   if(!id)return;
   const n=nodes.get(id),next=p=>run(outs.get(key(id,p)));
   check(++steps<=bounds.steps,'演习步数越界');
   if(n.kind==='cast')return next('go');
   if(n.kind==='sequence'){next('first');return next('second')}
   if(n.kind==='repeatN'){for(let i=0;i<n.count;i++)next('body');return next('after')}
   if(n.kind==='ifHp'){
     const threshold=num(src(n,'threshold')),yes=hp<threshold;
     trace.push({id,text:'生命 '+hp+'% < '+threshold+'%？'+(yes?'是':'否')});
     return next(yes?'yes':'no')
   }
   const t=src(n,'targets'),pool=t.side==='self'?[self]:t.side==='allies'?allies:foes;
   const selected=pool.slice().sort((a,b)=>(t.order==='lowestHp'?a.hp-b.hp:0)||a.id-b.id).slice(0,t.limit);
   writes+=selected.length;check(writes<=bounds.writes,'演习目标数越界');
   const amount=n.kind==='buff'?n.buffId:num(src(n,'amount'));
   const action=n.kind==='attack'?({PHYSICAL:'物理',MAGICAL:'法术',PURE:'真实'})[n.damageType]+' '+amount+'%':
     defs[n.kind][0]+' '+amount;
   trace.push({id,text:action+' · '+(selected.length?selected.map(x=>x.label).join('、'):'无目标，跳过')});
   next('next')
 }
 run(w.nodes.find(n=>n.kind==='cast').id);
 return {steps,writes,trace}
}
return {defs,template,shape,validate,readProject,emit,presets,rehearse}
})();
if(typeof module==='object'&&module.exports)module.exports=SkillGraph;
