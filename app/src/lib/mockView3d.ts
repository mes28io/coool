// The 3D panel in the browser mock (`pnpm dev`): an engine that is live a second after the panel opens, and a
// stand-in viewport page (framed, sandboxed) that posts selection and pins to the app as the real page does.
import type { Backend, View3dOpened, View3dState } from "./backend";

type View3d = Pick<
  Backend,
  "nativeView3d" | "view3dOpen" | "view3dClose" | "view3dRestart" | "view3dStop" | "view3dReveal" | "view3dOpenBlender" | "onView3dState" | "onView3dJudge" | "onView3dOpenAsk" | "view3dViewOpen" | "view3dViewBounds" | "view3dViewNavigate" | "view3dViewClose" | "view3dViewMessages"
>;

export const MOCK_VIEW3D_URL = "mock:view3d";

/** The stand-in viewport (an iframe's `srcdoc`): three objects to click (shift adds), double-click drops a pin. */
export function mockViewportDoc(theme: "dark" | "light", project: string): string {
  const dark = theme === "dark";
  return `<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;height:100%;overflow:hidden;background:${dark ? "#1d1d1f" : "#ececec"};font:12px -apple-system,system-ui,sans-serif;color:${dark ? "#aaa" : "#555"}}
svg{width:100%;height:100%;display:block}.o{cursor:pointer}.o.sel{stroke:#ff9f0a;stroke-width:3}
#l{position:absolute;left:10px;bottom:8px}</style></head><body>
<svg id="s" viewBox="0 0 1000 600" preserveAspectRatio="xMidYMid slice">
<g stroke="${dark ? "#333" : "#cfcfcf"}">${Array.from({ length: 21 }, (_, i) => `<line x1="${i * 50}" y1="0" x2="${i * 50}" y2="600"/>`).join("")}${Array.from({ length: 13 }, (_, i) => `<line x1="0" y1="${i * 50}" x2="1000" y2="${i * 50}"/>`).join("")}</g>
<polygon class="o" data-n="House_Walls" points="300,380 420,320 540,380 540,480 420,540 300,480" fill="${dark ? "#8e8e93" : "#b0b0b5"}"/>
<polygon class="o" data-n="Tree_Pine.012" points="640,180 700,360 580,360" fill="#30a46c"/>
<circle class="o" data-n="Rock.003" cx="760" cy="440" r="36" fill="${dark ? "#6e6259" : "#9c8f86"}"/>
<g id="pins"></g></svg><div id="l">Davids View (stand-in) · ${project.replace(/[<>&]/g, "")}</div>
<script>
const sel=new Set(),pins=[];const post=(m)=>parent.postMessage(m,"*");
const draw=()=>{document.querySelectorAll(".o").forEach(e=>e.classList.toggle("sel",sel.has(e.dataset.n)));
document.getElementById("pins").innerHTML=pins.map(p=>'<g><circle cx="'+p.sx+'" cy="'+p.sy+'" r="11" fill="#0a84ff"/><text x="'+p.sx+'" y="'+(p.sy+4)+'" fill="#fff" font-size="12" text-anchor="middle">'+p.n+'</text></g>').join("")};
const sendSel=()=>post({type:"selection",objects:[...sel].map(name=>({name,type:"MESH"}))});
const sendPins=()=>post({type:"pins",pins:pins.map(p=>({n:p.n,position:p.position}))});
const s=document.getElementById("s");
s.addEventListener("click",e=>{const n=e.target.dataset&&e.target.dataset.n;if(!n){if(!e.shiftKey&&sel.size){sel.clear();sendSel()}draw();return}
if(!e.shiftKey)sel.clear();sel.has(n)&&e.shiftKey?sel.delete(n):sel.add(n);draw();sendSel()});
s.addEventListener("dblclick",e=>{if(e.target.dataset&&e.target.dataset.n)return;const r=s.getBoundingClientRect();const sx=(e.clientX-r.left)/r.width*1000,sy=(e.clientY-r.top)/r.height*600;
pins.push({n:pins.length?Math.max(...pins.map(p=>p.n))+1:1,sx,sy,position:[Math.round((sx-500)/5)/10,Math.round((300-sy)/5)/10,0]});draw();sendPins()});
post({type:"ready",version:"mock"});
</script></body></html>`;
}

export function mockView3d(): View3d {
  const subs = new Set<(s: View3dOpened) => void>();
  const states = new Map<string, View3dState>();
  const emit = (project: string, s: View3dState) => {
    states.set(project, s);
    subs.forEach((f) => f({ project, ...s }));
  };
  const start = (project: string): View3dState => {
    emit(project, { state: "starting" });
    setTimeout(() => emit(project, { state: "live", url: MOCK_VIEW3D_URL, version: "mock", pid: 4242, blender_pid: 4243 }), 900);
    return { state: "starting" };
  };
  return {
    nativeView3d: false,
    async view3dOpen(_key, project) {
      const s = states.get(project);
      if (s && (s.state === "starting" || s.state === "live")) return { project, ...s };
      return { project, ...start(project) };
    },
    async view3dClose() {},
    async view3dRestart(project) {
      return start(project);
    },
    async view3dStop(project) {
      emit(project, { state: "stopped" });
    },
    async view3dReveal() {},
    async view3dOpenBlender() {
      throw new Error("Blender opens from the app, not the browser demo");
    },
    onView3dState(cb) {
      subs.add(cb);
      return () => subs.delete(cb);
    },
    onView3dJudge() {
      return () => {};
    },
    onView3dOpenAsk() {
      return () => {};
    },
    async view3dViewOpen() {
      return "mock";
    },
    async view3dViewBounds() {},
    async view3dViewNavigate() {},
    async view3dViewClose() {},
    async view3dViewMessages() {
      return [];
    },
  };
}
