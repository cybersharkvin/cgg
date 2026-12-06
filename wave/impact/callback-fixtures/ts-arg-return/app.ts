function produce() { return "input"; }
function collect(x:string) {}
function deliver(cb: (v:string)=>string, a:string) { return cb(a); }
function entry() {
  collect(deliver(v => v, produce()));
}
entry();
