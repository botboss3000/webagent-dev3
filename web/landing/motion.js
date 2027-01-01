/* Landing page motion below the hero (that is hero.js): the FAQ question box, and text that
 * arrives as you scroll. Everything here is decoration or a scripted preview: it calls no
 * API, pauses off screen, and holds still when the device asks for reduced motion. */
{
const $=(s,r=document)=>r.querySelector(s), $$=(s,r=document)=>[...r.querySelectorAll(s)];
const {calm}=window.WebAgentMotion, night=matchMedia('(prefers-color-scheme: dark)');
const clamp=(v,a=0,b=1)=>Math.max(a,Math.min(b,v)), mix=(a,b,t)=>a+(b-a)*t, TAU=Math.PI*2;
const rgb=h=>[1,3,5].map(i=>parseInt(h.slice(i,i+2),16));
const css=(c,a=1)=>`rgba(${c.join(',')},${a})`;
const reduced=()=>calm.matches;
const later=(f,ms)=>setTimeout(f,reduced()?0:ms);

/* runs f(dt, seconds) every frame while el is on screen; returns a function that draws once */
function loop(el,f){
  let on=false,id=0,last=0;
  const tick=t=>{id=0;if(!on)return;/* a busy device can hand over a frame dated before the start */const dt=clamp((t-last)/1000||.016,0,.04);last=t;f(dt,t/1000);if(!reduced())id=requestAnimationFrame(tick)};
  const kick=()=>{if(!id&&on&&!document.hidden){last=performance.now();id=requestAnimationFrame(tick)}};
  new IntersectionObserver(es=>{on=es[es.length-1].isIntersecting;kick()},{rootMargin:'80px'}).observe(el);
  document.addEventListener('visibilitychange',kick);calm.addEventListener?.('change',kick);
  return kick;
}
/* sizes a canvas to its box, sharp on dense screens but never more than 2x */
function fit(cv,draw){
  const g=cv.getContext('2d'),o={g,w:0,h:0};
  o.size=()=>{const w=cv.clientWidth,h=cv.clientHeight;if(!w||(w===o.w&&h===o.h))return false;const d=Math.min(2,devicePixelRatio||1);o.w=w;o.h=h;cv.width=Math.round(w*d);cv.height=Math.round(h*d);g.setTransform(d,0,0,d,0,0);return true};
  new ResizeObserver(()=>{if(o.size())draw()}).observe(cv);
  return o;
}

/* ---------- silk: threads that hang in the air and ring when you brush them ---------- */
class Silk{
  constructor(n,seg){this.n=n;this.seg=seg;this.d=new Float32Array(n*seg);this.v=new Float32Array(n*seg);this.beads=[]}
  brush(x,y,vx,vy,at,r=70){
    for(let i=0;i<this.n;i++)for(let j=1;j<this.seg-1;j++){
      const p=at(i,j),dx=p.x-x,dy=p.y+this.d[i*this.seg+j]-y,q=dx*dx+dy*dy;
      if(q<r*r){const f=1-Math.sqrt(q)/r;this.v[i*this.seg+j]+=(clamp(vy,-30,30)*13+(dy>0?1:-1)*70)*f}
    }
  }
  step(dt){
    const {n,seg,d,v}=this;
    for(let i=0;i<n;i++)for(let j=1;j<seg-1;j++){const k=i*seg+j;v[k]+=((d[k-1]+d[k+1]-2*d[k])*230-d[k]*13)*dt;v[k]*=1-2.1*dt}
    for(let k=0;k<d.length;k++)d[k]=clamp(d[k]+v[k]*dt,-70,70);
    this.beads=this.beads.filter(b=>(b.t+=dt*b.s)<1);
  }
  draw(g,at,tone,wide=1){
    const {n,seg,d}=this;
    for(let i=0;i<n;i++){
      g.beginPath();let a=at(i,0);g.moveTo(a.x,a.y);
      for(let j=1;j<seg;j++){const b=at(i,j),y=b.y+d[i*seg+j],py=a.y+d[i*seg+j-1];g.quadraticCurveTo(a.x,py,(a.x+b.x)/2,(py+y)/2);a=b}
      g.strokeStyle=tone(i);g.lineWidth=wide;g.stroke();
    }
    this.beads.forEach(b=>{
      const f=b.t*(seg-1),j=Math.min(seg-2,Math.floor(f)),u=f-j,p=at(b.i,j),q=at(b.i,j+1),x=mix(p.x,q.x,u),y=mix(p.y+d[b.i*seg+j],q.y+d[b.i*seg+j+1],u),a=Math.sin(b.t*Math.PI);
      const l=g.createRadialGradient(x,y,0,x,y,13);l.addColorStop(0,css(b.c,.55*a));l.addColorStop(1,css(b.c,0));g.fillStyle=l;g.fillRect(x-13,y-13,26,26);
      g.fillStyle=css(b.c,a);g.beginPath();g.arc(x,y,2.6,0,TAU);g.fill();
    });
  }
}

/* ---------- the lists in Safety and Questions fade at an edge that has more ---------- */
$$('.fq-list').forEach(l=>{
  const edge=()=>{l.classList.toggle('up',l.scrollTop>4);l.classList.toggle('dn',l.scrollTop+l.clientHeight<l.scrollHeight-4)};
  l.addEventListener('scroll',edge,{passive:true});new ResizeObserver(edge).observe(l);edge();
});

/* ---------- questions: ask in your own words ---------- */
const askf=$('#fq-ask');
if(askf){
  const inp=$('input',askf),note=$('#fq-note'),qa=[...$$('#faq .fq-list button')],orb=$('.orb',askf),shape=$('path',orb);
  const KEY=[/cod(e|ing)|technical|install|set ?up|hard|easy|developer|difficult|start/,/software|apps?\b|integrat|connect|calendar|shopify|square|website builder|work with|tools?\b/,/visitor|sign(ed)? ?(in|up)|log ?in|account|without|guest|anyone|public/,/money(?! back)|spend|pay(?!ment)|send|texts?\b|emails?\b|messages?\b|approv|charge|permission|control/,/actually ask|did i ask|really ask|asked for|trick|inject|prompt/,/repeat|recurring|every (time|day|week|monday)|schedul|automat/,/wrong|doesn.t know|mistake|guess|make (things|stuff) up|lie\b|accura/,/team|staff|human|person|someone|step in|take over|join/,/topic|off.?topic|spam|sales pitch|only answer|refus|review|irrelevant|nonsense/,/\bdown\b|outage|offline|backup|models?\b|stops? working|\bfails?\b/,/privac|private|data|details?|phone|address|secur|safe|see my|who can see/,/look|colou?r|brand|match|design|font|style|logo|custom/,/shar(e|ed|ing)|invit|\blink|friend|partner|together|group|someone else/,/customers?\b|\bpay|checkout|discount|coupon|promo|voucher|\bcards?\b|\bbuy|\bsell/,/refund|money back|returns?\b/,/\bmcp\b|\bsafe|risk|connect|other services|third.?part/];
  let e=0,ev=0,to=0;
  /* one question is picked at a time; its answer shows beside the list */
  const list=$('#faq .fq-list'),box=$('#faq .fq-ans');
  const pick=(k,focus)=>{
    qa.forEach((b,i)=>{b.setAttribute('aria-selected',i===k);b.tabIndex=i===k?0:-1;$('#fq-a'+i).hidden=i!==k});
    box.scrollTop=0;const b=qa[k],top=b.offsetTop;
    if(top<list.scrollTop||top+b.offsetHeight>list.scrollTop+list.clientHeight)list.scrollTo({top:top-list.clientHeight/2+b.offsetHeight/2,behavior:reduced()?'auto':'smooth'});
    if(focus)b.focus({preventScroll:true});
  };
  /* landing.js brings the answer on screen where it stands below the list */
  const show=()=>box.dispatchEvent(new Event('picked'));
  qa.forEach((b,k)=>b.addEventListener('click',()=>{pick(k);show()}));
  list.addEventListener('keydown',v=>{const k=qa.indexOf(document.activeElement),n={ArrowDown:k+1,ArrowUp:k-1,Home:0,End:qa.length-1}[v.key];if(n==null||k<0)return;v.preventDefault();v.stopPropagation();pick((n+qa.length)%qa.length,true)});
  inp.addEventListener('input',()=>{ev+=5});inp.addEventListener('focus',()=>{to=.35});inp.addEventListener('blur',()=>{to=0});
  askf.addEventListener('submit',v=>{
    v.preventDefault();const t=inp.value.trim().toLowerCase();if(!t)return;ev+=12;
    if(/price|cost|how much|free|trial|plans?\b|cheap|expensive/.test(t)){note.innerHTML='Example plans are in <a href="#pricing">Pricing</a>, just below.';return}
    let best=-1,score=0;KEY.forEach((k,i)=>{const n=(t.match(new RegExp(k.source,'g'))||[]).length;if(n>score){score=n;best=i}});
    if(best<0){note.textContent="That one isn't answered here yet. These are the questions people ask most.";return}
    note.textContent='This is the closest answer.';
    pick(best);const c=$('#fq-a'+best);c.classList.remove('hit');void c.offsetWidth;c.classList.add('hit');show();
  });
  const N=9;
  const blob=t=>{const q=Array.from({length:N},(_,i)=>{const a=i/N*TAU,r=31+Math.sin(t*1.3+i*2.1)*(1.6+e*7)+Math.sin(t*2.1-i*1.4)*(1+e*5);return[50+Math.cos(a)*r,50+Math.sin(a)*r]}),m=(a,b)=>[(a[0]+b[0])/2,(a[1]+b[1])/2],s=m(q[N-1],q[0]);
    return'M'+s.map(v=>v.toFixed(1))+q.map((p,i)=>{const z=m(p,q[(i+1)%N]);return`Q${p.map(v=>v.toFixed(1))} ${z.map(v=>v.toFixed(1))}`}).join('')+'Z'};
  loop(askf,(dt,t)=>{if(!reduced()){ev+=((to-e)*40-ev*6)*dt;e=clamp(e+ev*dt,0,1.6)}shape.setAttribute('d',blob(reduced()?0:t))});
  shape.setAttribute('d',blob(0));
}

/* ---------- the page ends on the same threads it began with ---------- */
const strings=$('#strings');
if(strings){
  const S=new Silk(5,36);let W=1,H=1,T=0,lx=0,ly=0,next=2;
  const o=fit(strings,()=>{W=o.w;H=o.h;draw()});
  const at=(i,j)=>{const u=j/35;return{x:mix(-30,W+30,u),y:H*(.32+.07*i)+Math.sin(u*4.4+i*.16+T*.3)*H*.17*(1-i*.05)+Math.sin(u*9-T*.4+i*.3)*4}};
  const draw=()=>{const d=night.matches,g=o.g;g.clearRect(0,0,W,H);const G=g.createLinearGradient(0,0,W,0);G.addColorStop(0,css(d?[142,166,255]:[47,91,255],.8));G.addColorStop(1,css(d?[232,160,255]:[137,84,226],.8));S.draw(g,at,()=>G,1)};
  const brush=e=>{const r=strings.getBoundingClientRect(),x=e.clientX-r.left,y=e.clientY-r.top;S.brush(x,y,x-lx,y-ly,at,60);lx=x;ly=y;next=T+4};
  strings.addEventListener('pointermove',brush,{passive:true});
  strings.addEventListener('pointerdown',e=>{const r=strings.getBoundingClientRect();lx=e.clientX-r.left;ly=e.clientY-r.top-24;brush(e)},{passive:true});
  loop(strings,(dt,t)=>{if(o.size()){W=o.w;H=o.h}T=reduced()?0:t;if(!reduced()){if(t>next){next=t+2.6+Math.random()*2.5;const k=Math.random();S.brush(W*(.15+.7*k),H*.45,0,18,at,80);for(let i=0;i<2;i++)S.beads.push({i:(Math.random()*5)|0,t:0,s:.22+Math.random()*.1,c:night.matches?[142,166,255]:[47,91,255]})}S.step(dt)}draw()});
}

/* ---------- demos: side cards lean gently with the pointer ---------- */
const stage=$('#stage');
if(stage&&matchMedia('(hover:hover) and (min-width:1000px)').matches)stage.addEventListener('pointermove',e=>{if(reduced())return;const r=stage.getBoundingClientRect();stage.style.setProperty('--px',((e.clientX-r.left)/r.width*2-1).toFixed(3));stage.style.setProperty('--py',((e.clientY-r.top)/r.height*2-1).toFixed(3))},{passive:true});

/* ---------- headings and blocks arrive as you reach them ---------- */
if(!matchMedia('(prefers-reduced-motion: reduce)').matches&&'IntersectionObserver'in window){
  const words=h=>{let n=0;const walk=el=>[...el.childNodes].forEach(c=>{
    if(c.nodeType===3){const f=document.createDocumentFragment();c.textContent.split(/(\s+)/).forEach(w=>{if(!w)return;if(/^\s+$/.test(w)){f.append(' ');return}const o=document.createElement('span'),i=document.createElement('span');o.className='wd';i.textContent=w;i.style.setProperty('--n',n++);o.append(i);f.append(o)});c.replaceWith(f)}
    else if(c.nodeType===1&&!c.matches('svg'))walk(c)});walk(h);h.classList.add('wds')};
  $$('.hero h1,.safe h2,.price h2,.faq h2').forEach(words);
  const io=new IntersectionObserver(es=>es.forEach(e=>{if(e.isIntersecting){e.target.classList.add('here');io.unobserve(e.target)}}),{threshold:.15,rootMargin:'0px 0px -6% 0px'});
  $$('.wds').forEach(h=>io.observe(h));
  $$('.hdz p,#plans,.fq-ask,.fq-list,.fq-ans').forEach(el=>{const k=[...el.parentElement.children].indexOf(el);el.style.setProperty('--n',Math.min(k,6));el.classList.add('rise');io.observe(el);
    /* hand the element back to its own transitions once it has arrived */
    el.addEventListener('animationend',v=>{if(v.target===el)el.classList.remove('rise','here')})});
}
}
