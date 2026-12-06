import { trim } from './util.js';

function parse1(raw) {
  const clean = trim(raw);
  return split1(clean);
}

function split1(text) {
  return text.length ? text.split(',') : [];
}

export function run1(input) {
  return parse1(input).map((p) => p.trim());
}
