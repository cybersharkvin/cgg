import { trim } from './util.js';

function parse3(raw) {
  const clean = trim(raw);
  return split3(clean);
}

function split3(text) {
  return text.length ? text.split(',') : [];
}

export function run3(input) {
  return parse3(input).map((p) => p.trim());
}
