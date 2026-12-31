/** shadcn's default neutral theme. The page's own colors never leak in, and these never leak out. */
export const css = `
:host{all:initial;color-scheme:light;--bg:light-dark(oklch(1 0 0),oklch(.145 0 0));--fg:light-dark(oklch(.145 0 0),oklch(.985 0 0));--pop:light-dark(oklch(1 0 0),oklch(.205 0 0));--primary:light-dark(oklch(.205 0 0),oklch(.922 0 0));--on-primary:light-dark(oklch(.985 0 0),oklch(.205 0 0));--muted:light-dark(oklch(.97 0 0),oklch(.269 0 0));--dim:light-dark(oklch(.5 0 0),oklch(.708 0 0));--border:light-dark(oklch(.922 0 0),oklch(1 0 0/12%));--input:light-dark(oklch(.87 0 0),oklch(1 0 0/20%));--err:light-dark(oklch(.52 .21 27),oklch(.75 .16 22));--float:0 10px 30px -8px rgb(0 0 0/.25),0 2px 6px rgb(0 0 0/.08)}
:host([data-dark]){color-scheme:dark}
*{box-sizing:border-box;min-width:0;border:0 solid var(--border)}
.root{font:14px/1.5 Geist,Inter,system-ui,sans-serif;color:var(--fg);-webkit-font-smoothing:antialiased;text-align:left}
h3,p,ul,ol{margin:0;padding:0;list-style:none;font-size:inherit;font-weight:400}h3{font-weight:600;line-height:20px}
svg{width:16px;height:16px;flex:none;fill:none;stroke:currentColor;stroke-width:1.75;stroke-linecap:round;stroke-linejoin:round}
button,.button{font:500 14px/20px Geist,Inter,system-ui,sans-serif;color:inherit;background:none;display:inline-flex;align-items:center;justify-content:center;gap:8px;height:36px;padding:0 14px;border-radius:8px;cursor:pointer;white-space:nowrap;text-decoration:none;touch-action:manipulation;-webkit-tap-highlight-color:transparent}
button:hover{background:var(--muted)}button:disabled,.button[aria-disabled=true]{opacity:.5;pointer-events:none}
:focus-visible{outline:2px solid var(--fg);outline-offset:2px}
.primary,.primary:hover{background:var(--primary);color:var(--on-primary)}.primary:hover{opacity:.9}
.outline{border-width:1px;background:var(--bg)}.icon{width:36px;padding:0}.sm{height:32px;padding:0 10px;font-size:13px}.sm.icon{width:32px;padding:0}.quiet,.hint,.look{color:var(--dim)}
.hint{font-size:12px}.err{color:var(--err)}
.box{position:fixed;pointer-events:none;border-radius:6px;z-index:1}
.hover{outline:1.5px solid var(--dim);outline-offset:3px}.sel{outline:2px solid var(--fg);outline-offset:3px;box-shadow:0 0 0 3px var(--bg)}
.float{position:fixed;background:var(--pop);border-width:1px;border-radius:14px;box-shadow:var(--float)}
.bar{left:50%;bottom:max(20px,env(safe-area-inset-bottom));transform:translateX(-50%);display:flex;align-items:center;gap:2px;padding:5px;z-index:2}
.bar i{width:1px;height:20px;background:var(--border);margin:0 4px}
.count{min-width:20px;height:20px;padding:0 5px;border-radius:999px;background:var(--primary);color:var(--on-primary);font-size:12px;display:inline-grid;place-items:center}
.toast{left:50%;bottom:calc(max(20px,env(safe-area-inset-bottom)) + 56px);transform:translateX(-50%);display:flex;align-items:center;gap:2px;padding:5px 5px 5px 14px;min-height:44px;z-index:2;max-width:calc(100vw - 24px);width:max-content}
.toast button,.toast .button{flex:none}.toast span{margin-right:9px;overflow:hidden;text-overflow:ellipsis;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical}
.pop{width:320px;padding:14px;z-index:3;max-height:min(480px,calc(100vh - 24px));overflow:auto;overscroll-behavior:contain}
.pop p{color:var(--dim);margin-top:4px}
.top{display:flex;align-items:center;justify-content:space-between;margin:-6px -6px 6px 0}
label{display:block}label>.hint{display:block;margin-bottom:4px}label+label,label+.data,.data+label{margin-top:10px}
textarea{font:16px/1.5 Geist,Inter,system-ui,sans-serif;color:inherit;background:var(--bg);border:1px solid var(--input);border-radius:8px;width:100%;padding:7px 11px;display:block;resize:none;overflow:hidden}
.data{border:1px dashed var(--input);border-radius:8px;padding:7px 11px;color:var(--dim);overflow-wrap:anywhere}
.row{display:flex;flex-wrap:wrap;gap:8px;margin-top:12px;align-items:center}.end{justify-content:flex-end}.more{border-top-width:1px;padding-top:12px}.more button{width:100%}
details{margin-top:12px;border-top-width:1px;padding-top:4px}summary{cursor:pointer;font-size:13px;color:var(--dim);min-height:32px;padding-top:7px}
fieldset{margin:0 0 12px;padding:0}legend{padding:0;font-size:12px;color:var(--dim);margin-bottom:4px}
.opts{display:flex;flex-wrap:wrap;gap:6px}.opts button{height:32px;padding:0 10px;font-size:13px;font-weight:400;border-width:1px}.opts [aria-pressed=true]{background:var(--primary);color:var(--on-primary)}
.shade{position:fixed;inset:0;background:rgb(0 0 0/.4);z-index:4}
.sheet{position:fixed;inset:0 0 0 auto;width:400px;max-width:100vw;background:var(--bg);border-left-width:1px;z-index:5;display:flex;flex-direction:column;box-shadow:var(--float)}
.sheet header{display:flex;justify-content:space-between;align-items:center;padding:12px 12px 12px 20px;border-bottom-width:1px}
.sheet .body{flex:1;overflow:auto;padding:6px 20px;overscroll-behavior:contain}
.sheet footer{padding:14px 20px max(14px,env(safe-area-inset-bottom));border-top-width:1px}.sheet footer .primary{width:100%;height:40px;margin-top:10px}
.item{display:grid;grid-template-columns:20px minmax(0,1fr) auto;gap:4px 10px;padding:14px 0;border-top-width:1px;align-items:start}.item:first-child{border-top-width:0}
.item input{appearance:auto;width:18px;height:18px;margin:1px 0 0;accent-color:var(--primary)}.item label{overflow-wrap:anywhere}.item .acts{display:flex;margin:-6px -8px 0 0}.item .meta{grid-column:2/4;display:flex;gap:8px;align-items:center;flex-wrap:wrap}
.empty{color:var(--dim);padding:40px 12px;text-align:center}
.group{font-size:12px;color:var(--dim);padding:16px 0 0}
[hidden]{display:none!important}
@media(max-width:600px){
button,.button{height:44px}.icon,.sm.icon{width:44px;height:44px}.sm,.opts button{height:44px}
.pop{left:0!important;right:0;top:auto!important;bottom:var(--kb,0px);width:auto;border-radius:18px 18px 0 0;border-width:1px 0 0;padding:18px 16px max(20px,env(safe-area-inset-bottom));max-height:62vh}
.sheet{inset:auto 0 0;width:auto;height:86vh;border-left-width:0;border-radius:18px 18px 0 0}.sheet footer .primary{height:44px}
.popped .bar,.popped .toast{display:none}
}
`
