import { trim } from './util.js';

function parse4(raw) {
  const clean = trim(raw);
  return split4(clean);
}

function split4(text) {
  return text.length ? text.split(',') : [];
}

export function run4(input) {
  return parse4(input).map((p) => p.trim());
}
