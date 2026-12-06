import { trim } from './util.js';

function parse5(raw) {
  const clean = trim(raw);
  return split5(clean);
}

function split5(text) {
  return text.length ? text.split(',') : [];
}

export function run5(input) {
  return parse5(input).map((p) => p.trim());
}
