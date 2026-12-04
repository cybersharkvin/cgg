#!/usr/bin/env python3
"""Execute each probe for both flag values, observing concrete source sentinel at sinks."""
import asyncio
import inspect
import json
import warnings
from pathlib import Path
import sys
HERE = Path(__file__).resolve().parent
rows = []
for spec in json.loads((HERE / (sys.argv[1] if len(sys.argv) > 1 else 'manifest.json')).read_text()):
    observations = []
    errors = []
    for flag in (False, True):
        ns = {}
        exec(compile((HERE / spec['file']).read_text(), spec['file'], 'exec'), ns)
        ns['sink'] = lambda x: observations.append(str(x))
        try:
            result = ns['entry'](flag)
            if inspect.isawaitable(result):
                asyncio.run(result)
        except Exception as e:
            errors.append(f'{type(e).__name__}: {e}')
    observed = any('__ASTRA_TAINT__' in x for x in observations)
    ok = observed == bool(spec['want']) and not errors
    rows.append(dict(name=spec['name'], expected=bool(spec['want']), observed=observed,
                     observations=observations, errors=errors, **{'pass': ok}))
    if not ok:
        print('FAIL', rows[-1])
(HERE / ('oracle-followup.json' if len(sys.argv) > 1 else 'oracle-results.json')).write_text(json.dumps(rows, indent=2) + '\n')
print(f'Python oracle: {sum(r["pass"] for r in rows)}/{len(rows)} expectations confirmed; both flag values executed')
