'use strict';
const $=id=>document.getElementById(id);
const stage=$('stage'), canvas=$('modelView'), still=$('still');
const v={yaw:0,pitch:-17.15,zoom:1,dx:0,dy:0,pan:false,flat:true};
const presets={
  front:[0,-17.15,1,0,0],
  rear:[180,9.8,1,0,0],
  sticks:[55.336,-7.407,2.35,20,-20],
  top:[0,86,1,0,0],
  side:[-85,-9,1.35,0,-3]
};
let current='front',render=null,frame=0;
const views=document.querySelectorAll('[data-view]');
function fit(){return Math.min(stage.clientWidth/173,stage.clientHeight/139)}
function paint() {
  frame=0;
  if(render) render();
  else {
    const image=$(current)||$('fallback').content.getElementById(current);
    if(still.src!==image.src) still.src=image.src;
    const w=stage.clientWidth,h=stage.clientHeight;
    const photo=current==='front'||current==='rear';
    const width=photo?2720:2100, height=photo?1530:1400;
    const factor=photo?Math.min(w/1960,(h-32)/1300):Math.min(w/2100,(h-32)/1400);
    still.style.transform='translate('+v.dx+'px,'+v.dy+'px) scale('+(v.zoom*factor/Math.min(w/width,h/height))+')';
  }
  $('amount').textContent=+v.zoom.toFixed(1)+'×';
  $('minus').disabled=v.zoom<=1.001;
  $('plus').disabled=v.zoom>=11.999;
  $('pan').setAttribute('aria-pressed',String(v.pan));
  $('mode').hidden=!v.flat && v.zoom>1.02;
  if(!v.flat) $('tips').textContent=v.pan?'Drag to pan · Tap Pan again to rotate':'Drag to rotate · Pinch to zoom · Slide two fingers to pan';
  for(const b of views) {
    const match=b.dataset.view===current;
    const [yaw,pitch]=presets[current];
    b.setAttribute('aria-pressed',String(match && (v.flat || Math.abs(v.yaw-yaw)<.1 && Math.abs(v.pitch-pitch)<.1)));
  }
}
function draw(){ if(!frame) frame=requestAnimationFrame(paint) }
function select(name) {
  current=name;
  const [yaw,pitch,zoom,x,y]=presets[name];
  const z=name==='side'?Math.max(1,Math.min(zoom,stage.clientHeight/(fit()*137))):zoom;
  Object.assign(v,{yaw,pitch,zoom:z,dx:-x*fit()*z,dy:-y*fit()*z,pan:false});
  if(v.flat && name==='sticks') {v.dx=-.17*stage.clientWidth;v.dy=.26*stage.clientWidth}
  draw();
}
const zoom=bindGestures(stage,v,draw);
for(const b of views) b.onclick=()=>select(b.dataset.view);
$('reset').onclick=()=>select('front');
$('plus').onclick=()=>zoom(v.zoom*1.5);
$('minus').onclick=()=>zoom(v.zoom/1.5);
$('pan').onclick=()=>{v.pan=!v.pan;draw()};
stage.addEventListener('keydown',e=>{
  const codes={ArrowLeft:[-1,0],ArrowRight:[1,0],ArrowUp:[0,-1],ArrowDown:[0,1]};
  if(e.key in codes){
    const [dx,dy]=codes[e.key];
    if(v.flat || v.pan || e.shiftKey) zoom(v.zoom,0,0,dx*24,dy*24);
    else {v.yaw+=dx*10;v.pitch=Math.max(-89.9,Math.min(89.9,v.pitch+dy*10));draw()}
  } else if(['+','=','-'].includes(e.key)) zoom(v.zoom*(e.key==='-'?1/1.5:1.5));
  else if(e.key==='0' || e.key==='Home') select('front');
  else return;
  e.preventDefault();
});
let oldFit=fit();
new ResizeObserver(()=>{
  const next=fit();
  if(next>0 && oldFit>0){v.dx*=next/oldFit;v.dy*=next/oldFit}
  oldFit=next;
  draw();
}).observe(stage);

function compileProgram(gl) {
  const program=gl.createProgram();
  for(const [kind,name] of [[gl.VERTEX_SHADER,'vertex'],[gl.FRAGMENT_SHADER,'fragment']]){
    const shader=gl.createShader(kind);
    gl.shaderSource(shader,$(name).textContent);
    gl.compileShader(shader);
    gl.attachShader(program,shader);
    gl.deleteShader(shader);
  }
  gl.linkProgram(program);
  if(!gl.getProgramParameter(program,gl.LINK_STATUS))
    throw new Error(gl.getProgramInfoLog(program)+gl.getAttachedShaders(program).map(s=>gl.getShaderInfoLog(s)).join(' '));
  gl.useProgram(program);
  return program;
}

