'use strict';

let planningCatalog;
const splitValues=s=>s.trim().split(/[\s,，]+/).filter(Boolean);
const buildingRooms={CONTROL:'控制中枢',POWER:'发电站',MANUFACTURE:'制造站',TRADING:'贸易站',DORMITORY:'宿舍',MEETING:'会客室',HIRE:'办公室',TRAINING:'训练室'};
const automaticRooms=Object.keys(buildingRooms).slice(0,5);
const planningFields={
  '招募、好友和商店':[
    ['recruit.durationHours','招募时长（小时）',1,9,'any'],
    ['recruit.minLicenseReserve','保留招募许可',0],['recruit.manualTags','留待手动处理的标签 ID','numbers'],
    ['social.visitFriends','访问好友数量',0,10],['shop.priority','信用商店优先购买','list'],['shop.blacklist','信用商店排除商品','list'],
    ['activityShop.reserve','保留活动代币',0],['activityShop.maxBuys','活动商店购买上限',1],
    ['activityShop.priority','活动商店优先兑换','list'],['activityShop.blacklist','活动商店排除商品','list']
  ],
  '基建排班':[
    ['schedule.auto.enable','自动排班',false],
    ['schedule.auto.goal','产出目标',{balanced:'均衡',lmd:'龙门币',gold:'赤金',record:'作战记录',orundum:'合成玉'}],
    ['schedule.auto.drones','无人机分配',{auto:'自动',off:'关闭',trading:'贸易站',manufacture:'制造站'}],
    ['schedule.auto.thresholdMorale','换下的心情阈值',0,24,0.1],['schedule.auto.maxWorkHoursPerDay','每日工时上限',1,24],
    ['schedule.auto.horizonHours','预览未来小时数',0,168],['schedule.timezone','时区偏移（小时）',-12,14,0.25],
    ['schedule.auto.ratio.lmd','龙门币权重',0,null,'any'],['schedule.auto.ratio.record','作战记录权重',0,null,'any'],
    ['schedule.auto.ratio.orundum','合成玉权重',0,null,'any']
  ],
  '养成目标与库存':[
    ['battlePlan.growth.strategy','材料获取策略',{'min-ap':'最少理智','direct-first':'直接掉落优先'}],
    ['battlePlan.growth.maxStages','推荐关卡上限',1],['battlePlan.growth.execute.maxActions','养成动作上限',1],
    ['battlePlan.growth.autoRemoveCompleted','移除已达成目标',true],['battlePlan.growth.includeDailyStages','资源关',false],
    ['battlePlan.growth.includeActivities','限时活动',true],['battlePlan.growth.expandCrafting','按配方展开',true],
    ['battlePlan.growth.execute.levelUp','允许升级',true],['battlePlan.growth.execute.evolve','允许精英化',true],
    ['battlePlan.growth.execute.skill','允许升级技能',true],['battlePlan.growth.execute.mastery','允许专精',true],
    ['battlePlan.growth.execute.craft','允许加工',true],['battlePlan.growth.execute.buyChipCatalyst','允许购买芯片助剂',true],
    ['battlePlan.growth.execute.manufactureChips','允许制造双芯片',true]
  ],
  '作战录像与 MAA 作业':[
    ['battlePlan.deriveBattleData','从录像提取战斗统计',true],['battlePlan.simulateBattleData','模拟战斗',true],
    ['battlePlan.native.enabled','严格重放录像',false],['battlePlan.native.fallback','严格重放失败时回退',true],
    ['battlePlan.native.experimental','允许实验关卡',false],['battlePlan.native.stages','严格重放关卡 ID','list'],
    ['battlePlan.maxWaitSeconds','作战等待上限（秒）',1],['battlePlan.copilot.maaLink','MAA 作业链接','text'],
    ['battlePlan.copilot.file','本地作业文件','text'],['battlePlan.copilot.coordinates','坐标顺序',{auto:'自动','row-col':'行、列','col-row':'列、行'}]
  ],
  '集成战略':[
    ['roguelike.theme','主题 ID','text'],['roguelike.playMode','玩法',{exp:'等级',investment:'投资',collectible:'开局',collapse:'坍缩范式',monthly:'月度小队',deep:'深入调查'}],
    ['roguelike.strategy','路线策略',{battle:'作战',fast:'快速推进'}],['roguelike.modeGrade','难度',0],['roguelike.maxRuns','最大局数',1,10],
    ['roguelike.maxSteps','每局步数上限',10,1000],['roguelike.levelTarget','等级目标',0],['roguelike.investTarget','投资目标',0],
    ['roguelike.investReserveGold','保留源石锭',0],['roguelike.predefinedId','预设 ID','text'],['roguelike.band','分队 ID','text'],
    ['roguelike.stopWhen','停止条件',{any:'达成任一目标',all:'达成全部目标'}],
    ['roguelike.battleFree','黑流树海无战斗路线',false],['roguelike.battleFreeBankToMax','无战斗存款至上限',false],
    ['roguelike.abandonExisting','放弃已有对局',false],['roguelike.stopAtFinalBoss','最终首领前停止',false]
  ],
  '保全派驻':[
    ['tower.towerId','保全区域 ID','text'],['tower.isHard','困难模式',false],['tower.squadSize','编队人数',1],
    ['tower.maxActions','动作上限',1],['tower.retryTimes','重试次数',0],['tower.sweep.enabled','使用扫荡',false],
    ['tower.sweep.itemId','扫荡消耗道具 ID','text'],
    ['tower.drops','优先掉落','list'],['tower.blacklist','排除掉落','list'],['tower.plan.file','本地保全作业文件','text']
  ]
};
function setting(config,[key,label,type,max,step]){
  const value=getPath(config,key);
  const id=`data-setting="${key}"`;
  if(typeof type==='boolean'){
    return `<label class="choice check"><input type="checkbox" ${id}${checked(value??type)}>${esc(label)}</label>`;
  }
  if(typeof type==='object'){
    const choices={'':'默认',...type};
    if(value!=null&&!Object.hasOwn(choices,value))choices[value]=String(value);
    return `<label>${esc(label)}<select ${id}>${options(choices,String(value??''))}</select></label>`;
  }
  const number=typeof type==='number';
  const attrs=number?`min="${type}" ${max==null?'':`max="${max}"`} step="${step??1}"`:`data-kind="${type}"`;
  const text=Array.isArray(value)?value.join(', '):value??'';
  return field(key,label,text,number?'number':'text',id+' '+attrs);
}
function targetRow(kind,row={},index=''){
  const op=kind==='goals';
  const id=op?'charId':'itemId';
  const choices=op?'characters':'items';
  const master=Array.isArray(row.mastery)?row.mastery.join(', '):row.mastery;
  return `<div class="goal" data-index="${index}">
    <div class="between"><label>${op?'干员':'材料'}<input name="${id}" list="pick-${choices}" data-lookup="${choices}" value="${esc(row[id])}" placeholder="名称或 ID" autocomplete="off"></label>
      <small data-name></small><button type="button" data-drop>移除</button></div>
    ${op?`<div class="grid goal-values">
      ${field('elite','精英阶段',row.elite,'number','min="0" max="2"')}
      ${field('level','目标等级',row.level,'number','min="1" max="90"')}
      ${field('skillLevel','技能等级',row.skillLevel,'number','min="1" max="7"')}
      ${field('mastery','专精',master,'text','placeholder="如 3 或 0,3,0"')}
    </div>`:field('count','目标库存',row.count,'number','min="0"')}</div>`;
}
function targetGroup(config,kind){
  const goals=kind==='goals';
  const list=goals?config.battlePlan?.growth?.goals:config.battlePlan?.stockTarget;
  return `<div class="stack"><div class="between"><h3>${goals?'干员养成':'库存目标'}</h3>
    <button type="button" data-add="${kind}">＋ 添加${goals?'干员':'材料'}</button></div>
    <div class="goals" data-targets="${kind}">${(list||[]).map((row,i)=>targetRow(kind,row,i)).join('')}</div></div>`;
}
function planFields(config){
  const extra=title=>{
    if(title==='基建排班'){
      const list=config.schedule?.auto?.include;
      const used=list?.length?list:automaticRooms;
      return `<h3>参与自动排班的设施</h3><div class="task-list">${Object.entries(buildingRooms).map(([id,label])=>choice(id,label,'','room',used.includes(id))).join('')}</div>
        <small>选择自动排班时，打开“基建换班”才会调整进驻人员。权重留空时使用产出目标。固定换班表可在完整配置中填写 schedule.plans。</small>`;
    }
    if(title==='养成目标与库存')return `${targetGroup(config,'goals')}${targetGroup(config,'stock')}
      <small>未填写的养成项保持当前值。单个专精数值应用于全部技能，多个数值按技能顺序填写。养成执行、库存合成和理智作战分别在任务开关中启用。</small>`;
    if(title==='作战录像与 MAA 作业')return `<p>严格重放默认仅支持 1-7。Rust 模拟使用半秒步长，部分机制存在近似。作业链接和本地文件二选一。</p>`;
    if(title==='集成战略')return `<p>启用自动探索后，确认玩法和主题再正式运行。无战斗存款至上限会选择黑流树海投资路线。</p>`;
    return '<small>多个值用逗号分隔，留空沿用默认配置。</small>';
  };
  return `<div class="hint stack"><div class="row"><label for="lookup-stage">查找关卡</label><input type="text" id="lookup-stage" data-lookup="stages" list="pick-stages" placeholder="输入关卡名或编号" autocomplete="off"><button type="button" id="append-stage">加入刷取顺序</button></div><small data-name>已添加的关卡可在“子任务与资源用量”中修改。</small></div>
    ${['characters','items','stages'].map(k=>`<datalist id="pick-${k}"></datalist>`).join('')}
    ${Object.entries(planningFields).map(([title,rows])=>`<details><summary>${title}</summary><div class="stack">
      <div class="grid3">${rows.map(x=>setting(config,x)).join('')}</div>${extra(title)}</div></details>`).join('')}`;
}

