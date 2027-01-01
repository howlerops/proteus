/** shadcn's default neutral theme. The page's own colors never leak in, and these never leak out. */
export const css = `
:host{all:initial;color-scheme:light;display:block!important;position:fixed!important;inset:0 auto auto 0!important;width:0!important;height:0!important;margin:0!important;padding:0!important;border:0!important;background:none!important;overflow:visible!important;--bg:light-dark(oklch(1 0 0),oklch(.145 0 0));--fg:light-dark(oklch(.145 0 0),oklch(.985 0 0));--pop:light-dark(oklch(1 0 0),oklch(.205 0 0));--primary:light-dark(oklch(.205 0 0),oklch(.922 0 0));--on-primary:light-dark(oklch(.985 0 0),oklch(.205 0 0));--muted:light-dark(oklch(.97 0 0),oklch(.269 0 0));--dim:light-dark(oklch(.5 0 0),oklch(.708 0 0));--border:light-dark(oklch(.922 0 0),oklch(1 0 0/12%));--input:light-dark(oklch(.63 0 0),oklch(.57 0 0));--err:light-dark(oklch(.52 .21 27),oklch(.75 .16 22));--float:0 10px 30px -8px rgb(0 0 0/.25),0 2px 6px rgb(0 0 0/.08)}
:host([data-dark]){color-scheme:dark}:host::backdrop{display:none!important}
*{box-sizing:border-box;min-width:0;border:0 solid var(--border)}
.root{font:14px/1.5 Geist,Inter,system-ui,sans-serif;color:var(--fg);-webkit-font-smoothing:antialiased;text-align:left}
h2,h3,p,ul{margin:0;padding:0;list-style:none;font-size:inherit;font-weight:400}h2{font-weight:600;line-height:20px;outline:none}
svg{width:16px;height:16px;flex:none;fill:none;stroke:currentColor;stroke-width:1.75;stroke-linecap:round;stroke-linejoin:round}
button,.button{font:500 14px/20px Geist,Inter,system-ui,sans-serif;color:inherit;background:none;display:inline-flex;align-items:center;justify-content:center;gap:8px;height:36px;padding:0 14px;border-radius:8px;cursor:pointer;white-space:nowrap;text-decoration:none;touch-action:manipulation;-webkit-tap-highlight-color:transparent}
button:hover{background:var(--muted)}button[aria-disabled=true]{opacity:.5;cursor:default}
:focus-visible{outline:2px solid var(--fg);outline-offset:2px}h2:focus-visible{outline:none}
.primary,.primary:hover{background:var(--primary);color:var(--on-primary)}.primary:hover{opacity:.9}.primary.dim,.primary.dim:hover{background:var(--muted);color:var(--dim)}
.outline{border-width:1px;background:var(--bg)}.icon{width:36px;padding:0}.sm{height:32px;padding:0 10px;font-size:13px}.sm.icon{width:32px;padding:0}.quiet,.hint{color:var(--dim)}
.hint{font-size:12px}.err{color:var(--err)}
.sr{position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%);white-space:nowrap}
.box{position:fixed;pointer-events:none;border-radius:6px;z-index:1;outline:2px solid transparent;outline-offset:3px}
.hover{box-shadow:0 0 0 2px var(--bg),0 0 0 3.5px var(--dim),0 0 0 5.5px var(--bg)}.sel{box-shadow:0 0 0 2px var(--bg),0 0 0 4px var(--fg),0 0 0 6px var(--bg)}
.float{position:fixed;background:var(--pop);border-width:1px;border-radius:14px;box-shadow:var(--float)}
.bar{left:50%;bottom:max(20px,env(safe-area-inset-bottom));transform:translateX(-50%);display:flex;align-items:center;gap:2px;padding:5px;z-index:2}
.bar i{width:1px;height:20px;background:var(--border);margin:0 4px}
.count{min-width:20px;height:20px;padding:0 5px;border-radius:999px;background:var(--primary);color:var(--on-primary);font-size:12px;display:inline-grid;place-items:center}
.toast{left:50%;bottom:calc(max(20px,env(safe-area-inset-bottom)) + 56px);transform:translateX(-50%);display:flex;align-items:center;gap:2px;padding:5px 5px 5px 14px;min-height:44px;z-index:2;max-width:calc(100vw - 24px);width:max-content}
.toast button,.toast .button{flex:none}.toast>span{margin-right:9px;overflow:hidden;text-overflow:ellipsis;display:-webkit-box;-webkit-line-clamp:3;-webkit-box-orient:vertical}
.tall{display:block;padding:12px 14px;max-width:min(420px,calc(100vw - 24px))}.tall .soon{margin-bottom:8px}
.soon{display:flex;align-items:center;justify-content:space-between;gap:10px}.pop .soon,.body .soon{background:var(--muted);border-radius:8px;padding:4px 4px 4px 11px;margin:0 0 10px}.body .soon{margin:10px 0 4px}
.pop{width:320px;padding:14px;z-index:3;max-height:min(480px,calc(100vh - 24px));overflow:auto;overscroll-behavior:contain}
.pop p{margin-top:6px}.pop p:not(.err){color:var(--dim)}
.top{display:flex;align-items:center;justify-content:space-between;margin:-6px -6px 6px 0}
label{display:block}label>.hint,.other>.hint:first-child{display:block;margin-bottom:4px}label+label,label+.other,.other+label,.other+.other{margin-top:10px}
textarea{font:16px/1.5 Geist,Inter,system-ui,sans-serif;color:inherit;background:var(--bg);border:1px solid var(--input);border-radius:8px;width:100%;padding:7px 11px;display:block;resize:none;overflow:hidden}
textarea::placeholder{color:var(--dim);opacity:1}[aria-invalid=true]{border:2px solid var(--err);padding:6px 10px}
.data{border:1px dashed var(--input);border-radius:8px;padding:7px 11px;color:var(--dim);overflow-wrap:anywhere}
.check{display:flex;gap:9px;align-items:center;margin-top:10px;font-size:13px;cursor:pointer}.check input{appearance:auto;width:18px;height:18px;margin:0;flex:none;accent-color:var(--primary)}
.who{margin:12px 0 0}pre{margin:6px 0 0;font:11px/1.5 ui-monospace,Menlo,Consolas,monospace;white-space:pre-wrap;max-height:200px;overflow:auto;overscroll-behavior:contain;user-select:text}
.row{display:flex;flex-wrap:wrap;gap:8px;margin-top:12px;align-items:center}.end{justify-content:flex-end}.more{border-top-width:1px;padding-top:12px}.more button{width:100%}
details{margin-top:12px;border-top-width:1px;padding-top:4px}summary{cursor:pointer;font-size:13px;color:var(--dim);min-height:32px;padding-top:7px}
fieldset{margin:0 0 12px;padding:0}legend{padding:0;font-size:12px;color:var(--dim);margin-bottom:4px}
.opts{display:flex;flex-wrap:wrap;gap:6px}.opts button{height:32px;padding:0 10px;font-size:13px;font-weight:400;border-width:1px;gap:5px}.opts svg{width:13px;height:13px;stroke-width:2.5}.opts [aria-pressed=true]{background:var(--primary);color:var(--on-primary);font-weight:500}
.card{left:50%;bottom:max(20px,env(safe-area-inset-bottom));transform:translateX(-50%);width:min(380px,calc(100vw - 24px));max-height:calc(100vh - 32px);overflow:auto;padding:18px;z-index:5}.card p{margin-top:6px;overflow-wrap:anywhere}.card .data{user-select:text}
.sheet{position:fixed;inset:0 0 0 auto;width:400px;height:100%;max-width:100vw;max-height:none;margin:0;padding:0;color:inherit;background:var(--bg);border-left-width:1px;flex-direction:column;box-shadow:var(--float);overflow:hidden}
.sheet[open]{display:flex}.sheet::backdrop{background:rgb(0 0 0/.4)}
.sheet header{display:flex;justify-content:space-between;align-items:center;padding:12px 12px 12px 20px;border-bottom-width:1px}
.sheet .body{flex:1;overflow:auto;padding:6px 20px 20px;overscroll-behavior:contain}
.sheet footer{padding:14px 20px max(14px,env(safe-area-inset-bottom));border-top-width:1px}.sheet footer .primary{width:100%;height:40px;margin-top:10px}
.lead{padding:10px 0 4px}
.go{display:block;width:calc(100% + 20px);margin:0 -10px;height:auto;min-height:36px;padding:8px 10px;text-align:left;white-space:normal;overflow-wrap:anywhere;font-weight:400}.go .hint,.then{display:block}
.item{display:grid;grid-template-columns:20px minmax(0,1fr) auto;gap:0 20px;padding:8px 0;border-top-width:1px;align-items:start;overflow-wrap:anywhere}.item:first-child{border-top-width:0}.item>p{padding:8px 0}
.item>.sm{margin:2px -10px 0 -10px}.item .meta{grid-column:2/4;display:flex;gap:8px;align-items:center;flex-wrap:wrap;padding:2px 0 8px}.meta p{flex-basis:100%}
.tick{display:grid;place-items:center;width:36px;height:36px;margin:0 -8px;cursor:pointer}.tick input{appearance:auto;width:18px;height:18px;margin:0;accent-color:var(--primary)}
.sent{padding:10px 0 4px;border-top-width:1px}.sent:first-child{border-top-width:0}.sent>.hint{display:inline-block;margin-right:12px}.sent li{display:flex;justify-content:space-between;align-items:center;gap:12px;overflow-wrap:anywhere}.sent li p{padding:6px 0}.sent button{flex:none;margin-right:-10px}
.empty{color:var(--dim);padding:40px 12px;text-align:center}
.group{font-size:13px;font-weight:600;padding:20px 0 2px}
.body>.err,.body>.calm{padding-top:12px}
[hidden]{display:none!important}
@media(max-width:600px){
button,.button{height:44px}.icon,.sm.icon{width:44px;height:44px}.sm,.opts button{height:44px}.go{height:auto;min-height:44px}
.bar{max-width:calc(100vw - 12px)}.bar button{padding:0 11px}.bar i{display:none}
a.hint{min-height:44px;line-height:44px}summary{min-height:44px;padding-top:12px}.check{min-height:44px}
.tick{width:44px;height:44px;margin:0 -10px 0 -14px}.item>p{padding:11px 0}
.pop{left:0;right:0;bottom:0;width:auto;border-radius:18px 18px 0 0;border-width:1px 0 0;padding:18px 16px max(20px,env(safe-area-inset-bottom))}
.sheet{inset:auto 0 0;width:100%;height:86vh;height:86dvh;border-left-width:0;border-radius:18px 18px 0 0}.sheet footer .primary{height:44px}
.popped .bar,.popped .toast{display:none}
}
/* Zoomed in a long way, or a phone on its side: a fixed top and bottom would leave nothing between them. */
@media(max-height:460px){.sheet{height:100%;border-radius:0;overflow:auto}.sheet[open]{display:block}.sheet .body{overflow:visible}}
@media(prefers-reduced-motion:reduce){*{transition:none!important;animation:none!important;scroll-behavior:auto!important}}
@media(forced-colors:active){
.hover{outline-color:GrayText}.sel{outline:3px solid Highlight}
button,.button,.count,.float,.sheet{border:1px solid ButtonBorder}[aria-pressed=true]{outline:2px solid Highlight}[aria-disabled=true]{color:GrayText}[aria-invalid=true]{border-color:Mark}
}
`
