'use strict'
const $=s=>document.querySelector(s)
function theme(dark){
 document.documentElement.dataset.theme=dark?'dark':'light'
 $('#theme').title=dark?'Use light theme':'Use dark theme'
 $('#theme').setAttribute('aria-label',$('#theme').title)
 $('#theme').innerHTML=icon(dark?'sun':'moon')
}
const tabs=[...document.querySelectorAll('nav button')]
const esc=v=>String(v??'').replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;').replaceAll("'","&#39;")
const date=t=>new Date(t*1000).toISOString().slice(0,19).replace('T',' ')
const num=x=>(x||0).toLocaleString('en-US')
const money=x=>'$'+((x||0)/1e6).toFixed(2)
const paths={
 moon:'M21 13a9 9 0 0 1-10-10 9 9 0 1 0 10 10Z',
 sun:'M12 7a5 5 0 1 1 0 10 5 5 0 1 1 0-10M12 1v2m0 18v2M1 12h2m18 0h2M4 4l1.5 1.5m13 13L20 20M20 4l-1.5 1.5m-13 13L4 20',
 lock:'M5 10h14v11H5zM8 10V7a4 4 0 1 1 8 0v3m-4 5v2',
 coins:'M3 7a9 4 0 1 0 18 0 9 4 0 1 0-18 0M3 7v10a9 4 0 0 0 18 0V7M3 12a9 4 0 0 0 18 0',
 exit:'M10 4H4v16h6M9 12h12m-5-5 5 5-5 5',
 pause:'M8 5v14m8-14v14',play:'M6 4v16l13-8z',
 refresh:'M3 5v5h5m13 9v-5h-5M4 10a8 8 0 0 1 14-4l2 2M4 16l2 2a8 8 0 0 0 14-4',
 chat:'M3 3h18v14H8l-5 5zM7 8h10m-10 4h6',layers:'M2 7l10-5 10 5-10 5zM2 12l10 5 10-5M2 17l10 5 10-5',
 image:'M3 3h18v18H3zM3 18l5-5 3 3 5-6 5 6M9 8a1 1 0 1 1-2 0 1 1 0 1 1 2 0',
 chip:'M4 4h16v16H4zM8 2v2m4-2v2m4-2v2m-8 16v2m4-2v2m4-2v2M2 8h2m-2 4h2m-2 4h2m16-8h2m-2 4h2m-2 4h2',
 cpu:'M3 19a10 10 0 1 1 18 0M12 14l5-6M13 14a1 1 0 1 1-2 0 1 1 0 1 1 2 0',
 warn:'M12 3 2 21h20zM12 9v5m0 3v.1',vm:'M2 3h20v7H2zM2 14h20v7H2zM17 6h1m-1 11h1'
}
const icon=k=>'<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="'+paths[k]+'"/></svg>'
function action(label,op,target='',user='',style='',glyph=''){
 return '<button type="button" class="'+style+'" data-op="'+op+'" data-target="'+esc(target)+'" data-user="'+esc(user)+'">'+(glyph?icon(glyph):'')+esc(label)+'</button>'
}
function row(name,value,glyph=''){
 return '<div class="row"><span class="label">'+(glyph?icon(glyph):'')+esc(name)+'</span>'+value+'</div>'
}
Object.assign(paths,{
 overview:'M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z',
 jobs:'M5 6H3v15h18V6h-2M8 4h8v5H8zM7 15l3 3 7-6',
 automation:'M9 6h12M3 6h2m10 12H3m18 0h-2M9 6a2 2 0 1 1-4 0 2 2 0 0 1 4 0M19 18a2 2 0 1 1-4 0 2 2 0 0 1 4 0',
 activity:'M2 12h5l3-9 4 18 3-9h5',
 copy:'M8 8h12v13H8zM4 16H3V3h12v1',
 right:'M4 12h16m-6-6 6 6-6 6',
 clock:'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0M12 7v5l3 2',
 bolt:'M14 2 4 14h7l-1 8 10-12h-7z',
 tick:'M4 12l5 5L20 6'
})
let tab=0,state,busy=false,metric=0,timer
const reduced=matchMedia('(prefers-reduced-motion: reduce)')
const names=tabs.map(b=>b.textContent)
const dayName=day=>new Date(day*86400000).toLocaleDateString('en-US',{timeZone:'UTC',month:'short',day:'numeric'})
const modes=['Total','Input','Output','Cached']
let selectedDay=null
let dark=matchMedia('(prefers-color-scheme: dark)').matches
try{dark=(localStorage.getItem('breezy-theme')|| (dark?'dark':'light'))==='dark'}catch{}
theme(dark)
$('#theme').onclick=()=>{
 dark=!dark
 theme(dark)
 try{localStorage.setItem('breezy-theme',dark?'dark':'light')}catch{}
}
document.querySelectorAll('[data-go]').forEach((button,i)=>{
 button.insertAdjacentHTML('afterbegin',icon(['activity','lock','coins','layers'][i]))
 button.onclick=e=>{
  navigate(Number(button.dataset.go),!e.detail)
  reveal(['#live','#access','#costs','#memories'][i])
 }
})
function reveal(id){
 const target=$(id)
 target.tabIndex=-1
 target.focus({preventScroll:true})
 target.scrollIntoView({block:'start',behavior:reduced.matches?'instant':'smooth'})
}
const nav=$('nav'),panel=$('#panel'),dialog=$('dialog')
$('#logout').innerHTML=icon('exit')
$('#refresh').innerHTML=icon('refresh')
$('#copy').insertAdjacentHTML('beforeend',icon('copy'))
$('.sky').insertAdjacentHTML('beforeend','<svg class="breeze" viewBox="0 0 720 940" preserveAspectRatio="none">'+
 Array.from({length:80},(_,i)=>'<path d="M-10 '+(395+i*6)+' C245 '+(45+i*8)+' 384 '+(913-i*5)+' 745 '+(227+i*3.9)+'"/>').join('')+'</svg>')
