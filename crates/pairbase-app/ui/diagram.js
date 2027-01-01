// A diagram as Mermaid text, which GitHub, Notion and AI tools can read and draw.
{
// Mermaid allows few characters in names, and takes PK, FK and UK for its own words
const word=s=>{const w=s.replace(/[^\w\u00C0-\uFFFF-]/g,'_').replace(/^(?![A-Za-z_\u00C0-\uFFFF])/,'_');return /^(pk|fk|uk)$/i.test(w)?w+'_':w};
const plain=s=>s.replace(/["\\%\s]+/g,' ').trim();
// Sizes stay, like `numeric(8_2)`. Lists of allowed values are too much
const type=s=>{const[,name,size,rest]=/^([^(]*)(\([\d\s,]*\))?(.*)$/s.exec(s);return word(name.trim()||'any')+(size?`(${size.slice(1,-1).replace(/\s/g,'').replace(/,/g,'_')})`:'')+(/^\(/.test(rest)?'':word(rest.trim()).replace(/^_$/,''))};

function mermaid(m){
 const taken=new Set,names=m.tables.map(t=>{const own=plain((t.schema&&t.schema!='public'?t.schema+'.':'')+t.name)||'table';let n=own;for(let i=2;taken.has(n);i++)n=`${own} ${i}`;taken.add(n);return `"${n}"`});
 const same=(a,b)=>a.length==b.length&&a.every(x=>b.includes(x)),out=['erDiagram'];
 m.tables.forEach((t,i)=>{
  const linked=new Set(m.links.filter(l=>l.from==i).flatMap(l=>l.columns));
  out.push(`  ${names[i]} {`,...t.columns.map(c=>{const w=word(c.name),keys=[c.key&&'PK',linked.has(c.name)&&'FK'].filter(Boolean).join(', ');return `    ${type(c.kind)} ${w}${keys?' '+keys:''}${w==c.name?'':` "${plain(c.name)}"`}`}),'  }')});
 // Whether a link can be empty isn't known, unless it is part of the key
 for(const l of m.links){const key=m.tables[l.from].columns.filter(c=>c.key).map(c=>c.name);
  out.push(`  ${names[l.to]} ${l.columns.every(c=>key.includes(c))?'||':'|o'}--${same(key,l.columns)?'o|':'o{'} ${names[l.from]} : "${plain(l.columns.join(', '))}"`)}
 return out.join('\n')+'\n'}

globalThis.mermaidOf=mermaid;
}