function readId(input){
  const value=input.value.trim();
  if(!value)return '';
  const data=planningCatalog?.[input.dataset.lookup]||{};
  if(Object.hasOwn(data,value))return value;
  const matches=Object.keys(data).filter(id=>data[id]===value||(input.dataset.lookup==='stages'&&data[id].split(' ')[0]===value));
  if(matches.length>1)throw Error(value+' 有多个匹配项，请从列表选择 ID');
  if(matches.length)return matches[0];
  if(!/^[a-z0-9_:-]+$/i.test(value))throw Error('找不到“'+value+'”，请选择列表中的 ID');
  return value;
}
function readTargets(form,config,kind){
  const goals=kind==='goals';
  const path=goals?'battlePlan.growth.goals':'battlePlan.stockTarget';
  const existing=getPath(config,path)||[];
  const list=[];
  for(const row of $$(`[data-targets="${kind}"] .goal`,form)){
    const entry={...existing[row.dataset.index]};
    const key=goals?'charId':'itemId';
    entry[key]=readId($('[data-lookup]',row));
    if(!entry[key])throw Error(goals?'请填写目标干员':'请填写库存材料');
    for(const field of $$('input[type=number]',row)){
      if(!field.value)delete entry[field.name];
      else if(!field.checkValidity())throw Error('请检查养成或库存目标数值');
      else entry[field.name]=field.valueAsNumber;
    }
    if(goals){
      const mastery=splitValues($('input[name=mastery]',row).value);
      if(mastery.length>3||mastery.some(v=>!/^[0-3]$/.test(v)))throw Error('专精需要 1 至 3 个 0 到 3 的整数');
      if(!mastery.length)delete entry.mastery;
      else entry.mastery=mastery.length===1&&!Array.isArray(entry.mastery)?+mastery[0]:mastery.map(Number);
      if(!['mastery','elite','level','skillLevel'].some(k=>entry[k]!=null))throw Error('请为 '+entry.charId+' 设定目标');
    }else if(entry.count==null)throw Error('请填写目标库存数量');
    list.push(entry);
  }
  if(list.length||existing.length)putPath(config,path,list);
}
function readPlanning(form,config){
  for(const input of $$('[data-setting]',form)){
    const key=input.dataset.setting;
    let value=input.value.trim();
    if(input.type==='checkbox'){
      if(input.checked===input.defaultChecked)continue;
      value=input.checked;
    }else if(!value){
      if(getPath(config,key)===undefined)continue;
      value=undefined;
    }else if(input.type==='number'){
      if(!input.checkValidity())throw Error('请检查 '+input.closest('label').textContent+' 的数值');
      value=input.valueAsNumber;
    }else if(['list','numbers'].includes(input.dataset.kind)){
      value=splitValues(value);
      if(input.dataset.kind==='numbers'){
        if(value.some(x=>!/^\d+$/.test(x)))throw Error('请以逗号分隔多个标签数字 ID');
        value=value.map(Number);
      }
    }
    putPath(config,key,value);
  }
  const rooms=selected(form,'room');
  if($$('input[name=room]',form).some(el=>el.checked!==el.defaultChecked)){
    if(!rooms.length)throw Error('请选择至少一种参与换班的设施');
    putPath(config,'schedule.auto.include',rooms);
  }
  readTargets(form,config,'goals');
  readTargets(form,config,'stock');
}
function previewTools(){
  return `<details><summary>离线预览</summary><div class="stack"><p>可载入玩家 JSON 或含 user 的快照。留空时使用本次服务运行期间已同步的账号数据。只在本机计算，不登录、不保存快照、不消耗资源。</p>
    <label>本地快照<input type="file" name="snapshot" accept=".json,application/json"></label>
    <details><summary>或直接粘贴快照</summary><label>玩家数据 JSON<textarea name="snapshotText" autocomplete="off" spellcheck="false" rows="4" placeholder='{"user":{"troop":{},"building":{}}}'></textarea></label></details>
    <div class="row"><button type="button" data-preview="building">预览基建排班</button><button type="button" data-preview="growth">预览养成和刷取</button></div>
    <div id="plan-preview" aria-live="polite"></div></div></details>`;
}
function bindPlanning(form,account,initial){
  const f=form.elements;
  const lookup=input=>{
    const values=planningCatalog?.[input.dataset.lookup];
    if(!values)return;
    const term=input.value.trim().toLowerCase();
    const list=$(`#pick-${input.dataset.lookup}`,form);
    const options=[];
    for(const [key,label] of Object.entries(values)){
      if(!term||key.toLowerCase().includes(term)||label.toLowerCase().includes(term)){
        options.push(`<option value="${esc(key)}">${esc(label)}</option>`);
        if(options.length>=36)break;
      }
    }
    list.innerHTML=options.join('');
    const note=$('[data-name]',input.closest('.hint,.goal'));
    note.textContent=Object.hasOwn(values,input.value)?values[input.value]:
      input.dataset.lookup==='stages'?(f.stages.value?'刷取顺序　'+f.stages.value:'已添加的关卡可在“子任务与资源用量”中修改。'):'';
  };
  const bindRows=parent=>{
    for(const b of $$('[data-drop]',parent))b.onclick=()=>b.closest('.goal').remove();
    for(const input of $$('[data-lookup]',parent)){
      input.oninput=input.onfocus=()=>lookup(input);
      lookup(input);
    }
  };
  bindRows(form);
  if(!planningCatalog)api('meta/planning').then(data=>{
    planningCatalog=data;
    if(form.isConnected)for(const input of $$('[data-lookup]',form))lookup(input);
  }).catch(fail);
  for(const b of $$('[data-add]',form))on(b,()=>{
    const parent=$(`[data-targets="${b.dataset.add}"]`,form);
    parent.insertAdjacentHTML('beforeend',targetRow(b.dataset.add));
    bindRows(parent.lastElementChild);
    $('input',parent.lastElementChild).focus();
  });
  on($('#append-stage',form),()=>{
    const search=$('[data-lookup=stages]',form);
    const id=readId(search);
    if(!id)throw Error('请先选择关卡');
    const list=[...new Set([...splitValues(f.stages.value),id])];
    f.stages.value=list.join(', ');
    search.value='';
    $('[data-name]',search.closest('.hint')).textContent='刷取顺序　'+f.stages.value;
  });
  for(const b of $$('[data-preview]',form))on(b,async()=>{
    const out=$('#plan-preview',form);
    out.textContent='正在分析…';
    try{
      const config=f.useJson.checked?JSON.parse(f.config.value):formConfig(form,initial);
      config.region=f.region.value;
      const file=f.snapshot.files[0];
      const pasted=f.snapshotText.value.trim();
      if(file&&pasted)throw Error('请选择文件或粘贴快照，二者只需一项');
      if(!file&&!pasted&&!account)throw Error('添加新账号时请选择或粘贴本地快照');
      let playerData;
      if(file||pasted){
        try{playerData=JSON.parse(file?await file.text():pasted);}
        catch{throw Error('快照格式错误，请提供完整 JSON');}
        if(!playerData||Array.isArray(playerData)||typeof playerData!=='object')throw Error('快照需要 JSON 对象');
      }
      const r=await api('preview',{accountId:account?.id,kind:b.dataset.preview,config,playerData});
      const from={file:'本地快照',profile:'最近同步 · '+date(r.syncedAt),skland:'森空岛 · '+date(r.syncedAt),live:'当前实时会话'};
      out.innerHTML=`<p>${esc(from[r.source])}　当前配置预览，未执行任何操作</p>${report(r.report)}`;
      for(const el of $$('section > details',out))if(!$('.skipped',el))el.open=true;
      $('.form-error',form).textContent='';
    }catch(e){out.textContent=e.message;throw e;}
  });
}
