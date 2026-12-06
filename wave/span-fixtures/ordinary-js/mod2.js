import { trim } from './util.js';

function parse2(raw) {
  const clean = trim(raw);
  return split2(clean);
}

function split2(text) {
  return text.length ? text.split(',') : [];
}

export function run2(input) {
  return parse2(input).map((p) => p.trim());
}
