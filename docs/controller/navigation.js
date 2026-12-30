function bindGestures(el, v, draw) {
  const points=new Map();
  const clamp=(x,a,b)=>Math.max(a,Math.min(b,x));
  let first, lastTap, pinch, multi=false;
  function frame() {
    const rect=el.getBoundingClientRect();
    v.dx=clamp(v.dx,-rect.width*v.zoom*.46, rect.width*v.zoom*.46);
    v.dy=clamp(v.dy,-rect.height*v.zoom*.46, rect.height*v.zoom*.46);
    draw();
  }
  function zoomAt(target,x=0,y=0,panX=0,panY=0) {
    const next=clamp(target,1,12), ratio=next/v.zoom;
    v.dx=(v.dx-x)*ratio+x+panX;
    v.dy=(v.dy-y)*ratio+y+panY;
    v.zoom=next;
    if (next===1 && ratio<1) v.dx=v.dy=0;
    frame();
  }
  function location(e) {
    const r=el.getBoundingClientRect();
    return {x:e.clientX-r.left-r.width/2,y:e.clientY-r.top-r.height/2};
  }
  const distance=(a,b)=>Math.hypot(a.x-b.x,a.y-b.y);
  function span() {
    const [a,b]=points.values();
    return {x:(a.x+b.x)/2,y:(a.y+b.y)/2,length:Math.max(4,distance(a,b))};
  }
  el.addEventListener('pointerdown',e=>{
    if(e.button!==0 || points.size>=2) return;
    el.setPointerCapture(e.pointerId);
    first=location(e);
    points.set(e.pointerId,first);
    multi=points.size>1;
    if(multi) {
      lastTap=null;
      pinch={...span(),zoom:v.zoom,dx:v.dx,dy:v.dy};
    }
  });
  el.addEventListener('pointermove',e=>{
    const a=points.get(e.pointerId);
    if(!a) return;
    const b=location(e), x=b.x-a.x, y=b.y-a.y;
    points.set(e.pointerId,b);
    if(points.size===2) {
      // Use both initial contacts, even when one finger moves first at the zoom limit.
      const now=span();
      v.zoom=clamp(pinch.zoom*now.length/pinch.length,1,12);
      const ratio=v.zoom/pinch.zoom;
      v.dx=now.x+(pinch.dx-pinch.x)*ratio;
      v.dy=now.y+(pinch.dy-pinch.y)*ratio;
      frame();
    } else if(v.pan || e.shiftKey || v.flat) {
      v.dx+=x; v.dy+=y; frame();
    } else {
      const step=255/(Math.max(280,el.getBoundingClientRect().width)*Math.sqrt(v.zoom));
      v.yaw=(v.yaw+x*step)%360;
      v.pitch=clamp(v.pitch+y*step,-89.9,89.9);
      draw();
    }
  });
  function end(e) {
    if(!points.delete(e.pointerId)) return;
    if(multi || e.type!=='pointerup') {lastTap=null;return}
    const p=location(e);
    if(distance(first,p)>6) {lastTap=null;return}
    if(lastTap && e.timeStamp-lastTap.time<340 && distance(lastTap,p)<28) {
      if(v.zoom>1.25) zoomAt(1);
      else zoomAt(3,p.x,p.y,-p.x,-p.y);
      lastTap=null;
    } else lastTap={...p,time:e.timeStamp};
  }
  for(const name of ['pointerup','pointercancel','lostpointercapture']) el.addEventListener(name,end);
  el.addEventListener('wheel',e=>{
    e.preventDefault();
    const p=location(e);
    zoomAt(v.zoom*Math.exp(-e.deltaY*(e.deltaMode===1 ? .045 : .0025)),p.x,p.y);
  },{passive:false});
  for(const name of ['gesturestart','gesturechange']) el.addEventListener(name,e=>e.preventDefault(),{passive:false});
  return zoomAt;
}
