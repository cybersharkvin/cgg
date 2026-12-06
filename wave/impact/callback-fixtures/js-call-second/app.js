function produce() { return "input"; }
function collect(x) {}
function deliver(cb, a, b) { cb(b, a); }
function entry() {
  deliver((x,y) => collect(y), produce(), "plain");
}
entry();