function notify(text,fail=false){
 const el=$('#toast')
 clearTimeout(timer)
 el.textContent=text
 el.classList.toggle('failed',fail)
 el.hidden=false
 timer=setTimeout(()=>el.hidden=true,fail?6500:2800)
}
$('#copy').onclick=async()=>{
 try{await navigator.clipboard.writeText('/breezy admin');notify('Slack command copied')}
 catch{notify('Select /breezy admin and copy it manually.',true)}
}
function plot(){
 return '<section class="plot"><div class="between"><h2>Token usage</h2><div class="switch" role="group" aria-label="Token type"><i></i>'+
 modes.map((name,i)=>'<button data-mode="'+i+'">'+name+'</button>').join('')+
 '</div></div><div class="total"><strong id="total"></strong> <small>Last 7 days</small></div>'+
 '<div class="graph"><div class="axis"></div><div class="series"><svg viewBox="0 0 600 160" preserveAspectRatio="none" aria-hidden="true"><defs><linearGradient id="wash" x2="0" y2="1"><stop stop-color="currentColor" stop-opacity=".21"/><stop offset="1" stop-color="currentColor" stop-opacity=".01"/></linearGradient></defs>'+
 '<path id="area" fill="url(#wash)"/><path id="curve" stroke="currentColor" stroke-width="2.5" vector-effect="non-scaling-stroke" fill="none"/></svg>'+
 state.week.map(({day},i)=>'<button class="point" data-index="'+i+'"><span>'+dayName(day)+'</span><b></b></button>').join('')+'</div></div><div id="detail" aria-live="polite"></div></section>'
}
function detail(index){
 const day=state.week[index]
 const u=day.usage||{}
 const rate=u.input?Math.round(100*(u.cached||0)/u.input)+'%':'N/A'
 const time=u.requests&&u.ms!=null?((u.ms||0)/u.requests/1000).toFixed(2)+' s':'N/A'
 $('#detail').innerHTML='<strong>'+dayName(day.day)+' UTC</strong><span>'+num(u.requests)+' requests</span><span>'+rate+' cached input</span><span>'+time+' avg</span>'
 document.querySelectorAll('.point').forEach((p,i)=>p.setAttribute('aria-pressed',i===index))
}
function draw(){
 const values=state.week.map(({usage:u})=>{
  const a=u?.input||0,b=u?.output||0
  return [a+b,a,b,u?.cached||0][metric]
 })
 const max=Math.max(4,...values)
 const scale=10**Math.floor(Math.log10(max/4))
 const step=Math.ceil(max/4/scale)*scale
 const compact=new Intl.NumberFormat('en-US',{notation:'compact',maximumFractionDigits:1})
 $('.axis').innerHTML=[4,3,2,1,0].map(n=>'<span>'+compact.format(step*n)+'</span>').join('')
 $('#total').textContent=num(values.reduce((a,b)=>a+b,0))
 $('.switch i').style.transform='translateX('+metric*100+'%)'
 document.querySelectorAll('[data-mode]').forEach((b,i)=>b.setAttribute('aria-pressed',metric===i))
 const ys=values.map(v=>160-40*v/step)
 let d='M0 '+ys[0]
 document.querySelectorAll('.point').forEach((b,i)=>{
  if(i)d+=' C'+(i*100-57)+' '+ys[i-1]+' '+(i*100-43)+' '+ys[i]+' '+i*100+' '+ys[i]
  b.style.left=i*100/6+'%'
  b.style.setProperty('--y',ys[i]*100/160+'%')
  b.setAttribute('aria-label',dayName(state.week[i].day)+' UTC, '+num(values[i])+' '+modes[metric].toLowerCase()+' tokens')
  b.querySelector('b').textContent=num(values[i])+' tokens'
 })
 detail(selectedDay??state.week.length-1)
 $('#curve').setAttribute('d',d)
 $('#area').setAttribute('d',d+' L600 160H0Z')
}
function budget(s){
 const remaining=Math.max(0,25000000-(s.spend||0))
 const ticks=Array.from({length:61},(_,i)=>'<path transform="rotate('+(3*i-90)+' 120 112)" d="M120 5v17" stroke="'+(i<Math.round(61*remaining/25000000)?'currentColor':'var(--line)')+'"/>').join('')
 return '<section class="budget"><div class="between"><h2>Monthly budget</h2><small>USD</small></div>'+
 '<div class="dial"><svg viewBox="0 0 240 120" aria-hidden="true" stroke-width="3.2" stroke-linecap="round">'+ticks+'</svg><div><strong>'+money(remaining)+'</strong>remaining</div></div>'+
 row('Spent',money(s.spend)+' of $25.00')+row('Projected spend',money(s.projected))+(s.ops?.balance?row('Available after buffer',money(s.ops.balance.available)):'')+'</section>'
}
function log(s,limit=50){
 const full=limit===50
 return '<section id="events"><div class="between"><h2>Recent activity</h2>'+(limit<50?'<button class="link" data-tab="3">View all '+icon('right')+'</button>':'<small>UTC</small>')+'</div>'+
 (full?'<input type="search" id="filter" aria-label="Filter events" placeholder="Filter by action"><p id="no-match" hidden>No matching events.</p>':'')+
 (s.audit.slice(0,limit).map(a=>row(a.action,'<time title="'+date(a.time)+' UTC">'+date(a.time).slice(5,16)+'</time>','clock')).join('')||'<p>No events recorded yet.</p>')+'</section>'
}
function overview(s){
 const u=s.week.at(-1).usage||{}
 const kpis=[['chat','Requests today',num(u.requests)],['bolt','Reused today',num(s.reuse)],['image','Images this month',num(s.images)+' <small>/ 20</small>'],['chip','Memory',(s.memory/1024).toFixed(1)+' <small>MiB</small>']]
 return '<div class="metrics">'+kpis.map(([g,k,v])=>'<div><span class="label">'+icon(g)+k+'</span><strong>'+v+'</strong></div>').join('')+'</div>'+
 '<div class="grid">'+plot()+budget(s)+log(s,4)+'<section><div class="between"><h2>Service health</h2><small>Nest</small></div>'+
 (s.ops?.build?row('Source build',esc(s.ops.build)):'')+row('Active jobs',s.jobs.filter(j=>['queued','running'].includes(j.state)).length,'layers')+
 row('API errors today',num(s.errors),'warn')+row('CPU since start',(s.cpu/1e9).toFixed(2)+' s','cpu')+
 row('Instabox',esc(s.vm.replace(/^VM · /,'').replace(' execution seconds reserved or used today UTC',' s today')),'vm')+'</section></div>'
}
function traceList(rows){
 return rows.map(r=>row(date(r.started).slice(11)+' · '+r.id,
 '<span class="steps">'+r.steps.map(t=>'<span title="'+date(t.at)+' UTC">'+esc(t.tool)+'</span>').join(' → ')+'</span><small class="'+(r.state==='running'?'live':'')+'">'+esc(r.state)+'</small>')).join('')||'<p>No runs in the last 10 minutes.</p>'
}
function operations(s){
 const m=s.ops?.machine
 const controls=m?row('Last checked '+date(m.at)+' UTC','<b>'+esc(m.state)+'</b>'+action(m.state==='running'?'Suspend VM':'Wake VM',m.state==='running'?'vm_pause':'vm_wake'))+
 row('Idle timer',num(m.idle/60)+' min')+row('Reported runtime limit',num(m.maximum)+' min')+
 (m.since?row('Run started',esc(m.since)):'')+(m.cooldown?row('Cooldown until',esc(m.cooldown)):''):'<p>Check the current state without waking the VM.</p>'
 return '<section id="live"><div class="between"><h2>Live runs</h2><small>UTC · refreshes every 5 s</small></div><div id="runs">'+traceList(s.ops?.timeline||[])+'</div></section>'+
 '<section><div class="between"><h2>Instabox</h2>'+action('Check state','vm_state','','','','refresh')+'</div><p>Persistent Linux Medium · '+esc(s.vm)+'</p>'+controls+'</section>'
}
let polling=false
setInterval(async()=>{
 if(!state||busy||polling||tab!==1||document.hidden)return
 const current=state
 polling=true
 try{
  const res=await fetch('/admin/api',{method:'POST',headers:{'Content-Type':'application/json','X-Breezy':'1'},body:'{"op":"timeline"}'})
  if(state!==current||busy||tab!==1)return
  if(res.status===401){state=null;render();return}
  if(!res.ok)throw Error()
  const rows=await res.json()
  if(Array.isArray(rows)&&current===state&&!busy&&tab===1){
   state.ops.timeline=rows
   const html=traceList(rows)
   if($('#runs').innerHTML!==html)$('#runs').innerHTML=html
  }
 }catch{if($('#runs'))$('#runs').textContent='Live updates unavailable. Retrying…'}
 finally{polling=false}
},5000)
function memories(o){
 const notes=[...o.memory].sort((a,b)=>b.at-a.at)
 const cards=notes.map(m=>{
  const name=[m.project,m.kind].filter(Boolean).join(' · ')||(m.explicit===false?'Learned preference':'Saved note')
  return '<form class="setting memory" id="memo-'+esc(m.id)+'" data-slot="'+esc(m.id)+'"><label>'+esc(name)+' · '+date(m.at).slice(0,10)+'<input name="text" required maxlength="360" value="'+esc(m.text)+'"></label><button>Save note</button>'+action('Forget','drop_memory',m.id,'','danger')+'</form>'
 }).join('')
 return '<section id="memories"><div class="between"><h2>My DM memories</h2><small>'+notes.length+' of 24</small></div>'+
 '<p>Only your personal notes and projects appear here. Shared notes stay in their Slack thread.</p>'+
 (notes.length?'<input id="memory-query" type="search" aria-label="Find a memory" placeholder="Search notes, projects and decisions"><p id="no-memory" hidden>No matching notes.</p>':'')+
 cards+(notes.length<24?'<form class="setting memory" id="remember"><label>New DM note<input required maxlength="360" name="text" placeholder="Remember for 90 days"></label><button class="primary">Add note</button></form>':'')+
 '</section>'
}
function settings(s){
 const o=s.ops
 if(!o)return ''
 const pending=o.pending,a=o.auto
 const auto=a?'<section><h2>Automatic improvements</h2><p>'+esc(a.description)+'</p>'+
 row('Evidence-based trials',action(a.enabled?'Turn off':'Turn on',a.enabled?'auto_off':'auto_on'))+
 (a.id?row((a.confirmed?'Review by ':'Trial ends ')+date(a.until)+' UTC · '+num(a.count)+' new checks',action('Undo change','auto_undo',a.id)):'')+
 '<small>Breezy can tune replies, share proven skills and open pull requests for small, fully tested fixes you request in a DM. Merges, deployments, permissions and budgets stay under your control.</small></section>':''
 const reports=s.requests?.length?'<section><h2>Member feedback</h2><p>Grouped by topic. Only your direct reports can include text.</p>'+
 [...s.requests].sort((a,b)=>b.at-a.at).map(r=>row(r.area+' · '+r.kind+' × '+num(r.count)+(r.detail?' · '+r.detail:''),action('Resolve','resolve_request',r.id))).join('')+'</section>':''
 return auto+reports+'<section><h2>Review changes</h2><p>Approve a proposed reply strategy or publish a shared skill.</p>'+
 (pending?row(pending.base+' → '+pending.next,action('Apply','apply',pending.id)):'')+
 (o.previous!=null&&!a?.id?row('Previous setting · '+o.previous,action('Roll back','rollback')):'')+
 o.suggestions.map(v=>row(v.name+' · '+v.text,action('Publish','publish',v.name)+action('Dismiss','dismiss',v.name))).join('')+
 o.published.map(v=>row(v.name+(v.revision?' · Automatic · '+num(v.votes)+' helpful ratings':''),action('Withdraw','withdraw',v.name))).join('')+
 (!pending&&o.previous==null&&!o.suggestions.length&&!o.published.length?'<p class="note">No changes awaiting review. DM “review your mistakes” to get started.</p>':'')+
 '</section>'+memories(o)+'<section><h2>Feature limits</h2><p>Monthly ceilings in US cents. All features share the $25 budget. Memory covers the background observer.</p>'+
 o.policies.map(p=>'<form class="setting policy" id="cap-'+esc(p.name)+'" data-feature="'+esc(p.name)+'"><b>'+esc(p.name)+'</b><label>Access<select name="mode">'+['everyone','owner','off'].map(k=>'<option '+(k===p.mode?'selected':'')+' value="'+k+'">'+({everyone:'Everyone',owner:'Owner only',off:'Off'})[k]+'</option>').join('')+'</select></label><label>Limit in cents<input required type="number" name="cents" min="0" max="2500" step="1" value="'+numPlain(p.cents)+'"></label><button>Save</button></form>').join('')+'</section>'
}
function numPlain(n){return Number.isFinite(n)?n:0}

