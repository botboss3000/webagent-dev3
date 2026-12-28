/* The rest of the street: nine more businesses, one for each of the other demos. They are drawn with
 * the tools hero.js hands over, and join the street once it is already running, so the first view
 * doesn't wait for them. Each keeps its own look, its own neighborhood and its own things to touch. */
window.WebAgentStreet?.(kit=>{
const {PI,TAU,sin,cos,abs,hypot,atan2,round,min,max,floor,ceil,sign,exp,clamp,mix,smooth,near,rgb,lerpc,col,css,tone,rnd,SKIN,calm,pill,dot,poly,line,pen,glow,silk,person,head,hair,bits,flier,bird,cat,dog,heart,frond,puff,crew,grove,town,sky,rider,sitter,wideOn,WV,look,moment,begin,wave,rests,cap,STILL}=kit;

const fill=(g,c)=>{g.fillStyle=c;g.fill()}, box=(g,x,y,w,h,r,c)=>{pill(g,x,y,w,h,r);fill(g,c)}, ball=(g,x,y,r,c,ry)=>{dot(g,x,y,r,ry??r);fill(g,c)};
const say=(g,s,x,y,font,c,al='center')=>{g.font=font;g.fillStyle=c;g.textAlign=al;g.textBaseline='middle';g.fillText(s,x,y)};
/* text along the front that never runs wider than w */
const fitted=(g,s,x,y,w,z,f,c,al)=>{g.font=f(z);const k=g.measureText(s).width;say(g,s,x,y,f(k>w?z*w/k:z),c,al)};
const waving=q=>{q.w=q.w>0?q.w:WV};
/* a spring that a touch sets swinging: k stiffness, d damping */
const swing=(k=60,d=3)=>({x:0,v:0,step(dt){this.v+=(-this.x*k-this.v*d)*dt;this.x=clamp(this.x+this.v*dt,-1.3,1.3)}});
/* somebody at work, from the waist up. The sill is at y 0. L is the arm nearest you, R the other:
 * each is [elbow x, y, hand x, y]. turn: 0 from the side, 1 facing you */
function worker(g,x,y,o,p={}){const T=p.turn||0,dk=tone(o.top,'#10122e',.16),b=p.b||0,arm=(a,sx)=>{if(!a)return;pen(g,dk,5.4);g.beginPath();g.moveTo(sx,-39+b);g.quadraticCurveTo(a[0],a[1],a[2],a[3]);g.stroke();ball(g,a[2],a[3],2.8,o.skin)};
  g.save();g.translate(x,y);g.scale((p.dir||1)*(p.s||1),p.s||1);g.rotate(p.lean||0);if(!p.front)arm(p.R,3+T*4);
  g.beginPath();g.moveTo(-11,3);g.bezierCurveTo(-12.5,-24,mix(-10,-12,T),-43,-3,-44+b);g.lineTo(4,-44+b);g.bezierCurveTo(mix(9,12,T),-42,11.5,-24,11,3);g.closePath();fill(g,o.top);
  if(o.apron){g.beginPath();g.moveTo(mix(0,-6,T),-34);g.lineTo(mix(8.500,6,T),-34);g.lineTo(11,3);g.lineTo(mix(-3,-10,T),3);g.closePath();fill(g,o.apron)}
  pen(g,o.skin,4.6);line(g,.5,-44+b,1,-49+b);head(g,o,mix(1.8,0,T)+(p.nod||0),-55+b+(p.dip||0),6.8,7.4,T);
  if(o.glasses){pen(g,'#2a2036',.9);if(T>.5)for(const q of [-1,1]){dot(g,q*2.7+(p.nod||0),-54.8+b,2.2);g.stroke()}else{dot(g,5.4+(p.nod||0),-55+b,2.1);g.stroke()}}
  if(p.front)arm(p.R,3+T*4);arm(p.L,-3-T*4);g.restore()}

/* everything a business on the street shares: people, trees, sky, someone riding by, and small
 * things that fly off. o adds: back (painted once), live (moves), over (in front of people at the
 * door), far (behind the building), settle (put down what flies or runs, before a still picture), tick, touch (tried first), touch2 (tried after people) */
function place(o){
  const E={door:120,k:0,...o},fx=E.fx=bits();E.k=0;
  const C=E.C=crew(o.cast,E.door,o.most||1,o.many||3,o.more||[]),G=E.G=grove(E,o.trees,()=>o.wood(E.P,E.dark)),SK=sky(E,o.seed||5),TN=o.town?town(E,...o.town(E)):null,R=o.ride?rider(E,o.ride,o.seed%3):null;
  E.high=SK;E.start=()=>{C.add('in',E.half,o.from??-40);o.begin?.(E)};E.react=()=>{C.call(E.half);o.answered?.(E)};
  E.step=(dt,t)=>{const c=E.c;G.step(dt,c);SK.step(dt);TN?.step(dt,t);R?.step(dt);C.step(dt,E.half+30);fx.step(dt);if(STILL.on){fx.L.length=0;E.settle?.()}E.tick(dt,t,c,wideOn(E))};
  E.behind=(g,t)=>{E.far?.(g,t,E.P,E.dark,wideOn(E));TN?.draw(g);G.draw(g,t,0)};
  E.draw=(g,t)=>{const P=E.P,N=E.dark,w=wideOn(E);E.live(g,t,P,N,w);C.draw(g,false);E.over?.(g,t,P,N,w);fx.draw(g,(g,q)=>E.bit(g,q,P,N));G.draw(g,t,1);C.draw(g,true);R?.draw(g);E.top?.(g,t,P,N,w)};
  E.hit=(x,y)=>E.touch(x,y,wideOn(E))||C.hit(x,y)||R?.hit(x,y)||E.touch2?.(x,y,wideOn(E))||(abs(x-E.door)<24&&y<0&&y>-90?{tap(){C.call(E.half);E.knock?.()}}:null)||G.hit(x,y)||TN?.hit(x,y)||SK.hit(x,y);
  return E}

/* 4. Brightwater Tutoring: a little schoolhouse with a bell, a playground and chalk on the path */
function tutor(){
  const pal=[{sky:'#ebe5ff',low:'#faf8ff',ground:'#d5cbf7',floor:'#c4b7f2',ink:'#2a1d5c',wall:'#fffdf8',trim:'#5b3fd1',trim2:'#4730ae',roof:'#5b3fd1',sun:'#ffd166',far:'#dcd3fb',room:'#fff1c9',board:'#2f4d46',lit:'#ffd166',leaf:'#8f7be0',leaf2:'#ab9bee',pop:'#ff8a5c',mint:'#4cc3a5'},
    {sky:'#17113a',low:'#2b2164',ground:'#120d30',floor:'#0d0925',ink:'#ebe5ff',wall:'#33297a',trim:'#7b61ea',trim2:'#5e45c9',roof:'#7b61ea',sun:'#fff0c4',far:'#20194d',room:'#f4c868',board:'#1d332e',lit:'#ffdf8e',leaf:'#4c3fa3',leaf2:'#6656c4',pop:'#ff9b72',mint:'#4cc3a5'}];
  const KID=[{top:'#ff8a5c',leg:'#3b2f7a',hair:'#2a1a1a',skin:SKIN[2],cut:'bun',s:.72},{top:'#4cc3a5',leg:'#2a1d5c',hair:'#6b3a20',skin:SKIN[0],cut:'curl',s:.72},{top:'#ffd166',leg:'#5b3fd1',hair:'#17131f',skin:SKIN[4],cut:'short',s:.7}],
    OK={top:'#5b3fd1',skin:SKIN[2],hair:'#1b1512',cut:'short',glasses:1},MAYA={top:'#ff8a5c',skin:SKIN[1],hair:'#2b1a14',cut:'bob'},LES=4.6;
  const E=place({id:'tutor',name:'Brightwater Tutoring',who:'Brightwater helper',font:'700 20px Lexend',pal,ink:['#5b3fd1','#ffd166'],say:{x:36,y:-206,top:-226},door:142,seed:6,from:-60,
    staff:{x:-34,y:-66,cap:'Mr. Okafor writes in',who:'Mr. Okafor',q:'Post today’s recap for Maya.',a:'Posted. Maya and her parents can see it, and ratios are up next.'},
    qa:[['Do you tutor middle school math?','We do, grades 3 to 12. The first 30 minutes are free.'],['How much is a session?','$45 an hour, or $400 for ten. The first assessment is free.'],['Can we start this week?','Wednesday at 4:00 pm is open for a free assessment. Shall I book it?']],
    headline:['Your front desk books sessions','while you teach.'],
    cast:[{...KID[0],prop:'case',case:'#4cc3a5'},{top:'#8f7be0',leg:'#2a1d5c',hair:'#8a5a34',skin:SKIN[0],cut:'bob',hem:-24,flare:2,prop:'bag',bag:'#ffd166'},{...KID[1],prop:'bag',bag:'#5b3fd1'}],more:[{...KID[2],prop:'case',case:'#ff8a5c'},{top:'#4cc3a5',leg:'#3b2f7a',hair:'#17131f',skin:SKIN[4],cut:'short',scarf:'#ffd166'}],
    ride:{k:'box',load:'#ffd166',bike:'#5b3fd1',top:'#4cc3a5',leg:'#2a1d5c',hair:'#2a1a1a',skin:SKIN[1],cut:'bun'},
    trees:h=>h>345?[{x:-330,s:1.1},{x:-600,s:1.35},{x:560,s:1.35},{k:'bush',x:-540,y:-12,r:18}]:[{x:-206,s:1.05},{x:236,s:1.1}],
    wood:P=>({leaf:P.leaf,leaf2:P.leaf2,trunk:'#8a6a7a'})});
  let les=0,bell=swing(38,1.1),owl={turn:0,flap:0,blink:0},NB=14,hop=new Float32Array(NB);
  const PL=[0,1].map(i=>({x:-150-i*40,y:-150-i*24,vx:60,vy:0,on:0,held:0,wait:2+i*3,c:['#ffffff','#ffd166','#ffb59a'][i],a:0})),SW=[{x:398,s:swing(6.4,.12),o:KID[0],w:0}],
    /* the swing hangs empty and a child stands by. Once the street moves, the child walks over, climbs on and starts to swing */
    off=q=>Object.assign(q,{on:0,cx:316,p:0,mv:0,n:.9}).s.x=q.s.v=0;SW.forEach(off);
  const throw_=(p,vx,vy)=>{p.on=1;p.vx=vx;p.vy=vy;p.x=p.x;p.wait=7+rnd(p.x,3)*5};
  E.begin=0;E.knock=()=>{bell.v+=6};E.low=()=>SW.forEach(off);E.settle=()=>{SW.forEach(off);for(const p of PL)p.on=p.held=0;hop.fill(0);owl.flap=0};
  E.back=g=>{const P=E.P,N=E.dark,W=E.half+60;
        /* schoolhouse: walls, a pitched roof, a bell tower */
    g.fillStyle=css(P.ink,.1);dot(g,44,1,150,5);g.fill();
    box(g,17,-192,40,40,3,css(P.wall));box(g,23,-188,28,27,12,css(N?P.trim2:P.far));poly(g,9,-190,37,-208,65,-190);fill(g,css(P.pop));
    poly(g,-102,-138,-74,-164,150,-164,178,-138);fill(g,css(P.roof));g.save();poly(g,-102,-138,-74,-164,150,-164,178,-138);g.clip();pen(g,css(P.trim2,.7),1.4);for(let r=0;r<3;r++)for(let i=0;i<24;i++){const x=-104+i*13+(r%2)*6.5,y=-165+r*9.5;g.beginPath();g.moveTo(x,y);g.lineTo(x,y+6);g.arc(x+6.5,y+6,6.5,PI,0,true);g.stroke()}g.restore();
    box(g,-86,-140,248,140,3,css(P.wall));g.fillStyle=css(P.trim,.12);g.fillRect(-86,-140,248,6);g.fillStyle=css(P.trim);g.fillRect(-86,-13,248,13);
    /* the sign */
    box(g,-78,-131,232,25,12.5,css(P.trim));fitted(g,'Brightwater Tutoring',38,-118,206,17,z=>`700 ${z}px Lexend,Inter,sans-serif`,N?'#fff6da':'#ffffff');
    /* the classroom, seen through a wide window */
    g.save();pill(g,-74,-100,178,80,9);g.clip();g.fillStyle=css(P.room);g.fillRect(-74,-100,178,80);g.fillStyle='rgba(255,255,255,.35)';g.fillRect(-74,-46,178,30);
    box(g,-28,-94,86,46,3,'#b98a5a');box(g,-25,-91,80,40,2,css(P.board));
    for(let i=0;i<3;i++){box(g,-68+i*11,-94,9,12,1.5,['#ff8a5c','#4cc3a5','#5b3fd1'][i]);ball(g,-63.5+i*11,-76,3.6,['#ffd166','#ff8a5c','#4cc3a5'][i])}
    for(let i=0;i<5;i++)box(g,68+i*6.5,-92+i%2*2,5.4,15-i%2*2,1,['#5b3fd1','#ff8a5c','#4cc3a5','#ffd166','#8f7be0'][i]);box(g,65,-77,36,3,1,'#b98a5a');g.restore();
    /* a step, and flower boxes */
    box(g,114,-5,58,5,2,css(P.trim2))};
  E.tick=(dt,t,c,big)=>{if(les>0)les-=dt;bell.step(dt);owl.flap=max(0,owl.flap-dt);const lk=c.on?clamp((c.x-90)/60,-1,1):sin(t*.35)>.4?sin(t*.9):0;owl.turn+=(lk-owl.turn)*near(dt,5);for(let i=0;i<NB;i++)hop[i]=max(0,hop[i]-dt*2.1);
    if(c.on&&c.y>-22&&c.y<3){const i=round((-98-c.x)/26);if(i>=0&&i<NB&&abs(c.vx)>30&&!hop[i])hop[i]=1}
    PL.forEach((p,i)=>{if(!big&&i)return;if(p.held)return;if(!p.on){if((p.wait-=dt)<0){p.x=-E.half-20;p.y=-120-rnd(p.a+t,2)*70;throw_(p,92,-12)}return}
      /* paper planes trade height for speed, so they swoop */
      const v=hypot(p.vx,p.vy)||1,lift=clamp(v/105,0,1.7);p.vy+=(74-74*lift+sin(t*1.8+i)*16)*dt;p.vx+=((p.vx<0?-1:1)*92-p.vx)*.35*dt;p.vx-=p.vx*.05*dt;p.x+=p.vx*dt;p.y+=p.vy*dt;p.a=atan2(p.vy,p.vx);if(p.y>-24){p.y=-24;p.vy=-abs(p.vy)*.5-40}if(p.y<-235)p.vy+=60*dt;if(abs(p.x)>E.half+30){p.on=0;p.wait=3+rnd(p.y,2)*5}});
    if(big)for(const q of SW){if(q.w>0)q.w-=dt;q.mv=0;if(q.on>=1){q.s.step(dt);if(abs(q.s.x)<.34&&abs(q.s.v)<.9)q.s.v+=sign(q.s.v||1)*dt*1.3}else if(q.on)q.on=min(1,q.on+dt*2.4);
      else if(STILL.a>.5&&E.here&&!(q.w>0)&&(q.n-=dt)<0){q.cx=min(q.x,q.cx+dt*32);q.p+=dt*5.2;q.mv=1;if(q.cx===q.x)q.on=.01}}};
  const chalk=(g,s,x,y,n,z=9)=>{if(n<=0)return;g.save();g.beginPath();g.rect(x-1,y-10,g.measureText(s).width*0+n*72,20);g.clip();say(g,s,x,y,`500 ${z}px Lexend,Inter,sans-serif`,'#f4f7ee','left');g.restore()};
  E.live=(g,t,P,N,big)=>{
    /* bell and owl */
    g.save();g.beginPath();g.rect(18,-190,38,30);g.clip();g.translate(37,-186);g.scale(.84,.84);g.rotate(bell.x*.7);pen(g,css(P.ink),1.6);line(g,0,-4,0,2);g.beginPath();g.moveTo(-9,17);g.bezierCurveTo(-6,12,-7,2,0,1);g.bezierCurveTo(7,2,6,12,9,17);g.closePath();fill(g,'#ffc53d');ball(g,-bell.x*9,18.5,2.6,'#c98a12');g.restore();if(abs(bell.v)>1.4){pen(g,css(P.sun,.8),1.5);for(const q of [-1,1])for(const r of [24,30]){g.beginPath();g.arc(37,-175,r,q>0?-.5:PI-.5,q>0?.5:PI+.5);g.stroke()}}
    /* the window: Mr. Okafor at the board, Maya at her desk */
    g.save();pill(g,-74,-100,178,80,9);g.clip();if(N)glow(g,16,-90,110,'#fff2cc',.45);
    const e=les>0?LES-les:0,k=les>0?1:0,w1=k?smooth(e/.8):1,w2=k?smooth((e-1.1)/.8):0,w3=k?smooth((e-2.2)/.7):0;chalk(g,'2/3 + 1/4',-20,-82,w1);chalk(g,'8/12 + 3/12',-20,-70,w2);chalk(g,'= 11/12',-20,-58,w3);if(w3>.9){pen(g,'#ffd166',1.4);line(g,24,-57,27,-54,33,-62)}
    const wr=k&&e<2.9,hx=wr?mix(-16,24,e<.8?w1:e<1.9?w2:w3)*1:-16,hy=wr?(e<.9?-80:e<2?-68:-57)+22:0,ph=sin(t*1.1)*1.2;
    worker(g,wr?hx-22:-52,-22,OK,{turn:wr?0:.0,R:wr?[hx-(hx-22)-8,-46,hx-(hx-22)-1,hy-20+18]:[10,-40,19,-46+ph],L:[-6,-24,8,-20],front:1});
    /* her hand goes up, and an idea with it */
    const up=k?smooth((e-.1)/.4)*(1-smooth((e-2.2)/.5)):moment(max(0,sin(t*.4+1)*1.2-.7),1,1,1)*0,joy=k?smooth((e-2.6)/.3)*smooth((LES-e)/.4):0;
    worker(g,74,-20-joy*abs(sin(t*9))*4,MAYA,{dir:-1,s:.82,turn:joy,R:[6,-42,mix(14,9,up),mix(-18,-72,up)],L:joy>.3?[-16,-50,-15,-68-sin(t*9)*2]:[0,-24,12,-18+sin(t*6)*(k?0:.8)],front:1});
    box(g,46,-34,48,5,2,'#b98a5a');box(g,50,-38,15,4,1,'#ffffff');box(g,80,-46,4,12,1,css(P.pop));
    if(joy>.1){glow(g,68,-86,20,'#ffd84d',.7*joy);ball(g,68,-88,5*joy,'#ffd84d');box(g,66,-84,4,4,1,'#8a6a2a')}
    g.fillStyle='rgba(255,255,255,.16)';poly(g,-60,-100,-40,-100,-74,-34,-74,-68);g.fill();g.restore();pen(g,css(P.trim),3.4);pill(g,-74,-100,178,80,9);g.stroke();g.lineWidth=1.8;line(g,15,-20,15,-14);
    /* the door */
    const o=E.C.open,dx=118,dw=48;g.beginPath();g.moveTo(dx,-4);g.lineTo(dx,-70);g.arc(dx+24,-70,24,PI,0);g.lineTo(dx+dw,-4);g.closePath();fill(g,css(P.lit));if(o>.05)glow(g,dx+24,-46,56,P.lit,.5*o);g.save();g.clip();box(g,dx,-96,dw*(1-o*.8),94,0,css(P.pop));if(o<.6){box(g,dx+9,-82,(dw-18)*(1-o*.8),32,8,css(N?'#ffe9b0':'#fff6e2'));ball(g,dx+(dw-8)*(1-o*.8),-38,2.4,css(P.ink))}g.restore();g.beginPath();g.moveTo(dx,-4);g.lineTo(dx,-70);g.arc(dx+24,-70,24,PI,0);g.lineTo(dx+dw,-4);pen(g,css(P.trim),3.2);g.stroke();
    /* the owl, on the roof */
    g.save();g.translate(98,-163);const f=owl.flap>0?abs(sin(t*16))*smooth(owl.flap*3):0;g.translate(0,-f*9);for(const q of [-1,1]){g.save();g.scale(q,1);g.rotate(-f*.9);dot(g,9,-13,4.4,10,-.25);fill(g,'#7a5238');g.restore()}dot(g,0,-13,10,13);fill(g,'#9a6b48');dot(g,0,-9,6.5,8);fill(g,'#e9cfa8');g.save();g.translate(owl.turn*3,-23);dot(g,0,0,10.5,8.6);fill(g,'#9a6b48');poly(g,-9,-4,-10.5,-13,-2,-7);g.fill();poly(g,9,-4,10.5,-13,2,-7);g.fill();const bl=sin(t*.9)>.975?.12:1;for(const q of [-1,1]){ball(g,q*4.2+owl.turn,0,4.2,'#fff6da');dot(g,q*4.2+owl.turn*2,0,2,2.2*bl);fill(g,'#23172e')}poly(g,-1.6+owl.turn*1.5,2,1.6+owl.turn*1.5,2,owl.turn*1.5,5.4);fill(g,'#ffb01f');g.restore();pen(g,'#ffb01f',1.6);line(g,-3,-1,-3,1);line(g,3,-1,3,1);g.restore();
    /* numbered blocks: they hop as you brush past */
    for(let i=0;i<NB;i++){const x=-98-i*26,h=sin(hop[i]*PI)*13;if(x<-E.half-30)break;box(g,x-12.5,-15-h,25,15,2.5,css(i%4===1?P.sun:i%4===3?P.mint:lerpc(col(P.far),col(P.trim),i%2?.2:.42),i%4===1||i%4===3?.92:1));say(g,String((i+1)%10),x,-7-h,'700 9px Lexend,Inter,sans-serif',css(i%4===0&&!N?'#ffffff':i%2&&N?'#2a1d5c':P.ink))}
    if(big){/* a swing */
      pen(g,css(P.pop),4);line(g,356,0,368,-104);line(g,380,0,368,-104);line(g,416,0,428,-104);line(g,440,0,428,-104);line(g,364,-104,432,-104);
      for(const q of SW){const L=74,a=q.s.x,x=q.x+sin(a)*L,y=-104+cos(a)*L;pen(g,css(P.ink,.7),1.3);line(g,q.x-5,-104,x-5,y);line(g,q.x+5,-104,x+5,y);if(q.on<.5){pen(g,css(P.trim),3.4);line(g,x-9,y,x+9,y);person(g,q.cx,q.o,q.p,1,1,q.mv,2-sin(q.on*PI)*9,q.w);continue}g.save();g.translate(x,y);g.rotate(-a*.8);g.scale(.74,.74);g.translate(0,27);sitter(g,0,q.o,a>=0||1?1:-1,t,q.w,0,[7,-44,4,-60],a*.3);g.restore();pen(g,css(P.trim),3.4);line(g,x-9,y,x+9,y)}}};
  E.top=(g,t,P,N,big)=>{PL.forEach((p,i)=>{if((!big&&i)||(!p.on&&!p.held))return;g.save();g.translate(p.x,p.y);g.rotate(p.vx<0?p.a+PI:p.a);g.scale(p.vx<0?-1:1,1);g.scale(p.held?1.3:1.1,p.held?1.3:1.1);poly(g,14,0,-13,-8,-8,0);fill(g,p.c);poly(g,14,0,-8,0,-11,6);fill(g,tone(p.c,P.trim,.35));poly(g,14,0,-9,1.5,-4,5);fill(g,tone(p.c,P.trim,.55));g.restore()})};
  E.bit=(g,q,P)=>{if(q.k==='*'){say(g,q.s,0,0,'700 11px Lexend,Inter,sans-serif',css(q.c||P.trim))}else ball(g,0,0,2.4,css(P.sun))};
  E.toy=()=>[PL[0].x,PL[0].y];
  E.touch=(x,y,big)=>{for(let i=0;i<(big?2:1);i++){const p=PL[i];if(p.on&&hypot(x-p.x,y-p.y)<24)return{grab(){p.held=1;p.on=0},move(X,Y){p.vx=(X-p.x)*12;p.vy=(Y-p.y)*12;if(hypot(X-p.x,Y-p.y)>1)p.a=atan2(p.vy,p.vx);p.x=X;p.y=min(-18,Y)},drop(vx,vy){p.held=0;throw_(p,clamp(vx,-330,330)||90,clamp(vy,-260,200))},tap(){p.held=0;throw_(p,p.vx<0?-190:190,-130)}}}
    if(abs(x-98)<16&&y<-158&&y>-202)return{tap(){owl.flap=1.1;E.fx.add(110,-196,10,-20,{k:'*',s:'?',life:1.4})}};
    if(abs(x-37)<22&&y<-158&&y>-210)return{tap(){bell.v+=7}}};
  E.touch2=(x,y,big)=>{if(x>-74&&x<104&&y<-18&&y>-102)return{tap(){if(!(les>0))les=begin(LES)}};
    if(y>-20&&y<4&&x<-86)return{tap(){const a=round((-98-x)/26);for(let i=0;i<NB;i++)setTimeout(()=>hop[i]=1,calm.matches?0:abs(i-a)*70)}};
    if(big){for(const q of SW)if(abs(x-(q.on<1?q.cx:q.x+sin(q.s.x)*70))<22&&y<(q.on<1?4:-14)&&y>-90)return{tap(){if(q.on>=1)q.s.v+=(q.s.v<0?-1:1)*1.5;waving(q)}};}};
  E.moment=[20,-60];E.beats=[.7,1.7,2.9,3.6];
  E.about=/tutor|math|algebra|fraction|homework|assess|\bsat\b|\bact\b|grade|reading|session|student|chemistry|calculus/;
  E.tell=(l,is,q)=>is(/much|price|cost|\$/)?'Sessions are $45 an hour, or $400 for ten. The first assessment is free.':is(/answer|homework|2\/3|fraction|help with/)?'I give hints, not answers. What’s the smallest number that 3 and 4 both divide into?':is(/subject|teach|do you (?:do|tutor|have)/)?'Math from grade 3 through calculus, reading, writing, chemistry and test prep.':is(/book|assess|start|session|trial|free/)?`Your free assessment is ${q.when('Wednesday','4:00 pm')}. A tutor will meet you on video.`:null;
  return E;
}

/* 5. Halftone Paper Co.: a corner shop printed in black, pink and yellow dots */
function shop(){
  const pal=[{sky:'#ffe1ec',low:'#fff6d8',ground:'#ffc4d8',floor:'#ff9dbf',ink:'#121212',paper:'#ffffff',pink:'#ff3d7f',yel:'#fff066',blue:'#3f8cff',mint:'#6fe0c0',sun:'#fff066',far:'#ffcfe0',room:'#fff6d8',lit:'#fff066',leaf:'#3f8cff',leaf2:'#7ab2ff',dots:'#ff8fb5'},
    {sky:'#1a0d14',low:'#3a1428',ground:'#14090f',floor:'#0d060a',ink:'#ffe1ec',paper:'#26131c',pink:'#ff3d7f',yel:'#fff066',blue:'#5aa0ff',mint:'#6fe0c0',sun:'#fff2a8',far:'#2d1220',room:'#fff0b0',lit:'#fff066',leaf:'#2f62b8',leaf2:'#4a83dd',dots:'#7a1f45'}];
  const F=(z,w=700)=>`${w} ${z}px "Space Grotesk",Inter,sans-serif`,ROSA={top:'#3f8cff',skin:SKIN[1],hair:'#17131f',cut:'bun',apron:'#fff066'},WR=4.2;
  const E=place({id:'shop',name:'Halftone Paper Co.',who:'Halftone help',font:F(20),pal,ink:['#d81b60','#ff6a9d'],say:{x:30,y:-186,top:-206},door:140,seed:7,from:-30,
    staff:{x:-46,y:-30,cap:'Rosa, the owner, gets an alert',who:'Refund request',a:'Ellis asks for $18.50 back: the planner came bent.',btn:'Open the chat',done:'In the chat',ok:'You are in the chat. Refund it in your shop; Ellis can ask me about the order.'},
    qa:[['Do you have the sage notebook?','Yes! There are 4 in the shop and 12 online. Shall I hold one until 6?'],['Is the linen notebook lay-flat?','It is. It’s thread-bound, so it opens flat on any page.'],['Any ocean ink left?','Just 1 bottle, in the shop. Want me to hold it?']],
    headline:['Your front desk checks stock','while you wrap.'],
    cast:[{top:'#fff066',leg:'#121212',hair:'#121212',skin:SKIN[2],cut:'bob',hem:-24,flare:3,prop:'bag',bag:'#ff3d7f'},{top:'#ff3d7f',leg:'#23243a',hair:'#d9a860',skin:SKIN[0],cut:'hat',hat:'#121212',prop:'bag',bag:'#ffffff'},{top:'#ffffff',leg:'#3f8cff',hair:'#6b3a20',skin:SKIN[3],cut:'curl',prop:'bag',bag:'#fff066'}],more:[{top:'#6fe0c0',leg:'#121212',hair:'#17131f',skin:SKIN[4],cut:'short',scarf:'#ff3d7f'},{top:'#121212',leg:'#ff3d7f',hair:'#c46a3a',skin:SKIN[0],cut:'bun',hem:-22,flare:4}],
    ride:{k:'box',load:'#ff3d7f',bike:'#121212',top:'#fff066',leg:'#3f8cff',hair:'#121212',skin:SKIN[2],cut:'short'},
    trees:h=>h>345?[{x:-300},{x:-600,s:1.15},{x:400,s:1.15}].map(q=>({...q,layer:1})):[{x:-218,s:.95,layer:1},{x:234,s:1,layer:1}],
    wood:P=>({leaf:P.leaf,leaf2:P.leaf2,trunk:P.ink})});
  let wr=0,stamp=0,spin=0,sv=.5,sheet=0,bus=null,busW=16,box_=0,ref=0,nap=0;const BIRD=[-176,-150,196,214].map((x,i)=>({x,o:x,y:0,u:1,d:i%2?1:-1,p:i,w:1+i*.7,h:0})),CR=[0,1,2,3,4].map(i=>({x:0,y:0,on:0,t:0,i})),TAPE={x:-128,y:-9,held:0,v:0,a:0,L:-128};
  const crane=(g,x,y,s,f,c,P)=>{g.save();g.translate(x,y);g.scale(s,s);pen(g,css(P.ink),1.1);poly(g,0,0,-6,-f*13-1,4,-2);fill(g,c);g.stroke();poly(g,-6,2,4,-3,9,2,2,5);fill(g,c);g.stroke();poly(g,9,2,15,-7,19,-6,16,-5);fill(g,c);g.stroke();poly(g,-6,2,-15,-5,-4,4);fill(g,c);g.stroke();poly(g,1,0,8,-f*13,6,1);fill(g,tone(c,P.ink,.12));g.stroke();g.restore()};
  const post=()=>{CR.forEach((q,i)=>{q.on=1;q.t=-i*.22;q.x=-104;q.y=-52});box_=1};
  E.settle=()=>{bus=null;for(const q of CR)q.on=0;for(const b of BIRD)if(b.u<1){b.u=1;b.x=b.z}};
  E.low=()=>{ref=0};E.approve=()=>{ref=1;stamp=1;for(let i=0;i<10;i++)E.fx.add(-46,-34,cos(i*.63)*52,sin(i*.63)*40-20,{k:'d',g:60,life:1.1,i})};E.knock=()=>{sheet=1};E.answered=()=>{sheet=1;sv+=4};
  /* flat dots that shrink across a shape: the shop's own print */
  const dots=(g,x,y,w,h,s,c,dir=1)=>{g.fillStyle=c;for(let j=0;j*s<h;j++)for(let i=0;i*s<w;i++){const u=dir>0?j*s/h:1-j*s/h,r=s*.46*(1-u);if(r>.35){dot(g,x+i*s+(j%2)*s/2,y+j*s,r);g.fill()}}};
  E.back=g=>{const P=E.P,N=E.dark,W=E.half+60,big=wideOn(E),k=css(P.ink);
    /* the block behind: flat towers with dots fading up them */
    const T=big?[[-540,84,150],[-420,96,112],[230,84,132],[520,90,160],[610,96,112]]:[[-250,84,120],[206,84,132]];for(const [x,w,h] of T){g.fillStyle=css(P.far);g.fillRect(x,-h,w,h);g.save();g.beginPath();g.rect(x,-h,w,h);g.clip();dots(g,x,-h,w,h,7,css(P.dots,N?.55:.6));g.restore()}
    /* zebra crossing curb */
    for(let x=-W;x<W;x+=44)box(g,x,-1,22,4,0,k);
    /* the shop: a black shadow, then paper-white walls */
    g.fillStyle=k;g.fillRect(-78,-168,270,168);box(g,-86,-176,268,176,0,css(P.paper));pen(g,k,3);g.strokeRect(-86,-176,268,176);
    /* sign band, pink with dots, and the big HP mark */
    g.fillStyle=css(P.pink);g.fillRect(-86,-176,268,40);g.save();g.beginPath();g.rect(-86,-176,268,40);g.clip();dots(g,-86,-137,268,34,6.5,css('#121212',.22),1);g.save();g.translate(0,-313);g.scale(1,1);g.restore();g.restore();pen(g,k,3);g.strokeRect(-86,-176,268,40);
    fitted(g,'HALFTONE PAPER CO.',48,-155,240,24,z=>F(z),'#121212');
    /* window and shelves */
    g.fillStyle=css(P.room);g.fillRect(-72,-106,176,84);g.save();g.beginPath();g.rect(-72,-106,176,84);g.clip();
    for(let r=0;r<2;r++){const y=-82+r*24;for(let i=0;i<9;i++){const c=['#9fb8a0','#ff7aa8','#3f8cff','#ffb36b','#7a6cff','#fff066'][(i+r*2)%6],x=20+i*9.4,h=13+(i*7+r*3)%5;box(g,x,y-h,8,h,0,c);pen(g,'#121212',1);g.strokeRect(x,y-h,8,h)}g.fillStyle='#121212';g.fillRect(17,y,90,2.2)}
    for(let i=0;i<4;i++){g.save();g.translate(-60+i*17,-92);g.rotate((rnd(i,3)-.5)*.2);box(g,-6,-6,12,15,0,['#ffffff','#ff7aa8','#ffffff','#6fe0c0'][i]);pen(g,'#121212',1);g.strokeRect(-6,-6,12,15);dots(g,-5,-5,11,13,3,'#121212',i%2?1:-1);g.restore()}g.restore();
    pen(g,k,3);g.strokeRect(-72,-106,176,84);
    /* pencil lamp post */
    if(big)for(const x of [-352]){box(g,x-5,-126,10,126,0,css(P.yel));pen(g,k,2);g.strokeRect(x-5,-126,10,126);line(g,x,-126,x,0);poly(g,x-5,-126,x+5,-126,x,-146);fill(g,'#f2d3b0');g.stroke();poly(g,x-1.8,-139,x+1.8,-139,x,-146);fill(g,k);box(g,x-5,-8,10,8,0,css(P.pink));g.strokeRect(x-5,-8,10,8)}
  };
  E.tick=(dt,t,c,big)=>{if(wr>0)wr-=dt;stamp=max(0,stamp-dt*2);sheet=max(0,sheet-dt*.8);box_=max(0,box_-dt*1.3);sv+=(.35-sv)*near(dt,.9);spin+=sv*dt;nap=max(0,nap-dt);
    CR.forEach(q=>{if(!q.on)return;q.t+=dt;if(q.t<0)return;q.x=-104+sin(q.t*1.3+q.i)*22+(q.i-2)*q.t*24;q.y=-52-q.t*46-sin(q.t*2+q.i)*5;if(q.t>4.2)q.on=0});
    for(const b of BIRD){if(!big&&abs(b.o)>240)continue;if(b.u<1){b.u=min(1,b.u+dt/1.8);b.x=mix(b.a,b.z,smooth(b.u));b.h=sin(b.u*PI)*62}else{b.h=0;b.w-=dt;const near_=c.on&&hypot(c.x-b.x,c.y+8)<26&&hypot(c.vx,c.vy)>60;if(near_)fly(b);else if(b.w<0){b.w=1.2+rnd(b.x,3)*3;b.d=rnd(b.x,5)>.5?1:-1;b.g=b.x+b.d*18;if(abs(b.g-b.o)>40)b.g=b.o}if(b.g!==undefined&&abs(b.g-b.x)>1){b.d=sign(b.g-b.x);b.x+=b.d*dt*13;b.p+=dt*9}}}
    if(!TAPE.held){TAPE.x+=(-128-TAPE.x)*near(dt,1.1);TAPE.y+=(-9-TAPE.y)*near(dt,9)}
    if(big){if(bus){bus.x+=bus.d*dt*(bus.w>0?0:88);if(bus.w>0)bus.w-=dt;if(abs(bus.x)>E.half+160)bus=null}else if((busW-=dt)<0){busW=32;bus={d:rnd(t,2)>.5?1:-1,w:0,c:0};bus.x=-bus.d*(E.half+150)}}};
  const fly=b=>{if(b.u<1)return;b.a=b.x;b.z=b.o+(rnd(b.x,7)-.5)*70;b.d=sign(b.z-b.a)||1;b.u=0;b.g=undefined};
  const pigeon=(g,b,t,P)=>{g.save();g.translate(b.x,4-b.h);g.scale(b.d,1);const f=b.u<1,wk=!f&&b.g!==undefined&&abs(b.g-b.x)>1,hd=wk?sin(b.p)*2.2:sin(t*.8+b.p)>.75?3:0,dn=!wk&&sin(t*.8+b.p)>.75?abs(sin(t*7))*6:0;if(!f){pen(g,'#ff3d7f',1.3);line(g,-1,-4,-1+(wk?sin(b.p)*2:0),0);line(g,2,-4,2-(wk?sin(b.p)*2:0),0)}
    g.beginPath();g.moveTo(-14,-6);g.bezierCurveTo(-6,-15,5,-15,8,-10);g.bezierCurveTo(8,-3,-4,-1,-14,-6);fill(g,'#8f9bb8');pen(g,css(P.ink),1);g.stroke();if(f){const u=sin(t*24+b.p);poly(g,-6,-9,5,-10,-4,-10-u*16);fill(g,'#c3cbe0');g.stroke()}else{dot(g,-3,-8,6.5,3.4,.15);fill(g,'#c3cbe0')}
    dot(g,9+hd*.6,-14+dn,3.7);fill(g,'#5c6a94');g.stroke();dot(g,7+hd*.4,-10.5+dn*.4,3,2.6);fill(g,'#4cc3a5');ball(g,10.4+hd*.6,-14.6+dn,.9,'#fff066');poly(g,12.4+hd*.6,-14.6+dn,16+hd*.6,-13+dn,12.2+hd*.6,-12.6+dn);fill(g,'#ffb01f');g.restore()};
  E.live=(g,t,P,N,big)=>{const k=css(P.ink);
    /* the bus, with a printed side */
    /* Rosa, wrapping and stamping */
    g.save();g.beginPath();g.rect(-71,-105,174,82);g.clip();if(N)glow(g,0,-80,110,'#fff2a8',.5);const e=wr>0?WR-wr:0,on=wr>0,fold=on?smooth((e-.2)/.7):0,tie=on?smooth((e-1.1)/.6):0,up=on?smooth((e-2)/.3)*(1-smooth((e-2.35)/.1)):0,hit=on&&e>2.42&&e<2.7?1:0,give=on?smooth((e-3)/.4)*smooth((WR-e)/.35):0,busy=on?0:sin(t*2.1);
    worker(g,-34,-24,ROSA,{turn:give,b:-hit*1,L:[-14,-26,mix(-20+busy*2,-13,fold),mix(-16,-20,fold)+(give>.1?-22*give:0)],R:[14,-28,mix(mix(18-busy*2,10,fold),12,up),mix(-16,-21,fold)-up*32-give*22],front:1});
    /* the parcel */
    const py=-36-give*18;g.save();g.translate(-34,py);const pw=mix(34,26,fold),ph=mix(4,16,fold);box(g,-pw/2,-ph+4,pw,ph,0,'#ff7aa8');g.save();g.beginPath();g.rect(-pw/2,-ph+4,pw,ph);g.clip();dots(g,-pw/2,-ph+4,pw,ph+4,5,'#ffffff',-1);g.restore();pen(g,'#121212',1.6);g.strokeRect(-pw/2,-ph+4,pw,ph);if(tie>0){g.strokeStyle='#121212';g.lineWidth=2;line(g,0,4,0,4-ph*tie);line(g,-pw/2,-4,-pw/2+pw*tie,-4);if(tie>.9){dot(g,-4,-14,4,2.6,.5);fill(g,'#fff066');g.lineWidth=1.2;g.stroke();dot(g,4,-14,4,2.6,-.5);fill(g,'#fff066');g.stroke()}}g.restore();
    if(on&&e>1.7&&e<2.9){const sy=py-14-up*32;box(g,-28,sy-9,12,5,2,'#121212');box(g,-24,sy-16,4,8,1,'#ff3d7f')}
    if(hit){pen(g,'#121212',1.8);for(let i=0;i<7;i++){const a=PI+i*PI/6;line(g,-34+cos(a)*20,py-6+sin(a)*16,-34+cos(a)*28,py-6+sin(a)*24)}}
    g.fillStyle='#121212';g.fillRect(-72,-32,106,3);box(g,-72,-29,106,10,0,css(P.pink));
    /* a rack of postcards, turning */
    g.save();g.translate(66,-26);pen(g,'#121212',1.8);line(g,0,2,0,-4);for(let i=0;i<5;i++){const a=spin+i*TAU/5,z=cos(a),x=sin(a)*17;if(z<-.1)continue;g.save();g.translate(x,-14);g.scale(max(.12,abs(z)),1);box(g,-7,-8,14,18,0,['#ff7aa8','#fff066','#6fe0c0','#ffffff','#3f8cff'][i]);dots(g,-6,-7,13,15,4,'#121212',i%2?1:-1);pen(g,'#121212',1.2);g.strokeRect(-7,-8,14,18);g.restore()}g.restore();
    g.fillStyle='rgba(255,255,255,.3)';poly(g,-60,-106,-44,-106,-72,-46,-72,-80);g.fill();g.restore();
    /* awning in black and white, with a pink edge */
    const n=13,ax=-90,aw=276;for(let i=0;i<n;i++){const s=sin(t*1.3+i*.6)*.7,x=ax+i*aw/n,w=aw/n;poly(g,x+3,-136,x+w+3,-136,x+w,-118+s,x+w/2,-112+s,x,-118+s);fill(g,i%2?'#ffffff':'#121212');pen(g,k,1.4);g.stroke()}
    /* the door, a sheet of yellow */
    const o=E.C.open,dx=116,dw=50;g.fillStyle=css(P.lit);g.fillRect(dx,-104,dw,104);if(o>.05)glow(g,dx+25,-50,60,P.lit,.5*o);const dk=dw*(1-o*.8);box(g,dx,-104,dk,104,0,css(P.blue));box(g,dx+dk*.16,-94,dk*.68,50,0,css(N?'#fff0b0':'#ffffff'));pen(g,k,2);if(dk>16)g.strokeRect(dx+dk*.16,-94,dk*.68,50);ball(g,dx+dk*.86,-34,2.6,'#fff066');pen(g,k,3);g.strokeRect(dx,-104,dw,104);
    g.save();g.translate(dx+dk*.5,-74);g.rotate(sin(t*12)*sheet*.14);if(dk>22){box(g,-14,-6,28,12,0,css(P.yel));pen(g,k,1.3);g.strokeRect(-14,-6,28,12);say(g,'OPEN',0,.6,F(8),'#121212')}g.restore();
    /* the returned planner by the door of the counter, until Rosa opens the chat */
    if(!ref){g.save();g.translate(-10,-33);g.translate(0,-abs(sin(t*2.2))*2.4);box(g,-7,-11,14,11,0,'#7a6cff');pen(g,'#121212',1.4);g.strokeRect(-7,-11,14,11);ball(g,7,-12,4.6,'#ff3d7f');say(g,'!',7,-11.6,F(7),'#ffffff');g.restore()}if(stamp>0){g.save();g.globalAlpha*=stamp;g.translate(-34,-58);g.rotate(-.2);pen(g,'#0c8a5a',2.4);g.strokeRect(-31,-9,62,18);say(g,'PASSED ON',0,.8,F(8.5),'#0c8a5a');g.restore()}
    /* the letter box */
    g.save();g.translate(-104,0);const j=box_>0?abs(sin(t*16))*box_*3:0;g.translate(0,-j);box(g,-13,-58,26,58,4,css(P.pink));pen(g,k,2.6);pill(g,-13,-58,26,58,4);g.stroke();box(g,-8,-48,16,4,1,k);box(g,-8,-36,16,14,0,'#ffffff');pen(g,k,1.2);g.strokeRect(-8,-36,16,14);line(g,-8,-36,0,-29,8,-36);box(g,-15,-4,30,5,1,k);g.restore();
    /* a roll of tape: pull it and it unrolls */
    if(TAPE.x<-131||TAPE.held||TAPE.x>-125){const a=min(-128,TAPE.x),b=max(-128,TAPE.x);g.save();g.beginPath();g.rect(a,-7,b-a,7);g.clip();g.fillStyle=css(P.yel);g.fillRect(a,-6,b-a,6);g.fillStyle='#ff3d7f';for(let x=floor(a/12)*12;x<b;x+=12){poly(g,x,0,x+5,0,x+11,-6,x+6,-6);g.fill()}g.restore()}
    g.save();g.translate(TAPE.x,-11);g.rotate((TAPE.x+128)/11);ball(g,0,0,11,css(P.yel));pen(g,k,2);g.stroke();for(let i=0;i<6;i++){g.rotate(TAU/6);line(g,6.5,0,10,0)}ball(g,0,0,5,css(P.paper));g.stroke();g.restore();
    CR.forEach(q=>{if(q.on&&q.t>0){g.save();g.globalAlpha*=clamp(q.t*4)*clamp((4.2-q.t)*1.5);crane(g,q.x,q.y,.95,abs(sin(q.t*8+q.i)),['#ffffff','#fff066','#ff7aa8','#6fe0c0','#ffffff'][q.i],P);g.restore()}});
    for(const b of BIRD)if(big||abs(b.o)<240)pigeon(g,b,t,P);
    if(big&&bus){g.save();g.translate(bus.x,16);g.fillStyle='rgba(15,18,50,.14)';dot(g,0,0,86,4);g.fill();const jy=bus.w>0?0:abs(sin(t*13))*.8;g.translate(0,-jy);box(g,-84,-66,168,56,8,css(P.yel));g.save();pill(g,-84,-66,168,56,8);g.clip();dots(g,-84,-30,168,24,8,'#ff3d7f',-1);g.restore();pen(g,k,2.6);pill(g,-84,-66,168,56,8);g.stroke();for(let i=0;i<5;i++){const x=-76+i*31;g.save();pill(g,x,-59,26,24,3);g.clip();g.fillStyle=N?'#fff6c8':'#cfe6ff';g.fillRect(x,-59,26,24);if(i%2===0||bus.c){const w=bus.w>0;ball(g,x+13,-45,5.6,SKIN[i]);dot(g,x+13,-49,5.8,3.6);fill(g,['#3b2320','#d9a860','#17131f','#6b3a20','#c46a3a'][i]);box(g,x+6,-40,14,9,4,['#3f8cff','#ff3d7f','#6fe0c0','#121212','#ff8a5c'][i]);if(w){pen(g,['#3f8cff','#ff3d7f','#6fe0c0','#121212','#ff8a5c'][i],3);line(g,x+18,-38,x+22+sin(t*11)*1.6,-51)}}g.restore();pill(g,x,-59,26,24,3);g.stroke()}
      say(g,'PAPER TO YOUR DOOR',0,-23,F(11),'#121212');for(const x of [-52,52]){ball(g,x,-9,11,'#121212');ball(g,x,-9,4,'#ffffff')}g.restore()}};
  E.bit=(g,q,P)=>{if(q.k==='d')ball(g,0,0,2+q.i%3*1.3,['#ff3d7f','#fff066','#3f8cff'][q.i%3])};
  E.toy=()=>[TAPE.x,-11];
  E.touch=(x,y,big)=>{if(hypot(x-TAPE.x,y+11)<20)return{grab(){TAPE.held=1},move(X){TAPE.x=clamp(X,-E.half+10,-60)},drop(){TAPE.held=0},tap(){TAPE.x=-200}};
    if(abs(x+104)<18&&y<0&&y>-62)return{tap(){post()}};for(const b of BIRD)if((big||abs(b.o)<240)&&hypot(x-b.x,y+8+b.h)<18)return{tap(){for(const q of BIRD)if(abs(q.x-b.x)<60)fly(q)}};
    if(big&&bus&&abs(x-bus.x)<86&&y<14&&y>-54)return{tap(){bus.w=2.6;bus.c=1}}};
  E.touch2=(x,y,big)=>{if(abs(x-66)<24&&y<-20&&y>-52)return{tap(){sv+=9}};if(x>-72&&x<104&&y<-20&&y>-106)return{tap(){if(!(wr>0))wr=begin(WR)}};
    if(y<-134&&y>-178&&x>-86&&x<182)return{tap(){sheet=1;for(let i=0;i<14;i++)E.fx.add(-70+i*18,-150,(rnd(i,x)-.5)*60,-30-rnd(i,y)*40,{k:'d',g:90,life:1.5,i})}};
    };
  E.moment=[-34,-60];E.beats=[.9,1.7,2.55,3.5];
  E.about=/notebook|\bink\b|\bpens?\b|planner|postcard|washi|paper|stationer|in stock|\bstock\b|order|parcel|ship|sharpener|sticker|gift|wrap|halftone/;
  E.refund='Sign in, and I’ll pass your refund request to the shop’s team. They refund in the shop itself.';
  E.tell=(l,is,q)=>is(/notebook|sage|linen/)?'Yes! The sage notebook is in stock: 4 in the shop and 12 online.':is(/\bink\b|\bpens?\b/)?'Just 1 bottle of ocean ink left, in the shop. Want me to hold it?':is(/planner|calendar/)?'The weekly planner is sold out for now. The restock is due soon.':is(/postcard/)?'Plenty: 23 postcard sets in the shop and 40 online.':is(/order|track|parcel|where/)?'I can check that. What’s your order number? It starts with HP.':is(/ship|deliver/)?'We ship every weekday, and orders over $40 go free this weekend.':is(/hold|keep|save/)?'Held at the counter until 6 pm today.':null;
  return E;
}

/* 6. Marlow Hair Studio: an arched green salon under wisteria, with a garden that likes a trim too */
function salon(){
  const pal=[{sky:'#e3f4e8',low:'#fbfffb',ground:'#bfe3cb',floor:'#a9d7b9',ink:'#13302a',wall:'#0e7c66',wall2:'#0b6a57',cream:'#fbfff9',gold:'#d9a441',sun:'#fff2b8',far:'#cfe9d7',far2:'#bfe0ca',room:'#f6fbf0',lit:'#ffe9b4',leaf:'#3f9a72',leaf2:'#63b98d',wis:'#a98be0',wis2:'#c9b3f2',pot:'#e8a07a'},
    {sky:'#0d221c',low:'#1d4538',ground:'#0a1c17',floor:'#071511',ink:'#e3f4e8',wall:'#12806a',wall2:'#0c6553',cream:'#dff3e6',gold:'#e8bd62',sun:'#f4f7dc',far:'#143329',far2:'#1a3f33',room:'#ffe7ad',lit:'#ffe3a0',leaf:'#2b7a58',leaf2:'#469a74',wis:'#8468c4',wis2:'#a78ce0',pot:'#a86a4c'}];
  const F=(z,w=600,i='')=>`${i}${w} ${z}px Fraunces,"Instrument Serif",serif`,PRI={top:'#fbfff9',skin:SKIN[2],hair:'#17131f',cut:'bun',apron:'#13302a'},CU=5,
    LOOK=[['#3b2320','bob'],['#c2553a','curl'],['#e0a83c','bob'],['#8f5bd0','bun'],['#2f8f88','curl']];
  const E=place({id:'salon',name:'Marlow Hair Studio',who:'Marlow front desk',font:F(20),pal,ink:['#0e7c66','#9ee0b8'],say:{x:46,y:-192,top:-208},door:142,seed:8,from:-50,
    staff:{x:-30,y:-60,cap:'Priya writes in',who:'Priya',q:'What did Jordan have last time?',a:'A clear gloss with a touch of copper, 20 minutes. It’s in the file.'},
    qa:[['Do you do curly cuts?','We do. Priya and Ana cut curls dry, so you see the shape as it goes.'],['What does a gloss cost?','$65 on its own, or $40 with a cut. It takes about 30 minutes.'],['Is Saturday free?','Priya is free Saturday at 11:00 am. Shall I book it?']],
    headline:['Your front desk fills the chair','while you cut.'],
    cast:[{top:'#c2255c',leg:'#13302a',hair:'#c46a3a',skin:SKIN[0],cut:'curl',hem:-24,flare:3,prop:'bag',bag:'#13302a'},{top:'#f3c97a',leg:'#2f4a5c',hair:'#17131f',skin:SKIN[4],cut:'bun',scarf:'#0e7c66'},{top:'#7fb6d8',leg:'#33303f',hair:'#6b3a20',skin:SKIN[3],cut:'short'}],more:[{top:'#f5f0e6',leg:'#0e7c66',hair:'#8f5bd0',skin:SKIN[1],cut:'bob',hem:-22,flare:4},{top:'#0e7c66',leg:'#33303f',hair:'#d9a860',skin:SKIN[0],cut:'bun',prop:'bag',bag:'#c2255c'}],
    ride:{k:'box',load:'#fbfff9',bike:'#0e7c66',top:'#c2255c',leg:'#13302a',hair:'#d9a860',skin:SKIN[0],cut:'bob'},
    trees:h=>h>345?[{x:-500,s:1.35},{k:'cyp',x:-570,h:150},{x:620,s:1.3}]:[],
    wood:P=>({leaf:P.leaf,leaf2:P.leaf2,trunk:'#7d6350',cyp:.75})});
  let cut=0,was=0,now=1,pole=0,pv=.6,dry=0;const WS=Array.from({length:15},(_,i)=>({x:-92+i*20.5,l:i<2||i>12?34+rnd(i,2)*20:i===2||i===12?10:4,s:swing(34,2.2)})),
    /* three clipped trees: each touch gives one a new shape */
    TP=[{x:-172,k:0,z:1,s:1},{x:-292,k:3,z:1,s:1.2},{x:262,k:1,z:1,s:1.1},{x:214,k:2,z:1,s:.92}].map((q,i)=>({...q,i})),
    PD={x:-126,hop:0,v:0,c:0,wag:0,w:0},HB={x:-34,y:-165,tx:0,ty:0,n:0,w:1,sit:1,go:1.6,away:0},JET=Array.from({length:7},(_,i)=>i);let foun=1;
  const shapes=(g,q,P,t)=>{const l=css(P.leaf),l2=css(P.leaf2),b=(x,y,r)=>{ball(g,x,y,r,l);ball(g,x-r*.28,y-r*.34,r*.42,l2)};if(q.k===0){b(0,-34,17);b(0,-62,12);b(0,-82,7.5)}else if(q.k===1){/* a bird */dot(g,0,-46,22,15,-.15);fill(g,l);ball(g,17,-64,9,l);poly(g,25,-66,34,-63,25,-60);fill(g,l2);poly(g,-18,-48,-40,-66,-30,-40);fill(g,l);dot(g,-3,-48,11,7,-.2);fill(g,l2)}else if(q.k===2){/* a spiral */for(let i=0;i<5;i++){dot(g,sin(i*1.8)*3,-24-i*14,19-i*3.4,8.6-i*.9,-.22);fill(g,i%2?l2:l)}ball(g,1,-92,4.4,l)}else{/* a hare */dot(g,0,-38,15,20);fill(g,l);ball(g,2,-66,10.5,l);for(const e of [-.28,.12]){g.save();g.translate(1,-73);g.rotate(e+sin(t*1.4)*.04);dot(g,0,-14,4,14);fill(g,l);dot(g,0,-14,1.8,10);fill(g,l2);g.restore()}ball(g,-14,-26,5.5,l2)}};
  const onTP=()=>wideOn(E)?TP.slice(0,3):[TP[0],TP[3]];
  /* the hummingbird sits on the vine until the street moves, and comes back to it when it stops */
  const VINE=[-34,-165];E.low=()=>{Object.assign(HB,{x:VINE[0],y:VINE[1],sit:1,go:1.6,away:0})};E.settle=()=>{E.low();PD.hop=PD.v=0};
  E.knock=()=>{dry=1};E.answered=()=>{pv=4;for(const q of WS)q.s.v+=.6;PD.wag=2};
  const arch=(g,x,y,w,h)=>{g.beginPath();g.moveTo(x,y);g.lineTo(x,y-h+w/2);g.arc(x+w/2,y-h+w/2,w/2,PI,0);g.lineTo(x+w,y);g.closePath()};
  E.back=g=>{const P=E.P,N=E.dark,W=E.half+60,big=wideOn(E);
    /* a clipped hedge with arches cut through it */
    g.fillStyle=css(P.far2);const hg=(a,b)=>{g.beginPath();g.moveTo(a,0);g.lineTo(a,-44);for(let x=a;x<b;x+=52){const m=min(b,x+52);g.quadraticCurveTo((x+m)/2,-54,m,-44)}g.lineTo(b,0);g.closePath();g.fill()};hg(-W,-96);hg(200,W);
    /* the front: deep green, two arches, a dentil line and a rounded pediment */
    g.fillStyle=css(P.ink,.1);dot(g,50,1,152,5);g.fill();
    box(g,-90,-160,280,160,2,css(P.wall));g.fillStyle=css(P.wall2);for(let i=0;i<8;i++)g.fillRect(-90+i*40,-128,1.4,128);
    g.beginPath();g.moveTo(-2,-160);g.quadraticCurveTo(50,-194,102,-160);g.closePath();fill(g,css(P.wall));g.beginPath();g.moveTo(6,-161);g.quadraticCurveTo(50,-187,94,-161);g.closePath();fill(g,css(P.wall2));
    /* scissors on the pediment */
    g.save();g.translate(50,-168);pen(g,css(P.gold),2);line(g,-5,-6,5,6);line(g,5,-6,-5,6);for(const q of [-1,1]){dot(g,q*6.6,7.6,2.7);g.stroke()}g.restore();
    box(g,-97,-164,294,7,2,css(P.cream));g.fillStyle=css(P.cream);for(let i=0;i<24;i++)g.fillRect(-90+i*11.8,-157,6,4);
    box(g,-90,-14,280,14,0,css(P.wall2));
    box(g,-80,-151,258,24,2,css(P.wall2));pen(g,css(P.gold),1.1);pill(g,-77,-148.500,252,19,1);g.stroke();fitted(g,'Marlow Hair Studio',49,-138.500,226,19,z=>F(z,600,'italic '),css(P.cream));
    /* the room behind the big arch */
    g.save();arch(g,-72,-18,176,106);g.clip();g.fillStyle=css(P.room);g.fillRect(-72,-126,176,110);g.fillStyle=css(P.far2,.7);for(let i=0;i<8;i++)for(let r=0;r<5;r++){g.beginPath();g.arc(-66+i*24+(r%2)*12,-118+r*22,5,PI,0);g.fill()}g.fillStyle=css('#d9b98f');g.fillRect(-72,-30,176,14);
    /* mirror */
    dot(g,64,-74,21,27);fill(g,css(P.gold));dot(g,64,-74,18,24);fill(g,N?'#cfe6e0':'#dff1f4');poly(g,54,-88,62,-94,56,-62,50,-66);fill(g,'rgba(255,255,255,.6)');box(g,42,-46,46,4,1,'#8a5a3c');for(let i=0;i<4;i++)box(g,46+i*9,-46-8-i%2*4,6,8+i%2*4,1.5,['#c2255c','#0e7c66','#f3c97a','#8f5bd0'][i]);g.restore();
    /* path tiles */
    for(let x=-W;x<W;x+=30){box(g,x,-1.500,28,3,1,css(P.cream,N?.2:.8))}};
  E.tick=(dt,t,c,big)=>{if(cut>0){const a=cut;cut-=dt;const e=CU-cut;if(floor(e*5)!==floor((CU-a)*5)&&e<2.4)E.fx.add(6+rnd(floor(e*9),2)*14,-66,(rnd(floor(e*9),3)-.5)*50,-14,{k:'h',g:90,life:1,c:LOOK[was][0]});if(CU-a<2.7&&e>=2.7){was=now;now=(now+1)%LOOK.length;for(let i=0;i<9;i++)E.fx.add(10,-62,cos(i*.7)*46,sin(i*.7)*36,{k:'*',life:1})}}
    pv+=(.6-pv)*near(dt,.7);pole+=pv*dt;dry=max(0,dry-dt*.5);WS.forEach((q,i)=>{if(c.on&&abs(c.x-q.x)<16&&c.y<-112&&c.y>-176)q.s.v+=clamp(c.vx,-400,400)*dt*.05;q.s.step(dt)});
    for(const q of TP)q.z=min(1,q.z+dt*1.5);PD.v+=(-PD.hop*170-PD.v*8)*dt;PD.hop=max(0,PD.hop+PD.v*dt);PD.wag=max(0,PD.wag-dt);
    HB.away=max(0,HB.away-dt);if(STILL.a>.5){if(E.here&&(HB.go-=dt)<0)HB.sit=0}else HB.sit=HB.away>0?0:1;if(HB.sit){HB.tx=VINE[0];HB.ty=VINE[1]}else if((HB.w-=dt)<0){HB.w=1.4+rnd(t,2)*2;const q=WS[floor(rnd(++HB.n,5)*WS.length)];HB.tx=q.x;HB.ty=-160+q.l+10}HB.x+=(HB.tx-HB.x)*near(dt,2.2);HB.y+=(HB.ty+(HB.sit?0:sin(t*3)*3)-HB.y)*near(dt,2.2);foun+=(1-foun)*near(dt,1.1)};
  E.live=(g,t,P,N,big)=>{
    g.save();arch(g,-72,-18,176,106);g.clip();if(N)glow(g,16,-96,110,'#fff2cc',.4);
    const on=cut>0,e=on?CU-cut:0,sn=on?smooth(e/.4)*(1-smooth((e-2.4)/.3)):.35,sp=on&&e>2.4?smooth((e-2.4)/1.1):0,show=on?smooth((e-3.2)/.4)*smooth((CU-e)/.4):0,[hc,hs]=LOOK[was];
    /* the client in the chair, which swings round to show off the new cut */
    const face=on&&e>2.4?(sp<.5?1:1):0,sx=on?max(.15,abs(cos(sp*PI*2))):1;g.save();g.translate(12,-20);box(g,-3,-14,6,16,1,'#8b93a0');box(g,-14,0,28,4,2,'#6c7480');g.save();g.scale(sx,1);box(g,-15,-24,30,12,5,'#c2255c');box(g,-17,-46,8,30,4,'#a51d4d');
    worker(g,0,-14,{top:'#dfeee6',skin:SKIN[0],hair:hc,cut:hs},{s:.86,turn:show,R:show>.1?[14,-40,15,-60-sin(t*9)*3]:null});g.restore();g.restore();
    /* Priya, with comb and scissors */
    const k=sin(t*(on&&e<2.4?13:1.6)),px=-26-(on&&e>2.4?smooth((e-2.4)/.4)*16*smooth((CU-e)/.5):0);worker(g,px,-16,PRI,{turn:show,L:[-3,-44,mix(15,24,sn),mix(-40,-54,sn)+k*1.6],R:[8,-48,mix(13,27,sn),mix(-44,-60,sn)-k],front:1});
    {const hx=px+mix(16,25,sn),hy=-16+mix(-42,-55,sn)+k*1.6;g.save();g.translate(hx,hy);g.rotate(.2);pen(g,'#5d6b78',1.5);const o=.16+abs(k)*.22;line(g,0,0,cos(-o)*11,sin(-o)*11);line(g,0,0,cos(o)*11,sin(o)*11);g.restore()}
    /* a hood dryer that hums */
    g.save();g.translate(-60,-16);const hm=dry>0?sin(t*40)*dry*.6:0;box(g,-1.5,-52,3,52,1,'#8b93a0');g.beginPath();g.moveTo(-9+hm,-50);g.bezierCurveTo(-11+hm,-72,11+hm,-72,9+hm,-50);g.closePath();fill(g,'#f3c97a');g.restore();
    g.fillStyle='rgba(255,255,255,.2)';poly(g,-34,-126,-14,-126,-56,-18,-76,-18);g.fill();g.restore();arch(g,-72,-18,176,106);pen(g,css(P.cream),3.4);g.stroke();pen(g,css(P.gold),1);arch(g,-68.500,-18,169,102);g.stroke();
    /* door, a narrower arch */
    const o=E.C.open;arch(g,118,-2,48,104);g.save();fill(g,css(P.lit));if(o>.05)glow(g,142,-50,56,P.lit,.5*o);g.clip();const dk=48*(1-o*.8);box(g,118,-110,dk,110,0,css(P.pot));box(g,118+dk*.18,-88,dk*.64,46,dk*.3,css(N?'#ffe9b4':'#fdf6e6'));ball(g,118+dk*.86,-38,2.4,css(P.gold));g.restore();arch(g,118,-2,48,104);pen(g,css(P.cream),3);g.stroke();
    /* the pole: colors that climb as it turns */
    g.save();g.translate(182,-66);box(g,-6,-34,12,54,6,css(P.cream));g.save();pill(g,-6,-30,12,46,0);g.clip();for(let i=-3;i<8;i++){const y=-34+((i*12-pole*18)%48+48)%48;poly(g,-7,y+7,7,y,7,y+5.500,-7,y+12.5);fill(g,css(i%2?P.wall:'#c2255c'))}g.restore();ball(g,0,-36,5,css(P.gold));ball(g,0,21,4,css(P.gold));g.restore();
    /* wisteria */
    pen(g,'#7d6350',3);g.beginPath();g.moveTo(-94,0);g.bezierCurveTo(-104,-60,-90,-110,-98,-158);g.bezierCurveTo(-60,-172,20,-158,80,-166);g.bezierCurveTo(130,-172,170,-160,196,-164);g.stroke();
    for(let i=0;i<26;i++){const x=-98+i*11.5,y=-165+sin(i*1.7)*4;dot(g,x,y,6,3.4,sin(i)*.8);fill(g,css(i%2?P.leaf:P.leaf2))}
    WS.forEach((q,i)=>{g.save();g.translate(q.x,-160);g.rotate(q.s.x+sin(t*.9+i)*.05);for(let j=0;j<7;j++){const u=j/6,r=5.2*(1-u*.72);for(const s of [-1,1])ball(g,s*r*.62,u*q.l+2,r*.8,css((i+j)%2?P.wis:P.wis2))}g.restore()});
    /* the clipped trees, in pots */
    for(const q of onTP()){g.save();g.translate(q.x,0);g.scale(q.s,q.s);const z=q.z<1?1+sin(q.z*PI*2.5)*.12*(1-q.z):1;g.save();g.translate(0,-16);g.scale(z,2-z);g.translate(0,16);pen(g,'#7d6350',3.4);line(g,0,-14,0,-30);shapes(g,q,P,t);g.restore();poly(g,-13,-20,13,-20,9,0,-9,0);fill(g,css(P.pot));box(g,-15,-23,30,5,2,css(P.pot));g.fillStyle='rgba(255,255,255,.22)';g.fillRect(-15,-23,30,2);g.restore()}
    /* a poodle who takes this seriously */
    g.save();g.translate(PD.x,-PD.hop);const pc=['#f7f2ea','#f7b8d0','#b9d7f7','#d9c7f7'][PD.c],pd='#e3dacb',hl=sin(t*1.1)*.05,pf=(x,y,r)=>{for(let i=0;i<6;i++)ball(g,x+cos(i*TAU/6)*r*.5,y+sin(i*TAU/6)*r*.5,r*.62,pc)};g.fillStyle='rgba(15,48,42,.13)';dot(g,2,PD.hop,20,3);g.fill();
    pen(g,'#f1e8da',3.6);line(g,-10,-20,-10,-2);line(g,-5,-20,-5,-2);line(g,10,-20,10,-2);line(g,15,-20,15,-2);for(const x of [-10,-5,10,15])pf(x,-7,4);dot(g,2,-24,14,8);fill(g,'#f1e8da');pf(8,-26,11);const wg=sin(t*(PD.wag>0?18:5))*(PD.wag>0?.5:.16);g.save();g.translate(-11,-28);g.rotate(-.5+wg);pen(g,'#f1e8da',2.6);line(g,0,0,0,-13);pf(0,-16,4.6);g.restore();
    g.save();g.translate(15,-34);g.rotate(hl);pen(g,'#f1e8da',5.500);line(g,-3,6,1,-6);dot(g,3,-10,6.4,5.6);fill(g,'#f1e8da');pill(g,4,-11,13,5,2.5);fill(g,'#f1e8da');ball(g,17,-9.500,1.8,'#22222f');ball(g,6.5,-12,1.2,'#22222f');pf(-3,-7,5);pf(1,-19,7.5);if(PD.wag>0)box(g,10,-6.500,3.4,5,1.6,'#f2798a');g.restore();pen(g,'#c2255c',2.6);line(g,11,-29,18,-32);g.restore();
    if(big){/* a small fountain */
      g.save();g.translate(462,0);dot(g,0,-3,58,8);fill(g,css(P.cream));dot(g,0,-6,50,5.5);fill(g,N?'#2c6f78':'#a5dbe6');box(g,-5,-46,10,42,3,css(P.cream));dot(g,0,-46,22,5);fill(g,css(P.cream));dot(g,0,-48,18,3);fill(g,N?'#2c6f78':'#a5dbe6');pen(g,css('#ffffff',N?.6:.95),1.8);for(const i of JET){const a=(i/6-.5)*2,h=(26+foun*16)*(1-a*a*.35),w=a*40*(.7+foun*.3),s=sin(t*3+i)*1.5;g.beginPath();g.moveTo(0,-50);g.quadraticCurveTo(w*.5,-50-h+s,w,-8);g.stroke()}g.restore();}};
  E.top=(g,t,P)=>{/* a hummingbird: on the vine, with its wings folded, or at the flowers */
    if(HB.sit&&hypot(HB.x-VINE[0],HB.y-VINE[1])<2){g.save();g.translate(HB.x,HB.y);g.scale(-1,1);pen(g,'#23243a',1);line(g,0,-1,0,2);g.rotate(-.62);g.beginPath();g.moveTo(-13,3);g.quadraticCurveTo(-3,-6,5,-5);g.quadraticCurveTo(7,2,-1,4);g.closePath();fill(g,'#1aa58a');ball(g,5,-5,3.6,'#1aa58a');dot(g,3,-1,3,2.4,-.5);fill(g,'#e4477a');dot(g,-5,-1,7.5,2.2,-.32);fill(g,'#0f6f5e');g.translate(5,-5);g.rotate(.5);pen(g,'#23243a',1);line(g,3,-.5,10.500,-1);ball(g,1,-.6,.8,'#101020');g.restore();return}
    g.save();g.translate(HB.x+12,HB.y);g.scale(-1,1);const u=sin(t*60);g.globalAlpha*=.5;dot(g,-2,-6+u*2,3,9,-.7);fill(g,'#bfe9f2');dot(g,1,-6-u*2,3,9,.5);fill(g,'#bfe9f2');g.globalAlpha/=.5;g.beginPath();g.moveTo(-12,6);g.quadraticCurveTo(-2,-4,5,-4);g.quadraticCurveTo(7,2,-1,5);g.closePath();fill(g,'#1aa58a');ball(g,5,-4,3.6,'#1aa58a');dot(g,3,0,3,2.4,-.5);fill(g,'#e4477a');pen(g,'#23243a',1);line(g,8,-4.500,15,-5.5);ball(g,6,-5,.8,'#101020');g.restore()};
  E.bit=(g,q,P)=>{if(q.k==='h'){pen(g,q.c,1.5);g.beginPath();g.arc(0,0,3,q.t*4,q.t*4+2.2);g.stroke()}else if(q.k==='l'){g.rotate(q.t*4);dot(g,0,0,3.4,1.8);fill(g,css(P.leaf2))}else{g.rotate(q.t*2);poly(g,0,-5,1.2,-1.2,5,0,1.2,1.2,0,5,-1.2,1.2,-5,0,-1.2,-1.2);fill(g,css(P.gold))}};
  E.toy=()=>[HB.x,HB.y];
  E.touch=(x,y,big)=>{if(abs(x-PD.x)<24&&y>-62&&y<2)return{tap(){PD.v=150;PD.hop=1;PD.c=(PD.c+1)%4;PD.wag=2.4}};if(hypot(x-HB.x-8,y-HB.y)<16)return{tap(){HB.sit=HB.go=0;HB.away=1.8;HB.tx=HB.x+(HB.x>50?-90:90);HB.ty=-190;HB.w=1.4}}};
  E.touch2=(x,y,big)=>{for(const q of onTP())if(abs(x-q.x)<24*q.s&&y<0&&y>-100*q.s)return{tap(){q.k=(q.k+1)%4;q.z=0;for(let i=0;i<10;i++)E.fx.add(q.x+(rnd(i,1)-.5)*34,-40-rnd(i,2)*40,(rnd(i,3)-.5)*90,-20,{k:'l',g:120,life:1.2})}};
    if(abs(x-182)<12&&y<-40&&y>-108)return{tap(){pv=14}};if(abs(x+60)<12&&y<-16&&y>-90)return{tap(){dry=1}};if(x>-72&&x<104&&y<-16&&y>-122)return{tap(){if(!(cut>0))cut=begin(CU)}};
    if((y<=-150||x<-62||x>164)&&y<-104&&y>-176&&x>-98&&x<200)return{tap(){WS.forEach(q=>{const d=abs(q.x-x);if(d<70)q.s.v+=(q.x<x?-1:1)*(1-d/70)*5})}};
    if(big){if(abs(x-462)<58&&y<4&&y>-96)return{tap(){foun=3.4}};}};
  E.moment=[12,-60];E.beats=[.8,2,2.9,4.1];
  /* a small taste of the hair salon demo further down: the looks change the answer, the
   * staff's messages and the lettering of the line, and three little pages show where a chat can sit */
  const LK=[['soft','Soft'],['playful','Playful'],['bold','Bold'],['minimal','Minimal']],AT=[['floating','Floating'],['panel','Side panel'],['page','In the page']];
  E.kit=({hero,play,restyle})=>{
    const D=document.createElement('div'),B=document.createElement('div');let k=0,picked=false,near=false,key='';D.className='desk';B.className='dk';B.setAttribute('role','group');B.setAttribute('aria-label','Marlow’s chat: its look, and where it sits');
    B.innerHTML=`<div class="dk-l"><span>Chat look</span>${LK.map(([v,n])=>`<button type="button" data-look="${v}" aria-label="${n} look"><i></i></button>`).join('')}</div><div class="dk-p">${AT.map(([v,n])=>`<button type="button" data-at="${v}" title="See it in the demo" aria-label="${n}: see it in the demo"><i aria-hidden="true"><s></s><s></s><s></s><u><b></b><b></b></u></i><span>${n}</span></button>`).join('')}</div>`;
    D.append(B);hero.append(D);
    const wear=i=>{k=i;hero.dataset.look=LK[i][0];B.querySelectorAll('[data-look]').forEach((b,j)=>b.setAttribute('aria-pressed',i===j));restyle();document.fonts?.ready?.then(restyle)};
    B.addEventListener('click',e=>{const b=e.target.closest('button');if(!b)return;play(12);if(b.dataset.look){picked=true;wear(LK.findIndex(q=>q[0]===b.dataset.look))}else dispatchEvent(new CustomEvent('salon-demo',{detail:{look:LK[k][0],place:b.dataset.at}}))});
    /* the looks take turns once the answer is there, until somebody picks one */
    setInterval(()=>{if(near&&E.said&&!picked&&!calm.matches&&!document.hidden)wear((k+1)%LK.length)},2600);
    /* d: how far along the street the salon is from here. Beside the building, or under the line,
     * or on a short screen below the building, in the place of the staff's messages */
    E.desk=(d,v)=>{near=d!==null&&abs(d)<.01;D.style.visibility=d===null?'hidden':'visible';if(d===null)return;
      const n=[v.w,v.h,v.Y,v.sc,v.uy,round(v.bh)].join();if(n!==key){key=n;const x=v.X+max(214*v.sc,46*v.sc+208)/* clear of the vine, and of the bubble on a low screen */,side=v.w-x-16>=330,room=v.Y-208*v.sc-v.bh-6-v.uy;D.dataset.fit=side?'side':room>=150?'over':'below';hero.toggleAttribute('data-desk-below',D.dataset.fit==='below');
        D.x=side?x:0;B.style.top=(side?max(v.uy+20,v.Y-128*v.sc-B.offsetHeight):room>=150?v.uy+12:v.below)+'px'}
      B.style.transform=`translateX(${(D.x+d*v.gap).toFixed(1)}px)`};
    wear(0)};
  E.about=/hair|\bcuts?\b|haircut|gloss|color|curl|stylist|salon|\btrim\b|priya|\bana\b|highlight|blow|bangs|beard/;
  E.tell=(l,is,q)=>is(/curl/)?'We do. Priya and Ana both cut curls dry, so you see the shape as it goes.':is(/how much|price|cost/)&&!is(/gloss/)?'That depends on length and stylist. Shall I ask Priya for a price?':is(/gloss/)?'A gloss is $65 on its own, or $40 with a cut. It takes about 30 minutes.':is(/park/)?'There’s free parking behind the studio.':is(/book|cut|trim|priya|ana\b|free|open|appointment|color|hair/)?`You’re in with ${is(/\bana\b/)?'Ana':'Priya'}, ${q.when('Saturday','11:00 am')}. We’ll text you the day before.`:null;
  return E;
}

/* 7. Ridgeline Outfitters: a log cabin under the ridge, with a trail, a camp and its own weather */
function trail(){
  const pal=[{sky:'#f2e7d3',low:'#fdf8ec',ground:'#cfd8a8',floor:'#bccb92',ink:'#1f3a2c',log:'#b9783f',log2:'#a06530',roof:'#1f3a2c',or:'#d9622b',cream:'#fbf6ec',sun:'#f7c56a',m1:'#c9d3c0',m2:'#a9bda6',m3:'#86a58a',snow:'#ffffff',room:'#ffe6b0',lit:'#ffd98c',leaf:'#2f6b4a',leaf2:'#4a8a63',water:'#8ec9d6',stone:'#b9b3a4',cloud:'#ffffff'},
    {sky:'#13201a',low:'#2a4334',ground:'#101b13',floor:'#0b140e',ink:'#efe3cb',log:'#7d4f2b',log2:'#663f21',roof:'#0e1813',or:'#f2843f',cream:'#efe3cb',sun:'#fbe9bd',m1:'#1b2e25',m2:'#213a2e',m3:'#294839',snow:'#dfe9e0',room:'#ffcf7a',lit:'#ffcf7a',leaf:'#27583d',leaf2:'#3c7552',water:'#2f6470',stone:'#5a5f56',cloud:'#7e938a'}];
  const F=(z,w=800)=>`${w} ${z}px Archivo,Inter,sans-serif`,GD={top:'#d9622b',leg:'#1f3a2c',hair:'#6b3a20',skin:SKIN[1],cut:'hat',hat:'#1f3a2c'},PK=4.4;
  const pine=(g,x,y,s,a,b,sw=0)=>{g.save();g.translate(x,y);g.scale(s,s);box(g,-3,-14,6,14,0,'#6b4a34');for(let i=0;i<4;i++){const w=25-i*5,yy=-10-i*17;poly(g,-w+sw*i*2,yy,sw*(i+1.6)*2.6,yy-29,w+sw*i*2,yy);fill(g,i%2?b:a)}g.restore()};
  const E=place({id:'trail',name:'Ridgeline Outfitters',who:'Trail desk',font:F(20),pal,ink:['#b84c1a','#f2a35c'],say:{x:42,y:-190,top:-206},door:140,seed:9,from:-60,
    staff:{x:-124,y:-60,cap:'Wes, a guide, writes in',who:'Wes',q:'Who’s on Saturday’s ridge loop?',a:'Six people, leaving at 8:00 am. Two of them still need boots.'},
    qa:[['What’s the weather Saturday?','52°F and partly cloudy. Rain is likelier after 3 pm, so start early.'],['How far is the trailhead?','About 24 miles from downtown, or 35 minutes. The lot fills by 9 on Saturdays.'],['How much is a tent?','$18 a day, and members get 10% off. Want one for the weekend?']],
    headline:['Your front desk plans the hike','while you pack.'],
    cast:[{top:'#d9622b',leg:'#3b4a3a',hair:'#17131f',skin:SKIN[4],cut:'bun',prop:'case',case:'#2f6b4a'},{top:'#4a8a63',leg:'#5a4632',hair:'#d9a860',skin:SKIN[0],cut:'hat',hat:'#d9622b',prop:'case',case:'#b9783f'},{top:'#f0b54a',leg:'#1f3a2c',hair:'#3b2320',skin:SKIN[2],cut:'short',scarf:'#d9622b'}],more:[{top:'#6f9fb8',leg:'#3b4a3a',hair:'#8d8d94',skin:SKIN[3],cut:'bob',prop:'case',case:'#d9622b'},{top:'#8a4f7a',leg:'#1f3a2c',hair:'#17131f',skin:SKIN[1],cut:'curl'}],
    ride:{k:'pup',load:'#b9783f',bike:'#d9622b',top:'#4a8a63',leg:'#3b4a3a',hair:'#3b2320',skin:SKIN[2],cut:'short'},
    trees:h=>h>345?[]:[],
    wood:P=>({leaf:P.leaf,leaf2:P.leaf2,trunk:'#6b4a34'})});
  let pk=0,vane=0,vv=0,fire=1,zip=0,fish=null,fw=3;const PN=[[-222,1.25],[-196,.95],[214,1.15],[240,.9],[-600,1.5],[330,1.35],[620,1.5]].map(([x,s])=>({x,s,b:swing(40,2.4)})),
    CL={x:-120,y:-168,vx:0,held:0,wet:0,h:-120},DR=[],FX={x:-160,to:-160,p:0,d:1,w:2,sit:0,up:0},SM=[];
  const pines=()=>wideOn(E)?PN.filter((q,i)=>i!==1&&i!==3):PN.slice(0,4);
  E.answered=()=>{vv+=5;fire=2};E.knock=()=>{vv+=3};
  E.back=g=>{const P=E.P,N=E.dark,W=E.half+60,big=wideOn(E);
    g.save();g.beginPath();g.rect(-W-20,-300,W*2+40,300);g.clip();
    /* three ridges, the furthest with snow */
    const ridge=(L,c)=>{g.beginPath();g.moveTo(-W-20,0);for(const [x,y] of L)g.lineTo(x,y);g.lineTo(W+20,0);g.closePath();fill(g,css(c))};
    const A=big?[[-W-20,-90],[-640,-176],[-540,-120],[-410,-206],[-300,-130],[-170,-172],[-60,-120],[120,-140],[240,-196],[360,-130],[500,-218],[640,-128],[W+20,-170]]:[[-W-20,-90],[-196,-170],[-90,-110],[60,-120],[214,-178],[W+20,-110]];ridge(A,P.m1);
    for(const [x,y] of A)if(y<-168){g.beginPath();g.moveTo(x,y);g.lineTo(x-26,y+22);g.lineTo(x-12,y+17);g.lineTo(x-2,y+27);g.lineTo(x+10,y+16);g.lineTo(x+27,y+24);g.closePath();fill(g,css(P.snow,N?.55:1))}
    ridge(big?[[-W-20,-50],[-590,-104],[-450,-66],[-330,-112],[-200,-70],[200,-60],[330,-104],[470,-64],[600,-116],[W+20,-70]]:[[-W-20,-60],[-150,-96],[40,-50],[W+20,-96]],P.m2);
    ridge(big?[[-W-20,-34],[-520,-58],[-380,-30],[-240,-52],[230,-34],[420,-58],[580,-34],[W+20,-52]]:[[-W-20,-44],[-60,-24],[W+20,-46]],P.m3);g.restore();
    if(big){/* a stream comes down, under a plank bridge */g.beginPath();g.moveTo(398,-44);g.bezierCurveTo(430,-34,404,-18,436,0);g.lineTo(520,0);g.bezierCurveTo(470,-18,470,-34,410,-46);g.closePath();fill(g,css(P.water));}
    /* the cabin: round logs, crossed at the corners */
    g.fillStyle=css(P.ink,.12);dot(g,48,1,150,5);g.fill();
    box(g,130,-192,24,50,2,css(P.stone));for(let i=0;i<9;i++)box(g,131+i%3*8,-189+floor(i/3)*13,7,10,2,css(P.stone===P.stone?lerpc(col(P.stone),[0,0,0],.08+rnd(i)*.12):P.stone));
    for(let i=0;i<10;i++){const y=-14-i*13;box(g,-94,y,288,13,6.500,css(i%2?P.log:P.log2));ball(g,-90,y+6.5,5.4,css(i%2?P.log2:P.log));ball(g,190,y+6.5,5.4,css(i%2?P.log2:P.log));g.fillStyle='rgba(255,240,210,.12)';g.fillRect(-84,y+2,268,2)}
    poly(g,-112,-126,50,-186,212,-126,206,-116,50,-173,-106,-116);fill(g,css(P.roof));poly(g,-96,-122,50,-176,196,-122);fill(g,css(P.log));for(let i=0;i<5;i++){g.save();poly(g,-96,-122,50,-176,196,-122);g.clip();g.fillStyle=css(P.log2,.6);g.fillRect(-100,-126-i*12,300,2);g.restore()}poly(g,-112,-126,50,-186,212,-126,206,-116,50,-173,-106,-116);fill(g,css(P.roof));
    /* signboard on two chains */
    pen(g,css(P.ink,.7),1.2);line(g,-46,-134,-46,-124);line(g,146,-134,146,-124);box(g,-66,-126,232,24,3,css(P.or));pen(g,css(P.cream),1.2);pill(g,-63,-123,226,18,2);g.stroke();fitted(g,'RIDGELINE OUTFITTERS',50,-113.500,212,15,z=>F(z),css(N?'#13201a':P.cream));
    /* window: gear on pegs */
    box(g,-76,-96,178,70,3,css(P.log2));g.save();g.beginPath();g.rect(-71,-91,168,60);g.clip();g.fillStyle=css(P.room);g.fillRect(-71,-91,168,60);
    pen(g,'#6b4a34',2);line(g,-66,-84,92,-84);const sh=(x,c)=>{g.beginPath();g.moveTo(x-9,-82);g.lineTo(x+9,-82);g.lineTo(x+14,-70);g.lineTo(x+8,-67);g.lineTo(x+8,-54);g.lineTo(x-8,-54);g.lineTo(x-8,-67);g.lineTo(x-14,-70);g.closePath();fill(g,c)};sh(-52,'#d9622b');sh(66,'#6f9fb8');
    for(let i=0;i<2;i++){pen(g,'#a9653a',2.4);g.beginPath();g.ellipse(-22+i*13,-66,5,12,.1,0,TAU);g.stroke();line(g,-22+i*13,-54,-22+i*13,-48)}g.restore();
    /* porch */
    box(g,-100,-6,300,6,2,css(P.log2));for(const x of [-96,182])box(g,x-3,-116,6,112,1,css(P.log2))};
  E.far=(g,t,P,N,big)=>{for(const q of pines())pine(g,q.x,1,q.s,css(P.leaf),css(P.leaf2),q.b.x+sin(t*.8+q.x)*.1)};
  E.tick=(dt,t,c,big)=>{if(pk>0)pk-=dt;vv+=(-vane*0-vv*.8)*dt+(CL.wet>0?dt*2:0);vane+=vv*dt;fire+=(1-fire)*near(dt,.9);zip+=((ZP.w>0?1:0)-zip)*near(dt,6);if(ZP.w>0)ZP.w-=dt;for(const q of PN){if(c.on&&abs(c.x-q.x)<20*q.s&&c.y<-14&&c.y>-86*q.s)q.b.v+=clamp(c.vx,-400,400)*dt*.03;q.b.step(dt)}
    /* the rain cloud: where you leave it, it rains */
    if(!CL.held){const h=CL.h+sin(t*.2)*24;CL.x+=(h-CL.x)*near(dt,CL.wet>0?.05:.5);CL.y+=(-176+sin(t*.7)*3-CL.y)*near(dt,2)}CL.wet=max(0,CL.wet-dt);if(CL.wet>0&&DR.length<46)DR.push({x:CL.x+(rnd(t*97,1)-.5)*70,y:CL.y+12,v:180+rnd(t*31,2)*80});for(let i=DR.length-1;i>=0;i--){const d=DR[i];d.y+=d.v*dt;if(d.y>-2){DR.splice(i,1)}}if(CL.wet>0&&abs(CL.x-FI())<50)fire=max(.2,fire-dt*1.4);
    /* the fox trots between the trees, sits, listens */
    const d=FX.to-FX.x;if(FX.up>0)FX.up-=dt;else if(abs(d)>2){FX.d=sign(d);FX.x+=FX.d*min(abs(d),(FX.run?150:46)*dt);FX.p+=dt*(FX.run?20:10);FX.sit=0}else{FX.run=0;FX.sit+=(1-FX.sit)*near(dt,6);if((FX.w-=dt)<0){FX.w=5+rnd(t,2)*5;const L=big?[-160,-250,-420,236,330]:[-160,-212,226];FX.to=L[floor(rnd(t,4)*L.length)];if(!big&&abs(FX.x)>0&&FX.to>0&&FX.x<0)FX.run=1}}
    if(big){if(!fish&&(fw-=dt)<0){fw=4;fish={t:0}}if(fish&&(fish.t+=dt*1.2)>1)fish=null;if(floor(t*2.2)!==floor((t-dt)*2.2))SM.push({x:FI(),y:-34,t:0})}for(let i=SM.length-1;i>=0;i--)if((SM[i].t+=dt)>3)SM.splice(i,1)};
  const ZP={w:0},FI=()=>-388;E.settle=()=>{fish=null;DR.length=0;FX.to=FX.x;FX.p=FX.sit=FX.up=FX.run=0};
  const fox=(g,t,P)=>{const s=FX.sit,mv=1-s;g.save();g.translate(FX.x,3);g.scale(FX.d*.92,.92);const or='#e0702f',dk='#5a2f1c',wh='#fff4e2',up=FX.up>0?sin(clamp((1.1-FX.up)/1.1)*PI)*20:0;g.fillStyle='rgba(31,58,44,.14)';dot(g,0,0,20,3);g.fill();g.translate(0,-up);
    const leg=(x,q)=>{pen(g,dk,3);const a=mv*sin(q)*.6;line(g,x,-13,x+sin(a)*13,-1-mv*max(0,cos(q))*3)};if(s<.6){leg(-11,FX.p);leg(-8,FX.p+2.6);leg(9,FX.p+3.4);leg(12,FX.p+.8)}else{pen(g,dk,3);line(g,8,-14,9,-1);line(g,11,-14,13,-1)}
    /* tail */g.save();g.translate(mix(-15,-11,s),mix(-17,-6,s));g.rotate(mix(.25+sin(t*6)*.1,-.5+sin(t*1.4)*.1,s));g.beginPath();g.moveTo(0,-3);g.bezierCurveTo(-12,-13,-26,-9,-31,0);g.bezierCurveTo(-22,7,-9,6,0,3);g.closePath();fill(g,or);g.beginPath();g.moveTo(-22,-6.500);g.quadraticCurveTo(-28,-4,-31,0);g.quadraticCurveTo(-27,3.4,-21,4);g.closePath();fill(g,wh);g.restore();
    g.save();g.translate(0,-17);g.rotate(-s*.75);g.beginPath();g.moveTo(-17,0);g.bezierCurveTo(-16,-9,4,-9,15,-7);g.bezierCurveTo(18,0,8,6,-6,5);g.bezierCurveTo(-13,6,-17,5,-17,0);fill(g,or);g.restore();
    g.save();g.translate(mix(17,10,s),mix(-26,-34,s));g.rotate(sin(t*.9)*.08);poly(g,-5,-5,-6,-15,1,-8);fill(g,or);poly(g,3,-8,5,-16,8,-6);fill(g,or);poly(g,-4,-8,-4.8,-12.5,-1,-9);fill(g,dk);g.beginPath();g.moveTo(-8,-2);g.bezierCurveTo(-8,-10,6,-11,10,-4);g.lineTo(18,1);g.lineTo(8,5);g.bezierCurveTo(0,8,-8,6,-8,-2);fill(g,or);g.beginPath();g.moveTo(18,1);g.lineTo(8,5);g.bezierCurveTo(2,7,-2,5,1,2);g.closePath();fill(g,wh);ball(g,18,.8,1.6,'#22222f');ball(g,6,-3,1.2,'#22222f');g.restore();g.restore()};
  E.live=(g,t,P,N,big)=>{const k=css(P.ink);
    /* chimney smoke and the weathervane */
    for(let i=0;i<5;i++){const u=((t*.22+i*.2)%1);ball(g,142+sin(u*5+i)*6+u*10,-196-u*30,3+u*7,css(P.cloud,(1-u)*(N?.2:.75)))}
    g.save();g.translate(50,-186);pen(g,k,1.8);line(g,0,0,0,-15);g.translate(0,-13);const vx=cos(vane);g.scale(abs(vx)<.12?.12:vx,1);pen(g,css(P.or),2.2);line(g,-13,0,12,0);poly(g,11,-4.5,19,0,11,4.500);fill(g,css(P.or));poly(g,-18,-5,-10,0,-18,5);fill(g,css(P.or));g.restore();
    /* through the window: a desk with a map */
    g.save();g.beginPath();g.rect(-71,-91,168,60);g.clip();if(N)glow(g,20,-80,90,'#ffe2a0',.4);g.restore();for(const x of [-71,13,97])box(g,x-1.6,-91,3.2,60,0,css(P.log2));pen(g,css(P.log2),3);g.strokeRect(-71,-91,168,60);
    /* inside: the desk person looks up routes */
    g.save();g.beginPath();g.rect(15,-91,80,60);g.clip();worker(g,38,-30,{top:'#2f6b4a',skin:SKIN[3],hair:'#17131f',cut:'bob'},{L:[-4,-24,14,-16+sin(t*2)],R:[8,-26,20,-18],s:.86});box(g,20,-40,60,12,1,'#8a5a34');g.save();g.translate(58,-42);g.rotate(-.06);box(g,-15,-5,30,7,0,'#fff6df');pen(g,'#d9622b',1.2);g.beginPath();g.moveTo(-12,0);g.quadraticCurveTo(-4,-6,2,-1);g.quadraticCurveTo(8,3,12,-3);g.stroke();g.restore();g.restore();
    /* door */
    const o=E.C.open,dx=116,dw=52;g.fillStyle=css(P.lit);g.fillRect(dx,-92,dw,88);if(o>.05)glow(g,dx+26,-46,60,P.lit,.55*o);const dk=dw*(1-o*.8);box(g,dx,-92,dk,88,0,css(P.leaf));g.fillStyle='rgba(255,255,255,.12)';for(let i=1;i<4;i++)g.fillRect(dx+dk*i/4,-92,1.3,88);box(g,dx+dk*.2,-82,dk*.6,30,2,css(N?'#ffdf9c':'#fff2d2'));ball(g,dx+dk*.86,-38,2.4,css(P.or));pen(g,css(P.log2),3);g.strokeRect(dx,-92,dw,88);
    /* Wes on the porch step, packing: everything goes in, then it goes on */
    const on=pk>0,e=on?PK-pk:0,j=on?clamp(e/2,0,.999):0,n=floor(j*4),u=j*4-n,up=on?smooth((e-2.1)/.7)*smooth((PK-e)/.5):0,bx=-104,wx=-136;
    const ITEM=(i,x,y)=>{g.save();g.translate(x,y);g.rotate(i+t);[()=>box(g,-7,-3.500,14,7,3.5,'#6f9fb8'),()=>{box(g,-4,-6,8,12,2,'#d9622b');box(g,-2,-9,4,3,1,'#1f3a2c')},()=>{pen(g,'#f0b54a',3);dot(g,0,0,5);g.stroke()},()=>box(g,-6,-5,12,10,1,'#fff6df')][i%4]();g.restore()};
    if(on&&j<.999)ITEM(n,mix(wx+16,bx,u),-52-sin(u*PI)*26+u*20);
    const bag=(x,y,s)=>{g.save();g.translate(x,y);g.scale(s,s);box(g,-12,-32,24,32,7,css(P.or));box(g,-9,-14,18,12,3,tone(P.or,'#1f1208',.18));box(g,-13,-36,26,9,4,css(P.leaf));box(g,-14,-42,28,7,3.5,'#6f9fb8');pen(g,'#fff6df',1);line(g,0,-27,0,-17);g.restore()};
    if(up<.02)bag(bx,-1,1+(on&&u<.2&&n?.06:0));
    g.save();g.translate(wx,0);if(up>.02){g.save();g.translate(mix(bx-wx,-13,up),mix(-1,-30,up));bag(0,0,1);g.restore()}g.restore();person(g,wx,{...GD,hold:up>.02?[mix(20,5,up),mix(-34,-52,up),4]:on?[mix(12,22,abs(sin(u*PI))),-48,8]:[14,-38+sin(t*1.6)*2,6]},0,1,1,0,0,WS.w);
    if(big){/* camp: a tent with somebody in it, and a fire */
      g.save();g.translate(-478,2);g.fillStyle='rgba(31,58,44,.14)';dot(g,0,0,66,4);g.fill();poly(g,-60,0,-8,-72,16,-72,64,0);fill(g,tone('#f0b54a','#1f3a2c',.12));poly(g,-34,0,-8,-72,20,0);fill(g,'#f0b54a');const z=zip;g.beginPath();g.moveTo(-8,-58);g.quadraticCurveTo(-8-z*15,-24,-8-z*20,0);g.lineTo(-8+z*18,0);g.quadraticCurveTo(-8+z*12,-24,-8,-58);g.closePath();fill(g,N?'#ffcf7a':'#5a4632');if(z>.05){g.save();g.clip();g.translate(-8,8-z*4);head(g,{hair:'#3b2320',skin:SKIN[0],cut:'curl'},0,-20,7.4,8,1);box(g,-11,-11,22,12,5,'#4a8a63');g.restore();pen(g,'#4a8a63',4.4);const a=z*.9;line(g,1,-6,10,-14,14+sin(t*10)*3,-28*a);ball(g,14+sin(t*10)*3,-29*a,2.8,SKIN[0])}pen(g,css(P.ink,.5),1);line(g,-60,0,-74,3);line(g,64,0,78,3);line(g,-8,-72,-8,-58+z*0);g.restore();
      for(const q of SM)ball(g,q.x+sin(q.t*2)*7,q.y-q.t*26,4+q.t*5,css(P.cloud,(1-q.t/3)*(N?.16:.55)));const f=fire;g.save();g.translate(FI(),2);glow(g,0,-14,60*f,'#ff9a3c',(N?.5:.28)*f);for(const [c,h,w] of [['#e8452a',34,11],['#ff8a2b',25,8],['#ffd15c',15,5]]){const s=sin(t*9+h)*3;g.beginPath();g.moveTo(-w,-3);g.bezierCurveTo(-w-3,-h*.5*f,-2+s,-h*.6*f,s,-h*f);g.bezierCurveTo(2+s,-h*.5*f,w+4,-h*.4*f,w,-3);g.closePath();fill(g,c)}pen(g,'#6b4a34',5);line(g,-15,0,13,-6);line(g,15,0,-13,-6);g.restore();
      sitter(g,-352,{top:'#6f9fb8',leg:'#3b4a3a',hair:'#17131f',skin:SKIN[4],cut:'bun'},-1,t,CP.w,0,[10,-40,24,-34]);box(g,-364,-24,26,24,5,'#6b4a34');pen(g,'#6b4a34',1.4);line(g,-376,-36,-386,-30);box(g,-391,-34,6,7,2.5,'#fffaf0');
      /* bridge, stream and a fish */
      if(fish){const u2=fish.t;g.save();g.translate(462+u2*34,-2-sin(u2*PI)*42);g.rotate(-1+u2*2);dot(g,0,0,9,4);fill(g,'#e58a5a');poly(g,-8,0,-14,-5,-14,5);fill(g,'#e58a5a');ball(g,5,-1,1,'#22222f');g.restore()}
      pen(g,css(P.log2),5);g.beginPath();g.moveTo(424,-4);g.quadraticCurveTo(478,-24,532,-4);g.stroke();pen(g,css(P.log),2.4);for(let i=0;i<5;i++){const u3=i/4,x=430+u3*96,y=-6-sin(u3*PI)*9;line(g,x,y,x,y-20)}g.beginPath();g.moveTo(430,-26);g.quadraticCurveTo(478,-44,526,-26);g.stroke();}
    fox(g,t,P)};
  const WS={w:0},CP={w:0},tk=E.tick;E.tick=(dt,t,c,b)=>{tk(dt,t,c,b);if(WS.w>0)WS.w-=dt;if(CP.w>0)CP.w-=dt};
  E.top=(g,t,P,N)=>{pen(g,css(P.water,.95),1.5);for(const d of DR)line(g,d.x,d.y,d.x-1,d.y+9);const s=CL.held?1.12:1,dk=CL.wet>0?.34:.06;g.save();g.translate(CL.x,CL.y);g.scale(s*.92,s*.92);g.fillStyle=css(lerpc(col(P.cloud),col('#6b7f8c'),dk));for(const [x,y,r] of [[-26,4,14],[-9,-7,19],[14,-4,17],[31,5,12]]){dot(g,x,y,r);g.fill()}box(g,-38,4,80,14,7,g.fillStyle);if(!N||CL.wet>0){ball(g,-7,3,1.5,css(P.ink));ball(g,9,3,1.5,css(P.ink));pen(g,css(P.ink),1.4);g.beginPath();if(CL.wet>0)g.arc(1,10,3.4,PI+.5,-.5);else g.arc(1,5,3.4,.4,PI-.4);g.stroke()}g.restore()};
  E.bit=(g,q,P)=>{g.rotate(q.t*4);dot(g,0,0,3.4,1.1);fill(g,css(P.leaf2))};
  E.toy=()=>[CL.x,CL.y];
  E.touch=(x,y,big)=>{if(abs(x-CL.x)<40&&abs(y-CL.y-2)<22)return{grab(){CL.held=1;CL.wet=max(CL.wet,.6)},move(X,Y){CL.x=X;CL.y=clamp(Y,-230,-110);CL.wet=.8},drop(){CL.held=0;CL.h=clamp(CL.x,-E.half+40,E.half-40);CL.wet=4},tap(){CL.wet=CL.wet>0?0:4.500}};
    if(hypot(x-FX.x,y+20)<24)return{tap(){FX.up=1.1;FX.sit=0;FX.w=.2}}};
  E.touch2=(x,y,big)=>{if(abs(x+136)<17&&y<0&&y>-90)return{tap(){waving(WS)}};if(abs(x+104)<16&&y<4&&y>-48)return{tap(){if(!(pk>0))pk=begin(PK)}};if(abs(x-50)<20&&y<-174&&y>-216)return{tap(){vv+=14}};
    if(big){if(abs(x+478)<62&&y<2&&y>-74)return{tap(){waving(ZP)}};if(abs(x+388)<18&&y<4&&y>-44)return{tap(){fire=2.6}};if(abs(x+352)<16&&y<2&&y>-84)return{tap(){waving(CP)}};if(abs(x-480)<54&&y<2&&y>-44)return{tap(){fish=fish||{t:0}}}}
    for(const q of pines())if(abs(x-q.x)<22*q.s&&y<0&&y>-90*q.s)return{tap(){q.b.v+=x<q.x?2.4:-2.4;for(let i=0;i<9;i++)E.fx.add(q.x+(rnd(i,1)-.5)*34,-26-rnd(i,2)*44*q.s,(rnd(i,3)-.5)*40,8,{g:60,life:1.6,sway:30})}};
    if(x>-76&&x<102&&y<-26&&y>-98)return{tap(){if(!(pk>0))pk=begin(PK);vv+=4}}};
  E.moment=[-104,-20];E.beats=[.4,1.4,2.9,3.6];
  E.about=/trail|hik|weather|forecast|\brain|tent|boots?\b|\bcamp|backpack|\bgear\b|mountain|ridge|guide|kayak|climb|outdoor|jacket|shell|\bpack\b/;
  E.tell=(l,is,q)=>is(/weather|forecast|rain|cold|wind/)?'Saturday looks good: 52°F, partly cloudy, with rain likelier after 3 pm.':is(/far|drive|get there|direction|trailhead/)?'About 24 miles from downtown, or 35 minutes. The last 3 miles are gravel.':is(/pack\b|bring|wear/)?'A rain shell, a warm layer, 2 liters of water, snacks and good boots.':is(/boot|shell|jacket/)?'Boots are $9 a day to rent, and they come in wide sizes 7 to 13.':is(/tent|rent|cost|much|price/)?'Tents are $18 a day and boots $9. Members get 10% off.':is(/hike|guide|book|tour/)?`I’ve asked the guides to hold ${q.n||1} spot${q.n>1?'s':''} on Saturday’s ridge loop, 8:00 am.`:null;
  return E;
}

/* 8. Northgate Lofts: a brick mill turned into homes. Every window has somebody in it */
function lofts(){
  const pal=[{sky:'#f6e2d6',low:'#fff6ee',ground:'#dcbca8',floor:'#cfa992',ink:'#3a1d14',brick:'#b5472a',brick2:'#9c3a21',mort:'#cf7455',cream:'#fff4e8',iron:'#4b3a3a',sun:'#ffc27a',far:'#ecc9b6',far2:'#e2b8a1',room:'#ffe9c4',lit:'#ffd58a',leaf:'#7a9a5a',leaf2:'#9ab877',wood:'#9a6a44',blue:'#6f98b5'},
    {sky:'#24120d',low:'#532c1e',ground:'#1c0e0a',floor:'#130906',ink:'#f6e2d6',brick:'#8c3a24',brick2:'#74301c',mort:'#a9583d',cream:'#f6e2d6',iron:'#2e2323',sun:'#ffe6c2',far:'#371c13',far2:'#44241a',room:'#ffcf82',lit:'#ffcf82',leaf:'#4f6b3a',leaf2:'#6a8850',wood:'#6b4529',blue:'#4f7590'}];
  const F=(z,w=800)=>`${w} ${z}px "Bricolage Grotesque",Inter,sans-serif`,LUIS={top:'#6f98b5',skin:SKIN[2],hair:'#17131f',cut:'hat',hat:'#ffc24a',apron:'#3f5f7a'},FXT=4.6;
  /* the people behind the upper windows */
  const W5=[{o:{top:'#e0a83c',skin:SKIN[0],hair:'#c46a3a',cut:'bun'},k:'plant'},{o:{top:'#7a9a5a',skin:SKIN[3],hair:'#17131f',cut:'curl'},k:'cat'},{o:{top:'#f2b8a0',skin:SKIN[4],hair:'#17131f',cut:'bob'},k:'sink'},{o:{top:'#5f4b8b',skin:SKIN[1],hair:'#3b2320',cut:'short'},k:'dance'},{o:{top:'#c2553a',skin:SKIN[0],hair:'#d8d4ea',cut:'bun'},k:'shut'}].map((q,i)=>({...q,x:-86+i*54,w:0,open:i===4?0:1,to:i===4?0:1,i}));
  const E=place({id:'lofts',name:'Northgate Lofts',who:'Northgate office',font:F(20),pal,ink:['#b5472a','#f0a27f'],say:{x:48,y:-196,top:-210},door:140,seed:10,from:-40,
    spam:{q:'Renew your car\'s extended warranty?',no:'Sorry, this chat only answers questions about renting and living at Northgate Lofts.'},
    staff:{x:42,y:-126,cap:'Luis, the manager, writes in',who:'Luis',q:'Get a plumber to 4B’s leaking sink.',tool:'book_repair',a:'2:00 pm, once you say yes.',btn:'Approve',ok:'Done, Luis. The plumber comes at 2:00 pm, and 4B knows.'},
    qa:[['Can I bring my cat?','Yes, up to two cats per apartment, with a $300 pet deposit.'],['Can I tour this weekend?','Two apartments are open. Saturday at 11:00 am works. Shall I book it?'],['Is parking included?','One garage spot comes with it. A second is $85 a month.']],
    headline:['Your front desk helps renters','while you fix things.'],
    cast:[{top:'#c2553a',leg:'#3a1d14',hair:'#3b2320',skin:SKIN[1],cut:'bob',prop:'box',bag:'#c99a6b'},{top:'#6f98b5',leg:'#33303f',hair:'#17131f',skin:SKIN[4],cut:'short',prop:'box',bag:'#e2c39a'},{top:'#e0a83c',leg:'#5f4b8b',hair:'#c46a3a',skin:SKIN[0],cut:'curl',prop:'bag',bag:'#7a9a5a'}],more:[{top:'#fff4e8',leg:'#b5472a',hair:'#17131f',skin:SKIN[2],cut:'bun',scarf:'#b5472a'},{top:'#7a9a5a',leg:'#3a1d14',hair:'#8d8d94',skin:SKIN[3],cut:'hat',hat:'#3a1d14'}],
    ride:{k:'box',load:'#c99a6b',bike:'#b5472a',top:'#fff4e8',leg:'#33303f',hair:'#17131f',skin:SKIN[3],cut:'bun'},
    trees:h=>h>345?[{x:-262,s:1.05},{x:-520,s:1.3},{x:600,s:1.25}]:[{x:232,s:.9}],
    wood:P=>({leaf:P.leaf,leaf2:P.leaf2,trunk:P.wood})});
  let fixd=0,leak=1;const SOFA={h:58,v:0,held:0,a:swing(26,1.4),i:0},CAT={x:-34,to:-34,p:0,d:1,w:3,j:0},TW=swing(70,4),SP=[],LD=Array.from({length:7},(_,i)=>({x:286+i*21,s:swing(30,1.7),c:['#ffffff','#b5472a','#6f98b5','#ffd58a','#ffffff','#7a9a5a','#f2b8a0'][i],k:i%3})),DP=[];
  const SX=()=>-134,LOAD=['sofa','plant','piano'];
  E.settle=()=>{DP.length=0;CAT.to=CAT.x;CAT.j=0};
  E.low=()=>{leak=1};E.approve=()=>{leak=0;for(let i=0;i<10;i++)E.fx.add(42,-126,cos(i*.63)*46,sin(i*.63)*34,{k:'*',life:1})};
  E.knock=()=>{W5.forEach((q,i)=>{if(i!==4&&i!==1)q.w=WV+i*.12})};E.answered=()=>{W5[4].to=1};
  E.back=g=>{const P=E.P,N=E.dark,W=E.half+60,big=wideOn(E);
    /* old mills down the river: saw roofs and chimneys */
    g.fillStyle=css(P.far);const mill=(x,n,h)=>{g.beginPath();g.moveTo(x,0);g.lineTo(x,-h);for(let i=0;i<n;i++){g.lineTo(x+i*34,-h-22);g.lineTo(x+(i+1)*34,-h)}g.lineTo(x+n*34,0);g.closePath();g.fill()};
    if(big){mill(-W,6,74);mill(440,W/34-12|0,80);g.fillStyle=css(P.far);for(const [x,h] of [[-600,170],[560,176]]){poly(g,x-7,0,x-5,-h,x+5,-h,x+7,0);g.fill();g.fillRect(x-7,-h-5,14,6)}g.fillStyle=css(N?P.lit:P.cream,N?.3:.7);for(let x=-W+16;x<W;x+=30)if(x<-W+190||x>448)g.fillRect(x,-50,11,15)}else{mill(-W,4,66);mill(204,3,70)}
    /* cobbles */
    for(let x=-W;x<W;x+=15)box(g,x+(rnd(x,2)*3),-2.5,13,5,2,css(x%2?P.far2:P.mort,.6));
    /* the yard shed and its water tower */
    if(!big)0;else tower(g,-352+0,P,N,1);
    /* the mill itself */
    g.fillStyle=css(P.ink,.13);dot(g,48,1,152,5);g.fill();box(g,-98,-186,292,186,0,css(P.brick));
    g.save();g.beginPath();g.rect(-98,-186,292,186);g.clip();for(let r=0;r<31;r++)for(let i=0;i<19;i++){const x=-98+i*16-(r%2)*8,y=-186+r*6,k=rnd(i*31+r,4);if(k>.72)box(g,x+.6,y+.6,14.6,4.6,.6,css(k>.88?P.mort:P.brick2,.75))}g.restore();
    box(g,-104,-192,304,9,1,css(P.cream));g.fillStyle=css(P.brick2);g.fillRect(-98,-183,292,2.5);
    fitted(g,'NORTHGATE LOFTS',48,-170.5,220,18,z=>F(z),css(P.cream,.94));
    box(g,-100,-104,296,5,1,css(P.cream));
    /* the basement workshop window */
    box(g,-84,-92,184,76,3,css(P.iron));g.fillStyle=css(P.room);g.fillRect(-79,-87,174,66);
    /* pipes on the wall, pegboard of tools */
    g.save();g.beginPath();g.rect(-79,-87,174,66);g.clip();g.fillStyle=css('#8a6a52',.16);for(let i=0;i<22;i++)for(let j=0;j<5;j++){dot(g,14+i*4,-82+j*6,.7);g.fill()}
    pen(g,'#7d6a62',2.4);line(g,22,-80,22,-66);line(g,18,-66,26,-66);line(g,36,-80,36,-64);dot(g,36,-62,4);g.stroke();line(g,52,-80,46,-62);line(g,46,-80,52,-62);box(g,62,-80,20,5,1,'#b5472a');line(g,72,-75,72,-62);g.restore();
    /* balcony lamps */
    for(const x of [108,176]){pen(g,css(P.iron),2);line(g,x,-98,x,-90);poly(g,x-6,-90,x+6,-90,x+4,-83,x-4,-83);fill(g,css(P.iron));if(N)glow(g,x,-80,26,'#ffd58a',.6);ball(g,x,-82,2.6,css(P.lit))}
    if(big){/* clothes poles */pen(g,css(P.wood),4);line(g,274,0,274,-96);line(g,426,0,426,-96)}};
  const tower=(g,x,P,N,s)=>{g.save();g.translate(x,0);g.scale(s,s);pen(g,css(P.wood),4);line(g,-26,0,-18,-92);line(g,26,0,18,-92);line(g,-24,-24,20,-66);line(g,24,-24,-20,-66);line(g,-22,-46,22,-46);box(g,-28,-95,56,5,1,css(P.wood));g.restore()};
  E.tick=(dt,t,c,big)=>{if(fixd>0){fixd-=dt;const e=FXT-fixd;if(e<2.7&&DP.length<30)DP.push({x:-18,y:-58,vx:(rnd(t*91,1)-.5)*70,vy:-50-rnd(t*53,2)*50,c:1})}else if(floor(t*1.1)!==floor((t-dt)*1.1))DP.push({x:-18,y:-56,vx:0,vy:0,c:1});
    if(leak&&floor(t*1.6)!==floor((t-dt)*1.6))DP.push({x:44,y:-132,vx:0,vy:0,c:2});
    for(let i=DP.length-1;i>=0;i--){const d=DP[i];d.vy+=260*dt;d.x+=d.vx*dt;d.y+=d.vy*dt;if(d.y>(d.c===2?-112:-26))DP.splice(i,1)}
    for(const q of W5){q.open+=(q.to-q.open)*near(dt,4);if(q.w>0)q.w-=dt}
    if(!SOFA.held){const h=58+sin(t*.35)*10;SOFA.h+=(h-SOFA.h)*near(dt,.7)}SOFA.a.step(dt);if(c.on&&!SOFA.held&&abs(c.x-SX())<26&&abs(c.y+176-SOFA.h)<26)SOFA.a.v+=clamp(c.vx,-300,300)*dt*.03;
    TW.step(dt);for(const q of LD){if(c.on&&abs(c.x-q.x)<13&&c.y<-40&&c.y>-98)q.s.v+=clamp(c.vx,-400,400)*dt*.06;q.s.step(dt)}
    const d=CAT.to-CAT.x;if(CAT.j>0)CAT.j=max(0,CAT.j-dt*1.6);if(abs(d)>1){CAT.d=sign(d);CAT.x+=CAT.d*min(abs(d),dt*30);CAT.p+=dt*9}else if((CAT.w-=dt)<0){CAT.w=4+rnd(t,3)*4;CAT.to=[-70,-20,34,88,142][floor(rnd(t,5)*5)]}};
  E.live=(g,t,P,N,big)=>{
    /* upper windows */
    for(const q of W5){const on=q.open;box(g,q.x-3,-160,48,54,2,css(P.cream));g.save();g.beginPath();g.rect(q.x,-157,42,46);g.clip();g.fillStyle=css(lerpc(col(N?'#3a2018':'#8fa9b5'),col(P.room),on));g.fillRect(q.x,-157,42,46);const hi=q.w>0?look(q.w):0,u=sin(t*WV*2.4)*4;
      if(on>.05){g.save();g.globalAlpha*=on;const mx=q.x+21;
        if(q.k==='plant'){worker(g,mx-3,-108,q.o,{s:.74,turn:hi,L:[-9,-30,mix(16,-6,hi),mix(-24,-14,hi)],R:hi>.05?[15,-42,17+u*hi,-58]:[10,-26,14,-20]});for(let i=0;i<5;i++)frond(g,q.x+35,-112,16+i%2*4,(i-2)*.5,css(P.leaf),sin(t+i)*.06,.7);box(g,q.x+30,-116,10,7,1.5,'#c2553a')}
        else if(q.k==='cat'){for(let i=0;i<4;i++)box(g,q.x+4+i*9,-150+i%2*3,7,9,1,['#b5472a','#6f98b5','#ffd58a','#7a9a5a'][i]);if(hi>.02)worker(g,mx,-108+30*(1-hi),q.o,{s:.74,turn:1,R:[15,-42,17+u,-58],L:[-10,-26,-8,-14]})}
        else if(q.k==='sink'){box(g,q.x,-121,42,12,0,'#e9d9c8');pen(g,'#8b93a0',2.4);g.beginPath();g.moveTo(q.x+34,-121);g.lineTo(q.x+34,-131);g.quadraticCurveTo(q.x+34,-136,q.x+27,-135);g.stroke();worker(g,mx-9,-116,q.o,{s:.7,turn:hi,L:[-10,-26,8,-14],R:hi>.05?[15,-42,17+u*hi,-58]:leak?[12,-30,18,-26+sin(t*7)*2]:[9,-26,12,-18]});if(leak){box(g,q.x+20,-119,13,9,1.5,'#6f98b5')}}
        else if(q.k==='dance'){const s=sin(t*3.4);worker(g,mx+s*5*(1-hi),-108-abs(cos(t*3.4))*3*(1-hi),q.o,{s:.74,turn:.5+.5*hi,lean:s*.12*(1-hi),L:[-14,-34,-15,mix(-52-s*6,-20,hi)],R:[14,-40,16+u*hi,mix(-52+s*6,-58,hi)]});ball(g,q.x+34,-150,4,'#ffd58a');glow(g,q.x+34,-150,18,['#ff8fa0','#8fd0ff','#ffe08a'][floor(t*1.6)%3],.6)}
        else{worker(g,mx,-108,q.o,{s:.74,turn:.4+.6*hi,L:[-10,-26,-6,-14],R:hi>.05?[15,-42,17+u*hi,-58]:[9,-26,8,-14]})}g.restore()}
      if(q.k==='shut'||on<.98){const w=21*(1-on*.72);g.fillStyle=css('#d98a6a');g.fillRect(q.x,-157,w,46);g.fillRect(q.x+42-w,-157,w,46);g.fillStyle='rgba(60,20,10,.14)';for(let i=0;i<3;i++){g.fillRect(q.x+w*(i+.6)/3,-157,1.6,46);g.fillRect(q.x+42-w*(i+.6)/3,-157,1.600,46)}}
      g.restore();pen(g,css(P.iron),1.6);line(g,q.x+21,-157,q.x+21,-111);line(g,q.x,-134,q.x+42,-134);if(q.k==='sink'){box(g,q.x+29,-157,13,10,1,css(P.cream));say(g,'4B',q.x+35.5,-151.6,F(7.500),css('#3a1d14'))}}
    g.fillStyle='#7fb8dd';for(const d of DP){dot(g,d.x,d.y,1.7,2.6);g.fill()}
    /* a cat on the ledge */
    {const jy=sin(CAT.j*PI)*14,mv=abs(CAT.to-CAT.x)>1,s=mv?sin(CAT.p):0;g.save();g.translate(CAT.x,-104-jy);g.scale(CAT.d*.9,.9);const f='#3d3b48',ey='#e8c24a';pen(g,f,3);if(mv){line(g,-8,-7,-8+s*4,0);line(g,7,-7,7-s*4,0);line(g,-5,-7,-5-s*4,0);line(g,10,-7,10+s*4,0)}g.beginPath();if(mv){pen(g,f,3.4);g.moveTo(-11,-10);g.quadraticCurveTo(-19,-12,-19,-22-s*2);g.stroke();dot(g,0,-10,13,5.6);fill(g,f);ball(g,14,-15,5.8,f);poly(g,10,-19,11,-25,14.500,-20.5);fill(g,f);poly(g,15,-20.500,18,-25,19,-18);fill(g,f);ball(g,16.5,-15.5,1,ey)}else{pen(g,f,3.4);g.moveTo(-7,-2);g.quadraticCurveTo(-18,2,-17,12+sin(t*1.8)*3);g.stroke();g.beginPath();g.moveTo(-9,0);g.bezierCurveTo(-11,-14,-2,-19,4,-18);g.bezierCurveTo(9,-12,8,-4,8,0);g.closePath();fill(g,f);ball(g,4,-22,6.2,f);poly(g,-1,-26,0,-33,4,-28);fill(g,f);poly(g,5,-28,9,-33,9.6,-25);fill(g,f);const bl=sin(t*.9)>.97?.15:1;dot(g,2.6,-22.500,1.1,1.6*bl);fill(g,ey);dot(g,7,-22.5,1.1,1.6*bl);fill(g,ey);ball(g,5,-20,.9,'#c2553a')}g.restore()}
    /* the workshop: Luis and a pipe that has ideas of its own */
    const on=fixd>0,e=on?FXT-fixd:0,sp=on?1-smooth((e-2.5)/.3):0,grb=on?smooth(e/.5)*(1-smooth((e-3)/.4)):0,tn=on&&e>.6&&e<2.9?(sin((e-.6)*5.500)*.5):0,up=on?smooth((e-3.2)/.4)*smooth((FXT-e)/.4):0;
    g.save();g.beginPath();g.rect(-79,-87,174,66);g.clip();if(N)glow(g,10,-80,120,'#ffe6b0',.4);
    pen(g,'#a5adb8',7);g.beginPath();g.moveTo(-79,-56);g.lineTo(-10,-56);g.quadraticCurveTo(0,-56,0,-46);g.lineTo(0,-18);g.stroke();pen(g,'#c5ccd6',2);line(g,-79,-58,-12,-58);box(g,-26,-61,16,11,2,'#7d8794');ball(g,-58,-56,8,'#fff4e8');pen(g,'#7d8794',2);dot(g,-58,-56,8);g.stroke();g.save();g.translate(-58,-56);g.rotate(on?mix(-1.8,1.2,sp)+sin(t*30)*sp*.2:-1);pen(g,'#c2255c',1.6);line(g,0,0,0,-6);g.restore();
    const lx=mix(30,16,grb);worker(g,lx,-20,LUIS,{dir:-1,turn:up,lean:grb*-.02,L:[mix(6,14,grb),-30,mix(mix(16,28,grb),-13,up),mix(-18,-34,grb)+tn*9+up*18],R:[13,-32,mix(mix(12,29,grb),17,up),mix(-20,-37,grb)+tn*9-up*24+sin(t*WV*2.4)*0],front:1});
    if(!up||up<.5){const hx=lx-mix(16,28,grb),hy=-20+mix(-18,-35,grb)+tn*9;g.save();g.translate(hx,hy);g.rotate(PI+tn*.7+mix(.7,.16,grb));pen(g,'#5d6b78',4);line(g,-6,0,14,0);pen(g,'#5d6b78',3);g.beginPath();g.arc(18,0,5,.7,TAU-.7);g.stroke();g.restore()}
    box(g,-79,-26,174,8,0,css(P.wood));box(g,56,-40,26,14,2,'#b5472a');box(g,64,-45,10,5,2,'#7d2f1b');g.restore();pen(g,css(P.iron),2);line(g,8,-87,8,-21);
    /* door: tall, arched, two leaves */
    const o=E.C.open;g.save();g.beginPath();g.moveTo(114,-2);g.lineTo(114,-74);g.quadraticCurveTo(114,-94,140,-94);g.quadraticCurveTo(168,-94,168,-74);g.lineTo(168,-2);g.closePath();g.save();fill(g,css(P.lit));if(o>.05)glow(g,140,-48,60,P.lit,.5*o);g.clip();const w=27*(1-o*.8);for(const s of [0,1]){const x=s?168-w:114;box(g,x,-96,w,96,0,css('#3f5f7a'));box(g,x+w*.2,-80,w*.6,34,1,css(N?'#ffdf9c':'#dfeaf0'));ball(g,s?x+w*.16:x+w*.84,-38,1.8,css(P.lit))}g.restore();pen(g,css(P.cream),3.4);g.stroke();g.restore();
    /* the hoist */
    const x=SX(),y=-176+SOFA.h;pen(g,css(P.iron),4);line(g,-98,-170,x-6,-170);line(g,-98,-154,x+10,-170);g.save();g.translate(x,-168);ball(g,0,0,5,css(P.wood));pen(g,css(P.ink,.75),1.500);g.rotate(SOFA.a.x*.5);line(g,0,4,0,SOFA.h-22);g.translate(0,SOFA.h-8);pen(g,css(P.ink,.75),1.3);line(g,0,-14,-19,-2);line(g,0,-14,19,-2);const k=SOFA.i;
    if(k===0){box(g,-23,-9,46,14,5,'#6f98b5');box(g,-26,-3,10,16,4,'#547d99');box(g,16,-3,10,16,4,'#547d99');box(g,-17,3,34,9,3,'#8fb4cc');box(g,-19,12,4,4,1,css(P.wood));box(g,15,12,4,4,1,css(P.wood))}else if(k===1){for(let i=0;i<7;i++)frond(g,0,-2,30+i%2*6,(i-3)*.42,css(P.leaf2),sin(t*1.3+i)*.06);poly(g,-12,-2,12,-2,8,14,-8,14);fill(g,'#c2553a');box(g,-20,14,40,3,1,css(P.wood))}else{box(g,-23,-12,46,12,2,'#3a1d14');box(g,-23,0,46,8,1,'#5a3020');g.fillStyle='#fff4e8';g.fillRect(-20,1,40,5);g.fillStyle='#22161a';for(let i=0;i<8;i++)g.fillRect(-18+i*5,1,2,3);box(g,-20,8,4,8,1,'#3a1d14');box(g,16,8,4,8,1,'#3a1d14')}g.restore();
    if(big){/* the water tower's tank */
      g.save();g.translate(-352,-95);g.rotate(TW.x*.08);box(g,-26,-52,52,52,3,css(P.wood));g.fillStyle='rgba(40,20,10,.16)';for(let i=1;i<7;i++)g.fillRect(-26+i*7.4,-52,1.4,52);pen(g,css(P.iron),2);line(g,-26,-40,26,-40);line(g,-26,-12,26,-12);poly(g,-31,-51,0,-74,31,-51);fill(g,css(P.brick2));say(g,'N',0,-26,F(20),css(P.cream));g.restore();
      /* the washing line */
      pen(g,css(P.ink,.6),1.3);g.beginPath();g.moveTo(274,-94);g.quadraticCurveTo(350,-84,426,-94);g.stroke();for(const q of LD){const u=(q.x-274)/152,y0=-94+u*(1-u)*20;g.save();g.translate(q.x,y0);g.rotate(q.s.x+sin(t*1.1+q.x)*.05);g.fillStyle=q.c;if(q.k===0){g.beginPath();g.moveTo(-6,0);g.lineTo(6,0);g.lineTo(11,8);g.lineTo(7,11);g.lineTo(7,26);g.lineTo(-7,26);g.lineTo(-7,11);g.lineTo(-11,8);g.closePath();g.fill()}else if(q.k===1){g.fillRect(-8,0,16,32);g.fillStyle='rgba(255,255,255,.4)';g.fillRect(-8,24,16,3)}else{g.beginPath();g.moveTo(-6,0);g.lineTo(6,0);g.lineTo(8,30);g.lineTo(2,30);g.lineTo(0,10);g.lineTo(-2,30);g.lineTo(-8,30);g.closePath();g.fill()}g.fillStyle=css(P.wood);g.fillRect(-5,-2,2,5);g.fillRect(3,-2,2,5);g.restore()}
      for(const [i,x0] of [[0,316],[1,392]])sparrow(g,x0,-94+((x0-274)/152)*(1-(x0-274)/152)*20,i?-1:1,t,i);}};
  const sparrow=(g,x,y,d,t,i)=>bird(g,x,y+1,d,{body:'#9c7350',belly:'#ead9c0',wing:'#6e4e35',beak:'#f0a03c',head:'#7d5a3e'},0,t+i*3,sin(t*1.3+i*2)>.92?3:0);
  E.bit=(g,q,P)=>{if(q.k==='*'){g.rotate(q.t*2);poly(g,0,-5,1.2,-1.2,5,0,1.2,1.2,0,5,-1.2,1.2,-5,0,-1.2,-1.2);fill(g,css(P.lit))}else ball(g,0,0,2.4,'#7fb8dd')};
  E.toy=()=>[SX(),-176+SOFA.h];
  E.touch=(x,y,big)=>{if(abs(x-SX())<28&&abs(y+176-SOFA.h)<26)return{grab(){SOFA.held=1},move(X,Y){SOFA.a.v+=(X-SX()-SOFA.a.x*60)*.004;SOFA.h=clamp(Y+176,28,160)},drop(){SOFA.held=0},tap(){SOFA.i=(SOFA.i+1)%3;SOFA.a.v+=2.4}};
    if(abs(x-CAT.x)<14&&y>-140&&y<-98)return{tap(){CAT.j=1;CAT.w=.6}}};
  E.touch2=(x,y,big)=>{for(const q of W5)if(x>q.x-3&&x<q.x+45&&y<-106&&y>-160)return{tap(){if(q.k==='shut'){q.to=1;q.w=q.w>0?q.w:WV+.5}else waving(q)}};
    if(x>-84&&x<100&&y<-16&&y>-92)return{tap(){if(!(fixd>0))fixd=begin(FXT)}};
    if(big){if(abs(x+352)<32&&y<0&&y>-172)return{tap(){TW.v+=9;for(let i=0;i<9;i++)E.fx.add(-352+(rnd(i,1)-.5)*44,-96,(rnd(i,2)-.5)*60,-20,{g:240,life:.9})}};for(const q of LD)if(abs(x-q.x)<11&&y<-52&&y>-98)return{tap(){LD.forEach(z=>{const d=abs(z.x-q.x);if(d<60)z.s.v+=(1-d/60)*6})}};}};
  E.moment=[20,-50];E.beats=[.8,1.6,2.9,3.8];
  E.about=/apartment|\brent|lease|loft|\btour\b|\bunit\b|maintenance|leak|\bsink\b|pets?\b|\bcats?\b|\bdogs?\b|parking|deposit|laundry|move in|bedroom|neighbor/;
  E.tell=(l,is,q)=>is(/\bdogs?\b|puppy/)?'Yes, one dog under 40 pounds, with a $300 pet deposit.':is(/\bcats?\b|kitten|\bpets?\b/)?'Yes, two cats or one small dog, with a $300 pet deposit.':is(/leak|sink|fix|broke|repair|maintenance/)?'Sorry about that. I’ve written it up for maintenance and asked for today.':is(/park|garage/)?'One garage spot is included. A second one is $85 a month.':is(/tour|see|visit|open|available|bedroom/)?`Two are open. You’re down for a tour ${q.when('Saturday','11:00 am')}.`:is(/laundry|wash/)?'There’s a washer and dryer on every floor, open day and night.':null;
  return E;
}

/* 9. Paper Kite Press: a print works by a stream, run by a water wheel, with its posters in the wind */
function print_(){
  const pal=[{sky:'#ebe7df',low:'#fbf9f4',ground:'#d5cfc2',floor:'#c8c1b1',ink:'#1d1b18',wall:'#fffdf7',cob:'#2440c9',cob2:'#1a309c',sun:'#f3c14b',far:'#dbd5c8',far2:'#cfc8b8',room:'#f4ecd6',lit:'#ffe7a8',leaf:'#6f8f7a',leaf2:'#93ad98',wood:'#8a6a4c',water:'#9db8e8',red:'#d8492f'},
    {sky:'#1a1917',low:'#35322c',ground:'#141311',floor:'#0d0c0b',ink:'#ebe7df',wall:'#3a3731',cob:'#5b74f0',cob2:'#4157c4',sun:'#f7efd6',far:'#26241f',far2:'#2f2c26',room:'#ffdf9a',lit:'#ffdf9a',leaf:'#3f5749',leaf2:'#557160',wood:'#5e4836',water:'#3b5390',red:'#e4694f'}];
  const F=(z,w=400)=>`${w} ${z}px "DM Serif Display","Instrument Serif",serif`,NOA={top:'#fffdf7',skin:SKIN[1],hair:'#17131f',cut:'bob',apron:'#2440c9'},RUN=5.2;
  const E=place({id:'print',name:'Paper Kite Press',who:'Paper Kite Press',font:F(20),pal,ink:['#2440c9','#8ea2ff'],say:{x:52,y:-192,top:-208},door:144,seed:11,from:-60,
    staff:{x:-22,y:-60,cap:'Noa, a designer, writes in',who:'Noa',q:'Is Ana’s menu ready to proof?',a:'Yes, version 3. It’s in the Moss & Fern folder.'},
    qa:[['What do posters cost?','From $14 each at 11 × 17 inches on cotton matte, and less from 25 up.'],['Do you have recycled paper?','Two kinds: a cotton matte and a brown kraft. Shall I mail samples?'],['Can you design it for me?','Yes. Tell me the idea, and a designer checks it before we print.']],
    headline:['Your front desk quotes the job','while you print.'],
    cast:[{top:'#2440c9',leg:'#1d1b18',hair:'#c46a3a',skin:SKIN[0],cut:'bob',prop:'box',bag:'#e2c39a'},{top:'#f3c14b',leg:'#3b3a52',hair:'#17131f',skin:SKIN[4],cut:'curl',hem:-24,flare:3,prop:'bag',bag:'#2440c9'},{top:'#d8492f',leg:'#1d1b18',hair:'#6b3a20',skin:SKIN[2],cut:'short'}],more:[{top:'#8a8577',leg:'#2440c9',hair:'#8d8d94',skin:SKIN[1],cut:'bun',scarf:'#d8492f'},{top:'#fffdf7',leg:'#1d1b18',hair:'#17131f',skin:SKIN[3],cut:'hat',hat:'#2440c9',prop:'bag',bag:'#f3c14b'}],
    ride:{k:'box',load:'#f3c14b',bike:'#2440c9',top:'#fffdf7',leg:'#1d1b18',hair:'#c46a3a',skin:SKIN[0],cut:'curl'},
    trees:h=>h>345?[{x:-520,s:1.3},{x:-630,s:1.05},{x:600,s:1.25}]:[{x:234,s:.95}],
    wood:P=>({leaf:P.leaf,leaf2:P.leaf2,trunk:P.wood})});
  let run=0,art=0,wh=0,wv=.7,fly=0;const SPL=[],GO={x:-196,to:-196,d:1,p:0,w:2,h:0,flap:0},FT=[],
    KT=[{x:-176,y:-172,ax:-206,c:0},{x:440,y:-190,ax:330,c:2}].map((q,i)=>({...q,ox:q.x,oy:q.y,vx:0,vy:0,held:0,r:0,i,tl:0})),
    BD=[0,1,2].map(i=>({x:232+i*44,k:i,f:1,w:0}));
  /* the three posters: a moon over hills, a sun, a wave */
  const poster=(g,k,x,y,w,h)=>{g.save();g.translate(x,y);g.scale(w/20,h/28);g.beginPath();g.rect(-10,-14,20,28);g.clip();if(k===0){g.fillStyle='#2440c9';g.fillRect(-10,-14,20,28);ball(g,3,-5,4.6,'#fff4d2');dot(g,-6,13,12,8);fill(g,'#5d8a6a');dot(g,8,15,11,8);fill(g,'#3f6a50')}else if(k===1){g.fillStyle='#f3c14b';g.fillRect(-10,-14,20,28);ball(g,0,2,6,'#d8492f');pen(g,'#d8492f',1.6);for(let i=0;i<10;i++){const a=i*TAU/10;line(g,cos(a)*8,2+sin(a)*8,cos(a)*11.5,2+sin(a)*11.5)}}else if(k===2){g.fillStyle='#fffdf7';g.fillRect(-10,-14,20,28);for(let i=0;i<5;i++){pen(g,i%2?'#d8492f':'#2440c9',2.2);g.beginPath();g.moveTo(-11,-4+i*4);g.bezierCurveTo(-5,-12+i*4,2,4+i*4,11,-5+i*4);g.stroke()}}else{g.fillStyle='#d8492f';g.fillRect(-10,-14,20,28);poly(g,0,-9,6,-1,0,8,-6,-1);fill(g,'#fffdf7');pen(g,'#fffdf7',1);g.beginPath();g.moveTo(0,8);g.quadraticCurveTo(4,11,0,14);g.stroke()}g.restore()};
  /* a kite goes up from its string's end once the street moves */
  const KU=()=>STILL.a>.02;E.settle=()=>{SPL.length=0;GO.to=GO.x;GO.flap=0};
  E.answered=()=>{wv+=3;fly=1};E.knock=()=>{KT[0].vx+=60};
  E.back=g=>{const P=E.P,N=E.dark,W=E.half+60,big=wideOn(E);
    /* low hills, ruled like an engraving */
    g.save();g.beginPath();g.rect(-W-10,-200,W*2+20,200);g.clip();for(const [x,r,h] of big?[[-560,330,96],[-150,300,70],[330,330,88],[700,280,110]]:[[-200,220,80],[230,200,74]]){dot(g,x,14,r,h);fill(g,css(P.far));g.save();dot(g,x,14,r,h);g.clip();pen(g,css(P.far2),1.2);for(let i=1;i<13;i++){dot(g,x+i*7,14+i*6,r,h);g.stroke()}g.restore()}g.restore();
    /* the works: white boards under three saw teeth, glass on the steep side */
    g.fillStyle=css(P.ink,.12);dot(g,52,1,146,5);g.fill();box(g,-88,-142,282,142,0,css(P.wall));g.fillStyle=css(P.ink,.055);for(let i=1;i<20;i++)g.fillRect(-88,-142+i*7,282,1);
    for(let i=0;i<3;i++){const x=-88+i*94;poly(g,x,-141,x,-182,x+94,-141);fill(g,css(P.wall));poly(g,x-3,-141,x-3,-188,x+97,-144,x+97,-138,x+4,-179,x+4,-141);fill(g,css(P.cob));poly(g,x+9,-144,x+9,-172,x+52,-153,x+52,-144);fill(g,N?css(P.lit):'#cfdcf5');pen(g,css(P.cob),1.6);line(g,x+24,-144,x+24,-165);line(g,x+38,-144,x+38,-159)}
    box(g,-92,-141,290,5,0,css(P.cob));
    fitted(g,'Paper Kite Press',-78,-120,196,26,z=>F(z),css(P.ink),'left');/* the kite in the name */
    {const kx=138,ky=-120;poly(g,kx,ky-13,kx+9,ky-1,kx,ky+12,kx-9,ky-1);fill(g,css(P.red));pen(g,css(P.wall),1.2);line(g,kx,ky-13,kx,ky+12);line(g,kx-9,ky-1,kx+9,ky-1);pen(g,css(P.ink),1.2);g.beginPath();g.moveTo(kx,ky+12);g.bezierCurveTo(kx+12,ky+20,kx+16,ky+4,kx+30,ky+12);g.stroke()}
    box(g,-76,-102,180,82,1,css(P.cob));g.fillStyle=css(P.room);g.fillRect(-71,-97,170,72);
    g.save();g.beginPath();g.rect(-71,-97,170,72);g.clip();for(let i=0;i<3;i++)poster(g,(i+1)%3,-58+i*20,-80,14,20);/* type cases */for(let r=0;r<3;r++){box(g,64,-92+r*12,34,10,1,'#b98d5e');g.fillStyle='rgba(60,35,15,.3)';for(let i=0;i<5;i++)g.fillRect(66+i*6.4,-90+r*12,5,6)}g.restore();
    /* the mill race */
    const a=-W,b=-90;g.fillStyle=css(P.water);g.fillRect(big?-300:a,-7,b-(big?-300:a),12);if(big){g.beginPath();g.moveTo(-300,-7);g.bezierCurveTo(-340,-20,-310,-40,-352,-52);g.lineTo(-366,-52);g.bezierCurveTo(-350,-30,-390,-10,-340,5);g.lineTo(-300,5);g.closePath();g.fill()}
    for(let x=-88;x<W;x+=24)box(g,x,-1.500,22,3.4,1,css(P.far2));
    if(big){/* stands for the posters */for(const q of BD){pen(g,css(P.wood),3);line(g,q.x-10,0,q.x-10,-22);line(g,q.x+10,0,q.x+10,-22)}}};
  E.tick=(dt,t,c,big)=>{if(run>0){const a=run;run-=dt;if(a>1.5&&run<=1.5)art=art}wv+=(.7-wv)*near(dt,.6);if(run>0)wv=max(wv,1.8);wh+=wv*dt;fly=max(0,fly-dt*.6);if(floor(wh*6/PI)!==floor((wh-wv*dt)*6/PI))for(let i=0;i<2;i++)SPL.push({x:-126-28+rnd(t*77,i)*14,y:-6,vx:-20-rnd(t*51,i)*24,vy:-40-rnd(t*33,i)*30*min(wv,2)});for(let i=SPL.length-1;i>=0;i--){const d=SPL[i];d.vy+=220*dt;d.x+=d.vx*dt;d.y+=d.vy*dt;if(d.y>0)SPL.splice(i,1)}
    for(const q of KT){if(!KU()){q.x=q.ax+(q.ax<0?14:-14);q.y=-46;q.vx=q.vy=q.held=0;continue}if(q.held){q.r+=(clamp(q.vx*.004,-.6,.6)-q.r)*near(dt,6)}else{const gx=q.ox+sin(t*.6+q.i*2)*14,gy=q.oy+sin(t*.9+q.i)*7;q.vx+=((gx-q.x)*9-q.vx*1.8)*dt;q.vy+=((gy-q.y)*9-q.vy*1.8)*dt;if(c.on&&hypot(c.x-q.x,c.y-q.y)<34){q.vx+=c.vx*dt*3;q.vy+=c.vy*dt*3}q.x+=q.vx*dt;q.y+=q.vy*dt;q.r+=(clamp(q.vx*.006,-.5,.5)+sin(t*1.2+q.i)*.08-q.r)*near(dt,4)}}
    const d=GO.to-GO.x;if(GO.flap>0)GO.flap-=dt;if(abs(d)>2){GO.d=sign(d);GO.x+=GO.d*dt*(GO.flap>0?70:26);const p=GO.p;GO.p+=dt*(GO.flap>0?14:7);if(floor(p/PI)!==floor(GO.p/PI)){FT.push({x:GO.x,d:GO.d,t:0,o:floor(GO.p/PI)%2});if(FT.length>16)FT.shift()}}else if((GO.w-=dt)<0){GO.w=3+rnd(t,2)*4;const L=big?[-200,-250,214,300,196]:[-196,-150,-206];GO.to=L[floor(rnd(t,6)*L.length)];if(big&&abs(GO.to-GO.x)>300&&rnd(t,8)>.4)GO.to=GO.x+40*(GO.x<0?-1:1)}
    for(const f of FT)f.t+=dt;while(FT.length&&FT[0].t>7)FT.shift();
    for(const q of BD){q.f=min(1,q.f+dt*2.2);if(q.f>=.5&&q.n!==undefined){q.k=q.n;q.n=undefined}}};
  const kiteAt=(g,q,t,P,s=1)=>{const C=[['#d8492f','#fffdf7'],['#2440c9','#f3c14b'],['#f3c14b','#d8492f'],['#fffdf7','#2440c9']][q.c];pen(g,css(P.ink,.5),1);g.beginPath();g.moveTo(q.ax,q.i?-78:-4);g.quadraticCurveTo((q.ax+q.x)/2+10,(q.y-20)/2+26,q.x,q.y+4);g.stroke();g.save();g.translate(q.x,q.y);g.rotate(q.r);g.scale(s,s);pen(g,css(P.ink,.6),1.3);g.beginPath();g.moveTo(0,20);const u=t*3+q.i;g.bezierCurveTo(10*sin(u),30,-10*sin(u+.8),42,8*sin(u+1.6),54);g.stroke();for(let i=1;i<4;i++){const y=22+i*9,x=7*sin(u+i*.6)*(i/3);poly(g,x-4,y-2.5,x,y,x-4,y+2.500);fill(g,C[i%2]);poly(g,x+4,y-2.5,x,y,x+4,y+2.5);fill(g,C[i%2])}
    poly(g,0,-22,15,-3,0,20,-15,-3);fill(g,C[0]);poly(g,0,-22,0,-3,-15,-3);fill(g,C[1]);poly(g,0,20,0,-3,15,-3);fill(g,C[1]);pen(g,css(P.ink,.7),1);line(g,0,-22,0,20);line(g,-15,-3,15,-3);poly(g,0,-22,15,-3,0,20,-15,-3);g.stroke();g.restore()};
  E.live=(g,t,P,N,big)=>{
    /* ripples and the wheel */
    pen(g,'rgba(255,255,255,.6)',1.4);for(let i=0;i<(big?7:4);i++){const x=-108-((i*34+t*22)%(big?200:130));line(g,x-6,-3+i%2*3,x+5,-3+i%2*3)}
    g.save();g.translate(-126,-42);box(g,24,-4,20,8,2,css(P.wood));g.rotate(-wh);pen(g,css(P.wood),4);dot(g,0,0,38);g.stroke();pen(g,css(P.wood),2);dot(g,0,0,29);g.stroke();for(let i=0;i<12;i++){g.rotate(TAU/12);pen(g,css(P.wood),i%2?2.4:0.1);if(i%2)line(g,0,0,0,-38);box(g,-6,-46,12,9,1,css(i%2?P.cob:P.wood))}ball(g,0,0,6,css(P.cob));ball(g,0,0,2.4,css(P.wall));g.restore();
    g.fillStyle=css(P.water);for(const d of SPL){ball(g,d.x,d.y,1.8,css(P.water))}
    /* the press room */
    g.save();g.beginPath();g.rect(-71,-97,170,72);g.clip();if(N)glow(g,10,-90,120,'#fff0c4',.4);const on=run>0,e=on?RUN-run:0,feed=on?smooth((e-.3)/.6):0,roll=on?smooth((e-.9)/1.7):0,take=on?smooth((e-2.7)/.4):0,show=on?smooth((e-3.1)/.4)*smooth((RUN-e)/.4):0;
    /* the press: bed, drum, flywheel driven by the wheel outside */
    box(g,-8,-44,72,20,2,'#2b2a33');box(g,-4,-48,64,5,1,'#54525f');const dx=mix(4,50,roll<1?roll:1);box(g,dx-3,-70,6,24,1,'#54525f');ball(g,dx,-56,11,'#2440c9');g.save();g.translate(dx,-56);g.rotate(roll*9);pen(g,'#8ea2ff',2);line(g,-8,0,8,0);line(g,0,-8,0,8);g.restore();
    g.save();g.translate(72,-46);g.rotate(on?wh*3:wh);pen(g,'#1d1b18',4);dot(g,0,0,19);g.stroke();for(let i=0;i<5;i++){g.rotate(TAU/5);pen(g,'#54525f',2.4);line(g,0,0,0,-18)}ball(g,0,0,4,'#d8492f');g.restore();
    if(on&&take<.5){g.save();const w=mix(0,46,feed);box(g,6,-50,w,2.6,0,'#fffdf7');if(roll>.02){g.beginPath();g.rect(6,-52,max(0,dx-6),5);g.clip();box(g,6,-50,46,2.6,0,['#2440c9','#f3c14b','#d8492f'][art])}g.restore()}
    const nx=-32;worker(g,nx,-24,NOA,{turn:show,L:on?(show>.02||take>0?[-14,-34,mix(20,-11,show),mix(-24,-46,show)]:[4,-24,mix(16,30,feed),-26]):[2,-26,18,-22+sin(t*1.5)*2],R:on?(show>.02?[14,-34,11,-46]:[12,-30,mix(20,34,feed)-roll*6,-27]):[12,-28,22,-24-sin(t*1.5)*2],front:1});if(take>.2){g.save();g.translate(mix(6,nx+0,show),mix(-52,-64,show));poster(g,art,0,0,mix(14,26,show),mix(6,35,show));pen(g,'rgba(29,27,24,.5)',.8);g.strokeRect(-mix(7,13,show),-mix(3,17.5,show),mix(14,26,show),mix(6,35,show));g.restore()}
    g.fillStyle='rgba(255,255,255,.22)';poly(g,-64,-97,-48,-97,-71,-50,-71,-80);g.fill();g.restore();pen(g,css(P.cob),2.4);line(g,14,-97,14,-90);
    /* the drying rack over the window */
    /* door */
    const o=E.C.open;g.fillStyle=css(P.lit);g.fillRect(118,-94,54,92);if(o>.05)glow(g,144,-48,60,P.lit,.5*o);const dk=54*(1-o*.8);box(g,118,-94,dk,92,0,css(P.cob));box(g,118+dk*.16,-86,dk*.68,38,1,css(N?'#ffe7a8':'#eef2ff'));pen(g,css(P.cob),1.4);line(g,118+dk*.5,-86,118+dk*.5,-48);line(g,118+dk*.16,-67,118+dk*.84,-67);ball(g,118+dk*.86,-36,2.6,css(P.sun));pen(g,css(P.ink),2.4);g.strokeRect(118,-94,54,92);
    /* the signs stand behind the goose, who walks in front of them */
    if(big)for(const q of BD){const f=abs(cos(q.f*PI));g.save();g.translate(q.x,-50);g.scale(q.f<1?max(.05,f):1,1);box(g,-20,-28,40,56,2,css(P.wood));poster(g,q.k,0,0,34,49);g.restore()}
    /* prints of goose feet, in cobalt */
    for(const f of FT){g.save();g.globalAlpha*=clamp((7-f.t)/3)*.85;g.translate(f.x-f.d*4,7+f.o*4);g.scale(f.d,1);pen(g,css(P.cob),1.7);line(g,0,0,5,-2.6);line(g,0,0,6.5,0);line(g,0,0,5,2.6);g.restore()}
    {/* the goose */const mv=abs(GO.to-GO.x)>2,fl=GO.flap>0,s=mv?sin(GO.p):0;g.save();g.translate(GO.x,3);g.scale(GO.d,1);g.rotate(s*.05);g.fillStyle='rgba(29,27,24,.12)';dot(g,0,0,16,3);g.fill();pen(g,css(P.cob),2.6);line(g,-2,-12,-2+s*6,-1,3+s*6,-1);line(g,4,-12,4-s*6,-1,9-s*6,-1);const nk=fl?.5:0;g.beginPath();g.moveTo(-24,-24);g.bezierCurveTo(-12,-32,8,-32,14,-24);g.bezierCurveTo(14,-10,-10,-8,-24,-24);g.closePath();fill(g,'#ffffff');pen(g,'rgba(29,27,24,.35)',.8);g.stroke();pen(g,'#ffffff',6);g.beginPath();g.moveTo(10,-24);const hx=14+nk*12+s*1.5,hy=-52+nk*16;g.bezierCurveTo(20,-34,8+nk*8,-42,hx,hy);g.stroke();ball(g,hx+1,hy,4.8,'#ffffff');poly(g,hx+5,hy-2,hx+13,hy+1,hx+5,hy+3);fill(g,'#f3a13b');if(fl&&sin(t*16)>0){poly(g,hx+5,hy+3,hx+11,hy+6,hx+4,hy+4);fill(g,'#f3a13b')}ball(g,hx+2,hy-1.2,1.1,'#1d1b18');if(fl){const u=sin(t*20);poly(g,-10,-26,6,-26,-14,-34-u*18);fill(g,'#e6e3da')}else{g.beginPath();g.moveTo(6,-26);g.bezierCurveTo(0,-14,-14,-16,-22,-24);g.bezierCurveTo(-12,-28,-2,-29,6,-26);g.closePath();fill(g,'#e6e3da')}g.restore()}};
  E.top=(g,t,P,N,big)=>{if(KU())for(const q of KT){if(!big&&q.i)continue;g.save();g.globalAlpha*=STILL.a;kiteAt(g,q,t,P,big?1.15:.92);g.restore()}};
  E.bit=(g,q,P)=>{g.rotate(q.t*3);g.fillStyle=['#2440c9','#f3c14b','#d8492f'][q.i%3];g.fillRect(-3,-2,6,4)};
  E.toy=()=>[KT[0].x,KT[0].y];
  E.touch=(x,y,big)=>{if(KU())for(const q of KT){if(!big&&q.i)continue;if(hypot(x-q.x,y-q.y)<24)return{grab(){q.held=1;q.px=q.x},move(X,Y){q.vx=(X-q.x)*30;q.vy=(Y-q.y)*30;q.x=X;q.y=clamp(Y,-300,-40)},drop(){q.held=0},tap(){q.vx+=130;q.vy-=60}}}
    if(abs(x-GO.x)<24&&y>-62&&y<8)return{tap(){GO.flap=1.5;GO.w=0;GO.to=GO.x+(GO.x>-170?-1:1)*46}}};
  E.touch2=(x,y,big)=>{if(hypot(x+126,y+42)<48)return{tap(){wv+=6}};if(x>-76&&x<104&&y<-20&&y>-102)return{tap(){if(!(run>0)){run=begin(RUN);art=(art+1)%3}}};
    if(big){for(const q of BD)if(abs(x-q.x)<21&&y<-18&&y>-80)return{tap(){if(q.f>=1){q.f=0;q.n=(q.k+1)%4}}};}
    if(y<-104&&y>-190&&x>-90&&x<196)return{tap(){for(let i=0;i<12;i++)E.fx.add(x+(rnd(i,1)-.5)*30,y,(rnd(i,2)-.5)*110,-40-rnd(i,3)*50,{g:110,life:1.5,i})}}};
  E.moment=[-20,-50];E.beats=[.7,1.8,2.9,4];
  E.about=/poster|print|flyer|business cards?|brochure|proof|mockup|design|logo|banner|\bmenu cards?|kraft|matte|paper kite/;
  E.tell=(l,is,q)=>is(/recycl|kraft|matte|paper/)?'Two recycled papers: a cotton matte and a brown kraft. Want samples?':is(/design|mockup|logo|draw/)?'Tell me the idea and I’ll make a first look. A designer checks it before we print.':is(/poster|flyer|how much|cost|price|print/)?(q.n>1?`${q.n} posters at 11 × 17 inches? I’ll have a quote ready in a minute.`:'Posters start at $14 each at 11 × 17 inches, and cost less from 25 up.'):is(/soon|fast|when|rush/)?'Most jobs print in three days. Rush jobs can go out the next day.':null;
  return E;
}

/* 10. Cedar & Pine Bookkeeping: an office built into a great tree, with a basket on a rope */
function books(){
  const pal=[{sky:'#e9f0e2',low:'#fbfdf7',ground:'#c7dab4',floor:'#b4cba0',ink:'#1e3a2a',wall:'#fbf7ea',wood:'#a97c50',wood2:'#8b6340',bark:'#7a5638',bark2:'#664528',green:'#2b7a4b',green2:'#1f5e39',sun:'#ffd98a',far:'#d5e3c8',far2:'#c3d6b4',room:'#fff3cf',lit:'#ffe3a0',leaf:'#4f9460',leaf2:'#75b27d',leaf3:'#3b7a4c',cream:'#fffdf4',red:'#d9694a'},
    {sky:'#0f1c15',low:'#234233',ground:'#0c1710',floor:'#070f0a',ink:'#e9f0e2',wall:'#d8d2bb',wood:'#7d5a39',wood2:'#64472c',bark:'#4c3523',bark2:'#3c2919',green:'#2f8a55',green2:'#226a40',sun:'#f6f3cf',far:'#162a1f',far2:'#1c3426',room:'#ffdc8e',lit:'#ffdc8e',leaf:'#2b6a41',leaf2:'#418a58',leaf3:'#1f5031',cream:'#f1ecd6',red:'#e07a5a'}];
  const F=(z,w=600)=>`${w} ${z}px "IBM Plex Sans",Inter,sans-serif`,MARA={top:'#2b7a4b',skin:SKIN[1],hair:'#6b3a20',cut:'bun',glasses:1},ADD=5.2;
  const E=place({id:'books',name:'Cedar & Pine Bookkeeping',who:'Cedar & Pine desk',font:F(20),pal,ink:['#2b7a4b','#7fd6a0'],say:{x:40,y:-194,top:-208},door:146,seed:12,from:-60,
    staff:{x:-28,y:-64,cap:'Mara, a bookkeeper, writes in',who:'Mara',q:'Chase missing receipts every Monday.',tool:'schedule_task',title:'Approve this automation',a:'Approve once; Monday runs won’t ask again.',btn:'Approve',ok:'Set for Mondays at 8:00 am. Its runs won’t ask again unless the job changes.'},
    qa:[['What do monthly books cost?','From $180 a month, for up to 100 transactions.'],['Where is my year-end close?','2 of 7 steps are done. Your receipts come next. Want the list?'],['Can I deduct my van?','It depends how you use it. I’ve asked Mara, who answers within a day.']],
    headline:['Your front desk sorts receipts','while you add it up.'],
    cast:[{top:'#d9694a',leg:'#1e3a2a',hair:'#17131f',skin:SKIN[4],cut:'curl',prop:'bag',bag:'#fffdf4'},{top:'#e8c25a',leg:'#4a5a4a',hair:'#8d8d94',skin:SKIN[0],cut:'short',prop:'case',case:'#8b6340'},{top:'#6f9fb8',leg:'#1e3a2a',hair:'#3b2320',skin:SKIN[2],cut:'bob',hem:-24,flare:2}],more:[{top:'#fffdf4',leg:'#2b7a4b',hair:'#c46a3a',skin:SKIN[1],cut:'bun',prop:'bag',bag:'#d9694a'},{top:'#2b7a4b',leg:'#33303f',hair:'#d8d4ea',skin:SKIN[3],cut:'hat',hat:'#e8c25a'}],
    ride:{k:'pup',load:'#a97c50',bike:'#2b7a4b',top:'#d9694a',leg:'#1e3a2a',hair:'#17131f',skin:SKIN[1],cut:'bun'},
    trees:h=>h>345?[{x:-600,s:1.3},{x:660,s:1.3}]:[],
    wood:P=>({leaf:P.leaf,leaf2:P.leaf2,trunk:P.bark})});
  let add=0,rest_=0;const BK={h:92,held:0,a:swing(22,1.2),n:3,got:0},SQ={u:1,x:-66,y:-121,a:0,b:0,k:0,w:3,p:0,d:1,nut:0},AC=[],WP={k:0,w:2,hop:0},CAN=swing(26,2),HM={a:swing(9,.7),w:0},
    /* an abacus for a fence, on a phone: slide the beads */
    AB=[0,1,2].map(r=>({y:-14-r*13,b:[0,1,2,3,4].map(i=>i*11+(i>2-r%2?9+r*4:0))})),BEE=[0,1,2,3].map(i=>i);let grabB=null;
  const AX=()=>-214,AW=()=>86,SPOT=[[-66,-121],[-12,-121],[70,-121],[176,-114],[-100,-150]];
  const nut=(x,y)=>{if(AC.length<8)AC.push({x,y,v:0,t:0,b:0,vx:(rnd(x,y)-.5)*30})};
  E.settle=()=>{AC.length=0;WP.k=0;if(SQ.u<1){SQ.u=1;SQ.x=SQ.zx;SQ.y=SQ.zy}};
  E.answered=()=>{BK.a.v+=1.5;CAN.v+=.5};E.knock=()=>{CAN.v+=1;nut(100,-140);nut(-40,-140)};
  const foliage=(g,L,P,sw)=>{for(const [x,y,r,k] of L){ball(g,x+sw*(200-y*.2)*.05,y,r,css(k===2?P.leaf3:k?P.leaf2:P.leaf))}};
  /* the crown, back and front */
  const TOPB=[[-96,-150,34,2],[-50,-168,36,2],[20,-172,38,2],[96,-172,36,2],[160,-160,36,2],[204,-140,28,2]],TOPF=[[-116,-134,22,0],[-84,-152,25,0],[-40,-160,24,0],[10,-163,25,0],[62,-164,25,0],[116,-160,26,0],[166,-148,27,0],[206,-126,20,0],[-92,-160,10,1],[-46,-170,11,1],[16,-174,11,1],[72,-174,11,1],[126,-172,12,1],[174,-160,11,1]];
  E.back=g=>{const P=E.P,N=E.dark,W=E.half+60,big=wideOn(E);
    /* far woods in two soft rows */
    for(const [c,h,s] of [[P.far,96,46],[P.far2,62,34]]){g.fillStyle=css(c);g.beginPath();g.moveTo(-W,0);for(let x=-W;x<=W;x+=s){const y=-h-rnd(x,h)*26;g.lineTo(x,-h*.5);g.quadraticCurveTo(x+s*.5,y*1.25,x+s,-h*.5)}g.lineTo(W,0);g.closePath();g.fill()}
    foliage(g,TOPB,P,0);
    /* the trunk, wide at the root, with the door cut into it */
    g.beginPath();g.moveTo(84,2);g.bezierCurveTo(104,-14,108,-60,100,-150);g.lineTo(188,-150);g.bezierCurveTo(182,-70,190,-20,214,2);g.closePath();fill(g,css(P.bark));pen(g,css(P.bark2),2.4);for(const [a,b] of [[112,-108],[182,-100],[178,-60]]){g.beginPath();g.moveTo(a,b);g.quadraticCurveTo(a+4,b+22,a-1,b+44);g.stroke()}
    pen(g,css(P.bark),11);g.beginPath();g.moveTo(106,-140);g.bezierCurveTo(40,-140,-60,-126,-138,-150);g.stroke();
    /* the office: boards, a bark roof, propped on stilts of its own */
    g.fillStyle=css(P.ink,.12);dot(g,48,1,148,5);g.fill();box(g,-92,-128,196,122,2,css(P.wall));g.fillStyle=css(P.ink,.07);for(let i=1;i<14;i++)g.fillRect(-92+i*14,-128,1.2,122);
    box(g,-98,-10,206,10,2,css(P.wood2));for(let x=-94;x<104;x+=18)box(g,x,-10,16,4,1,css(P.wood));
    poly(g,-108,-122,-88,-148,104,-148,112,-122);fill(g,css(P.green2));g.fillStyle='rgba(255,255,255,.1)';for(let i=0;i<14;i++)poly(g,-102+i*15,-122,-90+i*14,-148,-88+i*14,-148,-98+i*15,-122),g.fill();
    /* the plank with the name, hung from the roof */
    pen(g,css(P.wood2),1.4);line(g,-66,-122,-66,-116);line(g,78,-122,78,-116);box(g,-84,-118,180,19,3,css(P.wood));box(g,-81,-115.500,174,14,2,css(P.cream));fitted(g,'Cedar & Pine Bookkeeping',6,-108,166,13.5,z=>F(z,700),css('#1e3a2a'));
    /* window */
    box(g,-78,-94,172,72,3,css(P.green));g.fillStyle=css(P.room);g.fillRect(-73,-89,162,62);
    g.save();g.beginPath();g.rect(-73,-89,162,62);g.clip();for(let r=0;r<2;r++){box(g,38,-66+r*26,52,2.4,0,css(P.wood));for(let i=0;i<7;i++){const h=15+(i*5+r*3)%5;box(g,40+i*7,-66+r*26-h,6,h,1,['#2b7a4b','#d9694a','#e8c25a','#6f9fb8','#1e3a2a'][(i+r*2)%5]);g.fillStyle='rgba(255,255,255,.7)';g.fillRect(41+i*7,-66+r*26-h+4,4,3)}}
    box(g,2,-86,28,20,1,'#fffdf4');pen(g,'#2b7a4b',1.6);g.beginPath();g.moveTo(5,-70);g.lineTo(12,-75);g.lineTo(18,-73);g.lineTo(27,-83);g.stroke();g.restore();
    /* roots and moss */
    for(let x=-W;x<W;x+=17){if(x>80&&x<220)continue;pen(g,css(P.leaf,.55),1.5);const k=rnd(x,2)*4;line(g,x,1,x-2,-5-k);line(g,x+2,1,x+4,-4-k)}
    if(big){/* the second tree, with a lookout, and a rope bridge between them */
      foliage(g,[[404,-146,30,2],[450,-164,36,2],[500,-150,32,2]],P,0);g.beginPath();g.moveTo(424,2);g.bezierCurveTo(438,-14,440,-70,436,-150);g.lineTo(474,-150);g.bezierCurveTo(470,-60,474,-16,492,2);g.closePath();fill(g,css(P.bark));box(g,404,-100,104,7,2,css(P.wood2));pen(g,css(P.wood2),2.4);for(let i=0;i<6;i++)line(g,408+i*19,-100,408+i*19,-120);line(g,406,-120,506,-120);foliage(g,[[388,-134,20,0],[420,-154,24,0],[462,-162,25,0],[506,-148,24,0],[526,-128,17,0],[430,-164,10,1],[474,-172,11,1]],P,0);
      pen(g,css(P.bark),6);line(g,-478,0,-474,-104);line(g,-362,0,-366,-104);foliage(g,[[-476,-112,20,0],[-364,-112,20,0],[-482,-120,8,1],[-370,-120,8,1]],P,0)}
    /* abacus frame */
    if(!big){const a=AX(),w=AW();box(g,a-5,-52,5,54,1.500,css(P.wood2));box(g,a+w,-52,5,54,1.5,css(P.wood2));box(g,a-7,-54,w+14,5,2,css(P.wood));pen(g,css(P.ink,.5),1.2);for(const r of AB)line(g,a,r.y,a+w,r.y)}};
  E.tick=(dt,t,c,big)=>{if(add>0)add-=dt;CAN.step(dt);if(c.on&&c.y<-118&&c.y>-190&&c.x>-130&&c.x<220)CAN.v+=clamp(c.vx,-300,300)*dt*.004;
    if(!BK.held)BK.h+=(92+sin(t*.4)*14-BK.h)*near(dt,.6);BK.a.step(dt);HM.a.step(dt);if(HM.w>0)HM.w-=dt;
    /* the squirrel: along the eaves, down for acorns, and back */
    if(SQ.u<1){SQ.u=min(1,SQ.u+dt/SQ.T);SQ.p+=dt*16;const u=SQ.u;SQ.x=mix(SQ.ax,SQ.zx,u);SQ.y=mix(SQ.ay,SQ.zy,u)-sin(u*PI)*(abs(SQ.zy-SQ.ay)>40?26:9)}else if((SQ.w-=dt)<0){const q=AC.find(z=>z.b>2&&z.t<7);SQ.w=1.6+rnd(t,2)*3;if(q&&SQ.y<-40){go(q.x,2);q.t=7}else{if(SQ.y>-40)SQ.nut=3;const s=SPOT[floor(rnd(t,4)*SPOT.length)];go(s[0],s[1])}}SQ.nut=max(0,SQ.nut-dt);
    for(let i=AC.length-1;i>=0;i--){const q=AC[i];q.t+=dt;q.v+=420*dt;q.y+=q.v*dt;q.x+=q.vx*dt*(q.b<3?1:0);if(q.y>1){q.y=1;q.v*=-.42;q.b++;if(abs(q.v)<20)q.v=0}if(q.t>7.6)AC.splice(i,1)}
    if((WP.w-=dt)<0){WP.w=3+rnd(t,7)*3;WP.k=1}WP.k=max(0,WP.k-dt*.8);};
  const go=(x,y)=>{SQ.ax=SQ.x;SQ.ay=SQ.y;SQ.zx=x;SQ.zy=y;SQ.u=0;SQ.T=max(.45,hypot(x-SQ.x,y-SQ.y)/130);SQ.d=sign(x-SQ.x)||1};
  const squirrel=(g,x,y,d,t,run,p,nt)=>{g.save();g.translate(x,y);g.scale(d*.95,.95);const f='#b5653a',f2='#8f4a28',s=run?sin(p):0;g.beginPath();g.moveTo(-7,-4);g.bezierCurveTo(-26,-2,-28,-24+s*3,-17,-29+sin(t*3)*1.5);g.bezierCurveTo(-8,-30,-10,-20,-14,-18);g.bezierCurveTo(-15,-10,-8,-10,-5,-8);g.closePath();fill(g,f2);if(run){dot(g,0,-7,10,5,-.08+s*.1);fill(g,f);pen(g,f2,2.4);line(g,-5,-4,-7+s*4,0);line(g,6,-4,8-s*4,0);ball(g,10,-11,4.6,f);dot(g,8.6,-16,1.5,3);fill(g,f);ball(g,11.500,-11.8,.9,'#1c120c')}else{dot(g,-1,-8,6.4,8.4,.12);fill(g,f);dot(g,2,-7,3.4,5.8);fill(g,'#f1d9b8');ball(g,3,-18,5,f);dot(g,.6,-23.500,1.6,3.2,-.2);fill(g,f);dot(g,4.4,-23.5,1.6,3.2,.2);fill(g,f);ball(g,5,-18.8,1,'#1c120c');ball(g,8,-17,1,'#1c120c');const n=nt>0?abs(sin(t*14))*1:0;pen(g,f2,2);line(g,1,-11,6,-12-n);if(nt>0){ball(g,7.6,-13-n,2.6,'#c99a4a');box(g,5,-16.500-n,5.2,2.6,1.2,'#7a5638')}pen(g,f2,2.2);line(g,-3,-.6,4,-.6)}g.restore()};
  E.live=(g,t,P,N,big)=>{const k=css(P.ink);
    /* beads */
    if(!big){const a=AX();AB.forEach((r,j)=>r.b.forEach((b,i)=>{ball(g,a+7+b,r.y,5.6,css([P.red,P.green,'#e8c25a'][(i+j)%3]));ball(g,a+5.4+b,r.y-1.8,1.5,'rgba(255,255,255,.5)')}))}
    /* inside: Mara and the adding machine */
    const on=add>0,e=on?ADD-add:0,tp=on?smooth((e-.1)/2.4):.12+.04*sin(t),tap=(on&&e<2.6?abs(sin(t*13)):abs(sin(t*3.2))*.6),tear=on?smooth((e-2.7)/.35):0,st=on?smooth((e-3.3)/.3)*smooth((ADD-e)/.4):0;
    g.save();g.beginPath();g.rect(-73,-89,162,62);g.clip();if(N)glow(g,0,-84,100,'#fff0c4',.45);
    worker(g,-38,-28,MARA,{s:.9,turn:st,L:[-4,-26,mix(17,-12,st),mix(-15-tap*4,-18,st)],R:[13,-30,mix(24,14,st),mix(-14-(1-tap)*4,-48,st)],front:1});
    if(st>0){g.save();g.translate(-24,-82+(1-st)*8);g.globalAlpha*=st;box(g,-9,-10,19,25,1,'#fffdf4');pen(g,'#2b7a4b',2.6);line(g,-5,4,-1,8,6,-3);g.restore()}
    box(g,-73,-32,162,8,0,css(P.wood));box(g,-24,-43,30,12,3,'#3b4a44');box(g,-21,-49,24,8,2,'#54665f');for(let i=0;i<4;i++)box(g,-20+i*6,-40,4,3,1,i===3?'#d9694a':'#e9f0e2');box(g,-18,-47.500,18,4.5,1,'#bfe6c9');g.restore();
    /* the paper tape: out over the sill, curling down the front */
    {const n=round(6+tp*44),L=[];for(let i=0;i<=n;i++){const u=i*2.9;L.push([14+min(u,30)*.6+(u>30?sin((u-30)*.09+t*1.3)*5*min(1,(u-30)/40):0),-46+(u<22?-sin(u/22*PI/2)*8:-8+(u-22))])}g.save();if(tear>0){g.globalAlpha*=1-tear;g.translate(tear*20,tear*30)}g.beginPath();g.rect(-73,-89,400,90);g.clip();pen(g,'rgba(30,58,42,.25)',9.5);g.beginPath();L.forEach((q,i)=>i?g.lineTo(q[0]+.8,min(-2,q[1])+.8):g.moveTo(q[0],q[1]));g.stroke();pen(g,'#fffef8',8);g.beginPath();L.forEach((q,i)=>i?g.lineTo(q[0],min(-2,q[1])):g.moveTo(q[0],q[1]));g.stroke();pen(g,'rgba(43,122,75,.6)',1);for(let i=8;i<n;i+=3){const q=L[i];if(q[1]<-5)line(g,q[0]-2.4,q[1],q[0]+(i%2?2.4:.6),q[1])}g.restore()}
    pen(g,css(P.green),2.4);line(g,34,-89,34,-32);
    /* door in the trunk */
    const o=E.C.open;g.save();g.beginPath();g.moveTo(120,-1);g.lineTo(120,-70);g.bezierCurveTo(122,-96,170,-96,172,-70);g.lineTo(172,-1);g.closePath();fill(g,css(P.lit));if(o>.05)glow(g,146,-46,58,P.lit,.55*o);g.clip();const dk=52*(1-o*.8);box(g,120,-96,dk,96,0,css(P.green));g.fillStyle='rgba(0,0,0,.1)';for(let i=1;i<4;i++)g.fillRect(120+dk*i/4,-96,1.2,96);dot(g,120+dk/2,-62,dk*.26,13);fill(g,css(N?'#ffe3a0':'#f3f8ea'));ball(g,120+dk*.85,-36,2.500,css('#e8c25a'));g.restore();g.beginPath();g.moveTo(120,-1);g.lineTo(120,-70);g.bezierCurveTo(122,-96,170,-96,172,-70);g.lineTo(172,-1);pen(g,css(P.bark2),4);g.stroke();
    /* the crown in front, stirring */
    const sw=CAN.x+sin(t*.7)*.12;foliage(g,TOPF,P,sw);
    /* pulley and basket */
    {const y=-146+BK.h;pen(g,css(P.wood2),1.500);g.save();g.translate(-132,-146);ball(g,0,0,5.5,css(P.wood));ball(g,0,0,2,css(P.bark2));g.rotate(BK.a.x*.4);pen(g,css(P.wood2),1.5);line(g,3,0,3,BK.h-20);line(g,-4,0,-4,min(30,BK.h));g.translate(3,BK.h-6);pen(g,css(P.wood2),1.8);g.beginPath();g.arc(0,2,12,PI,0);g.stroke();for(let i=0;i<BK.n;i++){g.save();g.translate(-7+i*6,-2);g.rotate((i-1)*.22);box(g,-4,-11,8,14,.5,'#fffef8');pen(g,'rgba(43,122,75,.6)',1);line(g,-2,-7,2,-7);line(g,-2,-4,1,-4);g.restore()}poly(g,-15,0,15,0,11,17,-11,17);fill(g,css(P.wood));pen(g,css(P.wood2),1.3);for(let i=0;i<3;i++)line(g,-13+i,4+i*4.5,13-i,4+i*4.5);for(let i=-2;i<3;i++)line(g,i*5.5,1,i*4.4,16);box(g,-17,-2,34,4,2,css(P.wood2));g.restore()}
    /* a woodpecker on the trunk */
    {const h=WP.k>.2?sin(t*46)*2.6:0;g.save();g.translate(193,-88);g.scale(-1,1);g.rotate(-.12);dot(g,0,0,4.6,10,.12);fill(g,'#23262b');dot(g,2.6,1,2.6,7.500,.1);fill(g,'#f4f1e6');ball(g,2+h,-12,4.4,'#23262b');poly(g,-1+h,-15,3+h,-20,6+h,-14);fill(g,'#d9432f');poly(g,5.500+h,-13,12+h,-11.4,5.5+h,-10.4);fill(g,'#8b8f96');ball(g,3.4+h,-12.6,.9,'#fff');poly(g,-3,8,1,8,-2,17);fill(g,'#23262b');g.restore()}
    for(const q of AC){g.save();g.globalAlpha*=clamp((7.6-q.t)*2);g.translate(q.x,q.y-3);dot(g,0,0,3.2,4);fill(g,'#c99a4a');box(g,-4,-4.6,8,3.4,1.6,css(P.bark));g.restore()}
    squirrel(g,SQ.x,SQ.y,SQ.d,t,SQ.u<1,SQ.p,SQ.nut);
    if(big){/* the rope bridge and a hammock */
      pen(g,css(P.wood2),2);g.beginPath();g.moveTo(196,-98);g.quadraticCurveTo(300,-62,406,-98);g.stroke();g.beginPath();g.moveTo(196,-120);g.quadraticCurveTo(300,-84,406,-120);g.stroke();for(let i=1;i<14;i++){const u=i/14,x=mix(196,406,u),y=-98+u*(1-u)*72;box(g,x-5.500,y-1.500,11,3.4,1,css(P.wood));if(i%2){pen(g,css(P.wood2),1);line(g,x,y,x,y-22)}}
      const a=HM.a.x*.2+sin(t*.9)*.05;g.save();g.translate(-420,-92);g.rotate(a);pen(g,css(P.cream),1.4);line(g,-50,2,-38,42);line(g,50,2,38,42);g.beginPath();g.moveTo(-48,34);g.quadraticCurveTo(0,86,48,34);g.quadraticCurveTo(0,64,-48,34);g.closePath();fill(g,css(P.red));g.save();g.translate(0,54);pen(g,'#33303f',7);g.beginPath();g.moveTo(4,0);g.quadraticCurveTo(22,-8,38,-20);g.stroke();box(g,-24,-12,30,13,6,'#e8c25a');head(g,{hair:'#8d8d94',skin:SKIN[0],cut:'short'},-28,-18,6.8,7.4,look(HM.w||0));if(HM.w>0){pen(g,'#c9a544',5);line(g,-10,-8,-4,-22,-3+sin(HM.w*7)*5,-34);ball(g,-3+sin(HM.w*7)*5,-36,2.8,SKIN[0])}else{box(g,-16,-26,14,9,1,'#fffef8');pen(g,'#c9a544',4);line(g,-12,-8,-8,-18)}g.restore();g.restore()}};
  E.bit=(g,q,P)=>{g.rotate(q.t*3+q.i);dot(g,0,0,4.4,2);fill(g,css(q.i%2?P.leaf:P.leaf2))};
  E.toy=()=>[-129,-146+BK.h];
  const slide=(r,i,x)=>{const m=AW()-14,b=r.b;b[i]=clamp(x,i*11,m-(4-i)*11);for(let j=i+1;j<5;j++)b[j]=max(b[j],b[j-1]+11);for(let j=i-1;j>=0;j--)b[j]=min(b[j],b[j+1]-11)};
  E.touch=(x,y,big)=>{if(abs(x+129)<20&&abs(y+146-BK.h)<24)return{grab(){BK.held=1},move(X,Y){BK.a.v+=(X+129)*.0016;BK.h=clamp(Y+146,34,136)},drop(){BK.held=0},tap(){BK.n=BK.n%5+1;BK.a.v+=2}};
    if(hypot(x-SQ.x,y-SQ.y+12)<19)return{tap(){SQ.nut=0;const s=SPOT[(floor(rnd(E.k++,3)*4)+1)%5];go(s[0]===SQ.x?s[0]+40:s[0],s[1]);SQ.w=1.5}};
    const a=AX(),w=AW();if(!big&&x>a-4&&x<a+w+4&&y>-50&&y<-4){const r=AB[clamp(round((-14-y)/13),0,2)],X=x-a-7;let i=0;r.b.forEach((b,j)=>{if(abs(b-X)<abs(r.b[i]-X))i=j});return{grab(){},move(X){slide(r,i,X-a-7)},drop(){},tap(){const m=w-14,L=r.b[4]-r.b[0]>44.5?0:r.b[0]<4?1:0;r.b.forEach((b,j)=>r.b[j]=L?m-(4-j)*11:j*11+(j>2?m-44:0))}}}};
  E.touch2=(x,y,big)=>{if(abs(x-193)<13&&y<-68&&y>-114)return{tap(){WP.k=1.4}};if(x>-78&&x<94&&y<-22&&y>-94)return{tap(){if(!(add>0))add=begin(ADD)}};
    if(big){if(abs(x+420)<52&&y<-20&&y>-100)return{tap(){HM.a.v+=2;waving(HM)}};if((hypot(x+476,y+112)<21||hypot(x+364,y+112)<21))return{tap(){HM.a.v+=x<-420?2.4:-2.4;leaves(x,y)}};if(x>384&&x<530&&y<-120&&y>-190)return{tap(){leaves(x,y);nut(x,y)}}}
    if(y<-116&&y>-196&&x>-138&&x<226)return{tap(){CAN.v+=x>50?-2.4:2.4;leaves(x,y);nut(x,-136);nut(x+14,-150)}}};
  const leaves=(x,y)=>{for(let i=0;i<9;i++)E.fx.add(x+(rnd(i,x)-.5)*56,y+(rnd(i,y)-.5)*26,(rnd(i,3)-.5)*40,8,{g:50,life:1.900,i})};
  E.moment=[-20,-50];E.beats=[.9,2,3,4.2];
  E.about=/bookkeep|receipt|\btax|invoice|payroll|deduct|year.?end|\bclose\b|account|ledger|expense|1099|quarterly|\bbooks\b|mara/;
  E.tell=(l,is,q)=>is(/deduct|write.?off|van|car\b/)?'It depends how you use it. I’ve asked Mara, who answers within a day.':is(/close|status|progress|year.?end/)?'2 of 7 steps are done. Your receipts come next. Want the list?':is(/cost|price|much|month|fee/)?'Monthly books start at $180, up to 100 transactions. The year-end close is $450.':is(/receipt/)?'Send them here, a photo is fine. I’ll file them and tell you what’s missing.':is(/tax|quarter/)?'I can remind you two weeks before each quarter is due. Mara checks the numbers.':null;
  return E;
}

/* 11. Bayview Community Library: columns by the water, two stone lions, and a ladder on wheels */
function library(){
  const pal=[{sky:'#f5ead6',low:'#fffaf0',ground:'#e2d2b4',floor:'#d6c39f',ink:'#3d1016',stone:'#fffaf0',stone2:'#eadcc2',stone3:'#d9c7a5',red:'#8c1c2b',red2:'#6f1421',sun:'#ffc98a',sea:'#a9cbd3',sea2:'#8fb9c4',far:'#e3d6bd',room:'#f3dfb4',lit:'#ffdc97',leaf:'#7f9468',leaf2:'#9fb285',wood:'#8a5a3a',gold:'#d8a441'},
    {sky:'#1f0c10',low:'#4b2028',ground:'#1b0b0e',floor:'#120709',ink:'#f5ead6',stone:'#d9ccb5',stone2:'#b5a48a',stone3:'#8f7f68',red:'#c23a4d',red2:'#962a3a',sun:'#ffeecb',sea:'#2c4753',sea2:'#24394a',far:'#331820',room:'#ffcf80',lit:'#ffcf80',leaf:'#4c5e40',leaf2:'#647857',wood:'#5e3b28',gold:'#e8bd62'}];
  const F=(z,w=700)=>`${w} ${z}px "Libre Baskerville",Georgia,serif`,IDA={top:'#8c1c2b',leg:'#3d1016',skin:SKIN[3],hair:'#d8d4ea',cut:'bun',glasses:1},BK=6;
  const COV=['#8c1c2b','#2f5d73','#d8a441','#7f9468','#5b3a6e','#c9764a','#3d1016'];
  const E=place({id:'lib',name:'Bayview Community Library',who:'Bayview desk',font:F(20),pal,ink:['#8c1c2b','#f0a0ac'],say:{x:44,y:-196,top:-210},door:140,seed:13,from:-60,
    staff:{x:-30,y:-60,cap:'Ida, a librarian, writes in',who:'Ida',q:'What’s waiting at the front desk?',a:'The Quiet Orchard, held for Robin until Saturday.'},
    qa:[['Do you have The Hobbit?','Yes, 2 of our 4 copies are on the shelf. Shall I hold one?'],['Are you open on Sundays?','We are, from 10:00 am to 5:00 pm. Story time is at 11:00.'],['Can I print here?','Yes, 10 cents a page or 50 in color. You pay at the kiosk.']],
    headline:['Your front desk finds the book','while you read aloud.'],
    cast:[{top:'#2f5d73',leg:'#3d1016',hair:'#3b2320',skin:SKIN[2],cut:'bob',prop:'bag',bag:'#8c1c2b'},{top:'#d8a441',leg:'#4a4038',hair:'#8d8d94',skin:SKIN[0],cut:'hat',hat:'#8c1c2b'},{top:'#8c1c2b',leg:'#2f3a4c',hair:'#17131f',skin:SKIN[4],cut:'curl',prop:'case',case:'#d8a441'}],more:[{top:'#7f9468',leg:'#3d1016',hair:'#c46a3a',skin:SKIN[1],cut:'bun',prop:'bag',bag:'#2f5d73'},{top:'#f5ead6',leg:'#2f5d73',hair:'#d9a860',skin:SKIN[0],cut:'short',scarf:'#8c1c2b'}],
    ride:{k:'box',load:'#8c1c2b',bike:'#2f5d73',top:'#d8a441',leg:'#3d1016',hair:'#17131f',skin:SKIN[4],cut:'short'},
    trees:h=>h>345?[{k:'cyp',x:-424,h:150},{k:'cyp',x:258,h:156},{x:-300,s:1.35},{x:630,s:1.2}]:[{k:'cyp',x:-216,h:104},{k:'cyp',x:222,h:122}],
    wood:P=>({leaf:P.leaf,leaf2:P.leaf2,trunk:P.wood,cyp:.8})});
  let pull=0,ld=0,ship=0,beam=0,bk=0,lamp=0;const LI=[{x:-106,d:1,w:0,b:1},{x:204,d:-1,w:0,b:4}],
    BO=[{x:-172,o:-172,c:0,s:1},{x:340,o:340,c:2,s:1.05}].map((q,i)=>({...q,held:0,v:0,k:1,vk:0,i})),
    GU=[-34,60,474].map((x,i)=>({x,o:x,y:i<2?-173:-178,u:1,d:i%2?1:-1,h:0,i})),KD=[0,1,2,3].map(()=>({w:0})),RD={w:0},
    /* story time: where the reader sits, and the first child */RX=-272,KX=-322;
  E.settle=()=>{for(const q of GU)if(q.u<1){q.u=1;q.x=q.z}};
  E.answered=()=>{for(const q of BO)q.vk+=3};E.knock=()=>{bk=1};
  const seaY=-30;
  E.back=g=>{const P=E.P,N=E.dark,W=E.half+60,big=wideOn(E);
    /* the bay, with hills on the far side */
    g.fillStyle=css(P.far);g.beginPath();g.moveTo(-W,-40);for(let x=-W;x<=W;x+=60)g.quadraticCurveTo(x+30,-58-rnd(x,3)*34,x+60,-46);g.lineTo(W,0);g.lineTo(-W,0);g.closePath();g.fill();
    const S=g.createLinearGradient(0,-44,0,0);S.addColorStop(0,css(P.sea2));S.addColorStop(1,css(P.sea));g.fillStyle=S;g.fillRect(-W,-42,W*2,42);
    /* steps */
    g.fillStyle=css(P.ink,.12);dot(g,50,1,172,5);g.fill();for(let i=0;i<3;i++)box(g,-92-(2-i)*7,-15+i*5,284+(2-i)*14,5.4,.5,css(i%2?P.stone2:P.stone));
    /* the temple front: pediment, frieze with the name, back wall */
    box(g,-80,-136,260,122,0,css(P.stone2));poly(g,-94,-152,50,-188,194,-152);fill(g,css(P.stone));poly(g,-68,-155,50,-183,168,-155);fill(g,css(P.stone2));
    /* an open book in the pediment */
    pen(g,css(P.red),1.6);g.fillStyle=css(P.stone);g.beginPath();g.moveTo(50,-160);g.quadraticCurveTo(38,-168,24,-163);g.lineTo(24,-172);g.quadraticCurveTo(40,-176,50,-169);g.quadraticCurveTo(60,-176,76,-172);g.lineTo(76,-163);g.quadraticCurveTo(62,-168,50,-160);g.closePath();g.fill();g.stroke();line(g,50,-169,50,-160);
    box(g,-90,-153,280,19,1,css(P.stone));box(g,-94,-155,288,3.500,1,css(P.stone3));box(g,-90,-135,280,2.500,0,css(P.stone3));fitted(g,'BAYVIEW COMMUNITY LIBRARY',50,-143.5,262,13.5,z=>F(z),css(N?'#4b0f19':P.red));
    /* the reading room, seen between the columns */
    box(g,-72,-128,178,112,0,css(P.wood));g.fillStyle=css(P.room);g.fillRect(-68,-124,170,106);
    for(let r=0;r<4;r++){const y=-100+r*22;for(let x=-66,i=0;x<96;i++){const wd=4.5+rnd(i,r)*4,h=12+rnd(i+9,r)*6;if(rnd(i,r+7)>.08)box(g,x,y-h,wd,h,.6,COV[floor(rnd(i*3+r,5)*7)]);x+=wd+.7}box(g,-68,y,170,3,0,css(P.wood))}
    if(big){/* a lighthouse on its rock */
      dot(g,470,-22,46,16);fill(g,css(P.stone3));poly(g,452,-24,456,-132,484,-132,488,-24);fill(g,css(P.stone));g.save();poly(g,452,-24,456,-132,484,-132,488,-24);g.clip();g.fillStyle=css(P.red);g.fillRect(440,-112,60,20);g.fillRect(440,-72,60,20);g.restore();box(g,450,-137,40,6,1,css(P.ink));box(g,460,-158,20,22,1,css(P.lit));pen(g,css(P.ink),1.6);line(g,470,-158,470,-137);poly(g,454,-157,486,-157,470,-172);fill(g,css(P.red));box(g,465,-46,10,20,4,css(P.red2))}
    /* quay stones, with a rail */
    for(let x=-W;x<W;x+=34){if(x>-126&&x<212)continue;box(g,x,-5,32,7,1,css(P.stone2));box(g,x+13,-22,4,18,1,css(P.stone3))}pen(g,css(P.stone3),2);line(g,-W,-20,-124,-20);line(g,222,-20,W,-20);};
  E.far=(g,t,P,N,big)=>{for(const q of BO)if(big||!q.i)0};
  const boat=(g,q,t,P)=>{const C=[['#fffaf0','#8c1c2b'],['#d8a441','#fffaf0'],['#8c1c2b','#fffaf0']][q.c],y=seaY+sin(t*1.2+q.i*2)*1.4;g.save();g.translate(q.x,y);g.scale(q.s,q.s);g.rotate(sin(t*.9+q.i)*.04+clamp(q.v*.002,-.18,.18));const d=q.k;pen(g,css(P.wood),1.8);line(g,0,0,0,-38);g.beginPath();g.moveTo(1.5,-37);g.quadraticCurveTo(1.5+22*d,-22,1.5+18*d,-4);g.lineTo(1.5,-4);g.closePath();fill(g,C[0]);g.beginPath();g.moveTo(-1.500,-33);g.quadraticCurveTo(-1.5-9*d,-18,-1.5-14*d,-4);g.lineTo(-1.5,-4);g.closePath();fill(g,C[1]);poly(g,0,-38,8*sign(d||1),-41,0,-44);fill(g,C[1]);line(g,0,-38,0,-44);g.beginPath();g.moveTo(-20,-2);g.lineTo(20,-2);g.quadraticCurveTo(15,8,8,8);g.lineTo(-12,8);g.closePath();fill(g,css(P.wood));g.restore();pen(g,'rgba(255,255,255,.55)',1.2);for(const o of [-14,8])line(g,q.x+o,y+10,q.x+o+9,y+10)};
  E.tick=(dt,t,c,big)=>{if(pull>0)pull-=dt;beam+=dt*(lamp>0?1.6:.5);lamp=max(0,lamp-dt);bk=max(0,bk-dt);for(const q of LI)if(q.w>0)q.w-=dt;for(const q of KD)if(q.w>0)q.w-=dt;if(RD.w>0)RD.w-=dt;
    for(const q of BO){if(!q.held){const go=q.o+sin(t*.16+q.i*1.7)*(big?34:12),v=(go-q.x)*.7;q.v+=(v-q.v)*near(dt,2);q.x+=q.v*dt}const s=q.v<-1?-1:1;q.vk+=((s-q.k)*26-q.vk*5)*dt;q.k+=q.vk*dt}
    for(const q of GU){if(q.u<1){q.u=min(1,q.u+dt/2.6);const u=smooth(q.u);q.x=mix(q.a,q.z,u)+sin(u*PI*2)*24;q.h=sin(q.u*PI)*(q.i<2?22:80)}else q.h=0}};
  const gull=(g,q,t)=>{g.save();g.translate(q.x,(q.y===-173?-188+abs(q.x-50)*.25:q.y)-q.h);g.scale(q.d*.9,.9);const f=q.u<1,u=sin(t*11+q.i);if(!f){pen(g,'#e39a3b',1.3);line(g,0,-3,0,1);line(g,3,-3,3,1)}g.beginPath();g.moveTo(-15,-8);g.bezierCurveTo(-6,-13,6,-13,9,-9);g.bezierCurveTo(8,-2,-4,-2,-15,-8);g.closePath();fill(g,'#ffffff');pen(g,'rgba(61,16,22,.35)',.8);g.stroke();ball(g,9,-13,3.9,'#ffffff');dot(g,9,-13,3.9);g.stroke();poly(g,12.400,-13.6,18,-11.8,12.2,-11);fill(g,'#eda03c');ball(g,10,-13.8,.8,'#22161a');if(f){g.beginPath();g.moveTo(-3,-10);g.quadraticCurveTo(-8,-20-u*9,-20,-18-u*15);g.quadraticCurveTo(-9,-12-u*4,5,-9);g.closePath();fill(g,'#c4ccd6')}else{dot(g,-3,-8,8,3,.12);fill(g,'#c4ccd6');poly(g,-10,-8,-18,-7,-10,-5);fill(g,'#3c3f4c')}g.restore()};
  /* a stone lion: touched, it wakes, shakes its mane and stretches, then turns back to stone */
  const lion=(g,q,t,P)=>{const e=q.w>0?LW-q.w:0,a=q.w>0?smooth(e/.5)*smooth(q.w/.7):0,m=lerpc(col(P.stone),col('#e8a94f'),a),d=lerpc(col(P.stone3),col('#b5652c'),a),l=lerpc(col(P.stone2),col('#f3c777'),a),sh=a*sin(t*17)*(e>.6&&e<1.7?1:0)*2.6,up=a*smooth((e-1.700)/.4)*smooth((3.500-e)/.4),C=c=>css(c);
    g.save();g.translate(q.x,0);box(g,-19,-22,38,22,1.500,css(P.stone));box(g,-22,-25,44,5,1,css(P.stone2));box(g,-22,-3,44,4,1,css(P.stone3));g.translate(0,-25);g.scale(-q.d,1);
    pen(g,C(d),2.6);g.beginPath();g.moveTo(12,-3);g.bezierCurveTo(24,-4,24+sin(t*3)*3*a,-16,17+sin(t*3)*5*a,-22);g.stroke();dot(g,17+sin(t*3)*5*a,-24,3,4);fill(g,C(d));dot(g,7,-10,11,11);fill(g,C(m));g.beginPath();g.moveTo(-10,-1);g.lineTo(-9,-24);g.lineTo(4,-26);g.lineTo(9,-1);g.closePath();fill(g,C(m));box(g,-13,-4,10,5,2.5,C(l));box(g,1,-4,14,5,2.5,C(l));if(up>.02){pen(g,C(m),5);line(g,-8,-18,-17,-24-up*8+sin(t*8)*2.500);ball(g,-17,-25-up*8+sin(t*8)*2.5,3.4,C(l))}
    g.save();g.translate(-5+sh,-30);for(let i=0;i<11;i++){const z=i*TAU/11;ball(g,cos(z)*10,sin(z)*10.5,4.6,C(d))}ball(g,0,0,10.500,C(d));dot(g,-1,1,7.8,8.4);fill(g,C(m));ball(g,-7,-7,2.6,C(m));ball(g,5.500,-7,2.6,C(m));const bl=a<.5?.25:sin(t*3)>.96?.2:1;for(const z of [-4.2,2])dot(g,z,-1,1.1,1.6*bl),fill(g,a<.5?C(d):'#3d1016');dot(g,-1.200,4,3.8,2.8);fill(g,C(l));poly(g,-3,2,.6,2,-1.2,4);fill(g,a<.5?C(d):'#3d1016');const yw=a*smooth((e-.5)/.3)*smooth((1.500-e)/.3);if(yw>.05){dot(g,-1.200,6,2.6,3.6*yw);fill(g,'#8c1c2b')}g.restore();g.restore()},LW=4.6;
  E.live=(g,t,P,N,big)=>{const on=pull>0,e=on?BK-pull:0;
    /* the shine on the water, then the boats */
    for(const q of BO)if(big||!q.i)boat(g,q,t,P);
    if(big){const a=(N?.5:.3)*(lamp>0?1.5:1),s=cos(beam);g.save();g.translate(470,-147);g.scale(s,1);const G=g.createLinearGradient(0,0,230,0);G.addColorStop(0,`rgba(255,236,170,${a})`);G.addColorStop(1,'rgba(255,236,170,0)');g.fillStyle=G;poly(g,0,-4,230,-44,230,34,0,4);g.fill();g.restore();glow(g,470,-147,30,'#ffe9a8',.7)}
    /* in the reading room: a ladder on a rail, and Ida */
    g.save();g.beginPath();g.rect(-68,-124,170,106);g.clip();if(N)glow(g,16,-90,120,'#ffe9b0',.35);pen(g,css(P.gold),2.4);line(g,-68,-120,102,-120);
    const roll=on?smooth((e-.2)/1)*(1-smooth((e-2.3)/.9)):0,up=on?smooth((e-1)/.6)*(1-smooth((e-2)/.5)):0,rch=on?smooth((e-1.500)/.35):0,op=on?smooth((e-3.3)/.4)*smooth((BK-e)/.4):0,lx=mix(-44,54,roll),ly=-20-up*30;
    g.save();g.translate(lx,0);pen(g,'#6b4226',3);line(g,-9,-18,-4,-121);line(g,11,-18,8,-121);pen(g,'#6b4226',2);for(let i=0;i<8;i++)line(g,-8.5+i*.6,-28-i*12,10.6-i*.4,-28-i*12);for(const x of [-9,11])ball(g,x,-18,2.6,css(P.gold));g.restore();
    const has=on&&e>1.75,hx=mix(12,17,rch)-(op*17);worker(g,lx-1,ly,IDA,{s:.8,turn:op,L:op>.01?[-13,-28,mix(9,-9,op),mix(-26,-28,op)]:on?[4,-30,11,-26-sin(t*8)*up*2]:[2,-26,15,-22],R:op>.01?[13,-28,9,-28]:[13,-34,hx,mix(-26,-60,rch)+(e>1.8?smooth((e-1.8)/.3)*32:0)],front:1});
    if(on||1){const bx=has?mix(lx+14,lx-1,op):0;if(has){g.save();g.translate(bx,mix(ly-26,ly-26,op));if(op<.3){box(g,-4,-12,9,14,1,'#8c1c2b');box(g,-2.500,-9,6,2,0,css(P.gold))}else{/* it opens, and a small ship sails out of the pages */poly(g,0,2,-15*op,-3,-15*op,-13,0,-8);fill(g,'#fffaf0');poly(g,0,2,15*op,-3,15*op,-13,0,-8);fill(g,'#f3e6cb');pen(g,'#8c1c2b',1.4);line(g,-15*op,-2.4,0,2.800,15*op,-2.4)}g.restore()}}
    g.restore();if(op>.02){const s=op,x=lx-1+sin(t*1.8)*3,y=ly-52-op*9;g.save();g.translate(x,y);g.scale(s,s);glow(g,0,0,40,'#ffe9a8',.8);g.rotate(sin(t*2.4)*.1);pen(g,'#6b4226',1.5);line(g,0,2,0,-18);g.beginPath();g.moveTo(1,-18);g.quadraticCurveTo(14,-10,11,-1);g.lineTo(1,-1);g.fillStyle='#fffaf0';g.fill();g.beginPath();g.moveTo(-1,-15);g.quadraticCurveTo(-10,-8,-8,-1);g.lineTo(-1,-1);g.fillStyle='#8c1c2b';g.fill();g.beginPath();g.moveTo(-13,1);g.lineTo(13,1);g.quadraticCurveTo(9,8,0,8);g.quadraticCurveTo(-9,8,-13,1);fill(g,'#8a5a3a');for(let i=0;i<4;i++){const a=t*1.4+i*TAU/4;ball(g,cos(a)*21,sin(a)*15-4,1.500,css(P.gold))}g.restore()}
    /* reading lamps and a table */
    box(g,-68,-24,170,7,0,css(P.wood));for(const x of [-62,92]){pen(g,css(P.gold),1.6);line(g,x,-24,x,-34);g.beginPath();g.arc(x,-34,6,PI,0);fill(g,'#4c7a5c');if(N)glow(g,x,-30,14,'#fff0b0',.7)}
    /* door */
    const o=E.C.open;g.fillStyle=css(P.lit);g.fillRect(118,-104,46,90);if(o>.05)glow(g,140,-60,56,P.lit,.5*o);const dw=23*(1-o*.8);for(const s of [0,1]){const x=s?164-dw:118;box(g,x,-104,dw,90,0,css(P.red));pen(g,css(P.gold),1);if(dw>9){g.strokeRect(x+4,-98,dw-8,34);g.strokeRect(x+4,-58,dw-8,36)}ball(g,s?x+3:x+dw-3,-60,1.6,css(P.gold))}pen(g,css(P.stone3),2.4);g.strokeRect(118,-104,46,90);
    /* six columns */
    for(const x of [-78,-22,33.500,106,170]){if(x===33.5&&0)continue;const w=x===-22||x===33.5?7:12;box(g,x-w/2,-131,w,115,0,css(P.stone));g.fillStyle=css(P.stone3,.7);for(let i=1;i<(w>8?4:3);i++)g.fillRect(x-w/2+i*w/(w>8?4:3)-.5,-126,1,106);box(g,x-w/2-3,-135,w+6,5,1,css(P.stone));box(g,x-w/2-3,-18,w+6,5,1,css(P.stone))}
    for(const q of LI)lion(g,q,t,P);
    for(const q of GU)if(big||q.i<2)gull(g,q,t);
    if(big){/* story time under the tree */
      sitter(g,RX,{top:'#2f5d73',leg:'#3d1016',hair:'#17131f',skin:SKIN[4],cut:'bob'},-1,t,RD.w,0,[11,-42,17,-40]);box(g,RX-12,-22,24,22,4,css(P.wood));g.save();g.translate(RX-19,-44);g.rotate(sin(t*1.1)*.05);poly(g,0,3,-9,0,-9,-10,0,-7);fill(g,'#fffaf0');poly(g,0,3,9,0,9,-10,0,-7);fill(g,'#8c1c2b');g.restore();
      const K=[['#d8a441','#3b2320',1,'curl'],['#8c1c2b','#d9a860',0,'bob'],['#7f9468','#17131f',3,'bun'],['#f0b9a0','#c46a3a',2,'short']];K.forEach(([c,h,s,cut],i)=>{const q=KD[i];g.save();g.translate(KX-i*24,3+i%2*2);const v=q.w>0?look(q.w):0,up=sin(t*2.2+i*1.7)>.93&&!v?4:0;box(g,-12,-7,24,7,3.500,'#4a4038');box(g,-7,-27-up,14,22+up,6,c);head(g,{hair:h,skin:SKIN[s],cut},0,-34-up,6.6,7,v);if(v>.03){pen(g,tone(c,'#10122e',.15),4.6);line(g,6,-23,13,-30*v-6,14+sin(t*WV*2.4)*4*v,-22-20*v);ball(g,14+sin(t*WV*2.4)*4*v,-23-20*v,2.5,SKIN[s])}g.restore()})}};
  E.bit=(g,q,P)=>{g.rotate(q.t*2+q.i);poly(g,0,0,-7,-2,-7,-8,0,-5);fill(g,'#fffaf0');poly(g,0,0,7,-2,7,-8,0,-5);fill(g,css(P.red))};
  E.toy=()=>[BO[0].x,seaY-16];
  E.touch=(x,y,big)=>{for(const q of LI)if(abs(x-q.x)<24&&y<2&&y>-72)return{tap(){q.w=q.w>0?q.w:LW}};for(const q of GU)if((big||q.i<2)&&hypot(x-q.x,y-((q.y===-173?-188+abs(q.x-50)*.25:q.y)-q.h-8))<17)return{tap(){if(q.u>=1){q.u=0;q.a=q.x;const R=q.i<2?[-40,140]:[q.o-90,q.o+90];q.z=q.x>(R[0]+R[1])/2?R[0]+rnd(q.x,2)*50:R[1]-rnd(q.x,2)*50;q.d=sign(q.z-q.a)}}};
    for(const q of BO)if((big||!q.i)&&abs(x-q.x)<26&&y<-16&&y>-80)return{grab(){q.held=1},move(X){const L=E.half-20,z=big?clamp(X,-L,L):clamp(X,-208,-128);q.v=(z-q.x)*20;q.x=z},drop(){q.held=0;q.o=big?q.x:clamp(q.x,-196,-150)},tap(){q.vk+=q.k>0?-26:26}}};
  E.touch2=(x,y,big)=>{if(x>-72&&x<106&&y<-16&&y>-128)return{tap(){if(!(pull>0))pull=begin(BK)}};
    if(big){if(abs(x-470)<26&&y<-20&&y>-176)return{tap(){lamp=4}};for(let i=0;i<4;i++)if(abs(x-KX+i*24)<13&&y<6&&y>-44)return{tap(){waving(KD[i])}};if(abs(x-RX)<18&&y<2&&y>-84)return{tap(){waving(RD)}};}
    if(y<-134&&y>-190&&x>-94&&x<194)return{tap(){for(let i=0;i<7;i++)E.fx.add(x+(i-3)*7,y,(i-3)*13,-26-i%3*9,{life:2,sway:16,i})}}};
  E.moment=[10,-60];E.beats=[.8,1.7,2.6,4.4];
  E.about=/\blibrary\b|hobbit|\bnovel|author|\bcopy\b|\bcopies\b|borrow|\bprint(?:ing|er)? here|story ?time|librarian|\bread(?:ing)?\b|renew|\bcard\b|due (?:back|date)|sundays?\b.*open|open.*sundays?/;
  E.tell=(l,is,q)=>is(/hobbit/)?'Yes, 2 of our 4 copies are on the shelf. Shall I hold one for you?':is(/sunday|open|hours|close/)?'We’re open Sundays from 10:00 am to 5:00 pm.':is(/print|copy machine|scan/)?'Yes, 10 cents a page or 50 cents in color. You pay at the kiosk.':is(/story|kids|child/)?'Story time is on Sundays at 11:00 am, by the big tree. No sign-up needed.':is(/renew|due/)?'I can renew it for you. Shall I add two weeks?':is(/card|join|member/)?'Library cards are free for anyone who lives in town. Bring one letter with your address.':is(/hold|borrow|book|novel|read/)?'I can look that up and hold it at the front desk for three days.':null;
  return E;
}

/* 12. Kestrel Web Studio: a glass workshop shaped like a page, with a crane that builds one */
function dev(){
  const pal=[{sky:'#dfe8e2',low:'#f7fbf8',ground:'#bccfc3',floor:'#a9c0b2',ink:'#0f1714',bar:'#0f1714',glass:'#f3faf6',glass2:'#dceae2',g:'#1f9d5c',g2:'#3ddc84',sun:'#ffd98a',far:'#cfdcd4',far2:'#c0d1c7',room:'#ecf5ef',lit:'#d9ffe8',leaf:'#4a9a70',leaf2:'#74bb94',steel:'#7d8f86',card:'#ffffff',warn:'#ff8a4c'},
    {sky:'#070d0a',low:'#1a2e24',ground:'#070d0a',floor:'#030605',ink:'#dfe8e2',bar:'#1c2b24',glass:'#13211b',glass2:'#0e1914',g:'#3ddc84',g2:'#3ddc84',sun:'#eafff2',far:'#0f1b15',far2:'#14241c',room:'#1b3327',lit:'#aef5cb',leaf:'#1f5a3d',leaf2:'#2f7a54',steel:'#52675c',card:'#1d3127',warn:'#ff9b62'}];
  const F=(z,w=700)=>`${w} ${z}px "JetBrains Mono",ui-monospace,monospace`,KAI={top:'#1f9d5c',skin:SKIN[1],hair:'#17131f',cut:'short',glasses:1},BLD=6.2;
  const E=place({id:'dev',name:'Kestrel Web Studio',who:'Kestrel helper',font:F(20),pal,ink:['#1f9d5c','#3ddc84'],say:{x:40,y:-194,top:-208},door:142,seed:14,from:-60,
    staff:{x:-26,y:-60,cap:'Kai, a developer, writes in',who:'Kai',q:'Publish Lumen Yoga’s menu fix.',tool:'cf_pages_deploy',a:'Tested, and waits for your yes.',btn:'Approve',ok:'Live now, Kai. Lumen Yoga’s logo shows again on phones.'},
    qa:[['How much is a new website?','Five pages start at $2,400, and care is $90 a month.'],['Why is my site slow?','It opens in 1.4 seconds. One big photo could be half its size.'],['Does it work on phones?','The menu button covers your logo. Shall I ask Kai to fix it?']],
    headline:['Your front desk checks the site','while you build.'],
    cast:[{top:'#0f1714',leg:'#4a5a52',hair:'#c46a3a',skin:SKIN[0],cut:'curl',prop:'bag',bag:'#3ddc84'},{top:'#3ddc84',leg:'#0f1714',hair:'#17131f',skin:SKIN[4],cut:'bob',scarf:'#0f1714'},{top:'#ffffff',leg:'#1f9d5c',hair:'#6b3a20',skin:SKIN[2],cut:'hat',hat:'#0f1714',prop:'case',case:'#4a5a52'}],more:[{top:'#8fb7ff',leg:'#23302a',hair:'#17131f',skin:SKIN[3],cut:'bun',prop:'bag',bag:'#ffffff'},{top:'#ff8a4c',leg:'#0f1714',hair:'#d9a860',skin:SKIN[1],cut:'short'}],
    ride:{k:'box',load:'#3ddc84',bike:'#0f1714',top:'#ffffff',leg:'#4a5a52',hair:'#17131f',skin:SKIN[1],cut:'bun'},
    trees:h=>h>345?[{x:-560,s:1.25},{x:380,s:1.1}]:[{x:236,s:.95}],
    wood:P=>({leaf:P.leaf,leaf2:P.leaf2,trunk:P.steel})});
  let bld=0,fixd_=0,pal2=0,roc=0,scr=0;const CR={a:swing(24,1.2),x:-150,h:92,held:0,i:0},BOT={x:-196,to:-196,d:1,p:0,w:3,hop:0,v:0,say:0,wav:0},KS={k:0,t:0,x:-194,y:-172.4,sit:1,go:2.2},ST=[],
    TB=[{x:-400,s:1.3,v:1.3,o:1},{x:570,s:1.2,v:1.1,o:2}],DV=[{x:266,w:52,h:66,k:1,f:0,b:0}];
  const TH=[['#1f9d5c','#3ddc84','#c9f5dc'],['#3f6fe0','#8fb7ff','#dbe6ff'],['#d9622b','#ffb08a','#ffe3d3'],['#8a5bd1','#c7a6ff','#eadfff']];
  /* the kestrel sits on the crane's arm until the street moves, and comes back to it when it stops */
  const ARM=[-194,-172.4];E.settle=()=>{Object.assign(KS,{x:ARM[0],y:ARM[1],sit:1,go:2.2,k:0});roc=0;ST.length=0;BOT.to=BOT.x;BOT.hop=BOT.v=0;for(const q of DV)q.f=0};
  E.low=()=>{fixd_=0;Object.assign(KS,{x:ARM[0],y:ARM[1],sit:1,go:2.2,k:0})};E.approve=()=>{fixd_=1;for(let i=0;i<12;i++)E.fx.add(-104,-40,cos(i*.52)*54,sin(i*.52)*40-10,{k:'p',i,life:1.1})};
  E.answered=()=>{BOT.say=1.6;for(const q of TB)q.v+=1};E.knock=()=>{BOT.wav=WV};
  E.back=g=>{const P=E.P,N=E.dark,W=E.half+60,big=wideOn(E);
    /* a skyline of plain windows, and a dotted grid in the ground like a drawing board */
    for(let x=-W,i=0;x<W;i++){const wd=54+rnd(i,2)*40,h=54+rnd(i,5)*(big?74:46);if((x+wd<-100||x>196)&&(!big||rnd(i,9)>.42)){box(g,x,-h,wd-9,h+6,5,css(i%2?P.far:P.far2));g.fillStyle=css(P.glass,N?.16:.6);g.fillRect(x+5,-h+5,wd-19,2.4);for(let k=0;k<3;k++){ball(g,x+8+k*5,-h+13,1.3,css(P.glass,N?.3:.9))}for(let r=0;r<4;r++)if(-h+24+r*11<-8)box(g,x+7,-h+20+r*11,(wd-24)*(.4+rnd(i,r)*.6),4,2,css(P.glass,N?.1:.5))}x+=wd}
    /* the studio: a page as a building, with its bar across the top */
    g.fillStyle=css(P.ink,.14);dot(g,50,1,150,5);g.fill();box(g,-90,-184,282,184,9,css(P.bar));box(g,-85,-156,272,156,3,css(P.glass));
    for(const [i,c] of [[0,'#ff6b5e'],[1,'#ffc24a'],[2,'#3ddc84']])ball(g,-75+i*12,-170,3.8,c);box(g,-32,-178.500,212,17,8.5,css(P.glass2));fitted(g,'Kestrel Web Studio',-20,-169.8,170,11.5,z=>F(z),css(P.ink),'left');pen(g,css(P.g),1.8);dot(g,166,-171,3.6);g.stroke();line(g,168.6,-168.4,171.500,-165.5);
    /* the glass grid */
    box(g,-85,-128,272,3,0,css(P.steel,.5));
    /* the page's own headline: a mark and lines, over the workshop */
    box(g,-76,-149,14,14,4,css(P.g));poly(g,-72,-138,-66,-146,-65,-139);fill(g,css(P.glass));for(const [x,wd] of [[-54,26],[26,18],[50,18],[74,18]])box(g,x,-144.500,wd,5,2.5,css(P.steel,.45));box(g,142,-149,36,14,7,css(P.g2));box(g,149,-144,22,4,2,css('#0f1714',.8));
    /* the workshop */
    box(g,-76,-120,182,98,3,css(P.steel));g.fillStyle=css(P.room);g.fillRect(-72,-116,174,90);
    pen(g,css(P.steel,.2),1);for(let x=-72;x<102;x+=14.500)line(g,x,-116,x,-26);for(let y=-116;y<-26;y+=15)line(g,-72,y,102,y);
    for(let x=-W;x<W;x+=16)for(const y of [-1])box(g,x,y,2.4,2.4,1.2,css(P.steel,.6));
    /* the crane's mast */
    if(big)for(const q of TB){poly(g,q.x-3.5*q.s,0,q.x-1.5*q.s,-104*q.s,q.x+1.5*q.s,-104*q.s,q.x+3.5*q.s,0);fill(g,css(P.card))}};
  const page=(g,x,y,w,h,k,t,b)=>{const c=TH[k%4];g.save();pill(g,x,y,w,h,3);g.clip();g.fillStyle='#ffffff';g.fillRect(x,y,w,h);g.fillStyle=c[2];g.fillRect(x,y,w,h*.42);ball(g,x+w*.5,y+h*.24,min(w,h)*.13,c[0]);for(let i=0;i<3;i++)box(g,x+w*.14,y+h*(.52+i*.1),w*[.72,.6,.44][i],h*.05,1,i?'#c6d2cb':'#3a4a42');box(g,x+w*.14,y+h*.85,w*.36,h*.09,3,c[1]);g.restore()};
  E.tick=(dt,t,c,big)=>{if(bld>0){const a=bld;bld-=dt;if(a>1.7&&bld<=1.7&&big===big){roc=.001}}if(roc>0){roc+=dt;if(roc<1.5&&floor(roc*24)!==floor((roc-dt)*24))ST.push({x:RX(big),y:-RY(roc)+3,t:0});if(roc>4)roc=0}for(let i=ST.length-1;i>=0;i--)if((ST[i].t+=dt)>1.1)ST.splice(i,1);
    scr+=dt;if(!CR.held){CR.h+=(92+sin(t*.5)*12-CR.h)*near(dt,.8);CR.x+=(-150+sin(t*.23)*22-CR.x)*near(dt,.8)}CR.a.step(dt);
    const d=BOT.to-BOT.x;BOT.say=max(0,BOT.say-dt);if(BOT.wav>0)BOT.wav-=dt;BOT.v-=420*dt;BOT.hop+=BOT.v*dt;if(BOT.hop<0){BOT.hop=0;BOT.v=0}if(BOT.wav>0)0;else if(abs(d)>1){BOT.d=sign(d);BOT.x+=BOT.d*min(abs(d),dt*34);BOT.p+=dt*8}else if((BOT.w-=dt)<0){BOT.w=3+rnd(t,2)*4;const L=big?[-196,-120,-250,214,400]:[-196,-126,-168];BOT.to=L[floor(rnd(t,3)*L.length)];if(big&&abs(BOT.to-BOT.x)>300)BOT.to=BOT.x+(BOT.x<0?-50:50)}
    /* the kestrel hangs in the wind, slides off, and comes back */
    KS.t+=dt;KS.k=max(0,KS.k-dt*.45);if(STILL.a>.5){if(E.here&&(KS.go-=dt)<0)KS.sit=0}else KS.sit=KS.k>0?0:1;const a=KS.k>0?sin(KS.k*PI):0,kx=KS.sit?ARM[0]:(big?-226:-176)+sin(t*.31)*(big?70:16)+a*(big?130:36),ky=KS.sit?ARM[1]:(big?-194:-196)+sin(t*.7)*5+a*(big?90:84);KS.d=kx-KS.x;KS.x+=(kx-KS.x)*near(dt,3);KS.y+=(ky-KS.y)*near(dt,3);
    for(const q of TB){q.v+=(1-q.v)*near(dt,.5);q.o+=q.v*dt*1.5}for(const q of DV){q.f=max(0,q.f-dt*2.4);q.b=max(0,q.b-dt)}};
  const RX=big=>big?446:210,RY=v=>v<.5?0:(v-.5)**2*90;
  const robot=(g,q,t,P)=>{const mv=abs(q.to-q.x)>1&&!(q.wav>0),s=mv?sin(q.p):0,v=q.wav>0?look(q.wav):0;g.save();g.translate(q.x,3-q.hop);g.fillStyle='rgba(15,23,20,.14)';dot(g,0,q.hop,14,2.8);g.fill();g.scale(q.d,1);pen(g,css(P.steel),3.4);line(g,-5,-10,-5+s*4,-1.500);line(g,5,-10,5-s*4,-1.5);box(g,-9+s*4,-3,9,4,2,'#0f1714');box(g,1-s*4,-3,9,4,2,'#0f1714');pen(g,css(P.steel),3);line(g,-10,-22,-15,-14-s*2);const u=sin(t*WV*2.4)*4;if(v>.03)line(g,10,-23,17,mix(-15,-34,v),17+u*v,mix(-13,-42,v));else line(g,10,-22,15,-14+s*2);box(g,-11,-28,22,19,6,'#ffffff');pen(g,css(P.ink,.35),1);pill(g,-11,-28,22,19,6);g.stroke();const pc=css(P.g2);box(g,-5,-23,10,6,2,pc);box(g,-14,-49,28,20,8,'#ffffff');pill(g,-14,-49,28,20,8);g.stroke();box(g,-11,-46,22,13,5,'#0f1714');const bl=sin(t*1.3)>.97?.2:1,ex=mix(3,0,v);g.fillStyle=pc;if(q.say>0||v>.3){pen(g,pc,1.8);for(const e of [-4.500,4.5]){g.beginPath();g.arc(ex+e,-38.500,2.3,PI,0);g.stroke()}}else for(const e of [-4.500,4.5]){dot(g,ex+e,-39.500,1.9,2.6*bl);g.fill()}pen(g,css(P.steel),1.6);line(g,0,-49,0,-54);ball(g,0,-55.500,2.4,q.say>0||sin(t*3)>0?pc:css(P.steel));g.restore();if(q.say>0){g.save();g.globalAlpha*=clamp(q.say*2);heart(g,css(P.g2),0);g.restore()}};
  const perched=(g,q)=>{const b='#c4713d',w='#a5562a',gr='#7f93a3',dk='#2a2320';g.save();g.translate(q.x,q.y);g.scale(1.15,1.15);poly(g,-5,-6,-13,9,-8,11,-1,-3);fill(g,gr);poly(g,-11.800,6.6,-13,9,-8,11,-7,8.4);fill(g,dk);pen(g,'#f0b640',1.6);line(g,0,-3,0,.5);line(g,3,-3,3,.5);dot(g,0,-10.500,5.4,9,.3);fill(g,b);dot(g,2.4,-9.500,3.4,7,.3);fill(g,'#f1d8b2');g.beginPath();g.moveTo(1,-17);g.bezierCurveTo(-6,-17,-8,-6,-10,3);g.bezierCurveTo(-3,0,1,-6,1,-17);g.closePath();fill(g,w);for(let i=0;i<4;i++)ball(g,-1.500-i*1.700,-12+i*3.4,.9,dk);ball(g,4,-20,4.7,gr);dot(g,5.4,-18,2.9,2.2);fill(g,'#f1e6d2');ball(g,5.6,-20.800,1.1,dk);poly(g,8,-20.600,12,-18.800,8.4,-17.500);fill(g,'#f0b640');g.restore()};
  const kestrel=(g,q,t)=>{if(q.sit&&hypot(q.x-ARM[0],q.y-ARM[1])<2.5)return perched(g,q);const hv=KS.k>.05?.35:1,u=sin(t*21)*hv,d=q.d>1.5?1:q.d<-1.5?-1:q.ld||1;q.ld=d;g.save();g.translate(q.x,q.y);g.scale(d,1);const b='#c4713d',w='#a5562a',gr='#7f93a3',dk='#2a2320';/* tail */g.save();g.translate(-9,3);g.rotate(.5);poly(g,-2,-3,-22,-7,-23,5,-2,4);fill(g,gr);poly(g,-19,-6.4,-22,-7,-23,5,-20,4.600);fill(g,dk);g.restore();g.beginPath();g.moveTo(-2,-4);g.bezierCurveTo(-14,-14-u*12,-24,-18-u*17,-33,-9-u*22);g.bezierCurveTo(-22,-7-u*8,-12,1,-2,4);g.closePath();fill(g,w);dot(g,0,1,11.500,5.8,.38);fill(g,b);dot(g,3,4,7,3.8,.5);fill(g,'#f1d8b2');g.beginPath();g.moveTo(3,-4);g.bezierCurveTo(-4,-17-u*13,-2,-26-u*20,-9,-31-u*22);g.bezierCurveTo(6,-20-u*13,12,-10,8,0);g.closePath();fill(g,b);g.fillStyle=dk;for(let i=0;i<4;i++){dot(g,2+i*1.2-i*1.500,-7-i*(3.6+u*2),1.1);g.fill()}ball(g,10,-6,5,gr);dot(g,11,-3.6,3.2,2.4);fill(g,'#f1e6d2');line(g,0,0,0,0);ball(g,11.500,-7,1.2,dk);poly(g,14,-6.6,18.500,-4.6,14.6,-3.4);fill(g,'#f0b640');poly(g,17,-5.6,18.5,-4.6,17.4,-2.8);fill(g,dk);g.restore()};
  E.live=(g,t,P,N,big)=>{const k=css(P.ink),on=bld>0,e=on?BLD-bld:0;
    if(big)for(const q of TB){g.save();g.translate(q.x,-104*q.s);g.scale(q.s,q.s);g.rotate(q.o);for(let i=0;i<3;i++){g.rotate(TAU/3);g.beginPath();g.moveTo(-2.4,0);g.quadraticCurveTo(-5,-18,0,-52);g.quadraticCurveTo(3,-18,2.4,0);g.closePath();fill(g,css(P.card));pen(g,css(P.steel,.5),.8);g.stroke()}ball(g,0,0,4,css(P.g));g.restore()}
    /* the workshop: Kai, a desk, and a page that puts itself together on the wall */
    const ty=on?smooth(e/.3)*(1-smooth((e-3.8)/.4)):0,ok=on?smooth((e-4.3)/.4)*smooth((BLD-e)/.4):0,th=TH[pal2%4];
    g.save();g.beginPath();g.rect(-72,-116,174,90);g.clip();glow(g,46,-74,80,P.g2,N?.22:.1);
    box(g,12,-110,82,66,4,'#0f1714');g.save();g.beginPath();g.rect(15,-107,76,60);g.clip();g.fillStyle='#ffffff';g.fillRect(15,-107,76,60);
    const drop=(i,f)=>{const u=on?clamp((e-.6-i*.62)/.42):1;if(u<=0)return;const b=u<1?1-(1-u)**2*1:1,o=(1-b)*-70;g.save();g.translate(0,o);f(u);g.restore()};
    drop(0,()=>{box(g,15,-107,76,9,0,th[0]);ball(g,21,-102.500,2.2,'#fff');for(let i=0;i<3;i++)box(g,62+i*9,-103.5,6,2,1,'rgba(255,255,255,.8)')});
    drop(1,()=>{box(g,15,-98,76,24,0,th[2]);ball(g,78,-88,6,th[1]);poly(g,48,-74,62,-90,76,-74);fill(g,th[1]);poly(g,62,-74,74,-85,88,-74);fill(g,th[0])});
    drop(2,()=>{box(g,20,-92,24,4,2,'#26332c');box(g,20,-85,18,3,1.5,'#8fa096')});
    for(let i=0;i<3;i++)drop(3+i*.45,()=>{box(g,19+i*24,-71,20,15,2,i===1?th[1]:'#e8efea');box(g,19+i*24,-53.500,14,2.4,1,'#8fa096')});
    drop(4.6,u=>{box(g,20,-81,16,6,3,th[0])});g.restore();
    /* code runs up a second screen while the keys go */
    box(g,-68,-108,40,30,3,'#0f1714');g.save();g.beginPath();g.rect(-66,-106,36,26);g.clip();for(let i=0;i<7;i++){const y=-104+((i*5-(on?e*26*ty:scr*3))%35+35)%35;const r=floor(i+0);box(g,-64+rnd(r,2)*6,y,8+rnd(r,3)*18,2,1,['#3ddc84','#8fb7ff','#ffc24a','#dfe8e2'][r%4])}g.restore();
    const kt=ty>0?sin(t*26):sin(t*3)*.3;worker(g,-26,-30,KAI,{s:.92,turn:ok,L:[mix(-4,-14,ok),mix(-22,-34,ok),mix(17,-15,ok),mix(-13+kt*1.6,-54,ok)],R:[mix(14,15,ok),mix(-26,-36,ok),mix(23,17,ok),mix(-13-kt*1.6,-56,ok)],front:1});
    box(g,-72,-32,174,8,0,css(P.g));box(g,-18,-36,30,4,1.500,'#0f1714');box(g,60,-41,8,9,2,'#ff8a4c');pen(g,'#ff8a4c',1.4);dot(g,69,-37,2.6);g.stroke();for(let i=0;i<2;i++){const u=(t*.5+i*.5)%1;pen(g,css(P.steel,(1-u)*.6),1.2);g.beginPath();g.moveTo(63+i*3,-43-u*8);g.quadraticCurveTo(66+i*3,-46-u*8,63+i*3,-49-u*8);g.stroke()}g.restore();
    if(!N){g.fillStyle='rgba(255,255,255,.28)';poly(g,-66,-116,-50,-116,-72,-66,-72,-100);g.fill()}
    /* a sliding glass door */
    const o=E.C.open;g.fillStyle=css(P.lit);g.fillRect(116,-104,54,104);if(o>.05)glow(g,142,-50,60,P.lit,.5*o);const dk=54*(1-o*.84);box(g,116,-104,dk,104,0,css(P.glass2));g.fillStyle=css(P.g,.16);g.fillRect(116,-104,dk,104);if(dk>18){box(g,116+dk*.18,-88,dk*.5,5,2.5,css(P.g));box(g,116+dk*.18,-78,dk*.34,4,2,css(P.steel,.6))}box(g,116+dk-7,-60,3,20,1.5,css(P.ink));pen(g,css(P.bar),3);g.strokeRect(116,-104,54,104);
    /* a phone taller than the door sill, with a menu button in the wrong place until Kai says yes */
    {const m=E.mv=(E.mv||0)+(fixd_-(E.mv||0))*.12;g.save();g.translate(-108,0);box(g,-15,-62,30,62,6,'#0f1714');box(g,-12.500,-57,25,50,2,'#ffffff');box(g,-12.5,-57,25,13,0,'#eadfff');ball(g,-5,-50.500,4,'#8a5bd1');pen(g,'#fff',1);g.beginPath();g.arc(-5,-49,2.4,PI,0);g.stroke();const mx=mix(-5,7,m);box(g,mx-4.500,-55,9,9,2.5,m>.5?'#3ddc84':css(P.warn));pen(g,'#0f1714',1.3);for(let i=0;i<3;i++)line(g,mx-2.4,-53+i*2.4,mx+2.4,-53+i*2.4);poly(g,-9,-20,0,-36,9,-20);fill(g,'#c7a6ff');box(g,-9,-17,18,3,1.5,'#3a4a42');box(g,-9,-12,12,2.4,1.2,'#b7c4bc');ball(g,0,-3.500,1.4,'#7d8f86');if(m<.5){const u=(t*.8)%1;pen(g,css(P.warn,1-u),1.600);dot(g,mx,-50.500,6+u*8);g.stroke()}g.restore()}
    /* the crane, holding a piece of a page */
    {const mx=big?-214:-216,ty2=-166;pen(g,css(P.g),2.2);line(g,mx-5,0,mx-5,ty2);line(g,mx+5,0,mx+5,ty2);for(let i=0;i<9;i++)line(g,mx-5,-i*18,mx+5,-i*18-18);line(g,mx-16,ty2,-112,ty2);line(g,mx-16,ty2-9,-112,ty2);for(let i=0;i<6;i++)line(g,mx+i*17,ty2-8+i*1.2,mx+9+i*17,ty2);box(g,mx-22,ty2-4,13,13,2,css(P.steel));box(g,mx-7,ty2+2,14,14,3,css(P.g));box(g,mx-4,ty2+5,8,7,1,css(P.lit));
      g.save();g.translate(CR.x,ty2);box(g,-6,-2,12,5,2,css(P.ink));g.rotate(CR.a.x*.4);pen(g,css(P.ink,.7),1.3);line(g,0,2,0,CR.h-26);line(g,0,CR.h-26,-16,CR.h-14);line(g,0,CR.h-26,16,CR.h-14);g.translate(0,CR.h);const c=TH[pal2%4],i=CR.i;box(g,-21,-14,42,28,4,css(P.card));pen(g,css(P.ink,.35),1);pill(g,-21,-14,42,28,4);g.stroke();if(i===0){box(g,-17,-10,34,14,2,c[2]);poly(g,-10,4,0,-7,10,4);fill(g,c[0]);ball(g,11,-5,2.4,c[1]);box(g,-17,7,22,3,1.5,css(P.steel))}else if(i===1){box(g,-16,-9,32,4,2,css(P.ink));for(let j=0;j<2;j++)box(g,-16,-2+j*5,[28,20][j],2.6,1.3,css(P.steel));box(g,-16,7.500,14,4,2,c[0])}else{box(g,-15,-7,30,14,7,c[0]);say(g,'Book',0,.6,F(8.500),'#ffffff')}g.restore()}
    robot(g,BOT,t,P);
    for(const q of ST){g.save();g.globalAlpha*=(1-q.t/1.1)*.7;ball(g,q.x+sin(q.y)*3,q.y+q.t*16,4+q.t*9,css(P.card));g.restore()}
    /* a small rocket goes up when the page is done */
    {const rx=RX(big);if(big||roc>0){const v=roc>0?roc:0,y=-RY(v),sh=v>0&&v<.5?sin(t*60)*1:0;if(roc<3.200||big){g.save();const back=roc>3?smooth((roc-3)/1):1;g.globalAlpha*=roc>3?back:big?1:smooth(v/.3);g.translate(rx+sh,(roc>3?0:y)-4);g.scale(1.1,1.1);if(v>0&&roc<3){const f=12+sin(t*50)*4;poly(g,-5,0,0,f,5,0);fill(g,'#ffb04a');poly(g,-2.6,0,0,f*.6,2.6,0);fill(g,'#fff2b0')}poly(g,-8,-12,-15,0,-7,-2);fill(g,css(P.g));poly(g,8,-12,15,0,7,-2);fill(g,css(P.g));g.beginPath();g.moveTo(0,-46);g.bezierCurveTo(12,-34,11,-14,7,0);g.lineTo(-7,0);g.bezierCurveTo(-11,-14,-12,-34,0,-46);g.closePath();fill(g,'#ffffff');pen(g,css('#0f1714',.4),1);g.stroke();g.beginPath();g.moveTo(0,-46);g.bezierCurveTo(5,-41,7.500,-36,8.6,-32);g.lineTo(-8.6,-32);g.bezierCurveTo(-7.5,-36,-5,-41,0,-46);g.closePath();fill(g,css(P.g));ball(g,0,-22,4.2,'#0f1714');ball(g,0,-22,2.8,'#8fd8ff');g.restore()}}}
    if(big){/* a screen on a stand */
      for(const q of DV){const s=q.f>0?abs(cos(q.f*PI)):1;pen(g,css(P.steel),4);line(g,q.x,0,q.x,-28);box(g,q.x-13,-2,26,4,2,css(P.steel));g.save();g.translate(q.x,-26-q.h/2);g.scale(max(.05,s),1);box(g,-q.w/2-4,-q.h/2-4,q.w+8,q.h+8,6,'#0f1714');page(g,-q.w/2,-q.h/2,q.w,q.h,q.k,t);g.restore()}}};
  E.top=(g,t)=>{kestrel(g,KS,t)};
  E.bit=(g,q,P)=>{const c=['#3ddc84','#8fb7ff','#ffc24a','#c7a6ff'][q.i%4];box(g,-3.500,-2.5,7,5,1.5,c)};
  E.toy=()=>[CR.x,-166+CR.h];
  E.touch=(x,y,big)=>{if(abs(x-CR.x)<24&&abs(y+166-CR.h)<20)return{grab(){CR.held=1},move(X,Y){CR.a.v+=(CR.x-X)*.02;CR.x=clamp(X,-196,-116);CR.h=clamp(Y+166,34,146)},drop(){CR.held=0},tap(){CR.i=(CR.i+1)%3;CR.a.v+=2.2}};
    if(abs(x-BOT.x)<17&&y<4-BOT.hop&&y>-62-BOT.hop)return{tap(){BOT.wav=BOT.wav>0?BOT.wav:WV;BOT.v=130;BOT.say=1.8}};if(hypot(x-KS.x,y-KS.y)<24)return{tap(){KS.k=1;KS.sit=KS.go=0}}};
  E.touch2=(x,y,big)=>{if(abs(x+108)<16&&y<0&&y>-64)return{tap(){fixd_=fixd_?0:1;for(let i=0;i<8;i++)E.fx.add(-104,-48,cos(i*.78)*44,sin(i*.78)*32,{k:'p',i,life:1})}};
    if(x>-78&&x<108&&y<-20&&y>-122)return{tap(){if(!(bld>0)){pal2++;bld=begin(BLD)}}};
    if(big){for(const q of DV)if(abs(x-q.x)<q.w/2+5&&y<-18&&y>-34-q.h)return{tap(){if(!(q.f>0)){q.f=1;setTimeout(()=>q.k++,calm.matches?0:200)}}};for(const q of TB)if(hypot(x-q.x,y+104*q.s)<50*q.s||abs(x-q.x)<7&&y<0&&y>-104*q.s)return{tap(){q.v+=5}};if(abs(x-446)<17&&y<2&&y>-58)return{tap(){if(!roc)roc=.001}};}
    if(y<-124&&y>-188&&x>-90&&x<192)return{tap(){pal2++;for(let i=0;i<12;i++)E.fx.add(x+(rnd(i,1)-.5)*30,y,(rnd(i,2)-.5)*120,-30-rnd(i,3)*50,{k:'p',g:140,life:1.4,i})}}};
  E.moment=[0,-40];E.beats=[1,2.4,3.9,5.2];
  E.about=/web ?site|web page|\bpages?\b|homepage|\bsite\b|\bslow\b|\bdomain|hosting|\bbugs?\b|broken|\bseo\b|on (?:my )?phones?\b|mobile|\bapp\b|landing|kai\b/;
  E.tell=(l,is,q)=>is(/slow|speed|fast|load/)?'It opens in 1.4 seconds on a phone. One big photo could be half its size.':is(/phone|mobile/)?'Your menu button covers the logo on phones. Shall I ask Kai to fix that?':is(/broken|bug|down|not work|error/)?'I’ll check it now and show Kai what I find. Nothing changes without a yes.':is(/how long|when|soon/)?'Most five-page sites take about three weeks, with a first look in week one.':is(/cost|price|much|new|build|make|website|page/)?'Five pages start at $2,400, and care plans are $90 a month.':null;
  return E;
}


return [tutor(),shop(),salon(),trail(),lofts(),print_(),books(),library(),dev()];
});
