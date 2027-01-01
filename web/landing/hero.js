/* The landing page's first screen: a street where every business is its own small world. A
 * customer's line types itself, a silk thread carries it to the door, and the answer comes back
 * as a bubble from that business. Then the line and the business slide away together and the
 * next ones arrive. Drag the street to walk along it; almost everything on it can be tapped,
 * brushed or picked up. It is a scripted preview: it calls no API, pauses off screen, and
 * holds still for reduced motion. The first three businesses match the first three demos. */
{
const $=(s,r=document)=>r.querySelector(s);
const motion=window.WebAgentMotion, calm=matchMedia('(prefers-reduced-motion: reduce)'), night=matchMedia('(prefers-color-scheme: dark)');
const {PI,sin,cos,abs,hypot,atan2,round,min,max,floor,ceil,sign,exp}=Math, TAU=PI*2;
const clamp=(v,a=0,b=1)=>max(a,min(b,v)), mix=(a,b,t)=>a+(b-a)*t, smooth=t=>{t=clamp(t);return t*t*(3-2*t)}, near=(dt,k)=>1-exp(-dt*k);
const rgb=h=>[1,3,5].map(i=>parseInt(h.slice(i,i+2),16));
const lerpc=(p,q,t)=>p.map((v,i)=>round(mix(v,q[i],t)));
const col=c=>typeof c==='string'?rgb(c):c, css=(c,a=1)=>`rgba(${col(c).join(',')},${a})`, tone=(a,b,t)=>css(lerpc(col(a),col(b),t));
const rnd=(i,k=1)=>{const v=sin(i*12.9898+k*78.233)*43758.5453;return v-floor(v)};
const SERIF='"Instrument Serif",Georgia,serif', SANS='Inter,system-ui,sans-serif';
const date=k=>$(`[data-date="${k}"]`)?.textContent||'Saturday';
const pill=(g,x,y,w,h,r=h/2)=>{r=min(r,w/2,h/2);g.beginPath();g.moveTo(x+r,y);g.arcTo(x+w,y,x+w,y+h,r);g.arcTo(x+w,y+h,x,y+h,r);g.arcTo(x,y+h,x,y,r);g.arcTo(x,y,x+w,y,r);g.closePath()};
const dot=(g,x,y,r,ry=r,a=0)=>{g.beginPath();g.ellipse(x,y,r,ry,a,0,TAU)};
const poly=(g,...p)=>{g.beginPath();g.moveTo(p[0],p[1]);for(let i=2;i<p.length;i+=2)g.lineTo(p[i],p[i+1]);g.closePath()};
const line=(g,...p)=>{g.beginPath();g.moveTo(p[0],p[1]);for(let i=2;i<p.length;i+=2)g.lineTo(p[i],p[i+1]);g.stroke()};
const pen=(g,c,w)=>{g.strokeStyle=c;g.lineWidth=w;g.lineCap=g.lineJoin='round'};
const glow=(g,x,y,r,c,a)=>{const G=g.createRadialGradient(x,y,0,x,y,r);G.addColorStop(0,css(c,a));G.addColorStop(1,css(c,0));g.fillStyle=G;g.fillRect(x-r,y-r,r*2,r*2)};

/* ---------- silk: a line that can be brushed, plucked and pulled ---------- */
function silk(n,{k=420,hold=26,wide=60}={}){
  const A=()=>new Float32Array(n),s={n,x:A(),y:A(),bx:A(),by:A(),dx:A(),dy:A(),vx:A(),vy:A(),grab:null};
  s.poke=(i,fx,fy,r=8)=>{for(let j=max(1,i-r);j<min(n-1,i+r);j++){const f=.5+.5*cos((j-i)/r*PI);s.vx[j]+=fx*f;s.vy[j]+=fy*f}};
  s.near=(x,y)=>{let b=0,q=1e9;for(let i=0;i<n;i++){const d=(s.x[i]-x)**2+(s.y[i]-y)**2;if(d<q){q=d;b=i}}return[b,Math.sqrt(q)]};
  s.step=(dt,c,R=34,f=900)=>{
    const {dx,dy,vx,vy,x,y,bx,by}=s,G=s.grab;
    for(let i=1;i<n-1;i++){
      let ax=(dx[i-1]+dx[i+1]-2*dx[i])*k-dx[i]*hold,ay=(dy[i-1]+dy[i+1]-2*dy[i])*k-dy[i]*hold;
      if(c&&c.on&&!G){const ex=x[i]-c.x,ey=y[i]-c.y,d=hypot(ex,ey);if(d<R){const q=(1-d/R)**2;ax+=ex/(d||1)*q*f+c.vx*q*5;ay+=ey/(d||1)*q*f+c.vy*q*5}}
      if(G){const q=exp(-((i-G.i)**2)/10);ax+=(G.x-bx[i]-dx[i])*q*900;ay+=(G.y-by[i]-dy[i])*q*900}
      const d=1-(G?9:3.2)*dt;vx[i]=(vx[i]+ax*dt)*d;vy[i]=(vy[i]+ay*dt)*d}
    for(let i=0;i<n;i++){if(i&&i<n-1){dx[i]=clamp(dx[i]+vx[i]*dt,-wide,wide);dy[i]=clamp(dy[i]+vy[i]*dt,-wide,wide)}x[i]=bx[i]+dx[i];y[i]=by[i]+dy[i]}};
  /* m fine strands, each off to its own side by up to w(i) */
  s.draw=(g,m,w,tw=0,a=0,b=n)=>{for(let j=0;j<m;j++){const o=m>1?j/(m-1)*2-1:0;let lx=0,ly=0;g.beginPath();
    for(let i=a;i<b;i++){const p=max(0,i-1),q=min(n-1,i+1),ex=s.x[q]-s.x[p],ey=s.y[q]-s.y[p],l=hypot(ex,ey)||1,f=w(i,o)*(tw?cos(i*.16+tw+o*.5):1),X=s.x[i]-ey/l*f,Y=s.y[i]+ex/l*f;
      if(i===a)g.moveTo(X,Y);else if(i===a+1)g.lineTo((lx+X)/2,(ly+Y)/2);else g.quadraticCurveTo(lx,ly,(lx+X)/2,(ly+Y)/2);lx=X;ly=Y}
    g.lineTo(lx,ly);g.stroke()}};
  return s;
}

/* a sack of flour, full or nearly empty, standing at 0 */
function sack(g,full,lie){g.save();if(lie)g.translate(0,8);const h=lie?17:mix(13,27,full),w=lie?25:20;g.fillStyle='#f3e6cf';g.beginPath();g.moveTo(-w/2,0);g.bezierCurveTo(-w/2-2.5,-h*.5,-w/2+1,-h*.8,-w*.3,-h);g.lineTo(w*.3,-h);g.bezierCurveTo(w/2-1,-h*.8,w/2+2.5,-h*.5,w/2,0);g.closePath();g.fill();pen(g,'#c9ab80',1.1);g.stroke();g.beginPath();g.moveTo(-w*.3,-h);g.quadraticCurveTo(0,-h+(full>.5?3:6),w*.3,-h);g.stroke();g.fillStyle='#b5603c';g.font='700 5.6px "DM Sans",Inter,sans-serif';g.textAlign='center';g.textBaseline='middle';g.fillText('FLOUR',0,-h*.45);g.restore()}

/* ---------- people ---------- */
/* about 80 tall, feet at 0, facing right. p is where they are in their step */
function hair(g,o,x,y){g.fillStyle=o.hair;
  if(o.cut==='bun'){dot(g,x-6.5,y-6.5,4.2);g.fill()}
  if(o.cut==='bob'){g.beginPath();g.moveTo(x+3,y-8);g.bezierCurveTo(x-10,y-11,x-12,y+2,x-8.5,y+8);g.lineTo(x-1,y+7);g.lineTo(x-1,y-2);g.closePath();g.fill()}
  if(o.cut==='curl')for(let i=0;i<7;i++){const a=-2.9+i*.42;dot(g,x-1+cos(a)*6.6,y-1.500+sin(a)*6.8,3.5);g.fill()}
  g.beginPath();g.moveTo(x+6.4,y-3.4);g.bezierCurveTo(x+5,y-10.5,x-7,y-11,x-7.4,y);g.bezierCurveTo(x-7,y+3,x-5,y+4,x-4,y+3);g.bezierCurveTo(x-3.500,y-3,x,y-5,x+6.4,y-3.4);g.fill();
  if(o.cut==='hat'){g.fillStyle=o.hat;g.beginPath();g.moveTo(x-7.6,y-3);g.bezierCurveTo(x-8,y-14,x+7,y-14,x+7,y-4);g.closePath();g.fill();pill(g,x-8,y-5.500,15.5,3.6);g.fill()}}
/* where a hand holds something, from the side and, T of the way round, facing you */
const grip=(o,T)=>{const [x,y,e=2]=o.hold,F=o.front||(y<-70?[-13,-76]:y<-50?[-19,-61]:[-11.5,y]),c=smooth(T);return[mix(x,F[0],c),mix(y,F[1],c),mix(e,F[0]-3,c)]};
/* T: how far they have turned, 0 from the side, 1 facing you. Turning brings the shoulder nearest the
 * shops round to the side they were walking toward, and that is the arm that waves; the arm nearest you
 * stays down with whatever it carries */
function person(g,x,o,p,dir=1,al=1,mv=1,y=0,v=0){
  const b=mv*abs(cos(p))*1.6,T=look(v),R=8.6*sin(T*PI/2),m=(a,c)=>mix(a,c,T);g.save();g.globalAlpha*=al;g.translate(x,y);
  g.fillStyle='rgba(15,18,50,.12)';dot(g,0,0,13,2.6);g.fill();g.scale(dir*(o.s||1),o.s||1);g.lineCap=g.lineJoin='round';
  const leg=(q,c,k)=>{const th=mv*sin(q)*.5+(1-mv)*k*.08*(1-T),kn=mv*max(0,cos(q))*.95,hy=-36-b,h0=k*4.2*T,kx=h0+sin(th)*17,ky=hy+cos(th)*17,fx=kx+sin(th-kn)*17,fy=min(-2.4,ky+cos(th-kn)*17);pen(g,c,6.4);line(g,h0,hy,kx,ky,fx,fy);pen(g,o.shoe||'#23243a',4.8);line(g,fx,fy,fx+m(4.6,k*2),fy+.2-kn*1.500+T*.5)};
  const sy=-58-b,dark=tone(o.top,'#10122e',.2),hang=(q,k)=>{const a=-mv*sin(q)*.52+(1-mv)*k*.07+k*.07*T,ex=k*R+sin(a)*12.5,ey=sy+cos(a)*12.5,f=a+.45*(1-T);return[ex,ey,ex+sin(f)*12,ey+cos(f)*12]},far=()=>wave(g,R,sy,hang(p+PI,1),v,dark,o.skin);
  if(o.prop==='case'){g.save();g.translate(m(-10,-2),-47-b);g.rotate(m(.13,.05)+sin(p*2)*.015);g.fillStyle=tone(o.case,'#10122e',.18);pill(g,-9.5,-2,19,20,6);g.fill();g.fillStyle=o.case;pill(g,-9,-15,18,32,7);g.fill();g.fillStyle=tone(o.case,'#ffffff',.2);pill(g,-6.500,3,13,9.5,3);g.fill();pen(g,'rgba(255,255,255,.4)',1.1);line(g,-6,-4,6,-4);g.restore()}
  if(T<.55)far();leg(p+PI,tone(o.leg,'#10122e',.24),1);leg(p,o.leg,-1);
  const h=(o.hem||-30)-b,fl=o.flare||0;g.fillStyle=o.top;g.beginPath();g.moveTo(-4.500,-64-b);g.bezierCurveTo(m(-9.5,-10.6),-62.500-b,m(-8.5,-9.8),-53-b,m(-8.4,-8.6),-46-b);g.lineTo(-8.8-fl*m(1,.8),h);g.quadraticCurveTo(0,h+2.6,m(8.4,8.8)+fl*m(.6,.8),h);g.lineTo(m(7.6,8.6),-47-b);g.bezierCurveTo(m(8.4,9.8),m(-58,-54)-b,m(7,10.6),-63-b,m(4,4.5),-64-b);g.closePath();g.fill();
  if(o.apron){g.fillStyle=o.apron;g.beginPath();g.moveTo(m(1,-5.5),m(-58,-55)-b);g.lineTo(m(7.8,5.5),m(-54,-55)-b);g.lineTo(m(8.8,7),h+3);g.lineTo(m(-1,-7),h+m(4,3));g.closePath();g.fill()}
  if(T>0){g.save();g.globalAlpha*=T;g.fillStyle=o.skin;dot(g,0,-64-b,3.6,2.6);g.fill();g.restore()}
  pen(g,o.skin,4.6);line(g,m(.4,0),-64-b,m(1,0),-68-b);
  if(o.scarf){pen(g,o.scarf,5);line(g,m(-3,-3.8),-63.5-b,m(4,3.8),-63.2-b);g.lineWidth=4;line(g,m(-3,-2.4),-62-b,m(-7-mv*3,-3.6),-53-b+sin(p*2))}
  head(g,o,m(1.6,0),-73-b,6.6,7.3,T);
  if(o.prop==='sack'){g.save();g.translate(m(-7,-18),-68-b);g.rotate(m(-.12,-.2));sack(g,1,1);g.restore()}
  if(T>=.55)far();
  /* the arm nearest you */
  let H;if(o.hold){const [hx,hy,ex]=grip(o,T);H=[hx,hy-b];pen(g,dark,5.6);g.beginPath();g.moveTo(-R,sy);g.quadraticCurveTo(ex,sy+16,hx,hy-b);g.stroke()}else{const q=hang(p,-1);H=[q[2],q[3]];pen(g,dark,5.6);line(g,-R,sy,...q)}g.fillStyle=o.skin;dot(g,H[0],H[1],2.7);g.fill();
  if(o.prop==='tray'){const [u,q]=H;g.fillStyle='#c9ced6';dot(g,u+2,q-3,13,2.6);g.fill();g.fillStyle='#d8455a';pill(g,u-4,q-14,5,8,2);g.fill();g.fillStyle='#fff6e2';pill(g,u+4,q-11,8,7,3);g.fill()}
  if(o.prop==='bag'){pen(g,o.bag,1.5);line(g,H[0]-3,H[1]+8,H[0],H[1],H[0]+3,H[1]+8);g.fillStyle=o.bag;pill(g,H[0]-7,H[1]+7,14,14,2);g.fill();if(o.note){pen(g,o.note,1.2);line(g,H[0]+1.500,H[1]+17,H[0]+1.500,H[1]+10,H[0]+4,H[1]+12);g.fillStyle=o.note;dot(g,H[0]-.2,H[1]+17,2,1.500);g.fill()}}
  if(o.prop==='phone'){const [u,q]=H;g.fillStyle='#20233a';pill(g,u-1.5,q-11,6.5,12.5,1.6);g.fill();g.fillStyle='#bfe3ff';pill(g,u-.6,q-9.800,4.7,9.4,.9);g.fill()}
  if(o.prop==='box'){const [u,v]=H;pen(g,o.bag,2);g.beginPath();g.moveTo(u-5,v+4);g.quadraticCurveTo(u,v-3,u+5,v+4);g.stroke();g.fillStyle=o.bag;pill(g,u-13,v+4,26,17,5);g.fill();g.fillStyle='#fff6e2';pill(g,u-1,v+7.500,10.5,10,4);g.fill();g.fillStyle='#4a3a4d';poly(g,u+.5,v+17.5,u+.5,v+10,u+3,v+12.500,u+5.5,v+12.500,u+8,v+10,u+8,v+17.5);g.fill()}
  g.restore();
}
/* ---------- animals ---------- */
function bird(g,x,y,dir,c,f,t,hop=0){ /* f: how much it is flying */
  g.save();g.translate(x,y-hop);g.scale(dir,1);
  if(f<.5){pen(g,c.leg,1.1);line(g,-1,-2,-1.5,0+hop*.5);line(g,2,-2,2,0+hop*.5)}
  g.rotate(f*.18);g.fillStyle=c.wing;poly(g,-6,-6,-16,-2-f*3,-15,-6-f*3);g.fill();
  g.fillStyle=c.body;g.beginPath();g.moveTo(-8,-5);g.bezierCurveTo(-6,-13,2,-13,5,-15);g.bezierCurveTo(12,-16,12,-8,8,-5);g.bezierCurveTo(4,0,-4,0,-8,-5);g.fill();
  g.fillStyle=c.belly;g.beginPath();g.moveTo(8,-5.500);g.bezierCurveTo(4,-.8,-2,-1,-4,-2.6);g.bezierCurveTo(0,-7,5,-7,8,-5.5);g.fill();
  g.fillStyle=c.beak;poly(g,10,-12,15,-10.4+sin(t*9)*(hop?0:.2),9.8,-9);g.fill();g.fillStyle='#fff';dot(g,7.4,-11.4,1.7);g.fill();g.fillStyle='#15162c';dot(g,7.8,-11.4,1);g.fill();
  g.fillStyle=c.wing;if(f>.05){const u=sin(t*30);poly(g,-5,-8,3,-9,-3,-9-u*15*f,-9,-8-u*11*f);g.fill()}else{g.beginPath();g.moveTo(3,-9);g.bezierCurveTo(0,-3,-6,-3,-10,-4);g.bezierCurveTo(-7,-9,-2,-11,3,-9);g.fill()}
  g.restore();
}
/* a bird with places to sit: tap it, or come too close, and it flies off and comes back */
function flier(c,spots){
  const b={i:0,f:0,u:1,x:0,y:0,dir:1,wait:4,hop:0,a:[0,0],z:[0,0]};
  b.go=(k)=>{if(b.u<1)return;b.a=[b.x,b.y];b.i=k??(b.i+1+floor(rnd(b.wait*9+b.x,4)*(spots().length-1)))%spots().length;b.u=0;b.wait=5+rnd(b.i+b.x,2)*6};
  b.step=(dt,t)=>{const S=spots(),z=S[b.i%S.length];if(STILL.on)b.u=1;if(b.u<1){b.u=min(1,b.u+dt/1.7);const u=smooth(b.u);b.dir=sign(z[0]-b.a[0])||1;b.x=mix(b.a[0],z[0],u);b.y=mix(b.a[1],z[1],u)-sin(u*PI)*64+sin(t*8)*2*sin(u*PI);b.f=min(1,sin(b.u*PI)*5)}
    else{b.x=z[0];b.y=z[1];b.f=0;b.hop=z[2]&&!STILL.on&&sin(t*2.1)>.55?abs(sin(t*9))*4:0;if(sin(t*.7+b.i)>.96)b.dir=sin(t*5)>0?1:-1;if(STILL.a>.5&&(b.wait-=dt)<0)b.go()}};
  b.draw=(g,t)=>bird(g,b.x,b.y,b.dir,c,b.f,t,b.hop);b.hit=(x,y)=>hypot(x-b.x,y-b.y+8)<22;return b;
}
/* a cat that sits, watches your finger and flicks its tail. h: how high it has jumped */
function cat(g,x,y,dir,c,t,look,h=0,hang=1){
  g.save();g.translate(x,y-h);g.scale(dir,1);const sw=sin(t*1.7)+sin(t*.6)*.6,up=h>1?1:0;
  pen(g,c.fur,5.4);g.beginPath();g.moveTo(-9,-4);if(hang)g.bezierCurveTo(-21,-3,-24+sw*3,13,-17+sw*7,27);else g.bezierCurveTo(-24,-2,-26,-16-sw*3,-18+sw*4,-24);g.stroke();
  g.fillStyle=c.fur;g.beginPath();g.moveTo(-12,0);g.bezierCurveTo(-19,-12,-12,-25,-3,-29);g.lineTo(9,-29);g.bezierCurveTo(13,-20,11,-8,12,0);g.closePath();g.fill();
  if(c.tab){pen(g,c.tab,2);
    /* rings round the tail, bars down the back */
    const bz=(u,k)=>{const v=1-u,p=k?[-4,-3,13,27]:[-9,-21,-24+sw*3,-17+sw*7];return v*v*v*p[0]+3*v*v*u*p[1]+3*v*u*u*p[2]+u*u*u*p[3]};g.lineCap='butt';if(hang)for(const u of [.42,.56,.7,.84]){const x=bz(u,0),y=bz(u,1),e=bz(u+.03,0)-bz(u-.03,0),f=bz(u+.03,1)-bz(u-.03,1),l=hypot(e,f)||1;line(g,x-f/l*2.6,y+e/l*2.6,x+f/l*2.6,y-e/l*2.6)}
    g.save();g.beginPath();g.moveTo(-12,0);g.bezierCurveTo(-19,-12,-12,-25,-3,-29);g.lineTo(9,-29);g.bezierCurveTo(13,-20,11,-8,12,0);g.closePath();g.clip();g.lineCap='round';for(const [x,y,e,f] of [[-9,-25,-1.5,-22.5],[-13,-19.500,-3,-17],[-15.500,-13.500,-4.500,-11.500],[-16,-7.500,-6,-6]]){g.beginPath();g.moveTo(x,y);g.quadraticCurveTo((x+e)/2,y-1,e,f);g.stroke()}g.restore()}
  g.fillStyle=c.chest;g.beginPath();g.moveTo(3,-26);g.bezierCurveTo(1,-14,5,-8,9.5,-9);g.bezierCurveTo(12,-16,11,-22,9,-27);g.closePath();g.fill();
  pen(g,c.dark,1);line(g,4,-7,4,0);g.fillStyle=c.fur;const tw=sin(t*.9)>.94?sin(t*34)*1.6:0;
  poly(g,-4.5,-38,-3.5+tw,-51,4,-43);g.fill();poly(g,15,-38,14.5,-51,6.5,-43);g.fill();g.fillStyle=c.ear;poly(g,-2.6,-41,-2.2+tw,-47.5,1.6,-43);g.fill();poly(g,13,-41,13,-47.500,9,-43);g.fill();
  g.fillStyle=c.fur;dot(g,5.4,-35.5,10.6,8.8);g.fill();
  /* and on the forehead and cheeks */
  if(c.tab){pen(g,c.tab,1.3);line(g,5.5,-43.6,5.5,-40.2);line(g,2.6,-43,3.1,-40.4);line(g,8.4,-43,7.9,-40.4);for(const q of [-1,1]){line(g,5.4+q*10,-36.400,5.4+q*7.3,-35.600);line(g,5.4+q*9.3,-33.200,5.4+q*7,-33)}}
  const blink=sin(t*.77+x)>.985||up?.12:1,lx=clamp((look[0]-x)*dir/50,-1,1)*1.2,ly=clamp((look[1]-y+36)/50,-1,1)*.9;
  for(const e of [1.2,9.8]){g.fillStyle=c.eye;dot(g,e,-36.500,2.7,2.7*blink);g.fill();if(blink>.5){g.fillStyle='#14122e';dot(g,e+lx,-36.5+ly,1.15,2);g.fill()}}
  g.fillStyle=c.nose;poly(g,4.4,-33.500,6.8,-33.5,5.6,-32);g.fill();pen(g,c.whisk,.7);for(const q of [-1,1]){line(g,5.6+q*4,-32.500,5.6+q*14,-34);line(g,5.6+q*4,-31.500,5.6+q*13.500,-30)}
  g.restore();
}
function dog(g,x,y,dir,c,p,run,t,wag,head=0,toy){
  g.save();g.translate(x,y);g.fillStyle='rgba(15,40,50,.13)';dot(g,2,0,24,3);g.fill();g.scale(dir,1);const b=run?abs(sin(p))*3.4:sin(t*2.6)*.5,tilt=run?sin(p*1)*.05:0;g.translate(0,-b);g.rotate(tilt);
  const leg=(lx,q,k)=>{const a=run?sin(q)*.85:0,n=run?max(0,cos(q))*.8:0,kx=lx+sin(a)*9,ky=-17+cos(a)*9;pen(g,k,5);line(g,lx,-18,kx,ky,kx+sin(a-n)*9,min(b-2.4,ky+cos(a-n)*9))};
  leg(-11,p+2.6,c.dark);leg(12,p+3.500,c.dark);
  const w=sin(t*(wag?17:5))*(wag?.5:.18);pen(g,c.fur,5);g.beginPath();g.moveTo(-15,-28);g.quadraticCurveTo(-24,-32,-26-w*10,-44+abs(w)*6);g.stroke();
  g.fillStyle=c.fur;g.beginPath();g.moveTo(-17,-22);g.bezierCurveTo(-19,-35,-6,-34,4,-34);g.bezierCurveTo(12,-34,16,-39,21,-41);g.lineTo(24,-27);g.bezierCurveTo(22,-14,8,-15,-4,-17);g.bezierCurveTo(-12,-15,-16,-14,-17,-22);g.fill();
  g.fillStyle=c.patch;g.beginPath();g.moveTo(-9,-33.600);g.bezierCurveTo(-3,-22,5,-24,7,-34);g.closePath();g.fill();
  leg(-13,p,c.fur);leg(14,p+.9,c.fur);
  g.save();g.translate(21,-39);g.rotate(head);pen(g,c.collar,3.6);line(g,-5,2,4,7);g.fillStyle='#f6c945';dot(g,1,9,2.5);g.fill();
  /* a toy sits between the jaws: under the snout, over the chin */
  if(toy){g.save();g.translate(6,-1);g.rotate(.42);g.fillStyle=c.dark;pill(g,-1,-1.6,13,4.6,2.3);g.fill();g.restore();g.save();g.translate(17.2,3.4);toy(g);g.restore();g.save();g.translate(6,-3);g.rotate(-.13);g.translate(-6,3)}
  g.fillStyle=c.fur;dot(g,4,-7,9,8.4);g.fill();pill(g,6,-7.5,14.500,toy?7.2:8.6,toy?3.6:4.3);g.fill();g.fillStyle='#22222f';dot(g,19.4,-5.6,2.2,1.9);g.fill();g.fillStyle='#22222f';dot(g,7,-9.4,1.4,sin(t*.8)>.98?.2:1.6);g.fill();
  if(toy)g.restore();else if(wag){g.fillStyle='#f2798a';pill(g,12,-.6,4,6.2,2);g.fill()}
  g.fillStyle=c.patch;g.save();g.translate(-1,-13);g.rotate(.18+w*.3+(run?sin(p*2)*.3:0));g.beginPath();g.moveTo(-3,0);g.bezierCurveTo(-11,3,-10,16,-4,17);g.bezierCurveTo(1,15,4,6,4,0);g.closePath();g.fill();g.restore();g.restore();g.restore();
}
/* little things that fly off and fade: sparks, leaves, notes, hearts */
function bits(){const L=[];return{L,add(x,y,vx,vy,o){L.push({x,y,vx,vy,a:1,t:0,...o})},step(dt){for(let i=L.length-1;i>=0;i--){const q=L[i];q.t+=dt;q.a=1-q.t/(q.life||1.2);q.vy+=(q.g??0)*dt;q.x+=q.vx*dt+(q.sway?sin(q.t*5+q.x)*q.sway*dt:0);q.y+=q.vy*dt;if(q.a<=0)L.splice(i,1)}},draw(g,f){for(const q of L){g.save();g.globalAlpha*=clamp(q.a*1.6);g.translate(q.x,q.y);f(g,q);g.restore()}}}}
const note=(g,k,c,s=1)=>{g.save();g.scale(s,s);g.fillStyle=c;pen(g,c,1.8);dot(g,0,0,5.2,3.9,-.4);g.fill();if(k===1){dot(g,14,-3,5.2,3.9,-.4);g.fill();line(g,4.6,-1,4.6,-21,18.600,-24,18.6,-4);g.lineWidth=3.6;line(g,4.8,-20,18.4,-23)}else{line(g,4.6,-1,4.6,-22);if(k===2){g.beginPath();g.moveTo(4.6,-22);g.bezierCurveTo(6,-15,13,-15,11,-7);g.stroke()}}g.restore()};
const heart=(g,c,s=1)=>{g.save();g.scale(s,s);g.fillStyle=c;g.beginPath();g.moveTo(0,4);g.bezierCurveTo(-9,-3,-5,-9,0,-4);g.bezierCurveTo(5,-9,9,-3,0,4);g.fill();g.restore()};
/* a frond: a stem that bends, with leaves down both sides */
function frond(g,x,y,len,a,c,bend,w=1){const tx=x+sin(a+bend)*len,ty=y-cos(a+bend)*len*.86,mx=x+sin(a*.35)*len*.55,my=y-len*.66;pen(g,c,1.7*w);g.beginPath();g.moveTo(x,y);g.quadraticCurveTo(mx,my,tx,ty);
  for(let i=2;i<11;i++){const u=i/11,v=1-u,X=v*v*x+2*v*u*mx+u*u*tx,Y=v*v*y+2*v*u*my+u*u*ty,ex=2*v*(mx-x)+2*u*(tx-mx),ey=2*v*(my-y)+2*u*(ty-my),l=hypot(ex,ey)||1,r=len*.2*sin(u*PI*.86+.36)*(1-u*.35);for(const q of [-1,1]){g.moveTo(X,Y);g.lineTo(X+(ex/l*.6-ey/l*q*.8)*r,Y+(ey/l*.6+ex/l*q*.8)*r)}}g.stroke()}
const puff=(g,x,y,r,c,c2)=>{g.fillStyle=c;for(const [a,b,k] of [[-.62,.18,.62],[.62,.2,.6],[0,-.2,.86]]){dot(g,x+a*r,y+b*r,k*r);g.fill()}if(c2){g.fillStyle=c2;dot(g,x-.24*r,y-.42*r,.42*r,.34*r);g.fill()}};
/* ---------- faces: people in the street are seen from the side, until they turn to look at you ---------- */
const look=v=>v>0?smooth(clamp((WV-v)*(calm.matches?60:2.3))*clamp(v*2.6)):0;
function fringe(g,o){g.fillStyle=o.hair;g.beginPath();g.moveTo(-7.2,1);g.bezierCurveTo(-9,-11.5,9,-11.5,7.2,1);g.bezierCurveTo(6.4,-3,4.4,-4.6,1.4,-4.8);g.bezierCurveTo(-2.6,-4.6,-5.8,-3.6,-7.2,1);g.fill()}
/* l: 0 from the side, 1 facing you. In between, the head narrows as it turns */
function head(g,o,x,y,rx,ry,l){
  g.save();g.translate(x,y);g.scale(1-.34*sin(l*PI),1);
  if(l<.5){g.fillStyle=o.skin;dot(g,0,0,rx,ry);g.fill();dot(g,rx-.3+(l?-l*4:0),1,1.35);g.fill();hair(g,o,0,0)}
  else{g.fillStyle=o.hair;if(o.cut==='bun'){dot(g,0,-10.5,4.4);g.fill()}
    if(o.cut==='bob'){g.beginPath();g.moveTo(-8.6,8);g.bezierCurveTo(-11,-12,11,-12,8.6,8);g.closePath();g.fill()}
    if(o.cut==='curl')for(let i=0;i<9;i++){const a=PI+.05+i*(PI-.1)/8;dot(g,cos(a)*7.4,-1+sin(a)*7.6,3.5);g.fill()}
    g.fillStyle=o.skin;dot(g,0,0,rx,ry);g.fill();fringe(g,o);
    if(o.cut==='hat'){g.fillStyle=o.hat;g.beginPath();g.moveTo(-7.8,-3.4);g.bezierCurveTo(-8.6,-14,8.6,-14,7.8,-3.4);g.closePath();g.fill();pill(g,-8.8,-5.6,17.6,3.6);g.fill()}
    const b=(l-.5)*2;g.fillStyle='#22222f';for(const q of [-1,1]){dot(g,q*2.6,.2,1.05,1.3*b);g.fill()}pen(g,'#22222f',.9);g.beginPath();g.arc(0,1.7,2.5,.45,PI-.45);g.stroke()}
  g.restore();
}
/* a butterfly up close, seen from above. f: how open the wings are, 0 to 1 */
function wings(g,x,y,a,s,c,f,body='#2a2440'){g.save();g.translate(x,y);g.rotate(a);g.scale(s,s);const k=.22+.78*f;
  for(const q of [-1,1]){g.save();g.scale(q*k,1);g.fillStyle=c[0];g.beginPath();g.moveTo(.6,-1);g.bezierCurveTo(3,-10,12,-12,12.4,-6);g.bezierCurveTo(12.6,-1,6,1.4,.6,1);g.fill();g.beginPath();g.moveTo(.6,.4);g.bezierCurveTo(7,0,10,4,7.6,8);g.bezierCurveTo(5.4,11,1.6,6,.6,2);g.fill();g.fillStyle=c[1];dot(g,8.2,-6,2.3,1.9,.5);g.fill();dot(g,5.4,4.6,1.7,1.9);g.fill();g.restore()}
  pen(g,body,1.7);line(g,0,-4,0,5);g.lineWidth=.8;g.beginPath();g.moveTo(0,-4);g.quadraticCurveTo(-1.6,-8,-3.4,-8.6);g.moveTo(0,-4);g.quadraticCurveTo(1.6,-8,3.4,-8.6);g.stroke();g.restore()}

/* ---------- the air round the heading: birds and butterflies in every color ---------- */
/* In screen pixels, over the whole top of the view. A: where they may fly (w, top, bottom), T: the
 * heading's own box, which they keep out of except to cross it. Few on a phone, many on a wide screen. */
function flock(){
  const BC=[['#e4694f','#ffe0c8','#b9452f'],['#2f7fe0','#e2f0ff','#1f57a8'],['#f2b632','#fff6d8','#c98a12'],['#12a08a','#dcf7ef','#0b7263'],['#8a63d2','#efe6ff','#6341a6'],['#e85f9a','#ffe3ef','#b63b74'],['#5cb84a','#ecf9dd','#3c8a2e'],['#f08a3c','#fff0dc','#c4621b']].map(([body,belly,wing])=>({body,belly,wing,beak:'#ffb01f',leg:'#7a5a44'})),
    FC=[['#ff7a59','#ffe08a'],['#3f8cff','#d9ecff'],['#ffc22e','#fff7d1'],['#e85f9a','#ffe0ee'],['#8f6be8','#f0e4ff'],['#19b39a','#d7fff4'],['#ff9f43','#fff1d6'],['#5ec24e','#f0ffd9'],['#ef5da8','#ffd23f'],['#4bb4e6','#fff6b8']];
  let B=[],F=[],key='',Z={w:0,top:0,bot:0},T=[0,0,0,0],W=[0,0,0,0],small=false;const fx=bits();
  const inside=(x,y,m,r=T)=>x>r[0]-m&&x<r[2]+m&&y>r[1]-m&&y<r[3]+m;
  /* somewhere to go next: beside the heading, or under it, never on the words */
  const spot=(i,n)=>{for(let k=0;k<12;k++){const a=rnd(i*7+k,n+1),b=rnd(i*5+k,n+2),x=small?mix(14,Z.w-14,a):Z.w*(i%2?mix(.56,.98,a):mix(.02,.44,a)),y=mix(Z.top,Z.bot,b);if(!inside(x,y,small?10:26)&&!inside(x,y,small?12:22,W))return[x,y]}return[small?Z.w-26:i%2?Z.w*.95:Z.w*.05,small?Z.bot-30:mix(Z.top,Z.bot,.5)]};
  const fit=(z,t,wd,sm)=>{Z=z;T=t;W=wd;small=sm;const nb=sm?1:2,nf=sm?3:z.w>1300?5:4,k=nb+'/'+nf+'/'+round(z.w/40)+'/'+round(z.bot/30);if(k===key)return;key=k;
    B=Array.from({length:nb},(_,i)=>{const l=T[0]-70,r=Z.w-T[2]-70,side=i%2,room=side?r:l,cross=sm||room<150,R=cross?0:mix(.34,.46,rnd(i,3))*room;
      return{i,c:BC[(i*3+1)%BC.length],cross,cx:cross?0:side?T[2]+50+room*mix(.44,.56,rnd(i,4)):20+room*mix(.44,.56,rnd(i,4)),cy:cross?(sm?mix(T[3],Z.bot,.42):i%2?mix(Z.top,Z.bot,.86):T[3]+8):mix(Z.top+14,Z.bot-10,(i+.5)/nb),R,ry:mix(10,26,rnd(i,5)),om:mix(58,86,rnd(i,6))/max(R,60),p:rnd(i,7)*TAU,s:sm?.95:mix(1.05,1.5,rnd(i,8)),dir:rnd(i,9)>.5?1:-1,u:rnd(i,2)*1.1-.1,wait:sm?3:0,up:0,dx:0,dy:0,x:-60,y:0}});
    F=Array.from({length:nf},(_,i)=>{const [x,y]=spot(i,1);return{i,x,y,tx:x,ty:y,vx:0,vy:0,n:1,wait:rnd(i,4)*3,c:FC[sm?[1,3,2][i]:(i*3)%FC.length],s:sm?mix(.8,1,rnd(i,5)):mix(.95,1.55,rnd(i,5)),up:0,a:0}})};
  return{fit,step(dt,t,p,dc){fx.step(dt);
      for(const b of B){b.dx=(b.dx-dc*.3)*exp(-dt*1.1);b.up=max(0,b.up-dt*.8);if(p.on){const ex=b.x-p.x,ey=b.y-p.y,d=hypot(ex,ey);if(d<56)b.dy+=(ey<0?-1:1)*150*dt}b.dy*=exp(-dt*1.4);
        const hop=sin(b.up*PI)*46;
        if(b.cross){if(b.wait>0){b.wait-=dt;b.x=-80;continue}b.u+=dt*(small?62:84)*(1+b.up)/(Z.w+140);if(b.u>1){b.u=0;b.dir*=-1;b.wait=small?6+rnd(t,3)*5:.5+rnd(t,3)*4;b.x=-80;continue}b.x=b.dir>0?-70+b.u*(Z.w+140):Z.w+70-b.u*(Z.w+140);b.x+=b.dx;b.y=b.cy+sin(b.u*9+b.p)*(small?6:15)+b.dy-hop}
        else{const q=t*b.om*(b.i%3?1:-1)+b.p;b.x=b.cx+cos(q)*b.R+b.dx;b.y=b.cy+sin(q*2+b.p)*b.ry+b.dy-hop;b.dir=-sin(q)*(b.i%3?1:-1)>0?1:-1;b.turn=clamp(abs(sin(q))*3.4,.25,1)}}
      for(const f of F){f.x-=dc*.3;f.up=max(0,f.up-dt);const far=hypot(f.tx-f.x,f.ty-f.y);if((f.wait-=dt)<0||f.x<-40||f.x>Z.w+40){[f.tx,f.ty]=spot(f.i,++f.n);f.wait=3+rnd(f.n,f.i)*5}
        let ax=(f.tx-f.x)*1.5-f.vx*1.7,ay=(f.ty-f.y)*1.5-f.vy*1.7;const m=hypot(ax,ay),lim=120;if(m>lim){ax*=lim/m;ay*=lim/m}
        ax+=sin(t*2.3+f.i*2)*70;ay+=cos(t*3.1+f.i)*90;
        for(const r of [T,W])if(inside(f.x,f.y,8,r))ay+=(f.y<(r[1]+r[3])/2?-1:1)*240;
        if(p.on){const ex=f.x-p.x,ey=f.y-p.y,d=hypot(ex,ey);if(d<62){ax+=ex/(d||1)*620*(1-d/62);ay+=ey/(d||1)*620*(1-d/62)}}
        f.vx+=ax*dt;f.vy+=ay*dt;const v=hypot(f.vx,f.vy);if(v>190){f.vx*=190/v;f.vy*=190/v}f.x+=f.vx*dt;f.y=max(8,f.y+f.vy*dt);f.a+=(clamp(f.vx/90,-.9,.9)-f.a)*near(dt,4)}},
    hit(x,y){const R=small?26:24;for(const f of F)if(hypot(x-f.x,y-f.y)<R)return{tap(){f.up=1;f.vy-=230;f.vx+=x<f.x?90:-90;f.wait=2;for(let i=0;i<9;i++)fx.add(f.x,f.y,cos(i*.7)*46,sin(i*.7)*46-14,{g:34,life:1.1,c:f.c[i%2],r:2.3-i*.12})}};
      for(const b of B)if(hypot(x-b.x,y-b.y+8)<R+4)return{tap(){b.up=1;for(let i=0;i<6;i++)fx.add(b.x,b.y-6,(rnd(i,x)-.5)*70,-8-rnd(i,y)*24,{g:40,life:1.5,sway:30,c:i%2?b.c.body:b.c.wing,r:0})}};return null},
    draw(g,t){fx.draw(g,(g,q)=>{g.fillStyle=q.c;if(q.r)dot(g,0,0,q.r);else{g.rotate(q.t*4+q.x);dot(g,0,0,4.6,1.5)}g.fill()});
      for(const f of F)wings(g,f.x,f.y,f.a,f.s,f.c,abs(sin(t*(f.up>0?15:7.5)+f.i*1.7)));
      for(const b of B){if(b.x<-70||b.x>Z.w+70)continue;g.save();g.translate(b.x,b.y);g.scale((b.turn??1)*b.s,b.s);g.rotate(b.dir*-sin(b.up*PI)*.5);bird(g,0,0,b.dir,b.c,sin(t*.9+b.i*2)>.72&&!b.up?.55:1,t*.42+b.i);g.restore()}},
    count:()=>[B.length,F.length],list:()=>[...B,...F]};
}

/* ---------- waving: tap anyone on the street ---------- */
/* v counts down from WV while somebody waves: they stop, turn to face you, and as they come round
 * the arm that was behind them swings out ahead of them and up */
const WV=3.2, raise=v=>v>0?smooth(clamp((v-.22)*2.8)*clamp((WV-(calm.matches?0:.28)-v)*(calm.matches?40:2.3))):0;
/* a longer moment, in and out: v counts down from full. With reduced motion it holds its middle */
const moment=(v,full,a=2.4,b=2)=>v>0?smooth(clamp((full-v)*a)*clamp(v*b)):0, begin=full=>calm.matches?full*.5:full;
/* the arm that waves. r: elbow and hand at rest. It swings round in an arc, so it never cuts across the body */
function wave(g,sx,sy,r,v,c,skin,wd=5.6,k=1){const e=raise(v),a=atan2(r[0]-sx,r[1]-sy),f=atan2(r[2]-r[0],r[3]-r[1]),l=hypot(r[0]-sx,r[1]-sy),n=hypot(r[2]-r[0],r[3]-r[1]),
    A=mix(a,1.68,e),F=mix(f,2.86+sin(v*11)*.34*smooth(e*2-1),smooth(e*1.15)),ex=sx+sin(A)*mix(l,13*k,e),ey=sy+cos(A)*mix(l,13*k,e),x=ex+sin(F)*mix(n,14.5*k,e),y=ey+cos(F)*mix(n,14.5*k,e);
  pen(g,c,wd);line(g,sx,sy,ex,ey,x,y);g.fillStyle=skin;dot(g,x+sin(F)*2*e,y+cos(F)*2*e,2.8+.5*e);g.fill()}
/* an arm that holds or rests on something */
function rests(g,sx,sy,ex,ey,x,y,c,skin,wd=5.4){pen(g,c,wd);g.beginPath();g.moveTo(sx,sy);g.quadraticCurveTo(ex,ey,x,y);g.stroke();g.fillStyle=skin;dot(g,x,y,2.8);g.fill();return[x,y]}

/* passers-by come last: a still or a simple street (steps 1 and 2 of lighter.js) has only each shop's own people.
 * `a` is how far they have faded in */
const BUSY={a:0,on:()=>calm.matches||motion.level>2,step(dt){this.a=this.on()?min(1,this.a+dt*1.4):max(0,this.a-dt*4)}};
/* the still street of the first step. on: it is being painted as one still picture, so whatever flies, hops or runs is put
 * down first. a: how far the things that belong in the air have come in, once the street moves */
const STILL={on:false,a:0,step(dt){this.on=false;this.a=calm.matches||motion.level>1?min(1,this.a+dt*1.2):max(0,this.a-dt*4)}};
/* people come and go. On a phone only a couple at once; a wide street is a good deal livelier */
function crew(cast,door,most=2,many=3,more=[]){
  const L=[];let wait=2.6,n=0,full=0,T=0;
  const add=(kind,half,at,who)=>{if(!BUSY.on())return;const pool=full?cast.concat(more):cast,o=who||pool[n%pool.length],side=rnd(n,7)>.5?1:-1,x=at??(kind==='out'?door:side*half),to=kind==='in'?door:kind==='out'?side*half:-side*half;n++;L.push({o,x,to,p:n,dir:sign(to-x)||1,a:kind==='out'?0:1,kind,v:32+rnd(n,9)*15,y:kind==='pass'?6+rnd(n,4)*5:2+n%2*2,w:0,m:1,met:0})};
  return{L,open:0,add,call(half){if(L.length<(half>345?many:most))add('in',half);wait=5},
    step(dt,half){if(!BUSY.on()){if(!BUSY.a)L.length=full=0;this.open+=((this.hold?1:0)-this.open)*near(dt,7);return}T+=dt;const big=half>375,M=big?many:most;let want=0;
      if(big&&!full){full=1;add('pass',half,.62*half)}if(!big)full=0;
      if(L.length<M&&(wait-=dt)<=0){wait=(big?4:5)+rnd(n,3)*5;add((big?['in','pass','out','pass']:['in','out','pass'])[n%(big?4:3)],half)}
      for(let i=L.length-1;i>=0;i--){const q=L[i],by=abs(q.x-door);if(q.kind!=='pass'&&by<30)want=1;
        q.m+=((q.w>0?0:1)-q.m)*near(dt,10);if(q.w>0){q.w-=dt;continue}
        if(q.kind==='out'&&q.a<1){q.a=min(1,q.a+dt*2.5);if(this.open<.6)continue}
        if(big&&!q.met&&by>190)for(const z of L)if(z!==q&&!z.met&&z.dir===-q.dir&&abs(z.x-q.x)<46&&(z.x-q.x)*q.dir>0&&z.a>.9&&rnd(q.p|0,2)>.3){q.met=z.met=1;q.w=z.w=z.w>0?z.w:WV}
        if((q.to-q.x)*q.dir>0){q.x+=q.dir*q.v*dt;q.p+=q.v*dt*.118}else if(q.kind==='in'){q.a-=dt*2.8;if(q.a<=0)L.splice(i,1)}else L.splice(i,1)}
      this.open+=(max(want,this.hold?1:0)-this.open)*near(dt,7)},
    hit(x,y){let b=null;for(const q of L)if(abs(x-q.x)<17&&y>-92+q.y&&y<q.y+8&&q.a>.4)b=q;return b&&{tap(){b.w=b.w>0?b.w:WV;b.met=1}}},
    draw(g,front){if(!BUSY.a)return;for(const q of L)if(front===(q.kind==='pass')){
      if(q.o.pet){const s=.74,X=q.x+q.dir*44;g.save();g.globalAlpha*=q.a*BUSY.a;g.translate(X,q.y);g.scale(s,s);dog(g,0,0,q.dir,q.o.pet,q.p*1.5,q.m>.5?1:0,T,q.w>0);g.restore()}
      person(g,q.x,q.o,q.p,q.dir,q.a*BUSY.a,q.m,q.y,q.w);if(q.o.pet){const T=look(q.w),u=q.x+q.dir*mix(8,-10.5,T),X=q.x+q.dir*44;g.save();g.globalAlpha*=q.a*BUSY.a;pen(g,q.o.lead||'#ff8a5c',1.2);g.beginPath();g.moveTo(u,q.y-mix(38,34,T));g.quadraticCurveTo(q.x+q.dir*mix(24,16,T),q.y-12,X+q.dir*17*.74,q.y-34*.74);g.stroke();g.restore()}}}};
}

/* ---------- trees: every one leans when you brush past it, and shakes off leaves when tapped ---------- */
/* plan(half) lists them: k round, cyp or bush; layer 0 stands behind the building, 1 in front */
function grove(E,plan,cols){
  const fx=bits();let L=[],H=0;
  const fit=()=>{if(H===E.half)return;H=E.half;L=plan(H).map((q,i)=>({k:'round',y:0,s:1,h:120,r:22,i,b:0,v:0,z:0,near:0,layer:0,...q}))};
  const crown=q=>q.k==='cyp'?[q.x,q.y-q.h*.52,15,q.h*.5]:q.k==='bush'?[q.x,q.y,q.r*1.3,q.r]:[q.x+3*q.s,q.y-92*q.s,40*q.s,40*q.s];
  const shed=(q,n,x)=>{const [cx,cy,rx,ry]=crown(q),c=cols();for(let i=0;i<n;i++)fx.add(cx+(rnd(i,x+1)-.5)*rx*1.5,cy+(rnd(i,x+2)-.3)*ry*.9,(rnd(i,x+3)-.5)*60,-12-rnd(i,x+4)*34,{g:46,life:1.7+rnd(i,x)*.9,sway:44,c:i%2?c.leaf:c.leaf2,s:q.k==='round'?4.4:3.4})};
  return{step(dt,c){fit();fx.step(dt);for(const q of L){const [cx,cy,rx,ry]=crown(q),in_=c.on&&((c.x-cx)/(rx+6))**2+((c.y-cy)/(ry+6))**2<1;
      if(in_)q.v+=clamp(c.vx,-500,500)*dt*.022;if(in_&&!q.near&&abs(c.vx)>60)shed(q,2,floor(c.x));q.near=in_;
      q.v+=(-q.b*52-q.v*2.6)*dt;q.b=clamp(q.b+q.v*dt,-.42,.42);q.z=max(0,q.z-dt*1.3)}},
    hit(x,y){fit();for(let i=L.length-1;i>=0;i--){const q=L[i],[cx,cy,rx,ry]=crown(q);if(((x-cx)/(rx+5))**2+((y-cy)/(ry+5))**2<1||q.k==='round'&&abs(x-q.x)<9&&y<0&&y>-70*q.s)return{tap(){q.v+=(x<cx?1:-1)*2.3;q.z=1;shed(q,q.k==='round'?11:7,floor(x))}}}return null},
    draw(g,t,layer){fit();const c=cols();for(const q of L){if(q.layer!==layer)continue;const a=q.b+sin(t*.75+q.x*.02)*.022,j=sin(t*31+q.i)*q.z*q.z*2.2,l=q.leaf?c[q.leaf]:c.leaf,l2=q.leaf2?c[q.leaf2]:c.leaf2;
      if(q.k==='cyp'){const h=q.h,m=a*h*.95+j;g.fillStyle=css(l,c.cyp??1);g.beginPath();g.moveTo(q.x,q.y-8);g.bezierCurveTo(q.x-17,q.y-30,q.x-12+m*.6,q.y-h+24,q.x+m,q.y-h);g.bezierCurveTo(q.x+12+m*.6,q.y-h+24,q.x+17,q.y-30,q.x,q.y-8);g.fill()}
      else if(q.k==='bush')puff(g,q.x+a*30+j,q.y,q.r,css(l),css(l2));
      else{const s=q.s,m=a*95*s+j;pen(g,css(c.trunk),(c.tw||6)*s);g.beginPath();g.moveTo(q.x,q.y-2);g.quadraticCurveTo(q.x,q.y-40*s,q.x+m*.8,q.y-82*s);g.stroke();line(g,q.x+m*.25,q.y-50*s,q.x+13*s+m*.6,q.y-68*s);puff(g,q.x+m,q.y-98*s,30*s,css(l),css(l2));puff(g,q.x+24*s+m*1.15,q.y-80*s,15*s,css(l2));}}
      if(layer)fx.draw(g,(g,q)=>{g.rotate(q.t*3.4+q.x*.1);g.fillStyle=css(q.c);dot(g,0,0,q.s,q.s*.5);g.fill()})}};
}

/* ---------- the rest is for wide screens: a town, a sky, someone on a bike ---------- */
const wideOn=E=>E.half>345;
/* houses in the distance. Tap a window: the light changes, and somebody waves */
function town(E,plan,cols){
  let H=0,B=[],n=0;const fit=()=>{if(H===E.half)return;H=E.half;B=plan(H).map(([x,h,w,r=0],i)=>{const W=[],c=w>76?3:2,m=max(1,floor((h-26)/40));for(let a=0;a<c;a++)for(let b=0;b<m;b++)if(rnd(a+b*3,x+7)>.16)W.push({x:x+w*(a+.5)/c-8,y:-h+16+b*38,on:rnd(a+b*5,x)>.45?1:0,l:0,w:0,p:i+a+b});return{x,h,w,r,W}})};
  const all=()=>B.flatMap(b=>b.W);
  return{step(dt,t){fit();const A=all();if(A.length&&floor(t*.6)!==floor((t-dt)*.6)){const q=A[floor(rnd(floor(t*.6),5)*A.length)];q.on^=1;if(q.on&&rnd(++n,8)>.6)q.w=q.w>0?q.w:WV}for(const q of A){q.l+=(q.on-q.l)*near(dt,6);if(q.w>0)q.w-=dt}},
    hit(x,y){for(const q of all())if(x>q.x-6&&x<q.x+22&&y>q.y-6&&y<q.y+30)return{tap(){q.on=1;q.w=q.w>0?q.w:WV;q.l=1}};return null},
    draw(g){fit();const c=cols();for(const b of B){const {x,h,w}=b;g.fillStyle=css(c.wall);g.beginPath();g.moveTo(x,0);g.lineTo(x,-h);if(b.r===0)g.quadraticCurveTo(x+w/2,-h-44,x+w,-h);else if(b.r===1){g.lineTo(x-4,-h);g.lineTo(x+w/2,-h-30);g.lineTo(x+w+4,-h);g.lineTo(x+w,-h)}else{g.lineTo(x-3,-h);g.lineTo(x-3,-h-7);g.lineTo(x+w+3,-h-7);g.lineTo(x+w+3,-h)}g.lineTo(x+w,-h);g.lineTo(x+w,0);g.fill();
      for(const q of b.W){g.fillStyle=css(lerpc(col(c.off),col(c.lit),q.l));pill(g,q.x,q.y,16,24,c.r??8);g.fill();if(q.w>0){const e=raise(q.w);g.save();g.clip();g.globalAlpha*=clamp(q.w*4);g.fillStyle=css(c.who);dot(g,q.x+7,q.y+15+(1-e)*8,4.2,4.6);g.fill();pill(g,q.x+1,q.y+19+(1-e)*8,12,9,4);g.fill();pen(g,css(c.who),2.4);line(g,q.x+11,q.y+22+(1-e)*8,q.x+13.5+sin(q.w*11)*1.6,q.y+11+(1-e)*10);g.restore()}}}}};
}
/* clouds that drift and give way, and now and then a few birds a long way off */
function sky(E,k=0){
  const C=[-520,190,600].map((x,i)=>({x:x+(rnd(i,k+3)-.5)*160,y:-212-rnd(i,k+6)*100,s:.55+rnd(i,k+8)*.75,v:4+rnd(i,k+9)*6,o:0})),f={on:0,x:0,y:-236,wait:22+k*3,dir:1,s:0};
  return{step(dt){if(!wideOn(E))return;const c=E.c,h=E.half+110;for(const q of C){q.x+=(q.v+q.o)*dt;if(c.on&&hypot((c.x-q.x)*.6,c.y-q.y)<34*q.s)q.o+=clamp(c.vx,-400,400)*dt*2.2;q.o*=exp(-dt*.9);if(q.x>h)q.x=-h;if(q.x<-h)q.x=h}
      f.s=max(0,f.s-dt*.4);if(STILL.on)f.on=0;if(f.on){f.x+=f.dir*(38+f.s*70)*dt;if(f.x*f.dir>h){f.on=0;f.wait=34+rnd(f.x,2)*20}}else if(STILL.a>.5&&(f.wait-=dt)<0){f.on=1;f.dir=rnd(f.wait*99,3)>.5?1:-1;f.x=-f.dir*h;f.y=-216-rnd(f.wait*99,5)*50}},
    hit(x,y){if(!wideOn(E))return null;if(f.on&&hypot(x-f.x,(y-f.y)*1.4)<54)return{tap(){f.s=1}};for(const q of C)if(((x-q.x)/(44*q.s))**2+((y-q.y)/(20*q.s))**2<1)return{tap(){q.o+=x<q.x?130:-130}};return null},
    draw(g,t){if(!wideOn(E))return;g.fillStyle=css('#ffffff',E.dark?.07:.62);for(const q of C){const s=q.s;g.beginPath();for(const [a,b,r] of [[-26,3,13],[-8,-5,18],[13,-1,15],[30,4,10]]){g.moveTo(q.x+(a+r)*s,q.y+b*s);g.arc(q.x+a*s,q.y+b*s,r*s,0,TAU)}g.rect(q.x-30*s,q.y+2*s,62*s,12*s);g.fill('nonzero')}
      if(f.on){pen(g,css(E.P.ink,.62),1.7);for(let i=0;i<7;i++){const r=i-3,x=f.x-f.dir*abs(r)*13+r*2+f.s*sin(i*9)*46,y=f.y+r*8+f.s*cos(i*7)*34,w=sin(t*(7+f.s*8)+i*1.3)*3.6;g.beginPath();g.moveTo(x-7,y-w);g.quadraticCurveTo(x-2,y-2,x,y+1);g.quadraticCurveTo(x+2,y-2,x+7,y-w);g.stroke()}}}};
}
/* someone rides by. k: what they carry */
function bike(g,x,y,dir,p,o,v=0){
  g.save();g.translate(x,y);g.fillStyle='rgba(15,18,50,.12)';dot(g,0,0,32,3);g.fill();g.scale(dir,1);
  for(const wx of [-21,21]){pen(g,o.tyre||'#23243a',2.4);dot(g,wx,-13,12);g.stroke();pen(g,'rgba(120,120,140,.7)',.8);for(let i=0;i<4;i++){const a=p*.9+i*PI/4;line(g,wx+cos(a)*11,-13+sin(a)*11,wx-cos(a)*11,-13-sin(a)*11)}}
  const leg=(a,c)=>{const hx=-7,hy=-43,fx=-3+cos(a)*6,fy=-15+sin(a)*6,dx=fx-hx,dy=fy-hy,d=hypot(dx,dy),h=Math.sqrt(max(0,289-d*d/4)),kx=(hx+fx)/2+dy/d*h,ky=(hy+fy)/2-dx/d*h;pen(g,c,6);line(g,hx,hy,kx,ky,fx,fy);pen(g,'#23243a',4.4);line(g,fx-1,fy,fx+5,fy)};
  leg(p+PI,tone(o.leg,'#10122e',.24));pen(g,o.bike,3);line(g,-21,-13,-3,-15,13,-35,-9,-35,-3,-15);line(g,-10,-38,-21,-13);line(g,21,-13,12,-41);pen(g,'#23243a',2.4);line(g,9,-44,17,-42);g.fillStyle='#23243a';pill(g,-15,-41,13,3.4);g.fill();leg(p,o.leg);
  if(o.k==='box'){g.fillStyle=o.load;pill(g,-33,-58,22,20,2.5);g.fill();g.fillStyle='rgba(255,255,255,.85)';dot(g,-22,-48,5);g.fill();pen(g,'#23243a',2);line(g,-26,-38,-14,-37)}
  if(o.k==='pup'){g.save();g.translate(22,-52);g.fillStyle='#e9cfae';dot(g,0,-7,6.4,6);g.fill();pill(g,2,-8,9,5.4,2.7);g.fill();g.fillStyle='#22222f';dot(g,10,-6.6,1.4);g.fill();dot(g,2.4,-9,1);g.fill();g.fillStyle='#8a5a3c';dot(g,-4,-6,2.6,5,.3+sin(p)*.1);g.fill();g.restore();g.fillStyle=o.load;poly(g,14,-52,31,-52,28,-39,17,-39);g.fill()}
  const T=look(v),R=7*sin(T*PI/2),dk=tone(o.top,'#10122e',.16),far=()=>wave(g,3+R,-63,[8+R*.5,-53,14,-44],v,dk,o.skin,5.4);if(T<.55&&v>0)far();pen(g,o.top,13);line(g,-6,-46,2,-62);if(T>0){pen(g,o.top,9);line(g,3-R,-62.500,3+R,-62.500)}if(T>=.55)far();rests(g,3-R,-63,mix(6,-3,T),-50,13,-44,dk,o.skin);
  pen(g,o.skin,4.4);line(g,3,-66,4.4,-70);head(g,o,mix(5,4,T),-76,6.6,7.2,T);g.fillStyle=o.bike;g.beginPath();g.moveTo(-3,-78);g.bezierCurveTo(-3,-90,12,-90,12.5,-79);g.closePath();g.fill();
  g.restore();
}
function rider(E,o,k=0){const r={on:0,x:0,dir:1,p:0,w:0,sp:98,wait:18+k*4,ding:0};
  return{step(dt){if(!wideOn(E)||!BUSY.on()){r.on=0;return}const h=E.half+60;r.ding=max(0,r.ding-dt*1.6);if(r.w>0)r.w-=dt;if(r.on){r.sp+=((r.w>0?0:98)-r.sp)*near(dt,r.w>0?5:2.4);const v=r.sp;r.x+=r.dir*v*dt;r.p+=v*dt*.085;if(r.x*r.dir>h){r.on=0;r.wait=26+rnd(r.p,3)*16}}else if((r.wait-=dt)<0){r.on=1;r.dir=rnd(r.p+k,5)>.5?1:-1;r.x=-r.dir*h}},
    hit(x,y){return r.on&&abs(x-r.x)<34&&y>-88&&y<16?{tap(){r.w=r.w>0?r.w:WV;r.ding=1}}:null},
    draw(g){if(!r.on)return;bike(g,r.x,15,r.dir,r.p,o,r.w);if(r.ding>0){pen(g,css(E.P.ink,r.ding),1.6);for(let i=-1;i<2;i++){const a=-1.2+i*.5,q=9+(1-r.ding)*8;line(g,r.x+r.dir*(15+cos(a)*q),-30+sin(a)*q,r.x+r.dir*(15+cos(a)*(q+5)),-30+sin(a)*(q+5))}}}};
}
/* somebody sitting down: on a bench or a chair. hand: [elbow x, y, hand x, y] */
function sitter(g,x,o,dir,t,v,seat,hand=[8,-36,13,-29],lean=0){
  g.save();g.translate(x,0);g.scale(dir,1);if(seat){pen(g,seat,2.4);line(g,-11,-50,-10,0);line(g,-10,-24,8,-24,9,0)}pen(g,o.leg,6.4);line(g,-3,-27,13,-26,13,-3);pen(g,o.shoe||'#23243a',4.6);line(g,13,-2.6-max(0,sin(t*3+x))*(o.tap||0),18,-2.6-max(0,sin(t*3+x))*(o.tap||0)*2);
  g.translate(0,-24);g.rotate(lean);g.translate(0,24);const b=sin(t*1.3+x)*.7,hd=(o.nod||0)*sin(t*1.8+x)*1.4,T=look(v),R=7.4*sin(T*PI/2),dk=tone(o.top,'#10122e',.14),far=()=>wave(g,R,-49+b,[4+R,-38,11+R*.4,-28],v,dk,o.skin,5.2,.95);if(T<.55&&v>0)far();g.fillStyle=o.top;g.beginPath();g.moveTo(-8,-24);g.bezierCurveTo(-10,-40,mix(-8,-11.5,T),-53,-1,-54+b);g.bezierCurveTo(mix(7,11.5,T),-53,mix(8,9,T),-38,mix(6,7,T),-24);g.fill();pen(g,o.skin,4.4);line(g,.5,-54+b,1.5,-58+b);head(g,o,mix(2.4,.6,T)+hd,-63+b,6.4,7,T);if(T>=.55)far();
  if(o.book){g.fillStyle=o.book;poly(g,9,-37,20,-41,20,-32,9,-28);g.fill()}
  const H=rests(g,-R,-49+b,hand[0]-R*.9,hand[1],hand[2]-R*1.7,hand[3],dk,o.skin,5.2);g.restore();return[x+H[0]*dir,H[1]]}

/* a child with a kite on a silk string: take hold of the kite and fly it */
/* a balloon over the clinic. Pull it along, or tap it for a burst of flame */
function balloon(E,x0){const b={x:x0,y:-222,vx:0,vy:0,held:0,f:0,w:0};
  return{step(dt,t){b.f=max(0,b.f-dt);if(b.w>0)b.w-=dt;if(b.held)return;const h=E.half+70,ty=-222+sin(t*.4)*12;b.vx+=((b.away||0)+7-b.vx)*near(dt,.8);b.vy+=((ty-b.y)*.8-b.vy*1.1)*dt;b.x+=b.vx*dt;b.y+=b.vy*dt;if(b.x>h)b.x=-h},
    hit(x,y){return STILL.a>.5&&hypot(x-b.x,(y-b.y)*.8)<34?{grab(){b.held=1},move(X,Y){b.vx=clamp((X-b.x)*6,-160,160);b.vy=clamp((Y-b.y)*6,-90,90);b.x=X;b.y=clamp(Y,-300,-120)},drop(){b.held=0},tap(){b.f=1;b.w=b.w>0?b.w:WV;b.vy-=26}}:null},
    draw(g,t){if(STILL.a<.01)return;g.save();g.globalAlpha*=STILL.a;g.translate(b.x,b.y);g.rotate(clamp(b.vx/500,-.25,.25)+sin(t*.8)*.02);pen(g,css(E.P.ink,.6),.9);for(const q of [-1,1]){line(g,q*11,19,q*6,37)}line(g,0,24,0,37);if(b.f>0){glow(g,0,24,26,'#ffb03c',.8*b.f);g.fillStyle='#ff8a2b';g.beginPath();g.moveTo(-3,34);g.quadraticCurveTo(-4,24,0,18);g.quadraticCurveTo(4,24,3,34);g.fill()}
      for(const [w,c] of [[1,'#ff9f6e'],[.66,'#fff6e8'],[.3,'#ff9f6e']]){g.fillStyle=css(c,1);g.beginPath();g.moveTo(-10*w,23);g.bezierCurveTo(-34*w,4,-32*w,-30,0,-31);g.bezierCurveTo(32*w,-30,34*w,4,10*w,23);g.closePath();g.fill()}
      g.fillStyle='#0e8a85';dot(g,0,-5,5,4);g.fill();for(const [x,y] of [[-5.5,-10],[-2,-13],[2,-13],[5.5,-10]]){dot(g,x,y,1.9,2.4);g.fill()}
      g.fillStyle='#2a1c18';dot(g,-2,35-raise(b.w)*2,3.2);g.fill();if(b.w>0){pen(g,'#8a5a3c',1.8);line(g,0,38,4+sin(b.w*11)*1.6,mix(38,28,raise(b.w)))}g.fillStyle='#a8764a';pill(g,-8,37,16,10,2.5);g.fill();g.restore()}};
}
/* rabbits in the grass */
function rabbits(E,plan){let H=0,L=[];const fx=bits();const fit=()=>{if(H!==E.half){H=E.half;L=plan(H).map(([x,c],i)=>({x,o:x,c,d:i%2?1:-1,u:1,a:0,z:0,h:9,wait:1+i*1.7}))}};
  return{step(dt,t){fit();fx.step(dt);for(const q of L){if(STILL.on&&q.u<1){q.u=1;q.x=q.z}if(q.u<1){q.u=min(1,q.u+dt*(q.h>12?1.7:2.7));q.x=mix(q.a,q.z,q.u)}else{const c=E.c,scare=c.on&&hypot(c.x-q.x,c.y+12)<30&&hypot(c.vx,c.vy)>140;if((q.wait-=dt)<0||scare){q.a=q.x;q.d=scare?sign(q.x-c.x)||1:abs(q.x-q.o)>44?sign(q.o-q.x):rnd(q.x,3)>.5?1:-1;q.z=q.x+q.d*(scare?40:20);q.u=0;q.h=scare?18:9;q.wait=rnd(q.x+t,2)>.45?.12:1.6+rnd(q.x,5)*3}}}},
    hit(x,y){fit();for(const q of L)if(hypot(x-q.x,y+13)<20)return{tap(){q.a=q.z=q.x;q.u=0;q.h=30;fx.add(q.x,-34,2,-26,{life:1.3})}};return null},
    draw(g,t){fit();for(const q of L){const h=sin(q.u*PI)*q.h*(q.u<1?1:0),e=q.u<1?-.5:sin(t*.8+q.o)>.9?sin(t*22)*.12:0;g.save();g.translate(q.x,4-h);g.scale(q.d,1);g.fillStyle='rgba(15,40,50,.12)';dot(g,0,h,13,2);g.fill();g.rotate(q.u<1?-.16*cos(q.u*PI):0);g.fillStyle=q.c;dot(g,-3,-9,11.5,8.6);g.fill();dot(g,8,-15,6.4,5.8);g.fill();for(const a of [-.35,.02]){g.save();g.translate(6,-19);g.rotate(a+e);pill(g,-2.1,-15,4.2,17,2.1);g.fill();g.restore()}pill(g,-9,-3.4,12,3.6,1.8);g.fill();g.fillStyle='#ffffff';dot(g,-14,-9,3.4);g.fill();g.fillStyle='#22222f';dot(g,10,-16,1.2);g.fill();g.fillStyle='#ff9d8a';dot(g,14,-14,1);g.fill();g.restore()}
      fx.draw(g,g=>heart(g,css('#ff8a5c'),.9))}};
}
/* a small pond with ducks on it */
function pond(E,X,R=72){const D=[0,1,2].map(i=>({a:i*2.1,dive:0,x:X,d:1})),rings=[];
  return{step(dt,t){for(const q of rings)q.t+=dt;while(rings[0]?.t>1.4)rings.shift();D.forEach((q,i)=>{const n=X+sin(t*(.16+i*.05)+q.a)*(R-22-i*8);q.d=n<q.x-.001?-1:n>q.x+.001?1:q.d;q.x=n;q.dive=max(0,q.dive-dt)})},
    hit(x,y){for(const q of D)if(hypot(x-q.x,y+4)<17)return{tap(){q.dive=1.5;rings.push({x:q.x,t:0})}};return abs(x-X)<R&&y>-4&&y<18?{tap(){rings.push({x,t:0})}}:null},
    draw(g,t){g.fillStyle=css(E.dark?'#1b5a66':'#8fd3e0');dot(g,X,8,R,8);g.fill();g.fillStyle=css('#ffffff',E.dark?.08:.35);dot(g,X-R*.2,6,R*.6,3.4);g.fill();g.save();dot(g,X,8,R,8);g.clip();pen(g,css('#ffffff',.7),1.1);for(const q of rings)for(const k of [0,.3]){const u=(q.t-k)/1.1;if(u>0&&u<1){g.globalAlpha=1-u;dot(g,q.x,8,6+u*32,1+u*5);g.stroke()}}g.restore();
      D.forEach((q,i)=>{const v=q.dive>0?sin(clamp((1.5-q.dive)/1.5)*PI):0;g.save();g.beginPath();g.rect(X-R,-40,R*2,47);g.clip();g.translate(q.x,6+sin(t*2+i)*.6+v*3);g.scale(q.d*.92,.92);g.rotate(v*1.35);g.fillStyle=['#ffffff','#f3c14b','#ffffff'][i];g.beginPath();g.moveTo(-13,-8);g.quadraticCurveTo(-7,-6,-2,-9);g.bezierCurveTo(6,-12,12,-6,8,0);g.lineTo(-8,0);g.quadraticCurveTo(-13,-2,-13,-8);g.fill();dot(g,7,-14,4.8);g.fill();pen(g,g.fillStyle,5);line(g,6,-6,7,-12);g.fillStyle='#ff9a3c';poly(g,11,-15,17,-13,11,-11.6);g.fill();g.fillStyle='#22222f';dot(g,8.4,-15,1);g.fill();g.restore()})}};
}

/* ---------- the sun and the moon: each has somebody living in it ---------- */
/* Drawn in screen pixels at x, y with radius r. By day a face turns round from the far side of the
 * sun, waves and turns away again. By night a man climbs up from behind the crescent, swings his legs
 * over it, sits down and waves, then climbs back the way he came. */
function orb(){
  const O={x:0,y:0,r:30,dark:false,v:0,sw:0,t:0},FS=5.4,FM=8.2,full=()=>O.dark?FM:FS;
  O.full=full;
  O.step=(dt,t)=>{O.t=t;if(O.v>0)O.v=max(0,O.v-dt);O.sw+=((O.v>.7&&O.v<full()-.5?1:0)-O.sw)*near(dt,3)};
  O.set=(x,y,r,dark)=>{if(dark!==O.dark)O.v=0;O.x=x;O.y=y;O.r=r;O.dark=dark};
  O.hit=(x,y)=>hypot(x-O.x,y-O.y)<max(26,O.r*(O.dark?1.15:1.25))?{tap(){if(calm.matches)O.v=O.v>0?0:full()*.45;else if(!(O.v>0))O.v=full()}}:null;
  O.draw=(g,c)=>{const {x,y,r,v,t}=O;(O.dark?moon:sun)(g,x,y,r,c,v,t)};
  const part=(u,a,b)=>smooth((u-a)/(b-a));

  /* ----- by night ----- */
  const D=.36,Q=.9,HA=Math.acos((D*D+1-Q*Q)/(2*D)),OP=-.66,ix=D*cos(OP),iy=D*sin(OP),rim=x=>iy+Math.sqrt(max(0,Q*Q-(x-ix)**2));
  function moon(g,x,y,r,c,v,t){
    /* u: how far he has climbed, 0 behind the moon, 1 sitting. It runs back, a little faster, when he goes */
    const e=FM-v,u=v>0?min(e/3.4,v/2):0,here=v>0?smooth(e/.7)*smooth(v/.7):0,a=.5+.5*sin(t*1.15),big=1+.36*here;
    glow(g,x,y,r*(3.3+a*.35),c,.13+a*.07);glow(g,x,y,r*1.7,c,.05+a*.07);
    g.save();g.translate(x-r*.1*here,y+r*.1*here);g.scale(r*big,r*big);
    /* it dips as his weight comes on, then rocks a little */
    g.rotate(sin(t*1.7)*.04*O.sw*part(u,.9,1)+.07*part(u,.2,.5)*(1-part(u,.75,1)));
    const M=u>0?climber(clamp(u),t,smooth((e-3.4)/.4)*smooth((v-2)/.4)):null;
    if(M){g.save();g.beginPath();g.moveTo(ix-Q,iy-3);g.lineTo(ix-Q,iy);g.arc(ix,iy,Q,PI,0,true);g.lineTo(ix+Q,iy-3);g.closePath();g.clip();M.back(g);g.restore()}
    /* one shape: the outer edge the long way round, then the inner edge back */
    const x1=cos(OP+HA),y1=sin(OP+HA),x2=cos(OP-HA),y2=sin(OP-HA);
    g.beginPath();g.arc(0,0,1,OP+HA,OP-HA+TAU);g.arc(ix,iy,Q,atan2(y2-iy,x2-ix),atan2(y1-iy,x1-ix),true);g.closePath();
    const G=g.createLinearGradient(-.9,.5,.5,-.3);G.addColorStop(0,css(lerpc(c,[255,255,255],.3)));G.addColorStop(1,css(c));g.fillStyle=G;g.fill();
    M?.front(g);g.restore()}
  /* u: hands on the edge, head up, pull, one leg over, then the other, sit. w: how much he waves */
  function climber(u,t,w){
    const coat='#e4694f',dim='#c2503c',skin='#f2c6a0',cap='#ffd84d',fur='#fff6e2',LEG=['#5b6fd0','#4759b4'],boot='#2b2f5c';
    const up=.5*part(u,.02,.18)+.5*part(u,.2,.38),hop=.1*part(u,.26,.4)*(1-part(u,.82,1)),lean=.42*part(u,.2,.34)*(1-part(u,.36,.48))-.34*part(u,.4,.54)*(1-part(u,.78,.98)),face=part(u,.86,1),
      sx=.16,sy=.6+(1-up)*1.12-hop,L=[part(u,.36,.74),part(u,.62,.95)],S=sin(-lean),K=cos(lean),
      /* body points lean about the hip */
      at=(x,y)=>[sx+x*K-y*sin(lean),sy+x*sin(lean)+y*K];
    /* a leg swings up beside him, over the edge and down in front: thigh and shin, from hanging straight */
    const key=[[.1,-.1],[1.75,-.2],[2.5,1.75],[1.95,1.7],[1.5,.08]];
    const leg=i=>{const q=L[i]*4,k=min(3,floor(q)),f=smooth(q-k),A=mix(key[k][0],key[k+1][0],f),B=mix(key[k][1],key[k+1][1],f)+sin(t*2.6+i*1.9)*.16*part(L[i],.9,1)*part(u,.95,1),hx=sx+(i?.07:0),hy=sy-.03,kx=hx+sin(A)*.36,ky=hy+cos(A)*.36,fx=kx+sin(B)*.35,fy=ky+cos(B)*.35;return[hx,hy,kx,ky,fx,fy,B]};
    const drawLeg=(g,i)=>{const [a,b,c,d,e,f,B]=leg(i);pen(g,LEG[i],.155);line(g,a,b,c,d,e,f);pen(g,boot,.14);line(g,e,f,e+cos(B)*.11,f-sin(B)*.11+.01)};
    const over=i=>L[i]>.3,grab=part(u,0,.1),
      arm=(g,X,Y,ex,ey,hx,hy,c)=>{pen(g,c,.135);g.beginPath();g.moveTo(X,Y);g.quadraticCurveTo(ex,ey,hx,hy);g.stroke();g.fillStyle=skin;dot(g,hx,hy,.078);g.fill()};
    return{back(g){
        for(const i of [1,0])if(!over(i)&&L[i]>0)drawLeg(g,i);
        g.save();g.translate(sx,sy);g.rotate(lean);
        g.fillStyle=coat;g.beginPath();g.moveTo(-.2,.3);g.bezierCurveTo(-.25,-.3,-.2,-.6,-.04,-.62);g.lineTo(.08,-.62);g.bezierCurveTo(.22,-.54,.24,-.2,.24,.3);g.closePath();g.fill();
        /* head: from the side as he climbs, turning to you once he sits */
        g.translate(.05,-.82);g.rotate(-lean*.75);g.fillStyle=skin;g.fillRect(-.06,.1,.12,.14);dot(g,0,0,.2,.21);g.fill();
        pen(g,cap,.09);line(g,-.12,.22,.12,.22);const s=mix(.09,0,face),bl=sin(t*1.3)>.97?.2:1;dot(g,s+mix(.13,.02,face),.035,.045,.04);g.fillStyle='#e5a883';g.fill();
        g.fillStyle='#2a2036';for(const q of [-1,1]){dot(g,s+q*.062,-.015,.026,.036*bl);g.fill()}pen(g,fur,.055);g.beginPath();g.moveTo(s-.09,.1);g.quadraticCurveTo(s-.04,.055,s,.08);g.quadraticCurveTo(s+.05,.055,s+.1,.1);g.stroke();
        const f=sin(t*2.2)*.03+sin(t*8.5)*w*.02+lean*.12;g.fillStyle=cap;g.beginPath();g.moveTo(-.21,-.08);g.bezierCurveTo(-.2,-.34,.02,-.42,-.16,-.46);g.bezierCurveTo(-.36,-.46,-.4+f,-.3,-.42+f,-.16);g.bezierCurveTo(-.36+f,-.26,-.3,-.3,-.25,-.28);g.closePath();g.fill();
        g.beginPath();g.moveTo(-.21,-.07);g.bezierCurveTo(-.22,-.36,.2,-.36,.2,-.1);g.closePath();g.fill();g.fillStyle=fur;dot(g,-.42+f,-.12,.065);g.fill();pen(g,fur,.08);line(g,-.19,-.1,.18,-.12);g.restore()},
      front(g){
        for(const i of [1,0])if(over(i))drawLeg(g,i);
        /* both hands hold the edge as he climbs. One stays there; the other lets go to wave */
        const [ax,ay]=at(-.12,-.5),[bx,by]=at(.13,-.52),lx=sx-.3,ly=mix(sy-.5,rim(lx)-.02,1),off=part(u,.36,.5),lap=part(u,.86,1),ox=sx+.4,oy=rim(ox)-.02,gx=mix(mix(ox,bx+.4,off),sx+.3,lap),gy=mix(mix(oy,by-.06,off),sy-.1,lap),low=1-part(u,.02,.22);
        if(grab<=0)return;g.save();g.globalAlpha*=grab;
        /* while he is still behind the moon only his fingers show */
        if(u<.16){g.fillStyle=skin;for(const X of [lx,ox])for(const q of [-1,0,1]){dot(g,X+q*.055,rim(X+q*.055)+.01,.034,.06);g.fill()}}
        else{arm(g,ax,ay,ax-.16,(ay+ly)/2+.02,lx,ly,dim);
          const n=sin(t*8.5)*w,A=mix(.9,1.75,w),ex=bx+sin(A)*.27,ey=by+cos(A)*.27,F=2.9+n*.36,hx=mix(gx,ex+sin(F)*.36,w),hy=mix(gy,ey+cos(F)*.36,w);
          if(w>.02){const jx=mix((bx+gx)/2+.08,ex,w),jy=mix((by+gy)/2,ey,w);pen(g,coat,.135);line(g,bx,by,jx,jy,hx,hy);g.fillStyle=skin;dot(g,hx,hy,.085);g.fill()}else arm(g,bx,by,bx+.16,(by+gy)/2+.05,gx,gy,coat)}
        g.restore()}}}

  /* ----- by day ----- */
  /* a gold disc in a ring of rounded rays that turn slowly and breathe. The face is laid on a ball:
   * rot 0 looks straight at you, PI is the far side */
  function sun(g,x,y,r,c,v,t){
    const e=v>0?FS-v:0,a=.5+.5*sin(t*1.9),here=v>0?smooth(e/.8)*smooth(v/.7):0,R=r*(1+.2*here),
      rot=v>0?mix(PI,0,part(e,.1,1.3))-PI*(1-part(v,.1,1.15)):PI,arm=v>0?part(e,.85,1.45)*part(v,.75,1.3):0,w=v>0?part(e,1.35,1.7)*part(v,1.2,1.6):0,
      hot=lerpc(c,[255,166,36],.5),gold=lerpc(c,[255,196,62],.5),deep=lerpc(gold,[238,138,38],.62),skin=lerpc(gold,[222,104,34],.78),ink=css([92,40,26]);
    glow(g,x,y,r*(2.7+a*1.2),hot,.36+a*.32);glow(g,x,y,r*(1.7+a*.35),hot,.35+a*.35);
    g.save();g.translate(x,y);g.scale(R,R);
    /* rays: long and short in turn, drawn in a little while the arms are out */
    for(let i=0;i<16;i++){const l=i%2,h=(l?1.27:1.44)+(l?-1:1)*.035*sin(t*1.9)+a*.05-here*.1,k=l?.075:.105;g.save();g.rotate(i*PI/8+t*.09);g.fillStyle=css(l?gold:deep,l?.95:.8);g.beginPath();g.moveTo(1.03,-k);g.quadraticCurveTo(h-.05,-k*.8,h,0);g.quadraticCurveTo(h-.05,k*.8,1.03,k);g.quadraticCurveTo(.98,0,1.03,-k);g.fill();g.restore()}
    /* arms: one hand on its side, the other up and waving from the elbow */
    if(arm>0){const s=arm,sl=css(skin),
        paw=(hx,hy,d,q)=>{g.save();g.translate(hx,hy);g.rotate(d);g.scale(s,s);g.fillStyle=sl;dot(g,.05,0,.17,.165);g.fill();pen(g,sl,.115);for(const f of [-.5,-.16,.18,.5])line(g,.1,f*.2,.29-abs(f)*.06,f*.46);line(g,0,q*.09,.1,q*.25);g.restore()};
      pen(g,sl,.25);line(g,-.8,.12,mix(-.85,-1.36,s),mix(.2,.36,s),mix(-.8,-.86,s),mix(.3,.66,s));
      const n=sin(t*7.6)*w,ex=mix(.9,1.36,s),ey=mix(.3,.34,s),F=-PI/2+.12+n*.3,hx=mix(.88,ex+cos(F)*.62,s),hy=mix(.3,ey+sin(F)*.62,s);
      pen(g,sl,.25);g.beginPath();g.moveTo(.84,.24);g.quadraticCurveTo(ex+.05,ey+.12,(ex+hx)/2,(ey+hy)/2);g.lineTo(hx,hy);g.stroke();if(s>.3)paw(hx,hy,F,-1)}
    /* the disc */
    const G=g.createRadialGradient(-.28,-.34,.05,0,0,1.02);G.addColorStop(0,css(lerpc(gold,[255,255,255],.36)));G.addColorStop(.62,css(gold));G.addColorStop(1,css(lerpc(gold,hot,.7)));g.fillStyle=G;dot(g,0,0,1);g.fill();
    /* the hand on its side rests in front */
    if(arm>.5){const s=(arm-.5)*2;g.save();g.translate(-.84,.66);g.rotate(.35);g.scale(s,s);pen(g,css(skin),.12);for(const f of [-1,0,1])line(g,0,f*.1,.2-abs(f)*.03,f*.115);g.restore()}
    if(v>0){const P=(l,b)=>[sin(l+rot)*cos(b),sin(b),cos(l+rot)*cos(b)],on=clamp(cos(rot)*3),run=(n,f)=>{const o=[];for(let i=0;i<=n;i++){const p=f(i/n*2-1);if(p[2]>.03)o.push(p)}return o},trace=L=>{L.forEach((p,i)=>i?g.lineTo(p[0],p[1]):g.moveTo(p[0],p[1]))};
      g.save();dot(g,0,0,1);g.clip();/* one wink, as the wave starts, with the eye beside the arm that rests */
      const wink=part(e,1.6,1.74)*(1-part(e,2.02,2.18));
      for(const q of [-1,1]){const [X,Y,Z]=P(q*.37,-.13);if(Z<.04)continue;const lid=q<0?1-wink:1;
        if(lid>.25){g.fillStyle=ink;dot(g,X,Y,.09*Z,.15*lid);g.fill();g.fillStyle='#fffdf2';dot(g,X+.025*Z,Y-.055*lid,.034*Z,.045*lid);g.fill()}else{pen(g,ink,.06);g.beginPath();trace(run(8,m=>P(q*.37+m*.13,-.1-.06*(1-m*m))));g.stroke()}
        pen(g,css(deep),.055);g.beginPath();trace(run(8,m=>P(q*.39+m*.15,-.41-.07*(1-m*m))));g.stroke()}
      /* a nose of one soft line, and a smile that opens as it waves */
      pen(g,css(deep),.06);g.beginPath();trace(run(8,m=>P(m*.09,.1+.055*(1-m*m))));g.stroke();
      const o=mix(.1,.34,w),top=run(14,m=>P(m*.44,.27+.06*(1-m*m))),bot=run(14,m=>P(m*.44,.27+(.06+o)*(1-m*m)**.8));if(top.length>2){const lips=()=>{g.beginPath();trace(top.concat(bot.reverse()));g.closePath()};lips();g.fillStyle=ink;g.fill();pen(g,ink,.05);g.stroke();
        if(o>.16){g.save();lips();g.clip();const [X,Y,Z]=P(0,.33+o*.95);g.fillStyle=css([240,112,84],on);dot(g,X,Y,.21*max(.05,Z),.13);g.fill();g.restore()}}
      g.restore()}
    g.restore()}
  return O;
}


/* ===================== the businesses ===================== */
/* Each one draws in its own units: ground at y 0, up is negative, about 470 wide on a phone and
 * wider on a desktop. pal: light and dark colors, taken from that business's demo. back() is
 * the still part, painted once; draw() is everything that moves. */
const SKIN=['#f2c6a0','#c98d62','#8a5a3c','#e8b48c','#6d4530'];

/* 1. Juniper Hale, a pianist who teaches. Printed look: indigo lines, hard shadows, butter yellow */
function music(){
  const pal=[{sky:'#fff0b3',low:'#fffae6',ground:'#ffe389',floor:'#ffd968',ink:'#27235f',paper:'#fffdf4',wall:'#fffdf4',shade:'#27235f',sun:'#ffd84d',far:'#f7dd8b',glass:'#ffe594',room:'#ffeeb4',door:'#27235f',leaf:'#6f68c0',leaf2:'#8f89d6',hedge:'#8f89d6',wood:'#c56a2c',lit:'#ffd84d',string:'#27235f',acc:'#e4694f'},
    {sky:'#1d1a42',low:'#2d2866',ground:'#16133a',floor:'#121031',ink:'#ffd84d',paper:'#2c2860',wall:'#2c2860',shade:'#0b0a22',sun:'#ffefb0',far:'#262259',glass:'#ffd566',room:'#f4b93e',door:'#ffd84d',leaf:'#4d4796',leaf2:'#655eb8',hedge:'#3c3780',wood:'#c56a2c',lit:'#ffe9a0',string:'#ffd84d',acc:'#ff8a6b'}];
  const E={id:'music',name:'Juniper Hale',who:"Juniper's assistant",pal,ink:['#27235f','#ffd84d'],say:{x:50,y:-206,top:-238},door:112,
    /* what happens on the other side of the counter, once per visit */
    staff:{x:-8,y:-88,cap:'Juniper writes in',who:'Juniper',q:'Keep my Mondays free for practice.',a:'Done. Mondays are closed to new lessons, and nobody had to move.'},
    qa:[['Can I learn the piano?','Yes. Your first lesson could be Thursday at 5:30 pm. Shall I save it?'],['When is the next show?',()=>`${date('show1')}, at Riverside Hall. Tickets are still open.`],['Do I need my own piano?','No. A simple keyboard is enough to start. First lessons are 45 minutes.']]};
  const K=40,ST=Array.from({length:5},()=>silk(K,{k:520,hold:20,wide:46})),NT=[[3,0],[1,2],[4,1],[2,0],[0,2],[3,0],[1,0],[4,2],[2,1],[0,0],[3,2],[2,0],[4,0],[1,2],[3,1],[0,0],[2,2],[4,0]].map(([s,k],i)=>({u:-1,f:0,s,k,i,x:0,y:0,ox:0,oy:0,vx:0,vy:0})),fx=bits();
  const C=crew([{top:'#e4694f',leg:'#27235f',hair:'#3b2320',skin:SKIN[0],cut:'bob',prop:'bag',bag:'#6f68c0',note:'#fffdf4',hem:-24,flare:2},{top:'#8f89d6',leg:'#3a3570',hair:'#17131f',skin:SKIN[2],cut:'short',prop:'case',case:'#c56a2c',scarf:'#ffd84d'},{top:'#ffd84d',leg:'#27235f',hair:'#6b3a20',skin:SKIN[3],cut:'hat',hat:'#e4694f',prop:'bag',bag:'#27235f',note:'#ffd84d'}],E.door,2,3,[{top:'#c9c4f0',leg:'#3a3570',hair:'#17131f',skin:SKIN[4],cut:'curl',scarf:'#e4694f'},{top:'#6f68c0',leg:'#e4694f',hair:'#d9a860',skin:SKIN[0],cut:'bun',hem:-22,flare:3}]);
  /* trees, the town behind them, and on a wide screen a listening bench */
  const G=grove(E,h=>h>345?[{x:-300,s:1.05},{x:-590,s:1.2},{x:410,s:1.2},{k:'bush',x:620,y:-20,r:26}]:[{x:h>300?-262:-206},{x:302,s:1.05},{k:'bush',x:334,y:-15,r:19}],()=>({leaf:E.P.leaf,leaf2:E.P.leaf2,trunk:E.P.wood,tw:4.4})),
    TN=town(E,h=>h>345?[[-520,150,92],[-424,116,84,1],[470,164,90],[564,124,88,1]]:h>300?[[-374,116,84],[266,132,92]]:[],()=>{const P=E.P,N=E.dark;return{wall:P.far,off:lerpc(col(P.far),col(P.ink),N?.1:.08),lit:lerpc(col(P.far),col(P.sun),N?.75:.9),who:P.ink}}),
    SK=sky(E,1),R=rider(E,{k:'box',load:'#6f68c0',bike:'#e4694f',top:'#8f89d6',leg:'#27235f',hair:'#3b2320',skin:SKIN[2],cut:'short'},0),
    LS=[{x:312,o:{top:'#e4694f',leg:'#27235f',hair:'#d8d4ea',skin:SKIN[0],cut:'bun',nod:1,tap:1},w:0},{x:344,o:{top:'#8f89d6',leg:'#3a3570',hair:'#17131f',skin:SKIN[4],cut:'short',nod:1,tap:1},w:0}];
  const B=flier({body:'#e4694f',belly:'#ffd9b8',wing:'#b9452f',beak:'#ffb01f',leg:'#8a4a2a'},()=>[[-176,-38],[213,-116],[-206,-38],[86,-198]]);
  let lamp=1,play=.25,hop=0,hv=0,purr=0,keys=0,jb=0,mt=0,go=1,hd=0,tl=0,rush=0,rd=1,loud=.25,gapN=0,nx=0;const BOWS=3.8;
  /* the five lines are the same silk as the one under the words, and carry one long wave outwards from
   * her. The scene opens with her already playing. The music itself waits until the street moves, then grows
   * out from her to its full length: hd is how far it has got. When she stops, the end of it leaves her too and follows the
   * rest out (tl), so it goes from her side first. The notes keep
   * one slow pace throughout: each starts from nothing beside her, grows as the lines open out, and is
   * carried along by its line. Once the lines have left a note behind, it fades where it is */
  const FT=.12,OUT=1+FT,seen=u=>smooth(clamp((hd-u)/FT))*(tl>0?smooth(clamp((u-tl+FT)/FT)):1),len=()=>E.half+44,grown=n=>smooth(n.u*len()/72);
  const base=()=>{const L=-E.half-70;for(let s=0;s<5;s++){const S=ST[s];for(let i=0;i<K;i++){const u=i/(K-1);S.bx[i]=mix(-26,L,u);S.by[i]=mix(-92,-176,smooth(u*1.3))-(2-s)*mix(1.6,8.8,smooth(u*2.6))*(.72+.28*cos(u*(E.half>400?13:7)-mt*.4+s*.25))+(sin(u*(E.half>400?19:10.5)-mt-s*.16)*.84+sin(u*(E.half>400?8:4.6)-mt*.61)*.4)*mix(0,17+play*9+sin(mt*.37)*2.5,smooth(u*2.1))}}};
  E.headline=['Your front desk books lessons','while you play.'];E.start=()=>{base();ST.forEach(s=>s.step(.001));C.add('in',E.half,-64);B.x=-176;B.y=-38};
  E.low=()=>{jb=hd=tl=rush=mt=gapN=0;go=rd=1;for(const n of NT){n.held=0;n.u=-1;n.ox=n.oy=n.vx=n.vy=0}};
  E.react=()=>{loud=1;C.call(E.half)};
  E.back=g=>{const P=E.P,W=E.half+60,N=E.dark;
    /* garden wall and hedge on the left */
    pen(g,css(P.ink),2.4);
    for(const [x,w,h] of W>330?[[-W,W-66,34]]:[[-W,W-66,34]]){g.fillStyle=css(P.hedge);for(let i=0;i<w/19;i++){dot(g,x+i*19+4,-h-7-rnd(i,3)*8,15);g.fill()}
      g.fillStyle=css(P.shade,.16);g.fillRect(x,-3,w+7,3);g.fillStyle=css(P.wall);g.fillRect(x,-h,w,h);g.fillStyle=css(P.ink,.12);for(let r=0;r<3;r++)for(let i=0;i<w/24;i++)if(rnd(i+r*31,5)>.42)g.fillRect(x+i*24+(r%2)*12,-h+11+r*8,15,1.500);
      g.beginPath();g.moveTo(x,-h);g.lineTo(x+w,-h);g.lineTo(x+w,0);g.stroke();g.fillStyle=css(P.ink);pill(g,x-6,-h-4,w+11,6,2);g.fill()}
    /* the house: a gable that curls like the scroll of a music stand */
    const x0=-56,x1=156,y0=-172,cx=50,shape=d=>{g.beginPath();g.moveTo(x0+d,0);g.lineTo(x0+d,y0);g.bezierCurveTo(x0+d,-184,x0+22+d,-182,x0+28+d,-190);g.bezierCurveTo(x0+38+d,-206,cx-34+d,-196,cx-22+d,-212);g.bezierCurveTo(cx-14+d,-224,cx+14+d,-224,cx+22+d,-212);g.bezierCurveTo(cx+34+d,-196,x1-38+d,-206,x1-28+d,-190);g.bezierCurveTo(x1-22+d,-182,x1+d,-184,x1+d,y0);g.lineTo(x1+d,0);g.closePath()};
    g.fillStyle=css(P.shade);shape(9);g.fill();g.fillStyle=css(P.wall);shape(0);g.fill();pen(g,css(P.ink),2.6);g.stroke();
    /* the curls, a round window and the name */
    pen(g,css(P.ink),2);for(const q of [-1,1]){g.beginPath();for(let i=0;i<26;i++){const a=i*.34,r=7.5-i*.27;g[i?'lineTo':'moveTo'](cx+q*(88+cos(a)*r),-178+sin(a)*r)}g.stroke();}
    g.fillStyle=css(N?P.lit:P.sun);dot(g,cx,-196,9.5);g.fill();g.stroke();g.lineWidth=1.6;line(g,cx-9,-196,cx+9,-196);line(g,cx,-205,cx,-187);g.lineWidth=2;for(const q of [-1,1])for(let i=0;i<3;i++){g.fillStyle=css(P.acc,.9-i*.22);dot(g,cx+q*(17+i*8),-194+i*1.5,2.4-i*.4);g.fill()}
    g.fillStyle=css(P.ink);g.font='italic 400 22px Fraunces,"Instrument Serif",Georgia,serif';g.textAlign='center';g.textBaseline='middle';g.fillText('Juniper Hale',cx,-161);
    /* the round-topped window she plays in */
    g.save();win(g,0);g.clip();g.fillStyle=css(P.room);g.fillRect(-50,-150,112,120);glow(g,30,-118,70,P.lit,N?.75:.6);
    g.fillStyle=css(P.wood,.55);g.fillRect(-46,-92,24,2.6);g.fillRect(-46,-114,24,2.6);for(let i=0;i<9;i++){g.fillStyle=css(['#27235f','#e4694f','#8f89d6','#fffdf4'][i%4],.85);const h=10+rnd(i,2)*6;g.fillRect(-42+i%5*4.2,-(i<5?92:114)-h,3.2,h)}
    pen(g,css(P.ink,.8),1.4);line(g,38,-150,38,-128);g.fillStyle=css(P.acc);g.beginPath();g.moveTo(28,-118);g.quadraticCurveTo(38,-136,48,-118);g.closePath();g.fill();g.restore();
    /* flower boxes and steps */
    g.fillStyle=css(P.ink);pill(g,-46,-36,104,7,2);g.fill();g.fillStyle=css(P.acc);pill(g,-38,-29,88,9,2);g.fill();
    for(let i=0;i<2;i++){g.fillStyle=css(i?P.paper:P.wall);pill(g,82-i*0-(1-i)*7,-5-i*5,60+(1-i)*14,6,1.5);g.fill();pen(g,css(P.ink),2);g.stroke()}
    /* the lamp post */
    pen(g,css(P.ink),3);line(g,213,0,213,-96);line(g,205,0,221,0);g.lineWidth=2;line(g,206,-88,220,-88);
  };
  const win=(g,d)=>{g.beginPath();g.moveTo(-40-d,-36+d);g.lineTo(-40-d,-98);g.arc(6,-98,46+d,PI,0);g.lineTo(52+d,-36+d);g.closePath()};
  E.step=(dt,t)=>{/* she plays unless she is taking a bow; the lines and notes come only on a street that moves */
    const plays=jb<=0,on=plays&&(calm.matches||STILL.a>0&&(E.here||hd>0));if(!STILL.a&&!calm.matches){hd=tl=0;for(const n of NT){n.held=0;n.u=-1}}rd+=((plays?1:0)-rd)*near(dt,plays?6:9);go+=((plays?1:0)-go)*near(dt,plays?2.4:9);if(!plays&&go<.02)go=0;
    const v=dt*OUT/2.3;if(hd>0&&(!on||tl>0)){tl+=v;hd=min(OUT,hd+v);if(tl>=OUT)hd=tl=0}else if(on)hd=min(OUT,hd+v);if(calm.matches){hd=on?OUT:0;tl=0;if(on)go=rd=1}
    /* the wave runs a little faster while the music is on its way out */
    const far=hd>0&&(hd<OUT||tl>0)?1:0;rush+=(far-rush)*near(dt,3);if(hd>0)mt+=dt*((2.1+play*1.1)*max(go,rush)+rush*1.6);base();const c=E.c;G.step(dt,c);TN.step(dt,t);SK.step(dt);R.step(dt);if(wideOn(E)){for(const q of LS)if(q.w>0)q.w-=dt}
    /* she plays a little quicker just after an answer */
    keys+=dt*(2.5+play*1.6)*go;if(jb>0)jb-=dt;ST.forEach(s=>s.step(dt,c,24,380));loud+=(.25-loud)*near(dt,.4);play+=(loud-play)*near(dt,1.3);
    const pace=16+len()*.018,room=34+len()*.022;
    if(on&&!(tl>0)){if(calm.matches){NT.forEach((n,i)=>{n.u=i<7?.2+i*max(.11,room/len()):-1;n.f=1})}
      else if((gapN-=pace*dt)<=0){const n=NT[nx];if(n.u<0||n.u>1){nx=(nx+1)%NT.length;Object.assign(n,{u:0,f:1,ox:0,oy:0,vx:0,vy:0});gapN=room}}}else gapN=pace*.25;
    for(const n of NT){if(n.u<0)continue;if(tl>n.u+FT*.6||hd<=0)n.f-=dt/.9;if(calm.matches&&!on)n.f=0;if(n.f<=0){n.u=-1;n.held=0;continue}
      if(!n.held){n.u+=dt*pace/len();if(n.u>1.02){n.u=-1;continue}n.vx+=(-n.ox*60-n.vx*5)*dt;n.vy+=(-n.oy*60-n.vy*5)*dt;n.ox+=n.vx*dt;n.oy+=n.vy*dt}const S=ST[n.s],f=clamp(n.u)*(K-1),i=min(K-2,floor(f)),v=f-i;n.sx=mix(S.x[i],S.x[i+1],v);n.sy=mix(S.y[i],S.y[i+1],v);if(n.held){n.ox=n.hx-n.sx;n.oy=n.hy-n.sy}n.x=n.sx+n.ox;n.y=n.sy+n.oy}
    C.step(dt,E.half+30);B.step(dt,t);fx.step(dt);hv+=(-hop*180-hv*9)*dt;hop=max(0,hop+hv*dt);purr=max(0,purr-dt)};
  E.draw=(g,t)=>{const P=E.P,N=E.dark,c=E.c;
    /* Juniper at the window */
    g.save();win(g,0);g.clip();g.translate(-2,-36);g.scale(1.16,1.16);const el=BOWS-jb,on=jb>0,
      /* she stands up and turns from the piano toward the street, bends from the hip, then sits down again */
      Bc=on?smooth(el/.6)*smooth(jb/.6):0,B1=on?smooth((el-.5)/.75)*smooth((jb-.55)/.75):0,th=B1*1.16,CS=cos(th),SN=sin(th),mv=-13*B1,
      at=(x,y)=>[2+(x-2)*CS-(y+16)*SN+mv,-16+(x-2)*SN+(y+16)*CS],Pk=N?'#1f1b4d':'#27235f',Pe=N?'#4d4796':'#5a54a8';
    /* the piano: its lid is up, with the strings showing under it, and a page of music on the stand */
    g.fillStyle=Pk;g.beginPath();g.moveTo(13,-32);g.bezierCurveTo(14,-52,24,-68,37,-68);g.bezierCurveTo(48,-67,46,-52,56,-50);g.lineTo(56,-32);g.closePath();g.fill();pen(g,Pe,1.1);g.beginPath();g.moveTo(16,-34);g.bezierCurveTo(17,-51,26,-64.500,37,-64.500);g.stroke();
    g.fillStyle='#c98a3a';poly(g,14,-31,56,-31,56,-37,17,-37);g.fill();pen(g,'rgba(255,246,220,.7)',.6);for(let i=0;i<7;i++)line(g,20+i*5,-31.5,23+i*5,-36.5+sin(t*50+i)*.3*go);pen(g,Pk,1.6);line(g,45,-32,41,-53);
    g.fillStyle=Pk;g.fillRect(34,-22,4,30);g.fillRect(12,-22,3.500,30);pill(g,5,-32,60,12,3);g.fill();pen(g,Pe,1);line(g,10,-29.500,56,-29.500);
    g.save();g.translate(17,-33);g.rotate(-.12);g.fillStyle=Pk;g.fillRect(-1,-1,15,2.4);g.fillStyle='#fffdf4';poly(g,0,-14,6.5,-13,6.5,0,0,-1);g.fill();poly(g,6.500,-13,13,-14,13,-1,6.5,0);g.fill();pen(g,'rgba(39,35,95,.5)',.6);for(let i=0;i<3;i++){line(g,1.2,-11+i*3.4,5.3,-10.500+i*3.4);line(g,7.800,-10.500+i*3.4,12,-11+i*3.4)}g.restore();
    /* the keys, and the ones going down under her hands */
    const hit=(k,o)=>max(0,sin(keys*k+o))*go,h1=sin(keys*.31)*2.2,h2=sin(keys*.23+2)*2.2;
    g.fillStyle=Pk;pill(g,-1,-28,17,5,1.500);g.fill();for(let i=0;i<7;i++){const q=i<4?hit(1,i*1.4):hit(1.37,i*1.2);g.fillStyle='#fffdf4';g.fillRect(.2+i*2.05,-30+q*.8,1.8,3.2)}g.fillStyle='#15132f';for(const i of [0,1,3,4,5])g.fillRect(1.6+i*2.05,-30.600,1.100,2);
    /* the stool */
    g.fillStyle=css(P.acc);pill(g,-27,-8,20,4,2);g.fill();g.fillStyle=Pk;g.fillRect(-18.5,-4,3,12);
    g.save();const f=Bc<.5?1:-1,sway=sin(keys*.24)*.045*(1-Bc)*go;g.translate(mix(-15,3,Bc),-7*Bc);g.scale(f*(1-.22*sin(Bc*PI)),1);g.translate(-2,0);g.rotate(sway);
    /* a white lace dress: long sleeves, and a pattern of small loops and flowers across it */
    const arm=(ax,ay,ex,ey,hx,hy,far)=>{const cv=()=>{g.beginPath();g.moveTo(ax,ay);g.quadraticCurveTo(ex,ey,hx,hy);g.stroke()};pen(g,'rgba(78,66,120,.38)',5.3);cv();pen(g,far?'rgba(232,222,232,1)':'#fffdfb',4.2);cv();pen(g,far?tone(SKIN[1],'#fffdfb',.35):tone(SKIN[1],'#fffdfb',.5),1.5);g.setLineDash([.1,2.7]);cv();g.setLineDash([]);g.fillStyle=SKIN[1];dot(g,hx,hy,2.5);g.fill()},
      lace=(shape,y0,y1)=>{g.fillStyle='#fffdfb';shape();g.fill();g.save();shape();g.clip();for(let r=0,y=y0;y<y1;y+=3.3,r++)for(let x=-22+r%2*1.7;x<26;x+=3.4){if(r%4===3){g.fillStyle='rgba(150,132,176,.6)';dot(g,x,y,.75);g.fill()}else{pen(g,'rgba(150,132,176,.42)',.55);g.beginPath();g.arc(x,y,1.35,0,PI);g.stroke()}}g.restore();pen(g,'rgba(78,66,120,.5)',.9);shape();g.stroke()},sit=rd*(1-Bc),
      /* where a hand is: in her lap, on the keys, or by her side for the bow */
      reach=(x,y,k,o)=>[mix(8,x,sit),mix(-15,y-hit(k,o)*2.8-(1-smooth(rd))*rd*14,sit)];
    {const [sx,sy]=at(5.5,-37.500),q=reach(27+h2,-31.500,1.37,1),hx=mix(q[0],sx-1,Bc),hy=mix(q[1],sy+22,Bc);arm(sx,sy,mix(mix(14,17,sit),sx-3,Bc),mix(mix(-22,-26,sit),sy+11,Bc),hx,hy,1)}
    if(B1>0)lace(()=>{g.beginPath();g.moveTo(-13+mv,17);g.bezierCurveTo(-11+mv,-2,-8+mv,-10,-6+mv,-16);g.bezierCurveTo(-5+mv,-24,8+mv,-25,9+mv,-16);g.bezierCurveTo(11+mv,-9,15+mv,0,16+mv,17);g.closePath()},-24,17);
    g.save();g.translate(2+mv,-16);g.rotate(th);g.translate(-2,16);
    const top=()=>{g.bezierCurveTo(-4.500,-27,-7,-32,-5.500,-37.500);g.quadraticCurveTo(-4,-41.500,0,-42);g.lineTo(4.500,-42);g.quadraticCurveTo(8,-41,8.500,-37);g.bezierCurveTo(9.500,-31,7.500,-26,7,-20)};
    lace(B1>0?()=>{g.beginPath();g.moveTo(-4.700,-18);g.lineTo(-4.500,-20);top();g.lineTo(7.200,-18)}:()=>{g.beginPath();g.moveTo(-13,17);g.bezierCurveTo(-12,0,-6,-10,-4.500,-20);top();g.bezierCurveTo(9,-10,15,0,16,17);g.closePath()},-41,17);
    /* the waist ribbon and the neckline */
    pen(g,css(P.acc),1.7);g.beginPath();g.moveTo(-4.300,-20);g.quadraticCurveTo(1.500,-18.500,6.900,-20);g.stroke();pen(g,SKIN[1],3.7);line(g,1.800,-41,2.600,-47);g.fillStyle='#ffffff';for(let i=0;i<5;i++){dot(g,-1.800+i*1.900,-41.200-(i===0||i===4?.5:0),1.25);g.fill()}
    /* long hair, loose down her back. It hangs straight down whichever way she leans */
    const lk=on?sin(Bc*PI)*(1-B1):0,ny=-53+sin(keys*.48)*.7*(1-Bc),sw=sin(keys*.24-.7)*1.700*go*(1-Bc)-B1*(1-B1)*7;g.save();g.translate(3.500,ny);g.rotate(-th*.94);g.fillStyle='#2a1a22';for(const q of lk>.5?[1,-1]:[1]){g.save();g.scale(q<0?-lk:1,1);g.beginPath();g.moveTo(3,-7.400);g.bezierCurveTo(-8,-10.500,-10,-1,-9.500,7);g.bezierCurveTo(-9.300,14,-12.500+sw,20,-10+sw,28);g.quadraticCurveTo(-7+sw,31,-4+sw,28.500);g.quadraticCurveTo(-3+sw,20,-2.200,12);g.bezierCurveTo(-1.500,6,0,3,3,1);g.closePath();g.fill();pen(g,'rgba(196,140,120,.35)',.8);g.beginPath();g.moveTo(-5.500,2);g.bezierCurveTo(-6.500,12,-9+sw,17,-7.500+sw,26);g.stroke();g.restore()}g.restore();
    head(g,{hair:'#2a1a22',cut:'long',skin:SKIN[1]},3.5,ny,6.500,7.400,lk);g.restore();
    {const [sx,sy]=at(-.5,-36.500),[bx,by]=at(8,-21),q=reach(19+h1,-31,1,0),hx=mix(q[0],bx,Bc),hy=mix(q[1],by,Bc);arm(sx,sy,mix(mix(1,6,sit),(sx+bx)/2-7,Bc),mix(-20,(sy+by)/2+5,Bc),hx,hy,0)}
    g.restore();g.restore();
    /* window bars over her, then the door */
    pen(g,css(P.ink),3.2);win(g,0);g.stroke();g.lineWidth=1.400;g.globalAlpha*=.75;line(g,-40,-98,52,-98);for(const a of [-2.36,-PI/2,-.78])line(g,6,-98,6+cos(a)*46,-98+sin(a)*46);g.globalAlpha/=.75;
    const o=C.open,dx=90,dw=44,dh=84,arch=()=>{g.beginPath();g.moveTo(dx,-10);g.lineTo(dx,-10-dh+22);g.arc(dx+22,-10-dh+22,22,PI,0);g.lineTo(dx+dw,-10);g.closePath()};
    g.fillStyle=css(N?P.lit:P.glass);arch();g.fill();if(o>.05)glow(g,dx+22,-46,60,P.lit,.5*o);pen(g,css(P.ink),2.6);g.stroke();
    g.save();arch();g.clip();g.fillStyle=css(P.door);const k=1-o*.8;g.beginPath();g.moveTo(dx,-8);g.lineTo(dx,-96);g.lineTo(dx+dw*k,-96+o*7);g.lineTo(dx+dw*k,-8-o*2);g.fill();g.fillStyle=css(N?'#2c2860':P.sun);dot(g,dx+dw*k*.5,-66,8*k,9);g.fill();dot(g,dx+dw*k*.84,-44,1.8);g.fill();g.restore();
    /* flowers in the box */
    for(let i=0;i<9;i++){const x=-34+i*10,b=sin(t*1.3+i)*1.4+(c.on&&abs(c.x-x)<18&&abs(c.y+34)<26?(x-c.x)*.35:0);pen(g,css(P.leaf),1.5);line(g,x,-28,x+b,-40-rnd(i)*5);g.fillStyle=css(i%3?P.sun:P.paper);dot(g,x+b,-42-rnd(i)*5,3.400);g.fill();g.fillStyle=css(P.acc);dot(g,x+b,-42-rnd(i)*5,1.2);g.fill()}
    C.draw(g,false);
    /* the music itself: five lines of silk, in the same weight and colors as the ones under the words */
    if(hd>0){const L=-E.half-70,ed=70/(E.half+44),G=g.createLinearGradient(-26,0,L,0),b=col(N?'#8ea6ff':'#2f5bff'),k=col(P.string);for(let i=0;i<=40;i++){const u=i/40;G.addColorStop(u,css(lerpc(k,b,smooth((u-.1)/.8)),(N?.92:.85)*seen(u)*clamp((1-u)/ed)))}pen(g,G,1/(E.sc||1));for(const S of ST)S.draw(g,1,()=>0)}
    for(const n of NT){if(n.u<0)continue;const z=grown(n),a=smooth(clamp(n.f))*clamp((1.02-n.u)*9);if(a<.01||z<.02)continue;g.save();g.globalAlpha*=a;g.translate(n.x,n.y);g.rotate(sin(mt*.9+n.i)*.08+clamp(n.vx/600,-.5,.5));note(g,n.k,css(n.held?P.acc:P.ink),(n.held?1.35:1)*z);g.restore()}
    /* cat on the wall */
    cat(g,-122,-38,1,{fur:'#e88b3e',chest:'#ffe8cf',dark:'#bb6424',ear:'#ffc09a',eye:'#3d7a4e',nose:'#d8606a',whisk:'rgba(255,253,244,.9)',tab:'rgba(168,84,26,.4)'},t,c.on?[c.x,c.y]:[B.x,B.y],hop);
    if(purr>0){g.save();g.globalAlpha*=clamp(purr);g.translate(-108,-98-(1.6-purr)*18);heart(g,css(P.acc),1.1);g.restore()}
    /* lamp */
    if(lamp)glow(g,213,-106,N?78:46,P.lit,N?.5:.55);g.fillStyle=lamp?css(P.lit):css(P.paper);dot(g,213,-106,10);g.fill();pen(g,css(P.ink),2.4);g.stroke();
    if(wideOn(E)){
      /* two people listening on a bench */
      pen(g,css(P.ink),2.4);line(g,296,-24,360,-24);line(g,300,-24,300,0);line(g,356,-24,356,0);line(g,294,-42,362,-42);line(g,298,-42,298,-24);line(g,358,-42,358,-24);for(const q of LS)sitter(g,q.x,q.o,-1,t,q.w);}
    B.draw(g,t);fx.draw(g,(g,q)=>note(g,q.k,css(P.ink),.8));G.draw(g,t,1);C.draw(g,true);R.draw(g)};
  E.high=SK;E.behind=(g,t)=>{TN.draw(g);G.draw(g,t,0)};
  E.toy=k=>k==='string'?[0,ST[4].x[9],ST[4].y[9]]:(n=>[n.x,n.y-6])(NT.find(n=>n.u>.2)||NT[0]);
  E.hit=(x,y)=>{
    if(B.hit(x,y))return{tap(){B.go()}};
    for(const n of NT)if(hypot(x-n.x,y-n.y+8)<20&&n.u>0&&grown(n)>.5&&n.f>.6)return{grab(){n.held=1;n.hx=x;n.hy=y},move(X,Y){n.hx=X;n.hy=Y},drop(vx,vy){n.held=0;n.vx=clamp(vx,-700,700);n.vy=clamp(vy,-700,700);ST[n.s].poke(round(n.u*K),0,260,7)},tap(){n.held=0;ST.forEach((s,i)=>s.poke(round(n.u*K),0,-150,9));fx.add(n.x,n.y,20,-60,{k:n.k,life:1.2,sway:20})}};
    const who=C.hit(x,y)||R.hit(x,y);if(who)return who;
    if(wideOn(E))for(const q of LS)if(abs(x-q.x)<15&&y>-84&&y<2)return{tap(){q.w=q.w>0?q.w:WV}};
    if(hypot(x+116,y+66)<34)return{tap(){hv=150;hop=1;purr=1.6}};
    if(hypot(x-213,y+104)<24)return{tap(){lamp^=1}};
    if(abs(x-6)<50&&y<-34&&y>-148)return{tap(){if(!(jb>0)){jb=begin(BOWS);for(const n of NT)n.held=0;if(calm.matches)hd=tl=go=rd=0}}};
    if(abs(x-112)<26&&y<0&&y>-98)return{tap(){C.call(E.half)}};
    const tree=G.hit(x,y);for(let s=0;s<5&&hd>0;s++){const [i,d]=ST[s].near(x,y);if(d<12&&i>3&&seen(i/(K-1))>.6){const S=ST[s];return{grab(){S.grab={i,x,y}},move(X,Y){S.grab={i,x:X,y:Y}},drop(){S.grab=null},tap(){S.poke(i,0,260,9);tree?.tap()}}}}
    return tree||TN.hit(x,y)||SK.hit(x,y)};
  E.C=C;return E;
}

/* 2. Basil and Ember, a wood-fired kitchen. Painted look: deep green, peach, ember red */
function resto(){
  const pal=[{sky:'#ffe2d3',low:'#fff5ee',ground:'#f8c9b1',floor:'#f2bca1',ink:'#1e3a2a',wall:'#1e3a2a',wall2:'#294c38',cream:'#fffaf5',ember:'#e8553e',roof:'#cf6245',roof2:'#b84f35',sun:'#ffd2bd',far:'#fbd0bb',far2:'#f6bfa5',stone:'#f0cdb9',leaf:'#3d7a4e',leaf2:'#5f9d66',lit:'#ffc76b',pot:'#cf6245',cloth:'#fffaf5'},
    {sky:'#0f1f17',low:'#1d3a2b',ground:'#0b1811',floor:'#08130d',ink:'#ffe2d3',wall:'#24452f',wall2:'#30583e',cream:'#ffe2d3',ember:'#ff6a4a',roof:'#8f3c29',roof2:'#74301f',sun:'#f6dcc2',far:'#15291e',far2:'#193224',stone:'#5b4a3e',leaf:'#3a7a4c',leaf2:'#559a60',lit:'#ffc76b',pot:'#a84a33',cloth:'#ead2c4'}];
  const E={id:'resto',name:'Basil & Ember',who:'The host at Basil & Ember',pal,ink:['#c4412b','#ff8f75'],say:{x:134,y:-216,top:-240},door:158,
    staff:{x:-50,y:-14,cap:'Theo, the manager, writes in',who:'Theo',q:'Order flour for the weekend.',tool:'supplier_order',a:'4 bags, once you say yes.',btn:'Approve',ok:'The order is in, Theo. Four bags are on their way.'},
    /* the first one comes from outside: the guest asks their own AI assistant, which asks the host (via, in ask()) */
    qa:[['Have my AI book us a table','Yes, 7:30 near the oven is yours. The mushroom risotto is gluten-free.',0,'Is a table for four free tonight? One guest eats gluten-free.'],['Two margheritas for 7?','Got it. Two margheritas, $36, ready to pick up at 7.'],['Table for four at 7:30?','Booked for tonight, near the oven. See you at 7:30.'],['Anything gluten-free?','The wild mushroom risotto. It’s on tonight’s menu.']]};
  const LN=30,L=silk(LN,{k:460,hold:14,wide:70}),L2=silk(LN,{k:460,hold:14,wide:70}),fx=bits(),smoke=bits();
  const C=crew([{top:'#e8553e',leg:'#1e3a2a',hair:'#2b1a14',skin:SKIN[1],cut:'bob',hem:-22,flare:4,prop:'bag',bag:'#1e3a2a'},{top:'#2f5d86',leg:'#33303f',hair:'#d9a860',skin:SKIN[0],cut:'short',scarf:'#e8553e'},{top:'#f3b25a',leg:'#4a3a35',hair:'#1b1512',skin:SKIN[4],cut:'curl',hem:-26,flare:2}],E.door,1,3,[{top:'#3d7a4e',leg:'#33303f',hair:'#c46a3a',skin:SKIN[0],cut:'bun',prop:'bag',bag:'#fffaf5'},{top:'#cf6245',leg:'#2a2f45',hair:'#1b1512',skin:SKIN[2],cut:'short'}]);
  /* the hillside: cypresses and olive trees, houses with their lights on, and more tables on a wide screen */
  const G=grove(E,h=>h>345?[[-604,150],[-570,116],[-300,126],[404,132],[640,150]].map(([x,h])=>({k:'cyp',x,h})).concat([{x:-470,s:1.1},{x:570,s:1.12}]):[{k:'cyp',x:-252,h:120},{k:'cyp',x:-326,h:96},{x:-296,s:.95},{k:'cyp',x:262,h:118},{x:310,s:1}],()=>({leaf:E.P.leaf,leaf2:E.P.leaf2,trunk:E.dark?'#5a4030':'#a8764f',cyp:E.dark?.6:.5})),
    TN=town(E,h=>h>345?[[-390,96,84,1],[470,96,88,1]]:[],()=>{const P=E.P,N=E.dark;return{wall:P.far2,off:lerpc(col(P.far2),col(P.ink),N?.12:.12),lit:col(N?'#ffc76b':'#fff3df'),who:N?'#7a3a22':P.roof,r:3}}),
    SK=sky(E,2),R=rider(E,{k:'box',load:'#e8553e',bike:'#1e3a2a',top:'#f3b25a',leg:'#33303f',hair:'#2b1a14',skin:SKIN[1],cut:'short'},1);
  const TB=()=>E.half>345?[-150,268]:[-150],CW=2.4,CH=new Float32Array(2),DN=[[{top:'#f3b25a',leg:'#1e3a2a',hair:'#3b2320',skin:SKIN[2],cut:'bun'},{top:'#5f8f86',leg:'#4a3a35',hair:'#c46a3a',skin:SKIN[0],cut:'bob'}],[{top:'#e8553e',leg:'#2a2f45',hair:'#1b1512',skin:SKIN[4],cut:'curl'},{top:'#fffaf5',leg:'#1e3a2a',hair:'#d9a860',skin:SKIN[0],cut:'short'}]];
  const cat2={h:0,v:0,z:0};
  /* the pizza's trip into the oven and out again: seconds since the cook picked up the peel */
  let bk=0;const reach=()=>40*(smooth((bk-.3)/.9)-smooth((bk-1.5)/.6)+smooth((bk-3.4)/.6)-smooth((bk-4.15)/.75)),bake=(from=.001)=>{if(bk||pie.on||pie.held){fire=1.6;return}bk=calm.matches?1.25:from;if(from>1)fire=1.9};
  const cheers=(i,wait=0)=>{CH[i]=begin(CW)+(calm.matches?0:wait)};
  const B=flier({body:'#8a6a5a',belly:'#f4dcc9',wing:'#5f4538',beak:'#f2a13a',leg:'#6b4a3a'},()=>[[-92,0,1],[-216,-152],[-190,0,1],[70,-187]]);
  let flour=0,fz=0,jolt=0,due=0,vt=0,gw=0;
  /* somebody out front, on their phone. via: 1 their AI assistant is asking the host, 2 it has the answer */
  const AX=84,GUEST={top:'#4d6fb3',leg:'#2a2f45',hair:'#2b1a14',skin:SKIN[2],cut:'short',prop:'phone',hold:[13,-52,4]};
  E.via=0;E.relay=n=>{E.via=n;vt=0;if(n===1)gw=0};
  E.low=()=>{flour=0;fz=0;due=0;E.via=0};E.pinged=()=>{jolt=1};
  /* the visitor said yes, so somebody brings the flour */
  E.approve=()=>{due=1;C.add('in',E.half,Math.max(-E.half,-250),{top:'#2f5d86',leg:'#33303f',hair:'#2b1a14',skin:SKIN[3],cut:'hat',hat:'#e8553e',prop:'sack',hold:[4,-74,12]})};
  let fire=.4,pot=[0,0],awn=0,av=0,slide=0,pie={x:22,y:-39,held:0,on:0,vx:0,vy:0,back:0,at:-150};
  const TX=-150,TY=-40;
  const base=()=>{const wide=E.half>345;for(let i=0;i<LN;i++){const u=i/(LN-1);L.bx[i]=mix(-84,-216,u);L.by[i]=mix(-158,-146,u)+u*(1-u)*96;L2.bx[i]=wide?mix(200,330,u):-216-u*80;L2.by[i]=wide?mix(-156,-140,u)+u*(1-u)*84:-146+u*(1-u)*70}};
  E.headline=['Your front desk takes orders','while you cook.'];E.start=()=>{base();for(const S of [L,L2])S.step(.001);C.add('in',E.half,-20);B.x=-92;B.y=0};
  E.react=()=>{fire=1.6;TB().forEach((x,i)=>cheers(i,i*.3));C.call(E.half);for(let i=0;i<12;i++)spark(i)};
  const spark=i=>fx.add(62+(rnd(i,2)-.5)*20,-60,(rnd(i,3)-.5)*70,-50-rnd(i,4)*80,{k:'s',g:60,life:.7+rnd(i,5)*.5});
  E.back=g=>{const P=E.P,N=E.dark,W=E.half+60,wide=W>405;
    /* a low stone wall */
    g.fillStyle=css(P.stone);pill(g,-W,-22,W-84,22,3);g.fill();g.fillStyle=css(P.ink,.07);for(let i=0;i<W/15;i++){pill(g,-W+8+i*23,-18+(i%2)*9,19,7,2);if(-W+30+i*23<-88)g.fill()}
    if(wide){g.fillStyle=css(P.stone);pill(g,206,-22,W-206,22,3);g.fill()}
    /* chimney, roof with rows of tile */
    g.fillStyle=css(P.wall2);g.fillRect(120,-218,28,50);g.fillStyle=css(P.roof2);pill(g,115,-224,38,8,2);g.fill();
    g.fillStyle=css(P.roof);g.beginPath();g.moveTo(-96,-148);g.lineTo(-66,-188);g.lineTo(178,-188);g.lineTo(208,-148);g.closePath();g.fill();
    g.save();g.beginPath();g.moveTo(-96,-146);g.lineTo(-66,-188);g.lineTo(178,-188);g.lineTo(208,-146);g.closePath();g.clip();pen(g,css(P.roof2),1.6);for(let r=0;r<4;r++)for(let i=-6;i<16;i++){g.beginPath();g.arc(i*14+(r%2)*7,-186+r*10.5,7,0,PI);g.stroke()}g.fillStyle=css('#ffffff',N?.03:.1);g.fillRect(-100,-188,320,9);g.restore();
    g.fillStyle=css(P.roof2);pill(g,-99,-150,310,6,3);g.fill();
    /* the green front, panelled */
    g.fillStyle=css(P.wall);g.fillRect(-82,-145,276,145);g.fillStyle=css(P.wall2);for(let i=0;i<9;i++)g.fillRect(-82+i*30.6,-145,1.500,145);
    g.fillStyle=css(P.ink,N?0:.12);g.fillRect(-82,-145,276,5);
    /* the open kitchen: tiles, then the domed oven */
    g.save();pill(g,-70,-100,184,66,5);g.clip();g.fillStyle=N?'#6b3a22':'#ffd9a8';g.fillRect(-70,-100,184,66);g.fillStyle=N?'rgba(255,220,170,.10)':'rgba(255,255,255,.4)';for(let r=0;r<6;r++)for(let i=0;i<16;i++)if((i+r)%2)g.fillRect(-70+i*12,-100+r*11,11,10);
    g.fillStyle=N?'#b98a68':'#fff1e2';g.beginPath();g.moveTo(16,-30);g.bezierCurveTo(14,-112,110,-112,108,-30);g.fill();g.fillStyle=N?'#8f6446':'#e9c4a4';for(let i=0;i<9;i++){const a=PI+.12+i*.36;g.save();g.translate(62+cos(a)*31,-44+sin(a)*31);g.rotate(a+PI/2);pill(g,-6,-4,11.500,7,1.500);g.fill();g.restore()}
    g.fillStyle='#2a1410';g.beginPath();g.moveTo(36,-34);g.lineTo(36,-46);g.arc(62,-46,26,PI,0);g.lineTo(88,-34);g.fill();
    pen(g,N?'#e8b98d':'#8c5a3a',1.6);line(g,-62,-76,4,-76);for(let i=0;i<5;i++){g.fillStyle=css([P.ember,P.cream,P.leaf,P.cream,P.roof][i]);const w=8+i%2*3;pill(g,-60+i*13,-76-9-i%3*2,w,9+i%3*2,2);g.fill()}g.restore();
    /* counter */
    g.fillStyle=css(P.cream);pill(g,-76,-37,196,6,2);g.fill();g.fillStyle=css(P.wall2);g.fillRect(-70,-31,184,31);pen(g,css(P.cream,.28),1.2);for(let i=0;i<4;i++){pill(g,-64+i*45,-26,38,20,2);g.stroke()}
    /* the sign */
    g.fillStyle=css(P.cream);g.font='400 23px "DM Serif Display","Instrument Serif",Georgia,serif';g.textAlign='center';g.textBaseline='middle';g.fillText('Basil & Ember',22,-129);const nw=g.measureText('Basil & Ember').width/2;
    g.fillStyle=css(P.ember);for(const q of [-1,1]){g.save();g.translate(22+q*(nw+11),-128);g.rotate(PI/4);g.fillRect(-2.6,-2.6,5.2,5.2);g.restore()}
    /* door frame, wall light, pots */
    g.fillStyle=css(P.wall2);pill(g,131,-98,54,98,4);g.fill();g.fillStyle=css(P.cream,.9);g.font='700 7px "DM Sans",Inter,sans-serif';g.fillText('OPEN 5 TO 10',158,-104);
    for(const x of [124,196]){g.fillStyle=css(P.pot);g.beginPath();g.moveTo(x-10,-20);g.lineTo(x+10,-20);g.lineTo(x+7,0);g.lineTo(x-7,0);g.fill();g.fillStyle=css(P.roof2);pill(g,x-11.500,-23,23,5,2);g.fill()}
    /* the light pole */
    pen(g,css(P.ink),3);line(g,-216,0,-216,-150);g.fillStyle=css(P.ember);dot(g,-216,-152,3.6);g.fill();
    if(wide)for(const x of [330]){pen(g,css(P.ink),3);line(g,x,0,x,-140);g.fillStyle=css(P.ember);dot(g,x,-142,3.6);g.fill()}
  };
  /* two people and a table for them */
  function table(g,x,i,t,up){const P=E.P,N=E.dark;[1,-1].forEach((d,j)=>{const u=min(1,up*(j?.9:1)),k=moment(CH[i],CW,3,2.2),nod=k*sin(min(1,(CW-CH[i])*1.7)*PI)*3,[hx,hy]=sitter(g,x-d*34,DN[i][j],d,t,0,css(P.ink),[mix(8,14,k),mix(-38,-48,k),mix(17,29.8,k),mix(mix(-44,-60,u),-65-nod,k)],k*.05),X=x+(hx-x)*mix(1,.62,k),Y=hy;
      g.fillStyle='#d8455a';g.beginPath();g.moveTo(X-3.5,Y-9);g.quadraticCurveTo(X,Y-1,X+3.5,Y-9);g.fill();pen(g,'rgba(255,255,255,.85)',1);g.beginPath();g.moveTo(X-4,Y-12);g.quadraticCurveTo(X,Y+1,X+4,Y-12);g.moveTo(X,Y-5);g.lineTo(X,Y+2);g.stroke()});
    /* the ring of two glasses */
    const c=CW-CH[i];if(CH[i]>0&&c>.42&&c<1.15){const q=(c-.42)/.73;pen(g,css(N?'#ffe2a0':P.ember,1-q),1.7);for(let a=-2;a<3;a++){const n=-PI/2+a*.46,r=9+q*9;line(g,x+cos(n)*r,-78+sin(n)*r,x+cos(n)*(r+5),-78+sin(n)*(r+5))}}
    pen(g,css(P.ink),3);line(g,x,-36,x,-3);line(g,x-11,-1.5,x+11,-1.5);g.fillStyle=css(P.cloth);g.beginPath();g.moveTo(x-27,TY);g.lineTo(x+27,TY);g.lineTo(x+24,TY+13);g.quadraticCurveTo(x+12,TY+9,x,TY+14);g.quadraticCurveTo(x-12,TY+9,x-24,TY+13);g.fill();g.fillStyle=css(P.ember,.85);for(let i=0;i<5;i++)g.fillRect(x-23+i*10,TY+4,5,2);g.fillStyle=css(P.cloth);dot(g,x,TY,28,4.4);g.fill();
    if(pie.on&&pie.at===x){g.save();g.translate(pie.x,pie.y+3);pizza(g,.95,.28);g.restore()}else{glow(g,x,TY-10,N?46:26,P.lit,.6+sin(t*11+i)*.05);g.fillStyle='#fff6e6';g.fillRect(x-1.6,TY-9,3.2,8);g.fillStyle='#ffb347';dot(g,x+sin(t*8+i)*.5,TY-12.5,1.5,3);g.fill()}}
  function pizza(g,s=1,tilt=.42){g.save();g.scale(s,s);g.fillStyle='#d99a4e';dot(g,0,0,14,14*tilt+2);g.fill();g.fillStyle='#f6c667';dot(g,0,-1,11.5,11.5*tilt+1);g.fill();for(const [a,b,c] of [[-5,-1,'#d8412f'],[4,-2.4,'#d8412f'],[1,2.2,'#d8412f'],[-1,-3.600,'#3d7a4e'],[6,1,'#3d7a4e'],[-6,2,'#fff4dc']]){g.fillStyle=c;dot(g,a,b*(tilt*1.500)-1,2.2,1.500);g.fill()}g.restore()}
  E.step=(dt,t)=>{base();vt+=dt;if(gw>0)gw-=dt;jolt*=exp(-dt*1.6);if(due===1){const q=C.L.find(o=>o.o.prop==='sack');if(!q||q.x>-62){due=2;flour=1;if(q)q.o={...q.o,prop:'',hold:null};for(let i=0;i<12;i++)fx.add(-48+(rnd(i,1)-.5)*30,-10-rnd(i,2)*16,(rnd(i,3)-.5)*46,-16-rnd(i,4)*24,{k:'f',g:16,life:1.3,r:3+rnd(i,5)*4})}}fz+=(flour-fz)*near(dt,7);const c=E.c;for(const S of [L,L2])S.step(dt,c,30,900);G.step(dt,c);TN.step(dt,t);SK.step(dt);R.step(dt);for(let i=0;i<2;i++)if(CH[i]>0)CH[i]-=dt;if(bk>0){const was=bk;bk+=dt;if(was<1.4&&bk>=1.4){fire=2;for(let i=0;i<14;i++)spark(i)}if(was<3.4&&bk>1.6&&fire<1.1)fire=1.1;if(was<4.7&&bk>=4.7)for(let i=0;i<5;i++)fx.add(16+i*3,-46,(i-2)*4,-22,{k:'f',g:-8,life:1.5,r:2.4});if(bk>5)bk=0}if(wideOn(E)){cat2.v+=(-cat2.h*180-cat2.v*9)*dt;cat2.h=max(0,cat2.h+cat2.v*dt);cat2.z=max(0,cat2.z-dt)}fire+=(.45-fire)*near(dt,.9);slide+=((fire>.7?1:0)-slide)*near(dt,3);av+=(-awn*46-av*3.4)*dt;if(c.on&&c.y<-88&&c.y>-122&&c.x>-80&&c.x<124)av+=clamp(c.vx,-300,300)*dt*.05;awn+=av*dt;for(let i=0;i<2;i++)pot[i]*=exp(-dt*1.7);
    if(rnd(floor(t*5),3)<.08+fire*.12&&floor(t*5)!==floor((t-dt)*5))spark(floor(t*5));if(floor(t*1.7)!==floor((t-dt)*1.7))smoke.add(134,-226,4+rnd(floor(t))*5,-16,{life:3.6,sway:5,r:5+rnd(floor(t*3))*3});
    fx.step(dt);smoke.step(dt);C.step(dt,E.half+30);B.step(dt,t);
    if(!pie.held&&!pie.on){pie.vx+=((22-pie.x)*70-pie.vx*9)*dt;pie.vy+=((-39-pie.y)*70-pie.vy*9)*dt;pie.x+=pie.vx*dt;pie.y+=pie.vy*dt}else if(pie.on){pie.x+=(pie.at-pie.x)*near(dt,12);pie.y+=(TY-5-pie.y)*near(dt,12);if((pie.back-=dt)<0){pie.on=0;pie.x=62;pie.y=-44;pie.vx=pie.vy=0;fire=1.2}}};
  E.draw=(g,t)=>{const P=E.P,N=E.dark,c=E.c;
    smoke.draw(g,(g,q)=>{g.fillStyle=css(N?'#ffe2d3':'#ffffff',(N?.10:.6)*q.a);dot(g,0,0,q.r+q.t*4);g.fill()});
    /* fire in the oven's mouth, and its light on everything near */
    g.save();g.beginPath();g.moveTo(36,-34);g.lineTo(36,-46);g.arc(62,-46,26,PI,0);g.lineTo(88,-34);g.closePath();g.clip();glow(g,62,-36,44,'#ff7a2a',.85);
    for(const [n,k,h] of [[7,'#e8452a',26],[6,'#ff8a2b',19],[5,'#ffd15c',12]]){g.fillStyle=k;for(let i=0;i<n;i++){const x=62+(i-(n-1)/2)*(38/n),f=h*(.62+fire*.5)*(.7+.3*sin(t*(7+i)+i*2.3))*(1-abs(i-(n-1)/2)/n*.9),s=sin(t*5+i*1.7)*3;g.beginPath();g.moveTo(x-5.5,-33);g.bezierCurveTo(x-7,-33-f*.5,x-1+s,-33-f*.6,x+s,-33-f);g.bezierCurveTo(x+2+s,-33-f*.6,x+7,-33-f*.4,x+5.5,-33);g.fill()}}g.restore();
    glow(g,62,-52,N?120:84,'#ff9a3c',(N?.3:.2)*(.6+fire*.5)+sin(t*9)*.015);
    /* the cook, with a long peel */
    g.save();g.beginPath();g.rect(-70,-108,184,71);g.clip();const rc=bk?reach():0,go=bk?smooth(bk/.3)*smooth((5-bk)/.25):0,bd=mix(slide*5,rc*.22,go);g.translate(-24+bd,-6);const k=sin(t*1.1)*1.5*(1-go);g.fillStyle='#fffaf5';g.beginPath();g.moveTo(-11,-24);g.bezierCurveTo(-13,-46,-10,-61,-2,-62+k*.3);g.bezierCurveTo(8,-61,11,-46,10,-24);g.fill();g.fillStyle=css(P.ember);g.beginPath();g.moveTo(0,-54);g.lineTo(8.5,-50);g.lineTo(10,-24);g.lineTo(-1,-24);g.fill();pen(g,SKIN[3],4.6);line(g,.5,-62,1.500,-66);g.fillStyle=SKIN[3];dot(g,2.500,-72,7,7.6);g.fill();dot(g,9.300,-71,1.4);g.fill();hair(g,{hair:'#3a2219',cut:'short'},2.5,-72);g.fillStyle='#fff';g.beginPath();g.moveTo(-5,-77);g.bezierCurveTo(-13,-86,-4,-93,2,-89);g.bezierCurveTo(9,-94,16,-85,8,-77);g.closePath();g.fill();
    const px=mix(24+slide*26+k,39.5+rc-bd,go),py=mix(-41,-31.5,go),hx=mix(17+k,20+rc*.36,go),hy=mix(-39.5,-37,go);pen(g,'#c98f55',2.4);line(g,mix(8,hx-12,go),mix(-38,-38.5,go),px,py);g.fillStyle='#dba768';pill(g,px-3,py-2.500,19,5,2.500);g.fill();pen(g,'#fffaf5',5.4);g.beginPath();g.moveTo(1,-55);g.quadraticCurveTo(mix(6,hx*.5,go),-41,hx-1,hy);g.stroke();g.fillStyle=SKIN[3];dot(g,hx,hy,2.7);g.fill();g.restore();
    /* awning: it sways, and swings if you brush it */
    const n=10,ax=-76,aw=196,h=17;for(let i=0;i<n;i++){const x=ax+i*aw/n,w=aw/n+.4,s=sin(t*1.2+i*.5)*.8+awn*(1+i%2*.2);g.fillStyle=css(i%2?P.cream:P.ember);g.beginPath();g.moveTo(x+2,-117);g.lineTo(x+w+2-(i===n-1?2:0),-117);g.lineTo(x+w+s*.4,-117+h);g.arc(x+w/2+s*.4,-117+h,w/2,0,PI);g.closePath();g.fill()}g.fillStyle='rgba(20,10,10,.12)';g.fillRect(ax,-117+h-2,aw,2.500);
    /* door */
    const o=C.open;g.fillStyle=css(P.lit,N?1:.9);pill(g,136,-92,44,92,2);g.fill();if(o>.05)glow(g,158,-46,64,P.lit,.55*o);g.fillStyle=css(P.wall);const dk=44*(1-o*.8);g.fillRect(136,-92,dk,92);g.fillStyle=N?css('#ffd58a',.95):css('#ffe7c4',.95);pill(g,136+dk*.14,-85,dk*.72,50,2);g.fill();pen(g,css(P.wall),1.8);line(g,136+dk*.5,-85,136+dk*.5,-35);line(g,136+dk*.14,-60,136+dk*.86,-60);g.fillStyle=css(P.cream);dot(g,136+dk*.88,-26,1.9);g.fill();
    /* basil */
    [124,196].forEach((x,j)=>{const b=pot[j];for(let i=0;i<11;i++){const a=(i/10-.5)*2,s=sin(t*1.1+i)*.7+sin(t*24+i)*b*3.4+(c.on&&hypot(c.x-x,c.y+38)<28?clamp((x-c.x)*.2,-4,4):0),lx=x+a*13+s,ly=-31-(1-a*a)*13-(i%2)*4;pen(g,css(P.leaf),1.4);line(g,x+a*4,-22,lx,ly+3);g.fillStyle=css(i%2?P.leaf:P.leaf2);dot(g,lx,ly,5.6,3.9,a*.8+s*.05);g.fill()}});
    if(!pie.on&&!pie.held){const hot=bk>1.4&&bk<4.05,out=bk?22+(hot?40:reach()):pie.x,far=clamp((out-22)/40)*(bk?1:0);g.save();g.translate(out,bk?-39.5+far*2:pie.y);pizza(g,.92-far*.12,.3);g.restore();if(hot)glow(g,62,-40,24,'#ffb03c',.35+.15*sin(t*7))}
    /* flour: one tired sack, or three full ones */
    g.save();g.translate(-48,0);if(fz>.02){for(const [x,y,s] of [[-13,0,1],[11,0,1],[-1,-25,.96]]){g.save();g.translate(x,y*fz);g.scale(s*fz,s*fz);sack(g,1);g.restore()}}if(fz<.98){g.globalAlpha*=1-fz;g.translate(0,-abs(sin(t*14))*jolt*3);g.rotate(sin(t*17)*jolt*.13);sack(g,.12);pen(g,css(P.ember),1.7);if(jolt>.05)for(const q of [-1,0,1])line(g,q*8,-20-jolt*4,q*11,-26-jolt*6)}g.restore();
    C.draw(g,false);
    /* the guest with the phone, clear of the door and its See demo chip: the question goes up to the host as dots, the answer comes back down, then a tick */
    person(g,AX,GUEST,0,-1,1,0,3,gw);
    if(E.via){const x0=AX-17,y0=-66,x1=132,y1=-206;
      if(motion.level>1&&!calm.matches&&(E.via===1||vt<1.6))for(let i=0;i<4;i++){const u=(vt*.8+i/4)%1,k=E.via===1?u:1-u;g.fillStyle=css(E.via===1?P.cream:P.lit,sin(u*PI));dot(g,mix(x0,x1,k)+sin(k*PI)*13,mix(y0,y1,k),3);g.fill()}
      if(E.via===2){g.fillStyle='#1f8a57';dot(g,x0-2,y0-8,8);g.fill();pen(g,'#ffffff',2.2);line(g,x0-6,y0-8,x0-3,y0-5,x0+2,y0-11.5)}}
    /* the tables outside */
    TB().forEach((x,i)=>table(g,x,i,t,clamp(sin(t*.5+i*1.9)*6-4.6)));
    if(wideOn(E)){{cat(g,440,-22,-1,{fur:N?'#59606f':'#33353f',chest:'#fff6ec',dark:N?'#3f4553':'#1f2129',ear:'#d99a96',eye:'#e6b93f',nose:'#d8606a',whisk:N?'rgba(255,255,255,.8)':'rgba(40,40,50,.55)'},t,c.on?[c.x,c.y]:[268,-40],cat2.h);if(cat2.z>0){g.save();g.globalAlpha*=clamp(cat2.z);g.translate(428,-82-(1.6-cat2.z)*18);heart(g,css(P.ember),1.1);g.restore()}}}
    /* string lights: silk, so you can pull them */
    for(const [S,q] of E.half>345?[[L,8],[L2,8]]:[[L,8],[L2,4]]){pen(g,css(N?'#d8b48f':'#6b4433',.9),1);S.draw(g,3,(i,o)=>o*.9,t*.3);for(let i=1;i<q;i++){const j=round(i/q*(LN-1)),x=S.x[j],y=S.y[j]+5,a=clamp(S.vx[j]/200,-.7,.7);glow(g,x,y+3,N?24:15,P.lit,.62+sin(t*2+i)*.06);g.fillStyle='#4a3329';g.fillRect(x-1.7,y-5,3.4,3.6);g.fillStyle='#fff0c4';g.save();g.translate(x,y-1);g.rotate(a);dot(g,0,3.4,3.3,4.2);g.fill();g.restore()}}
    B.draw(g,t);fx.draw(g,(g,q)=>{if(q.k==='s'){g.fillStyle=css('#ffb03c');dot(g,0,0,1.6*q.a+.5);g.fill()}else if(q.k==='f'){g.fillStyle=css('#fffaf0',.7);dot(g,0,0,q.r+q.t*5);g.fill()}else if(q.k==='h')heart(g,css(P.ember),.9);else{g.rotate(q.t*3+q.x);g.fillStyle=css(P.leaf2);dot(g,0,0,4,2.4);g.fill()}});
    G.draw(g,t,1);C.draw(g,true);R.draw(g);if(pie.held){g.save();g.translate(pie.x,pie.y);g.shadowColor='rgba(40,15,10,.3)';g.shadowBlur=10;g.shadowOffsetY=6;pizza(g,1.35,.8);g.restore()}};
  E.toy=()=>[0,L.x[15],L.y[15]];
  E.hit=(x,y)=>{
    if(B.hit(x,y))return{tap(){B.go()}};
    if(!pie.on&&!bk&&hypot(x-pie.x,y-pie.y)<20)return{grab(){pie.held=1;pie.x=x;pie.y=y},move(X,Y){pie.x=X;pie.y=Y},drop(){pie.held=0;pie.vx=pie.vy=0;if(!bk&&abs(pie.x-62)<32&&pie.y<-26&&pie.y>-88){pie.x=22;pie.y=-39;bake(1.41);return}const at=TB().find(a=>hypot(pie.x-a,pie.y-TY)<52);if(at!==undefined){pie.at=at;pie.on=1;pie.back=9;cheers(TB().indexOf(at));for(let i=0;i<3;i++)fx.add(at-20+i*20,TY-34,(i-1)*9,-32,{k:'h',life:1.5})}},tap(){pie.held=0;pie.x=22;pie.y=-39;pie.vx=pie.vy=0;bake()}};
    const who=C.hit(x,y)||R.hit(x,y);if(who)return who;
    if(abs(x-AX)<15&&y>-86&&y<4)return{tap(){gw=gw>0?gw:begin(WV)}};
    if(abs(x+22)<19&&y<-38&&y>-101)return{tap(){bake()}};
    if(wideOn(E)&&hypot(x-440,y+52)<30)return{tap(){cat2.v=150;cat2.h=1;cat2.z=1.6}};
    if(x>14&&x<110&&y<-34&&y>-92)return{tap(){bake();for(let i=0;i<8;i++)spark(i+floor(x*3))}};
    for(const S of [L,L2]){const [i,d]=S.near(x,y);if(d<20&&i>0&&i<LN-1)return{grab(){S.grab={i,x,y}},move(X,Y){S.grab={i,x:X,y:Y}},drop(){S.grab=null},tap(){S.poke(i,260,-160,7)}}}
    for(const j of [0,1])if(hypot(x-[124,196][j],y+32)<25)return{tap(){pot[j]=1;for(let i=0;i<5;i++)fx.add([124,196][j]+(rnd(i,x)-.5)*20,-42,(rnd(i,3)-.5)*60,-40,{k:'l',g:70,life:1.4,sway:26})}};
    if(abs(x+48)<22&&y>-34&&y<2)return{tap(){jolt=1;for(let i=0;i<7;i++)fx.add(-48+(rnd(i,x)-.5)*20,-20,(rnd(i,3)-.5)*40,-24-rnd(i,4)*20,{k:'f',g:14,life:1.1,r:3})}};
    if(abs(x-158)<26&&y>-98&&y<0)return{tap(){C.call(E.half)}};
    {const T=TB();for(let i=0;i<T.length;i++)if(abs(x-T[i])<56&&y>-84&&y<0)return{tap(){cheers(i)}}}
    if(y<-90&&y>-122&&x>-80&&x<124)return{tap(){av+=26}};
    return G.hit(x,y)||TN.hit(x,y)||SK.hit(x,y)};
  E.high=SK;E.behind=(g,t)=>{if(wideOn(E)){g.save();g.beginPath();g.rect(-E.half-140,-300,E.half*2+280,300);g.clip();g.fillStyle=css(E.P.far);dot(g,-480,60,330,170);g.fill();dot(g,500,70,320,166);g.fill();g.restore()}TN.draw(g);G.draw(g,t,0)};
  E.C=C;return E;
}

/* 3. Fernhill Animal Clinic. Soft look: no outlines, round corners, ferns on the roof */
function vet(){
  const pal=[{sky:'#d9f2ef',low:'#f3fcfb',ground:'#a9dcc6',floor:'#98d1b9',ink:'#0f3b43',wall:'#ffffff',shade:'#e2f1ef',teal:'#0e8a85',deep:'#0f3b43',sun:'#ffffff',far:'#c7ebe6',far2:'#b3e0d8',roof:'#57a98a',roof2:'#3f9276',fern:'#2f8b6c',fern2:'#4fae86',glass:'#d3eef0',room:'#eaf8f6',fence:'#ffffff',trunk:'#8b6f5c',lit:'#ffe9b0'},
    {sky:'#0b2a2e',low:'#154a4f',ground:'#0a2a29',floor:'#082221',ink:'#d9f2ef',wall:'#1d5058',shade:'#174249',teal:'#5fd3cc',deep:'#0b2a2e',sun:'#e9f8f6',far:'#0f363a',far2:'#134247',roof:'#26705c',roof2:'#1c5a4a',fern:'#2f8a6c',fern2:'#46a583',glass:'#ffe6a8',room:'#e9c983',fence:'#2b636b',trunk:'#4d4038',lit:'#ffe3a0'}];
  const E={id:'vet',name:'Fernhill Animal Clinic',who:'Fernhill front desk',pal,ink:['#0b7873','#5fd3cc'],say:{x:112,y:-148,top:-178},door:128,
    staff:{x:26,y:-62,cap:'Dr. Reyes writes in',who:'Dr. Reyes',q:'Which rabbits are in Thursday?',a:'Three: Hazel 9:20, Clover 10:40, Pip 2:00. Their charts are ready.'},
    qa:[['Do you see rabbits?','We do! Dr. Reyes sees rabbits on Tuesdays and Thursdays.'],['Is Miso due for shots?','Yes, this month. Friday at 10:00 with Dr. Reyes is open.'],['Can we come in today?','Yes. There’s an opening at 3:15 pm. Shall I book it?']]};
  const C=crew([{top:'#0e8a85',leg:'#3b4660',hair:'#2a1c18',skin:SKIN[2],cut:'bun',prop:'box',bag:'#ff9f6e',hold:[13,-34,6]},{top:'#ff9f6e',leg:'#0f3b43',hair:'#8a5a34',skin:SKIN[0],cut:'short',prop:'box',bag:'#0e8a85',hold:[13,-34,6]},{top:'#f3c14b',leg:'#4b5a78',hair:'#15131c',skin:SKIN[4],cut:'curl',hem:-24,flare:2}],E.door,1,3,[{top:'#e88f8a',leg:'#0e6f6b',hair:'#c46a3a',skin:SKIN[0],cut:'bob',pet:{fur:'#c3ccd6',dark:'#a3aebb',patch:'#4b5a78',collar:'#ff8a5c'}},{top:'#7a8fd0',leg:'#3b4660',hair:'#15131c',skin:SKIN[1],cut:'short',lead:'#0e8a85',pet:{fur:'#6b4a36',dark:'#543826',patch:'#543826',collar:'#f3c14b'}}]);
  /* the park round it: trees, and on a wide screen a pond, a rabbit and a balloon */
  const G=grove(E,h=>h>345?[{x:-300,s:1.1},{x:-600,s:1.4},{x:340,s:1.2},{x:620,s:1.4},{k:'bush',x:-350,y:-12,r:17,layer:1}]:[{x:-214,layer:1},{x:-318,s:1.25},{x:272,s:1.1},{k:'bush',x:322,y:-13,r:18,layer:1}],()=>({leaf:E.P.fern2,leaf2:E.P.roof,trunk:E.P.trunk})),
    SK=sky(E,3),R=rider(E,{k:'pup',load:'#a8764a',bike:'#0e8a85',top:'#ff9f6e',leg:'#3b4660',hair:'#2a1c18',skin:SKIN[3],cut:'bob'},2),PD=pond(E,-462),RB=rabbits(E,h=>h>345?[[440,'#b98a63']]:[]),BL=balloon(E,360),HUG=3;let hg=0;
  const fx=bits(),D={x:-110,p:0,mode:'wait',dir:1,wag:1,hop:0},O={x:-90,y:-36,vx:0,vy:0,r:7,held:0,a:0,rest:6,in:1},Y=Array.from({length:18},(_,i)=>({x:-90,y:-36+i*2,ox:-90,oy:-36+i*2})),HX=-128;
  let sign_=0,pet=0,idle=0;
  const FERN=[[-52,-141,30,5],[6,-143,36,6],[64,-142,28,5],[196,0,46,7],[-38,0,24,4]];const bend=FERN.map(()=>({v:0,x:0}));
  E.headline=['Your front desk helps owners','while you treat pets.'];E.start=()=>{C.add('in',E.half,40);D.x=HX};
  E.react=()=>{D.wag=1;D.happy=1.6;C.call(E.half);sign_=1;if(!O.held&&D.mode==='wait')toss(150,-260)};
  /* where the dog's mouth is, so the toy stays in it */
  const mouth=()=>{const run=D.run,b=run?abs(sin(D.p))*3.4:sin(D.t*2.6)*.5,a=run?sin(D.p)*.05:0,h=D.look||0,x=21+cos(h)*17.2-sin(h)*3.4,y=-39+sin(h)*17.2+cos(h)*3.4;O.x=D.x+D.dir*(x*cos(a)-y*sin(a));O.y=x*sin(a)+y*cos(a)-b-(D.jump||0)};
  const toss=(vx,vy)=>{O.in=0;O.vx=vx;O.vy=vy;O.y=min(O.y,-12);D.mode='chase';O.live=1};
  const paw=(g,s)=>{dot(g,0,3*s,5.4*s,4.4*s);g.fill();for(const [x,y] of [[-6,-2],[-2.300,-5.600],[2.3,-5.6],[6,-2]]){dot(g,x*s,y*s,2*s,2.7*s,x*.05);g.fill()}};
  E.back=g=>{const P=E.P,N=E.dark,W=E.half+60,wide=W>390;
    /* two soft hills behind, and a picket fence */
    g.save();g.beginPath();g.rect(-W-20,-300,W*2+40,300);g.clip();g.fillStyle=css(P.far2);dot(g,-170,34,150,112);g.fill();g.fillStyle=css(P.far);dot(g,210,40,190,96);g.fill();g.restore();
    const fence=(a,b)=>{g.fillStyle=css(P.fence);g.fillRect(a,-26,b-a,3.4);g.fillRect(a,-13,b-a,3.400);for(let x=a;x<b;x+=13){g.beginPath();g.moveTo(x,0);g.lineTo(x,-31);g.lineTo(x+4,-36);g.lineTo(x+8,-31);g.lineTo(x+8,0);g.fill()}};
    fence(-W,-86);if(wide)fence(238,W);
    /* clinic: rounded walls under a roof that grows */
    const x0=-76,x1=184,h=126;g.fillStyle=css(P.ink,.10);dot(g,56,1,140,5);g.fill();
    g.fillStyle=css(P.shade);pill(g,x0+4,-h-2,x1-x0,h+2,20);g.fill();g.fillStyle=css(P.wall);pill(g,x0,-h-2,x1-x0,h+2,20);g.fill();g.fillRect(x0,-24,x1-x0,24);
    g.fillStyle=css(P.roof2);g.beginPath();g.moveTo(x0-12,-h+4);g.bezierCurveTo(x0-10,-h-20,x0+60,-h-26,54,-h-27);g.bezierCurveTo(x1-50,-h-26,x1+12,-h-20,x1+12,-h+4);g.quadraticCurveTo(54,-h-6,x0-12,-h+4);g.fill();
    g.fillStyle=css(P.roof);g.beginPath();g.moveTo(x0-10,-h);g.bezierCurveTo(x0-4,-h-22,x0+60,-h-30,54,-h-30);g.bezierCurveTo(x1-50,-h-30,x1+6,-h-22,x1+10,-h);g.quadraticCurveTo(54,-h-14,x0-10,-h);g.fill();
    /* name, in letters on the wall */
    g.fillStyle=css(N?P.teal:P.teal);g.font='800 15px Nunito,Inter,sans-serif';g.textAlign='left';g.textBaseline='middle';g.fillText('Fernhill Animal Clinic',-58,-111);
    /* the wide window: shelf, lamp, table */
    pill(g,-60,-98,148,62,15);g.save();g.clip();g.fillStyle=css(P.room);g.fillRect(-60,-98,148,62);g.fillStyle=css(P.glass,N?.55:.7);g.fillRect(-60,-98,148,30);
    pen(g,css(P.teal,.6),2);line(g,-52,-74,-14,-74);for(let i=0;i<6;i++){g.fillStyle=css(['#0e8a85','#ff9f6e','#ffffff','#f3c14b','#0e8a85','#ff9f6e'][i],.9);pill(g,-50+i*6.2,-75-8-i%3*2.4,4.8,8+i%3*2.4,1.4);g.fill()}
    g.restore();
    /* the path */
    g.fillStyle=css(P.wall,N?.18:.6);pill(g,94,-3,68,5,2.5);g.fill();
  };
  E.step=(dt,t)=>{const c=E.c,big=wideOn(E),lim=big?372:E.half-12;D.t=t;G.step(dt,c);SK.step(dt);R.step(dt);if(hg>0){const was=hg;hg-=dt;for(const q of [2.2,1.7,1.2])if(was>q&&hg<=q)fx.add(-4+(q-1.7)*22,-96,(q-1.7)*14,-26,{s:.85+(2.2-q)*.3,life:1.5})}if(big){PD.step(dt,t);RB.step(dt,t);BL.step(dt,t)}C.step(dt,E.half+30);fx.step(dt);sign_=max(0,sign_-dt*.7);D.happy=max(0,(D.happy||0)-dt);D.hop=0;
    FERN.forEach(([x,y,l],i)=>{const b=bend[i];if(c.on&&abs(c.x-x)<l+8&&c.y>y-l-8&&c.y<y+6)b.v+=clamp(c.vx,-500,500)*dt*.05;b.v+=(-b.x*70-b.v*4)*dt;b.x=clamp(b.x+b.v*dt,-.9,.9)});
    if(STILL.on&&D.mode!=='wait'){D.mode='wait';D.x=HX;D.dir=1;D.run=D.happy=0;O.held=0;O.in=1;O.rest=6;mouth();Y.forEach((q,i)=>{q.x=q.ox=O.x;q.y=q.oy=min(-1,O.y+3+i*4.6)})}
    /* the ball: thrown, it bounces and rolls */
    if(O.held||O.in){O.vx=O.vy=0}else{O.vy+=760*dt;O.x+=O.vx*dt;O.y+=O.vy*dt;if(O.y>-O.r){O.y=-O.r;if(abs(O.vy)>50)O.vy*=-.56;else O.vy=0;O.vx*=1-2*dt}if(O.x<-lim||O.x>lim){O.x=clamp(O.x,-lim,lim);O.vx*=-.6}O.a+=O.vx*dt/O.r}
    /* the dog: waits, chases, brings it back */
    const go=(to,v)=>{const d=to-D.x;D.dir=abs(d)>2?sign(d):D.dir;const m=min(abs(d),v*dt);D.x+=sign(d)*m;D.p+=m*.16;return abs(d)<3};D.run=0;
    if(D.mode==='chase'){if(O.held){D.dir=sign(O.x-D.x)||1;D.run=0}else{D.run=1;const q=O.x-sign(O.x-D.x)*17;if(go(q,170)&&O.y>-26){D.mode='back';O.in=1}}}
    else if(D.mode==='back'){D.run=1;if(go(HX,120)){D.mode='wait';D.dir=1;D.run=0;O.rest=6;D.happy=1.2}}
    else{idle+=dt;if(!O.held&&(O.rest-=dt)<0){O.rest=8;toss(90+rnd(floor(t))*(big?330:170),-230-rnd(floor(t),2)*110)}if(O.held)D.dir=sign(O.x-D.x)||1}
    D.look=O.held||D.mode==='chase'?clamp(-atan2(-(O.y+40),abs(O.x-D.x)+1)*.5,-.6,.3):0;
    D.jump=D.happy&&!D.run?abs(sin(t*9))*7*clamp(D.happy):0;if(O.in)mouth();
    /* a loose end of silk trails from it */
    Y[0].x=O.x;Y[0].y=O.y+3;for(let i=1;i<Y.length;i++){const q=Y[i],vx=(q.x-q.ox)*.94,vy=(q.y-q.oy)*.94;q.ox=q.x;q.oy=q.y;q.x+=vx;q.y+=vy+dt*dt*620}
    for(let k=0;k<4;k++)for(let i=1;i<Y.length;i++){const a=Y[i-1],b=Y[i],dx=b.x-a.x,dy=b.y-a.y,l=hypot(dx,dy)||1,e=(l-4.600)/l;if(i>1){a.x+=dx*e*.5;a.y+=dy*e*.5;b.x-=dx*e*.5;b.y-=dy*e*.5}else{b.x-=dx*e;b.y-=dy*e}if(b.y>-1)b.y=-1}};
  E.draw=(g,t)=>{const P=E.P,N=E.dark,c=E.c;if(wideOn(E))PD.draw(g,t);
    /* roof ferns, swaying */
    FERN.forEach(([x,y,l,n],i)=>{if(i>2)return;for(let k=0;k<n;k++)frond(g,x+(k-n/2)*2.4,y+2,l*(.78+rnd(k,i)*.3),(k/(n-1)-.5)*1.900,css(k%2?P.fern:P.fern2),bend[i].x+sin(t*.9+k+i)*.05)});
    /* inside: Dr. Reyes and a patient who watches you */
    g.save();pill(g,-60,-98,148,62,15);g.clip();if(N)glow(g,20,-90,90,'#fff2cc',.5);g.save();const hu=moment(hg,HUG,2,1.7);g.translate(28-hu*18.5,-14);g.rotate(-hu*.06);g.scale(.98,.98);const k=sin(t*1.2),lean=clamp(sin(t*.6)*3-1.6)*4*(1-hu)+hu*4;
    g.fillStyle='#ffffff';g.beginPath();g.moveTo(-11,-10);g.bezierCurveTo(-13,-40,-10,-50,-1,-51);g.bezierCurveTo(8,-50,11,-38,10,-10);g.fill();g.fillStyle='#0e8a85';poly(g,-3,-51,3,-51,0,-38);g.fill();pen(g,SKIN[1],4.6);line(g,-.5,-51,-1,-55);g.fillStyle=SKIN[1];dot(g,-2-lean*.4,-61,6.8,7.4);g.fill();dot(g,-8.6-lean*.4,-60,1.3);g.fill();g.save();g.translate(-2-lean*.4,-61);g.scale(-1,1);hair(g,{hair:'#241a1e',cut:'bob'},0,0);g.restore();pen(g,'#ffffff',5.4);g.beginPath();g.moveTo(-4,-45);g.quadraticCurveTo(-12,mix(-32,-40,hu),mix(-22-lean,-30,hu),-36+k);g.stroke();g.fillStyle=SKIN[1];dot(g,mix(-23-lean,-31,hu),-36+k,2.700);g.fill();pen(g,'#0f3b43',1.1);g.beginPath();g.moveTo(3,-50);g.bezierCurveTo(6,-40,-8,-38,-14,-34);g.stroke();g.restore();
    g.save();g.translate(-14,-44);g.scale(.8,.8);cat(g,0,0,1,{fur:'#959dac',chest:'#f6f7f9',dark:'#6c7485',ear:'#e9b9b4',eye:'#2f8b6c',nose:'#d8606a',whisk:'rgba(255,255,255,.9)'},t,c.on?[(c.x+14)/.8,(c.y+44)/.8]:[(O.x+14)/.8,(O.y+44)/.8],hu>.3?1.01:pet*7*abs(sin(t*9)),0);g.restore();
    /* one arm goes round the patient */
    if(hu>0){const x=mix(14,-24,hu),y=mix(-42,-54,hu)+sin(t*3)*.8;pen(g,'#dbe8e6',6.2);g.beginPath();g.moveTo(32-hu*18,-58);g.quadraticCurveTo(mix(26,-1,hu),-40,x,y);g.stroke();pen(g,'#ffffff',5);g.beginPath();g.moveTo(32-hu*18,-58);g.quadraticCurveTo(mix(26,-1,hu),-40,x,y);g.stroke();g.fillStyle=SKIN[1];dot(g,x-1,y,2.9);g.fill()}
    g.fillStyle='#0e8a85';pill(g,-44,-45,58,5,2.500);g.fill();g.fillStyle='#bfe3df';g.fillRect(-19,-40,6,10);
    g.fillStyle='rgba(255,255,255,.22)';poly(g,-40,-98,-22,-98,-52,-36,-70,-36);g.fill();poly(g,52,-98,60,-98,30,-36,22,-36);g.fill();g.restore();
    pen(g,css(N?P.teal:P.teal,N?.8:1),2.6);pill(g,-60,-98,148,62,15);g.stroke();
    /* the paw sign lights up when someone gets an answer */
    g.save();g.translate(163,-111);g.rotate(sin(t*8)*sign_*.2);const z=1+sign_*.16;g.scale(z,z);if(N||sign_)glow(g,0,0,34,P.teal,N?.4:.3*sign_);g.fillStyle=css(P.teal);dot(g,0,0,11.500);g.fill();g.fillStyle=css(N?P.deep:'#ffffff');paw(g,.92);g.restore();
    /* glass doors that slide apart */
    const o=C.open;g.fillStyle=css(N?P.lit:P.room);pill(g,101,-88,54,88,6);g.fill();if(o>.05||N)glow(g,128,-44,58,P.lit,N?.4+o*.2:.4*o);for(const q of [-1,1]){const x=q<0?101-o*19:128+o*19;g.save();g.beginPath();g.rect(98,-90,60,92);g.clip();g.fillStyle=css(P.glass,.86);g.fillRect(x+1,-86,26,86);pen(g,css(P.teal),2.2);g.strokeRect(x+1.5,-86,24.500,86);g.fillStyle=css(P.teal);pill(g,q<0?x+19:x+5,-50,2.6,15,1.3);g.fill();g.restore()}pen(g,css(P.teal),3);pill(g,100,-89,56,90,6);g.stroke();
    /* ferns on the ground */
    FERN.forEach(([x,y,l,n],i)=>{if(i<3)return;for(let k=0;k<n;k++)frond(g,x+(k-n/2)*2.4,y+1,l*(.78+rnd(k,i)*.3),(k/(n-1)-.5)*2.1,css(k%2?P.fern:P.fern2),bend[i].x+sin(t*.9+k+i)*.05,1.15)});
    C.draw(g,false);
    /* the ball and its loose end */
    const cy='#ff8a5c';pen(g,css(cy,.9),1.300);g.beginPath();g.moveTo(Y[0].x,Y[0].y);for(let i=1;i<Y.length-1;i++)g.quadraticCurveTo(Y[i].x,Y[i].y,(Y[i].x+Y[i+1].x)/2,(Y[i].y+Y[i+1].y)/2);g.stroke();
    const ball=(g,R)=>{g.rotate(O.a);g.fillStyle=cy;dot(g,0,0,R);g.fill();pen(g,'#ffd2b5',1.1);for(let i=-2;i<3;i++){g.beginPath();g.ellipse(0,0,R*.94,R*abs(i*.42)+.4,.5,0,PI);g.stroke()}pen(g,'#d9663a',1);for(let i=0;i<3;i++){g.beginPath();g.ellipse(0,0,R*.3*i+.4,R*.94,-.7,-PI/2,PI/2);g.stroke()}};dog(g,D.x,-(D.jump||0),D.dir,{fur:'#e6ae74',dark:'#c98c54',patch:'#a9693a',collar:css(P.teal)},D.p,D.run,t,D.happy>0||D.mode!=='wait'||O.held,D.look,O.in?g=>ball(g,O.r):null);
    if(!O.in){g.save();g.translate(O.x,O.y);ball(g,O.r*(O.held?1.25:1));g.restore()}
    if(wideOn(E)){RB.draw(g,t);}fx.draw(g,(g,q)=>heart(g,css('#ff8a5c'),.9*q.s));G.draw(g,t,1);C.draw(g,true);R.draw(g)};
  E.high=SK;E.behind=(g,t)=>{if(wideOn(E)){const P=E.P;g.save();g.beginPath();g.rect(-E.half-140,-300,E.half*2+280,300);g.clip();g.fillStyle=css(P.far);dot(g,-520,40,260,156);g.fill();dot(g,560,40,260,140);g.fill();g.fillStyle=css(P.far2);g.restore();BL.draw(g,t)}G.draw(g,t,0)};
  E.toy=k=>k==='dog'?[D.x-4,-26]:[O.x,O.y];
  E.hit=(x,y)=>{
    if(hypot(x-O.x,y-O.y)<24)return{grab(){O.held=1;O.in=0;D.mode='chase';O.x=x;O.y=min(y,-8)},move(X,Y){O.x=clamp(X,-E.half+8,E.half-8);O.y=min(Y,-O.r)},drop(vx,vy){O.held=0;O.vx=clamp(vx,-620,620);O.vy=clamp(vy,-620,400);D.mode='chase'},tap(){O.held=0;toss((rnd(x)-.3)*260,-300)}};
    const who=C.hit(x,y)||R.hit(x,y);if(who)return who;
    if(hypot(x-D.x,y+26)<32)return{tap(){D.happy=1.8;for(let i=0;i<3;i++)fx.add(D.x+D.dir*18+i*7,-58,(i-1)*12,-34,{s:.8+i*.15,life:1.4})}};
    if(abs(x-27)<17&&y<-38&&y>-98)return{tap(){hg=begin(HUG)}};
    if(abs(x+10)<26&&y<-38&&y>-98)return{tap(){pet=1;setTimeout(()=>pet=0,900);fx.add(-6,-92,3,-30,{s:.9,life:1.3})}};
    if(hypot(x-163,y+111)<17)return{tap(){sign_=1}};
    if(abs(x-128)<30&&y<0&&y>-92)return{tap(){C.call(E.half);sign_=.6}};
    for(let i=0;i<FERN.length;i++){const [a,b,l]=FERN[i];if(abs(x-a)<l*.8&&y>b-l&&y<b+4)return{tap(){bend[i].v+=9;setTimeout(()=>bend[i].v-=5,300)}}}
    return(wideOn(E)&&(RB.hit(x,y)||PD.hit(x,y)||BL.hit(x,y)))||G.hit(x,y)||SK.hit(x,y)};
  E.C=C;return E;
}

/* Your own: type a business, and a shop is built on the street with its name, look and answers */
const ICON={bread:'M4.500 14c-1.500-1-1.500-5 1.500-6.500c3-1.500 9-1.500 12 0c3 1.500 3 5.500 1.500 6.500v4.500h-15zM9 8.500l1.500 3M13 8l1.500 3.500',cup:'M5 8h11v6a4.500 4.500 0 0 1-4.500 4.500h-2A4.500 4.500 0 0 1 5 14zM16 9.500h1.500a2.500 2.500 0 0 1 0 5H16M8.500 5.500c0-1 1-1 1-2M12 5.500c0-1 1-1 1-2',cake:'M4.500 19h15v-7h-15zM4.500 14.500c2 2 3-1 5 0s3 1 5 0s3 1 5 0M12 12V8.500M12 6.500v-1',flower:'M12 11.500a2.300 2.300 0 1 0 0-.01M12 9.200c-2-4 2-4 0 0M14.200 11c4-2 4 2 0 .5M12 13.700c2 4-2 4 0 0M9.800 11.500c-4 2-4-2 0-.5M12 14v7M12 18c2-2 4-2 5-1',pot:'M7 13h10l-1.500 7h-7zM12 13V8M12 9c-3 0-4-2-4-4c3 0 4 2 4 4M12 10c3 0 4-2 4-4c-3 0-4 2-4 4',wheel:'M12 19a7 7 0 1 0 0-14a7 7 0 0 0 0 14M12 5v14M5 12h14M7 7l10 10M17 7L7 17',bike:'M6 18.500a3.500 3.500 0 1 0 0-7a3.500 3.500 0 0 0 0 7M18 18.500a3.500 3.500 0 1 0 0-7a3.500 3.500 0 0 0 0 7M6 15l4-7h5l3 7M10 8l3 7H6M15 8l-2 7M9 6h2.500M15 8V5.500h2',scissors:'M8.800 15.600L19 4.500M15.200 15.600L5 4.500M9.300 17.700a2.600 2.600 0 1 1-5.200 0a2.600 2.600 0 0 1 5.200 0M19.900 17.700a2.600 2.600 0 1 1-5.200 0a2.600 2.600 0 0 1 5.200 0',mirror:'M12 15a5.500 5.500 0 1 0 0-11a5.500 5.500 0 0 0 0 11M12 15v5M9 20h6M9.500 8.500l2-2',bone:'M7.500 10.500a2 2 0 1 1 1.500-3a2 2 0 1 1 1 3l4 4a2 2 0 1 1 3 1a2 2 0 1 1-3 1.500a2 2 0 0 1-.5-3l-4-4z',cat:'M6 20V9l-.5-4L9 7.500h6L18.500 5L18 9v11zM10 12v.5M14 12v.5M11 15.500h2',note:'M9 17.500V5.500l10-2v12M9 17.500a2.600 2.600 0 1 1-5.200 0a2.600 2.600 0 0 1 5.200 0M19 15.500a2.600 2.600 0 1 1-5.200 0a2.600 2.600 0 0 1 5.200 0',book:'M5 5h5.500c1 0 1.500.5 1.500 1.500V19c0-1-.5-1.500-1.500-1.500H5zM19 5h-5.500c-1 0-1.500.5-1.500 1.500V19c0-1 .5-1.500 1.500-1.500H19z',shirt:'M8 4.500L4 7l1.500 3.500L7.500 10v9.500h9V10l2 .5L20 7l-4-2.500c-1 2-7 2-8 0',bag:'M5.500 8.500h13l1 11.500h-15zM8.800 11V7.200a3.200 3.200 0 0 1 6.400 0V11',weight:'M4 9.500v5M6.500 7.500v9M17.500 7.500v9M20 9.500v5M6.500 12h11',mat:'M5 18h14M12 5.500a1.500 1.500 0 1 0 0-.01M12 8v5M12 9.500L7.500 12M12 9.500l4.500 2.500M12 13l-5 3.500h10z',tooth:'M8 4.500c-3 0-4 3-3 6c1 2.500 1 8 2.800 8.500c1.700.3 1.700-5 4.200-5s2.500 5.300 4.200 5C18 18.500 18 13 19 10.500c1-3 0-6-3-6c-2 0-2 1-4 1s-2-1-4-1',plus:'M9.500 4.500h5v5h5v5h-5v5h-5v-5h-5v-5h5z',doc:'M7 4h7l4 4v12H7zM14 4v4h4M9.500 12.500h6M9.500 16h6',scale:'M12 4.500v15M8 19.500h8M5 7.500h14M5 7.500L2.800 13h4.400zM19 7.500L16.800 13h4.400z',camera:'M4 8h4l1.500-2.500h5L16 8h4v11H4zM12 16.500a3.200 3.200 0 1 0 0-6.400a3.200 3.200 0 0 0 0 6.400',wrench:'M14.500 4.500a4.500 4.500 0 0 0-3.800 6.700L4.500 17.500l2 2l6.300-6.300a4.500 4.500 0 0 0 6.200-5.500l-2.700 2.700l-2.500-.7l-.7-2.500z',drop:'M12 4c4 5 5.500 7.500 5.500 10a5.500 5.500 0 0 1-11 0c0-2.500 1.500-5 5.500-10',apple:'M12 8c-6-3-8 2-6.500 6.500c1.500 4.500 4 6 6.500 4.500c2.500 1.500 5 0 6.500-4.500C20 10 18 5 12 8M12 8c0-2 1-3.500 2.500-4',carrot:'M14 10c-3-3-6 0-9.500 9.500C14 16 17 13 14 10M14 10l4-4M15 6.500l-.5 3M17.500 9.500l-3 .5M9 13l1.500 1.500',bed:'M4 18V7M4 15h16v3M20 15v-2.500a3 3 0 0 0-3-3h-6V15M7.500 12.500a1.500 1.500 0 1 0 0-.01',key:'M8.500 14a4 4 0 1 0 0-8a4 4 0 0 0 0 8M11.500 12.500L19 20M16.500 17.500l2-2',palette:'M12 4a8 8 0 1 0 0 16c2 0 1.500-2 1-3s0-2.500 2-2.500h2.500c2 0 2.500-2 2.500-3C20 7 16.500 4 12 4M8 10v.5M12 8v.5M16 10v.5M8 14.500v.5',star:'M12 4.500l2.300 4.900l5.200.7l-3.800 3.700l1 5.300L12 16.500l-4.700 2.600l1-5.300l-3.800-3.700l5.200-.7z',glass:'M7 4h10c0 5-1.500 8-5 8s-5-3-5-8M12 12v7M8.500 19h7',plate:'M12 19a7 7 0 1 0 0-14a7 7 0 0 0 0 14M12 16a4 4 0 1 0 0-8a4 4 0 0 0 0 8'};
/* match, plain name, wall, trim, awning, door, lettering, window, what a customer asks and hears */
const TRADE=[
  [/baker|bread|cake|pastr|cookie|donut/,'Bakery','#f7dcc0','#8a4b2d','#e2725b','#5c3a2e','i',['bread','cake','bread'],['Any sourdough left?','Six loaves. I’ll hold one for you.'],['Can you do a cake for Saturday?','Yes. How many people is it for?']],
  [/caf|coffee|\btea\b|espresso/,'Coffee','#e9e2d6','#3d2f2a','#4b7a68','#2f4a40','s',['cup','cake','cup'],['Do you have oat milk?','Always. Want your order started?'],['Is there Wi-Fi?','Yes, and plugs by the window.']],
  [/restaurant|pizza|sushi|taco|bistro|\bbar\b|kitchen|diner|grill|noodle|ramen|catering|food/,'Kitchen','#c9473c','#3a1719','#ffe1b8','#2f1a1c','i',['plate','glass','plate'],['Table for two at 8?','It’s yours. See you at 8.'],['Anything without nuts?','Five dishes. Here’s the list.']],
  [/flor|flower|plant|garden|nursery/,'Flowers','#dcebd9','#355c45','#f3a6b5','#2f5b46','i',['flower','pot','flower'],['Something for my mom, around $40?','Peonies, wrapped, for $38.'],['Can you deliver Friday?','Yes, before noon.']],
  [/\bbike|bicycl|cycl|scooter|skate/,'Bikes','#cfe0ee','#22395c','#f2b134','#22395c','b',['wheel','bike','wrench'],['Can you fix a flat today?','Yes. Bring it in by 4.'],['Is my bike ready?','Ready since noon. Come by any time.']],
  [/\bvet\b|\bpets?\b|\bdogs?\b|\bcats?\b|animal|puppy|kennel/,'Pets','#cdeae4','#175a55','#ff9f6e','#175a55','b',['cat','bone','cat'],['Is Biscuit due for shots?','In May. I’ll remind you.'],['Do you take walk-ins?','Yes, until 5 today.']],
  [/hair|barber|salon|\bnails?\b|beauty|\bspa\b|lash|brow|groom/,'Studio','#f0d6e2','#5b2745','#8f4a78','#4a2039','i',['scissors','mirror','scissors'],['Can you fit me in Thursday?','4:30 is free. Want it?'],['Who did my last cut?','Priya. She’s in on Saturday.']],
  [/piano|music|guitar|cello|violin|sing|drum|choir|band\b|\bdj\b/,'Music','#ddd6f3','#35276b','#6f58c9','#2d2159','i',['note','note','note'],['Do you teach beginners?','Every day. The first lesson is free.'],['Can we move Thursday?','Moved to Friday at 4:30.']],
  [/tutor|teach|school|lesson|class|course|coach|daycare|math/,'School','#ffe7b5','#6b4a12','#3f7fd0','#28527f','s',['book','star','book'],['Do you teach algebra?','Yes. The first session is free.'],['What’s due this week?','Pages 40 to 44, by Friday.']],
  [/book|library|paper|stationer|comic|print/,'Books','#d9d3c4','#2f3a34','#9c3d3d','#2f3a34','i',['book','book','book'],['Is the new Ferrante in?','Two copies. I’ll keep one back.'],['When’s book club?','Tuesday at 7. There’s room.']],
  [/cloth|fashion|boutique|\bshoe|jewel|dress|tailor|vintage|thrift/,'Boutique','#f3e9e4','#4a3b46','#c98b9b','#4a3b46','i',['shirt','bag','shirt'],['Do you have this in a medium?','One left. I’ll hold it.'],['Can I return a sale item?','Yes, within 14 days.']],
  [/gym|yoga|fitness|pilates|train|boxing|martial|dance|climb/,'Gym','#d5dbe6','#1f2733','#ff6b4a','#1f2733','b',['weight','mat','weight'],['Any space in the 7 am class?','One spot. It’s yours.'],['Can I pause my plan?','Yes. It’s paused until March.']],
  [/dentist|dental|doctor|clinic|therap|physio|massage|chiro|optic|health|medical/,'Clinic','#dcebf7','#1f4d73','#7fc4d8','#1f4d73','s',['tooth','plus','tooth'],['Do you take my insurance?','Most plans. Which one is yours?'],['Can I come earlier?','9:15 just opened up. Take it?']],
  [/law|legal|account|tax|bookkeep|insur|financ|consult|notary|real estate|realtor|agency|marketing/,'Office','#e3e4ea','#26304a','#8794b8','#26304a','s',['doc','scale','doc'],['What do you need from me?','Three documents. Here’s the list.'],['Can we talk this week?','Thursday at 10 is open.']],
  [/photo|video|film|\bart\b|artist|paint|design|gallery|potter|ceramic|tattoo|craft/,'Studio','#ece4da','#34302c','#e0a33a','#34302c','i',['camera','palette','camera'],['Are you free on June 12?','Yes. Want me to pencil you in?'],['When are my photos ready?','Monday. You’ll get a link.']],
  [/plumb|electric|repair|handy|clean|roof|hvac|garage|\bcars?\b|\bauto|mechanic|mov(?:er|ing)|landscap|lawn|construct|contractor|carpent|locksmith/,'Repairs','#d7e1d2','#2d4030','#f0a040','#2d4030','b',['wrench','drop','key'],['My sink is leaking.','I can send someone at 2. OK?'],['What does a visit cost?','$95, and it comes off the job.']],
  [/hotel|inn\b|hostel|b&b|airbnb|apartment|rental|cabin|camp/,'Hotel','#f1e3cf','#51324a','#51324a','#6b3f55','i',['bed','key','bed'],['Can I check in early?','Your room is ready at 1.'],['Is breakfast included?','Yes, from 7 to 10.']],
  [/farm|grocer|market|butcher|cheese|fruit|deli|wine|brew|honey/,'Market','#e6efc9','#3f5426','#d9573f','#3f5426','i',['apple','carrot','apple'],['Are the peaches in?','This morning. Still warm.'],['Can I get a box each week?','Yes. Which day suits you?']],
  [/./,'Shop','#e2e6f5','#2b3563','#ff8f7a','#2b3563','s',['bag','star','bag'],['Are you open today?','Until 6. Anything I can hold for you?'],['Do you ship?','Yes, it takes two days.']]];
function hash(s){let h=2166136261;for(const c of s.toLowerCase())h=Math.imul(h^c.charCodeAt(0),16777619);return h>>>0}
const cap=s=>s?s[0].toUpperCase()+s.slice(1):s;
function business(text){
  const s=text.trim().replace(/[.!]+$/,''),l=s.toLowerCase(),T=TRADE.find(t=>t[0].test(l));let m,name='';
  if(m=s.match(/\b(?:called|named)\s+["“]?([^"”,]+)/i))name=m[1];else if(m=s.match(/^([^,]{2,24}),\s*(?:a|an|the|my|our|we)\b/i))name=m[1];
  else if((m=s.match(/(?:^|\s)((?:(?:[A-Z][\w'’&]*|&)\s?){1,5})/g)||[]).length){const c=m.map(v=>v.trim()).filter(v=>!/^(?:I|We|My|A|An|The|Our)$/.test(v)&&!(s.startsWith(v)&&v.split(' ').length===1&&s.split(' ').length>1));name=c.sort((a,b)=>b.length-a.length)[0]||''}
  if(!name&&(m=s.match(/\bteach\s+(\w+)/i)))name=m[1]+' lessons';
  if(!name)name=s.replace(/^(?:i|we)(?:'m|’m| am| are| run| own| have| do| sell| make| teach| fix)?\s+/i,'').replace(/^(?:a|an|the|my|our|small|little)\s+/i,'').replace(/^(?:a|an|small|little)\s+/i,'');
  name=cap(name.replace(/^(?:I|We)\s+/,'').trim()).slice(0,24)||T[1];const H=hash(s);
  return{text:s,name,trade:T,wall:rgb(T[2]),trim:rgb(T[3]),awn:rgb(T[4]),door:rgb(T[5]),face:T[6],icons:T[7],qa:[T[8],T[9]],top:H%4,win:2+H%2,scal:(H>>3)%2,flip:(H>>5)%2,k:0,b:0,tag:T[1]};
}
function mine(text){
  const s=business(text),mk=n=>{const q=n?lerpc(s.trim,[12,16,38],.72):lerpc(s.wall,[255,255,255],.45),d=n?lerpc(s.trim,[12,16,38],.5):lerpc(s.wall,[255,255,255],.82);return{sky:q,low:d,ground:n?lerpc(q,[0,0,0],.25):lerpc(s.wall,s.trim,.14),floor:n?lerpc(q,[0,0,0],.4):lerpc(s.wall,s.trim,.2),ink:n?[255,250,240]:s.trim,far:n?lerpc(q,[255,255,255],.05):lerpc(q,s.trim,.07),sun:n?[255,240,200]:[255,255,255],leaf:[79,150,110],leaf2:[120,184,134],lit:'#ffd98a'}};
  const E={id:'mine',name:s.name,who:s.name,pal:[mk(0),mk(1)],ink:[css(s.trim),css(lerpc(s.awn,[255,255,255],.3))],say:{x:0,y:-190,top:-232},door:s.flip?-79:79,qa:s.qa.map(q=>[text,q[1],q[0]]),bell:0,biz:s,staff:{x:s.flip?79:-60,y:-46,cap:'you write in',who:'You, the owner',q:'Is anything waiting for me?',a:'A customer asked about a refund. Want to join that chat?'}};
  const C=crew([{top:css(s.awn),leg:'#2f3550',hair:'#2a1c18',skin:SKIN[1],cut:'bun',prop:'bag',bag:css(s.trim)},{top:'#4f7fd0',leg:'#33303f',hair:'#8a5a34',skin:SKIN[0],cut:'short',hem:-26},{top:'#f3c14b',leg:'#2f3550',hair:'#15131c',skin:SKIN[4],cut:'curl'}],E.door,2,6),B=flier({body:css(s.awn),belly:'#fff3df',wing:css(lerpc(s.awn,s.trim,.4)),beak:'#ffb01f',leg:'#6b4a3a'},()=>[[-60,-182-(s.top===1?6:0)],[-190,0,1],[168,-102],[196,0,1]]),paths={};
  const ph=(b,a,z)=>smooth((b-a)/(z-a)),spring=u=>u>=1?1:1-cos(u*PI*2.200)*exp(-u*5)*(1-u);let lamp=1;s.b=0;
  const G=grove(E,h=>h>345?[{x:-190},{x:-330,s:1.2},{x:-480,s:1.05},{x:-630,s:1.3},{x:270,s:1.15},{x:420,s:1.3},{x:560,s:1.05},{x:668,s:1.25},{k:'bush',x:-262,y:-12,r:17,layer:1},{k:'bush',x:346,y:-13,r:18,layer:1}]:[{x:-176,s:.84}],()=>({leaf:E.P.leaf,leaf2:E.P.leaf2,trunk:'#7a5a44'})),SK=sky(E,4),R=rider(E,{k:'box',load:css(s.trim),bike:css(s.awn),top:'#4f7fd0',leg:'#2f3550',hair:'#15131c',skin:SKIN[2],cut:'short'},0),
    TN=town(E,h=>Array.from({length:Math.ceil((h+60)/34)},(_,i)=>[-h-60+i*68,56+rnd(i,4)*84,50,i%3?2:1]),()=>{const P=E.P,N=E.dark;return{wall:P.far,off:lerpc(col(P.far),col(P.ink),.06),lit:lerpc(col(P.far),col('#ffd98a'),N?.8:.9),who:s.trim,r:3}});
  function shop(g,s,foc,t){
    const b=s.b,mute=c=>lerpc(c,E.dark?[17,24,52]:[235,241,253],(1-foc)*.62),wall=mute(E.dark?lerpc(s.wall,s.trim,.34):s.wall),trim=mute(s.trim),awn=mute(s.awn),door=mute(s.door),wh=mute([255,253,248]),lit=E.dark?1:.35;
    const W=248,x0=-W/2,H=(s.top===0?168:178)*spring(ph(b,0,.3)),f=s.flip?-1:1,fx=(x,w)=>f>0?x:-x-w;
    if(b<=0)return;g.save();g.lineJoin='round';
    g.fillStyle=css([20,30,70],.1);g.beginPath();g.ellipse(0,3,W*.56*ph(b,0,.3),6,0,0,TAU);g.fill();
    /* the front, with one of four roof lines */
    g.fillStyle=css(wall);g.beginPath();g.moveTo(x0,0);g.lineTo(x0,-H);
    if(s.top===0){g.lineTo(x0-9,-H);g.lineTo(0,-H-46*ph(b,.15,.35));g.lineTo(-x0+9,-H)}else if(s.top===2)g.quadraticCurveTo(0,-H-44*ph(b,.15,.35),-x0,-H);else if(s.top===3){const u=22*ph(b,.15,.35);g.lineTo(x0+46,-H);g.lineTo(x0+46,-H-u);g.lineTo(-x0-46,-H-u);g.lineTo(-x0-46,-H)}
    g.lineTo(-x0,-H);g.lineTo(-x0,0);g.fill();
    g.fillStyle=css(trim,.92);if(s.top===1){g.fillRect(x0-7,-H-7,W+14,9);g.fillRect(x0-3,-H+4,W+6,2.500)}else if(s.top===0){g.strokeStyle=css(trim);g.lineWidth=6;g.beginPath();g.moveTo(x0-10,-H);g.lineTo(0,-H-46*ph(b,.15,.35));g.lineTo(-x0+10,-H);g.stroke()}else{g.fillRect(x0-4,-H-1,W+8,3)}
    /* a few faint courses of brick */
    g.strokeStyle=css(trim,.09);g.lineWidth=1;for(let i=0;i<34;i++){const x=x0+8+rnd(i,s.name.length)*(W-34),y=-8-rnd(i,5)*(H-14);g.strokeRect(x,y,15,6)}
    if(b>.26){/* upstairs windows, with the light on */
      const u=ph(b,.26,.42),n=s.win;for(let i=0;i<n;i++){const w=30,x=(i-(n-1)/2)*(W/(n+.35))-w/2,y=-H+(s.top===0?8:14);g.globalAlpha=u;g.fillStyle=css(lerpc(mute(rgb('#bcd6ee')),rgb('#ffd98a'),lit*(rnd(i,s.name.length+2)>.35?1:.15)));pill(g,x,y,w,34*u,s.scal?15:3);g.fill();g.strokeStyle=css(wh);g.lineWidth=2.400;g.stroke();g.beginPath();g.moveTo(x+w/2,y);g.lineTo(x+w/2,y+34*u);g.moveTo(x,y+18*u);g.lineTo(x+w,y+18*u);g.lineWidth=1.400;g.stroke();g.globalAlpha=1}}
    if(b>.34){/* the window and what is in it */
      const u=ph(b,.34,.5),wx=fx(x0+16,142),w=142,y=-74;g.globalAlpha=u;g.fillStyle=css(lerpc(mute(rgb('#dcebf7')),rgb('#ffe2a0'),lit*.8));g.fillRect(wx,y,w,58);g.fillStyle='rgba(255,255,255,.3)';g.beginPath();g.moveTo(wx+12,y);g.lineTo(wx+34,y);g.lineTo(wx+8,y+58);g.lineTo(wx,y+58);g.lineTo(wx,y+30);g.fill();
      s.icons.forEach((ic,i)=>{const v=spring(ph(b,.5+i*.05,.72+i*.05));if(v<=0)return;const p=paths[ic]||(paths[ic]=new Path2D(ICON[ic])),z=1.620*v,cx=wx+w*(.2+i*.3),cy=y+31+(1-v)*14+sin(t*1.300+i*2)*.6*foc;g.save();g.translate(cx,cy);g.rotate(sin(t*.9+i)*.02*foc);g.scale(z,z);g.translate(-12,-12);g.fillStyle=css(i===1?awn:trim,.16);g.fill(p);g.strokeStyle=css(i===1?lerpc(awn,trim,.35):trim);g.lineWidth=1.300;g.lineCap='round';g.stroke(p);g.restore()});
      g.globalAlpha=u;g.strokeStyle=css(trim);g.lineWidth=4;g.strokeRect(wx,y,w,58);g.fillStyle=css(trim);g.fillRect(wx-4,y+57,w+8,6);g.fillStyle=css(lerpc(wall,trim,.16));g.fillRect(wx,-11,w,11);
      /* the door */
      const dx=fx(x0+178,50),dw=50;g.fillStyle=css(door);pill(g,dx,-80*u,dw,80*u+4,s.scal?24:4);g.fill();g.fillStyle=css(lerpc(mute(rgb('#cfe2f2')),rgb('#ffe2a0'),lit));pill(g,dx+9,-71*u,dw-18,35*u,s.scal?15:2);g.fill();g.fillStyle='#f2cf7c';g.beginPath();g.arc(dx+(f>0?9:dw-9),-29,2.600,0,TAU);g.fill();g.fillStyle=css(lerpc(trim,[255,255,255],.55));g.fillRect(dx-6,-3,dw+12,5);
      g.save();g.translate(dx+dw/2,-62*u);g.rotate(sin(t*13)*E.bell*.12);g.strokeStyle=css(trim,.7);g.lineWidth=.8;g.beginPath();g.moveTo(0,-4);g.lineTo(-9,4);g.moveTo(0,-4);g.lineTo(9,4);g.stroke();g.fillStyle='#fffdf6';pill(g,-14,4,28,12,3);g.fill();g.fillStyle='#1f8a57';g.font=`700 7.500px ${SANS}`;g.textAlign='center';g.textBaseline='middle';g.fillText('OPEN',0,10.500);g.restore();g.globalAlpha=1}
    if(b>.42){/* the awning rolls down */
      const u=ph(b,.42,.6),n=11,aw=W+6,h=22*u,y=-101;for(let i=0;i<n;i++){const x=x0-3+i*aw/n,w=aw/n+.4;g.fillStyle=css(i%2?wh:awn);g.beginPath();g.moveTo(x+(i<n/2?1:0),y);g.lineTo(x+w,y);g.lineTo(x+w,y+h);if(s.scal)g.arc(x+w/2,y+h,w/2,0,PI);else{g.lineTo(x+w/2,y+h+8*u);g.lineTo(x,y+h)}g.closePath();g.fill()}g.fillStyle='rgba(20,20,60,.10)';g.fillRect(x0-3,y+h-3,aw,3);g.fillStyle='rgba(20,20,60,.12)';g.fillRect(x0,y+h+8,W,5*u)}
    if(b>.55){/* the sign, painted letter by letter */
      const u=ph(b,.55,.66),y=-123,w=W-10;g.globalAlpha=u;g.fillStyle=css(trim);pill(g,-w/2,y-13,w,26,s.scal?13:3);g.fill();g.strokeStyle=css(lerpc(awn,[255,240,200],.5),.8);g.lineWidth=1;pill(g,-w/2+3,y-10,w-6,20,s.scal?10:2);g.stroke();let fs=21;const F=z=>s.face==='i'?`italic 400 ${z*1.150}px ${SERIF}`:s.face==='b'?`700 ${z*.82}px ${SANS}`:`400 ${z*1.150}px ${SERIF}`;g.font=F(fs);while(g.measureText(s.name).width>w-26&&fs>9)g.font=F(fs-=1);const n=round(s.name.length*ph(b,.62,.9)),full=g.measureText(s.name).width;g.textAlign='left';g.textBaseline='middle';g.fillStyle='#fff8e6';g.fillText(s.name.slice(0,n),-full/2,y+1);g.globalAlpha=1}
    g.restore();
  }
  E.headline=['Your front desk answers',s.name.length<=14?`while you run ${s.name}.`:'while you work.'];E.start=()=>{B.x=-190;C.add('in',E.half,-180)};E.react=()=>{E.bell=1;C.call(E.half)};E.build=()=>{s.b=1};
  E.back=()=>{};
  E.step=(dt,t)=>{if(s.b<1)s.b=min(1,s.b+dt*.62);E.bell*=exp(-dt*2);G.step(dt,E.c);TN.step(dt,t);SK.step(dt);R.step(dt);C.step(dt,E.half+30);B.step(dt,t)};
  E.draw=(g,t)=>{const P=E.P,N=E.dark;shop(g,s,1,t);
    pen(g,css(s.trim),3);line(g,168,0,168,-92);if(lamp)glow(g,168,-98,N?70:44,'#ffd98a',N?.5:.4);g.fillStyle=lamp?'#ffe2a0':'#e8e4da';dot(g,168,-98,7.500);g.fill();
    C.draw(g,false);B.draw(g,t);G.draw(g,t,1);C.draw(g,true);R.draw(g)};
  E.high=SK;E.behind=(g,t)=>{TN.draw(g);G.draw(g,t,0)};
  E.hit=(x,y)=>B.hit(x,y)?{tap(){B.go()}}:C.hit(x,y)||R.hit(x,y)||(hypot(x-168,y+98)<24?{tap(){lamp^=1}}:abs(x-E.door)<26&&y<0&&y>-84?{tap(){C.call(E.half);E.bell=1}}:abs(x)<124&&y<0&&y>-176?{tap(){E.bell=1;E.again?.()}}:G.hit(x,y)||TN.hit(x,y)||SK.hit(x,y));
  return E;
}
const NUM={one:1,two:2,three:3,four:4,five:5,six:6,seven:7,eight:8,nine:9,ten:10,eleven:11,twelve:12,couple:2,pair:2,dozen:12};
const DAYS=['Sunday','Monday','Tuesday','Wednesday','Thursday','Friday','Saturday'];
/* ===================== the street ===================== */
const hero=$('.hero'),cv=$('#street');
if(hero&&cv){
  const g=cv.getContext('2d'),first=$('.first'),form=$('#s-f'),inp=$('#s-in'),ghost=$('#s-g'),bubs=$('#s-b'),live=$('#s-out'),box=$('.draw'),back=$('.counter'),lotsEl=$('.lots'),nav=$('.nav'),h1=$('.first h1');
  const AIR=flock(),ORB=orb();
  const MUS=music(),RES=resto(),VET=vet(),CY=[MUS,RES,VET],all=new Set(CY);
  MUS.about=/lesson|music|concert|interview|\bpress\b|(?:next|the|a) show\b|\bshows\b|practi[cs]e|instrument|guitar|piano|violin|juniper|perform/;RES.about=/\bai\b|\bassistant\b|chatgpt|\btable\b|dinner|lunch|\bmenu\b|pizza|margherita|gluten|allerg|vegan|vegetarian|\beat\b|wine|risotto|burrata|party of|people|reserv|pick ?up|takeout|food|dessert/;VET.about=/\bvet\b|\bshots?\b|vaccin|\bdogs?\b|\bcats?\b|puppy|kitten|rabbit|\bpets?\b|\bpaw|limp|booster|check-?up|chocolate|flea|reyes|hamster|guinea|bird\b|parrot/;
  const reduced=()=>calm.matches,rest=ms=>new Promise(r=>setTimeout(r,reduced()?0:ms));
  /* which business stands where: they repeat in order, for as long as someone keeps walking */
  const lots=new Map([[0,MUS]]),turn=(e,d)=>CY[((e.id==='mine'?e.after:CY.indexOf(e))+d+CY.length)%CY.length];
  const lot=i=>{if(!lots.has(i))lots.set(i,lots.has(i-1)?turn(lots.get(i-1),1):lots.has(i+1)?turn(lots.get(i+1),-1):MUS);return lots.get(i)};
  let w=0,h=0,dpr=0,X=0,Y=0,sc=1,gap=400,dark=false,small=false,ux=0,uy=0,uz=0,sx0=0,sx1=0,sy0=0,cam=0,at=0,mo=null,on=false,seen=false,id=0,last=0,t=0,run=0,busy=false,quietTill=0,shown=0,swept=0;
  const ptr={on:false,x:0,y:0,vx:0,vy:0};

  /* ---------- the silk: it belongs to the street, so it travels with the words ---------- */
  /* One long ribbon. Under each business's line it is drawn tight; in the open stretch between two
   * businesses it falls in a long wave, opens out wide and turns over, then gathers again under the next line.
   * There are M points to a business, and point i stands at i/M-.6 along the street from `base`. The waves fit a whole
 * number of times into M, so the silk has the same shape at every business; `flow` is its own clock, at 0 while it is still */
  const M=100,N=221,T=silk(N,{k:430,hold:18}),wide=new Float32Array(N);let base=null,air=0,was=0,flow=0;
  const place=i=>i/M-.6;
  function lay(){
    const i0=floor(cam+1e-6);if(i0!==base){if(base!==null){const d=(i0-base)*M;for(const a of [T.dx,T.dy,T.vx,T.vy]){const c=a.slice();for(let i=0;i<N;i++)a[i]=i+d>=0&&i+d<N?c[i+d]:0}T.grab=null}base=i0}
    const len=uz-ux,open=gap-len,drop=min(small?64:150,(Y-uy)*.34),W=small?26:62,S=(1+air*.7)*W;
    for(let i=0;i<N;i++){const p=place(i),k=floor(p+(X-ux)/gap),l=X+(p-k)*gap,sx=X+(base+p-cam)*gap;
      if(l<=uz){T.bx[i]=sx;T.by[i]=uy;wide[i]=0;continue}
      const v=(l-uz)/open,e=sin(v*PI);
      T.bx[i]=sx;T.by[i]=uy+drop*e*e*(small?1:.74-.36*cos(v*TAU*2)+.12*sin(v*TAU))+sin(i*TAU*.03-flow*.9)*(2+air*9)*e;wide[i]=e**1.5*S}
  }
  const caret=x=>clamp(round(((x-X)/gap+cam-base+.6)*M),1,N-2);
  const tap=(x,f=80)=>{if(!reduced()&&!still1())T.poke(caret(x),0,f,small?6:4)};
  function thread(ink){const q=dark?.92:.85,G=g.createLinearGradient(0,0,w,0),b=dark?'#8ea6ff':'#2f5bff';G.addColorStop(0,css(b,q));G.addColorStop(small?.5:.42,css(ink,q));G.addColorStop(1,css(ink,q));pen(g,G,1);
    const f=x=>((x-X)/gap+cam-base+.6)*M,a=max(0,floor(f(-150))),z=min(N,ceil(f(w+150)));
    /* strands sit above and below each other, so the ribbon can bend sharply and never knots */
    const m=5,tight=small?2.8:3.6;for(let j=0;j<m;j++){const o=j/(m-1)*2-1,y=i=>T.y[i]+wide[i]*o*cos(i*TAU*.01+flow*.4+o*.5)+o*tight;let lx=T.x[a],ly=y(a);g.beginPath();g.moveTo(lx,ly);for(let i=a+1;i<z;i++){const x=T.x[i],v=y(i);g.quadraticCurveTo(lx,ly,(lx+x)/2,(ly+v)/2);lx=x;ly=v}g.lineTo(lx,ly);g.stroke()}
    /* the edge of the street */
    pen(g,css(ink,dark?.6:.5),1.6);line(g,-4,Y,w+4,Y)}

  /* ---------- size ---------- */
  function size(){
    const a=cv.getBoundingClientRect(),f=form.getBoundingClientRect(),b=box.getBoundingClientRect();if(!f.width||!a.width)return;
    const d=min(2,devicePixelRatio||1),W=cv.clientWidth,H=cv.clientHeight,n=night.matches,same=W===w&&H===h&&d===dpr&&n===dark;
    if(W!==w||H!==h||d!==dpr){cv.width=round(W*d);cv.height=round(H*d)}w=W;h=H;dpr=d;dark=n;small=w<760;
    ux=f.left-a.left;uz=f.right-a.left;uy=f.bottom-a.top-1;X=small?w*.5-4:w*.5-24;
    const k=back.getBoundingClientRect();sx0=k.left-a.left;sx1=k.right-a.left;sy0=k.top-a.top;
    const y=b.top-a.top+b.height-(small?6:10),s=clamp(min(b.height/(small?310:322),small?w/446:9),.52,1.62);
    if(!same||abs(s-sc)>.004||y!==Y){Y=y;sc=s;gap=round(w*(small?1.55:1.12));lay();all.forEach(fit)}
    first.style.setProperty('--gap',gap+'px');sky2();bubs.style.setProperty('--bw',round(min(small?w-36:330,small?330:360))+'px');all.forEach(measure)}
  /* where birds and butterflies may be, and the words they keep clear of */
  function sky2(){const a=cv.getBoundingClientRect(),q=h1.getBoundingClientRect(),m=max(...[...h1.children].map(e=>e.offsetWidth)),l=q.left-a.left+(w<=860?0:(q.width-m)/2),tp=q.top-a.top;if(!m)return;const wd=lot(at).word?.offsetWidth||0;AIR.fit({w,top:small?10:16,bot:uy+(small?-6:44)},[l,tp,l+m,tp+q.height],[ux,uy-44,ux+wd,uy],small)}
  function fit(e){e.sc=sc;e.dark=dark;e.P=e.pal[dark?1:0];e.half=min(w/2/sc+14,780);e.pic=null;if(!e.up){e.up=1;e.c={on:false,x:0,y:0,vx:0,vy:0};e.start()}}
  /* the still part of each business, painted once and kept */
  function picture(e){if(!e.font2&&e.font){e.font2=1;document.fonts?.load?.(e.font).then(f=>{if(f.length)e.pic=null})}const m=min(e.half+70,850),z=min(sc*dpr,2.6),c=document.createElement('canvas');c.width=ceil(m*2*z);c.height=ceil(300*z);const q=c.getContext('2d');q.setTransform(z,0,0,z,m*z,270*z);e.back(q);q.setTransform(1,0,0,1,0,0);q.globalCompositeOperation='destination-out';for(const d of [0,1]){const f=62*z,x=d?c.width-f:0,G=q.createLinearGradient(x,0,x+f,0);G.addColorStop(d,'rgba(0,0,0,1)');G.addColorStop(1-d,'rgba(0,0,0,0)');q.fillStyle=G;q.fillRect(x-1,0,f+2,c.height)}e.pic=c;e.m=m}

  /* the next business along is painted before anyone gets there, and those further off are let go */
  const ahead=()=>{if(mo||hand||!w)return;const keep=new Set([-1,0,1].map(d=>lot(at+d)));for(const e of all)if(!keep.has(e))e.pic=null;for(const d of [1,-1]){const e=lot(at+d);if(!e.pic){picture(e);dress(e);return}}};
  setInterval(()=>{if(on&&!document.hidden&&t-swept>1.2)ahead()},700);
  /* ---------- one frame ---------- */
  function draw(){
    g.setTransform(dpr,0,0,dpr,0,0);g.clearRect(0,0,w,h);
    const i0=floor(cam),u=smooth(cam-i0),a=lot(i0),b=u>.001?lot(i0+1):a,pa=a.P,pb=b.P,c=k=>lerpc(col(pa[k]),col(pb[k]),u),sky=c('sky'),ink=lerpc(col(hex(a)),col(hex(b)),u);
    /* air */
    const A=g.createLinearGradient(0,0,0,Y);A.addColorStop(0,css(sky));A.addColorStop(.3,css(sky));A.addColorStop(1,css(c('low')));g.fillStyle=A;g.fillRect(0,0,w,Y+1);
    const F=g.createLinearGradient(0,Y,0,h);F.addColorStop(0,css(c('ground')));F.addColorStop(clamp((first.offsetHeight||h)*.98-Y,40,h)/(h-Y+1)*.6,css(lerpc(c('ground'),c('low'),.5)));F.addColorStop(1,bg());g.fillStyle=F;g.fillRect(0,Y,w,h-Y);
    /* sun, or moon, that keeps its place from one business to the next */
    const sr=small?24:(dark?41:53)*sc,sx=small?w*.82:X-.2*w,sy=small?uy-72:mix(uy+36,Y-190*sc,.42);if(dark)for(let i=0;i<34;i++){const x=rnd(i,1)*w,y=rnd(i,2)*Y*.72;if(hypot(x-sx,y-sy)<sr*1.5)continue;g.fillStyle=`rgba(255,250,235,${(.2+.5*rnd(i,4))*(.6+.4*sin(t*1.3+i*2))})`;dot(g,x,y,.6+rnd(i,3)*.8);g.fill()}/* clouds pass behind it */
    for(let i=i0;i<=i0+(u>.001?1:0);i++){const e=lot(i);if(!e.high)continue;g.save();g.translate(X+(i-cam)*gap,Y);g.scale(sc,sc);e.high.draw(g,t);g.restore()}
    ORB.set(sx,sy,sr,dark);ORB.draw(g,c('sun'));
    /* the ground's edge, then whoever is standing here */
    g.fillStyle=css(c('floor'),.9);g.fillRect(0,Y,w,5*sc);
    for(let i=i0;i<=i0+(u>.001?1:0);i++){const e=lot(i),x=X+(i-cam)*gap;e.off=x;if(!e.pic)picture(e);g.save();g.translate(x,Y);g.scale(sc,sc);e.behind?.(g,t);g.drawImage(e.pic,-e.m,-270,e.m*2,300);e.draw(g,t);g.restore()}
    thread(ink);if(BUSY.a){g.save();g.globalAlpha=BUSY.a;AIR.draw(g,t);g.restore()}
    for(let i=i0;i<=i0+(u>.001?1:0);i++)bubble(lot(i),X+(i-cam)*gap);
    for(const e of all)e.desk?.(e===a?i0-cam:e===b?i0+1-cam:null,{w,h,X,Y,sc,uy,gap,below:sy0,bh:e.bh||0});
    /* each business has its own heading: one leaves as the next arrives */
    for(const e of all){if(!e.hd)continue;const k=e===a?i0:e===b?i0+1:null,d=k===null?9:k-cam,o=smooth(1-abs(d)*2.3),on=o>.5;if(o===e.ho&&o%1===0)continue;e.ho=o;e.hd.style.visibility=o>.004?'visible':'hidden';e.hd.style.opacity=o.toFixed(3);e.hd.style.transform=o<1?`translateX(${(clamp(d,-1,1)*w*(small?.4:.22)).toFixed(1)}px)`:'none';if(on!==e.lit){e.lit=on;e.hd.classList.toggle('lit',on);e.hd.setAttribute('aria-hidden',String(!on))}}
    /* words travel with their business */
    for(const e of all){if(!e.word)continue;const k=e===a?i0:e===b?i0+1:null;e.word.style.visibility=k===null?'hidden':'visible';if(k===null&&e.bub)e.bub.style.visibility='hidden';e.st.style.visibility=k===null||!e.stage?'hidden':'visible';if(k!==null&&e.stage)e.st.style.transform=`translateX(${(e.sl+(k-cam)*gap).toFixed(1)}px)`;if(k!==null)e.word.style.transform=`translateX(${((k-cam)*gap).toFixed(1)}px)`}
    const s=css(ink),H=css(sky);if(s!==draw.s){draw.s=s;hero.style.setProperty('--sc',s)}if(H!==draw.h){draw.h=H;hero.style.backgroundColor=H;if(scrollY<(first.offsetHeight||600)){nav?.style.setProperty('--hbg',H);nav?.style.setProperty('--hbg0',css(sky,0))}}
  }
  const hex=e=>{const v=e.ink[dark?1:0];return v[0]==='#'?v:v.match(/\d+(?=[,)])/g).slice(0,3).map(Number)};
  let bgc='';/* the street's ground fades into the color of the first demo, which comes straight after it */
  const bg=()=>bgc||(bgc=getComputedStyle($('.slide')||document.body).getPropertyValue('--sbg').trim()||(dark?'#1d1a42':'#fff0b3'));

  /* ---------- bubbles ---------- */
  /* finds or copies a business's heading; a copy drops the first one's inline style, or it would stay visible when nothing animates */
  const heading=e=>{if(e.hd)return;let s=h1.querySelector(`[data-h="${e.id}"]`);if(!s||e.id==='mine'){const p=h1.firstElementChild.cloneNode(true),m=p.querySelector('em'),u=m.querySelector('svg');s=p;p.removeAttribute('style');p.dataset.h=e.id;p.className='hd';p.textContent=e.headline[0]+' ';m.textContent=e.headline[1];m.append(u);p.append(m);h1.append(p)}e.hd=s};
  function dress(e){
    if(e.bub)return;heading(e);const b=document.createElement('div');b.className='bb '+(e.tell?'more ':'')+'b-'+e.id;b.innerHTML='<small></small><b></b><i></i>';b.firstChild.textContent=e.who;bubs.append(b);e.bub=b;
    if(e.biz){b.style.setProperty('--bc',css(e.biz.trim));b.style.setProperty('--ba',css(e.biz.wall))}
    const S=e.staff,d=document.createElement('div');d.className=`stf ${e.tell?'more ':''}b-${e.id}`+(S.btn&&!S.q?' solo':'');if(e.biz){d.style.setProperty('--bc',css(e.biz.trim))}
    d.innerHTML='<p class="bkc"><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4.500 7V5a3.500 3.500 0 0 1 7 0v2M3.500 7h9v6.500h-9z"/></svg><b>Staff only</b><span></span></p>'+(S.btn&&!S.q?'':'<p class="stq"><b></b> <span></span></p>')+'<div class="sta"><p><b></b> <span></span></p></div>';
    d.querySelector('.bkc span').textContent=S.cap;if(S.q){const q=d.querySelector('.stq');q.children[0].textContent=S.who+':';q.children[1].textContent=S.q}
    const A=d.querySelector('.sta p');A.children[0].textContent=S.btn&&!S.q?S.who:'Agent:';A.lastElementChild.textContent=S.a;
    /* a small copy of the app's approval card: its title and the tool's name lead the line, then Approve */
    if(S.tool){A.children[0].textContent=S.title||'Need approval:';const c=document.createElement('code');c.className='stk';c.textContent=S.tool;A.children[0].after(' ',c)}
    if(S.btn){const b=document.createElement('button');b.type='button';b.textContent=S.btn;b.addEventListener('click',()=>{if(e.stage>3)return;play(9);awake=t+2;const me=++run;busy=false;e.stage=4;b.disabled=true;b.textContent=S.done||'Approved';A.lastElementChild.textContent=S.ok;d.classList.add('yes');live.textContent=S.ok;e.approve?.();if(reduced())still();void me});d.querySelector('.sta').append(b);e.btn=b}
    back.append(d);e.st=d;e.kit?.({hero,play,restyle(){e.fit=null;if(e.word?.textContent)words(e,e.text,e.full);measure(e);if(reduced())still()}});e.stage=0;e.sg=0;e.sl=0;e.sw=300;e.ping=-9;
    const s=document.createElement('span');s.className='wo q-'+e.id;s.style.visibility=e===lot(at)?'visible':'hidden';/* or its typing cursor would show over the line of whoever is on */ghost.append(s);e.word=s;e.k=0;e.text='';e.said=false;
    /* each line is typed in its own business's lettering, which has to be there before it is measured */
    const c=getComputedStyle(s);document.fonts?.load?.(`${c.fontStyle} ${c.fontWeight} 30px ${c.fontFamily}`).then(()=>{e.fit=null;if(e.text)words(e,e.text,e.full)},()=>{})}
  const measure=e=>{if(e.bub){e.bw=e.bub.offsetWidth||260;e.bh=e.bub.offsetHeight||70;e.sw=e.st.offsetWidth||300;e.sl=small?0:clamp(X-sx0-e.sw/2,0,max(0,sx1-sx0-e.sw))}};
  /* Each business's door opens its demo: tapping the door works at any time, and a "See demo" chip shows over
   * it once the line is typed and answered, before the staff's part. The door opens, the street
   * zooms in through it, the page is covered in the demo's colour and the demo comes in under it (landing.js
   * 'scene-demo'). The own-business scene has no demo, so no chip and no door to go through */
  const dmo=document.createElement('button');dmo.type='button';dmo.className='dmo';dmo.textContent='See demo';hero.append(dmo);
  let dm=null,inside=false;
  const demoOf=e=>e&&document.querySelector('.slide.s-'+e.id);
  /* at: when the chip shows; it is placed from the start, hidden until then */
  const door=(e,at)=>{if(!demoOf(e)||!e.C)return;dmo.className='dmo b-'+e.id;dmo.setAttribute('aria-label','See demo: '+e.name);dm={e,at,w:dmo.offsetWidth,h:dmo.offsetHeight}};
  const doorAt=(e,sx,sy)=>!!demoOf(e)&&!!e.C&&abs(sx-e.door)<27&&sy<2&&sy>-104;
  function knob(e,x){if(!dm||dm.e!==e)return;const on=!inside&&e===lot(at)&&e.said&&!mo&&t>=dm.at;if(on!==dmo.classList.contains('on'))dmo.classList.toggle('on',on);
    dm.x=x+e.door*sc;dm.y=Y-56*sc;/* placed with translate, not transform: the pop and press scale then stay around the chip itself */dmo.style.translate=`${(dm.x-dm.w/2).toFixed(1)}px ${(dm.y-dm.h/2).toFixed(1)}px`}
  const wait=ms=>new Promise(r=>setTimeout(r,ms));
  dmo.addEventListener('click',()=>{if(dm)enter(dm.e)});
  async function enter(e){
    const sl=demoOf(e);if(!sl||inside)return;inside=true;run++;busy=true;dmo.classList.remove('on');
    const show=()=>dispatchEvent(new CustomEvent('scene-demo',{detail:{id:e.id,as:e.via?'ai':''}}));
    if(reduced()||!cv.animate){show();inside=busy=false;return}
    e.C.hold=1;if(still1()){e.C.open=1;seal=''}
    await wait(420);
    /* the zoom point once the door is open, when a street still settling has come to rest */
    const ox=X+(at-cam)*gap+e.door*sc,oy=Y-56*sc;
    const cs=getComputedStyle(sl),bg=cs.getPropertyValue('--sbg').trim()||'#fff',o=`${ox.toFixed(0)}px ${oy.toFixed(0)}px`;
    const cover=document.createElement('div');cover.className='door-in';cover.style.background=bg;document.body.append(cover);
    const A=[cv,bubs].map(el=>{el.style.transformOrigin=o;return el.animate([{transform:'none'},{transform:'scale(7)'}],{duration:950,easing:'cubic-bezier(.6,0,.9,.4)',fill:'forwards'})})
      .concat([first,...hero.querySelectorAll('.desk')].map(el=>el.animate([{opacity:1},{opacity:0}],{duration:380,easing:'ease-in',fill:'forwards'})));
    cover.animate([{opacity:0},{opacity:1}],{duration:450,delay:500,easing:'ease-in',fill:'forwards'});
    await wait(960);show();await wait(80);
    for(const a of A)a.cancel();cv.style.transformOrigin=bubs.style.transformOrigin='';e.C.hold=0;/* the still street is painted again with the door shut */if(motion.level<2){e.C.open=0;seal=''}
    await cover.animate([{opacity:1},{opacity:0}],{duration:520,easing:'ease-out',fill:'forwards'}).finished.catch(()=>{});cover.remove();inside=busy=false}
  function bubble(e,x){knob(e,x);if(!e.bub)return;const v=e.pop||0;if(v<.01&&!e.said){e.bub.style.visibility='hidden';return}e.bub.style.visibility='visible';
    const ax=e.say.x*sc,ay=Y+e.say.y*sc,m=small?14:20,L=clamp(X+ax-e.bw*(small?.5:.42),m,w-m-e.bw)-X,top=max(uy+12,Y+e.say.top*sc-e.bh-6),bot=top+e.bh,tx=clamp(ax-L,26,e.bw-26),fl=reduced()||motion.level<2?0:sin(t*1.1+e.say.x)*2;
    e.bub.style.transform=`translate(${(x+L).toFixed(1)}px,${(top+fl).toFixed(1)}px) scale(${(.5+.5*v).toFixed(3)})`;e.bub.style.opacity=clamp(v*1.3).toFixed(2);e.bub.style.transformOrigin=`${tx.toFixed(0)}px ${e.bh+10}px`;e.bub.style.setProperty('--tx',tx.toFixed(1)+'px');}
  function answer(e,a,ask,lab){dress(e);e.bub.className=`bb ${e.tell?'more ':''}b-${e.id}`;e.bub.children[1].textContent=a;e.bub.firstChild.textContent=lab||(ask?`${e.name}, asked “${ask}”`:e.who);measure(e);e.said=true;e.pop=reduced()?1:0;e.pv=0;live.textContent=`${lab||e.who}: ${a}`;shown=t}
  const hush=e=>{e.said=false};

  /* ---------- time ---------- */
  const pops=(e,dt)=>{e.pv=(e.pv||0)+(((e.said?1:0)-(e.pop||0))*(e.said?170:240)-(e.pv||0)*(e.said?15:26))*dt;e.pop=max(0,(e.pop||0)+e.pv*dt);e.sg=(e.sg||0)+((e.stage?1:0)-(e.sg||0))*near(dt,e.stage?4.5:14)};
  /* the first step of lighter.js: the street is painted once and stands still while the words, the bubble and the staff
   * message go on over it. It is painted again only when something in it changed, and moves for a moment after a touch */
  let awake=0,seal='',veil=null;const still1=()=>motion.level<2&&!mo&&!hand&&t>=awake;
  function hold(dt){t+=dt;cam=at;BUSY.a=STILL.a=air=flow=0;const e=lot(at),k=[at,e.id,w,h,dpr,dark,Y,sc,e.stage?1:0,e.via||0].join();/* draw() is what shows and hides the staff message */pops(e,dt);
    if(k!==seal||!e.pic){seal=k;scene()}else bubble(e,X)}
  function step(dt){
    seal='';BUSY.step(dt);STILL.step(dt);t+=dt;if(motion.level>1)flow+=dt;if(mo){mo.t+=dt/mo.d;cam=mix(mo.a,mo.b,smooth(mo.t));if(mo.t>=1){const f=mo.f;mo=null;cam=at;swept=t;f?.()}}
    const i0=floor(cam+1e-6),near2=[lot(i0)];if(cam-i0>.001)near2.push(lot(i0+1));
    near2.forEach((e,k)=>{const x=X+(i0+k-cam)*gap,c=e.c;e.here=!mo&&i0+k===at;c.on=ptr.on;c.x=(ptr.x-x)/sc;c.y=(ptr.y-Y)/sc;c.vx=ptr.vx/sc;c.vy=ptr.vy/sc;e.step(dt,t);pops(e,dt)});
    ORB.step(dt,t);AIR.step(dt,t,ptr,(cam-was)*gap);air+=(clamp(abs(cam-was)/max(dt,.001)*1.25)-air)*near(dt,5);was=cam;lay();T.step(dt,ptr,small?46:62,1300);ptr.vx*=1-6*dt;ptr.vy*=1-6*dt;
  }
  const tick=n=>{id=0;if(!on)return;/* a busy device can hand over a frame dated before the start; time never runs back */const dt=clamp((n-last)/1000||.016,0,.034);last=n;if(veil)t+=dt;else if(still1()&&!reduced())hold(dt);else{step(dt);draw()}if(!reduced())id=requestAnimationFrame(tick)};
  const scene=()=>{STILL.on=true;for(let i=0;i<3;i++)lot(at).step(.016,t);cam=at;lay();for(const a of [T.dx,T.dy,T.vx,T.vy])a.fill(0);T.step(.001);draw();STILL.on=false};
  const still=()=>{size();if(!w)return;BUSY.a=STILL.a=1;lot(at).pop=lot(at).said?1:0;scene()};
  const kick=()=>{size();if(!w)return;if(reduced()){/* a walk that was under way ends where it was going */if(mo){const f=mo.f;mo=null;cam=at;f?.()}still();return}if(!id&&on&&!document.hidden){last=performance.now();id=requestAnimationFrame(tick)}};
  new IntersectionObserver(es=>{on=es[es.length-1].isIntersecting;kick()},{rootMargin:'-84px 0px -6px'}).observe(first);/* not while all that is left of it is behind the menu bar, as under the first demo */
  new IntersectionObserver(es=>{seen=es[es.length-1].isIntersecting},{threshold:.45}).observe(first);
  /* the page's own scroll rail stays out of the way until the street has scrolled past */
  const root=document.documentElement;root.classList.add('atstreet');new IntersectionObserver(es=>root.classList.toggle('atstreet',es[es.length-1].intersectionRatio>.1),{threshold:[0,.1,.2]}).observe(first);
  document.addEventListener('visibilitychange',kick);calm.addEventListener?.('change',kick);
  night.addEventListener?.('change',()=>{bgc='';draw.s=draw.h='';kick()});new ResizeObserver(()=>{size();if(reduced())still()}).observe(hero);document.fonts?.ready?.then(()=>{all.forEach(e=>e.pic=null);size();if(reduced())still()});

  /* ---------- the story: a line types, travels, is answered, and makes way ---------- */
  /* f is the whole line, so that it has its final size from the first letter */
  const words=(e,s,f=s)=>{dress(e);e.text=s;e.full=f;const k=f+(uz-ux);if(k!==e.fit){e.fit=k;const z=e.word.style;z.setProperty('--z',1);e.word.textContent=f;z.setProperty('--z',clamp((uz-ux-6)/(e.word.offsetWidth||1),.5,1).toFixed(3))}e.word.textContent=s;if(e===lot(at)&&!mo)sky2()};
  const wide2=e=>e.word?.offsetWidth||0;
  function walk(to,d,f){at=to;pins();dmo.classList.remove('on');/* the chip belongs to the business being left */if(reduced()){cam=to;f?.();still();return}
    /* on the still street one business fades away and the next fades in */
    if(veil){veil.f=f;return}
    if(motion.level<2&&d>1){veil={f,id:0,L:cv.animate?[cv,h1,ghost,bubs,...hero.querySelectorAll('.desk'),...back.querySelectorAll('.stf')].map(e=>e.animate([{opacity:1},{opacity:0}],{duration:360,easing:'ease-in',fill:'forwards'})):[]};if(cv.animate)veil.id=setTimeout(swap,370);else swap();return}
    mo={a:cam,b:to,t:0,d,f}}
  /* everything of the last business is out of sight: paint the next one, and let it in. The sky behind it changes along */
  function swap(){
    if(!veil)return;const {f,id,L}=veil,sky=[hero,nav].filter(Boolean),was2=sky.map(e=>getComputedStyle(e).backgroundColor);clearTimeout(id);veil=null;
    was=cam=at;swept=t;seal='';/* one that is being built gets to build */if(lot(at).id==='mine')awake=t+3;
    if(w){if(reduced())still();else if(still1())hold(0);else{step(.001);draw()}}
    for(const a of L)a.cancel();
    if(cv.animate&&!reduced()){for(const e of [cv,h1,ghost,bubs,...hero.querySelectorAll('.desk')])e.animate([{opacity:0},{opacity:1}],{duration:600,easing:'ease-out'});
      sky.forEach((e,i)=>e.animate([{backgroundColor:was2[i]},{backgroundColor:getComputedStyle(e).backgroundColor}],{duration:600,easing:'ease-out'}))}
    f?.()}
  const pins=()=>{[...lotsEl.children].forEach((b,i)=>b.setAttribute('aria-pressed',CY[i]===lot(at)));inp.className='q-'+lot(at).id};
  async function ask(e,me){
    const [q,a,who,via]=e.qa[e.k%e.qa.length],k=e.k;dress(e);hush(e);door(e,Infinity);e.word?.classList.remove('x','gone');
    const type=async l=>{words(e,'');await rest(120);if(me!==run)return false;
      for(let i=1;i<=l.length;i++){words(e,l.slice(0,i),l);tap(ux+wide2(e),i%2?70:-70);if(!reduced())await rest(36+(i*37%5)*9);if(me!==run)return false}
      await rest(360);return me===run};
    /* message review: a spam line is typed, checked and refused, crossed out and faded; then the real question goes through */
    const check=async()=>{answer(e,'Checking your message…',0,'Message review');await rest(1000);return me===run};
    if(e.spam&&!e.asked&&!reduced()){const S=e.spam;if(!await type(S.q))return;await send(ux+wide2(e),e);if(me!==run||!await check())return;
      answer(e,S.no,0,'Message review · not passed to the assistant');e.bub.classList.add('no');await rest(1500);if(me!==run)return;
      /* any stop clears the strike, or a visitor's own line would show crossed out */const un=()=>e.word.classList.remove('x','gone');
      e.word.classList.add('x');await rest(900);if(me!==run)return un();e.word.classList.add('gone');hush(e);await rest(600);un();if(me!==run)return;e.text=''}
    if(e.text!==q||!e.asked){if(!await type(q))return}
    await send(ux+wide2(e),e);if(me!==run)return;
    if(e.spam&&!reduced()&&!await check())return;
    /* from outside: the visitor's own AI assistant puts the question to the business, and brings back the answer */
    if(via&&!reduced()){busy=true;e.relay(1);answer(e,via,0,`Your AI assistant asks ${e.name}`);await rest(2600);if(me!==run)return}
    if(via)e.relay(2);
    answer(e,typeof a==='function'?a():a,who,via&&`${e.name} answers your AI assistant`);e.react();e.asked=true;if(dm?.e===e)dm.at=t+(reduced()?0:.6);await staff(e,me)}
  /* then, on the staff's side: someone at work writes to the agent, or the agent writes to them first */
  const clear=e=>{dress(e);e.stage=0;e.sg=0;e.st.classList.remove('q','a','yes');e.low?.();if(e.btn){e.btn.disabled=false;e.btn.textContent=e.staff.btn;e.st.querySelector('.sta span').textContent=e.staff.a}};
  async function staff(e,me){
    const S=e.staff,full=()=>{e.stage=3;e.st.classList.add('q','a')};
    if(reduced()){full();e.sg=1;busy=false;still();return}
    busy=true;if(e.stage<1){await rest(2900);if(me!==run)return;measure(e);e.stage=1;e.ping=t;e.pinged?.()}
    if(e.stage<2){await rest(900);if(me!==run)return;e.stage=2;e.st.classList.add(S.btn&&!S.q?'a':'q')}
    if(!S.btn||S.q){await rest(1700);if(me!==run)return}
    full();live.textContent+=` Staff only. ${S.q?S.who+': '+S.q+' Agent: ':S.who+': '}${S.a}`;busy=false;quietTill=t+(S.btn?8.500:6.800)}
  async function send(x,e){if(reduced())return;if(!still1())T.poke(caret(x),0,260,small?7:5);await rest(480)}
  /* the next business: the words and the shop leave to the left as one, and a new line begins */
  const fresh=e=>{dress(e);if(e.asked)e.k++;e.asked=false;hush(e);e.pop=e.pv=0;clear(e);e.word?.classList.remove('x','gone');words(e,'')};
  async function next(dir=1){const me=++run;busy=true;inp.value='';own();const e=lot(at+dir);fresh(e);walk(at+dir,small?1.6:2.1);await rest(small?1150:1500);if(me===run)await ask(e,me)}
  setInterval(()=>{if(!seen||document.hidden||reduced()||busy||mo||hand||t<quietTill||inp.value)return;if(document.activeElement===inp)inp.blur();next()},300);
  const play=s=>{quietTill=max(quietTill,t+s);live.setAttribute('aria-live','polite')};

  /* ---------- what a visitor types ---------- */
  const own=()=>form.classList.toggle('own',document.activeElement===inp||!!inp.value);
  /* who a question is for: whoever it has most to do with, and on a tie, whoever is standing here */
  const pick=(l,cur)=>{let b=null,q=0;for(const e of CY){const n=(l.match(e.mg||(e.mg=new RegExp(e.about.source,'g')))||[]).length;if(n){const s=n+(e===cur?1.5:0);if(s>q){q=s;b=e}}}return b||(cur.id==='mine'?RES:cur)};
  function reply(v){
    const l=' '+v.toLowerCase().replace(/[’‘]/g,"'")+' ';let m,rest=l,time='',day='',cur=lot(at);
    const is=r=>r.test(l);
    const E=pick(l,cur);
    if(/\bnoon\b/.test(l))time='noon';else if((m=rest.match(/\b(?:at |by |around )?(\d{1,2}):(\d\d) ?(am|pm)?/)||rest.match(/\b(?:at|by|around|after) (\d{1,2})() ?(am|pm|o'clock)?\b/)||rest.match(/\b(\d{1,2})() ?(am|pm)\b/))&&+m[1]>0&&+m[1]<13&&+(m[2]||0)<60){const n=+m[1],p=/am|pm/.test(m[3]||'')?m[3]:E===RES?(n===12||n<11?'pm':'am'):n>=8&&n<12?'am':'pm';time=`${n}${m[2]?':'+m[2]:''} ${p}`;rest=rest.replace(m[0],' ')}
    if(m=rest.match(/\b(sunday|monday|tuesday|wednesday|thursday|friday|saturday|today|tonight|tomorrow)\b/))day=DAYS.includes(cap(m[1]))?cap(m[1]):m[1];
    m=rest.match(/\b(\d{1,2}|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|couple)\b/);const n=m?NUM[m[1]]||+m[1]:0,name=(v.match(/\b[A-Z][a-z]{2,}\b/g)||[]).find((q,i)=>!v.startsWith(q)&&!DAYS.includes(q)&&!/^(Reyes|Juniper|Basil|Ember|Fernhill|Can|The)$/.test(q))||'';
    const on=d=>/^[A-Z]/.test(d)?'on '+d:d,when=(d,h)=>`${on(day||d)} at ${time||h}`;
    if(is(/password|private|someone else|who (?:else )?(?:is|has|booked)|phone number|address of|records? of/))return[E,'That’s private to them, so I can’t share it.'];
    if(E===VET){
      if(is(/chocolate|poison|emergency|bleed|can't breathe|\bate\b|seizure/))return[E,'That can be serious. Please call the clinic right now, before anything else.'];
      const p=is(/dog|puppy/)?'dog':is(/rabbit/)?'rabbit':is(/kitten|\bcat/)?'cat':is(/hamster|guinea/)?'little one':is(/bird|parrot/)?'bird':'pet',who=name||'Your '+p;
      if(is(/open|hours|\bclose/))return[E,'I can check today’s openings. There’s one at 3:15 pm. Shall I hold it?'];
      if(is(VET.about)||is(/book|visit|appointment|come in|see you/))return is(/do you (?:see|take|treat)/)?[E,p==='rabbit'?'We do! Dr. Reyes sees rabbits on Tuesdays and Thursdays.':`Yes, we’d love to meet your ${p}. ${cap(on(day||'Friday'))} at ${time||'10 am'} is open.`]:[E,`${who} is booked for ${when('Friday','10 am').replace(/^on /,'')}, with Dr. Reyes.`]}
    if(E===MUS){
      if(is(/show|concert|perform/))return[E,`${date('show1')}, at Riverside Hall. Tickets are still open.`];if(is(/\brent|my own|keyboard|need a/))return[E,'No need. A simple keyboard at home is enough to start.'];
      if(is(/guitar|cello|violin|drum|sing/)&&!is(/piano/))return[E,'Juniper teaches only the piano. Want to try a first lesson on Thursday?'];
      if(is(/interview|press/))return[E,'I’ll pass that on. Interviews always wait for Juniper’s own yes.'];
      if(is(/lesson|book|learn|teach|start|piano|class/))return[E,`You’re in. Piano lesson ${when('Thursday','5:30 pm')}.`]}
    if(E===RES){
      if(is(/\bai\b|\bassistant\b|chatgpt/))return[E,'Yes. Your own AI assistant can ask me, and book for you.'];
      if(is(/gluten/))return[E,'The wild mushroom risotto is gluten-free, and it’s on tonight.'];if(is(/allerg|vegan|vegetarian|\bnuts?\b|dairy/))return[E,'I’ll check tonight’s menu with the kitchen, so I get that exactly right.'];if(is(/open|hours|close/))return[E,'We’re open tonight, from 5 to 10 pm.'];if(is(/margherita|pizza/)&&!is(/table/)){const k=n||1;return[E,`Got it. ${cap(NW(k))} margherita${k>1?'s':''}, $${k*18}, ready to pick up at ${time||'7 pm'}.`]}if(is(/pick ?up|takeout|to go|order/))return[E,`Yes. Your order will be ready ${time?'at '+time:'at 7'}.`];
      if(is(/table|dinner|lunch|seat|people|party|reserv|book/)){const k=n||2;return[E,k>=6?`For ${NW(k)}, the staff confirm first. I’ve asked them to join this chat.`:`Booked for ${when('tonight','7:30 pm').replace(/^on /,'')}, table for ${k}.`]}}
    if(E.tell){if(is(/\b(?:hi|hello|hey)\b/))return[E,E.hi||'Hi! What can I help you with?'];if(is(/refund|money back/))return[E,E.refund||'That one goes to a person. I’ve asked the staff to join this chat.'];return[E,E.tell(l,is,{n,time,day,name,when,cap,on})||E.ask||'Good question. I’ll ask and get back to you.']}
    if(is(/\b(?:hi|hello|hey)\b/))return[E,E===MUS?'Hi! Are you here for lessons or shows?':E===RES?'Hi! A table, or something to take home?':'Hi! Who’s coming to see us, and what’s wrong?'];
    if(is(/refund|money back|cancel/))return[E,'That one goes to a person. I’ve asked the staff to join this chat.'];
    return[E,E===MUS?'Good question. I’ll ask Juniper and get back to you.':E===RES?'Good question. I’ll ask the kitchen and tell you.':E===VET?'Good question. I’ll ask Dr. Reyes and call you back.':'That depends on what you teach it.']}
  const NW=n=>['No','one','two','three','four','five','six','seven','eight','nine','ten','eleven','twelve'][n]||String(n);
  /* a line about your own business, not a customer's question */
  const ownBiz=v=>!/\?/.test(v)&&(/\b(?:called|named)\b/i.test(v)||/^(?:i|we|my|our)(?:'m|’m)? ?(?:am |are |is |run|own|have a|sell|make|teach|fix|do\b|clean|build|design|paint|bake|groom|small|little)/i.test(v)||/^(?:a|an|my|our) .*(?:shop|store|studio|bakery|caf[eé]|salon|gym|clinic|firm|agency|company|business|hotel|garage|farm|school|bar|restaurant)\b/i.test(v)||/^[^,]{2,24}, (?:a|an) /i.test(v)||/^[\w'’]+ (?:&|and) [\w'’]+$/i.test(v)||(v.split(' ').length<=3&&!/\b(?:book|table|open|help|hi|hello|hey|when|where|what|how|can|do|is|are|price|cost|menu|lesson|dogs?|cats?|rabbit|pets?|piano|refund|cancel)\b/i.test(v)&&TRADE.slice(0,-1).some(q=>q[0].test(v.toLowerCase()))));
  inp.addEventListener('focus',()=>{play(22);run++;busy=false;own()});inp.addEventListener('blur',own);
  inp.addEventListener('input',()=>{play(14);own();const c=getComputedStyle(inp);g.save();g.font=`${c.fontStyle} ${c.fontWeight} ${c.fontSize} ${c.fontFamily}`;const n=g.measureText(inp.value).width;g.restore();tap(ux+n,inp.value.length%2?100:-100);if(lot(at).word)lot(at).word.textContent='';lot(at).asked=false;lot(at).relay?.(0);hush(lot(at))});
  form.addEventListener('submit',async e=>{e.preventDefault();play(12);const v=inp.value.trim();if(!v){next();return}
    const me=++run;busy=true;hush(lot(at));let to,a,who;
    if(ownBiz(v)){const old=[...lots.values()].find(q=>q.id==='mine');to=mine(v);to.after=CY.indexOf(lot(at).id==='mine'?CY[lot(at).after]:lot(at));if(old&&old!==lot(at)){old.bub?.remove();old.word?.remove();old.hd?.remove();all.delete(old)}all.add(to);fit(to);dress(to);[,a,who]=to.qa[0];to.again=()=>{to.k++;const q=to.qa[to.k%2];answer(to,q[1],q[2])};if(reduced())to.build()}
    else[to,a]=reply(v);
    const go=to!==lot(at);inp.blur();
    if(go){for(const k of [...lots.keys()])if(k>at)lots.delete(k);if(lot(at-1)===to)lots.delete(at-1);lots.set(at+1,to);dress(to);words(lot(at),v);words(to,v);inp.value='';own();to.asked=false;hush(to);to.pop=to.pv=0;clear(to);walk(at+1,small?1.6:2.1);await rest(to.id==='mine'?2600:2050);if(me!==run)return}
    words(to,v);if(inp.value.trim()===v)inp.value='';own();await send(ux+wide2(to),to);if(me!==run)return;
    /* their own question: the assistant's errand is over */to.relay?.(0);
    answer(to,a,who);door(to,t+(reduced()?0:.6));to.react();to.asked=true;if(to.stage>2){busy=false;quietTill=t+11;if(reduced())still()}else await staff(to,me)});

  /* ---------- touch: pick things up, or walk the street ---------- */
  const pos=e=>{const r=cv.getBoundingClientRect();return[e.clientX-r.left,e.clientY-r.top]};
  /* whatever passes in front of the sun or moon doesn't keep a touch from reaching it */
  const both=(q,s)=>{const f=q.tap;return()=>{f?.call(q);s.tap()}};
  /* the door first, and even while the street is still settling on its business: o follows the camera */
  const hitAt=(x,y)=>{{const e=lot(at),o=X+(at-cam)*gap;if(doorAt(e,(x-o)/sc,(y-Y)/sc))return{e,tap(){enter(e)}}}if(mo)return null;const v=BUSY.a>.5?AIR.hit(x,y):null,s=ORB.hit(x,y);if(v)return s?{tap:both(v,s)}:v;if(y<uy+8)return s;const e=lot(at),o=X+(at-cam)*gap,q=e.hit((x-o)/sc,(y-Y)/sc);if(q)return Object.assign(q,{e},s&&{tap:both(q,s)});if(s)return s;const [i,d]=T.near(x,y);return d<max(14,wide[i]*.6)&&wide[i]>5?{e,tap(){T.poke(i,0,360,8)},...(small?{}:{grab(){T.grab={i,x,y}},move(X,Y){T.grab={i,x:o+X*sc,y:Y_(Y)}},drop(){T.grab=null}})}:null};
  const Y_=y=>Y+y*sc;
  let hand=null;
  const loc=(e,x,y)=>[(x-(X+(at-cam)*gap))/sc,(y-Y)/sc];
  first.addEventListener('touchstart',e=>{if(e.touches.length>1||e.target.closest('a,button,input'))return;const [x,y]=pos(e.touches[0]),q=hitAt(x,y);if(q?.grab&&e.cancelable)e.preventDefault()},{passive:false});
  first.addEventListener('pointerdown',e=>{if(e.button||e.target.closest('a,button,input'))return;swap();const [x,y]=pos(e);Object.assign(ptr,{on:true,x,y,vx:0,vy:0});if(document.activeElement===inp)inp.blur();
    hand={x,y,lx:x,ly:y,n:performance.now(),go:false,q:hitAt(x,y),c0:cam,vx:0,vy:0,id:e.pointerId}});
  first.addEventListener('pointermove',e=>{if(e.pointerType==='touch'&&!hand)return;const [x,y]=pos(e),n=performance.now(),H=hand;
    if(!H){const dt=max(.008,(n-(ptr.n||n))/1000);ptr.vx=clamp((x-ptr.x)/dt,-900,900)*.5;ptr.vy=clamp((y-ptr.y)/dt,-900,900)*.5;Object.assign(ptr,{on:true,x,y,n});first.style.cursor=hitAt(x,y)?'pointer':'';return}
    const dt=max(.006,(n-H.n)/1000);H.vx=mix(H.vx,(x-H.lx)/dt,.4);H.vy=mix(H.vy,(y-H.ly)/dt,.4);ptr.vx=clamp(H.vx,-900,900)*.5;ptr.vy=clamp(H.vy,-900,900)*.5;ptr.x=x;ptr.y=y;H.lx=x;H.ly=y;H.n=n;
    if(!H.go){if(hypot(x-H.x,y-H.y)<7)return;if(!H.q?.grab&&abs(x-H.x)<abs(y-H.y))return;H.go=true;play(9);first.setPointerCapture?.(H.id);first.classList.add('pull');if(H.q?.grab)H.q.grab();else{if(H.q)H.q=null;H.mo=mo;mo=null;run++;busy=false;H.c0=cam;H.x=x;inp.value='';own();H.at=round(cam);for(const d of [-1,1])fresh(lot(H.at+d));}}
    if(H.q)H.q.move(...loc(null,x,y));else{cam=clamp(H.c0-(x-H.x)/gap,H.c0-1,H.c0+1);if(reduced()){lot(floor(cam)).step(.001,t);lot(floor(cam)+1).step(.001,t);draw()}}
    if(reduced()&&H.q)draw()});
  const up=(e,off)=>{const H=hand;if(!H)return;hand=null;first.classList.remove('pull');if(e.pointerType!=='mouse'||off)ptr.on=false;
    const late=performance.now()-H.n>90,vx=late?0:H.vx,vy=late?0:H.vy;
    if(H.go&&H.q){H.q.drop(vx/sc,vy/sc);if(reduced())still();return}
    if(H.go){/* a sixth of the way, or a quick flick, is enough to go on to the next one */
      const d=cam-H.at-clamp(vx/1100,-.6,.6),to=H.at+(abs(d)>.17?sign(d):0),b=lot(to),me=++run,stay=to===H.at&&b.asked&&b.said;if(to!==H.at)busy=true;walk(to,.75,async()=>{if(me!==run)return;if(stay){if(b.stage<3)await staff(b,me);return}busy=true;b.asked=to===H.at&&b.text===b.qa[b.k%b.qa.length][0];await ask(b,me)});return}
    /* a finger that moved was scrolling, not tapping */
    if(off||hypot(H.lx-H.x,H.ly-H.y)>=7)return;play(8);if(H.q){awake=t+3;H.q.tap();if(reduced())still()}};
  first.addEventListener('pointerup',e=>up(e));first.addEventListener('pointercancel',e=>up(e,true));first.addEventListener('pointerleave',()=>{if(!hand)ptr.on=false});
  [...lotsEl.children].forEach((b,i)=>b.addEventListener('click',()=>{play(6);const e=CY[i];if(e===lot(at)){next();return}const d=lot(at+1)===e?1:lot(at-1)===e?-1:1;if(d===1&&lot(at+1)!==e){for(const k of [...lots.keys()])if(k>at)lots.delete(k);lots.set(at+1,e)}next(d)}));

  /* the left and right keys walk the street, unless they are needed where the cursor is */
  addEventListener('keydown',e=>{const d=e.key==='ArrowRight'?1:e.key==='ArrowLeft'?-1:0;if(!d||!seen||e.defaultPrevented||e.altKey||e.ctrlKey||e.metaKey||e.shiftKey)return;
    const a=document.activeElement;if(a===inp?inp.value:a?.closest?.('input,textarea,select,[contenteditable],[role=slider],[role=tablist],[role=menu],[role=listbox]'))return;
    e.preventDefault();if(a===inp)inp.blur();if(e.repeat&&mo)return;play(5);next(d)});

  /* ---------- the rest of the street arrives once this part is running ---------- */
  window.WebAgentStreet=make=>{const more=make({PI,TAU,sin,cos,abs,hypot,atan2,round,min,max,floor,ceil,sign,exp,clamp,mix,smooth,near,rgb,lerpc,col,css,tone,rnd,SKIN,calm,pill,dot,poly,line,pen,glow,silk,person,head,hair,bits,flier,bird,cat,dog,heart,frond,puff,crew,grove,town,sky,rider,sitter,wideOn,WV,look,moment,begin,wave,rests,cap,STILL});
    for(const e of more){CY.push(e);all.add(e);if(w)fit(e);heading(e)}for(const k of [...lots.keys()])if(k!==at&&!mo&&!hand)lots.delete(k);pins()};
  /* ---------- begin ---------- */
  CY.forEach(heading);size();dress(MUS);pins();
  if(reduced()){const e=MUS,[q,a]=e.qa[0];words(e,q);answer(e,a);e.asked=true;door(e,t);still()}
  else{busy=true;setTimeout(()=>{if(run===0)ask(MUS,++run);else busy=false},1100)}
  if(window.__street)window.__street({AIR,ORB,CY,lots,reply,ownBiz,business,lot,all,get at(){return at},get cam(){return cam},pos:(x,y)=>[X+(at-cam)*gap+x*sc,Y+y*sc]});
}
}
