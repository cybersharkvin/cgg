import { trim } from './util.js';

function parse0(raw) {
  const clean = trim(raw);
  return split0(clean);
}

function split0(text) {
  return text.length ? text.split(',') : [];
}

export function run0(input) {
  return parse0(input).map((p) => p.trim());
}
