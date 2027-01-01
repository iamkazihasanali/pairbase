// The draft of a design: what is changed on the diagram, but not in the database yet.
{
// Tables and columns keep the same key while they are renamed: `o:` and the name in the
// database, or `n:` and a number for a new one
const keyOf=t=>`o:${t.schema||''}|${t.name}`;
const fresh=()=>({tables:{},links:[],cut:[],indexes:[],less:[],n:0});
const isNew=k=>k.startsWith('n:');
const changed=c=>!!c.old&&['name','kind','def','req'].some(k=>c[k]!==c.old[k]);
// New indexes of a table, and those it loses
const indexed=(Z,k)=>[...Z.indexes,...Z.less].some(x=>x.key==k);
const isCut=(Z,k,l)=>Z.cut.some(c=>c.key==k&&c.name==l.name);

// The diagram as it will be. Tables that are there already keep their places in the list
function drawn(m,Z){
 const tables=m.tables.map(t=>{const key=keyOf(t),e=Z.tables[key];
  return e?shape(e,'Edited'):{...t,key,...(indexed(Z,key)?{mark:'Edited'}:{}),columns:t.columns.map(c=>({...c,cid:'o:'+c.name}))}});
 for(const e of Object.values(Z.tables))if(!e.was)tables.push(shape(e,'New'));
 const at=new Map(tables.map((t,i)=>[t.key,i])),name=(i,cid)=>tables[i].columns.find(c=>c.cid==cid)?.name,links=[];
 for(const l of m.links){const from=keyOf(m.tables[l.from]);if(isCut(Z,from,l))continue;
  const cids=l.columns.map(c=>'o:'+c),tcids=l.theirs.map(c=>'o:'+c),columns=cids.map(c=>name(l.from,c)),theirs=tcids.map(c=>name(l.to,c));
  if([...columns,...theirs].every(Boolean))links.push({...l,columns,theirs,cids,tcids})}
 for(const l of Z.links){const from=at.get(l.from),to=at.get(l.to);if(from==null||to==null)continue;
  const a=name(from,l.col),b=name(to,l.tcol);if(a&&b)links.push({from,to,columns:[a],theirs:[b],cids:[l.col],tcids:[l.tcol],made:l})}
 const used=tables.map(()=>new Set);for(const l of links){l.columns.forEach(c=>used[l.from].add(c));l.theirs.forEach(c=>used[l.to].add(c))}
 return{tables,links,used,draft:true}}
const shape=(e,mark)=>({key:e.key,schema:e.schema,name:e.name,view:false,mark,columns:e.cols.map(c=>({name:c.name,kind:c.kind,key:c.key,cid:c.cid,mark:!c.was||changed(c)}))});

// The changes this takes, in an order that works: every table goes by its old name until the
// end, and links come once both of their sides are there. SQLite can only link a new column
function steps(m,Z,lite){
 const map=drawn(m,Z),all=Object.values(Z.tables),made=all.filter(e=>!e.was),old=all.filter(e=>e.was),out=[];
 const add=(t,change)=>out.push({schema:t.schema||null,table:t.name,change});
 const place=k=>{const e=Z.tables[k];return e?e.was||e:map.tables.find(t=>t.key==k)};
 const links=map.links.filter(l=>l.made),toOf=l=>{const t=place(l.made.to);return{schema:t.schema||null,table:t.name,columns:l.theirs,on_delete:l.made.del||'refuse'}};
 const inline=(k,c)=>{const l=lite&&links.find(l=>l.made.from==k&&l.made.col==c.cid);return l?{to:toOf(l)}:{}};
 for(const c of Z.cut)add(c.table,{do:'drop_link',name:c.name});
 for(const x of Z.less)add(x.table,{do:'drop_index',name:x.name});
 for(const e of old)for(const c of e.gone||[])add(e.was,{do:'drop_column',column:c});
 for(const e of old)for(const c of e.cols)if(c.was&&changed(c)){const is=k=>c[k]!==c.old[k];
  add(e.was,{do:'change_column',column:c.was,...(is('name')?{name:c.name}:{}),...(is('kind')?{kind:c.kind}:{}),...(is('req')?{required:c.req}:{}),...(is('def')?{default:c.def}:{})})}
 for(const e of made){const keys=e.cols.filter(c=>c.key),linked=c=>links.some(l=>l.made.from==e.key&&l.made.col==c.cid);
  const counts=c=>c.key&&keys.length==1&&!c.def&&!linked(c)&&(lite?/^integer$/i.test(c.kind):!!e.count&&/^(big|small|medium|tiny)?int(eger)?\b/i.test(c.kind));
  add(e,{do:'create_table',columns:e.cols.map(c=>({name:c.name,kind:c.kind,default:c.def||null,required:c.req,key:c.key,counts:counts(c),...inline(e.key,c)}))})}
 for(const e of old)for(const c of e.cols)if(!c.was)add(e.was,{do:'add_column',name:c.name,kind:c.kind,required:c.req,default:c.def||null,...inline(e.key,c)});
 if(!lite)for(const l of links)add(place(l.made.from),{do:'add_link',columns:l.columns,to:toOf(l)});
 for(const x of Z.indexes){const t=map.tables.find(t=>t.key==x.key);add(place(x.key),{do:'add_index',name:x.name,columns:x.cols.map(c=>t.columns.find(o=>o.cid==c).name),unique:x.unique})}
 for(const e of old)if(e.name!=e.was.name)add(e.was,{do:'rename_table',to:e.name});
 return out}

// Only new tables, and links and indexes of them. Nothing that is there already changes
function onlyNew(list){const at=s=>JSON.stringify([s.schema,s.table]),made=new Set(list.filter(s=>s.change.do=='create_table').map(at));
 return list.every(s=>s.change.do=='create_table'||/^add_(link|index)$/.test(s.change.do)&&made.has(at(s)))}

// Drops what no longer points anywhere
function tidy(m,Z){
 for(const [k,e] of Object.entries(Z.tables))if(e.was&&e.name==e.was.name&&!e.gone?.length&&e.cols.every(c=>c.was&&!changed(c)))delete Z.tables[k];
 const now=drawn(m,Z),live=new Set(now.links.map(l=>l.made));Z.links=Z.links.filter(l=>live.has(l));
 Z.indexes=Z.indexes.filter(x=>{const t=now.tables.find(t=>t.key==x.key);return t&&x.cols.every(c=>t.columns.some(o=>o.cid==c))})}

// ---- A design from an AI tool ----
const empty=Z=>!Object.keys(Z.tables).length&&!Z.links.length&&!Z.cut.length&&!Z.indexes.length&&!Z.less.length;
// Only PostgreSQL has schemas, and `public` is the one that isn't named
const sameAs=(t,schema,name,pg)=>t.name==name&&(!pg||(t.schema||'public')==(schema||'public'));
// The tables whose columns have to be known in full before they can be edited
const needs=(m,list,pg)=>m.tables.filter(t=>list.some(s=>/^(add|change|drop)_column$|^rename_table$/.test(s.change.do)&&sameAs(t,s.schema,s.table,pg)));
// Puts the changes into an empty draft. `known` has what the database says about the tables
// from `needs`, by key. Throws if the draft can't hold one of them
function fill(m,Z,list,known,pg){
 const fail=why=>{throw Error(why)},links=[],later=[];
 const edited=(s,n)=>{const all=Object.values(Z.tables);return all.find(e=>sameAs(e.was||e,s,n,pg))||all.find(e=>sameAs(e,s,n,pg))};
 const open=(s,n)=>{let e=edited(s,n);if(e)return e;const t=m.tables.find(t=>sameAs(t,s,n,pg)),k=t&&keyOf(t);
  return known[k]?Z.tables[k]=structuredClone(known[k]):fail(`The table “${n}” can’t be changed here.`)};
 const find=(l,n,t)=>l.find(c=>c.name==n)||l.find(c=>c.was==n)||fail(`There is no column “${n}” in “${t}”.`);
 // The keys of a table and one of its columns, edited or not
 const place=(s,n,c)=>{const e=edited(s,n);if(e)return{key:e.key,cid:find(e.cols,c,n).cid};
  const t=m.tables.find(t=>sameAs(t,s,n,pg))||fail(`There is no table “${n}”.`);find(t.columns,c,n);return{key:keyOf(t),cid:'o:'+c}};
 const column=c=>({cid:'n:'+ ++Z.n,was:null,name:c.name,kind:c.kind,def:c.default||'',req:!!c.required,key:!!c.key});
 const link=(s,c,to)=>links.push([s.schema,s.table,c,to]);
 for(const s of list){const c=s.change;
  if(c.do=='create_table'){const key='n:'+ ++Z.n;Z.tables[key]={key,was:null,schema:pg?s.schema||'public':null,name:s.table,count:c.columns.some(c=>c.counts),cols:c.columns.map(column)};
   for(const n of c.columns)if(n.to)link(s,n.name,n.to)}
  else if(c.do=='add_column'){open(s.schema,s.table).cols.push(column(c));if(c.to)link(s,c.name,c.to)}
  else if(c.do=='change_column'){const o=find(open(s.schema,s.table).cols,c.column,s.table);
   if(c.name!=null)o.name=c.name;if(c.kind!=null)o.kind=c.kind;if(c.required!=null)o.req=c.required;if(c.default!=null)o.def=c.default}
  else if(c.do=='drop_column'){const e=open(s.schema,s.table),o=find(e.cols,c.column,s.table);e.cols=e.cols.filter(c=>c!=o);
   if(o.was){(e.gone??=[]).push(o.was);for(const l of m.links)if(l.name&&keyOf(m.tables[l.from])==e.key&&l.columns.includes(o.was)&&!isCut(Z,e.key,l))Z.cut.push({key:e.key,table:{schema:e.was.schema,name:e.was.name},name:l.name})}}
  else if(c.do=='add_link')link(s,c.columns[0],c.to);
  else if(c.do=='drop_link'){const l=m.links.find(l=>l.name==c.name&&sameAs(m.tables[l.from],s.schema,s.table,pg))||fail(`There is no link “${c.name}” on “${s.table}”.`),t=m.tables[l.from];
   if(!isCut(Z,keyOf(t),l))Z.cut.push({key:keyOf(t),table:{schema:t.schema,name:t.name},name:l.name})}
  else if(c.do=='add_index')later.push(s);
  else if(c.do=='drop_index'){const t=m.tables.find(t=>sameAs(t,s.schema,s.table,pg))||fail(`There is no table “${s.table}”.`);
   if(!Z.less.some(x=>x.key==keyOf(t)&&x.name==c.name))Z.less.push({key:keyOf(t),table:{schema:t.schema,name:t.name},name:c.name})}
  else if(c.do=='rename_table')open(s.schema,s.table).name=c.to;
  else fail('This design has a change the diagram can’t show.')}
 // Last, when both sides are there
 for(const [s,t,c,to] of links){const a=place(s,t,c),b=place(to.schema,to.table,to.columns[0]);Z.links.push({from:a.key,col:a.cid,to:b.key,tcol:b.cid,del:to.on_delete||'refuse'})}
 for(const{schema,table,change:c}of later){const at=c.columns.map(n=>place(schema,table,n));Z.indexes.push({key:at[0].key,name:c.name,cols:at.map(a=>a.cid),unique:!!c.unique})}
 tidy(m,Z);return Z}

globalThis.design={keyOf,fresh,isNew,indexed,drawn,steps,onlyNew,tidy,empty,needs,fill};
}
