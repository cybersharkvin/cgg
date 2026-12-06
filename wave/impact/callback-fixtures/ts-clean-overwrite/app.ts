function produce() { return "input"; }
function collect(x:string) {}
function deliver(cb: (v:string)=>void, v:string) { cb(v); }
function entry() {
  deliver(v => { v = "plain"; collect(v); }, produce());
}
entry();
