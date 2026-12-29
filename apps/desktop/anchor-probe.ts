// @ts-nocheck
// Throwaway: where WebKit puts a top-layer box anchored to a button inside a scrolled list.
const box = (inner, extra = "") => `<!doctype html><style>
body{margin:0;font:14px system-ui}#s{height:600px;overflow-y:auto;${extra}}.r{height:100px}
#m{position:fixed;inset:auto;margin:0;padding:0;border:0;width:180px;height:80px;position-anchor:--a;position-area:bottom span-right;}
#m.try{position-try-fallbacks:flip-block, flip-inline, flip-block flip-inline}
#b{anchor-name:--a}</style><div id="s">${inner}</div><div id="m" popover="manual">menu</div>`;
const rows = (n, at) => Array.from({ length: n }, (_, i) => `<div class="r">${i === at ? '<button id="b">x</button>' : i}</div>`).join("");
const cases = {
	plain: box(rows(40, 14)),
	flexcolumn: box(`<div style="flex:none;margin-top:auto">${rows(40, 14)}</div>`, "display:flex;flex-direction:column;"),
	innerhidden: box(`<div style="overflow:hidden;position:relative">${rows(40, 14)}</div>`),
	padded: box(`<div id="p" style="overflow:hidden;position:relative">${rows(40, 14)}</div>`),
	transformed: box(`<div style="position:relative;height:4000px"><div style="position:absolute;inset:0 0 auto 0;transform:translateY(0px)">${rows(40, 14)}</div></div>`),
	translated: box(`<div style="position:relative;height:4000px;overflow:hidden"><div style="position:absolute;inset:0 0 auto 0;transform:translateY(1300px)">${rows(20, 1)}</div></div>`),
	topped: box(`<div style="position:relative;height:4000px;overflow:hidden"><div style="position:absolute;inset:0 0 auto 0;top:1300px">${rows(20, 1)}</div></div>`),
	noanchoroverflow: box(rows(40, 14), "overflow-anchor:none;"),
};
cases.windowed = box(`<div id="w" style="overflow:hidden;position:relative;margin-top:auto;flex:none"></div>`, "display:flex;flex-direction:column;overflow-anchor:none;") + `<script>
const s=document.getElementById('s'),w=document.getElementById('w');const els=[];for(let i=0;i<40;i++){const d=document.createElement('div');d.className='r';d.innerHTML=i===14?'<button id="b">x</button>':i;els.push(d)}
let first=-1;const draw=()=>{const f=Math.max(0,Math.min(28,Math.floor(s.scrollTop/100)-3));if(f===first)return;first=f;w.style.paddingTop=f*100+'px';w.style.paddingBottom=(28-f)*100+'px';w.replaceChildren(...els.slice(f,f+12))};
s.scrollTop=0;draw();s.addEventListener('scroll',draw);window.b14=els[14].firstChild;</script>`;
const run = (top, tries, mode) => `(async () => {
 const s=document.getElementById('s'),b=window.b14||document.getElementById('b'),m=document.getElementById('m');
 const f=()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));
 try{m.hidePopover()}catch{} s.scrollTop=0; await f(); m.className=${tries}?'try':'';
 if(${mode}===0){s.scrollTop=${top};await f();m.showPopover();}
 if(${mode}===1){m.showPopover();await f();s.scrollTop=${top};}
 const p=document.getElementById('p'); if(p&&${mode}===0){p.style.paddingTop='300px';s.scrollTop=${top}+300;}
 await f(); const a=b.getBoundingClientRect(),r=m.getBoundingClientRect(); m.style.positionAnchor='auto'; void m.offsetTop; m.style.positionAnchor='--a'; await f(); const n=m.getBoundingClientRect().top; m.style.positionAnchor=''; if(p)p.style.paddingTop='';
 return [Math.round(a.top),Math.round(a.bottom),Math.round(r.top),Math.round(r.left-a.left),Math.round(n)].join(',');
})()`;
const server = Bun.serve({ port: 0, fetch: (q) => new Response(cases[new URL(q.url).pathname.slice(1)], { headers: { "content-type": "text/html" } }) });
let bad = 0;
for (const name of Object.keys(cases)) {
	const view = new Bun.WebView({ width: 1280, height: 800 });
	await view.navigate(`${server.url}${name}`);
	for (const mode of [0, 1]) for (const tries of [false, true]) for (const top of [0, 1000, 1390]) {
		const [t, b, m, dx, n] = String(await view.evaluate(run(top, tries, mode))).split(",").map(Number);
		const ok = m === b || m + 80 === t;
		if (!ok) bad++;
		console.log(`probe ${name} ${mode ? "open-then-scroll" : "scroll-then-open"} try=${tries} scroll=${top} button=${t}..${b} menu=${m} dx=${dx} nudged=${n} ${ok ? "ok" : "WRONG"}`);
	}
	view.close();
}
console.log(`probe wrong=${bad}`);
server.stop(true);
process.exit(0);
