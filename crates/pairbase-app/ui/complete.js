// What the SQL editor suggests while typing. It only reads the text and the list of
// tables it is given, so it is tested without a window: tests/complete.test.mjs.
{
const list=s=>s.trim().split(/\s*,\s*/),set=(...l)=>new Set(l.flatMap(s=>s.trim().toUpperCase().split(/[\s,]+/)));
// ---- What each database understands ----
// `mysql` also stands for MariaDB, which adds a little of its own
const base=type=>type=='PostgreSQL'?'pg':type=='SQLite'?'lite':'mysql';
const by=(type,all,own)=>[...list(all),...list(own[base(type)]||'').filter(Boolean),...(type=='MariaDB'?list(own.maria||'').filter(Boolean):[])];
const START=t=>by(t,'SELECT, WITH, INSERT INTO, UPDATE, DELETE FROM, CREATE TABLE, CREATE INDEX, CREATE UNIQUE INDEX, CREATE VIEW, ALTER TABLE, DROP TABLE, DROP INDEX, DROP VIEW, EXPLAIN, VALUES',{
 pg:'EXPLAIN ANALYZE, SHOW, TRUNCATE TABLE, MERGE INTO, CREATE MATERIALIZED VIEW',
 mysql:'SHOW TABLES, SHOW COLUMNS FROM, SHOW INDEX FROM, SHOW CREATE TABLE, SHOW DATABASES, DESCRIBE, REPLACE INTO, TRUNCATE TABLE, RENAME TABLE',
 lite:'EXPLAIN QUERY PLAN, REPLACE INTO'});
const OPS=t=>by(t,'AND, OR, IN, NOT IN, LIKE, NOT LIKE, BETWEEN, IS NULL, IS NOT NULL, IS, NOT, COLLATE, THEN, ELSE, END, WHEN, OVER',{
 pg:'ILIKE, NOT ILIKE, SIMILAR TO, IS DISTINCT FROM, IS NOT DISTINCT FROM, AT TIME ZONE, FILTER',mysql:'REGEXP, RLIKE, DIV, MOD, XOR, SEPARATOR',lite:'GLOB, REGEXP, MATCH, ISNULL, NOTNULL, FILTER'});
const JOINS=t=>by(t,'JOIN, LEFT JOIN, INNER JOIN, RIGHT JOIN, CROSS JOIN',{pg:'FULL JOIN, NATURAL JOIN, LEFT JOIN LATERAL',mysql:'STRAIGHT_JOIN, NATURAL JOIN',lite:'FULL JOIN, NATURAL JOIN'});
const TAIL=t=>by(t,'GROUP BY, HAVING, ORDER BY, LIMIT, OFFSET, UNION, UNION ALL, INTERSECT, EXCEPT, WINDOW',{pg:'FETCH FIRST, FOR UPDATE',mysql:'FOR UPDATE'});
const VALUE=t=>by(t,'CASE, NOT, EXISTS, NULL, TRUE, FALSE, CURRENT_DATE, CURRENT_TIME, CURRENT_TIMESTAMP',{pg:'INTERVAL, ARRAY, ANY, CURRENT_USER, LOCALTIMESTAMP',mysql:'INTERVAL, BINARY, CURRENT_USER',lite:''});
const CONSTRAINT=t=>by(t,'NOT NULL, NULL, DEFAULT, PRIMARY KEY, UNIQUE, CHECK, REFERENCES, FOREIGN KEY, CONSTRAINT, ON DELETE CASCADE, ON DELETE SET NULL, ON UPDATE CASCADE, COLLATE',{
 pg:'GENERATED ALWAYS AS IDENTITY, GENERATED ALWAYS AS',mysql:'AUTO_INCREMENT, UNSIGNED, COMMENT, GENERATED ALWAYS AS, ON UPDATE CURRENT_TIMESTAMP',lite:'AUTOINCREMENT, GENERATED ALWAYS AS'});
const RETURNING={PostgreSQL:1,SQLite:1,MariaDB:1};
const TYPES={
 pg:list('integer, bigint, smallint, serial, bigserial, numeric, real, double precision, text, varchar, char, boolean, date, time, timestamp, timestamptz, interval, uuid, json, jsonb, bytea, inet'),
 mysql:list('int, bigint, smallint, tinyint, mediumint, decimal, float, double, varchar, char, text, mediumtext, longtext, boolean, date, time, datetime, timestamp, year, json, enum, set, blob, longblob, binary, varbinary'),
 lite:list('INTEGER, TEXT, REAL, BLOB, NUMERIC')};
const CASTS={mysql:list('SIGNED, UNSIGNED, DECIMAL, CHAR, DATE, DATETIME, TIME, DOUBLE, BINARY')};
// Those that take nothing leave the cursor behind the brackets
const EMPTY=set('NOW ROW_NUMBER RANK DENSE_RANK PERCENT_RANK CUME_DIST GEN_RANDOM_UUID RANDOM UUID RAND PI CURDATE CURTIME UTC_TIMESTAMP UTC_DATE DATABASE VERSION LAST_INSERT_ID LAST_INSERT_ROWID CHANGES SQLITE_VERSION CLOCK_TIMESTAMP CURRENT_DATABASE CURRENT_SCHEMA FOUND_ROWS');
const CALLS=t=>by(t,'COUNT, SUM, AVG, MIN, MAX, COALESCE, NULLIF, CAST, LOWER, UPPER, LENGTH, TRIM, LTRIM, RTRIM, REPLACE, ROUND, ABS, ROW_NUMBER, RANK, DENSE_RANK, PERCENT_RANK, CUME_DIST, NTILE, LAG, LEAD, FIRST_VALUE, LAST_VALUE, NTH_VALUE',{
 pg:'NOW, DATE_TRUNC, DATE_PART, EXTRACT, AGE, TO_CHAR, TO_DATE, TO_TIMESTAMP, MAKE_DATE, CLOCK_TIMESTAMP, STRING_AGG, ARRAY_AGG, BOOL_AND, BOOL_OR, JSON_AGG, JSONB_AGG, JSON_BUILD_OBJECT, JSONB_BUILD_OBJECT, JSONB_SET, JSONB_ARRAY_ELEMENTS, JSONB_EXTRACT_PATH_TEXT, TO_JSONB, ARRAY_LENGTH, UNNEST, GENERATE_SERIES, CONCAT, CONCAT_WS, SUBSTRING, POSITION, LEFT, RIGHT, LPAD, RPAD, SPLIT_PART, REGEXP_REPLACE, REGEXP_MATCHES, INITCAP, FORMAT, MD5, GREATEST, LEAST, CEIL, FLOOR, MOD, POWER, SQRT, SIGN, TRUNC, RANDOM, GEN_RANDOM_UUID, PERCENTILE_CONT, CURRENT_DATABASE, CURRENT_SCHEMA, VERSION',
 mysql:'NOW, CURDATE, CURTIME, DATE, TIME, YEAR, MONTH, DAY, HOUR, MINUTE, SECOND, DAYNAME, MONTHNAME, DAYOFWEEK, DAYOFYEAR, WEEK, QUARTER, DATE_FORMAT, STR_TO_DATE, DATE_ADD, DATE_SUB, DATEDIFF, TIMESTAMPDIFF, TIMESTAMPADD, UNIX_TIMESTAMP, FROM_UNIXTIME, LAST_DAY, UTC_TIMESTAMP, UTC_DATE, EXTRACT, GROUP_CONCAT, CONCAT, CONCAT_WS, SUBSTRING, SUBSTRING_INDEX, LEFT, RIGHT, LPAD, RPAD, LOCATE, INSTR, CHAR_LENGTH, REVERSE, REPEAT, FIND_IN_SET, FIELD, FORMAT, REGEXP_REPLACE, REGEXP_SUBSTR, IF, IFNULL, GREATEST, LEAST, CEIL, FLOOR, MOD, POWER, SQRT, SIGN, TRUNCATE, RAND, CONVERT, JSON_EXTRACT, JSON_UNQUOTE, JSON_OBJECT, JSON_ARRAY, JSON_ARRAYAGG, JSON_OBJECTAGG, JSON_CONTAINS, JSON_LENGTH, JSON_SET, MD5, SHA2, HEX, UUID, DATABASE, VERSION, LAST_INSERT_ID',
 lite:'DATE, TIME, DATETIME, STRFTIME, JULIANDAY, UNIXEPOCH, GROUP_CONCAT, TOTAL, IFNULL, IIF, SUBSTR, INSTR, PRINTF, FORMAT, HEX, QUOTE, TYPEOF, UNICODE, CHAR, SIGN, RANDOM, JSON, JSON_EXTRACT, JSON_OBJECT, JSON_ARRAY, JSON_ARRAY_LENGTH, JSON_GROUP_ARRAY, JSON_GROUP_OBJECT, JSON_SET, JSON_TYPE, JSON_VALID, LAST_INSERT_ROWID, CHANGES, SQLITE_VERSION'});
const WORDS='all and as asc between by case check collate constraint create default delete desc distinct drop else except exists for foreign from group having in index inner insert intersect into is join left like limit natural not null on or order outer primary references right select set table then to union unique update using values when where with';
// Names that can't be written without quotes
const RESERVED={
 pg:set('all analyse analyze and any array as asc asymmetric authorization binary both case cast check collate collation column concurrently constraint create cross current_catalog current_date current_role current_schema current_time current_timestamp current_user default deferrable desc distinct do else end except false fetch for foreign freeze from full grant group having ilike in initially inner intersect into is isnull join lateral leading left like limit localtime localtimestamp natural not notnull null offset on only or order outer overlaps placing primary references returning right select session_user similar some symmetric system_user table tablesample then to trailing true union unique user using variadic verbose when where window with'),
 mysql:set(WORDS,'accessible add alter analyze asensitive before bigint binary blob both call cascade change char character column condition continue convert cross cube cume_dist current_date current_time current_timestamp current_user cursor database databases dec decimal declare delayed dense_rank describe deterministic distinctrow div double dual each elseif empty enclosed escaped exit explain false fetch first_value float force fulltext function generated get grant grouping groups high_priority if ignore infile inout insensitive int integer interval iterate json_table key keys kill lag last_value lateral lead leading leave linear lines load localtime localtimestamp lock long longblob longtext loop low_priority manual match maxvalue mediumblob mediumint mediumtext mod modifies nth_value ntile numeric of offset optimize option optionally out outfile over parallel partition percent_rank precision procedure purge qualify range rank read reads real recursive regexp release rename repeat replace require resignal restrict return returning revoke rlike row row_number rows schema schemas sensitive separator show signal smallint spatial specific sql sqlexception sqlstate sqlwarning ssl starting stored straight_join system tablesample terminated tinyblob tinyint tinytext trailing trigger true undo unlock unsigned usage use utc_date utc_time utc_timestamp varbinary varchar varying virtual while window write xor zerofill'),
 lite:set(WORDS,'add alter autoincrement commit deferrable escape if isnull notnull returning transaction')};
// A word behind a table that isn't its short name
const STOP=set(WORDS,'cross end fetch force full ignore lateral offset only partition returning straight_join tablesample use window do start add alter rename modify change nothing skip nowait');
const CLAUSE=set('SELECT FROM JOIN STRAIGHT_JOIN ON USING WHERE HAVING GROUP ORDER PARTITION LIMIT OFFSET FETCH SET VALUES INTO UPDATE RETURNING TABLE CREATE ALTER DROP DELETE WITH');
const JOINED=set('JOIN STRAIGHT_JOIN'),SETS=set('UNION INTERSECT EXCEPT'),NAMELESS=set('END NULL TRUE FALSE');
const NEXT=t=>{const pg=base(t)=='pg',my=base(t)=='mysql';return {
 GROUP:'BY',ORDER:'BY',PARTITION:'BY',IS:'NULL, NOT NULL, TRUE, FALSE'+(my?'':', DISTINCT FROM, NOT DISTINCT FROM'),INSERT:'INTO',DELETE:'FROM',
 LEFT:'JOIN, OUTER JOIN',RIGHT:'JOIN, OUTER JOIN',FULL:'JOIN, OUTER JOIN',INNER:'JOIN',CROSS:'JOIN',OUTER:'JOIN',NATURAL:'JOIN, LEFT JOIN',
 UNION:'ALL, SELECT',INTERSECT:'SELECT',EXCEPT:'SELECT',ALL:'SELECT',ALTER:'TABLE',
 DROP:'TABLE, INDEX, VIEW, COLUMN, CONSTRAINT'+(pg?', MATERIALIZED VIEW, SCHEMA, TYPE, SEQUENCE':my?', PRIMARY KEY, FOREIGN KEY, DATABASE':', TRIGGER'),
 CREATE:'TABLE, INDEX, UNIQUE INDEX, VIEW'+(pg?', MATERIALIZED VIEW, SCHEMA, TYPE, SEQUENCE, EXTENSION, OR REPLACE VIEW':my?', DATABASE, OR REPLACE VIEW':', TEMP TABLE, TRIGGER'),
 UNIQUE:'INDEX',PRIMARY:'KEY',FOREIGN:'KEY',NULLS:'FIRST, LAST',FOR:'UPDATE, SHARE',DUPLICATE:'KEY UPDATE',ADD:'COLUMN, CONSTRAINT, PRIMARY KEY, FOREIGN KEY, UNIQUE'+(my?', INDEX':''),
 RENAME:'TO, COLUMN'+(my?', INDEX, TABLE':''),SHOW:my?'TABLES, COLUMNS FROM, INDEX FROM, CREATE TABLE, DATABASES, STATUS, VARIABLES, PROCESSLIST':'ALL, search_path, server_version, TIME ZONE',
 EXPLAIN:(pg?'ANALYZE, ':base(t)=='lite'?'QUERY PLAN, ':'')+'SELECT, WITH, UPDATE, DELETE FROM, INSERT INTO',ANALYZE:'SELECT, WITH',PLAN:'SELECT, WITH',DEFAULT:'VALUES, NULL, CURRENT_TIMESTAMP, TRUE, FALSE',IF:'EXISTS, NOT EXISTS'}};

// ---- Reading what is there ----
// `t`: w word, i quoted name, s text, n number, p anything else. `open` when it has no end
function scan(sql,type,at=0,end=sql.length){
 const pg=base(type)=='pg',my=base(type)=='mysql',out=[];let i=at,open=null;
 const add=(t,e,v)=>{out.push({t,s:i,e,v:v??sql.slice(i,e),up:t=='w'?sql.slice(i,e).toUpperCase():t=='p'?sql[i]:''});i=e};
 while(i<end){
  const c=sql[i],n=i+1<end?sql[i+1]:'';
  if(/\s/.test(c)){i++;continue}
  if(c=='-'&&n=='-'&&(!my||i+2>=end||/\s/.test(sql[i+2]))||my&&c=='#'){const e=sql.indexOf('\n',i);if(e<0||e>=end){open='note';break}i=e;continue}
  if(c=='/'&&n=='*'){let d=1,e=i+2;while(e<end&&d){if(sql.startsWith('*/',e)){d--;e+=2}else if(pg&&sql.startsWith('/*',e)){d++;e+=2}else e++}if(d){open='note';break}i=e;continue}
  const tag=pg&&c=='$'&&/^\$([A-Za-z_]\w*)?\$/.exec(sql.slice(i,Math.min(end,i+66)));
  if(tag){const e=sql.indexOf(tag[0],i+tag[0].length);if(e<0||e+tag[0].length>end){open='text';break}add('s',e+tag[0].length);continue}
  if(c=="'"||c=='"'||c=='`'&&!pg||c=='['&&base(type)=='lite'){
   const last=c=='['?']':c,text=c=="'"||my&&c=='"',slash=text&&(my||pg&&c=="'"&&/[eE]/.test(sql[i-1]||'')&&!/\w/.test(sql[i-2]||''));
   let e=i+1,done=false;
   while(e<end){if(slash&&sql[e]=='\\'){e+=2;continue}if(sql[e]==last){if(c!='['&&e+1<end&&sql[e+1]==last){e+=2;continue}done=true;break}e++}
   if(!done){open=text?'text':'name';if(!text)out.push({t:'i',s:i,e:end,v:sql.slice(i+1,end),up:'',mark:c,open:true});break}
   add(text?'s':'i',e+1,text?undefined:sql.slice(i+1,e).replaceAll(last+last,last));continue}
  const word=/^[\p{L}_@][\p{L}\p{N}_$@]*/u.exec(sql.slice(i,Math.min(end,i+200)));
  if(word){add('w',i+word[0].length);continue}
  const num=/^\d[\w.]*/.exec(sql.slice(i,Math.min(end,i+80)));
  add(num?'n':'p',i+(num?num[0].length:1))
 }
 return {out,open}
}
const isName=x=>x&&(x.t=='w'||x.t=='i'),same=(a,b)=>a.toLowerCase()==b.toLowerCase();
// Works on one statement, `T`, with the brackets that belong together in `mate`
function reader(T,schema){
 const mate=[];{const st=[];T.forEach((x,i)=>{if(x.t!='p')return;if(x.v=='(')st.push(i);else if(x.v==')'&&st.length){const o=st.pop();mate[o]=i;mate[i]=o}});for(const o of st)mate[o]=T.length}
 const sub=o=>/^(SELECT|WITH|VALUES)$/.test(T[o+1]?.up||'');
 const name=i=>{const parts=[];while(isName(T[i])){parts.push(T[i].v);i++;if(T[i]?.v!='.'||T[i].t!='p')break;i++}return {parts,next:i}};
 const known=(parts,ctes)=>{const n=parts.at(-1),s=parts.at(-2);
  if(parts.length==1){const c=ctes.findLast(c=>same(c.name,n));if(c)return {cols:c.cols}}
  const fits=schema.tables.filter(t=>same(t.name,n)&&(!s||same(t.schema||'',s)||!t.schema));
  const t=fits.find(t=>t.name==n&&(s||!t.schema||t.schema=='public'))||fits.find(t=>t.name==n)||fits[0];return t?{table:t,cols:t.columns}:{cols:[]}};
 // The names in front of `AS (…)`
 function ctes(a,b,outer,deep=0){const l=[...outer];if(T[a]?.up!='WITH'||deep>6)return l;let i=a+1;if(T[i]?.up=='RECURSIVE')i++;
  while(i<b&&isName(T[i])){const n=T[i].v;let cols=null;i++;if(T[i]?.v=='('){cols=named(i);i=mate[i]+1}
   if(T[i]?.up!='AS')break;i++;while(/^(NOT|MATERIALIZED)$/.test(T[i]?.up||''))i++;if(T[i]?.v!='(')break;
   l.push({name:n,cols:cols||output(i+1,mate[i],l,deep+1)});i=mate[i]+1;if(T[i]?.v!=',')break;i++}
  return l}
 const named=o=>T.slice(o+1,mate[o]).filter(isName).map(x=>({name:x.v,kind:''}));
 // What a query in brackets gives back
 function output(a,b,outer,deep=0){if(deep>6)return [];const env=ctes(a,b,outer,deep);let i=a;while(i<b&&T[i].up!='SELECT')i=T[i].v=='('?mate[i]+1:i+1;
  const all=[];let item=[],from=b;for(i++;i<=b;i++){const x=i<b?T[i]:null;
   if(!x||x.t=='p'&&x.v==','||x.up=='FROM'||SETS.has(x.up)){if(item.length)all.push(item);item=[];if(!x||x.v!=','){from=i;break}continue}
   item.push(x);if(x.t=='p'&&x.v=='('){i=mate[i];if(i<b)item.push(T[i])}}
  const src=sources(from,b,env,deep+1);
  return all.flatMap(l=>{const x=l.at(-1),p=l.at(-2);
   if(x.v=='*'&&x.t=='p'){if(p&&p.v=='.'){const q=l.at(-3)?.v||'';return src.find(s=>same(s.as,q))?.cols||[]}return !p||/^(DISTINCT|ALL)$/.test(p.up)?src.flatMap(s=>s.cols):[]}
   if(!isName(x)||NAMELESS.has(x.up))return [];
   const col=!p||p.v=='.'||/^(DISTINCT|ALL)$/.test(p.up)?src.flatMap(s=>s.cols).find(c=>same(c.name,x.v)):null;return [{name:x.v,kind:col?.kind||'',made:!col}]})}
 // The tables this part of the statement works with
 function sources(a,b,env,deep=0,inside=false){const l=[];let want=inside,from=inside;if(deep>6)return l;
  const verb=T[0]?.up,index=verb=='CREATE'&&T.slice(1,4).some(x=>x.up=='INDEX');
  for(let i=a;i<b;){const x=T[i],p=T[i-1]?.up;
   if(want){
    if(/^(ONLY|LATERAL|IF|EXISTS|NOT)$/.test(x.up)&&x.t=='w'){i++;continue}
    want=false;let s=null;
    if(x.v=='('&&x.t=='p'){if(sub(i))s={cols:output(i+1,mate[i],env,deep+1),as:''};else l.push(...sources(i+1,mate[i],env,deep+1,true));i=mate[i]+1}
    else if(isName(x)&&!(x.t=='w'&&STOP.has(x.up))){const n=name(i);i=n.next;s={...known(n.parts,env),as:n.parts.at(-1),parts:n.parts};if(T[i]?.v=='(')i=mate[i]+1}
    else continue;
    if(s){if(T[i]?.up=='AS')i++;if(i<b&&isName(T[i])&&!(T[i].t=='w'&&STOP.has(T[i].up))){s.as=T[i].v;s.short=true;i++;if(T[i]?.v=='('){s.cols=named(i);i=mate[i]+1}}if(s.as)l.push(s)}
    continue}
   if(x.t=='p'){if(x.v=='('){i=mate[i]+1;continue}if(x.v==','&&from)want=true;i++;continue}
   if(x.up=='FROM'){if(p!='DISTINCT'||!/^(IS|NOT)$/.test(T[i-2]?.up||''))want=from=true}
   else if(JOINED.has(x.up)||x.up=='INTO'||x.up=='TABLE'||x.up=='DESCRIBE')want=true;
   else if(x.up=='UPDATE')want=!/^(FOR|ON|DO|KEY)$/.test(p||'');
   else if(x.up=='USING')want=/^(DELETE|MERGE)$/.test(verb)&&T[i+1]?.v!='(';
   else if(x.up=='ON')want=index;
   else if(/^(WHERE|SET|GROUP|ORDER|HAVING|LIMIT|RETURNING|SELECT|VALUES)$/.test(x.up))from=false;
   i++}
  return l}
 return {mate,sub,name,ctes,output,sources}
}

// ---- Suggesting ----
const plain=(n,type)=>(base(type)=='mysql'?/^[A-Za-z_][\w$]*$/:base(type)=='pg'?/^[a-z_][a-z0-9_$]*$/:/^[A-Za-z_]\w*$/).test(n)&&!RESERVED[base(type)].has(n.toUpperCase());
const wrap=(n,q)=>q=='['?`[${n}]`:q+n.replaceAll(q,q+q)+q;
const quote=(n,type)=>plain(n,type)?n:wrap(n,base(type)=='mysql'?'`':'"');
// How well a name fits what was typed. Nothing is 0, and it is left out
const fit=(n,p)=>{const l=n.toLowerCase();if(!p)return 1;if(l==p)return 5;if(l.startsWith(p))return 4;if(l.split(/[_\s.]+/).some(w=>w.startsWith(p))||n.replace(/([a-z])([A-Z])/g,'$1 $2').toLowerCase().split(' ').some(w=>w.startsWith(p)))return 3;return p.length>1&&l.includes(p)?2:0};
const MOST=200;

/// `schema` is `{tables:[{schema,name,view,columns:[{name,kind,key}]}],links:[{from,to,columns,theirs}]}`, and
/// `here` the table that is open. The answer replaces the text between `from` and `to`. `eager` ones are
/// worth showing before anything is typed. A suggestion with `back` leaves the cursor that far from its end.
function complete(sql,at,type,schema,here){
 schema={tables:schema?.tables||[],links:schema?.links||[]};
 const head=scan(sql,type,0,at),H=head.out;if(head.open&&head.open!='name')return null;
 let from=at,to=at,typed='',mark='';const last=H.at(-1);
 if(head.open=='name'){H.pop();mark=last.mark;typed=last.v;from=last.s;const m=/^[\p{L}\p{N}_$]*/u.exec(sql.slice(at))[0];to=at+m.length;if(sql[to]==(mark=='['?']':mark))to++}
 else if(last&&last.e==at&&last.t=='n')return null;
 else if(last&&last.e==at&&last.t=='i')return null;
 else if(last&&last.e==at&&last.t=='w'){H.pop();typed=last.v;from=last.s;to=at+/^[\p{L}\p{N}_$@]*/u.exec(sql.slice(at))[0].length}
 // Only the statement the cursor is in
 const cutA=H.findLastIndex(x=>x.t=='p'&&x.v==';')+1,before=H.slice(cutA),R=scan(sql,type,to).out,cutB=R.findIndex(x=>x.t=='p'&&x.v==';');
 const T=[...before,...(cutB<0?R:R.slice(0,cutB))],cut=before.length,r=reader(T,schema),{mate}=r;
 const prev=T[cut-1],up=prev?.t=='w'?prev.up:'',p2=T[cut-2]?.up||'',verb=cut?T[0].up:'';
 // ---- Where the cursor is ----
 const opens=[];for(let i=0;i<cut;i++)if(T[i].t=='p'&&T[i].v=='('&&mate[i]>=cut)opens.push(i);
 const blocks=[[0,T.length],...opens.filter(r.sub).map(o=>[o+1,mate[o]])];
 let env=[];const scopes=blocks.map(([a,b])=>{env=r.ctes(a,b,env);const mine=env;let s=a,e=b;
  for(let i=a;i<b;i++){if(T[i].v=='('&&T[i].t=='p'){i=mate[i];continue}if(SETS.has(T[i].up)){if(i<cut)s=i+1;else{e=i;break}}}
  return {a:s,b:e,src:r.sources(s,e,mine)}}).reverse();
 const block=scopes[0],src=block.src,paren=opens.at(-1),inner=paren!=null&&!r.sub(paren)?paren:null;
 let clause='',where=-1,deep=false;for(let i=cut-1;i>=block.a;i--){const x=T[i];if(x.t=='p'){if(x.v==')'&&mate[i]!=null)i=mate[i];else if(x.v=='(')deep=true;continue}
  if(x.t!='w'||!CLAUSE.has(x.up)||T[i-1]?.v=='.')continue;
  if(x.up=='FROM'&&(deep||T[i-1]?.up=='DISTINCT'&&/^(IS|NOT)$/.test(T[i-2]?.up||'')))continue;
  if(x.up=='UPDATE'&&/^(FOR|ON|DO)$/.test(T[i-1]?.up||''))continue;
  if(x.up=='SET'&&/^(DELETE|UPDATE)$/.test(T[i-1]?.up||''))continue;
  clause=x.up=='UPDATE'&&T[i-1]?.up=='KEY'?'SET':x.up;where=i;break}
 // ---- Collecting ----
 const p=typed.toLowerCase(),found=[],seen=new Set;
 // Keywords follow the way the person writes them
 const small=/[a-z]/.test(typed)?typed==p:!typed&&T.some(x=>x.t=='w'&&CLAUSE.has(x.up))&&T.filter(x=>x.t=='w'&&CLAUSE.has(x.up)).every(x=>x.v==x.v.toLowerCase());
 const put=(o,rank,f)=>{const key=o.kind+' '+o.text;if(!f||seen.has(key))return;seen.add(key);found.push({...o,order:rank-f*100})};
 const id=n=>mark?wrap(n,mark):quote(n,type);
 const words=(l,rank=0)=>{if(mark)return;for(const w of Array.isArray(l)?l:list(l)){const f=w.toLowerCase().startsWith(p)?fit(w,p):0;put({label:small?w.toLowerCase():w,text:small?w.toLowerCase():w,kind:'keyword',note:''},rank,f)}};
 const types=(l,rank=0)=>{if(!mark)for(const w of l)put({label:w,text:w,kind:'type',note:''},rank,fit(w,p))};
 const calls=rank=>{if(mark)return;const open=/^\s*\(/.test(sql.slice(to));for(const n of CALLS(type)){if(!n.toLowerCase().startsWith(p))continue;const w=small?n.toLowerCase():n;put({label:w+'()',text:open?w:w+'()',kind:'function',note:'',back:open||EMPTY.has(n)?0:1},rank,fit(n,p))}};
 const cols=(s,rank,full=false)=>{for(const c of s.cols)put({label:full?s.as+'.'+c.name:c.name,text:full&&!mark?id(s.as)+'.'+id(c.name):id(c.name),kind:'column',note:c.kind||'',key:!!c.key},rank,fit(c.name,p)||(full&&!mark?fit(s.as,p)&&1:0))};
 const tables=(rank=0,only)=>{
  if(only==null)for(const c of env)put({label:c.name,text:id(c.name),kind:'table',note:'WITH'},rank,fit(c.name,p));
  const many=new Set;
  for(const t of schema.tables){const s=t.schema&&t.schema!='public'?t.schema:'';if(only!=null&&!same(t.schema||'',only))continue;if(s)many.add(s);
   const far=only==null&&s;put({label:far?s+'.'+t.name:t.name,text:far&&!mark?id(s)+'.'+id(t.name):id(t.name),kind:t.view?'view':'table',note:t.view?'view':''},rank+(far?1:0),fit(t.name,p))}
  if(only==null)for(const s of many)put({label:s,text:id(s),kind:'schema',note:'schema'},rank+2,fit(s,p))};
 const give=eager=>{found.sort((a,b)=>a.order-b.order);const items=found.slice(0,MOST).map(({order,...o})=>o);
  return items.length?{from,to,typed,eager:!!eager,items}:null};

 // After a dot: what belongs to the name in front of it
 if(prev?.t=='p'&&prev.v=='.'&&isName(T[cut-2])){
  const q=T[cut-2].v,s0=T[cut-3]?.v=='.'&&isName(T[cut-4])?T[cut-4].v:null;
  if(s0==null)for(const s of scopes){const x=s.src.find(x=>same(x.as,q)&&(x.short||x.cols.length));if(x){cols(x,0);return give(true)}}
  if(s0==null&&schema.tables.some(t=>same(t.schema||'',q))){tables(0,q);return give(true)}
  const t=schema.tables.find(t=>same(t.name,q)&&(s0==null||same(t.schema||'',s0)));if(t)cols({cols:t.columns},0);return give(true)}
 if(prev?.t=='p'&&/[.:@]/.test(prev.v)){if(prev.v==':'&&T[cut-2]?.v==':'&&base(type)=='pg'){types(TYPES.pg);return give(false)}return null}
 if(!prev){words(START(type));return give(false)}
 const next=NEXT(type)[up];
 // Where a table's name goes
 const listed=prev.v==','&&prev.t=='p'&&inner==null&&/^(FROM|JOIN)$/.test(clause);
 const wants=listed||up=='FROM'&&clause=='FROM'||JOINED.has(up)||up=='INTO'||up=='REFERENCES'||up=='DESCRIBE'||up=='DESC'&&cut==1||
  up=='UPDATE'&&clause=='UPDATE'||up=='TABLE'&&verb!='CREATE'||up=='TABLE'&&p2=='CREATE'&&T[cut-3]?.up=='SHOW'||up=='TRUNCATE'&&cut==1||up=='VIEW'&&verb=='DROP'||
  /^(ONLY|LATERAL)$/.test(up)||up=='EXISTS'&&p2=='IF'&&verb!='CREATE'||up=='ON'&&verb=='CREATE'&&T.slice(1,4).some(x=>x.up=='INDEX')||up=='USING'&&/^(DELETE|MERGE)$/.test(verb);
 if(wants){tables();
  if(/^(TABLE|VIEW)$/.test(up)&&/^(DROP|ALTER)$/.test(verb))words('IF EXISTS',5);if(up=='TRUNCATE')words('TABLE',5);if(up=='UPDATE'&&base(type)=='lite')words('OR REPLACE, OR IGNORE',5);
  return give(true)}
 // A list of columns in brackets, such as `INSERT INTO t (…)`
 if(inner!=null&&prev.t=='p'&&/[(,]/.test(prev.v)){
  let i=inner-1,s=null;
  if(T[i]?.up=='USING'&&src.length>1){const b=src.at(-1),rest=src.slice(0,-1);s={cols:b.cols.filter(c=>rest.some(a=>a.cols.some(x=>same(x.name,c.name))))}}
  else if(T[i]?.up=='CONFLICT')s=src[0];
  else if(isName(T[i])){while(T[i-1]?.v=='.'&&isName(T[i-2]))i-=2;const w=T[i-1]?.up;
   if(w=='INTO'||w=='REFERENCES'||w=='ON'&&verb=='CREATE'){const parts=r.name(i).parts,n=parts.at(-1),t=schema.tables.find(t=>same(t.name,n)&&(parts.length<2||same(t.schema||'',parts.at(-2))));s={cols:t?.columns||[]}}}
  if(s){const used=new Set(T.slice(inner+1,Math.min(mate[inner],T.length)).filter(isName).map(x=>x.v.toLowerCase()));cols({cols:s.cols.filter(c=>!used.has(c.name.toLowerCase()))},0);if(prev.v=='('&&T[inner-1]?.up!='CONFLICT')words('SELECT',9);return give(true)}}
 // New tables and columns
 if(verb=='CREATE'&&T.slice(1,4).some(x=>x.up=='TABLE')&&inner!=null&&!T.slice(0,cut).some(x=>x.up=='SELECT')){
  let i=cut-1;while(i>inner&&!(T[i].t=='p'&&T[i].v==','))i=T[i].v==')'&&T[i].t=='p'&&mate[i]!=null?mate[i]-1:i-1;const n=cut-1-i;
  if(opens.length>1)return null;
  if(!n)words('PRIMARY KEY, FOREIGN KEY, UNIQUE, CHECK, CONSTRAINT',5);else if(next)words(next);else if(n==1)types(TYPES[base(type)]);else words(CONSTRAINT(type));return give(false)}
 if(verb=='CREATE'&&(/^(TABLE|INDEX|VIEW)$/.test(up))){words('IF NOT EXISTS'+(up=='INDEX'&&base(type)=='pg'?', CONCURRENTLY':''),5);return p?give(false):null}
 if(verb=='ALTER'&&inner==null){
  const t=src[0];if(/^(COLUMN|MODIFY|CHANGE)$/.test(up)&&p2!='ADD'||/^(DROP|ALTER)$/.test(up)&&cut>2){if(t)cols(t,0);if(up!='COLUMN')words(up=='DROP'?NEXT(type).DROP:'COLUMN',5);return give(true)}
  if(up=='COLUMN')return null;
  if(up=='TYPE'||p2=='COLUMN'&&T[cut-3]?.up=='ADD'||p2=='MODIFY'||T[cut-3]?.up=='MODIFY'&&p2=='COLUMN'){types(TYPES[base(type)]);return give(false)}
  if(next){words(next);return give(false)}
  if(isName(prev)&&T.slice(0,cut-1).filter(x=>x.up=='TABLE').length&&cut<7&&!T.slice(2,cut).some(x=>/^(ADD|DROP|RENAME|ALTER|MODIFY|CHANGE)$/.test(x.up))){
   words(by(type,'ADD COLUMN, DROP COLUMN, RENAME COLUMN, RENAME TO',{pg:'ALTER COLUMN, ADD CONSTRAINT, DROP CONSTRAINT, SET SCHEMA',mysql:'MODIFY COLUMN, CHANGE COLUMN, ADD INDEX, DROP INDEX, ADD CONSTRAINT, DROP FOREIGN KEY'}));return give(false)}
  words([...CONSTRAINT(type),'TO','TYPE','SET DEFAULT','DROP DEFAULT','SET NOT NULL','DROP NOT NULL']);return give(false)}
 // A new name follows `AS`, except where a type or a query does
 if(up=='AS'){
  if(inner!=null&&T[inner-1]?.up=='CAST'){types(CASTS[base(type)]||TYPES[base(type)]);return give(false)}
  if(verb=='CREATE'){words('SELECT, WITH');return give(false)}return null}
 if(/^(LIMIT|OFFSET|FETCH|INDEX|CONSTRAINT|WINDOW|TO)$/.test(up))return null;
 if(up=='WITH'){words('RECURSIVE',5);return p?give(false):null}
 if(next&&!(up=='LEFT'||up=='RIGHT')||next&&/^(FROM|JOIN|ON)$/.test(clause)){words(next);return give(false)}

 // Behind something complete comes a keyword; anywhere else a value
 const star=prev.t=='p'&&prev.v=='*'&&(cut<2||T[cut-2].up=='SELECT'||/[.,(]/.test(T[cut-2].v)||/^(DISTINCT|ALL)$/.test(T[cut-2].up));
 const done=star||/^[ins]$/.test(prev.t)||prev.t=='p'&&/[)\]]/.test(prev.v)||prev.t=='w'&&(!RESERVED[base(type)].has(up)&&!STOP.has(up)&&!OPS(type).includes(up)&&!CLAUSE.has(up)&&!/^(BY|KEY|DUPLICATE|ILIKE|LIKE|DISTINCT)$/.test(up)||/^(END|NULL|TRUE|FALSE|ASC|DESC|CURRENT_DATE|CURRENT_TIME|CURRENT_TIMESTAMP|FIRST|LAST|DEFAULT)$/.test(up)||T[cut-2]?.v=='.');
 if(done){
  const back=RETURNING[type]&&/^(INSERT|UPDATE|DELETE|REPLACE)$/.test(verb)&&blocks.length==1?['RETURNING']:[];
  const sub=blocks.length>1||/^(SELECT|WITH|EXPLAIN)$/.test(verb),tail=sub||clause=='SELECT'?TAIL(type):[];
  if(clause=='INTO'){words([...(prev.v==')'?[]:['SELECT']),'VALUES',...(prev.v==')'?['SELECT']:base(type)=='mysql'?[]:['DEFAULT VALUES'])]);return give(false)}
  if(clause=='UPDATE'){words('SET');words(['AS',...(base(type)=='mysql'?JOINS(type):[])],3);return give(false)}
  if(clause=='VALUES'){words([...(base(type)=='mysql'?['ON DUPLICATE KEY UPDATE']:['ON CONFLICT','DO NOTHING','DO UPDATE SET']),...back]);return give(false)}
  if(clause=='FROM'||JOINED.has(clause)){
   if(JOINED.has(clause))words('ON, USING');
   words(['WHERE',...JOINS(type),...(clause=='FROM'&&verb=='DELETE'&&base(type)=='pg'?['USING']:[]),...tail,'AS',...back],1);if(clause=='FROM')words('ON',4);return give(false)}
  if(clause=='SELECT'&&inner==null){words('FROM, AS');words(OPS(type),3);words(['WHERE',...tail],4);return give(false)}
  if(clause=='ORDER'){words('ASC, DESC, LIMIT'+(base(type)=='mysql'?'':', NULLS FIRST, NULLS LAST'));words(['OFFSET',...OPS(type)],3);return give(false)}
  if(clause=='GROUP'||clause=='PARTITION'){words('HAVING, ORDER BY, LIMIT');words([...OPS(type),...tail],3);return give(false)}
  if(clause=='LIMIT'){words('OFFSET, UNION, UNION ALL');return give(false)}
  if(clause=='SET'){words(['WHERE',...(base(type)=='pg'||base(type)=='lite'?['FROM']:[]),...back]);words(OPS(type),3);return give(false)}
  if(clause=='WITH'){words('AS, SELECT, INSERT INTO, UPDATE, DELETE FROM');return give(false)}
  if(clause=='ON'||clause=='USING'){words('AND, OR, WHERE');words([...JOINS(type),...OPS(type),...tail,...back],2);if(verb=='INSERT')words('DO NOTHING, DO UPDATE SET',1);return give(false)}
  words(OPS(type));words([...tail,...back],2);return give(false)}
 if(clause=='VALUES'&&inner==null)return null;

 // A value: columns first, then what can be made of them
 const scope=clause=='SET'&&inner==null&&(up=='SET'||up=='UPDATE'||prev.v==',')?'target':'';
 if(scope){if(src[0])cols(src[0],0);return give(up=='SET')}
 if(up=='ON'&&JOINED.has(T.slice(block.a,where).findLast(x=>JOINED.has(x.up))?.up)&&src.length>1&&!mark){
  // Foreign keys say how two tables belong together. The one just joined is the last in front of the cursor
  const seenSrc=r.sources(block.a,where,env),b=seenSrc.at(-1),i=b?.table?schema.tables.indexOf(b.table):-1;
  for(const a of seenSrc.slice(0,-1)){const j=a.table?schema.tables.indexOf(a.table):-1;if(i<0||j<0)continue;
   for(const l of schema.links){const way=l.from==i&&l.to==j?[l.columns,l.theirs]:l.from==j&&l.to==i?[l.theirs,l.columns]:null;if(!way)continue;
    const text=way[0].map((c,n)=>`${id(b.as)}.${id(c)} = ${id(a.as)}.${id(way[1][n])}`).join(small?' and ':' AND ');put({label:text,text,kind:'join',note:'foreign key'},-20,fit(text,p)&&4)}}}
 const every=src.flatMap(s=>s.cols.map(c=>c.name.toLowerCase())),twice=new Set(every.filter((n,i)=>every.indexOf(n)!=i));
 for(const s of src){cols({...s,cols:s.cols.filter(c=>!twice.has(c.name.toLowerCase())&&clause!='ON')},0);cols({...s,cols:s.cols.filter(c=>twice.has(c.name.toLowerCase())||clause=='ON')},1,true)}
 if(/^(ORDER|GROUP|HAVING)$/.test(clause))for(const c of r.output(block.a,block.b,env))if(c.made)put({label:c.name,text:id(c.name),kind:'column',note:'in this query'},0,fit(c.name,p));
 for(const s of scopes.slice(1))for(const x of s.src)cols(x,6,true);
 for(const s of scopes)for(const x of s.src)put({label:x.as,text:id(x.as),kind:'table',note:x.short&&x.parts?x.parts.at(-1):''},3,fit(x.as,p));
 // Before there is a FROM, the open table is the best guess
 if(!src.length&&clause=='SELECT'){
  const t=here&&schema.tables.find(t=>t.name==here.name&&(t.schema||'')==(here.schema||''));if(t)cols({cols:t.columns},0);
  if(p)for(const x of schema.tables)if(x!=t)for(const c of x.columns)put({label:c.name,text:id(c.name),kind:'column',note:x.name},5,fit(c.name,p))}
 if(up=='SELECT')words('DISTINCT',4);
 if(prev.v=='('&&prev.t=='p')words('SELECT',up?4:2);
 words(VALUE(type),4);calls(5);if(up=='CASE')words('WHEN',-10);if(clause=='VALUES'||clause=='SET')words('DEFAULT',5);
 return give(false)}

globalThis.sqlHelp={complete,quote};
}
