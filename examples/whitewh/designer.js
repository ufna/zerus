"use strict";
// This file has no bridge. The only output is a local, human-reviewed JSON proposal.
const $ = id => document.getElementById(id);
const plan = JSON.parse($("data").textContent);
const roles = plan.roles.map(r => r.label);
const lanes = () => tasks.some(task => task.owner === null) ? [...roles, null] : roles;
const phases = plan.phases;
const originals = plan.tasks;
const drafts = phases.map((p, i) => p.state === "Draft" ? i + 1 : 0).filter(Boolean);
let tasks = originals.slice();
let current = (tasks.find(t => status(t) === "attention") || tasks.find(t => t.state === "Draft") || tasks[0])?.id;
let zoom = 1, automatic = true, saved = true, bounds, criticalPath;
const undo = [];
const element = (parent, tag, content, cls) => {
  const node = document.createElement(tag);
  if (content !== undefined) node.textContent = content;
  if (cls) node.className = cls;
  parent.append(node);
  return node;
};
const button = (parent, label, handler, cls) => {
  const b = element(parent, "button", label, cls);
  b.onclick = handler;
  return b;
};
const style = (node, props) => Object.assign(node.style, props);
const px = n => n + "px";
const pressed = id => $(id).getAttribute("aria-pressed") === "true";
function toggle(id, value = !pressed(id)) {
  $(id).setAttribute("aria-pressed", String(value));
}
function status(t) {
  if (t.state === "Accepted") return "accepted";
  if (t.state === "Draft") return "draft";
  if (/Held|Build review|Broker evidence|Your decision|missing|unknown/.test(t.state)) return "attention";
  if (/Wait|Ready|Output/.test(t.state)) return "queued";
  return "active";
}
/*PROFILE_JS*/
const content = t => t ? { title: t.title, deps: t.deps, minutes: t.minutes } : null;
const changed = t => JSON.stringify(content(t)) !== JSON.stringify(content(originals[t.id - 1]));
function proposal() {
  const {generation, project, program, revision} = plan;
  return { format: "whitewh.draft/1", generation, project, program, revision,
    changes: tasks.filter(changed).map(t => ({ id: t.id, phase: t.phase,
      before: content(originals[t.id - 1]), after: content(t) })) };
}
function drawSummary(analysis) {
  $("snapshot").textContent = "Offline   /   Rev " + plan.revision;
  $("team").textContent = plan.team + "   /   " + plan.state;
  $("goal").textContent = plan.goal || "Team plan";
  $("phases").replaceChildren();
  phases.forEach((phase,i) => {
    const tag = element($("phases"), "span");
    element(tag,"b","P" + (i + 1));
    tag.append(phase.name + "  /  " + phase.state);
    if (i) tag.append(phase.barrier ? "  /  Barrier" : "  /  Parallel");
  });
  const done = tasks.filter(t => t.state === "Accepted").length;
  $("metrics").replaceChildren();
  const values = [["Accepted",done+" / "+tasks.length],["Returned",plan.returns],
    ["Waves",analysis.peak],["Critical path",analysis.duration+" min"]];
  values.forEach(([label,value],i) => {
    const box = element($("metrics"),"div",undefined,"metric");
    element(box,"small",label);
    element(box,"strong",value);
    if (!i) progress(box,done, tasks.length);
    if (i===3) box.title = "Estimates including phase barriers. " + analysis.chain.map(n => "#"+n).join(" → ");
  });
}
function progress(parent,value,total) {
  const bar = element(parent,"div",undefined,"track");
  element(bar,"i").style.width = (100 * value / Math.max(1,total)) + "%";
}
function select(n, reveal = false) {
  const keyboard = document.activeElement?.classList.contains("card");
  current = n;
  graph();
  inspect();
  for (const row of $("times").querySelectorAll("button")) row.setAttribute("aria-pressed",String(row.id==="time-"+n));
  if (keyboard) $("task-"+n)?.focus({preventScroll:true});
  if (reveal) $((pressed("time")?"time-":"task-")+n)?.scrollIntoView({block:"nearest",inline:"center"});
}
function update(task) {
  undo.push(tasks);
  if (undo.length > 64) undo.shift();
  tasks = tasks.slice();
  tasks[task.id-1] = task;
  current = task.id;
  saved = false;
  render();
  $((pressed("time")?"time-":"task-")+current)?.scrollIntoView({block:"nearest",inline:"nearest"});
}
function matches(t) {
  const query=$("search").value.trim().toLowerCase();
  return ("#"+t.id+" "+t.title).toLowerCase().includes(query);
}
function graph() {
  const {waves, peak, chain} = criticalPath;
  const nodes = $("nodes"), svg = $("edges");
  nodes.replaceChildren();
  svg.replaceChildren();
  const width=184, height=106, pitch=244, left=118, top=51, gap=26;
  const positions = new Map(), routes = [];
  let y=top;
  for (const role of lanes()) {
    const members = tasks.filter(t => t.owner === role);
    if (!members.length) continue;
    const counts = new Map();
    const row = element(nodes,"div",undefined,"lane");
    const label = element(row,"div");
    element(label,"small",role === null ? "New tasks" : "Slot " + (roles.indexOf(role)+1));
    element(label,"strong",role ?? "Unassigned");
    element(label,"small",members.reduce((sum,t) => sum + t.minutes,0) + " min");
    for (const t of members) {
      const col = waves.get(t.id)-1, level = counts.get(col) || 0;
      counts.set(col,level+1);
      positions.set(t.id, {x:left+col*pitch,y:y+gap+level*(height+16),level,col});
    }
    const size = Math.max(...counts.values())*(height+16)+gap*2-16;
    style(row,{top:px(y),height:px(size)});
    y += size;
  }
  bounds = { width:left + Math.max(1,peak)*pitch - 24, height:y+12 };
  style($("scene"),{width:px(bounds.width),height:px(bounds.height)});
  for (let i=0;i<peak;i++) {
    const label=element(nodes,"div","Wave "+String(i+1).padStart(2,"0"),"wave");
    label.style.left=px(left+i*pitch-14);
  }
  if (!tasks.length) {
    const p=element(nodes,"p","This plan is empty. Add a task to begin.");
    style(p,{padding:"24px"});
  }
  const heat=pressed("heat"), legend=$("heatScale");
  legend.hidden=!heat;
  const peakWork=Math.max(-1,...measurements.map(t=>t.work ?? -1));
  if (heat) {
    legend.textContent=peakWork<0?"No finished Work recorded":"Elapsed Work  0s";
    if (peakWork>0) {
      element(legend,"i");
      legend.append(elapsed(peakWork));
    }
  }
  const direct = (a,b) => tasks[b-1].deps.includes(a);
  for (const t of tasks) {
    const p = positions.get(t.id);
    const buttonNode = button(nodes,"",()=>select(t.id),"card "+status(t));
    buttonNode.id = "task-"+t.id;
    buttonNode.title = t.title + " / " + t.state + " / " + t.route;
    buttonNode.setAttribute("aria-pressed",String(t.id===current));
    const work=measurements[t.id-1]?.work;
    const label=heat?"Work "+elapsed(work):t.minutes+" min";
    if (heat && work!=null) buttonNode.classList.add("heat-"+Math.min(4,Math.floor(5*work/Math.max(1,peakWork))));
    buttonNode.setAttribute("aria-label", "#"+t.id+" "+t.title+", "+t.state+", "+(t.owner ?? "Unassigned")+", "+label);
    buttonNode.classList.toggle("edited",changed(t));
    buttonNode.classList.toggle("dim",t.id!==current && ((pressed("finished") && t.state==="Accepted") || !matches(t)));
    style(buttonNode,{left:px(p.x),top:px(p.y),width:px(width),height:px(height)});
    const header=element(buttonNode,"span",undefined,"row");
    element(header,"span","#"+t.id);
    element(header,"span",undefined,"grow");
    element(header,"span",t.state,"status");
    element(buttonNode,"strong",t.title);
    const line=element(buttonNode,"span",undefined,"row");
    element(line,"span","P"+t.phase+(heat?"":"  /  "+t.pipeline));
    element(line,"span",undefined,"grow");
    element(line,"span",label,heat?"heat-value":"");
    let deps=t.deps;
    const index=chain.indexOf(t.id), prev=chain[index-1];
    if (pressed("critical") && prev && !deps.includes(prev)) deps=[...deps,prev];
    deps.forEach((d,i)=>{
      const start=positions.get(d);
      const x=start.x+width, a=start.y+height/2, z=p.x-1;
      const b=p.y+height/2+(i-(deps.length-1)/2)*8;
      const critical=pressed("critical") && d===prev;
      const lit=d===current || t.id===current;
      const color=critical?"#ffcd80":lit?"#74e3be":"#5f7591";
      const dx=21+((d+t.id)%5)*4, tail=z-17-i*2;
      let path;
      if (p.col-start.col===1) {
        const mid=x+dx;
        path="M"+x+" "+a+" H"+(mid-12)+" Q"+mid+" "+a+" "+mid+" "+(a+Math.sign(b-a)*Math.min(12,Math.abs(b-a)/2))+
          " V"+(b-Math.sign(b-a)*Math.min(12,Math.abs(b-a)/2))+" Q"+mid+" "+b+" "+(mid+12)+" "+b+" H"+z;
      } else {
        const track=p.y-8-(i%4)*3;
        path="M"+x+" "+a+" H"+(x+dx)+" V"+track+" H"+tail+" V"+b+" H"+z;
      }
      routes.push({path,z,b,color,lit,critical,hidden:!direct(d,t.id)});
    });
  }
  for(const item of routes.sort((a,b)=>a.critical-b.critical || a.lit-b.lit)) {
    const {path,z,b,color,lit,critical,hidden}=item;
    const edge=document.createElementNS(svg.namespaceURI,"path");
    edge.setAttribute("d",path);
    edge.setAttribute("fill","none");
    edge.setAttribute("stroke",color);
    edge.setAttribute("stroke-width",critical||lit?"2.15":"1.45");
    edge.setAttribute("stroke-linejoin","round");
    if (hidden) edge.setAttribute("stroke-dasharray","5 4");
    const arrow=document.createElementNS(svg.namespaceURI,"path");
    arrow.setAttribute("d","M"+z+" "+b+" l-7 -4 v8 z");
    arrow.setAttribute("fill",color);
    svg.append(edge,arrow);
  }
  $("edgeCount").textContent=tasks.reduce((n,t)=>n+t.deps.length,0)+" links";
  scale();
}
function scale() {
  const vp=$("viewport");
  if (automatic && vp.clientWidth) zoom=Math.min(1.1, vp.clientWidth/bounds.width, vp.clientHeight/bounds.height);
  zoom=Math.max(.48,Math.min(1.6,zoom));
  $("scene").style.zoom=String(zoom);
  $("fit").textContent=Math.round(zoom*100)+"%";
}
function load() {
  const area=$("workload");
  area.replaceChildren();
  element(area,"h2","Work by owner");
  element(area,"p","Planned time covers work. Finished stages include checks and waiting in the original snapshot.");
  const owners=lanes();
  const sums=owners.map(role=>tasks.filter(t=>t.owner===role).reduce((sum,t)=>sum+t.minutes,0));
  owners.forEach((role,i)=>{
    const row=element(area,"article");
    const caption=element(row,"div",undefined,"row");
    element(caption,"strong",role ?? "Unassigned");
    element(caption,"span",undefined,"grow");
    element(caption,"strong",sums[i]+" min");
    progress(row,sums[i],Math.max(...sums));
    element(row,"small",role === null ? "The team assigns new tasks when you import the draft." :
      plan.roles[i].value.replace(/^.*? planned, /,"").replace(/^1 finished stages/,"1 finished stage"));
    const list=element(row,"div");
    for (const t of tasks.filter(t=>t.owner===role)) button(list,"#"+t.id+" "+t.title,()=>select(t.id));
  });
  element(area,"h3","Estimated critical path");
  for (const n of criticalPath.chain) button(area,"#"+n+" "+tasks[n-1].title,()=>select(n));
  element(area,"p","A dashed connection marks the longest wait across a phase barrier. Output locks and resource contention are excluded.");
}
const elapsed = n => n==null ? "—" : [
  n>=3600 && Math.floor(n/3600)+"h",
  n%3600>=60 && Math.floor(n%3600/60)+"m",
  (n%60!==0 || n===0) && n%60+"s"
].filter(Boolean).join(" ");
const category = span => span.slot===0 ? "gates" : span.kind==="work" ? "work" : "checks";
const stageName = span => span.kind[0].toUpperCase()+span.kind.slice(1)+" A"+span.attempt;
const spanTime = span => span.unavailable ? "Unavailable" : span.seconds==null ? "Pending" : elapsed(span.seconds);
// A total of zero is meaningful only if we measured a finished stage.
// Timings belong to the snapshot. Offline edits never create history.
const measurements=originals.map(t=>{
  const timing=t.timing;
  const ended=(timing?.spans ?? []).filter(s=>Number.isSafeInteger(s.seconds) && s.seconds>=0);
  const value=key=>ended.some(s=>category(s)===key) ? timing[key] : null;
  const work=value("work");
  const peak=ended.reduce((best,s)=>!best || s.seconds>best.seconds?s:best,null);
  const retried=ended.some(s=>s.kind==="work" && s.attempt<t.attempt);
  return {work,checks:value("checks"),gates:value("gates"),peak,longest:peak?.seconds,
    over:work==null?null:work-t.minutes*60,rework:retried?timing.rework:null};
});
const inPhase = t => $("timePhase").value==="0" || t.phase===Number($("timePhase").value);
function inspectTime(id) {
  select(id);
  if (matchMedia("(max-width:860px)").matches) $("inspector").focus();
}
function pathLinks(area,label,chain) {
  const line=element(area,"div",undefined,"path-links");
  element(line,"small",label);
  chain.forEach((id,i)=>{
    if (i) line.append("→");
    const b=button(line,"#"+id,()=>inspectTime(id));
    b.title=tasks[id-1].title;
    b.setAttribute("aria-label","#"+id+" "+b.title);
  });
}
function memberLane(area,member,windowSeconds) {
  const {name,runs,estimate,work,checks}=member;
  const line=element(area,runs.length?"details":"div",undefined,"member-lane");
  const row=element(line,runs.length?"summary":"div");
  const title=element(row,"span");
  element(title,"strong",name);
  if (estimate) element(title,"small",elapsed(estimate*60)+" assigned");
  const track=element(row,"span",undefined,"intervals");
  track.setAttribute("aria-hidden","true");
  if (windowSeconds) for (const s of runs) {
    const mark=element(track,"i",undefined,category(s));
    style(mark,{left:100*s.offset/windowSeconds+"%",width:100*s.seconds/windowSeconds+"%"});
    mark.title="#"+s.task+"  "+stageName(s)+"  /  "+spanTime(s);
  }
  const totals=element(row,"span",undefined,"member-time");
  for (const [label,n] of [["Work",work],["Checks",checks],["Gates",member.gates]]) {
    if (n!=null) element(totals,"span",label+"  "+elapsed(n),label.toLowerCase());
  }
  if (runs.some(s=>s.seconds==null)) element(totals,"small","Incomplete","pending");
  if (!runs.length) element(totals,"small","No recorded stage");
  for (const s of runs) {
    const start=s.offset==null?"":"  /  +"+elapsed(s.offset);
    button(line,"#"+s.task+"  "+stageName(s)+start+"  /  "+spanTime(s)+"  /  "+s.state,()=>inspectTime(s.task));
  }
}
function phaseDetails(area,info) {
  const {planned,measured,window:period,gates,rework,gaps,longestCheck}=info;
  pathLinks(area,"Planned",planned.chain);
  if (measured) pathLinks(area,"Measured",measured.chain);
  else element(area,"p","The measured path needs finished spans for every task and all tasks accepted.");
  const cost=element(area,"div",undefined,"phase-cost");
  for (const [label,n] of [["Rework",rework],["Gates",gates],["Gaps between stages",gaps]]) {
    const cell=element(cost,"div");
    element(cell,"small",label);
    element(cell,"strong",elapsed(n));
  }
  if (longestCheck) {
    const cell=button(cost,"",()=>inspectTime(longestCheck.task));
    element(cell,"small","Longest check  /  #"+longestCheck.task);
    element(cell,"strong",stageName(longestCheck)+"  "+elapsed(longestCheck.seconds));
  }
  element(area,"h3","Recorded stages by member");
  element(area,"p",period==null?"No complete timeline. Open a member for recorded stages.":
    elapsed(period)+" from first stage to last finish. Gaps may include other work outside this phase.");
  for (const member of info.members) memberLane(area,member,period);
  if (info.gateRuns.length) memberLane(area,{name:"Gates",runs:info.gateRuns,gates},period);
  element(area,"p","Estimates use current assignments. Recorded time follows each slot and includes waits. Work on earlier attempts counts as rework.");
}
function phaseStats() {
  const area=$("phaseStats"), pick=$("timePhase"), selected=Number(pick.value);
  area.replaceChildren();
  if (tasks.some(t=>inPhase(t) && t.timing?.incomplete)) {
    element(area,"p","Some stages are missing or out of order. Recorded samples remain visible. Incomplete paths have no final measurement.");
  }
  element(area,"p","Critical paths stay within each phase. Work on path totals the recorded Work on the planned chain. The longest measured chain includes checks and gates.");
  phases.forEach((phase,i)=>{
    if (selected && selected!==i+1) return;
    const info=phaseProfile(tasks,phases,i+1,roles);
    const row=selected?element(area,"div",undefined,"phase-line"):button(area,"",()=>{
      pick.value=String(i+1);
      pick.onchange();
      pick.focus();
    },"phase-line");
    const title=element(row,"span");
    element(title,"strong","P"+(i+1)+"  "+phase.name);
    element(title,"small",info.accepted+" / "+info.total+" accepted"+(selected?"":"  /  Inspect"));
    const planned=info.total?info.planned.duration*60:null;
    const stats=[["Planned path",planned],["Work on path",info.workOnPath],["Measured path",info.measured?.duration]];
    for (const [label,n] of stats) {
      const cell=element(row,"span");
      element(cell,"small",label);
      element(cell,"strong",elapsed(n),label==="Work on path" && n>planned?"over":"");
    }
    if (selected && info.total) phaseDetails(area,info);
  });
  element(area,"p","A dash means no applicable measurement. A recorded zero appears as 0s.");
}
function profile() {
  const area=$("times"), key=$("rank").value;
  const rows=tasks.filter(inPhase).filter(matches).map(t=>({t,...measurements[t.id-1]}));
  rows.sort((a,b)=>(b[key] ?? -Infinity)-(a[key] ?? -Infinity) || a.t.id-b.t.id);
  area.replaceChildren();
  if (!rows.length) {
    element(area,"p",tasks.length?"No matching tasks. Try a different title or number.":"This plan has no tasks yet.");
    return;
  }
  const totals=element(area,"div",undefined,"time-totals");
  for (const [field,label] of [["work","Work"],["checks","Checks"],["gates","Gates"]]) {
    const values=rows.map(row=>row[field]).filter(n=>n!=null);
    const item=element(totals,"span",label,field);
    element(item,"strong",elapsed(values.length?values.reduce((a,b)=>a+b):null));
  }
  const pending=rows.reduce((n,row)=>n+(row.t.timing?.pending ?? 0),0);
  if (pending) element(totals,"span",pending+" pending","pending");
  if (!rows.some(row=>row.peak)) element(area,"p","No finished spans here. Export again after a stage finishes.");
  const headings=element(area,"div",undefined,"time-grid time-labels");
  const labels=["Task","Work / Est.","Checks","Gates","Rework","Longest"];
  for (const label of labels) element(headings,"span",label);
  for (const {t,work,checks,gates,rework,peak,longest,over} of rows) {
    const row=button(area,"",()=>inspectTime(t.id),"time-grid time-row");
    row.id="time-"+t.id;
    row.setAttribute("aria-pressed",String(t.id===current));
    const title=element(row,"span",undefined,"time-task");
    element(title,"strong","#"+t.id+"  "+t.title);
    const meta=element(title,"small","P"+t.phase+"  /  "+(t.owner ?? "Unassigned"));
    if (t.timing?.pending) element(meta,"span","  /  Pending","pending");
    const estimate=t.minutes*60;
    [work,checks,gates,rework,longest].forEach((value,i)=>{
      const cell=element(row,"span",undefined,"time-cell");
      element(cell,"small",labels[i+1],"time-label");
      const display=element(cell,"span",elapsed(value));
      if (i===0) {
        element(display,"small"," / "+elapsed(estimate));
        if (value!=null) {
          cell.classList.toggle("over",over>0);
          progress(cell,value,Math.max(value,estimate));
          cell.title=over===0?"Matched estimate":elapsed(Math.abs(over))+(over>0?" over estimate":" under estimate");
          if (key==="over") element(cell,"small",cell.title);
        }
      }
      if (i===4 && peak) element(cell,"small",stageName(peak));
    });
  }
}
function spans(area,t) {
  if (!t.timing?.spans.length) return;
  const details=element(area,"details",undefined,"spans");
  details.open=pressed("time") || pressed("heat");
  element(details,"summary","Elapsed stages including waits");
  const {longest}=measurements[t.id-1];
  for (const span of t.timing.spans) {
    const row=element(details,"div",undefined,category(span));
    const line=element(row,"div",undefined,"row");
    element(line,"strong",stageName(span));
    element(line,"span",spanTime(span));
    const role=span.slot?roles[span.slot-1]:"Gate";
    element(row,"small",role+"  /  "+span.state);
    if (span.seconds!=null) progress(row,span.seconds,longest);
  }
}
function field(parent,label,value,type="text") {
  const box=element(parent,"label",label);
  const input=element(box,"input");
  input.type=type;
  input.value=value;
  return input;
}
function form(parent,t) {
  const title=field(parent,"Assignment",t.title);
  const minutes=field(parent,"Estimate in minutes",t.minutes,"number");
  minutes.min=1; minutes.max=1440;
  const earlier=tasks.filter(p=>p.id<t.id && p.phase<=t.phase);
  const boxes=[];
  if (earlier.length) {
    element(parent,"h3","Prerequisites");
    const list=element(parent,"div",undefined,"dependencies");
    for (const p of earlier) {
      const label=element(list,"label");
      const check=element(label,"input");
      check.type="checkbox";
      check.checked=t.deps.includes(p.id);
      check.value=p.id;
      label.append("#"+p.id+"  "+p.title);
      boxes.push(check);
    }
  }
  const message=element(parent,"p");
  const save=button(parent,"Update draft",()=>update({...t,...read()}),"primary");
  function read() {
    return {title:title.value,minutes:minutes.valueAsNumber,deps:boxes.filter(b=>b.checked).map(b=>Number(b.value))};
  }
  function validate() {
    const data=read();
    const text=data.title;
    const remaining = (t.capacity ?? 108)-t.reserved-new TextEncoder().encode(text).length;
    const valid=!!text && text.trim()===text && [...text].length<=96 && remaining>=0 &&
      !/[\p{C}\p{Zl}\p{Zp}]/u.test(text) && (originals[t.id-1] || !text.startsWith("["));
    message.textContent=!valid?"Use plain text within 96 characters and the message budget.":
      data.deps.length>8?"Choose up to eight prerequisites.":
      !minutes.value || !minutes.validity.valid?"Use 1 to 1440 whole minutes.":remaining+" bytes available";
    save.disabled=!valid || data.deps.length>8 || !minutes.value || !minutes.validity.valid ||
      JSON.stringify(data)===JSON.stringify({title:t.title,minutes:t.minutes,deps:t.deps});
  }
  for(const input of [title,minutes,...boxes])input.oninput=validate;
  validate();
}
function inspect() {
  const area=$("inspector");
  area.replaceChildren();
  area.scrollTop=0;
  const t=tasks[current-1];
  if (!t) {
    element(area,"h2","Task details");
    element(area,"p","Choose a task in the graph or add one to a draft phase.");
    return;
  }
  const row=element(area,"div",undefined,"row");
  element(row,"strong","TASK #"+t.id,"eyebrow");
  element(row,"span",t.state,"status "+status(t));
  element(area,"h2",t.title);
  element(area,"small",phases[t.phase-1].name+"  /  Wave "+criticalPath.waves.get(t.id)+"  /  "+t.minutes+" min");
  if (t.issue) element(area,"p",t.issue,"issue");
  spans(area,t);
  element(area,"h3","Workflow");
  element(area,"p",t.route,"context");
  if (t.lock) element(area,"p","Output lock  /  "+t.lock);
  if (t.acceptance) {
    element(area,"h3","Acceptance");
    element(area,"p",t.acceptance);
  }
  if (t.details) {
    element(area,"h3","Details");
    element(area,"p",t.details,"context");
  }
  if (t.state==="Draft") {
    element(area,"h3",changed(t)?"Edited offline":"Edit draft");
    form(area,t);
  } else {
    element(area,"h3","Prerequisites");
    if (!t.deps.length) element(area,"p","No direct links");
    for(const n of t.deps) button(area,"#"+n+" "+tasks[n-1].title,()=>select(n,true),"tag");
    element(area,"h3","History   /   Attempt "+t.attempt);
    for(const item of t.history) {
      const row=element(area,"div",undefined,"stage"+(/failed|held/.test(item.label)?" failed":""));
      element(row,"strong",item.label);
      element(row,"small",item.value);
    }
    if (!t.history.length) element(area,"p","No stages recorded");
  }
  const next=tasks.filter(x=>x.deps.includes(t.id));
  if (next.length) {
    element(area,"h3","Unlocks");
    for(const p of next) button(area,"#"+p.id+" "+p.title,()=>select(p.id,true),"tag");
  }
}
function dialog(title,action) {
  $("contents").replaceChildren();
  element($("contents"),"h2",title);
  $("confirm").textContent=action;
  $("confirm").disabled=false;
  $("dialog").showModal();
  return $("contents");
}
$("cancel").onclick=()=>$("dialog").close();
$("add").onclick=()=>{
  const area=dialog("New draft task","Add to graph");
  const label=element(area,"label","Phase"), phase=element(label,"select");
  for(const n of drafts) element(phase,"option",phases[n-1].name).value=n;
  const title=field(area,"Assignment","");
  element(area,"p","New tasks use the team's current default pipeline. Set dependencies and an estimate on the card.");
  const n=tasks.length+1;
  $("confirm").disabled=true;
  title.oninput=()=>{
    const s=title.value;
    $("confirm").disabled=!s || s.trim()!==s || [...s].length>96 || s.startsWith("[") ||
      /[\p{C}\p{Zl}\p{Zp}]/u.test(s) || new TextEncoder().encode(s).length>(plan.titleBytes ?? 108);
  };
  title.focus();
  $("confirm").onclick=()=>{
    $("dialog").close();
    update({id:n,title:title.value,phase:Number(phase.value),minutes:15,owner:null,
      state:"Draft",deps:[],reserved:0,capacity:plan.titleBytes ?? 108,route:"Team default on import",pipeline:"default"});
  };
};
$("review").onclick=()=>{
  const area=dialog("Review draft changes","Download JSON");
  const patch=proposal();
  const json=JSON.stringify(patch,null,2);
  element(area,"p","Review this proposal with designer.py before importing it. No session will start.");
  const changes=element(area,"section",undefined,"changes");
  function links(data) { return data.deps.map(n=>"#"+n).join(", ") || "None"; }
  for (const {id,phase,before,after} of patch.changes) {
    const item=element(changes,"article");
    element(item,"h3","Phase "+phase+"  /  Task #"+id+(before?"":"  /  New"));
    if (before && before.title!==after.title) element(item,"del",before.title);
    element(item,"strong",after.title);
    const duration=before && before.minutes!==after.minutes ? before.minutes+" → "+after.minutes : after.minutes;
    const deps=before && links(before)!==links(after)?links(before)+" → "+links(after):links(after);
    element(item,"p",duration+" min   /   Prerequisites   "+deps);
  }
  const details=element(area,"details");
  element(details,"summary","Inspect JSON");
  element(details,"pre",json);
  $("confirm").onclick=()=>{
    const url=URL.createObjectURL(new Blob([json],{type:"application/json"}));
    const a=element(area,"a");
    a.href=url;
    a.download="whitewh-draft-"+plan.revision+".json";
    a.click();
    setTimeout(()=>URL.revokeObjectURL(url),2000);
    saved=true;
    $("dialog").close();
  };
};
$("undo").onclick=()=>{
  tasks=undo.pop();
  saved=false;
  current=Math.min(tasks.length,current);
  render();
};
for(const id of ["critical","finished","heat"]) $(id).onclick=()=>{toggle(id);graph()};
phases.forEach((p,i)=>{element($("timePhase"),"option","P"+(i+1)+"  "+p.name).value=i+1});
$("timePhase").onchange=()=>{
  const task = tasks[current-1], first = tasks.find(inPhase);
  // Keep the draft form open if it could contain uncommitted edits.
  if (first && task && !inPhase(task) && task.state !== "Draft") select(first.id);
  phaseStats();
  profile();
  $("profile").scrollTop=0;
};
$("rank").onchange=()=>{
  profile();
};
$("search").oninput=()=>{
  if (!pressed("time")) return graph();
  profile();
  const area=$("profile");
  area.scrollTop+=$("rank").getBoundingClientRect().top-area.getBoundingClientRect().top-12;
};
$("search").onkeydown=e=>{
  if(e.key!=="Enter")return;
  const q=$("search").value.trim().toLowerCase();
  const list=pressed("time")?tasks.filter(inPhase):tasks;
  const match=list.find(t=>String(t.id)===q || "#"+t.id===q) || list.find(matches);
  if(match)select(match.id,true);
};
const panels={flow:"viewport",load:"workload",time:"profile",checks:"builds"};
for(const id of Object.keys(panels)) $(id).onclick=()=>{
  for (const [tab,panel] of Object.entries(panels)) {
    toggle(tab,id===tab);
    $(panel).hidden=id!==tab;
  }
  $("search").hidden=id!=="flow" && id!=="time";
  $("critical").hidden=$("heat").hidden=$("finished").hidden=document.querySelector("footer").hidden=id!=="flow";
  if (id==="flow") {
    graph();
    $("task-"+current)?.scrollIntoView({block:"nearest",inline:"nearest"});
  }
  if (id==="time") {
    phaseStats();
    profile();
    $("profile").scrollTop=0;
    const details=$("inspector").querySelector(".spans");
    if (details) details.open=true;
  }
  if (id==="checks" && !$("builds").hasChildNodes()) {
    if (typeof checks==="function") checks($("builds"));
    else element($("builds"),"p","This snapshot has no build measurements.");
  }
};
for(const [id,delta] of [["minus",-.1],["plus",.1],["fit",0]])$(id).onclick=()=>{
  automatic=delta===0;
  zoom+=delta;
  scale();
};
function render() {
  criticalPath=schedule(tasks,phases);
  const count=tasks.filter(changed).length;
  $("add").disabled=tasks.length>=64 || !drafts.length;
  $("undo").disabled=!undo.length;
  $("review").disabled=!count;
  $("review").textContent=count?"Review changes ("+count+")":"Review changes";
  $("note").textContent=count?"Edited offline. Download the proposal for review. The installed plan is unchanged.":
    "Offline copy. Only a separate operator approval can change the team plan.";
  drawSummary(criticalPath);
  graph();
  inspect();
  load();
  if (pressed("time")) {
    phaseStats();
    profile();
  }
}
window.addEventListener("resize",scale);
window.addEventListener("beforeunload",e=>{
  if(!saved && tasks.some(changed)){e.preventDefault();e.returnValue=true;}
});
/*CHECKS_JS*/
render();
/*GUIDEBOOK_JS*/
