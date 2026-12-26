/* Landing page motion below the hero (that is hero.js): the three setup scenes, the pricing bubbles, the FAQ question box, and text that
 * arrives as you scroll. Everything here is decoration or a scripted preview: it calls no
 * API, pauses off screen, and holds still when the device asks for reduced motion. */
{
const $=(s,r=document)=>r.querySelector(s), $$=(s,r=document)=>[...r.querySelectorAll(s)];
const {calm}=window.WebAgentMotion, night=matchMedia('(prefers-color-scheme: dark)');
const clamp=(v,a=0,b=1)=>Math.max(a,Math.min(b,v)), mix=(a,b,t)=>a+(b-a)*t, TAU=Math.PI*2;
const rgb=h=>[1,3,5].map(i=>parseInt(h.slice(i,i+2),16));
const blend=(a,b,t)=>rgb(a).map((v,i)=>Math.round(mix(v,rgb(b)[i],t)));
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

/* ---------- setup: plug in tools ---------- */
const plug=$('#vg-plug');
if(plug){
  const tiles=$$('button',plug),hub=$('.hub',plug),out=$('.hub span',plug),svg=$('svg',plug),NS='http://www.w3.org/2000/svg';
  const C=tiles.map((b,i)=>{const p=document.createElementNS(NS,'path'),q=document.createElementNS(NS,'path');q.setAttribute('class','fl');svg.append(p,q);return{b,p,q,on:i<2,c:i<2?1:0,cv:0,s:0,sv:0,i}});
  const count=()=>{const n=C.filter(c=>c.on).length;out.textContent=n?n+' connected':'Tap to connect'};
  function draw(t){
    const r=plug.getBoundingClientRect(),h=hub.getBoundingClientRect(),hx=h.left-r.left+h.width/2,hy=h.top-r.top+4;
    svg.setAttribute('viewBox',`0 0 ${r.width} ${r.height}`);
    C.forEach(c=>{const a=c.b.getBoundingClientRect(),x=a.left-r.left+a.width/2,y=a.top-r.top+a.height-3,sw=Math.sin(t*1.4+c.i*1.9);
      const ex=mix(x+sw*9,hx+(c.i-1.5)*13,c.c),ey=mix(y+36,hy,c.c),mx=(x+ex)/2+sw*4*(1-c.c),my=Math.max(y,ey)*.5+(y+ey)*.25+10+c.s;
      const d=`M${x.toFixed(1)} ${y.toFixed(1)}Q${mx.toFixed(1)} ${my.toFixed(1)} ${ex.toFixed(1)} ${ey.toFixed(1)}`;c.p.setAttribute('d',d);c.q.setAttribute('d',d);c.q.style.opacity=clamp(c.c*4-3)});
  }
  C.forEach(c=>{c.b.setAttribute('aria-pressed',c.on);c.b.addEventListener('click',()=>{c.on=!c.on;c.b.setAttribute('aria-pressed',c.on);c.sv+=c.on?220:-160;count();hub.classList.remove('hop');void hub.offsetWidth;hub.classList.add('hop');if(reduced()){c.c=c.on?1:0;draw(0)}})});
  plug.addEventListener('pointermove',e=>{const r=plug.getBoundingClientRect();if(e.clientY-r.top>60)C.forEach(c=>{const a=c.b.getBoundingClientRect(),d=Math.abs(e.clientX-(a.left+a.width/2));if(d<34)c.sv+=(e.movementY||0)*9})},{passive:true});
  count();
  loop(plug,(dt,t)=>{if(!reduced())C.forEach(c=>{c.cv+=(((c.on?1:0)-c.c)*90-c.cv*11)*dt;c.c+=c.cv*dt;c.sv+=(-c.s*120-c.sv*5)*dt;c.s=clamp(c.s+c.sv*dt,-30,34)});else C.forEach(c=>{c.c=c.on?1:0;c.s=c.cv=c.sv=0});draw(reduced()?0:t)});
}

/* ---------- setup: who gets which tools ---------- */
const ring=$('#vg-ring');
if(ring){
  const cv=$('canvas',ring),bs=$$('button',ring),out=$('output',ring);
  const NUM=[3,7,12],LAB=['Visitors get 3 safe tools','Members get 7 after signing in','Staff get all 12'];
  let role=0,lit=[1,0,0],px=null,py=null,dark=night.matches;
  const D=Array.from({length:12},(_,i)=>{const z=i<3?0:i<7?1:2,n=[3,4,5][z],j=i-[0,3,7][z];return{z,a:j/n*TAU+z*.7,r:[.3,.62,.9][z],x:0,y:0,vx:0,vy:0,l:0,i}});
  const o=fit(cv,()=>draw(0));
  function draw(t){
    const {g,w,h}=o;if(!w)return;g.clearRect(0,0,w,h);const cx=w/2,cy=h/2,R=Math.min(w,h)/2-6,c=dark?[142,166,255]:[47,91,255];
    for(let z=2;z>=0;z--){const r=R*[.46,.76,1][z]*(1+.012*Math.sin(t*1.2+z));g.beginPath();g.arc(cx,cy,r,0,TAU);g.fillStyle=css(c,.04+.1*lit[z]);g.fill();g.strokeStyle=css(c,.16+.5*lit[z]);g.lineWidth=1.4;g.stroke()}
    D.forEach(d=>{const x=cx+Math.cos(d.a+t*.09*(d.z%2?-1:1))*R*d.r*.94+d.x,y=cy+Math.sin(d.a+t*.09*(d.z%2?-1:1))*R*d.r*.94+d.y,r=5+3.5*d.l;
      d.sx=x;d.sy=y;if(d.l>.05){const l=g.createRadialGradient(x,y,0,x,y,r*3);l.addColorStop(0,css(c,.3*d.l));l.addColorStop(1,css(c,0));g.fillStyle=l;g.fillRect(x-r*3,y-r*3,r*6,r*6)}
      g.beginPath();g.arc(x,y,r,0,TAU);g.fillStyle=css(d.l>.5?c:dark?[90,102,140]:[176,186,212]);g.fill()});
  }
  /* where everything ends up: for a page that holds still, also when it stops moving halfway (lighter.js) */
  const settle=()=>{lit=[0,1,2].map(z=>z<=role?1:0);D.forEach(d=>{d.l=d.z<=role?1:0;d.x=d.y=d.vx=d.vy=0})};
  const set=k=>{role=k;bs.forEach((b,i)=>b.setAttribute('aria-pressed',i===k));out.textContent=LAB[k];if(reduced()){settle();draw(0)}};
  bs.forEach((b,i)=>b.addEventListener('click',()=>set(i)));
  cv.addEventListener('click',e=>{const r=cv.getBoundingClientRect(),d=Math.hypot(e.clientX-r.left-r.width/2,e.clientY-r.top-r.height/2)/(Math.min(r.width,r.height)/2);set(d<.46?0:d<.76?1:2)});
  cv.addEventListener('pointermove',e=>{const r=cv.getBoundingClientRect();px=e.clientX-r.left;py=e.clientY-r.top},{passive:true});
  cv.addEventListener('pointerleave',()=>{px=null});
  night.addEventListener?.('change',()=>{dark=night.matches;draw(0)});
  set(0);
  loop(ring,(dt,t)=>{o.size();if(!reduced()){lit=lit.map((l,z)=>l+((z<=role?1:0)-l)*(1-Math.exp(-dt*(9-z*2))));D.forEach(d=>{d.l+=((d.z<=role?1:0)-d.l)*(1-Math.exp(-dt*(4+d.i%4)));let fx=0,fy=0;if(px!==null&&d.sx){const dx=d.sx-px,dy=d.sy-py,q=Math.hypot(dx,dy)||1;if(q<54){fx=dx/q*(54-q)*26;fy=dy/q*(54-q)*26}}d.vx+=(fx-d.x*60-d.vx*7)*dt;d.vy+=(fy-d.y*60-d.vy*7)*dt;d.x+=d.vx*dt;d.y+=d.vy*dt})}else settle();draw(reduced()?0:t)});
}

/* ---------- setup: colour and shape ---------- */
const pad=$('#vg-pad');
if(pad){
  const puck=$('.puck',pad),bub=$('.pb',pad),PAL=['#2f5bff','#7a4fe0','#d6407f','#e0632f','#c99a16','#1b8f6a','#0b7f92'];
  let x=.12,y=.3,tx=.12,ty=.3,vx=0,vy=0,down=false,used=false;
  pad.style.setProperty('--pal',`linear-gradient(90deg,${PAL.join(',')})`);
  const draw=()=>{
    const f=clamp(x)*(PAL.length-1),i=Math.min(PAL.length-2,Math.floor(f)),c=css(blend(PAL[i],PAL[i+1],f-i)),r=mix(30,3,clamp(y));
    puck.style.left=clamp(x)*100+'%';puck.style.top=clamp(y)*100+'%';puck.style.background=c;
    bub.style.background=c;bub.style.borderRadius=`${r}px ${r}px ${r}px ${Math.min(6,r)}px`;
    bub.style.transform=`rotate(${clamp(vx*3,-7,7).toFixed(2)}deg) scale(${(1+clamp(Math.abs(vx)*.05,0,.08)).toFixed(3)},${(1-clamp(Math.abs(vx)*.04,0,.06)).toFixed(3)})`;
    pad.setAttribute('aria-valuenow',Math.round(clamp(x)*100));pad.setAttribute('aria-valuetext',`${['Blue','Violet','Raspberry','Orange','Gold','Green','Teal'][Math.round(f)]}, ${y<.33?'round':y<.7?'soft':'square'} corners`);
  };
  const put=e=>{const r=pad.getBoundingClientRect();used=true;tx=clamp((e.clientX-r.left)/r.width,.04,.96);ty=clamp((e.clientY-r.top)/r.height,.07,.93);if(reduced()){x=tx;y=ty;draw()}};
  pad.addEventListener('pointerdown',e=>{down=true;if(e.pointerType==='mouse')pad.setPointerCapture(e.pointerId);put(e)});
  pad.addEventListener('pointermove',e=>{if(down)put(e)});
  ['pointerup','pointercancel'].forEach(n=>pad.addEventListener(n,()=>{down=false}));
  pad.addEventListener('keydown',e=>{const d={ArrowLeft:[-.08,0],ArrowRight:[.08,0],ArrowUp:[0,-.15],ArrowDown:[0,.15]}[e.key];if(!d)return;e.preventDefault();used=true;tx=clamp(tx+d[0],.04,.96);ty=clamp(ty+d[1],.07,.93);if(reduced()){x=tx;y=ty;draw()}});
  loop(pad,(dt,t)=>{if(!reduced()){if(!used){tx=.5+.42*Math.sin(t*.42);ty=.5+.36*Math.sin(t*.71)}vx+=((tx-x)*90-vx*13)*dt;vy+=((ty-y)*90-vy*13)*dt;x+=vx*dt;y+=vy*dt}else{x=tx;y=ty;vx=vy=0}draw()});
  draw();
}

/* ---------- pricing: every chat is a bubble ---------- */
const pool=$('#pool');
if(pool){
  const cv=$('canvas',pool),conv=$('#conv'),card=pool.parentElement,COUNT=[4,13,30,54,84],P=[];let px=null,py=null,dark=night.matches,want=0;
  const o=fit(cv,()=>{if(reduced())settle()});
  const col=()=>dark?[[30,40,78],[33,44,86],[29,48,74],[42,40,72]]:[[234,239,255],[240,243,255],[230,245,243],[255,238,243]];
  const rnd=(i,k)=>{const v=Math.sin(i*12.9898+k*78.233)*43758.5453;return v-Math.floor(v)};
  const add=i=>{const r=(9+((i*37)%11))*(o.w<600?.85:1);P.push({x:o.w*(.06+.88*((i*.618)%1)),y:o.h+20+Math.random()*30,hx:.01+.98*clamp((i*.618034)%1+(rnd(i,1)-.5)*.09),hy:.06+.88*clamp((i*.7548777)%1+(rnd(i,2)-.5)*.3),vx:0,vy:0,r,s:0,sv:0,c:(rnd(i,3)*4)|0,p:i*1.7,out:false})};
  function draw(){
    const {g,w,h}=o,C=col();g.clearRect(0,0,w,h);
    P.forEach(b=>{const r=b.r*clamp(b.s,0,1.3);if(r<.4)return;g.save();g.translate(b.x,b.y);g.rotate(clamp(b.vx*.004,-.4,.4));g.fillStyle=css(C[b.c],1);g.beginPath();g.moveTo(-r*.55,r*.5);g.quadraticCurveTo(-r*.7,r*1.25,-r*1.15,r*1.2);g.quadraticCurveTo(-r*1.05,r*.8,-r*1.1,r*.2);g.ellipse(0,0,r*1.18,r*.92,0,Math.PI*.93,Math.PI*2.72);g.closePath();
      /* solid and pale, with a hair of space round each, so a crowd never gets darker */
      g.globalCompositeOperation='destination-out';g.lineWidth=2.5;g.stroke();g.globalCompositeOperation='source-over';g.fill();
      /* the three dots are cut out, so the card shows through */
      g.globalCompositeOperation='destination-out';g.fillStyle='#000';for(let k=-1;k<2;k++){g.beginPath();g.arc(k*r*.42,0,r*.1,0,TAU);g.fill()}g.restore()});
  }
  const settle=()=>{while(P.length<want)add(P.length);P.length=want;P.forEach(b=>{b.x=b.hx*o.w;b.y=b.hy*o.h;b.s=1});draw()};
  const sync=()=>{want=Math.round(COUNT[+conv.value]*clamp(o.w*o.h/88000,.45,1));if(reduced())settle()};
  conv.addEventListener('input',sync);addEventListener('resize',sync);
  card.addEventListener('pointermove',e=>{const r=cv.getBoundingClientRect();px=e.clientX-r.left;py=e.clientY-r.top},{passive:true});
  for(const n of ['pointerleave','pointercancel'])card.addEventListener(n,()=>{px=null});card.addEventListener('pointerup',e=>{if(e.pointerType!=='mouse')px=null});
  card.addEventListener('click',e=>{const r=cv.getBoundingClientRect(),x=e.clientX-r.left,y=e.clientY-r.top;P.forEach(b=>{const dx=b.x-x,dy=b.y-y,d=Math.hypot(dx,dy)||1,f=Math.max(0,1-d/190)*620;b.vx+=dx/d*f;b.vy+=dy/d*f})});
  night.addEventListener?.('change',()=>{dark=night.matches;draw()});
  let due=0;
  loop(pool,(dt,t)=>{
    if(o.size()||!want)sync();if(reduced()){settle();return}
    due+=dt;while(due>.022){due-=.022;const live=P.filter(b=>!b.out).length;if(live<want)add(P.length);else if(live>want){for(let i=P.length;i--;)if(!P[i].out){P[i].out=true;break}}}
    P.forEach(b=>{const hx=b.hx*o.w+Math.sin(t*.5+b.p)*9,hy=b.hy*o.h+Math.cos(t*.62+b.p*1.3)*7;let fx=(hx-b.x)*16,fy=(hy-b.y)*16;
      if(px!==null){const dx=b.x-px,dy=b.y-py,d=Math.hypot(dx,dy)||1;if(d<84){fx+=dx/d*(84-d)*30;fy+=dy/d*(84-d)*30}}
      b.vx+=(fx-b.vx*4.4)*dt;b.vy+=(fy-b.vy*4.4)*dt;b.x+=b.vx*dt;b.y+=b.vy*dt;b.sv+=(((b.out?0:1)-b.s)*130-b.sv*13)*dt;b.s+=b.sv*dt});
    for(let i=P.length;i--;)if(P[i].out&&P[i].s<.04)P.splice(i,1);
    draw();
  });
  /* prices count to their new value, and a soft light follows the pointer over each plan */
  $$('.bill').forEach(s=>s.addEventListener('click',()=>{if(reduced())return;$$('.amt b').forEach(b=>{const to=+b.textContent.replace(/\D/g,''),was=+(b.dataset.was||(to===+b.dataset.m?b.dataset.y:b.dataset.m)),t0=performance.now();if(was===to)return;b.dataset.was=to;const f=n=>{const u=clamp((n-t0)/620),e=1-(1-u)**4;b.textContent='$'+Math.round(mix(was,to,e));if(u<1)requestAnimationFrame(f)};requestAnimationFrame(f)})}));
  $$('.amt b').forEach(b=>{b.dataset.was=b.dataset.m});
  $$('.plan').forEach(p=>p.addEventListener('pointermove',e=>{const r=p.getBoundingClientRect(),x=(e.clientX-r.left)/r.width,y=(e.clientY-r.top)/r.height;p.style.setProperty('--gx',x*100+'%');p.style.setProperty('--gy',y*100+'%');if(e.pointerType==='mouse'){p.style.setProperty('--rx',((.5-y)*5).toFixed(2)+'deg');p.style.setProperty('--ry',((x-.5)*6).toFixed(2)+'deg')}},{passive:true}));
  $$('.plan').forEach(p=>p.addEventListener('pointerleave',()=>{p.style.setProperty('--rx','0deg');p.style.setProperty('--ry','0deg')}));
}

/* ---------- questions: ask in your own words ---------- */
const askf=$('#fq-ask');
if(askf){
  const inp=$('input',askf),note=$('#fq-note'),qa=$$('.qa details'),orb=$('.orb',askf),shape=$('path',orb);
  const KEY=[/cod(e|ing)|technical|install|set ?up|hard|easy|developer|difficult|start/,/software|apps?\b|integrat|connect|calendar|shopify|square|website builder|work with|tools?\b/,/visitor|sign(ed)? ?(in|up)|log ?in|account|without|guest|anyone|public/,/money|spend|refund|pay|send|texts?\b|emails?\b|messages?\b|approv|charge|permission|control/,/actually ask|did i ask|really ask|asked for|trick|inject|prompt/,/repeat|recurring|every (time|day|week|monday)|schedul|automat/,/wrong|doesn.t know|mistake|guess|make (things|stuff) up|human|person|lie\b|accura/,/privac|private|data|details?|phone|address|secur|safe|see my|who can see/,/look|colou?r|brand|match|design|font|style|logo|custom/];
  let e=0,ev=0,to=0;
  const slide=(d,open)=>{
    const p=$('p',d);if(d.open===open&&!d._an)return;
    if(reduced()||!p.animate){d.open=open;return}
    d._an?.cancel();if(open)d.open=true;d.classList.toggle('shut',!open);
    const h=p.scrollHeight,a=d._an=p.animate([{height:open?'0px':h+'px',opacity:open?0:1,marginBottom:open?'0px':'22px'},{height:open?h+'px':'0px',opacity:open?1:0,marginBottom:open?'22px':'0px'}],{duration:open?440:320,easing:'cubic-bezier(.2,.85,.25,1)'});
    p.style.overflow='hidden';a.onfinish=()=>{d._an=null;p.style.overflow='';if(!open)d.open=false;d.classList.remove('shut')};
  };
  qa.forEach(d=>$('summary',d).addEventListener('click',v=>{v.preventDefault();const open=!d.open||d.classList.contains('shut');if(open)qa.forEach(x=>{if(x!==d&&x.open)slide(x,false)});slide(d,open)}));
  inp.addEventListener('input',()=>{ev+=5});inp.addEventListener('focus',()=>{to=.35});inp.addEventListener('blur',()=>{to=0});
  askf.addEventListener('submit',v=>{
    v.preventDefault();const t=inp.value.trim().toLowerCase();if(!t)return;ev+=12;
    if(/price|cost|how much|free|trial|plans?\b|cheap|expensive/.test(t)){note.innerHTML='Example plans are in <a href="#pricing">Pricing</a>, just below.';return}
    let best=-1,score=0;KEY.forEach((k,i)=>{const n=(t.match(new RegExp(k.source,'g'))||[]).length;if(n>score){score=n;best=i}});
    if(best<0){note.textContent="That one isn't answered here yet. These are the questions people ask most.";return}
    note.textContent='This is the closest answer.';
    qa.forEach((x,i)=>{if(i!==best&&x.open)slide(x,false)});slide(qa[best],true);
    qa[best].classList.remove('hit');void qa[best].offsetWidth;qa[best].classList.add('hit');
    later(()=>qa[best].scrollIntoView({block:'nearest',behavior:reduced()?'auto':'smooth'}),380);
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
  $$('.hero h1,.safe h2,.steps h2,.price h2,.faq h2').forEach(words);
  const io=new IntersectionObserver(es=>es.forEach(e=>{if(e.isIntersecting){e.target.classList.add('here');io.unobserve(e.target)}}),{threshold:.15,rootMargin:'0px 0px -6% 0px'});
  $$('.wds').forEach(h=>io.observe(h));
  $$('.hdz p,.sf-q,.sf-flow,.pl li,.st,.est,.plan,.fq-ask,.qa details').forEach(el=>{const k=[...el.parentElement.children].indexOf(el);el.style.setProperty('--n',Math.min(k,6));el.classList.add('rise');io.observe(el);
    /* hand the element back to its own transitions once it has arrived */
    el.addEventListener('animationend',v=>{if(v.target===el)el.classList.remove('rise','here')})});
}
}
