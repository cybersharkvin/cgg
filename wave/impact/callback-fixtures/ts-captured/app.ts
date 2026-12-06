function produce() { return "input"; }
function collect(x:string) {}
function deliver(cb: (v:string)=>void, a:string) { cb(a); }
function entry() {
  const held = produce(); deliver(_ => collect(held), "plain");
}
entry();