async function loadPack(){
  const response=await fetch('model/scene.gz');
  if(!response.ok) throw Error('Model unavailable');
  const b=new Uint8Array(await response.arrayBuffer());
  if(b[0]!==31 || b[1]!==139) return b;
  const stream=new Blob([b]).stream().pipeThrough(new DecompressionStream('gzip'));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}
// A few nearly flat shell patches contain very thin triangles. A sliver's
// angle can dominate a vertex normal even though it covers almost no area.
function repairNormals(data,indices,vertices) {
  const positions=new Float32Array(data.buffer,16,vertices*4);
  const normals=new Int8Array(data.buffer,16);
  const sums=new Float32Array(vertices*4);
  for(let i=0;i<indices.length;i+=3) {
    const a=indices[i]*4,b=indices[i+1]*4,c=indices[i+2]*4;
    const x=positions[b]-positions[a],y=positions[b+1]-positions[a+1],z=positions[b+2]-positions[a+2];
    const u=positions[c]-positions[a],v=positions[c+1]-positions[a+1],w=positions[c+2]-positions[a+2];
    const nx=v*z-w*y,ny=w*x-u*z,nz=u*y-v*x;
    const area=Math.sqrt(nx*nx+ny*ny+nz*nz);
    for(let j=i;j<i+3;j++){
      const k=indices[j]*4;
      sums[k]+=nx; sums[k+1]+=ny; sums[k+2]+=nz; sums[k+3]+=area;
    }
  }
  for(let k=0;k<sums.length;k+=4) {
    const a=sums[k],b=sums[k+1],c=sums[k+2],l=Math.sqrt(a*a+b*b+c*c);
    // Only when the surrounding faces agree. Keep the actual hard edges.
    if(l===0 || l<sums[k+3]*.996)continue;
    const i=k*4+12;
    if(normals[i]*a+normals[i+1]*b+normals[i+2]*c<.95*127*l) {
      normals[i]=Math.round(127*a/l); normals[i+1]=Math.round(127*b/l); normals[i+2]=Math.round(127*c/l);
    }
  }
}
function prepare(gl,program,data) {
  const slot=name=>gl.getUniformLocation(program,name);
  const buf=new DataView(data.buffer);
  const vertices=buf.getUint32(8,true),faces=buf.getUint32(12,true);
  const start=16+16*vertices, labels=start+7*faces, z=labels+512*160, mapSize=1360*906;
  if(new TextDecoder().decode(data.subarray(0,8))!=='PRMESH02' || vertices>65535 || faces>100000 || z+2*mapSize!==data.length) throw Error('Unexpected model data');
  // Keep the same rest-pose material and projection at shared vertices as PadRelay.
  const pieces=new Uint8Array(vertices).fill(255);
  const groups=Array.from({length:128},()=>[]);
  for(let i=start;i<labels;i+=7) {
    const id=data[i+6];
    for(let a=i;a<i+6;a+=2) {
      const index=buf.getUint16(a,true);
      if(index>=vertices) throw Error('Invalid vertex');
      groups[id].push(index);
      if(pieces[index]===255 || id===127) pieces[index]=id;
    }
  }
  function upload(target,values){
    gl.bindBuffer(target,gl.createBuffer());
    gl.bufferData(target,values,gl.STATIC_DRAW);
  }
  function attribute(location,size,type,normalize,stride,offset){
    gl.enableVertexAttribArray(location);
    gl.vertexAttribPointer(location,size,type,normalize,stride,offset);
  }
  const indices=new Uint16Array(faces*3),batches=[];
  let offset=0;
  for(let id=0;id<groups.length;id++){
    const g=groups[id];
    if(!g.length) continue;
    batches.push([id,g.length,offset*2]);
    indices.set(g,offset);
    offset+=g.length;
  }
  // Include both sides of shared edges so button rims stay sharp.
  repairNormals(data,indices,vertices);
  upload(gl.ARRAY_BUFFER,data.subarray(16,start));
  attribute(0,3,gl.FLOAT,false,16,0);
  attribute(1,3,gl.BYTE,true,16,12);
  attribute(2,1,gl.UNSIGNED_BYTE,true,16,15);
  upload(gl.ARRAY_BUFFER,pieces);
  attribute(3,1,gl.UNSIGNED_BYTE,false,1,0);
  upload(gl.ELEMENT_ARRAY_BUFFER,indices);
  function texture(name,unit,pixels,w,h,filter) {
    const t=gl.TEXTURE_2D;
    gl.activeTexture(gl.TEXTURE0+unit);
    gl.bindTexture(t,gl.createTexture());
    gl.texParameteri(t,gl.TEXTURE_WRAP_S,gl.CLAMP_TO_EDGE);
    gl.texParameteri(t,gl.TEXTURE_WRAP_T,gl.CLAMP_TO_EDGE);
    gl.texParameteri(t,gl.TEXTURE_MAG_FILTER,filter);
    gl.texParameteri(t,gl.TEXTURE_MIN_FILTER,filter);
    if(w) gl.texImage2D(t,0,gl.R8,w,h,0,gl.RED,gl.UNSIGNED_BYTE,pixels);
    else {
      gl.texImage2D(t,0,gl.RGBA,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
      gl.generateMipmap(t);
      gl.texParameteri(t,gl.TEXTURE_MIN_FILTER,gl.LINEAR_MIPMAP_LINEAR);
    }
    gl.uniform1i(slot(name),unit);
  }
  texture('frontArt',0,$('front'),0,0,gl.LINEAR);
  texture('rearArt',1,$('rear'),0,0,gl.LINEAR);
  texture('frontDepth',2,data.subarray(z,z+mapSize),1360,906,gl.NEAREST);
  texture('rearDepth',3,data.subarray(z+mapSize),1360,906,gl.NEAREST);
  texture('ink',4,data.subarray(labels,z),512,160,gl.LINEAR);
  gl.enable(gl.DEPTH_TEST);
  gl.enable(gl.CULL_FACE);
  const rot=slot('rotation'),pos=slot('shift'),size=slot('scale'),material=slot('part');
  if(gl.getError()!==gl.NO_ERROR) throw Error('Could not upload the model');
  return ()=>{
    const w=stage.clientWidth,h=stage.clientHeight;
    if(!w || !h) return;
    const dpr=Math.min(devicePixelRatio||1,3,Math.sqrt(2600000/(w*h)));
    const width=Math.round(w*dpr),height=Math.round(h*dpr);
    if(canvas.width!==width || canvas.height!==height){canvas.width=width;canvas.height=height}
    gl.viewport(0,0,width,height);
    gl.clear(gl.COLOR_BUFFER_BIT|gl.DEPTH_BUFFER_BIT);
    const y=v.yaw*Math.PI/180,p=v.pitch*Math.PI/180,step=fit()*v.zoom*2;
    gl.uniform4f(rot,Math.sin(y),Math.cos(y),Math.sin(p),Math.cos(p));
    gl.uniform2f(pos,v.dx*2/w,-v.dy*2/h);
    gl.uniform2f(size,step/w,-step/h);
    for(const [tag,count,start] of batches){
      gl.uniform1i(material,tag);
      gl.drawElements(gl.TRIANGLES,count,gl.UNSIGNED_SHORT,start);
    }
  }
}
function fallback(){
  v.flat=true;
  render=null;
  canvas.hidden=true;
  still.hidden=false;
  $('status').textContent='Detail views';
  $('tips').textContent='Choose a view · Pinch to zoom · Drag to pan';
  $('pan').disabled=true;
  draw();
}
async function start(){
  try{
    const gl=canvas.getContext('webgl2',{alpha:true,antialias:true,powerPreference:'low-power'});
    if(!gl || gl.getParameter(gl.MAX_TEXTURE_SIZE)<2720) return fallback();
    const pending=Promise.all([loadPack(),$('front').decode(),$('rear').decode()]);
    const program=compileProgram(gl);
    const [data]=await pending;
    render=prepare(gl,program,data);
    v.flat=false;
    $('status').textContent='Steam Controller';
    $('pan').disabled=false;
    $('tips').textContent='Drag to rotate · Pinch to zoom · Slide two fingers to pan';
    canvas.hidden=false;
    still.hidden=true;
    draw();
  } catch(err){console.warn(err.message);fallback()}
}
canvas.addEventListener('webglcontextlost',e=>{e.preventDefault();fallback()});
canvas.addEventListener('webglcontextrestored',start);
paint();
start();
