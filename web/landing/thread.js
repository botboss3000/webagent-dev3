/* The silk thread further down the landing page: a strip above four of the sections, where one
 * unbroken line draws a key, a plug, a price tag and a speech bubble as you scroll. Touch it and
 * its strands part. Decoration only: it pauses off screen and holds still for reduced motion. */
{
const $=(s,r=document)=>r.querySelector(s);
const {calm,res,skip}=window.WebAgentMotion, night=matchMedia('(prefers-color-scheme: dark)');
const {PI,sin,cos,abs,hypot,round,min,max,floor}=Math, TAU=PI*2;
const clamp=(v,a=0,b=1)=>max(a,min(b,v)), mix=(a,b,t)=>a+(b-a)*t, smooth=t=>{t=clamp(t);return t*t*(3-2*t)};
const rgb=h=>[1,3,5].map(i=>parseInt(h.slice(i,i+2),16));
const blend2=(p,q,t)=>p.map((v,i)=>round(mix(v,q[i],t))), blend=(a,b,t)=>blend2(rgb(a),rgb(b),t);
const css=(c,a=1)=>`rgba(${c.join(',')},${a})`;

/* ---------- drawings, each made with one unbroken line ---------- */
/* On a 100 by 100 sheet with the ground at 90. The line comes in along the ground from the
 * right and leaves along it to the left. M and L are straight, C is a curve, S a smooth run
 * through a list of points. */
const DRAW={
  bubble:'M100 90 C86 90 90 45 78 45 C71 45 70 36 65 36 C57 36 57 56 63 56 C69 56 68 36 58 36 C49 36 49 56 55 56 C61 56 60 36 50 36 C41 36 41 56 47 56 C53 56 50 40 40 42 C28 45 40 64 25 69 C13 63 8 53 8 42 C8 21 26 8 50 8 C75 8 92 22 92 43 C92 64 74 78 50 78 C45 78 41 77.500 37 76.500 C31 83 23 88 12 90 L0 90',
  glasses:'G',
  clef:'M100 90 C84 90 84 62 66 61 C60 60.500 56 61 53 62 C46 61 45 51 53 49 C63 47 69 56 66 64 C62 76 44 77 38 66 C31 53 40 41 50 32 C58 25 61 17 58 9 C56 3 51 3 48 9 C45 17 47 30 49 42 L55 80 C57 91 52 97 46 96 C40 95 39 87 45 86 C49 86 50 91 46 92 C38 94 26 90 0 90',
  parcel:'M100 90 L82 90 L82 46 L50 46 L50 90 L50 46 C54 34 66 18 78 23 C88 28 72 42 50 46 C28 42 12 28 22 23 C34 18 46 34 50 46 L18 46 L18 90 L0 90',
  cat:'M100 90 L84 90 C97 88 98 72 88 70 C80 69 79 78 86 79 C91 80 88 90 74 90 L56 90 C46 88 46 72 58 67 C64 65 70 68 72 74 C73 62 66 54 60 47 C56 42 56 38 58 33 C60 27 59 18 57 11 L48 19 C45 18 41 18 38 19 L29 11 C27 19 27 27 30 33 C32 39 37 42 42 42 C36 52 36 66 37 82 C36 88 31 86 29 90 L0 90',
  bulb:'M100 90 L57 90 C60 90 60 85 57 85 L44 85 C41 85 41 80 44 80 L56 80 C59 80 59 75 56 75 L49 75 C45 75 46 62 43 48 C41 37 49 37 48 46 C48 52 44 52 46 44 C48 36 54 36 54 46 C54 52 50 52 52 44 C54 36 60 38 57 48 C55 58 56 68 58 73 C59 62 75 56 75 36 C75 20 64 9 50 9 C36 9 25 20 25 36 C25 56 41 62 41 74 C38 78 41 84 36 90 L0 90',
  hair:'M100 90 C88 88 80 82 84 72 C88 62 78 58 80 46 C83 32 76 16 60 10 C48 6 38 10 34 18 C44 14 56 18 62 28 C68 40 60 48 66 58 C72 68 62 74 68 84 C58 80 54 72 57 63 C60 52 50 50 50 38 C49 30 42 24 34 18 C31 24 31 29 32 33 C32 35 30 36 29.500 38 C33 35.500 38 36 40 39 C36 40.500 32 40 29.500 38 C27 43 24 46 22.500 49 C22 51 24 51.500 26 52 C24 54 23 55 24 57 C26 57.500 28 57.500 29 57.500 C27 58 25 59 25 61 C26 63 27 63 26.500 66 C26 71 32 72 40 70 C43 76 43 84 38 90 L0 90',
  lock:'M100 90 L74 90 C78 90 78 88 78 84 L78 54 C78 49 76 48 72 48 L66 48 L66 30 C66 8 34 8 34 30 L34 48 L66 48 L50 48 C50 56 50 58 50 60 C43 60 43 70 50 70 C57 70 57 60 50 60 L50 48 L28 48 C24 48 22 49 22 54 L22 84 C22 88 22 90 26 90 L74 90 L0 90'
};
Object.assign(DRAW,{
  pen:'M100 90 C94 90 82 86 64 73 L91 27 C94 16 81 8 74 17 L47 63 L64 73 L45 89 L47 63 L45 89 C39 96 38 73 33 74 C27 76 33 93 27 91 C22 88 25 76 20 78 C15 80 18 92 11 90 L0 90',
  check:'M100 90 L52 90 C28 90 9 72 9 49 C9 26 28 8 51 8 C70 8 84 20 88 34 L48 67 L30 48 L48 67 L88 34 C93 62 78 88 50 90 L0 90',
  key:'M100 90 L57 90 L57 84 L67 84 L67 76 L57 76 L57 70 L65 70 L65 62 L57 62 L57 50 C72 48 80 38 78 26 C76 14 64 7 50 7 C36 7 24 14 22 26 C20 38 30 48 44 50 L50 50 L50 34 C43 34 43 22 50 22 C57 22 57 34 50 34 L50 50 L44 50 L44 84 L38 90 L0 90',
  plug:'M100 90 C78 90 84 70 68 72 C56 74 52 82 50 66 C38 66 29 56 29 40 L38 40 L38 17 C38 13 44 13 44 17 L44 40 L56 40 L56 17 C56 13 62 13 62 17 L62 40 L71 40 C71 56 62 66 50 66 C47 84 32 90 16 90 L0 90',
  tag:'M100 90 L73 90 L73 44 L50 23 C54 8 72 0 78 10 C84 24 60 24 50 39 C42 39 42 50 50 50 C58 50 58 39 50 39 L50 23 L27 44 L27 90 L73 90 L0 90'
});
/* two glasses leaning in for a toast */
DRAW.glasses=(()=>{
  const glass=(x,a)=>{const c=Math.cos(a),s=Math.sin(a),p=(u,v)=>`${(x+u*c-v*s).toFixed(1)} ${(90+u*s+v*c).toFixed(1)}`,q=(...n)=>{let o='';for(let i=0;i<n.length;i+=2)o+=p(n[i],n[i+1])+' ';return o};
    return ` L${x+10} 90 C${q(4,-1,1,-3,1,-8)} L${p(1,-34)} C${q(-14,-36,-17,-54,-12,-74)} C${q(-8,-70,8,-70,12,-74)} C${q(8,-78,-8,-78,-12,-74)} C${q(-13.500,-68,-14.500,-62,-14.300,-57)} C${q(-6,-52,6,-62,14.300,-57)} C${q(14,-62,13.500,-68,12,-74)} C${q(17,-54,14,-36,-1,-34)} L${p(-1,-8)} C${q(-1,-3,-4,-1,-8,-.6)} L${x-11} 90`};
  return 'M100 90'+glass(76,-.14)+glass(24,.14)+' L0 90';
})();
/* turns one of those into n evenly spaced points */
function trace(d,n){
  const P=[],t=d.match(/[MLC]|-?[\d.]+/g);let i=0,k='',x=0,y=0;const num=()=>+t[i++];
  while(i<t.length){if(/[MLC]/.test(t[i]))k=t[i++];
    if(k==='C'){const a=num(),b=num(),c=num(),e=num(),X=num(),Y=num();for(let j=1;j<=26;j++){const u=j/26,v=1-u;P.push([v*v*v*x+3*v*v*u*a+3*v*u*u*c+u*u*u*X,v*v*v*y+3*v*v*u*b+3*v*u*u*e+u*u*u*Y])}x=X;y=Y}
    else{const X=num(),Y=num();if(k==='M')P.push([X,Y]);else for(let j=1;j<=8;j++)P.push([x+(X-x)*j/8,y+(Y-y)*j/8]);x=X;y=Y}}
  const L=[0];for(let j=1;j<P.length;j++)L.push(L[j-1]+Math.hypot(P[j][0]-P[j-1][0],P[j][1]-P[j-1][1]));
  const T=L[L.length-1],o=new Float32Array(n*2);let j=0;
  for(let q=0;q<n;q++){const s=q/(n-1)*T;while(j<L.length-2&&L[j+1]<s)j++;const u=(s-L[j])/((L[j+1]-L[j])||1);o[q*2]=P[j][0]+(P[j+1][0]-P[j][0])*u;o[q*2+1]=P[j][1]+(P[j+1][1]-P[j][1])*u}
  return o;
}



/* each drawing has a small life of its own: how far (x, y) moves, on the 100 by 100 sheet.
 * b beats once when a drawing is finished or tapped, then fades */
const hush=(v,a,b)=>smooth((v-a)/(b-a));
const LIFE={
  bubble:(x,y,t,b)=>x>30&&x<72&&y>33&&y<59?[0,sin(t*3.4-x*.17)*(1.1+b*3)]:[0,0],
  glasses:(x,y,t,b)=>{const m=x<50?1:-1,a=m*(.012*sin(t*1.2)+b*.13*abs(sin(b*9)));return[(90-y)*a,(x-(x<50?24:76))*a]},
  clef:(x,y,t,b)=>[sin(y*.09+.4)*sin(t*26)*b*2.4+sin(t*1.1+y*.03)*.7,0],
  parcel:(x,y,t,b)=>{const u=hush(46-y,0,18),q=sin(t*1.7)*.035+b*.2*sin(t*17);return[(x-50)*q*u,-(46-y)*q*u]},
  cat:(x,y,t,b)=>{const tail=hush(x,74,90)*hush(90-y,0,8),ear=hush(24-y,0,10)*(sin(t*.83)>.93||b>.3?sin(t*30)*1.3:0),br=hush(y,40,60)*hush(86-y,0,20)*(1-tail);return[tail*sin(t*1.9)*(3+b*4)+ear+br*(x-50)*.012*sin(t*1.5),tail*cos(t*1.9)*1.5]},
  bulb:(x,y,t,b)=>x>40&&x<60&&y>36&&y<56?[sin(t*21+y)*b*.8,sin(t*17+x)*(.25+b)]:[0,0],
  hair:(x,y,t,b)=>{const u=hush(x,44,60)*hush(y,8,70);return[u*(sin(y*.085-t*1.5)*3.2+b*5),u*sin(t*1.2+x*.06)*.8]},
  lock:(x,y,t,b)=>y<49?[0,-hush(b,0,1)*5*abs(sin(b*7))]:[sin(t*34)*b*1.3,0],
  pen:(x,y,t,b)=>{const u=hush(x,42,47)*hush(100-x,3,14);return[u*(sin(t*2.6)*1.1+(90-y)*.012*sin(t*1.7)),u*abs(sin(t*2.6))*-1.3]},
  check:(x,y,t,b)=>[(x-50)*b*.1*sin(b*8),(y-50)*b*.1*sin(b*8)],
  key:(x,y,t,b)=>{const a=.02*sin(t*1.1)+b*.18*sin(b*7);return[(90-y)*a*hush(90-y,0,16),0]},
  plug:(x,y,t,b)=>[y>66?0:sin(t*1.3)*1,-hush(b,0,1)*5*abs(sin(b*7))*hush(80-y,0,16)],
  tag:(x,y,t,b)=>{const u=hush(24-y,0,14);return[u*(sin(t*1.4)*2.4+b*5*sin(t*13)),0]}
};

/* ---------- the thread ---------- */
const NA=90,NB=64,NC=360,ND=64,N=NA+NB+NC+ND,A0=NA+NB,A1=A0+NC;
const sheet=d=>trace(DRAW[d],NC);
/* how heavy the pen is at each point: light along the ground, full where it draws */
const weight=s=>{let f=Array.from({length:NC},(_,i)=>s[i*2+1]>88.5?.3:1);for(let q=0;q<4;q++)f=f.map((v,i)=>{let a=0;for(let j=-4;j<=4;j++)a+=f[max(0,min(NC-1,i+j))];return a/9});return f.map((v,i)=>v*smooth(min(i,NC-1-i)/14))};
function Thread(ASK,strip){
  const sheets=ASK.map(a=>sheet(a.d)),weigh=sheets.map(weight);
  const T={w:1,h:1,ux:20,uz:300,uy:200,bx:50,by:220,bs:200,dark:false,small:false,t:0,
    from:0,to:0,p:1,grow:0,px:null,py:null,pvx:0,pvy:0,tilt:0,sway:0,glint:-1,glintTo:0,lx:0,ly:0,strands:15,beat:0,un:0};
  const dx=new Float32Array(N),dy=new Float32Array(N),vx=new Float32Array(N),vy=new Float32Array(N),X=new Float32Array(N),Y=new Float32Array(N),nx=new Float32Array(N),ny=new Float32Array(N),wide=new Float32Array(N),part=new Float32Array(N),mv=new Float32Array(N),pen=new Float32Array(N),bx=new Float32Array(N),by=new Float32Array(N);
  T.X=X;T.Y=Y;T.vy=vy;T.vx=vx;
  const bez=(a,b,c,d,u)=>{const v=1-u;return v*v*v*a+3*v*v*u*b+3*v*u*u*c+u*u*u*d};
  /* everything but the drawing keeps its place: in from the left, under the words, round and back */
  T.lay=()=>{
    if(strip){ /* one long line across the page that stops to draw something on its way */
      const {w,bs,L,R}=T,gx=T.bx+bs,gy=T.by+bs*.9;
      /* drawn tight for as far as the text goes, and loose in the margins on either side */
      const put=(i,x)=>{const f=x<L?smooth((L-x)/(L+70)):x>R?smooth((x-R)/(w+70-R)):0,a=min(46,(x<L?L:w-R)*.3+8);bx[i]=x;by[i]=gy-f*a*.3;wide[i]=f*a};
      for(let i=0;i<A0;i++)put(i,mix(w+70,gx,i/(A0-1)));
      for(let i=0;i<ND;i++)put(A1+i,mix(T.bx,-70,(i+1)/ND));
      return}
    const {w,ux,uz,uy}=T,gx=T.bx+T.bs,gy=T.by+T.bs*.9,K=T.small?T.w*.34:min(w*.33,max(120,(w-gx)*1.05)),k1=NA*.4|0,S=T.small?.55:clamp(w/1200,.7,1.15);
    for(let i=0;i<NA;i++){
      if(i<k1){const u=i/k1;bx[i]=bez(-70,ux*.35,ux-(ux+60)*.35,ux,u);by[i]=bez(uy+46*S,uy+60*S,uy,uy,u);wide[i]=(1-smooth(u))*64*S}
      else{const u=(i-k1)/(NA-k1);bx[i]=mix(ux,uz,u);by[i]=uy;wide[i]=0}}
    for(let i=0;i<NB;i++){const u=(i+1)/NB;bx[NA+i]=bez(uz,uz+K,gx+K*1.15,gx,u);by[NA+i]=bez(uy,uy,gy,gy,u);wide[NA+i]=sin(u*PI)**1.5*46*S}
    for(let i=0;i<ND;i++){const u=(i+1)/ND,j=A1+i;bx[j]=bez(T.bx,T.bx-T.bs*.42,w*.16-60,-80,u);by[j]=bez(gy,gy,gy-150*S,gy-84*S,u);wide[j]=smooth(u)*96*S}
  };
  /* how far point i has got on its way from one drawing to the next */
  const local=i=>{const s=(i-A0)/NC;return smooth(clamp(T.p*2.3-s*1.3))};
  T.colour=key=>{const a=ASK[T.from],b=ASK[T.to];return blend(a[key],b[key],smooth(T.p))};
  T.hit=(i,fx,fy,r=9)=>{for(let j=max(1,i-r);j<min(N-1,i+r);j++){const f=.5+.5*cos((j-i)/r*PI);vx[j]+=fx*f;vy[j]+=fy*f}};
  T.near=(x,y)=>{let b=0,q=1e9;for(let i=0;i<N;i++){const d=(X[i]-x)**2+(Y[i]-y)**2;if(d<q){q=d;b=i}}return[b,Math.sqrt(q)]};
  T.caret=x=>{const k1=NA*.4|0;return round(k1+clamp((x-T.ux)/(T.uz-T.ux))*(NA-k1-1))};
  T.step=(dt,t)=>{
    T.t=t;T.grow=strip?T.grow+(T.want-T.grow)*(1-Math.exp(-dt*4.5)):min(1,T.grow+dt*.62);T.beat*=Math.exp(-dt*1.5);T.sway+=(T.tilt-T.sway)*(1-Math.exp(-dt*3));
    const R=T.small?62:86,on=T.px!==null;
    T.lx+=((on?clamp((T.px-T.bx-T.bs/2)/T.bs,-1,1):0)*T.bs*.06-T.lx)*(1-Math.exp(-dt*2.4));T.ly+=((on?clamp((T.py-T.by-T.bs/2)/T.bs,-1,1):0)*T.bs*.05-T.ly)*(1-Math.exp(-dt*2.4));
    for(let i=1;i<N-1;i++){
      const pin=i<A0||i>=A1?16:30;let ax=(dx[i-1]+dx[i+1]-2*dx[i])*420-dx[i]*pin,ay=(dy[i-1]+dy[i+1]-2*dy[i])*420-dy[i]*pin,q=0;
      if(on){const ex=X[i]-T.px,ey=Y[i]-T.py,d=hypot(ex,ey);if(d<R){q=1-d/R;const f=q*q*1500;ax+=ex/(d||1)*f+T.pvx*q*5;ay+=ey/(d||1)*f+T.pvy*q*5}}
      part[i]+=(q*q*1.0-part[i])*(1-Math.exp(-dt*(q?9:3.2)));
      vx[i]=(vx[i]+ax*dt)*(1-3.4*dt);vy[i]=(vy[i]+ay*dt)*(1-3.4*dt);
    }
    for(let i=1;i<N-1;i++){dx[i]=clamp(dx[i]+vx[i]*dt,-60,60);dy[i]=clamp(dy[i]+vy[i]*dt,-60,60)}
    T.pvx*=1-6*dt;T.pvy*=1-6*dt;
    if(T.glint>=0){T.glint+=dt*T.gs;if(T.glint>N)T.glint=-1}
  };
  T.place=()=>{
    const a=sheets[T.from],b=sheets[T.to],s=T.bs/100,t=T.t,la=LIFE[ASK[T.from].d],lb=LIFE[ASK[T.to].d];
    for(let i=0;i<N;i++){
      let x,y;
      if(i>=A0&&i<A1){const k=(i-A0)*2,u=local(i),m=sin(u*PI)*smooth(min(i-A0,A1-1-i)/34);mv[i]=m;pen[i]=mix(weigh[T.from][i-A0],weigh[T.to][i-A0],u);
        /* on the way it lifts and swims, so it reads as one thread being drawn through */
        x=T.bx+mix(a[k],b[k],u)*s+m*sin(i*.045+t*1.3)*T.bs*.07;y=T.by+mix(a[k+1],b[k+1],u)*s+m*(cos(i*.037+t)*T.bs*.06-T.bs*.05);
        const p=u<1?la(a[k],a[k+1],t,T.beat):null,q=u>0?lb(b[k],b[k+1],t,T.beat):null;
        x+=((p?p[0]*(1-u):0)+(q?q[0]*u:0))*s;y+=((p?p[1]*(1-u):0)+(q?q[1]*u:0))*s;
        /* leaving the first screen, the drawing comes undone and lies down as a plain line again */
        if(T.un>0){const v=(i-A0)/NC,z=smooth(clamp(T.un*2-v)),n=sin(z*PI);x=mix(x,T.bx+T.bs*(1-v),z);y=mix(y,T.by+T.bs*.9,z)+n*sin(i*.05+t)*T.bs*.04;mv[i]=max(m,n*.7);pen[i]=mix(pen[i],.25,z)}
        x+=sin(t*.7+i*.021)*T.bs*.004;y+=cos(t*.6+i*.026)*T.bs*.005}
      else{mv[i]=0;pen[i]=0;x=bx[i];y=by[i];const f=wide[i];y+=sin(t*.55+i*.09)*f*.2+T.sway*f*.5;x+=T.sway*f*.2}
      X[i]=x+dx[i];Y[i]=y+dy[i];
    }
    for(let i=0;i<N;i++){const p=max(0,i-2),q=min(N-1,i+2);let ex=X[q]-X[p],ey=Y[q]-Y[p];const l=hypot(ex,ey)||1;nx[i]=-ey/l;ny[i]=ex/l}
    /* the normal must not flip at sharp corners, or the strands would cross there */
    for(let i=1;i<N;i++){nx[i]=mix(nx[i],nx[i-1],.45);ny[i]=mix(ny[i],ny[i-1],.45)}
  };
  T.draw=g=>{
    T.place();g.clearRect(0,0,T.w,T.h);
    const {dark:k,t,bs}=T,c=T.colour('c'),l=T.colour('l'),cx=T.bx+bs/2,cy=T.by+bs*.52,gr=smooth(T.grow),M=T.strands,lit=(1-smooth(T.un*1.4))*gr,glow=ASK[T.to].d==='bulb'?smooth(T.p)*(.16+.1*sin(t*1.9)+T.beat*.5):0;
    /* the air, then one soft shape behind the drawing */
    if(!strip){const R=max(bs*1.5,T.w*.42),air=g.createRadialGradient(cx,cy,bs*.1,cx,cy,R);air.addColorStop(0,css(k?c:l,(k?.26:.75)*lit));air.addColorStop(1,css(k?c:l,0));g.fillStyle=air;g.fillRect(cx-R,cy-R,R*2,R*2)}
    const f=T.from+(T.to-T.from)*smooth(T.p),bl=bs*.37*mix(.6,1,lit)*(1+.05*sin(T.p*PI)+T.beat*.05),ox=cx+bs*.06-T.lx,oy=cy+bs*.03-T.ly;
    g.beginPath();for(let i=0;i<=72;i++){const a=i/72*TAU,r=bl*(1+.13*sin(a*2+f*1.9+t*.12)+.08*sin(a*3-f*2.7-t*.17)+.03*sin(a*5+t*.3));g[i?'lineTo':'moveTo'](ox+cos(a)*r*1.14,oy+sin(a)*r)}g.closePath();
    const b=g.createLinearGradient(ox-bl,oy-bl,ox+bl,oy+bl);b.addColorStop(0,css(k?blend2(c,[255,255,255],.12):blend2(l,[255,255,255],.35),(k?.36:.95)*lit));b.addColorStop(1,css(k?c:blend2(l,c,.16),(k?.2:.95)*lit));g.fillStyle=b;g.fill();
    if(glow>0){const q=T.by+bs*.38,G=g.createRadialGradient(cx,q,bs*.03,cx,q,bs*.62);G.addColorStop(0,css([255,214,92],min(.85,glow*2.4)*lit));G.addColorStop(1,css([255,214,92],0));g.fillStyle=G;g.fillRect(cx-bs*.7,q-bs*.7,bs*1.4,bs*1.4)}
    /* the strands: one fine line each, twisted into a cord where it draws, loose where it runs free */
    const ink=k?blend2(c,[255,255,255],.5):c,brand=k?[142,166,255]:[47,91,255],other=k?[232,160,255]:[137,84,226],nib=-.62,qx=cos(nib),qy=sin(nib),wn=strip?max(3.6,bs*.024):max(2.9,bs*.0142),end=strip?N:floor(gr*N),begin=strip?floor((1-gr)*N):0;
    g.lineCap=g.lineJoin='round';
    const tones=[0,.22,.42].map(q=>{const G=g.createLinearGradient(0,0,T.w,0),z=v=>blend2(v,[255,255,255],k?q*.7:q);G.addColorStop(0,css(z(brand)));
      /* fainter where it draws, since words sit on top of it */
      if(strip){const a=T.bx/T.w,b=(T.bx+bs)/T.w,e=12/T.w;for(const [p,v] of [[min(.35,a-e*2),1],[a-e,1],[a+e,.9],[b-e,.9],[b+e,1]])G.addColorStop(clamp(p,0,.999),css(z(ink),v))}
      else for(const p of [.32,.68])G.addColorStop(p,css(z(ink)));G.addColorStop(1,css(z(other)));return G});
    for(let j=0;j<M;j++){
      const o=M>1?j/(M-1)*2-1:0;g.strokeStyle=tones[strip?0:(j*2)%3];
      for(const [p,q,al] of strip?[[0,N,k?.85:.8]]:[[0,A0+2,k?.62:.5],[A0-1,A1+2,k?.9:.82],[A1-1,N,k?.62:.5]]){
        const e=min(q,end,N),b0=max(p,begin);if(e-b0<3)continue;g.globalAlpha=al;g.lineWidth=p===A0-1?max(1,bs*.0042):1;g.beginPath();let lx=0,ly=0;
        for(let i=b0;i<e;i++){
          const free=wide[i]*cos(i*.052+t*.33+o*.35)*o,loose=mv[i]*bs*.075*o*cos(i*.06+t*.9)+part[i]*(T.small?11:15)*o,h=wn*o*max(pen[i],(strip?1:.22)*(1-min(1,wide[i]/14))),x=X[i]+nx[i]*(free+loose+h*.3)+qx*h*.8,y=Y[i]+ny[i]*(free+loose+h*.3)+qy*h*.8;
          if(i===b0)g.moveTo(x,y);else if(i===b0+1)g.lineTo((lx+x)/2,(ly+y)/2);else g.quadraticCurveTo(lx,ly,(lx+x)/2,(ly+y)/2);lx=x;ly=y}
        g.lineTo(lx,ly);g.stroke();
      }
    }
    g.globalAlpha=1;
    if(T.glint>=0){const i=min(N-1,T.glint|0),r=T.small?15:20,x=X[i],y=Y[i],G=g.createRadialGradient(x,y,0,x,y,r);G.addColorStop(0,css(k?[255,255,255]:ink,.95));G.addColorStop(.18,css(ink,.55));G.addColorStop(1,css(ink,0));g.fillStyle=G;g.beginPath();g.arc(x,y,r,0,TAU);g.fill()}
  };
  return T;
}

/* ---------- the same thread, further down the page ---------- */
const SEAM={key:['#3b4c8c','#d6def8'],plug:['#0d877e','#c2eee6'],tag:['#cf4f1d','#ffdcc0'],bubble:['#6546dc','#ded3ff']};
document.querySelectorAll('.seam').forEach(el=>{
  const d=el.dataset.d,cv=el.firstElementChild,hd=el.parentNode,sp=hd.querySelector('.sp'),g=cv.getContext('2d'),T=Thread([{d,c:SEAM[d][0],l:SEAM[d][1]}],true);let on=false,id=0,last=0,k='';T.grow=T.want=0;
  function size(){const w=cv.clientWidth,h=cv.clientHeight,q=res(),c=cv.getBoundingClientRect(),p=hd.getBoundingClientRect(),L=p.left-c.left,R=p.right-c.left,n=[w,h,q,L,R,night.matches].join();if(!w)return;if(n!==k){k=n;cv.width=round(w*q);cv.height=round(h*q);g.setTransform(q,0,0,q,0,0);
    /* the line runs along the foot of the heading. The drawing stands on it in a space of its own,
     * at the same place in every section */
    const s=sp.getBoundingClientRect(),small=innerWidth<=860,bs=small?96:min(116,96+max(0,innerHeight-760)*.14);Object.assign(T,{w,h,L,R,bs,small,dark:night.matches,strands:5,by:h-36-bs*.9,bx:s.left-c.left+(s.width-bs)/2});T.lay()}}
  const seen=()=>{const r=el.getBoundingClientRect(),v=innerHeight||1;T.want=clamp((v*.98-r.top)/(v*.5))};
  const tick=t=>{id=0;if(!on)return;if(skip(t-last)){id=requestAnimationFrame(tick);return}const dt=min(.034,(t-last)/1000||.016);last=t;size();const was=T.want;seen();if(was<1&&T.want>=1)T.beat=1;T.step(dt,t/1000);T.draw(g);if(!calm.matches)id=requestAnimationFrame(tick)};
  const kick=()=>{size();if(calm.matches){T.grow=T.want=1;if(T.w>1)T.draw(g);return}if(!id&&on&&!document.hidden){last=performance.now();id=requestAnimationFrame(tick)}};
  new IntersectionObserver(es=>{on=es[es.length-1].isIntersecting;kick()},{rootMargin:'40px'}).observe(el);
  new ResizeObserver(kick).observe(cv);document.addEventListener('visibilitychange',kick);calm.addEventListener?.('change',kick);night.addEventListener?.('change',kick);
  const at=e=>{const r=cv.getBoundingClientRect(),x=e.clientX-r.left,y=e.clientY-r.top;if(T.px!==null){T.pvx=clamp((x-T.px)*30,-450,450);T.pvy=clamp((y-T.py)*30,-450,450)}T.px=x;T.py=y},off=()=>{T.px=T.py=null};
  hd.addEventListener('pointermove',at,{passive:true});hd.addEventListener('pointerdown',e=>{at(e);T.beat=1;const [i]=T.near(T.px,T.py);T.hit(i,0,300,14)},{passive:true});
  for(const n of ['pointerleave','pointercancel'])hd.addEventListener(n,off);hd.addEventListener('pointerup',e=>{if(e.pointerType!=='mouse')off()});
});
}
