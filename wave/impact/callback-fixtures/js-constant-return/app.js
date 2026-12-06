function produce() { return "input"; }
function collect(x) {}
function deliver(cb, a, b) { cb(a); return b; }
function entry() {
  collect(deliver(x => x, produce(), "plain"));
}
entry();
