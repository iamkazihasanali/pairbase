// The Pairbase window. All database work happens in Rust, in `src/app.rs`.
{
const $=i=>document.getElementById(i),esc=s=>String(s).replace(/[&<>"']/g,c=>'&#'+c.charCodeAt(0)+';');
const I=Object.fromEntries(Object.entries({go:'<path d="M7 17 17 7M8 7h9v9"/>',open:'<path d="M14 4h6v6M20 4l-8 8M10 5H5v14h14v-5"/>',up:'<path d="m6 14 6-6 6 6"/>',down:'<path d="m6 10 6 6 6-6"/>',table:'<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 10h18M9 10v10"/>',eyes:'<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z"/><circle cx="12" cy="12" r="3"/>',term:'<path d="m5 8 4 4-4 4M12 16h7"/>',gear:'<path d="M4 7h10M18 7h2M4 17h2M10 17h10"/><circle cx="16" cy="7" r="2"/><circle cx="8" cy="17" r="2"/>',ssh:'<rect x="3" y="4" width="18" height="16" rx="2"/><path d="m7 9 3 3-3 3M13 15h4"/>',warn:'<path d="M12 4 2.8 20h18.4zM12 10v4.5M12 17.2v.1"/>',info:'<circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 8v.01"/>',tick:'<path d="m5 12.5 4.5 4.5L19 7.5"/>',x:'<path d="M6 6l12 12M18 6 6 18"/>',find:'<circle cx="11" cy="11" r="7"/><path d="m20 20-4-4"/>',sun:'<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>',changes:'<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5M12 7v5l3 2"/>',ai:'<path d="M12 22v-5M9 8V2M15 8V2M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"/>',db:'<ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v14c0 1.7 3.6 3 8 3s8-1.3 8-3V5M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/>',plus:'<path d="M5 12h14M12 5v14"/>',grid:'<rect x="4" y="4" width="6" height="6" rx="1.5"/><rect x="14" y="4" width="6" height="6" rx="1.5"/><rect x="4" y="14" width="6" height="6" rx="1.5"/><rect x="14" y="14" width="6" height="6" rx="1.5"/>',back:'<path d="M9 14 4 9l5-5"/><path d="M4 9h10a6 6 0 0 1 0 12h-3"/>',eye:'<path d="m3 3 18 18M10.6 5.1A10 10 0 0 1 22 12a13 13 0 0 1-2 3M6.6 6.6A13 13 0 0 0 2 12s3.5 7 10 7a10 10 0 0 0 5.4-1.6"/>',pen:'<path d="M17 3a2.8 2.8 0 0 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/>',again:'<path d="M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5"/>'}).map(([k,v])=>[k,`<svg class="i" viewBox="0 0 24 24" aria-hidden="true">${v}</svg>`]));
const LOGO='<div class="logo"><svg viewBox="0 0 22 22" aria-hidden="true"><path d="M4 4v6a5 5 0 0 0 5 5h3" fill="none" stroke="var(--cabled)" stroke-width="4"/><path d="M4 4v6a5 5 0 0 0 5 5h3" fill="none" stroke="var(--cable)" stroke-width="2.6"/><rect x="11" y="11" width="8" height="8" rx="2" fill="var(--ink)"/></svg>Pairbase</div>';
const MOD=/Mac|iPhone|iPad/.test(navigator.platform)?'⌘':'Ctrl ',key=k=>`<kbd>${k}</kbd>`;
// The drawing: devices stacked top to bottom, one cable between each pair
const PATH={in:'M190 97C190 160 90 120 90 178',out:'M190 97C190 128 169 112 151 149'};
const socket='<rect x="74" y="8" width="32" height="10" rx="3" fill="var(--m3)"/>';
const box=`${socket}<rect x="20" y="14" width="220" height="84" rx="10" fill="var(--m3)"/><rect x="20" y="14" width="220" height="78" rx="10" fill="var(--m2)"/><rect x="21" y="15" width="218" height="70" rx="9" fill="var(--m1)"/>`;
const ART={
 laptop:()=>'<rect x="56" y="2" width="148" height="82" rx="9" fill="var(--m3)"/><rect x="62" y="8" width="136" height="70" rx="4" fill="var(--hole)"/><g fill="#ffffff2e"><rect x="72" y="18" width="30" height="50" rx="2"/><rect x="110" y="18" width="78" height="8" rx="2"/><rect x="110" y="32" width="78" height="8" rx="2"/><rect x="110" y="46" width="78" height="8" rx="2"/><rect x="110" y="60" width="50" height="8" rx="2"/></g><path d="M34 82h192l10 8a5 5 0 0 1-3 8H27a5 5 0 0 1-3-8z" fill="var(--m2)"/><path d="M34 82h192l5 5H29z" fill="var(--m1)"/>',
 gate:()=>box+'<g fill="var(--m3)"><rect x="40" y="32" width="96" height="5" rx="2.5"/><rect x="40" y="44" width="96" height="5" rx="2.5"/><rect x="40" y="56" width="96" height="5" rx="2.5"/><rect x="40" y="68" width="96" height="5" rx="2.5"/></g><rect x="156" y="32" width="32" height="24" rx="4" fill="var(--hole)"/><circle class="led" cx="214" cy="44" r="6"/>',
 db:()=>[2,1,0].map(i=>{const y=26+i*23;return `<path d="M40 ${y}v21c0 9 40 15 90 15s90-6 90-15v-21z" fill="var(--m3)"/><path d="M40 ${y}v17c0 9 40 15 90 15s90-6 90-15v-17z" fill="var(--m2)"/><ellipse cx="130" cy="${y}" rx="90" ry="15" fill="var(--m1)"/>`}).join('')+'<ellipse cx="90" cy="17" rx="16" ry="4" fill="var(--hole)"/><circle class="led" cx="196" cy="49" r="5"/>'};
const scene=(key,ns,cls='')=>{const H=(ns.length-1)*196+118;
 return `<div class="run"><svg id="cable" class="${cls}" data-k="${key}" viewBox="0 0 260 ${H}" role="img" aria-label="${ns.map(n=>n.h).join(', then ')}">${ns.map((n,i)=>`<g class="dev ${n.st}" transform="translate(0 ${i*196})">${ART[n.art](n.t)}</g>`).join('')}${ns.slice(1).map((n,i)=>{const s=n.st=='ok'||n.st=='run'?'in':'out';return `<g transform="translate(0 ${i*196})"><g class="seg ${s}"><path d="${PATH[s]}" fill="none" stroke="var(--cabled)" stroke-width="12"/><path d="${PATH[s]}" fill="none" stroke="var(--cable)" stroke-width="8"/><g class="plug"><rect class="tip" x="84" y="208" width="12" height="15" rx="2" fill="var(--m3)"/><rect x="77" y="176" width="26" height="35" rx="6" fill="var(--plug)"/><rect x="81" y="180" width="5" height="26" rx="2.5" fill="#ffffff33"/></g></g></g>`}).join('')}</svg><ol>${ns.map(n=>`<li class="${n.st}"><b>${n.h}</b><p>${n.p}</p></li>`).join('')}</ol></div>`};
const pick=(name,opts,val)=>`<div class="pick" role="radiogroup" aria-labelledby="${name}-l">${opts.map(([v,l])=>`<label><input type="radio" name="${name}" id="${name}-${v.replace(/ /g,'')}" data-c="${name}" value="${v}" ${v==val?'checked':''}>${l}</label>`).join('')}</div>`;
// One line of a form: label, explanation behind an icon, then the control
const info=(id,about,text)=>`<button type="button" class="info" id="${id}-i" data-tip="${esc(text)}" aria-label="About ${about}">${I.info}</button>`;
const row=(id,label,body,o={})=>`<div class="f"><div class="lab">${label?o.text?`<span id="${id}-l">${label}</span>`:`<label for="${id}">${label}</label>`:''}${label&&o.tip?info(id,label,o.tip):''}</div><div class="ctl">${body}</div></div>`;
const choice=(name,label,opts,val,tip,more='')=>row(name,label,pick(name,opts,val)+more,{text:1,tip});
// One tooltip for every info icon: shown on hover, keyboard focus or tap
let tipFor;const tipOff=()=>{tipFor?.removeAttribute('aria-describedby');tipFor=null;$('tip').hidden=true};
function tipOn(b){tipOff();tipFor=b;const t=$('tip');t.textContent=b.dataset.tip;t.hidden=false;b.setAttribute('aria-describedby','tip');
 const a=b.getBoundingClientRect(),w=t.offsetWidth,h=t.offsetHeight;t.style.left=Math.max(12,Math.min(innerWidth-w-12,a.left+a.width/2-w/2))+'px';t.style.top=(a.top-h-6>=8?a.top-h-6:a.bottom+6)+'px'}// ---- Asking the app ----
const invoke=(name,args)=>window.__TAURI__.core.invoke(name,args),run=request=>invoke('run',{request});
const say=e=>{const t=typeof e=='string'?e:e?.message||'Something went wrong';return t[0].toUpperCase()+t.slice(1)+(/[.?!]$/.test(t)?'':'.')};
// Only the reason: what it is about is on screen already
const why=t=>say(t.replace(/^.*? can't be changed safely: /,''));
// Asks for a missing password or an approval, then tries again
async function call(request){for(;;)try{return await run(request)}catch(e){if(!e?.id||!await unlock(e,request.job))throw e}}
async function unlock(e,job){const c=conn(e.id);
 for(;;){
  const ok=e.kind=='asks'?await askSecrets(c,e):e.kind=='fingerprint'?await askTrust(c,e):null;
  if(!ok)return false;
  try{await run({do:'open',id:e.id,...ok,job});return true}
  catch(x){if(x.kind=='stopped')throw x;x.kind=='error'&&(x={...e,why:say(x)});x.id=e.id;x.kept=ok.secrets||e.kept;e=x}
 }}
// Whatever the screen is waiting for. Leaving or asking for something else stops it, so nothing queues up behind it
let jobs=Date.now(),job=null;const halt=j=>{if(j)run({do:'stop',job:j}).catch(()=>{})};
const begin=()=>{halt(job);job=++jobs;return ++seq},ended=mine=>{if(mine==seq)job=null},leave=()=>{halt(job);job=null;seq++;if(S.db){S.db.busy=false;S.db.adding=false}};
// ---- State ----
// Kept between starts: how things look, never what is in a database
const P={hide:{},rows:200,tab:{},...JSON.parse(localStorage.pairbase||'{}')},keepP=()=>localStorage.pairbase=JSON.stringify(P);
// Follows the computer until the person picks the other theme, and again once they pick the same one
const sys=matchMedia('(prefers-color-scheme:light)'),light=()=>P.theme?P.theme=='light':sys.matches;
const paintTheme=()=>{const c=document.documentElement.classList;c.toggle('light',light());c.toggle('dark',!light())};
const S={view:'home',list:[],key:'',con:null,db:null,sql:{},dbs:{},hist:[],wait:[],ask:null,ai:null,tools:[]};
let SEC={},seq=0,leap;
const host=l=>(/:\/\/(?:[^@\/]*@)?([^\/?]*)/.exec(l)?.[1]||'').split(',')[0].replace(/:\d+$/,'');
const fileOf=l=>{const p=l.replace(/^sqlite:\/\//,'').split('?')[0];try{return decodeURIComponent(p)}catch{return p}};
const place=c=>{const p=c.to.place;return kind(c)=='SQLite'?fileOf(c.to.link).split('/').pop():p=='local'?'This computer':p.ssh?p.ssh.server.server.split('@').pop().replace(/:\d+$/,''):host(c.to.link)};
// `connection/name` is another database on the server of that connection
const one=id=>(id||'').split('/')[0];
const conn=id=>S.list.find(c=>c.id==one(id)),mongoLink=l=>/^mongodb/.test(l),isMongo=id=>mongoLink(conn(id)?.to.link||''),kind=c=>typeOf(c.to.link)||'PostgreSQL';
const TYPES=['PostgreSQL','MySQL','MariaDB','SQLite','MongoDB'],typeOf=l=>[['PostgreSQL',/^postgres(ql)?:/],['MySQL',/^mysql:/],['MariaDB',/^mariadb:/],['SQLite',/^sqlite:/],['MongoDB',/^mongodb(\+srv)?:/]].find(([,x])=>x.test(l.trim()))?.[0];
const startDb=c=>{const p=/^[\w+]+:\/\/[^\/?#]*\/([^?#]*)/.exec(c.to.link)?.[1]||'';try{return decodeURIComponent(p)}catch{return p}};
const dbAt=id=>id.includes('/')?id.slice(id.indexOf('/')+1):startDb(conn(id)),dbId=(c,n)=>n==startDb(c)?c.id:c.id+'/'+n;
// What to call it: with every database shown, the connection's name isn't enough
const called=id=>{const c=conn(id);return c?c.name+(c.all||id.includes('/')?' / '+dbAt(id):''):''};
// The makers' own logos. `alt` stays empty where the name is next to it
const mark=(t,alt='')=>`<img class="mark" src="logos/${t.toLowerCase()}.svg" alt="${alt}" ${alt?`title="${alt}"`:''} draggable="false">`;
// Screens that fill the window, without the list on the side
const wide=()=>/^(home|type|add)$/.test(S.view);
const plural=(n,one)=>`${n.toLocaleString()} ${one}${n==1?'':'s'}`;
// ---- Connecting ----
const PORT={PostgreSQL:'5432',MySQL:'3306',MariaDB:'3306',MongoDB:'27017'},BASE={PostgreSQL:'postgresql',MySQL:'mysql',MariaDB:'mariadb',MongoDB:'mongodb'},blank=()=>({type:'PostgreSQL',mode:'local'}),fresh=()=>({...blank(),easy:true}),isFile=()=>S.con.type=='SQLite';
const DEF=k=>({port:PORT[S.con.type],sshport:'22',host:S.con.mode=='local'?'localhost':'',key:S.key||''})[k]??'';
const HOLD=k=>({file:'~/shop.db',lnk:S.con.easy?'postgresql://user:password@host/shop':BASE[S.con.type]+'://'+(S.con.mode=='local'?'localhost':'user@db.example.com')+'/shop',host:'db.example.com',dbn:every()?'':'shop',sshhost:'gate.example.com',sshuser:'deploy',key:'~/.ssh/id_ed25519',show:dbName()||'Optional'})[k]||'';
// Whether to show every database on the server. A URL that names none can only mean that
const every=()=>!isFile()&&!!(S.con.all??(S.con.easy&&S.con.found?.nodb));
const val=k=>S.con[k]??DEF(k),by=()=>S.con.by||'key',nodes=()=>S.con.mode=='ssh'&&!isFile()?3:2;
const picked=k=>S.con.got?.[k],unpick=k=>{const g={...S.con.got};delete g[k];S.con.got=g};
// Whether a password is saved for this field. A passphrase only belongs to its own key
const had=k=>S.con.had?.[k]&&(k!='phrase'||val('key')==S.con.had.key);
const input=(k,o={})=>`<input type="${o.pw?'password':'text'}" id="${k}" ${o.pw?'data-s':'data-k'}="${k}" autocomplete="off" autocapitalize="off" autocorrect="off" spellcheck="false" ${o.num?'inputmode="numeric" pattern="[0-9]+"':''} ${o.name?`aria-label="${o.name}"`:''} placeholder="${esc(o.pw&&had(k)?'Unchanged':o.opt?HOLD(k)||'Optional':HOLD(k))}" ${o.opt||o.pw&&had(k)||o.pw&&k!='sshpw'?'':'required'} value="${esc(o.pw?SEC[k]||'':val(k))}">`;
const fld=(k,label,o={})=>!o.file?row(k,label,input(k,o),o):picked(k)?row(k,label,`<div class="file"><div class="got">${I.tick}<span title="${esc(val(k))}">${esc(val(k).split('/').pop())}</span><small>Chosen</small><button type="button" class="quiet" id="${k}-x" data-a="unfile" data-v="${k}" aria-label="Remove ${esc(val(k))}">${I.x}</button></div><button type="button" id="${k}-b" data-a="file" data-v="${k}" aria-label="Change file: ${label}, now ${esc(val(k))}">Change</button></div>`,{...o,text:1}):row(k,label,`<div class="file">${input(k,o)}<button type="button" id="${k}-b" data-a="file" data-v="${k}" aria-label="Choose file: ${label}">Choose</button></div>`,o);
// ---- Reading a pasted URL ----
// Takes it out of a line like DATABASE_URL="…", and drops what only other programs need, like +asyncpg
function tidy(t){t=t.trim();const m=/\b(postgres(?:ql)?|mysql|mariadb|mongodb)(\+\w+)?:\/\//i.exec(t);
 if(!m){const f=/^["'`]?(?:sqlite3?:(?:\/\/)?|file:(?:\/\/)?|(?=~?\/|[a-z]:\\))(.+?)["'`]?$/i.exec(t.replace(/^\w+=(?=["'`]?(sqlite|file):)/i,''));if(!f||/^\/\//.test(t))return'';return'sqlite://'+(/^["'`]?(sqlite|file)/i.test(t.replace(/^\w+=/,''))?f[1]:f[1].split('/').map(encodeURIComponent).join('/'))}
 const q=t[m.index-1]||'';let l=t.slice(m.index+m[0].length);l=/["'`]/.test(q)?l.split(q)[0]:q?l.split(/\s/)[0]:l;
 // Providers leave a gap for the password, which is asked for instead
 l=l.replace(/^([^:@\/]*):(\[your[-_ ]password\]|<(db_)?password>)@/i,'$1@');
 // A password with / ? or # in it, that should have been written as %2F and so on
 const a=l.split(/[\/?#]/)[0],w=/^([^:@\/?#]*):(.*)@([^@\/?#]+(?:[\/?#][^@]*)?)$/.exec(l);
 if(!a.includes('@')&&w&&!/^[^:]*:\d+$/.test(a))l=`${w[1]}:${w[2].replace(/[\/?#@]/g,encodeURIComponent)}@${w[3]}`;
 return m[1].toLowerCase()+(/^\+srv$/i.test(m[2]||'')?'+srv':'')+'://'+l}
const plain=x=>{try{return decodeURIComponent(x)}catch{return x}};
const near=h=>!h||/^(localhost|127(\.\d+){3}|\[::1\])$/i.test(h);
// Which database it is, where, and what is missing
function read(t){const l=tidy(t),type=typeOf(l);if(!type)return null;if(type=='SQLite')return{type,mode:'local',file:fileOf(l),lnk:l};
 const [,who='',at,rest]=/^[\w+]+:\/\/(?:([^@\/?#]*)@)?([^\/?#]*)(.*)$/.exec(l),q=rest.split('?')[1]||'',to=/(?:^|&)host=([^&]*)/.exec(q)?.[1];
 const hosts=(at||(to&&!/^(\/|%2f)/i.test(to)?to:'')).split(',').map(h=>h.replace(/:\d+$/,'')),
  ssl=/(^|&)ssl-?mode=(require|verify)/i.test(q)||type=='PostgreSQL'&&/(^|&)sslmode=no-verify/i.test(q)||/(^|&)(ssl|tls|usessl|requiressl)=(true|1|\{)/i.test(q);
 return{type,mode:hosts.every(near)&&!ssl&&!/^mongodb\+srv/.test(l)?'local':'ssl',lnk:l,host:hosts[0],db:plain(/^\/([^?#]*)/.exec(rest)?.[1]||''),nodb:!/^\/[^?#]/.test(rest),nopw:!!who&&!who.includes(':')}}
// The URL with the name in the Database field. MongoDB goes on looking for the user where it did before
function whole(){const f=S.con.found;if(!f)return'';const n=val('dbn').trim();if(n==(f.db||''))return f.lnk;
 const l=f.lnk.replace(/^([\w+]+:\/\/[^\/?#]*)(\/[^?#]*)?/,(_,a)=>a+'/'+encodeURIComponent(n));
 return/^mongodb:.*@/.test(l)&&!/authsource=/i.test(l)?l+(l.includes('?')?'&':'?')+'authSource='+encodeURIComponent(f.db||'admin'):l}
const alldb=()=>`<label class="tickl"><input type="checkbox" id="alldb" data-c="alldb" ${every()?'checked':''}>Show all databases</label>`;
const dbRow=()=>row('dbn','Database',`<div class="alldb">${input('dbn',{opt:every()})}${alldb()}</div>`,every()?{tip:'The one to open first. Leave it empty if you don’t know.'}:{});
// Without a name of its own, a connection is called after its database or server
const title=()=>val('show').trim()||dbName()||(every()&&S.con.mode!='local'&&host(link()))||(every()?S.con.type:'Database');
// Switching between a link and separate fields carries over what was typed
function split(){const c=S.con,m=/^([\w+]+):\/\/(?:([^:@\/]*)(?::([^@\/]*))?@)?([^:\/?]+)(?::(\d+))?(?:\/([^?]*))?(\?.*)?$/.exec((c.lnk||'').trim());if(!m)return false;const d=x=>{try{return decodeURIComponent(x||'')}catch{return x}};
 Object.assign(c,{sch:m[1],user:d(m[2]),host:m[4],port:m[5]||PORT[c.type],dbn:d(m[6]),qs:m[7]||''});if(m[3])SEC.pw=d(m[3]);return true}
const SCHEME=()=>typeOf((S.con.sch||'')+':')==S.con.type?S.con.sch:BASE[S.con.type];
function joined(){const c=S.con,u=val('user').trim(),h=val('host').trim(),srv=/\+srv$/.test(SCHEME());
 return `${SCHEME()}://${u?encodeURIComponent(u)+'@':''}${/:/.test(h)&&h[0]!='['?`[${h}]`:h}${srv||val('port')==PORT[c.type]?'':':'+val('port')}/${encodeURIComponent(val('dbn').trim())}${c.qs||''}`}
// Providers hand out mysql:// links for MariaDB too
const link=()=>isFile()?'sqlite://'+val('file').trim().split('/').map(encodeURIComponent).join('/'):S.con.easy?whole():S.con.how=='parts'?joined():val('lnk').trim().replace(/^mysql:/,S.con.type=='MariaDB'?'mariadb:':'mysql:');
function dbName(){if(isFile())return val('file').trim().split('/').pop().replace(/\.(db3?|sqlite3?)$/i,'');const m=/^[\w+]+:\/\/[^\/?#]+\/([^?#]*)/.exec(link());try{return decodeURIComponent(m?.[1]||'')}catch{return m[1]}}
// What the app needs to connect. Passwords go along separately from the link
function target(){const c=S.con,ssl=()=>{const check=(c.ssl||'check')=='check',v=k=>val(k).trim()||null;return{check,ca:check?v('ca'):null,cert:v('cert'),key:v('ckey')}},h=val('sshhost').trim();
 return{link:link(),password:isFile()?null:SEC.pw||null,place:c.mode=='local'||isFile()?'local':c.mode=='ssl'?{online:ssl()}:{ssh:{server:{server:`${val('sshuser').trim()}@${h.includes(':')?`[${h}]`:h}:${val('sshport')}`,sign_in:by()=='key'?{key:{file:val('key').trim(),passphrase:SEC.phrase||null}}:by()=='pass'?{password:SEC.sshpw||''}:{agent:{}},jump:val('jump').trim()||null,trust:c.trust||[]},ssl:c.ssl=='off'?null:ssl()}}}}
// The other way round, to change a saved connection
function form(s){const p=s.to.place,h=p.ssh,l=h?h.ssl:p.online,c={...blank(),id:s.id,show:s.name,keep:s.keep,all:!!s.all,type:kind(s),lnk:s.to.link,file:kind(s)=='SQLite'?fileOf(s.to.link):'',mode:h?'ssh':l?'ssl':'local'};
 if(l)Object.assign(c,{ssl:l.check?'check':'on',ca:l.ca||'',cert:l.cert||'',ckey:l.key||''});else if(h)c.ssl='off';
 if(h){const m=/^(.*)@(?:\[(.*)\]|([^:]*)):(\d+)$/.exec(h.server.server)||[],i=h.server.sign_in;Object.assign(c,{sshuser:m[1],sshhost:m[2]||m[3],sshport:m[4],jump:h.server.jump||'',by:i.key?'key':i.agent?'agent':'pass',key:i.key?.file})}
 const i=h?.server.sign_in;c.had={pw:s.to.password!=null,sshpw:i?.password!=null,phrase:i?.key?.passphrase!=null,key:c.key};
 c.got=Object.fromEntries(['key','ca','cert','ckey','file'].filter(k=>c[k]).map(k=>[k,true]));
 return c}
// One button for each part that can be tried out, with the result next to it
const WORKS={ssh:()=>'SSH works',ssl:()=>S.con.ssl=='on'?'Encrypted. The certificate wasn’t checked.':'SSL works, and this is really your server',all:()=>'Everything works'};
const result=p=>{const c=S.con,r=c.res?.[p];return `<span class="hint" role="status">${c.busy==p?'Testing':!r?'':r=='ok'?`<span class="yes">${I.tick}${WORKS[p]()}</span>`:`<span class="err">${esc(r)}</span>`}</span>`};
const tester=(p,label,tip)=>row('try-'+p,'',`<div class="row"><button type="button" id="try-${p}" data-a="try" data-v="${p}" ${S.con.busy?'disabled':''}>${label}</button>${info('try-'+p,label,tip)}${result(p)}</div>`);
// Hidden options that differ from the usual, so nothing important is out of sight
const changed=()=>{const c=S.con,far=c.mode!='local',ssh=c.mode=='ssh',ssl=c.ssl||'check',has=k=>val(k).trim();return[far&&ssl=='on'&&'certificate not checked',ssh&&ssl=='off'&&'SSL off',far&&(ssl=='check'&&has('ca')||ssl!='off'&&(has('cert')||has('ckey')))&&'own certificates',c.keep===false&&'passwords not remembered'].filter(Boolean)};
// Tries out all of it or one part, or connects for good
async function attempt(part,go){if(S.view=='home'){S.from='home';S.view='add'}const c=S.con,ssh=nodes()==3,mine=begin(),what=go?'go':part;
 Object.assign(c,{busy:what,err:null,fp:null,next:[part,go],res:{...c.res,[what]:null}});if(part!='ssl')c.st=['ok','run','idle'];draw();
 try{const s=await run(go?{do:'connect',job,id:c.id||null,name:title(),to:target(),keep:c.keep!==false,all:every()}:{do:'test',job,id:c.id||null,to:target(),part,all:every()});
  if(go){delete S.dbs[s.id];await refresh()}if(mine!=seq)return;c.busy=null;c.res[what]='ok';if(part!='ssl')c.st=['ok','ok',part=='ssh'?'idle':'ok'];draw();
  if(go){SEC={};await new Promise(r=>setTimeout(r,matchMedia('(prefers-reduced-motion:reduce)').matches?50:650));if(mine==seq){S.db=null;openDb(s.id)}}}
 catch(e){if(mine!=seq)return;c.busy=null;c.fp=e.fingerprint;
  if(!c.fp){const way=ssh&&e.at=='ssh';if(part=='all'){c.err=say(e);c.st=e.at=='form'?null:way||!ssh?['ok','bad','idle']:['ok','ok','bad'];if(ssh)c.tab=way?'ssh':'db'}else{c.res[part]=say(e);if(part=='ssh')c.st=['ok','bad','idle']}}
  draw();if(part=='all'||c.fp)document.querySelector('.fix')?.scrollIntoView({block:'nearest'});$('trust')?.focus({preventScroll:true})}}
const refresh=async()=>{const r=await run({do:'list'});S.list=r.connections;S.key=r.key||'';if(!S.told&&r.notice)S.notice=r.notice;S.told=true};
const notice=()=>S.notice?`<div class="note bad" role="alert"><p>${esc(S.notice)}</p><button type="button" id="gotit" data-a="gotit">Got it</button></div>`:'';
const update=()=>{const u=S.up;return u?`<div class="note${u.err?' bad':''}" role="status"><p>${u.err?esc(u.err):`Pairbase ${esc(u.version)} is available.`}</p><button type="button" id="update" data-a="update" ${u.busy?'disabled':''}>${u.busy?'Updating':u.err?'Try again':'Update and restart'}</button></div>`:''};
// Being offline is no reason to bother anyone, so a failed check stays quiet
const checkUpdate=async()=>{if(S.up)return;try{const version=await invoke('update_check');if(version){S.up={version};if(S.view=='home')draw()}}catch{}};
// ---- Browsing ----
const DR={};// Edits not saved yet, per table: row key, then field
const tkey=(id=S.db.id,t=S.db.t)=>[id,t.schema||'',t.name].join('|'),drafts=()=>DR[tkey()]||{},hidden=()=>P.hide[tkey()]||[];
const text1=f=>f.text||f.kind=='string',isNum=f=>/^((tiny|small|medium|big)?int(eger|\d)?|numeric|decimal|double|real|float\d?|long|money|oid|year)\b/.test(f.kind);
const NAMES=[['contains','contains'],['equal','is'],['not_equal','is not'],['less','is less than'],['less_or_equal','is at most'],['greater','is more than'],['greater_or_equal','is at least'],['empty','is empty'],['not_empty','is not empty']];
const tests=f=>NAMES.filter(([k])=>/empty$/.test(k)||(k=='contains'?!isMongo(S.db.id)||/string|mixed/.test(f.kind):f.ordered));
// MongoDB values come as JSON; ids, dates and exact numbers read better without it
const pretty=c=>{if(c.text==null||!c.json||c.text[0]!='{')return c.text;try{const o=JSON.parse(c.text),k=Object.keys(o);if(k.length==1&&/^\$(oid|date|numberDecimal|numberLong)$/.test(k[0])&&typeof o[k[0]]=='string')return o[k[0]]}catch{}return c.text};
// What someone typed, as the database needs it
function typed(f,c,t){if(t==null||t===''&&!text1(f)&&!f.choices.length&&!(c?.text!=null&&!c.json&&isMongo(S.db.id)))return null;if(!isMongo(S.db.id))return t;
 if(c&&c.text!=null&&!c.json||f.kind=='string')return t;const x=t.trim();
 if(f.kind=='objectId'&&/^[\da-f]{24}$/i.test(x))return{$oid:x};
 if(f.kind=='date'){const d=new Date(x);if(isNaN(d))throw Error(`“${f.name}” needs a date, like 2026-01-31T12:00:00Z.`);return{$date:d.toISOString()}}
 if(f.kind=='decimal'&&!isNaN(x))return{$numberDecimal:x};
 if(/^-?\d+$/.test(x)&&!Number.isSafeInteger(+x))return{$numberLong:x};
 try{return JSON.parse(x)}catch{if(/^(mixed|null)$/.test(f.kind))return t;throw Error(`“${t.slice(0,40)}” doesn’t fit in “${f.name}”, which holds ${f.kind}.`)}}
const tests2=()=>S.db.conds.filter(c=>/empty$/.test(c.op)||c.v!=='').map(c=>{const f=field(c.f);return{field:c.f,is:/empty$/.test(c.op)?c.op:{[c.op]:c.op=='contains'?c.v:typed(f,null,c.v)}}});
const field=n=>S.db.page.fields.find(f=>f.name==n);
const look=()=>{const d=S.db;return{schema:d.t.schema,table:d.t.name,conditions:d.page?tests2():d.pre||[],any:d.any,search:d.q,sort:d.sort}};
const sameTable=(a,b)=>a&&b&&a.name==b.name&&(a.schema||null)==(b.schema||null);
// The other databases on the same server
async function loadDbs(id){const k=one(id);if(!conn(id)?.all)return;try{S.dbs[k]=await run({do:'databases',id:k});if(!wide())side()}catch{}}
// The list of tables may have changed since it was last read
async function freshTables(d){try{const l=await run({do:'tables',id:d.id});if(S.db!=d)return;d.tables=l;const t=l.find(x=>sameTable(x,d.t));if(t)d.t=t;if(!wide())side()}catch{}}
async function openDb(id,t,pre){const mine=begin(),j=job;S.view='data';if(S.db?.id!=id||!S.db.tables)S.db={id,tables:null,tq:''};const d=S.db,old=d.tables;d.err=null;d.t=old?.length?d.t:null;draw(1);
 try{const l=old?.length?old:await call({do:'tables',id,job:j});if(mine!=seq)return;d.tables=l;if(!S.dbs[one(id)])loadDbs(id);const p=t||P.tab[id],f=l.find(x=>sameTable(x,p))||l.find(x=>!x.view)||l[0];if(!f){ended(mine);draw();return}await openTable(f,pre);if(old?.length)freshTables(d)}
 catch(e){if(mine==seq){d.err=say(e);draw()}}}
function openTable(t,pre){Object.assign(S.db,{t,page:null,count:null,conds:[],pre,any:false,q:'',sort:[],sel:new Set,fopen:false,pop:null,docs:false,err:null,cur:null,more:null});P.tab[S.db.id]={schema:t.schema,name:t.name};keepP();S.view='data';return load(1)}
const MOST=10000;// The most rows on screen
// Reads the first rows. With `top` it starts over, otherwise as many as are on screen now
async function load(top){const d=S.db,t0=performance.now();let l;
 try{l=look()}catch(e){toast(esc(e.message));return}
 const mine=begin(),j=job;d.busy=true;d.adding=false;d.more=null;d.sel=new Set;document.body.classList.add('busy');if(d.page){if($('stat'))$('stat').innerHTML=stat();paint()}else draw(top);
 try{const p=await call({do:'browse',id:d.id,look:{...l,offset:0,limit:Math.max(P.rows,top?0:d.next||0)},job:j});if(mine!=seq)return;const first=!d.page;d.page=p;d.look=l;d.next=p.rows.length;d.count=null;d.cur=null;d.ms=Math.round(performance.now()-t0);d.err=null;
  if(first&&d.pre){d.conds=d.pre.map(c=>{const[op,v]=Object.entries(c.is)[0];return{f:c.field,op,v}});d.fopen=true}}
 catch(e){if(mine!=seq)return;d.err=say(e)}
 d.busy=false;draw();if(top)rowsTop();if(d.err){ended(mine);return}
 await tally(d,mine,j);nearEnd()}
// Counts in the background. A full page needs no counting
async function tally(d,mine,j){if(!d.page.more){ended(mine);return}
 try{const n=await run({do:'count',id:d.id,look:d.look,job:j});if(mine==seq){d.count=n;restat()}}catch{}ended(mine)}
const restat=()=>{if($('stat')&&S.view=='data'&&S.db.page)$('stat').innerHTML=stat()};
// Adds the next rows below the ones that are there
async function addMore(){const d=S.db,p=d.page;if(S.view!='data'||!p?.more||d.busy||d.adding||d.more||p.rows.length>=MOST)return;
 const mine=begin(),j=job,from=p.rows.length;d.adding=true;restat();
 try{const n=await call({do:'browse',id:d.id,look:{...d.look,offset:d.next,limit:Math.min(P.rows,MOST-from)},job:j});if(mine!=seq||d.page!=p)return;
  d.next+=n.rows.length;
  // Rows added by others meanwhile push some we already have further down
  const have=new Set(p.rows.map(r=>r.key.length?JSON.stringify(r.key):null));p.rows.push(...n.rows.filter(r=>!r.key.length||!have.has(JSON.stringify(r.key))));p.more=n.more;
  const box=document.querySelector('.docs')||document.querySelector('.rows tbody');box?.insertAdjacentHTML('beforeend',d.docs?docs(from):rowsHtml(from));if($('all'))$('all').checked=false}
 catch(e){if(mine!=seq)return;d.more=say(e)}
 d.adding=false;restat();if(d.more){ended(mine);return}
 if(d.count||!p.more)ended(mine);else await tally(d,mine,j);nearEnd()}
// In a narrow window the whole page scrolls instead of the rows
function nearEnd(){const r=S.view=='data'&&document.querySelector('.rows');if(!r)return;const w=r.scrollHeight>r.clientHeight+1||innerWidth>860?r:document.scrollingElement;if(w.scrollHeight-w.scrollTop-w.clientHeight<400)addMore()}
document.addEventListener('scroll',nearEnd,true);
const rowsTop=()=>document.querySelector('.rows')?.scrollTo(0,0);
const show=t=>t==null?'<i class="nil">empty</i>':t===''?'<i class="nil">""</i>':esc(t.length>300?t.slice(0,300)+'…':t).replace(/\n/g,' ↵ ');
const canEdit=f=>!S.db.page.locked&&!f.key&&!f.generated;
const cellIn=(ri,fi)=>{const p=S.db.page,r=p.rows[ri],f=p.fields[fi],c=r.cells[fi],d=drafts()[JSON.stringify(r.key)]?.[f.name],t=d?d.show:pretty(c);return `<td data-r="${ri}" data-f="${fi}" tabindex="-1" class="${isNum(f)?'num':''} ${d?'ch':''} ${f.key?'id':''}">${show(t)}${c.cut&&!d?'…':''}${f.points_to&&t!=null&&!d?`<button class="go2" tabindex="-1" data-a="follow" data-r="${ri}" data-f="${fi}" aria-label="Open this row in ${esc(f.points_to.table)}" title="Open in ${esc(f.points_to.table)}">${I.go}</button>`:''}</td>`};
// The one cell that Tab reaches. Arrow keys go on from there
const roam=()=>{const t=document.querySelector('.rows .grid tbody'),c=S.view=='data'&&S.db?.cur;if(!t||t.querySelector('td[tabindex="0"]'))return;const n=c&&at(...c)||t.querySelector('td[data-f]');if(n)n.tabIndex=0};
const shown=()=>S.db.page.fields.map((f,i)=>[f,i]).filter(([f])=>!hidden().includes(f.name));
const picks=()=>S.db.page.rows[0]?.key.length&&!S.db.page.locked;
const docs=(from=0)=>S.db.page.rows.slice(from).map(r=>`<pre>${esc(JSON.stringify(Object.fromEntries(shown().filter(([,i])=>r.cells[i].text!=null).map(([f,i])=>{const c=r.cells[i];let v=c.text;if(c.json&&!c.cut)try{v=JSON.parse(v)}catch{}return[f.name,c.cut?v+'…':v]})),null,2))}</pre>`).join('');
const rowsHtml=(from=0)=>{const d=S.db,k=picks(),cols=shown();return d.page.rows.slice(from).map((r,n)=>{const i=from+n;return `<tr><td class="tk0"><div>${k?`<span class="tick"><input type="checkbox" tabindex="-1" data-c="sel" data-i="${i}" id="x${i}" aria-label="Choose row ${esc(r.key.join(', '))}" ${d.sel.has(i)?'checked':''}></span>`:''}<button tabindex="-1" data-a="row" data-v="${i}" aria-label="Open the whole row" title="Open the whole row">${I.open}</button></div></td>${cols.map(([,fi])=>cellIn(i,fi)).join('')}</tr>`}).join('')};
function grid(){const d=S.db,p=d.page;
 if(d.docs)return `<div class="rows docs" role="region" tabindex="0" aria-label="${esc(d.t.name)}">${docs()}</div>`;
 return `<div class="scroll rows" role="region" aria-label="${esc(d.t.name)}"><table class="grid"><thead><tr><th class="tk0">${picks()?`<span class="tick"><input type="checkbox" id="all" data-c="all" aria-label="Choose every row shown" ${d.sel.size&&d.sel.size==p.rows.length?'checked':''}></span>`:''}</th>${shown().map(([f])=>{const s=d.sort.findIndex(x=>x.field==f.name),o=d.sort[s];return `<th class="${isNum(f)?'num':''}" ${o?`aria-sort="${o.down?'descending':'ascending'}"`:''}>${f.ordered?`<button class="sort" id="s-${esc(f.name)}" data-a="sort" data-v="${esc(f.name)}" title="Sort. Hold Shift to sort by more than one">`:''}${esc(f.name)}<em>${esc(f.kind)}</em>${o?(o.down?I.down:I.up)+(d.sort.length>1?s+1:''):''}${f.ordered?'</button>':''}</th>`}).join('')}</tr></thead><tbody>${rowsHtml()}</tbody></table></div>`}
const stat=()=>{const d=S.db,p=d.page,n=p.rows.length,c=d.count,full=n>=MOST&&p.more;return `<span>${p.more?c&&c.rows>n?`${n.toLocaleString()} of ${c.rows.toLocaleString()}${c.more?'+':''} rows`:`First ${plural(n,'row')}`:n?plural(n,'row'):'No rows'}</span>${d.busy||d.adding?`<span class="slow">Loading <button id="halt" data-a="halt">Stop</button></span>`:d.more?`<span class="danger">${esc(d.more)}</span><button id="addm" data-a="addmore">Try again</button>`:full?'<span>Search or filter to see the rest</span>':`<span>${d.ms} ms</span>`}<span class="sp"></span><label>Load <select id="size" data-c="size" aria-label="Rows to load at a time">${[50,100,200,500,1000].map(x=>`<option ${x==P.rows?'selected':''}>${x}</option>`).join('')}</select> at a time</label>`};
const bars=()=>{const d=S.db,x=Object.values(drafts()),n=x.reduce((s,r)=>s+Object.keys(r).length,0);
 return (d.sel.size?`<div class="act two row"><p><b>${plural(d.sel.size,'row')} chosen</b></p><button id="cp" data-a="copyrows">Copy</button><button id="del" class="danger" data-a="del">Delete</button></div>`:'')+(n?`<div class="act two row"><p><b>${plural(n,'value')} changed in ${plural(x.length,'row')}.</b> Nothing is saved yet.</p><button class="go" id="ok" data-a="save">Review ${key(MOD+'↵')}</button><button id="dd" data-a="drop">Discard</button></div>`:'')};
let told=false;const tell=()=>{const left=Object.values(DR).some(t=>Object.keys(t).length);if(left!=told){told=left;invoke('unsaved',{left}).catch(()=>{})}};
const paint=()=>{tell();if($('bars'))$('bars').innerHTML=bars()};
function setDraft(r,f,c,t){const v=typed(f,c,t),k=JSON.stringify(r.key),D=DR[tkey()]??={},same=t==null||v==null?c.text==null:c.text!=null&&t===pretty(c);
 if(same){if(D[k]){delete D[k][f.name];if(!Object.keys(D[k]).length)delete D[k]}}else(D[k]??={})[f.name]={v,show:v==null?null:t}}
// Editing in place. Long values open the whole row instead
const at=(r,f)=>document.querySelector(`td[data-r="${r}"][data-f="${f}"]`);
function edit(td){const ri=+td.dataset.r,fi=+td.dataset.f,p=S.db.page,r=p.rows[ri],f=p.fields[fi],c=r.cells[fi];
 if(!canEdit(f)){toast(esc(p.locked?why(p.locked):f.key?`“${f.name}” identifies the row, so it can’t be changed here.`:`“${f.name}” is filled in by the database.`));return}
 const d=drafts()[JSON.stringify(r.key)]?.[f.name],t=d?d.show:pretty(c);if(c.cut||(t||'').length>80||/\n/.test(t||'')){openRow(ri,f.name);return}
 td.className='ed';td.innerHTML=`<div>${f.choices.length?`<select aria-label="${esc(f.name)}">${f.can_be_empty||t==null?`<option value="" ${t==null?'selected':''}>empty</option>`:''}${f.choices.map(o=>`<option value="${esc(o)}" ${o==t?'selected':''}>${esc(o)}</option>`).join('')}</select>`:`<input type="text" aria-label="${esc(f.name)}" spellcheck="false" autocomplete="off" value="${esc(t??'')}">${f.can_be_empty&&text1(f)?'<button type="button" tabindex="-1">Empty</button>':''}`}</div>`;
 const e=td.querySelector('input,select'),none=td.querySelector('button');let over;e.focus();e.select?.();
 const end=(v,dr,df)=>{if(over)return;over=true;if(v!==undefined)try{setDraft(r,f,c,v)}catch(x){toast(esc(x.message))}td.outerHTML=cellIn(ri,fi);paint();if(dr!=null)(at(ri+dr,step(fi,df))||at(ri,fi)).focus();else roam()};
 // Leaving an untouched empty value alone keeps it empty
 const v=()=>f.choices.length?e.value||null:t==null&&e.value===''?null:e.value;
 e.onkeydown=k=>{k.stopPropagation();if(k.key=='Enter'){k.preventDefault();end(v(),1,0)}else if(k.key=='Escape'){k.preventDefault();end(undefined,0,0)}else if(k.key=='Tab'){k.preventDefault();end(v(),0,k.shiftKey?-1:1)}};
 e.onblur=()=>end(v());if(none){none.onmousedown=x=>x.preventDefault();none.onclick=x=>{x.stopPropagation();end(null,0,0)}}}
const step=(fi,by)=>{const l=S.view=='sql'?[...S.sql[S.db.id].page.fields.keys()]:shown().map(x=>x[1]);return l[Math.max(0,Math.min(l.length-1,l.indexOf(fi)+by))]};
// One value of a query's result. A shortened one is read again in full
async function openCell(ri,fi){const id=S.db.id,q=S.sql[id],p=q.page,f=p.fields[fi],c=p.rows[ri]?.cells[fi];if(!c)return;let t=c.text;
 if(c.cut)try{t=await call({do:'value',id,sql:q.ran,row:ri,column:fi});if(t==null||!t.startsWith(c.text)){toast('The result has changed since. Run the query again.');return}}catch(e){toast(esc(say(e)));return}
 if(S.view!='sql')return;await sheet(top2(esc(f.name),esc(f.kind))+`<div class="sb">${t==null?'<i class="nil">empty</i>':`<textarea id="whole" rows="${Math.min(20,Math.max(4,Math.ceil(t.length/70),t.split('\n').length))}" readonly aria-label="${esc(f.name)}">${esc('\n'+t)}</textarea>`}</div><div class="sf"><button type="button" data-a="shut">Close</button>${t==null?'':'<button type="button" data-a="copywhole">Copy</button>'}</div>`);at(ri,fi)?.focus()}
const sqlGrid=p=>`<div class="scroll rows" role="region" aria-label="Result"><table class="grid"><thead><tr>${p.fields.map(f=>`<th class="${isNum(f)?'num':''}">${esc(f.name)}<em>${esc(f.kind)}</em></th>`).join('')}</tr></thead><tbody>${p.rows.map((r,ri)=>`<tr>${r.cells.map((c,i)=>`<td data-r="${ri}" data-f="${i}" tabindex="-1" class="${isNum(p.fields[i])?'num':''}">${show(c.text)}${c.cut?'…':''}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;
// ---- Dialogs ----
let done;const sheet=(html,wide)=>new Promise(r=>{done?.(null);done=r;$('sheet').innerHTML=`<form method="dialog">${html}</form>`;if(!$('sheet').open)$('sheet').showModal()});
const close=v=>{const d=done;done=null;$('sheet').close();d?.(v)};
const top2=(h,p)=>`<div class="st"><h2>${h}</h2>${p?`<p>${p}</p>`:''}</div>`,foot=(ok,cls='go',more='')=>`<div class="sf"><button class="${cls}" id="sok">${ok}</button><button type="button" class="quiet" data-a="shut">Cancel</button>${more}</div>`;
async function askSecrets(c,e){const f={password:'Database password',ssh:'SSH password',phrase:'Key passphrase'},l=e.asks;
 const ok=await sheet(top2(`Connect to ${esc(c.name)}`,e.why?`<span class="danger">${esc(e.why)}</span>`:'Its passwords aren’t remembered.')+`<div class="sb">${l.map(k=>row('a-'+k,f[k],`<input type="password" id="a-${k}" value="${esc(e.kept?.[k]||'')}">`)).join('')}</div>`+foot('Connect'));
 return ok&&{secrets:Object.fromEntries(l.map(k=>[k,ok['a-'+k]]))}}
async function askTrust(c,e){const ok=await sheet(top2('Is this the right SSH server?','Pairbase hasn’t seen it before. Compare this fingerprint with the one from whoever runs the server.')+`<div class="sb"><code>${esc(e.fingerprint)}</code></div>`+foot('Yes, connect'));return ok&&{trust:e.fingerprint,secrets:e.kept||{}}}
const box1=(f,t,o)=>{const id='v-'+f.name,ro=o.ro?'readonly':'',long=(t||'').length>60||/\n/.test(t||'')||/^(json|jsonb|xml|object|array)$/.test(f.kind);
 const hint=o.add?f.has_default?'Filled in automatically':f.can_be_empty?'Empty':'Needed':'Empty',need=o.add&&!f.has_default&&!f.can_be_empty?'required':'';
 const ctl=f.choices.length&&!o.ro?`<select id="${esc(id)}" ${need}>${o.add||f.can_be_empty||t==null?`<option value="">${hint}</option>`:''}${f.choices.map(x=>`<option value="${esc(x)}" ${x==t?'selected':''}>${esc(x)}</option>`).join('')}</select>`:long?`<textarea id="${esc(id)}" rows="${Math.min(12,Math.max(3,Math.ceil((t||'').length/60),(t||'').split('\n').length))}" ${ro} placeholder="${hint}" spellcheck="false">${esc('\n'+(t??''))}</textarea>`:`<input type="text" id="${esc(id)}" ${ro} ${need} placeholder="${hint}" autocomplete="off" spellcheck="false" value="${esc(t??'')}">`;
 return `<div class="f"><div class="lab"><label for="${esc(id)}">${esc(f.name)}</label><em>${esc(f.kind)}</em></div><div class="ctl">${ctl}${!o.ro&&!o.add&&f.can_be_empty&&text1(f)?`<label class="tickl"><input type="checkbox" id="${esc('n-'+f.name)}" data-c="nil" ${t==null?'checked':''}>Empty</label>`:''}</div></div>`};
async function openRow(ri,focus){const d=S.db,p=d.page;let r=p.rows[ri];if(!r)return;
 if(r.key.length&&r.cells.some(c=>c.cut))try{const x=await call({do:'browse',id:d.id,look:{schema:d.t.schema,table:d.t.name,keys:[r.key],full:true,limit:1}});if(!x.rows[0]){toast('This row is gone. Refresh to see the current rows.');return}r={key:r.key,cells:p.fields.map(f=>{const i=x.fields.findIndex(y=>y.name==f.name);return i<0?{text:null}:x.rows[0].cells[i]})}}catch(e){toast(esc(say(e)));return}
 const D=drafts()[JSON.stringify(r.key)]||{},now=p.fields.map((f,i)=>D[f.name]?D[f.name].show:pretty(r.cells[i])),any=p.fields.some(canEdit);
 const w=sheet(top2(esc(d.t.name)+(r.key.length&&!isMongo(d.id)?` ${esc(r.key.join(', '))}`:''),p.locked?esc(why(p.locked)):'')+`<div class="sb">${p.fields.map((f,i)=>box1(f,now[i],{ro:!canEdit(f)})).join('')}</div>`+(any?foot('Keep these changes'):`<div class="sf"><button type="button" data-a="shut">Close</button></div>`));
 if(focus)$('v-'+focus)?.focus();const v=await w;if(!v)return;
 p.fields.forEach((f,i)=>{if(!canEdit(f))return;let t=v['v-'+f.name];if(v['n-'+f.name]||f.choices.length&&t===''||now[i]==null&&t===''&&!('n-'+f.name in v))t=null;if(t!==now[i])try{setDraft(r,f,r.cells[i],t)}catch(x){toast(esc(x.message))}});draw()}
async function addRow(){const d=S.db,p=d.page,m=isMongo(d.id);
 const v=await sheet(top2(`Add to ${esc(d.t.name)}`,m?'Write the document as JSON. Its _id is filled in by itself.':'You can check it before it is saved.')+`<div class="sb">${m?`<textarea id="doc" rows="12" spellcheck="false" aria-label="Document">${esc('\n{\n'+p.fields.filter(f=>!f.key).slice(0,12).map(f=>`  ${JSON.stringify(f.name)}: ${f.kind=='string'?'""':'null'}`).join(',\n')+'\n}')}</textarea>`:p.fields.filter(f=>!f.generated).map(f=>box1(f,null,{add:1})).join('')}</div>`+foot('Review'));
 if(!v)return;let o={};try{if(m)o=JSON.parse(v.doc);else for(const f of p.fields)if(!f.generated&&v['v-'+f.name])o[f.name]=v['v-'+f.name]}catch(e){toast('This isn’t valid JSON: '+esc(e.message));return}
 review({action:'insert',rows:[o]})}
// ---- Changing ----
async function review(c){const d=S.db,id=d.id,mine=begin();d.busy=true;restat();c={schema:d.t.schema,table:d.t.name,...c};
 try{const p=await call({do:'preview',id,change:c,job});if(mine!=seq){run({do:'discard',preview:p.id}).catch(()=>{});return}leave();if(!p.rows.length){toast('Nothing would change.');return}S.rev={...p,id2:p.id,db:id,c,on:new Set(p.rows.keys()),tk:tkey()};keepPlace();go('review')}catch(e){if(mine!=seq)return;leave();restat();toast(esc(say(e)))}}
const label=r=>{const o=(r.after||r.before).find(x=>x[0]=='_id');return o?pretty(o[1]):r.key.join(', ')||'New row'},same=(a,b)=>a?.text===b?.text&&!!a?.json==!!b?.json;
const word=(a,n,t)=>`${({insert:'Add',delete:'Delete'})[a]||'Change'} ${plural(n,'row')} ${({insert:'to',delete:'from'})[a]||'in'} ${esc(t)}`;
function rowsTable(rows,a,on,back){const tick=(i,n=1)=>on?`<td rowspan="${n}"><label class="tick"><input type="checkbox" id="r${i}" data-c="one" data-i="${i}" ${on.has(i)?'checked':''} aria-label="Include ${esc(label(rows[i]))}"></label></td>`:'',head=on?`<th><span class="tick"><input type="checkbox" id="every" data-c="every" aria-label="Include every row" ${on.size==rows.length?'checked':''}></span></th>`:'';
 if(a=='insert'||a=='delete'){const f=[...new Set(rows.flatMap(r=>(r.before||r.after).map(x=>x[0])))];return `<div class="scroll tall" tabindex="0" aria-label="Rows"><table class="grid ${on?'tk':''}"><thead><tr>${head}${f.map(x=>`<th>${esc(x)}</th>`).join('')}</tr></thead><tbody>${rows.map((r,i)=>{const m=Object.fromEntries(r.before||r.after);return `<tr>${tick(i)}${f.map(x=>`<td class="${(a=='delete')!=!!back?'old':''}">${m[x]?show(pretty(m[x])):a=='insert'&&on?'<i class="nil">automatic</i>':show(null)}</td>`).join('')}</tr>`}).join('')}</tbody></table></div>`}
 return `<div class="scroll tall" tabindex="0" aria-label="Before and after values"><table class="rv ${on?'tk':''}"><thead><tr>${head}<th>Row</th><th>Column</th><th>${back?'Before':'Now'}</th><th>After</th></tr></thead><tbody>${rows.map((r,i)=>{const b=Object.fromEntries(r.before),l=r.after.filter(([k,v])=>!same(b[k],v));return l.map(([k,v],j)=>`<tr>${j?'':tick(i,l.length)+`<td rowspan="${l.length}"><code>${esc(label(r))}</code></td>`}<td>${esc(k)}</td><td class="old">${b[k]?show(pretty(b[k])):show(null)}</td><td><span class="new">${show(pretty(v))}</span></td></tr>`).join('')}).join('')}</tbody></table></div>`}
const loadHist=async()=>{try{const h=await run({do:'history'});S.hist=h.entries;S.lost=h.damaged;S.histErr=null}catch(e){S.hist=[];S.lost=0;S.histErr=say(e)}};
const when=t=>{const d=new Date(t*1000),n=new Date;return d.toDateString()==n.toDateString()?'Today, '+d.toLocaleTimeString([],{hour:'numeric',minute:'2-digit'}):d.toLocaleDateString([],{day:'numeric',month:'short',year:d.getFullYear()==n.getFullYear()?undefined:'numeric'})};
const did=e=>`${({insert:'Added',delete:'Deleted'})[e.action]||'Changed'} ${plural(e.count,'row')} ${({insert:'to',delete:'from'})[e.action]||'in'} ${esc(e.table)}`,ofDb=e=>(S.list.find(c=>c.id==e.via&&c.source==e.source)||S.list.find(c=>c.source==e.source))?.name||(e.via?.includes('/')&&called(e.via))||e.source.replace(/^\w+:\/\//,'');
const UNSURE='The connection was lost while saving, so check the table to see whether this went through.';
const headd=(h,p)=>`<div class="top"><h1>${h}</h1>${p?`<p>${p}</p>`:''}</div>`;
// ---- AI tools ----
// What a tool wants to do or may do, in words
const wants=(a,n,t)=>word(a,n,t).replace(/^./,c=>c.toLowerCase()),cols=l=>l.length>3?`${l.length} columns`:l.map(esc).join(', ');
const allows=(x,n)=>`${({insert:'add',delete:'delete'})[x.action]||`change ${cols(x.columns)} in`} up to ${plural(n,'row')} ${({insert:'to',delete:'from'})[x.action]||'of'} ${esc(x.table)} at a time`;
const LV=[['','Off'],['look','Only look'],['suggest','Suggest changes']];
// Asks what is waiting. A new one pops up unless something else is being decided
async function waiting(){try{S.wait=await run({do:'ai_waiting'})}catch{return}
 const a=S.ask;if(a&&!a.busy&&!a.err&&!S.wait.some(w=>w.id==a.id)){a.gone=true;paintAsk()}
 else if(a&&$('askleft')){const n=S.wait.filter(w=>w.id!=a.id).length;$('askleft').textContent=n?n+' more waiting':''}
 if(!wide())side();if(S.view=='ai'||S.view=='home')draw();nextAsk()}
const later2=new Set;
function nextAsk(){const n=!S.ask&&S.wait.find(w=>!later2.has(w.id));if(n)openAsk(n.id)}
async function openAsk(id){const a=S.ask={id,busy:true};
 try{Object.assign(a,await run({do:'ai_look',change:id}))}catch{if(S.ask==a)S.ask=null;S.wait=S.wait.filter(w=>w.id!=id);nextAsk();return}
 if(S.ask!=a)return;Object.assign(a,{busy:false,lasts:'once',early:true,on:a.list.length==a.count?new Set(a.list.keys()):null});
 paintAsk();if(!$('ask').open)$('ask').showModal();$('askh').focus();
 // Someone may be typing or clicking just as this appears
 setTimeout(()=>{a.early=false;if(S.ask==a)paintAsk()},900)}
const some=a=>!!a.on&&a.on.size<a.count;
// What this can do, most serious first
function risks(a){const c=conn(a.connection),l=[],t=esc(a.table),of=a.total&&!a.whole?` of ${a.total.rows.toLocaleString()}${a.total.more?'+':''}`:'';
 if(a.whole)l.push([1,'This is the whole table',a.action=='delete'?`Nothing stays in ${t}.`:`No row in ${t} keeps its current ${cols(a.columns)}.`]);
 else if(a.action!='insert')l.push([a.action=='delete'||a.bulk,`${a.count.toLocaleString()}${of} ${a.count==1&&!of?'row':'rows'} ${a.action=='delete'?'will be deleted':'will change'}`,a.action=='delete'?'All their values go with them.':`Only ${cols(a.columns)}. Everything else stays.`]);
 else l.push([a.bulk,`${plural(a.count,'new row')}`,'Nothing that is there now changes.']);
 if(a.clears)l.push([1,'Values are emptied','The current ones are taken out and nothing is put in their place.']);
 if(c&&c.to.place!='local')l.push([a.risky,'This is an online database','Apps and people using it see the change at once.']);
 l.push([0,'You can undo it later','Under Changes, unless someone edits these rows first. What other programs do with it meanwhile can’t be taken back.']);return l}
function lasting(a){if(!a.up_to)return `<p class="hint">A change to a whole table always asks, so this counts only once.</p>`;if(some(a))return `<p class="hint">You left rows out, so this counts only once.</p>`;
 const what=`${esc(a.who)} may ${allows(a,a.up_to)} in ${esc(conn(a.connection)?.name||'')}`;
 return `<div class="lasts"><span id="lasts-l">Approve</span>${pick('lasts',[['once','This time'],['today','For today'],['always','Always']],a.lasts)}</div><p class="hint">${a.lasts=='once'?'The next change asks again.':`${a.lasts=='today'?`Until midnight, ${what}`:what+' from now on,'} without asking. More than that still asks.`}</p>`}
function paintAsk(){const a=S.ask,d=$('ask');if(!a)return;const f=d.contains(document.activeElement)&&document.activeElement.id,o=d.querySelector('.tall'),at=o&&[o.scrollTop,o.scrollLeft],b=d.querySelector('.sb')?.scrollTop;
 const n=a.on?a.on.size:a.count,over=a.err||a.gone,left=S.wait.filter(w=>w.id!=a.id).length,verb=({insert:'Add',delete:'Delete'})[a.action]||'Change';
 d.innerHTML=`<div class="st"><h2 id="askh" tabindex="-1">${esc(a.who)} wants to ${wants(a.action,a.count,a.table)}</h2><p>${esc(conn(a.connection)?.name||'')}${a.schema!='public'?', '+esc(a.schema):''}.${over?'':' Nothing has changed yet.'}</p></div>
 <div class="sb">${over?`<div class="note bad" role="alert"><p><b>${a.err?esc(a.err):'This is no longer waiting. Nothing was changed.'}</b></p></div>`:''}<blockquote><span>Its reason</span>${esc(a.why)}</blockquote>
 ${over?'':`<ul class="facts">${risks(a).map(([bad,h,p])=>`<li class="${bad?'bad':''}">${bad?I.warn:I.info}<span><b>${h}</b>${p}</span></li>`).join('')}</ul>`}
 ${rowsTable(a.list,a.action,over?null:a.on)}${a.list.length<a.count?`<p class="hint">The first ${a.list.length} of ${a.count.toLocaleString()} rows.</p>`:''}${over?'':lasting(a)}</div>
 <div class="sf">${over?'<button id="askx" data-a="asklater">Close</button>':`<button class="go ${a.risky?'risk':''}" id="askok" data-a="askok" ${n&&!a.busy&&!a.early?'':'disabled'}>${a.busy?'Saving':`${verb} ${plural(n,'row')}`}</button><button id="askno" data-a="askno" ${a.busy?'disabled':''}>Reject</button><button class="quiet" id="askx" data-a="asklater" ${a.busy?'disabled':''}>Decide later</button>`}<span class="hint" id="askleft">${left?left+' more waiting':''}</span></div>`;
 const t=d.querySelector('.tall');if(at&&t)t.scrollTo(at[1],at[0]);if(b)d.querySelector('.sb').scrollTop=b;if(d.open)((f&&d.querySelector('#'+CSS.escape(f)+':not(:disabled)'))||$('askh')).focus({preventScroll:true})}
function endAsk(){S.ask=null;$('ask').close();waiting()}
// The rows on screen may be the ones that were changed
const reread=e=>{if(/^(changes|home)$/.test(S.view))loadHist().then(()=>/^(changes|home)$/.test(S.view)&&draw());else if(S.view=='data'&&S.db?.page&&e.via==S.db.id&&S.db.t?.name==e.table&&!document.querySelector('td.ed')&&!S.db.sel.size)load()};
const loadAi=async()=>{const [r,t]=await Promise.all([run({do:'ai_rules'}),run({do:'ai_tools'})]);S.ai=r;S.tools=t};
const waits=()=>`<ul class="log">${S.wait.map(w=>`<li><div><b>${esc(w.who)} wants to ${wants(w.action,w.count,w.table)}</b><p>${esc(conn(w.connection)?.name||'')}. ${esc(w.why)}</p></div><button class="go" id="w${w.id}" data-a="askopen" data-v="${w.id}">Review</button></li>`).join('')}</ul>`;
const types=()=>`<ul class="tiles types">${TYPES.map(t=>`<li><button id="ty-${t}" data-a="pick" data-v="${t}">${mark(t)}<b>${t}</b><span>${t=='SQLite'?'A file':'A server'}</span></button></li>`).join('')}</ul>`;
const DBS='PostgreSQL, MySQL, MariaDB, SQLite or MongoDB';
// All that most people need: the URL, and what it doesn't say
function easy(first){const c=S.con,f=c.found,all=c.res?.go=='ok',off=c.busy||all?'disabled':'';
 const seen=f?`<div class="kindof">${mark(f.type)}<b>${f.type}</b><span class="hint">${esc(f.type=='SQLite'?f.file.split('/').pop():f.mode=='local'?'On this computer':(f.host||'Online')+', with SSL')}</span></div>`:`<span class="hint">${/:\/\//.test(c.lnk||'')?`This isn’t a URL Pairbase knows. It works with ${DBS}.`:`Works with ${DBS}.`}</span>`;
 return `<form class="${first?'first':'ask'}" id="cf" tabindex="-1">${headd(first?'Connect your first database':'New connection','Paste the database URL. Pairbase works out the rest.')}${first?'':notice()}
 <div class="grpf">${row('lnk','Database URL',input('lnk')+`<div role="status">${seen}</div>`)}${f&&f.type!='SQLite'?dbRow():''}${f?.nopw?fld('pw','Password',{pw:1,opt:1,tip:'The URL has no password in it.'}):''}</div>
 <div class="row"><button class="go" id="test" ${off}>${c.busy=='go'?'Connecting':all?'Connected':'Connect'}</button>${first?'':`<button type="button" id="try-all" data-a="try" data-v="all" ${off}>Test connection</button><button type="button" class="quiet" id="cancel" data-a="${c.busy?'haltform':'back'}">Cancel</button>${result('all')}`}</div>
 <button type="button" id="details" data-a="details">Enter the details one by one</button></form>`}
// ---- Screens ----
const V={
home(){const l=S.hist.slice(0,5);
 return `<div class="home">${S.list.length?'<h1>Dashboard</h1>':''}${notice()}${update()}${S.wait.length?`<section><h2>Waiting for your approval</h2>${waits()}</section>`:''}
 ${S.list.length?`<section><h2>Databases</h2><ul class="tiles">${S.list.map(c=>`<li><button id="d${c.id}" data-a="db" data-v="${c.id}">${mark(kind(c))}<b title="${esc(c.name)}">${esc(c.name)}</b><span>${kind(c)}</span><small title="${esc(place(c))}">${c.to.place.ssh?I.ssh:''}<span>${esc(place(c))}</span></small></button><button class="quiet" id="g${c.id}" data-a="settings" data-v="${c.id}" aria-label="Settings for ${esc(c.name)}" title="Settings">${I.gear}</button></li>`).join('')}<li class="plus"><button id="dnew" data-a="another">${I.plus}New connection</button></li></ul></section>`:easy(true)}
 ${S.list.length||l.length||S.histErr?`<section><div class="shead"><h2>Recent changes</h2>${l.length?'<button class="quiet" id="allch" data-a="changes">All changes</button>':''}</div>${S.histErr?`<div class="note bad" role="alert"><p>${esc(S.histErr)}</p></div>`:l.length?`<ul class="log">${l.map(e=>`<li><div><b>${did(e)}</b><p>${esc(ofDb(e))}, ${when(e.at).replace(/^T/,'t')}${e.by?`, suggested by ${esc(e.by.who)}`:''}${/ing$/.test(e.state)?'. Unclear whether it was saved':''}</p></div><button class="${e.state=='undone'?'quiet':''}" id="o${e.id}" data-a="entry" data-v="${e.id}">${({undone:'Undone',applied:'Undo'})[e.state]||'Look'}</button></li>`).join('')}</ul>`:'<p class="hint">Nothing has been changed yet. Changes you make show up here, and you can undo them.</p>'}</section>`:''}</div>`},
type(){return `<div class="home">${headd('New connection','Which type of database is it?')}${types()}<div class="row"><button id="useurl" data-a="another">Paste a URL instead</button><button class="quiet" id="cancel" data-a="back">Cancel</button></div></div>`},
add(){const c=S.con,ssh=nodes()==3,tab=ssh&&c.tab=='ssh'?'ssh':'db',N=nodes(),st=i=>c.st?.[i]||'idle',all=c.res?.go=='ok';
 const ns=[{art:'laptop',h:'This computer',p:'Ready',st:st(0)}],on=(i,run,ok,off,no)=>({ok,run,bad:no,idle:off})[st(i)];
 if(ssh)ns.push({art:'gate',h:'SSH server',p:c.fp?'Waiting for you to approve it':esc(on(1,'Signing in','Signed in',val('sshhost')||'Not connected yet','Stopped here')),st:st(1)});
 if(isFile())ns.push({art:'db',h:'SQLite file',p:on(1,'Opening','Opened','Not opened yet','Stopped here'),st:st(1)});else ns.push({art:'db',h:c.easy&&!c.found?'Your database':c.type+' database',p:on(N-1,'Signing in',c.mode=='local'?'Signed in':c.mode=='ssh'&&c.ssl=='off'?'Signed in through SSH':'Signed in, encrypted with SSL','Not connected yet','Stopped here'),st:st(N-1)});
 return `<div class="set">${c.easy?easy():`<form class="ask" id="cf" tabindex="-1">${headd(c.id?'Connection settings':'New connection')}${c.id?'':notice()}
 <div class="grpf">${fld('show','Name',{opt:1})}${row('type','Type',`<div class="kindof">${mark(c.type)}<b>${c.type}</b>${c.id?'':'<button type="button" id="retype" data-a="retype">Change</button>'}</div>`,{text:1})}${isFile()?fld('file','File',{file:1,tip:'The database file itself, often ending in .db or .sqlite.'}):choice('mode','Location',[['local','This computer'],['ssl','Online'],['ssh','Behind SSH']],c.mode)}</div>
 ${ssh?`<div class="tabs2" role="tablist" aria-label="Connection details">${[['db','Database',I.db],['ssh','SSH',I.ssh]].map(([k,l,i])=>`<button type="button" role="tab" id="t-${k}" data-a="ctab" data-v="${k}" aria-controls="p-${k}" aria-selected="${tab==k}" ${tab==k?'':'tabindex="-1"'} ${k=='ssh'&&st(1)=='bad'?'class="bad"':''}>${i}${l}</button>`).join('')}</div>`:''}${isFile()?'':`
 <div class="grpf" id="p-db" ${ssh?'role="tabpanel" aria-labelledby="t-db"':''} ${tab=='db'?'':'hidden'}>${c.how=='parts'?row('host','Host',`<div class="pair">${input('host')}${input('port',{num:1,name:'Port'})}<button type="button" id="how" data-a="how" aria-label="Paste a link instead">Use link</button></div>`,ssh?{tip:'As the SSH server sees it. Often localhost.'}:{})+dbRow()+fld('user','User',{opt:1}):row('lnk','Link',`<div class="file">${input('lnk')}<button type="button" id="how" data-a="how" aria-label="Fill in host, port and user instead">Details</button></div>`,{tip:'Paste the link you got from your provider, or press Details to fill in host, port and user.'+(ssh?' The host is as the SSH server sees it, often localhost.':'')})+row('alldb','',alldb())}${fld('pw','Password',{pw:1,opt:1})}
 <div class="row" style="gap:4px 12px"><button type="button" class="link" id="more" data-a="opts" aria-expanded="${!!c.more}">${c.more?'Hide':'Show'} advanced options</button>${!c.more&&changed().length?`<span class="hint">Changed: ${changed().join(', ')}</span>`:''}</div>${c.more?`<div class="grpf" id="adv">${c.mode=='local'?'':`${choice('ssl','SSL',[['check','Check'],['on','Encrypt only'],...(ssh?[['off','Off']]:[])],c.ssl||'check','Check makes sure this is really your server. Encrypt only skips that.'+(ssh?' Off relies on SSH alone.':''),{on:'<span class="hint">Doesn’t check who is on the other end</span>',off:'<span class="hint">Not encrypted between the SSH server and the database</span>'}[c.ssl]||'')}${c.ssl=='off'?'':`${(c.ssl||'check')=='check'?fld('ca','CA certificate',{file:1,opt:1,tip:'Only if your provider gave you one.'}):''}${fld('cert','Client certificate',{file:1,opt:1})}${fld('ckey','Client key',{file:1,opt:1})}${tester('ssl','Test SSL','Checks only the encryption and certificate. Your database password isn’t sent.')}`}`}${row('keep','',`<div class="row" style="gap:2px"><label class="tickl"><input type="checkbox" id="keep" data-c="keep" ${c.keep===false?'':'checked'}>Remember passwords</label>${info('keep','Remember passwords',c.keep===false?'You’ll be asked again each time you start Pairbase.':'Kept in this computer’s keychain.')}</div>`)}</div>`:''}</div>`}
 ${ssh?`<div class="grpf" id="p-ssh" role="tabpanel" aria-labelledby="t-ssh" ${tab=='ssh'?'':'hidden'}>${row('sshhost','Host',`<div class="pair">${input('sshhost')}${input('sshport',{num:1,name:'SSH port'})}</div>`)}${fld('sshuser','User')}${choice('by','Sign in with',[['pass','Password'],['key','Key file'],['agent','SSH agent']],by(),by()=='agent'?'Uses the keys already loaded on this computer.':'')}${by()=='key'?fld('key','Private key',{file:1})+fld('phrase','Passphrase',{pw:1,opt:1,tip:'Only if your key has one.'}):by()=='pass'?fld('sshpw','Password',{pw:1}):''}
 ${tester('ssh','Test SSH','Checks only the way into the SSH server. The database isn’t contacted.')}
 <div class="row" style="gap:4px 12px"><button type="button" class="link" id="smore" data-a="sopts" aria-expanded="${!!c.smore}">${c.smore?'Hide':'Show'} advanced options</button>${!c.smore&&val('jump').trim()?'<span class="hint">Changed: jump server</span>':''}</div>${c.smore?fld('jump','Jump server',{opt:1,tip:'Another SSH server to pass through first, like you@jump.example.com.'}):''}</div>`:''}
 <div class="row"><button class="go" id="test" ${c.busy||all?'disabled':''}>${c.busy=='go'?'Connecting':all?'Connected':c.id?'Save and connect':'Connect'}</button><button type="button" id="try-all" data-a="try" data-v="all" ${c.busy||all?'disabled':''}>Test connection</button>${c.id&&!c.busy&&!all?`<button type="button" id="keepset" data-a="keepset">Save</button>`:''}${c.busy?'<button type="button" class="quiet" id="cancel" data-a="haltform">Cancel</button>':'<button type="button" class="quiet" id="cancel" data-a="back">Cancel</button>'}${c.id?'<button type="button" class="quiet danger" id="forget" data-a="forget">Remove</button>':''}${result('all')}</div></form>`}
 <section class="pit" aria-label="Connection progress">${scene(c.type+c.mode,ns)}${c.fp?`<div class="fix" role="alert"><p><b>Is this the right SSH server?</b>Pairbase hasn’t seen it before. Compare this fingerprint with the one from whoever runs it.<br><code>${esc(c.fp)}</code></p><button class="go" id="trust" data-a="trust">Yes, continue</button></div>`:c.err?`<div class="fix err" role="alert"><p><b>Couldn’t connect</b>${esc(c.err)}</p></div>`:''}</section></div>`},
data(){const d=S.db,p=d.page,no=d.t&&p;
 const err=d.err?`<div class="note bad" role="alert"><p><b>${esc(d.err)}</b></p><div class="row"><button id="again" data-a="again">Try again</button>${d.tables?'':'<button id="set" data-a="settings">Connection settings</button>'}</div></div>`:'';
 if(!d.t)return err||(d.tables?'<div class="none">This database has no tables yet.<button id="again" data-a="again">Refresh</button></div>':'<div class="none">Connecting<button id="halt" class="slow" data-a="halt">Cancel</button></div>');
 if(!no)return err||'<div class="none">Loading<button id="halt" class="slow" data-a="halt">Stop</button></div>';
 return err+(d.fopen?`<div class="flt">${d.conds.map((c,i)=>{const f=field(c.f)||p.fields[0];return `<div><select id="cf${i}" data-c="cf" data-i="${i}" aria-label="Column">${p.fields.map(x=>`<option value="${esc(x.name)}" ${x.name==c.f?'selected':''}>${esc(x.name)}</option>`).join('')}</select><select id="co${i}" data-c="co" data-i="${i}" aria-label="Condition">${tests(f).map(([k,l])=>`<option value="${k}" ${k==c.op?'selected':''}>${l}</option>`).join('')}</select>${/empty$/.test(c.op)?'':f.choices.length&&c.op!='contains'?`<select id="cv${i}" data-c="cv" data-i="${i}" aria-label="Value"><option value="">Choose</option>${f.choices.map(o=>`<option value="${esc(o)}" ${o==c.v?'selected':''}>${esc(o)}</option>`).join('')}</select>`:`<input type="text" id="cv${i}" data-c="cv" data-i="${i}" value="${esc(c.v)}" placeholder="Value" aria-label="Value" autocomplete="off" spellcheck="false">`}<button class="quiet" data-a="cx" data-v="${i}" aria-label="Remove this filter">${I.x}</button></div>`}).join('')}<div><button class="quiet" id="cadd" data-a="cadd">${I.plus}Add a filter</button>${d.conds.length>1?`<select id="any" data-c="any" aria-label="How filters combine"><option value="">All must match</option><option value="1" ${d.any?'selected':''}>Any may match</option></select>`:''}${d.conds.length?'<button class="quiet" id="cclr" data-a="cclr">Clear</button>':''}</div></div>`:'')+
 (p.rows.length?grid():`<div class="none">${d.q||d.conds.length?'No rows match.':'This table is empty.'}</div>`)+`<div class="stat" id="stat">${stat()}</div><div id="bars">${bars()}</div>`},
sql(){const q=S.sql[S.db.id]??={text:''},p=q.page;
 return `<div class="sqlb"><textarea id="sqlt" data-q spellcheck="false" autocomplete="off" aria-label="SQL query" placeholder="SELECT * FROM …">${esc('\n'+q.text)}</textarea><div class="row"><button class="go" id="ok" data-a="runsql" ${q.busy?'disabled':''}>${q.busy?'Running':'Run'} ${key(MOD+'↵')}</button>${q.busy?'<button id="halt" data-a="haltsql">Stop</button>':''}<span class="hint">Only reads. The database refuses changes from here.</span></div></div>${q.err?`<div class="note bad" role="alert"><p><b>${esc(q.err)}</b></p></div>`:''}${p?(p.rows.length?sqlGrid(p):'<div class="none">No rows.</div>')+`<div class="stat"><span>${p.more?'First ':''}${plural(p.rows.length,'row')}</span><span>${q.ms} ms</span><span class="sp"></span><button id="sqcp" data-a="copysql">Copy</button><button id="sqcsv" data-a="exportsql" data-v="csv">Save as CSV</button><button id="sqjs" data-a="exportsql" data-v="json">Save as JSON</button></div>`:''}`},
review(){const r=S.rev,n=r.on.size,a=r.c.action;
 return headd(word(a,r.rows.length,r.c.table)+'?',`Nothing has changed yet in ${esc(called(r.db))}. You can undo this later.`)+(r.err?`<div class="note bad" role="alert"><p><b>${esc(r.err)}</b></p></div>`:'')+rowsTable(r.rows,a,r.on)+
 `<div class="act row"><button class="go" id="ok" data-a="apply" ${n&&!r.busy?'':'disabled'}>${r.busy?'Saving':word(a,n,'').replace(/ (to|in|from) $/,'')} ${key(MOD+'↵')}</button><button id="no" data-a="unrev">Back</button></div>`},
changes(){const l=S.hist;return headd('Changes','Every change made through Pairbase on this computer.')+(S.lost?`<div class="note bad" role="alert"><p><b>${plural(S.lost,'record')} can’t be read</b> so ${S.lost==1?'that change':'those changes'} can’t be undone here.</p></div>`:'')+(S.histErr?`<div class="note bad" role="alert"><p><b>${esc(S.histErr)}</b></p><button id="histagain" data-a="changes">Try again</button></div>`:l.length?`<ul class="iss">${l.map(e=>`<li><span class="dot ${e.state}" aria-hidden="true"></span><div><b>${did(e)}</b>${/ing$/.test(e.state)?'<p>Unclear whether it was saved</p>':''}${e.by?`<p>${esc(e.by.who)}${e.by.unasked?', by a permission you gave':''}: ${esc(e.by.why)}</p>`:''}</div><code>${esc(ofDb(e))}</code><time>${when(e.at)}</time>${e.state=='undone'?`<button class="quiet" data-a="entry" data-v="${e.id}">Undone</button>`:`<button id="o${e.id}" data-a="entry" data-v="${e.id}">${e.state=='applied'?'Undo':'Look'}</button>`}</li>`).join('')}</ul>`:S.lost?'':'<div class="none">Nothing has been changed yet.</div>')+(l.length||S.lost?'<div class="act row"><button class="quiet danger" id="wipe" data-a="wipe">Delete all records</button></div>':'')},
entry(){const e=S.ent,can=e.state!='undone';
 return headd(can?`Undo this change to ${plural(e.count,'row')}?`:did(e),can?`${did(e)}, ${esc(ofDb(e))}, ${when(e.at)}. Undoing puts everything back. If someone has edited these rows since, nothing happens.`:`${esc(ofDb(e))}, ${when(e.at)}. This was undone.`)+(e.err?`<div class="note bad" role="alert"><p><b>${esc(e.err)}</b></p></div>`:/ing$/.test(e.state)?`<div class="note"><p><b>${UNSURE}</b></p></div>`:'')+(e.also_changed.length?`<div class="note"><p>The database also changed ${esc(e.also_changed.join(', '))} by itself. That may not go back exactly.</p></div>`:'')+(e.by?`<div class="note"><p><b>${esc(e.by.who)} suggested this</b> and ${e.by.unasked?'a permission you gave allowed it':'you approved it'}. Its reason: ${esc(e.by.why)}</p></div>`:'')+rowsTable(e.rows,e.action,null,1)+
 `<div class="act row">${can?`<button class="go" id="ok" data-a="undo" ${e.busy?'disabled':''}>${e.busy?'Undoing':'Undo'} ${key(MOD+'↵')}</button>`:''}<button id="no" data-a="${S.back}">Back</button><button class="quiet danger" id="wipe" data-a="wipe" data-v="${e.id}" ${e.busy?'disabled':''}>Delete record</button></div>`}};
V.ai=()=>{const a=S.ai;if(!a)return `<div class="note bad" role="alert"><p><b>${esc(S.aiErr)}</b></p><button id="aiagain" data-a="ai">Try again</button></div>`;const on=Object.keys(a.access).length;
 return headd('AI access','Let AI tools on this computer read your databases and suggest changes. Nothing is changed without your approval.')+(a.trouble?`<div class="note bad" role="alert"><p><b>${esc(a.trouble)}</b></p></div>`:'')+
 (S.wait.length?`<section class="sec"><h2>Waiting for you</h2>${waits()}</section>`:'')+
 `<section class="sec"><h2>What it may do</h2>${S.list.length?`<div>${S.list.map(c=>`<div class="line"><span><b>${esc(c.name)}</b><span class="hint">${kind(c)}, ${esc(place(c))}${c.all?`. Only the database ${esc(startDb(c))}`:''}</span></span><div class="pick" role="radiogroup" aria-label="AI access to ${esc(c.name)}">${LV.map(([v,l])=>`<label><input type="radio" name="lv-${c.id}" id="lv-${c.id}-${v}" data-c="level" data-i="${c.id}" value="${v}" ${v==(a.access[c.id]||'')?'checked':''}>${l}</label>`).join('')}</div></div>`).join('')}</div><p class="hint">Rows an AI tool reads may be sent to the company behind it. The passwords you connect with never are.</p>`:'<p class="hint">Connect a database first.</p>'}</section>
 <section class="sec"><h2>AI tools</h2><ul class="log">${S.tools.map(t=>`<li><div><b>${t.name}</b><p>${t.connected?`Connected${a.seen[t.name]?`. Last used ${when(a.seen[t.name]).replace(/^T/,'t')}`:`. Restart ${t.name} if it doesn’t see Pairbase yet`}`:t.found?`Adds Pairbase to ${esc(t.file)}`:'Not found on this computer'}</p></div><div class="row"><button class="quiet" id="th-${t.id}" data-a="byhand" data-v="${t.id}" aria-expanded="${S.hand==t.id}">By hand</button>${t.connected?`<span class="yes">${I.tick}Connected</span>`:`<button id="tc-${t.id}" data-a="join" data-v="${t.id}" ${t.found&&S.joining!=t.id?'':'disabled'}>Connect</button>`}</div>${S.hand==t.id?`<div class="term"><div>Add this to ${esc(t.file)}<button class="quiet" id="tcopy" data-a="copyhand" data-v="${t.id}">Copy</button></div><pre>${esc(t.text)}</pre></div>`:''}</li>`).join('')}</ul>${on?'':'<p class="hint">Connected tools see nothing until you share a database above.</p>'}</section>
 <section class="sec"><h2>Allowed without asking</h2>${a.allow.length?`<ul class="log">${a.allow.map(g=>`<li><div><b>${esc(g.who)} may ${allows(g,g.rows)}</b><p>${esc(conn(g.connection)?.name||'')}, ${g.until?'until midnight':'always'}</p></div><button id="rv${g.id}" data-a="revoke" data-v="${g.id}">Ask again</button></li>`).join('')}</ul><p class="hint">Tools say their own name, so another program on this computer could use it. Changes to a whole table always ask.</p>`:'<p class="hint">Nothing. Every change asks you first.</p>'}</section>`};
const tableBar=()=>{const d=S.db,p=d.page,c=conn(d.id),m=isMongo(d.id),n=p?p.fields.length-shown().length:0;
 if(S.view=='sql')return `<div class="hd tb"><h1>SQL</h1><span class="where">${esc(called(d.id))}</span></div>`;
 return `<div class="hd tb"><h1 title="${esc(d.t?.name||'')}">${esc(d.t?.name||c.name)}</h1><span class="where">${d.t?esc(called(d.id)+(d.t.schema&&d.t.schema!='public'?', '+d.t.schema:'')):kind(c)}</span>${p?info('tb','this table',p.locked?'You can look, but not change anything here. '+why(p.locked):'Double-click a value to change it. Nothing is saved until you have reviewed it. With the keyboard: arrows move, Enter changes, Space opens the row, Shift+Space chooses it.'):''}${p?`<input type="text" id="q" value="${esc(d.q)}" placeholder="Search" aria-label="Search ${esc(d.t.name)}" autocomplete="off" spellcheck="false"><button id="fb" data-a="fopen" class="${d.fopen?'on':''}" aria-expanded="${!!d.fopen}">Filter${d.conds.length?' '+d.conds.length:''}</button><div class="popw"><button id="cb" data-a="pop" data-v="cols" aria-expanded="${d.pop=='cols'}" class="${n?'on':''}">Columns</button>${d.pop=='cols'?`<div class="pop">${p.fields.map((f,i)=>`<label><input type="checkbox" id="h${i}" data-c="col" data-v="${esc(f.name)}" ${hidden().includes(f.name)?'':'checked'}>${esc(f.name)}</label>`).join('')}${n?'<hr><button data-a="allcols" id="ac">Show all</button>':''}</div>`:''}</div>${p.locked?'':`<button id="add" data-a="add">Add</button>`}<div class="popw"><button id="mb" data-a="pop" data-v="more" aria-expanded="${d.pop=='more'}">More</button>${d.pop=='more'?`<div class="pop"><button data-a="again" id="rf">Refresh</button><button data-a="export" data-v="csv" id="ec">Save as CSV</button><button data-a="export" data-v="json" id="ej">Save as JSON</button>${m?`<button data-a="docs" id="dc">${d.docs?'Show as a table':'Show as documents'}</button>`:''}<hr><button data-a="settings" id="cs">Connection settings</button></div>`:''}</div>`:''}</div>`};
const tables=()=>{const d=S.db;if(!d.tables)return'';const q=d.tq.toLowerCase(),l=d.tables.filter(t=>(t.schema+'.'+t.name).toLowerCase().includes(q));
 return `<div class="tbls">${d.tables.length>12?`<input type="text" id="tq" value="${esc(d.tq)}" placeholder="Find a table" aria-label="Find a table" autocomplete="off" spellcheck="false">`:''}${l.map(t=>`<button data-a="table" data-v="${d.tables.indexOf(t)}" title="${esc(t.name)}" ${S.view=='data'&&d.t==t?'aria-current="page"':''}>${t.view?I.eyes:I.table}<span>${t.schema&&t.schema!='public'?esc(t.schema)+'.':''}${esc(t.name)}</span>${t.about!=null?`<small>${Intl.NumberFormat('en',{notation:'compact'}).format(t.about)}</small>`:''}</button>`).join('')||`<p>${d.tables.length?'No match':'No tables'}</p>`}${isMongo(d.id)?'':`<button id="nsql" data-a="sql" ${S.view=='sql'?'aria-current="page"':''}>${I.term}<span>SQL query</span></button>`}</div>`};
const inside=c=>{const l=c.all&&S.dbs[c.id],now=dbAt(S.db.id);return l?`<div class="tbls dbs">${(l.includes(now)?l:[now,...l]).map(n=>`<button id="b-${esc(dbId(c,n))}" data-a="db" data-v="${esc(dbId(c,n))}" title="${esc(n)}" aria-expanded="${n==now}">${I.db}<span>${esc(n)}</span></button>${n==now?tables():''}`).join('')}</div>`:tables()};
function side(){$('side').innerHTML=LOGO+`<button id="find" data-a="menu">${I.find}<span>Search</span>${key(MOD+'K')}</button><button id="nhome" data-a="home">${I.grid}<span>Dashboard</span></button><button id="nch" data-a="changes" ${/changes|entry/.test(S.view)?'aria-current="page"':''}>${I.changes}<span>Changes</span></button><button id="nai" data-a="ai" ${S.view=='ai'?'aria-current="page"':''}>${I.ai}<span>AI access</span>${S.wait.length?`<span class="n" aria-label="${S.wait.length} waiting">${S.wait.length}</span>`:''}</button><h2>Databases</h2>${S.list.map(c=>`<button id="n${c.id}" data-a="db" data-v="${c.id}">${mark(kind(c),kind(c))}<span>${esc(c.name)}</span></button>${one(S.db?.id)==c.id?inside(c):''}`).join('')}<button id="nadd" data-a="another">${I.plus}<span>New connection</span></button><div class="foot"><button id="theme" data-a="theme">${I.sun}<span>${light()?'Dark':'Light'} theme</span></button></div>`}
function draw(top){tipOff();
 const a=document.activeElement,f=a?.id,sel=a?.matches?.('input[type=text],input[type=password],textarea')?[a.selectionStart,a.selectionEnd]:null,was=document.querySelector('.tall,.ask,.rows'),old=was?.scrollTop,left=was?.scrollLeft,ns=$('side').scrollTop,cab=$('cable');
 const cell=a?.matches?.('td[data-f]')&&[a.dataset.r,a.dataset.f];tell();
 const full=wide();document.body.className=(full?'setup':/data|sql/.test(S.view)?'sheet':'')+(S.db?.busy?' busy':'');
 $('bar').innerHTML=LOGO+'<span></span>'+(S.view=='home'?`<div class="row"><button class="quiet" id="bai" data-a="ai">AI access${S.wait.length?` <span class="n">${S.wait.length}</span>`:''}</button><button class="quiet" id="bch" data-a="changes">Changes</button><button class="quiet" id="bth" data-a="theme" aria-label="${light()?'Dark':'Light'} theme" title="${light()?'Dark':'Light'} theme">${I.sun}</button></div>`:'<button class="quiet" id="close" data-a="back">Close</button>');
 paintTheme();if(!full)side();$('side').scrollTop=ns;
 $('main').innerHTML=full?V[S.view]():(/data|sql/.test(S.view)?tableBar():`<div class="hd">${S.view=='review'?`${esc(called(S.rev.db))} / ${esc(S.rev.c.table)}`:S.view=='ai'?'AI access':'Changes'}</div>`)+`<div class="body">${V[S.view]()}</div>`;
 // Keep the same drawing between steps so the plug visibly moves
 const neu=$('cable');
 if(cab&&neu&&cab.dataset.k==neu.dataset.k){neu.replaceWith(cab);cab.getBoundingClientRect();for(const q of ['.dev','.seg']){const b=neu.querySelectorAll(q);cab.querySelectorAll(q).forEach((x,i)=>{x.setAttribute('class',b[i].getAttribute('class'));if(q=='.seg'){const s=b[i].classList.contains('in')?'in':'out';x.querySelectorAll('path').forEach(p=>p.setAttribute('d',PATH[s]))}})}}
 if(top){$('main').scrollTop=0;if(innerWidth<=860)scrollTo(0,0);if(top!='boot')(document.querySelector('.ask')||$('main')).focus({preventScroll:true})}
 roam();
 if(!top){const s=document.querySelector('.tall,.ask,.rows');if(s&&old)s.scrollTop=old;if(s&&left)s.scrollLeft=left;const e=f&&$(f);if(cell)at(...cell)?.focus({preventScroll:true});if(e){e.focus({preventScroll:true});if(sel&&e.setSelectionRange)e.setSelectionRange(...sel)}}
}
let tt;function toast(m,id){clearTimeout(tt);$('toast').innerHTML=`<span>${m}</span>${id?`<button id="tu" data-a="entry" data-v="${id}">Undo</button>`:''}`;tt=setTimeout(()=>$('toast').innerHTML='',id?9000:6000)}
// Only the top of the table screen, so a menu opens at once however many rows there are
const topBar=()=>{tipOff();const f=document.activeElement?.id,t=document.querySelector('.tb');if(t)t.outerHTML=tableBar();if(f&&document.activeElement?.id!=f)$(f)?.focus({preventScroll:true})};
// Back to the same rows after reviewing a change
const keepPlace=()=>{const r=document.querySelector('.rows');S.db.at=r&&[r.scrollTop,r.scrollLeft]},putBack=()=>{const r=document.querySelector('.rows'),p=S.db?.at;if(r&&p)r.scrollTo(p[1],p[0])};
const go=v=>{clearTimeout(tt);$('toast').innerHTML='';S.view=v;draw(1)};
const A={
 home(){leave();SEC={};if(!S.list.length)S.con=fresh();go('home');loadHist().then(()=>S.view=='home'&&draw())},
 back(){S.from=='home'||!conn(S.db?.id)?A.home():openDb(S.db.id)},
 another(){leave();SEC={};if(!/^(type|add)$/.test(S.view))S.from=S.view;S.con=fresh();go('add');$('lnk').focus()},
 // What the URL said is filled in already
 details(){const c=S.con,f=c.found;if(S.view=='home')S.from='home';if(c.busy)leave();stale();c.all=every();c.easy=false;c.how='parts';
  if(!f){delete c.lnk;go('type');return}if(f.type!='SQLite'){c.lnk=whole();if(!split())c.how='link'}go('add');$('show').focus()},
 // Another type keeps what still fits, such as the name and the server
 retype(){leave();go('type')},
 pick(b){const c=S.con,t=b.dataset.v;if(t!=c.type)for(const x of ['lnk','port','sch','qs'])delete c[x];
  S.con.type=t;if(t=='SQLite')S.con.mode='local';stale();go('add');$(t=='SQLite'?'file-b':'show')?.focus()},
 settings(b){leave();SEC={};S.from=S.view;S.con=form(conn(b?.dataset.v||S.db.id));go('add')},
 async forget(){const c=conn(S.con.id);if(!await sheet(top2(`Remove ${esc(c.name)}?`,'Pairbase forgets this connection and its passwords. Your database isn’t touched. Changes made here can’t be undone until you connect it again.')+foot('Remove')))return;
  try{await run({do:'forget',id:c.id})}catch(e){toast(esc(say(e)));return}for(const k in DR)if(k.startsWith(c.id))delete DR[k];delete S.dbs[c.id];if(one(S.db?.id)==c.id)S.db=null;await refresh();A.home()},
 db(b){openDb(b.dataset.v)},table(b){openTable(S.db.tables[b.dataset.v])},
 async changes(){leave();await Promise.all([loadHist(),refresh().catch(()=>{})]);go('changes')},
 async ai(){leave();try{await loadAi()}catch(e){S.ai=null;S.aiErr=say(e)}go('ai')},
 askopen(b){later2.delete(b.dataset.v);if(!S.ask)openAsk(b.dataset.v)},
 asklater(){if(S.ask?.busy)return;if(S.ask)later2.add(S.ask.id);endAsk()},
 async askno(){const a=S.ask;if(!a||a.busy)return;a.busy=true;try{await run({do:'ai_reject',change:a.id})}catch{}endAsk();toast(`Rejected. ${esc(a.who)} is told.`)},
 async askok(){const a=S.ask;if(!a||a.busy||a.early||a.gone||a.err)return;const part=some(a),l=part||!a.up_to?'once':a.lasts;a.busy=true;paintAsk();
  try{const e=await run({do:'ai_approve',change:a.id,rows:part?[...a.on].sort((x,y)=>x-y):null,lasts:l=='today'?{until:Math.floor(new Date().setHours(24,0,0,0)/1000)}:l});endAsk();if(l!='once'&&S.view=='ai')loadAi().then(()=>draw(),()=>{});reread(e);toast(`${did(e)}.${e.note?' '+esc(say(e.note)):''}`,e.id)}
  catch(e){a.busy=false;a.err=say(e)+(e.kind=='unclear'||/nothing was/.test(e.message)?'':' Nothing was changed.');paintAsk()}},
 async revoke(b){try{S.ai=await run({do:'ai_revoke',rule:b.dataset.v});draw()}catch(e){toast(esc(say(e)))}},
 byhand(b){S.hand=S.hand==b.dataset.v?null:b.dataset.v;draw()},
 async copyhand(b){try{await navigator.clipboard.writeText(S.tools.find(t=>t.id==b.dataset.v).text);toast('Copied.')}catch{toast('Copying isn’t allowed here.')}},
 async join(b){const id=b.dataset.v,n=S.tools.find(t=>t.id==id);S.joining=id;draw();try{S.tools=await run({do:'ai_connect',tool:id});toast(`Connected. Restart ${n.name} to use it.`)}catch(e){S.hand=id;toast(esc(say(e)))}S.joining=null;if(S.view=='ai')draw()},
 async wipe(b){const id=b.dataset.v||null;if(!await sheet(top2(id?'Delete this record?':'Delete all records?',`Your database isn’t touched, but ${id?'this change':'these changes'} can no longer be undone.`)+foot('Delete')))return;
  try{await run({do:'erase',entry:id})}catch(e){toast(esc(say(e)));return}A.changes()},
 async entry(b){if(S.view!='entry')S.back=S.view=='home'?'home':'changes';leave();clearTimeout(tt);$('toast').innerHTML='';try{S.ent=await run({do:'entry',entry:b.dataset.v});go('entry')}catch(e){toast(esc(say(e)))}},
 async undo(){const e=S.ent;e.busy=true;e.err=null;draw();try{await call({do:'undo',entry:e.id});await loadHist();if(S.ent==e&&S.view=='entry')go(S.back);toast(`${plural(e.count,'row')} put back.`)}catch(x){e.err=say(x);e.busy=false;if(S.ent==e&&S.view=='entry')draw()}},
 async apply(){const r=S.rev;r.busy=true;r.err=null;draw();const on=[...r.on].sort((a,b)=>a-b);
  try{const e=await call({do:'apply',preview:r.id2,rows:on});if(r.c.action=='edit'){for(const i of on)delete DR[r.tk]?.[JSON.stringify(r.rows[i].key)]}if(r.c.action=='delete')for(const i of on)delete DR[r.tk]?.[JSON.stringify(r.rows[i].key)];if(S.rev==r&&S.view=='review'){S.view='data';draw(1);putBack();load()}toast(`${did(e)}.`,e.id)}
  catch(e){r.err=say(e);r.busy=false;if(S.rev==r&&S.view=='review')draw()}},
 unrev(){run({do:'discard',preview:S.rev.id2}).catch(()=>{});go('data');putBack()},
 save(){review({action:'edit',rows:Object.entries(drafts()).map(([k,s])=>({key:JSON.parse(k),set:Object.fromEntries(Object.entries(s).map(([f,x])=>[f,x.v]))}))})},
 drop(){delete DR[tkey()];draw()},
 del(){const d=S.db;review({action:'delete',filter:{keys:[...d.sel].map(i=>d.page.rows[i].key)}})},
 async copyrows(){const d=S.db,l=[...d.sel].sort((a,b)=>a-b).map(i=>shown().map(([,fi])=>(pretty(d.page.rows[i].cells[fi])??'').replace(/[\t\r\n]+/g,' ')).join('\t'));try{await navigator.clipboard.writeText([shown().map(([f])=>f.name).join('\t'),...l].join('\n'));toast(`${plural(l.length,'row')} copied.${[...d.sel].some(i=>d.page.rows[i].cells.some(c=>c.cut))?' Long values were shortened.':''}`)}catch{toast('Copying isn’t allowed here.')}},
 sort(b,e){const d=S.db,f=b.dataset.v,o=d.sort.find(s=>s.field==f),n=!o?{field:f,down:false}:o.down?null:{field:f,down:true};d.sort=e?.shiftKey?o?d.sort.map(s=>s==o?n:s).filter(Boolean):[...d.sort,n]:n?[n]:[];load(1)},
 addmore(){S.db.more=null;addMore()},
 again(){const d=S.db;d.pop=null;if(d.tables)loadDbs(d.id);if(d.tables?.length&&d.t){draw();load().then(()=>freshTables(d))}else{d.tables=null;openDb(d.id)}},
 // Stops what the screen is waiting for and says what is there now
 halt(){const d=S.db,first=!d.tables,more=d.adding;leave();if(first){A.home();return}if(more){d.more='Stopped.';restat();return}d.err=d.page?'Stopped, so these are the rows from before.':'Stopped.';draw()},
 haltform(){leave();Object.assign(S.con,{busy:null,st:null});draw()},
 haltsql(){halt(S.sql[S.db.id].job)},gotit(){S.notice=null;draw()},
 async update(){const u=S.up,show=()=>S.view=='home'&&draw();u.busy=true;u.err=null;show();try{await invoke('update_install')}catch(e){u.err=say(e)}u.busy=false;show()},
 async keepset(){const c=S.con;if(!$('cf').reportValidity())return;
  try{await run({do:'save',id:c.id,name:title(),to:target(),keep:c.keep!==false,all:every()});SEC={};await refresh();if(S.con!=c||S.view!='add')return;delete S.dbs[c.id];if(one(S.db?.id)==c.id)S.db=null;A.home();toast('Saved.')}catch(e){if(S.con==c){c.res={...c.res,all:say(e)};draw()}}},
 fopen(){const d=S.db;d.fopen=!d.fopen;if(d.fopen&&!d.conds.length)A.cadd();else draw()},
 cadd(){const d=S.db,f=shown()[0]?.[0]||d.page.fields[0];d.conds.push({f:f.name,op:tests(f)[0][0],v:''});draw();$('cf'+(d.conds.length-1))?.focus()},
 cx(b){const d=S.db;d.conds.splice(b.dataset.v,1);if(!d.conds.length)d.fopen=false;draw();load(1)},cclr(){const d=S.db;d.conds=[];d.fopen=false;draw();load(1)},
 pop(b){const d=S.db;d.pop=d.pop==b.dataset.v?null:b.dataset.v;topBar()},allcols(){delete P.hide[tkey()];keepP();draw()},
 docs(){S.db.docs=!S.db.docs;S.db.pop=null;draw();rowsTop()},
 async export(b){const d=S.db,csv=b.dataset.v=='csv';d.pop=null;draw();try{const r=await invoke('export',{id:d.id,what:{look:{look:look(),fields:shown().map(([f])=>f.name)}},csv});if(r)toast(`${plural(r.rows,'row')} saved.${r.more?' That is the limit for one file; use a filter to get the rest.':''}`)}catch(e){toast(esc(say(e)))}},
 follow(b){const p=S.db.page,f=p.fields[b.dataset.f],c=p.rows[b.dataset.r].cells[b.dataset.f],t=S.db.tables.find(x=>x.name==f.points_to.table&&(x.schema||'')==(f.points_to.schema||''));if(t)openTable(t,[{field:f.points_to.field,is:{equal:c.text}}]);else toast('You can’t read that table.')},
 row(b){openRow(+b.dataset.v)},add(){addRow()},
 sql(){leave();go('sql');$('sqlt').focus()},
 async runsql(){const id=S.db.id,q=S.sql[id];if(!q.text.trim()||q.busy)return;const mine=q.job=++jobs,sql=q.text;q.busy=true;q.err=null;draw();const t0=performance.now();try{q.page=await call({do:'query',id,sql,job:mine});q.ran=sql}catch(e){q.err=e?.kind=='stopped'?'Stopped.':say(e);q.page=null}q.ms=Math.round(performance.now()-t0);q.busy=false;q.job=null;if(S.view=='sql'&&S.db?.id==id)draw()},
 async copysql(){const p=S.sql[S.db.id].page,l=p.rows.map(r=>r.cells.map(c=>(c.text??'').replace(/[\t\r\n]+/g,' ')).join('\t'));try{await navigator.clipboard.writeText([p.fields.map(f=>f.name).join('\t'),...l].join('\n'));toast(`${plural(l.length,'row')} copied.${p.rows.some(r=>r.cells.some(c=>c.cut))?' Long values were shortened.':''}`)}catch{toast('Copying isn’t allowed here.')}},
 async exportsql(b){const id=S.db.id;try{const r=await invoke('export',{id,what:{sql:S.sql[id].ran},csv:b.dataset.v=='csv'});if(r)toast(`${plural(r.rows,'row')} saved.${r.more?' That is the limit for one file.':''}`)}catch(e){toast(esc(say(e)))}},
 async copywhole(){try{await navigator.clipboard.writeText($('whole').value);toast('Copied.')}catch{toast('Copying isn’t allowed here.')}close(null)},
 how(){const c=S.con;if(c.how=='parts'){if(['host','port','dbn','user'].some(k=>c[k]!=null))c.lnk=joined();c.how='link'}else{split();c.how='parts'}stale();draw();$(c.how=='parts'?'host':'lnk').focus()},
 ctab(b){S.con.tab=b.dataset.v;draw()},sopts(){S.con.smore=!S.con.smore;draw()},opts(){S.con.more=!S.con.more;draw()},
 // Testing SSH needs only the SSH fields
 try(b){const p=b.dataset.v,bad=p=='ssh'&&[...document.querySelectorAll('#p-ssh input')].find(x=>!x.checkValidity());if(p=='ssh'?bad:!$('cf').reportValidity()){if(bad)bad.reportValidity();return}if(known())attempt(p)},
 async file(b){const k=b.dataset.v,c=S.con,n=await invoke('pick_file',{database:k=='file'});if(n&&S.con==c){c[k]=n;c.got={...c.got,[k]:true};stale();draw();$(k+'-b')?.focus()}},
 unfile(b){const k=b.dataset.v;S.con[k]='';unpick(k);stale();draw();$(k)?.focus()},
 trust(){const c=S.con;c.trust=[...(c.trust||[]),c.fp];attempt(...c.next)},
 theme(){const to=!light();P.theme=to==sys.matches?null:to?'light':'dark';keepP();draw()},shut(){close(null)},
 menu(){$('cq').value='';pos=0;hits();$('cmd').showModal();$('cq').focus()},hit(b){$('cmd').close();ITEMS()[b.dataset.v][2]()}};
// What was typed changed, so the last result no longer says anything
const known=()=>{const c=S.con,l=$('lnk');if(!c.easy||c.found)return true;l.setCustomValidity('Paste a URL that starts with postgresql://, mysql://, mariadb://, mongodb:// or sqlite://');l.reportValidity();return false};
const stale=()=>{const c=S.con;if(c.busy)leave();Object.assign(c,{st:null,busy:null,res:null,err:null,fp:null,trust:null})};
// Command menu: every place and action, filtered as you type
let pos=0;
const ITEMS=()=>[...(S.db?.tables||[]).map(t=>[t.view?I.eyes:I.table,'Open '+(t.schema&&t.schema!='public'?t.schema+'.':'')+t.name,()=>openTable(t)]),...(S.db?.tables&&!isMongo(S.db.id)?[[I.term,'SQL query',()=>A.sql()]]:[]),[I.grid,'Dashboard',()=>A.home()],[I.changes,'Changes',()=>A.changes()],[I.ai,'AI access',()=>A.ai()],...S.list.flatMap(c=>[[mark(kind(c)),'Open '+c.name,()=>openDb(c.id)],...(c.all&&S.dbs[c.id]||[]).map(n=>[I.db,`Open ${c.name} / ${n}`,()=>openDb(dbId(c,n))])]),...(S.db?[[I.gear,'Connection settings',()=>A.settings()]]:[]),[I.plus,'New connection',()=>A.another()],[I.sun,`${light()?'Dark':'Light'} theme`,()=>A.theme()]];
function hits(){const q=$('cq').value.toLowerCase(),l=ITEMS().map((x,i)=>[...x,i]).filter(x=>x[1].toLowerCase().includes(q)).slice(0,60);pos=Math.max(0,Math.min(pos,l.length-1));
 $('hits').innerHTML=l.map((x,i)=>`<button tabindex="-1" data-a="hit" data-v="${x[3]}" aria-selected="${i==pos}">${x[0]}${esc(x[1])}</button>`).join('')||'<p>Nothing matches</p>';$('hits').children[pos]?.scrollIntoView({block:'nearest'})}
$('cq').addEventListener('input',()=>{pos=0;hits()});
$('cq').addEventListener('keydown',e=>{const d={ArrowDown:1,ArrowUp:-1}[e.key];if(d){e.preventDefault();pos+=d;hits()}else if(e.key=='Enter'){e.preventDefault();$('hits').querySelector('[aria-selected=true]')?.click()}});
$('cmd').addEventListener('click',e=>{if(e.target==$('cmd'))$('cmd').close()});
$('ask').addEventListener('cancel',e=>{e.preventDefault();A.asklater()});
$('sheet').addEventListener('cancel',e=>{e.preventDefault();close(null)});
// ---- Events ----
document.addEventListener('keydown',e=>{const m=e.metaKey||e.ctrlKey,k=e.key.toLowerCase(),td=e.target.closest?.('td[data-f]');
 // Nothing is approved by a shortcut
 if($('ask').open){if(m&&/^[krf]$|^enter$/.test(k))e.preventDefault();return}
 if(e.target.getAttribute?.('role')=='tab'){const to={ArrowLeft:'db',Home:'db',ArrowRight:'ssh',End:'ssh'}[e.key];if(to){e.preventDefault();S.con.tab=to;draw();$('t-'+to).focus()}return}
 if(m&&k=='k'&&!$('sheet').open){e.preventDefault();$('cmd').open?$('cmd').close():A.menu();return}
 if($('cmd').open)return;
 if(m&&k=='enter'){const b=($('sheet').open?['sok']:['ok','trust','test']).map($).find(b=>b&&!b.disabled);if(b){e.preventDefault();b.click()}return}
 if($('sheet').open)return;
 if(m&&k=='f'&&$('q')){e.preventDefault();$('q').select();return}
 if(m&&k=='r'){e.preventDefault();if(S.view=='data')A.again();return}
 if(k=='escape'&&S.db?.pop){S.db.pop=null;topBar();return}
 if(!td||e.target!=td)return;const r=+td.dataset.r,f=+td.dataset.f;
 const sql=S.view=='sql',pg=sql?S.sql[S.db.id].page:S.db.page;
 if(m&&k=='c'&&!String(getSelection())){e.preventDefault();const c=pg.rows[r].cells[f];navigator.clipboard.writeText(pretty(c)??'').then(()=>toast(c.cut?'Copied the start. Open the row for the whole value.':'Copied.'),()=>toast('Copying isn’t allowed here.'));return}
 const to={ArrowUp:[-1,0],ArrowDown:[1,0],ArrowLeft:[0,-1],ArrowRight:[0,1],PageUp:[-15,0],PageDown:[15,0],Home:[0,-1e6],End:[0,1e6]}[e.key];
 if(to&&!m){e.preventDefault();const n=at(Math.max(0,Math.min(pg.rows.length-1,r+to[0])),step(f,to[1]));if(n){n.focus({preventScroll:true});n.scrollIntoView({block:'nearest',inline:'nearest'})}}else if(k=='enter'){e.preventDefault();sql?openCell(r,f):edit(td)}else if(k==' '){e.preventDefault();if(sql)openCell(r,f);else if(!e.shiftKey)openRow(r);else $('x'+r)?.click()}});
// Tab comes back to the cell it left
document.addEventListener('focusin',e=>{const td=e.target;if(!td.matches?.('td[data-f]'))return;const old=td.closest('tbody').querySelector('td[tabindex="0"]');if(old!=td){if(old)old.tabIndex=-1;td.tabIndex=0}if(S.view=='data')S.db.cur=[+td.dataset.r,+td.dataset.f]});
document.addEventListener('dblclick',e=>{const td=e.target.closest('td[data-f]');if(td&&!td.classList.contains('ed')&&!e.target.closest('button'))S.view=='sql'?openCell(+td.dataset.r,+td.dataset.f):edit(td)});
document.addEventListener('click',e=>{const b=e.target.closest('[data-a]');if(S.db?.pop&&!e.target.closest('.popw')){S.db.pop=null;topBar();if(b&&!b.isConnected)return b.id&&$(b.id)?.click()}if(b)A[b.dataset.a](b,e)});
// A missing field in the other tab opens that tab
document.addEventListener('invalid',e=>{const p=e.target.closest('[role=tabpanel][hidden]');if(!p)return;e.preventDefault();
 if(leap||document.querySelector('[role=tabpanel]:not([hidden]) :invalid'))return;leap=e.target.id;setTimeout(()=>{S.con.tab=p.id.slice(2);draw();$(leap)?.reportValidity();leap=null})},true);
document.addEventListener('submit',e=>{e.preventDefault();if(e.target.id=='cf'){if(!S.con.busy&&known())attempt('all',true)}else if(e.target.closest('#sheet'))close(Object.fromEntries([...e.target.elements].filter(x=>x.id).map(x=>[x.id,x.type=='checkbox'?x.checked:x.value])))});
let qt;const later=f=>{clearTimeout(qt);qt=setTimeout(f,300)};
document.addEventListener('input',e=>{const t=e.target;
 if(t.id=='q'){S.db.q=t.value;later(()=>load(1))}
 else if(t.id=='tq'){S.db.tq=t.value;draw()}
 else if('q' in t.dataset)S.sql[S.db.id].text=t.value;
 else if(t.dataset.c=='cv'&&t.type=='text'){S.db.conds[t.dataset.i].v=t.value;later(()=>load(1))}
 else if(t.closest('#sheet')&&t.id.startsWith('v-')){const n=$('n-'+t.id.slice(2));if(n)n.checked=false}
 else if(t.closest('#cf')&&(t.dataset.s||t.dataset.k)){if(t.dataset.s)SEC[t.dataset.s]=t.value;else S.con[t.dataset.k]=t.value;
  // A pasted link says which database it is for
  if(t.id=='lnk'&&S.con.easy){const c=S.con,was0=c.found,was=JSON.stringify([c.found,/:\/\//.test(c.was||'')]),f=read(t.value);c.found=f;c.was=t.value;if(!f?.nopw)delete SEC.pw;if((was0?.db||'')!=(f?.db||''))c.dbn=f?.db||'';
   Object.assign(c,{type:f?.type||'PostgreSQL',mode:f?.mode||'local',file:f?.file});t.setCustomValidity('');
   if(c.busy||c.st||c.res||c.fp||c.err)stale();else if(was==JSON.stringify([f,/:\/\//.test(t.value)]))return;draw();return}
  if(t.id=='lnk'){const y=typeOf(t.value);if(y&&y!=S.con.type&&!(y=='MySQL'&&S.con.type=='MariaDB')){S.con.type=y;if(y=='SQLite')Object.assign(S.con,{file:fileOf(t.value),mode:'local',lnk:''});draw()}}
  if(t.id=='show')return;if(!S.con.show&&$('show'))$('show').placeholder=dbName()||'Optional';
  const c=S.con;if(c.busy||c.st||c.res||c.fp||c.err){stale();draw()}}});
document.addEventListener('change',e=>{const t=e.target,d=S.db,i=t.dataset.i;if(t.closest('#ask')){const a=S.ask,c=t.dataset.c;if(c=='lasts')a.lasts=t.value;else if(c=='every')a.on=new Set(t.checked?a.list.keys():[]);else t.checked?a.on.add(+i):a.on.delete(+i);paintAsk();return}
 switch(t.dataset.c){
 case'level':run({do:'ai_level',id:i,level:t.value||null}).then(r=>{S.ai=r;if(S.view=='ai')draw()},e=>{toast(esc(say(e)));if(S.view=='ai')draw()});return;
 case'mode':case'by':case'ssl':stale();S.con[t.dataset.c]=t.value;if(t.dataset.c=='mode'&&t.value!='ssh'&&S.con.ssl=='off')delete S.con.ssl;break;
 case'keep':S.con.keep=t.checked;break;
 case'alldb':stale();S.con.all=t.checked;break;
 case'all':d.sel=new Set(t.checked?d.page.rows.keys():[]);break;
 case'sel':t.checked?d.sel.add(+i):d.sel.delete(+i);$('all').checked=d.sel.size==d.page.rows.length;paint();return;
 case'col':{const h=hidden().filter(x=>x!=t.dataset.v);if(!t.checked)h.push(t.dataset.v);if(h.length==d.page.fields.length){t.checked=true;return}P.hide[tkey()]=h;keepP();break}
 case'size':P.rows=+t.value;keepP();load(1);return;
 case'cf':{const c=d.conds[i],f=field(t.value);c.f=t.value;if(!tests(f).some(([k])=>k==c.op))c.op=tests(f)[0][0];c.v='';draw();load(1);return}
 case'co':d.conds[i].op=t.value;draw();load(1);return;
 case'cv':if(t.type!='text'){d.conds[i].v=t.value;load(1)}return;
 case'any':d.any=!!t.value;load(1);return;
 case'nil':if(t.checked)$('v-'+t.id.slice(2)).value='';return;
 case'one':t.checked?S.rev.on.add(+i):S.rev.on.delete(+i);break;
 case'every':S.rev.on=new Set(t.checked?S.rev.rows.keys():[]);break;
 default:return}draw()});
(async()=>{S.con=fresh();paintTheme();sys.addEventListener('change',()=>{if(!P.theme)draw()});
 try{await Promise.all([refresh(),loadHist()]);draw('boot');window.__TAURI__.event.listen('ai',({payload:p})=>{if(p.saved){const e=p.saved;toast(`${esc(e.by.who)}: ${did(e).replace(/^./,c=>c.toLowerCase())}.`,e.id);reread(e)}waiting()}).then(waiting,()=>{});checkUpdate();setInterval(checkUpdate,6*3600e3)}catch(e){$('main').textContent=say(e)}})();
}