function jobs(s){
 return '<div class="panelstack">'+operations(s)+'<section><h2>Background jobs</h2><p>Last seven days · UTC. Only the requester can resume personal work.</p>'+
 (s.jobs.map(j=>{
 const live=['running','queued'].includes(j.state)
 const paused=['paused','failed','interrupted'].includes(j.state)
 const controls=(live?action('Pause','pause',j.id,j.user):paused&&j.user===s.owner?action('Resume','resume',j.id,j.user):'')+
 (live||paused?action('Cancel','cancel',j.id,j.user,'danger'):'')
 return row(j.id+' · '+j.user+' · '+date(j.created),'<span>'+esc(j.state)+' · '+num(j.steps)+' steps</span>'+controls)
 }).join('')||'<p class="note">No recent jobs. DM Breezy “work in the background on …” to start one.</p>')+'</section></div>'
}
function access(s){
 const labels=['Member profiles','Member search','Public search','File uploads','Reactions','Email lookup','Custom sender','Pinned messages','Bookmarks']
 const grants=s.ops.grants
 return '<section id="access"><div class="between"><h2>Slack access</h2><small>'+
 (grants?grants.filter(Boolean).length+' of '+labels.length+' tracked permissions':'Awaiting Slack')+'</small></div>'+
 (grants?'<div class="grants">'+labels.map((l,i)=>'<span class="'+(grants[i]?'granted':'missing')+'">'+icon(grants[i]?'tick':'warn')+l+'<span class="sr">'+(grants[i]?' granted':' missing')+'</span></span>').join('')+'</div>':'<p>Permissions appear after Breezy hears back from Slack.</p>')+'</section>'
}
function automation(s){
 return '<div class="panelstack"><section><h2>Schedules</h2>'+
 (s.tasks.map(t=>row(t.id+' · '+t.channel+' · '+(t.interval?'every '+t.interval/60+' min':t.cron+' '+t.tz), (t.paused?'Paused':'Next '+date(t.due)+' UTC')+action(t.paused?'Resume':'Pause',t.paused?'resume_task':'pause_task',t.id)+action('Delete','delete_task',t.id,'','danger'))).join('')||'<p>No scheduled tasks.</p>')+row('Pending personal reminders',num(s.reminders))+row('Draft PR watches',num(s.ci))+row('Pending GitHub approvals',num(s.prs))+(s.ops?.monitors||[]).map(m=>row(m.repo+' · '+m.last,action('Stop watching','stop_watch',m.id))).join('')+'</section><section><h2>Shared skills</h2>'+
 (s.skills.map(v=>row(v.name+' · '+v.text,action('Remove','remove_skill',v.name))).join('')||'<p>DM “propose skill NAME instructions” to add one.</p>')+
 '</section>'+access(s)+'<section><h2>Integrations</h2>'+Object.entries(s.ops.integrations||{}).map(([name,ready])=>row(name,ready?'Configured':'Setup needed')).join('')+
 '</section><section><h2>Workspace controls</h2>'+row('Limit Slack lookups to opted-in members',action(s.optin?'Disable':'Enable','optin',s.optin?'off':'on'))+
 '<form id="limit"><label>Monthly AI ceiling for a member<input required name="member" placeholder="Slack member ID" pattern="[UW][A-Z0-9]{4,31}"></label><label>Limit in US cents<input name="cents" required type="number" min="0" max="2500" step="1"></label><button>Save limit</button></form></section>'+
 '<section><h2>Public owner profile</h2><p>Breezy can share these facts in Slack. Leave the field blank to turn this off.</p><form id="profile"><label>About the owner<input maxlength="320" name="bio" value="'+esc(s.profile)+'"></label><button>Save profile</button></form></section>'+settings(s)+'</div>'
}
function costs(s){
 return ['models','features'].map(k=>{
  const entries=Object.entries(s.costs?.[k]||{}).sort((a,b)=>b[1]-a[1])
  const total=entries.reduce((sum,[,n])=>sum+(n||0),0)
  return '<section><div class="between"><h2>'+(k==='models'?'Model cost':'Feature cost')+'</h2><small>Monthly estimate</small></div>'+
   entries.map(([label,n])=>row(label,'<progress aria-label="'+esc(label)+' share" max="'+(total||1)+'" value="'+Number(n||0)+'"></progress><span class="price">$'+((n||0)/1e6).toFixed(4)+'</span>')).join('')+'</section>'
 }).join('')
}
function activity(s){
 const cached=s.week.reduce((a,v)=>a+(v.usage?.cached||0),0)
 return '<div class="panelstack"><div class="grid"><section><h2>Efficiency today</h2>'+
 row('Background memory reviews',num(s.ops?.reflections))+row('New observations',num(s.ops?.observed))+row('Memory recalls',num(s.ops?.recalls))+row('Semantic matches',num(s.ops?.semantic))+row('Image recalls',num(s.ops?.visual))+row('Confirmed DMs',num(s.ops?.relays))+row('Note searches',num(s.ops?.searches))+row('Skipped reviews',num(s.ops?.skipped))+row('Local answers and reactions',num(s.ops?.local))+row('Estimated tokens avoided by reuse',num(s.ops?.avoided))+row('Reused answers',num(s.reuse))+row('Reused summaries',num(s.recaps))+row('Incremental summaries',num(s.delta))+row('Plans built locally',num(s.plans))+row('Local lookups',num(s.lookups))+row('Agent tool reads',num(s.toolReads))+row('Context omitted',num(s.omitted)+' bytes')+
 '</section><section><h2>Response quality</h2>'+row('Helpful / needs work',s.feedback.map(num).join(' / '))+row('Preferences saved today',num(s.preferences))+row('Reply style',esc(s.strategy||'balanced'))+row('Reply threshold',num(s.gate)+'%')+
 row('Cached input · 7 days',num(cached))+row('Quick / standard / deep / web',s.routes.map(num).join(' / '))+'</section></div>'+
 '<section><h2>Performance · 24 hours</h2><p>'+esc(s.performance)+'</p><details><summary>Diagnostics</summary><p class="note">'+esc(s.diagnostics)+'</p></details></section><div class="grid" id="costs">'+costs(s)+'</div>'+log(s)+'</div>'
}
panel.addEventListener('input',e=>{
 if(e.target.id==='memory-query'){
  const terms=e.target.value.toLowerCase().split(/\s+/)
  const forms=[...panel.querySelectorAll('[data-slot]')]
  for(const f of forms){
   const text=(f.querySelector('label').textContent+' '+f.elements.text.value).toLowerCase()
   f.hidden=!terms.every(t=>text.includes(t))
  }
  $('#no-memory').hidden=forms.some(f=>!f.hidden)
  return
 }
 if(e.target.id!=='filter')return
 const term=e.target.value.trim().toLowerCase()
 const rows=[...panel.querySelectorAll('#events .row')]
 for(const row of rows)row.hidden=!row.textContent.toLowerCase().includes(term)
 $('#no-match').hidden=!rows.length||rows.some(r=>!r.hidden)
})
function render(){
 $('#loading').hidden=true
 $('#signin').hidden=!!state
 $('#shell').hidden=!state
 if(!state){
  panel.replaceChildren()
  $('#owner').textContent=''
  selectedDay=null
  tab=metric=0
  return
 }
 $('#owner').textContent=state.owner
 $('#status').textContent=state.stopped?'Paused':'Online'
 $('#status').classList.toggle('paused',!!state.stopped)
 $('#power').dataset.op=state.stopped?'startall':'stopall'
 $('#power').innerHTML=state.stopped?icon('play')+'Resume bot':icon('pause')+'Pause bot'
 tabs.forEach((b,i)=>b.setAttribute('aria-current',tab===i?'page':'false'))
 $('nav i').style.setProperty('--index',tab)
 $('main h1').textContent=names[tab]
 panel.innerHTML=[overview,jobs,automation,activity][tab](state)
 if(tab===0)draw()
 if(tab===2){
  const groups=[...panel.querySelectorAll('section')]
  const jump=document.createElement('select')
  jump.setAttribute('aria-label','Jump to setting')
  jump.id='jump'
  jump.add(new Option('Jump to setting…',''))
  groups.forEach((group,i)=>jump.add(new Option(group.querySelector('h2').textContent,i)))
  jump.onchange=()=>{
   if(jump.value==='')return
   const group=groups[Number(jump.value)]
   group.id ||= 'group-'+jump.value
   reveal('#'+group.id)
   jump.value=''
  }
  panel.prepend(jump)
 }
}
function navigate(i,keyboard){
 if(i===tab){window.scrollTo(0,0);return}
 const direction=i>tab?1:-1
 tab=i
 render()
 window.scrollTo(0,0)
 if(!keyboard&&!reduced.matches){
  panel.animate([{opacity:0,transform:'translateY('+direction*7+'px)'},{opacity:1,transform:'none'}],{duration:220,easing:'cubic-bezier(0.23,1,0.32,1)'})
 }
 if(!nav.contains(document.activeElement))$('main h1').focus({preventScroll:true})
}
async function send(data){
 if(busy)return
 busy=true
 $('#toast').hidden=true
 document.body.setAttribute('aria-busy','true')
 try{
  const response=await fetch('/admin/api',{method:'POST',headers:{'Content-Type':'application/json','X-Breezy':'1'},body:JSON.stringify(data)})
  if(response.status===401){
   const expired=!!state
   state=null;render()
   if(expired||data.op==='login')notify('Request a fresh code in Slack and try again.',true)
   return
  }
  if(!response.ok)throw Error('Could not complete this request. Refresh and check the action.')
  if(data.op==='login'){busy=false;return await send({op:'snapshot'})}
  const before=state
  state=data.op==='logout'?null:await response.json()
  const search=$('#memory-query')?.value
  const drafts=[...panel.querySelectorAll('form')].filter(f=>f.id!==data.op&&f.id!==data.form).map(f=>[f.id,new FormData(f)])
  $('#updated').textContent='Updated '+new Date().toISOString().slice(11,16)+' UTC'
  render()
  for(const [id,draft] of drafts)if($('#'+id))for(const [key,value] of draft)$('#'+id).elements[key].value=value
  if(search&&$('#memory-query')&&data.op!=='remember'){
   $('#memory-query').value=search
   $('#memory-query').dispatchEvent(new Event('input',{bubbles:true}))
  }
  if(['remember','edit_memory','policy'].includes(data.op))notify('Saved')
  if(data.op==='profile')notify('Public profile saved')
  if(data.op==='limit')notify('Monthly limit saved')
  if(data.op==='snapshot'&&before)notify('Dashboard updated')
 }catch(e){
  if(!state && $('#signin').hidden){
   $('#loading').hidden=false
   $('#loading').innerHTML='Couldn’t connect to Breezy. <button type="button">Try again</button>'
   $('#loading button').onclick=()=>send({op:'snapshot'})
  }
  notify(e.message,true)
 }
 finally{busy=false;document.body.removeAttribute('aria-busy')}
}
tabs.forEach((b,i)=>{
 b.insertAdjacentHTML('afterbegin',icon(names[i].toLowerCase()))
 b.onclick=e=>navigate(i,!e.detail)
})
$('#logout').onclick=()=>send({op:'logout'})
$('#back').onclick=()=>dialog.close()
document.addEventListener('keydown',()=>document.body.classList.add('keyboard'))
document.addEventListener('pointerdown',()=>document.body.classList.remove('keyboard'))
document.addEventListener('submit',e=>{
 e.preventDefault()
 const form=e.target
 if(form.dataset.feature)send({op:'policy',form:form.id,target:form.dataset.feature,mode:form.elements.mode.value,cents:Number(form.elements.cents.value)})
 else if(form.id==='remember')send({op:'remember',target:form.elements.text.value.trim()})
 else if(form.dataset.slot)send({op:'edit_memory',form:form.id,target:form.dataset.slot+' '+form.elements.text.value})
 else if(e.target.id==='profile')send({op:'profile',target:e.target.elements.bio.value})
 else if(e.target.id==='limit'){
  const f=new FormData(e.target)
  send({op:'limit',target:f.get('member')+' '+f.get('cents')})
 }else{
  const code=$('#code').value.trim()
  $('#code').value=''
  send({op:'login',code})
 }
})
$('main').addEventListener('click',e=>{
 const button=e.target.closest('button')
 if(!button)return
 const {op,target,user,mode,tab:next}=button.dataset
 if(mode!==undefined){metric=Number(mode);draw();return}
 if(button.dataset.index!==undefined){selectedDay=Number(button.dataset.index);detail(selectedDay);return}
 if(next!==undefined){navigate(Number(next),!e.detail);reveal('#events');return}
 if(!op||busy)return
 const request={op,target,user}
 if(['drop_memory','vm_pause','vm_wake','publish','withdraw','stopall','delete_task','remove_skill','cancel'].includes(op)){
  $('#title').textContent=op==='stopall'?'Pause Breezy for everyone?':button.textContent+' '+target+'?'
  $('#reason').textContent=op==='stopall'?'Running jobs will stop and pending approvals will be cleared.':op==='vm_pause'?'This suspends the existing machine and any running processes.':op==='vm_wake'?'Uses free-tier runtime until suspended or automatically paused.':op==='publish'?'Everyone can use these instructions.':'This action cannot be undone.'
  $('#apply').textContent=button.textContent
  $('#apply').onclick=()=>{dialog.close();send(request)}
  dialog.showModal()
 }else send(request)
})
send({op:'snapshot'})
