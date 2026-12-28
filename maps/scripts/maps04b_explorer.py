#!/usr/bin/env python3
"""Package local engineering inputs as an offline Spector map viewer."""
import argparse
import json
import re
from pathlib import Path
import tempfile

from maps04b_route_example import example
from maps04b_web_data import build_data
from maps04b_web_index import create_index
from maps04b_web_runtime import build_runtime

WEB = Path(__file__).resolve().parents[1] / 'web'


def prepare(cities, overview, compact, places=None):
    data = build_data(cities, overview, compact=compact)
    for key, item in data['regions'].items():
        item['index'] = create_index(key, cities, overview, item['bounds'])
        if key != 'sa-national':
            if places:
                from maps05b_package import attach
                attach(item, key, cities, places, compact)
            coverage = json.loads((cities / key / 'reports/glyph-coverage.json').read_bytes())
            if not coverage['coverage_pass'] or coverage['archive_sha256'] != item['archive_sha256']:
                raise ValueError('glyph coverage is missing or stale')
            if not compact:
                item['route'] = example(cities / key)
            if not all(s['metadata']['spector:style_revision'] == 'spector-regional-04.2'
                       for s in item['styles'].values()):
                raise ValueError('expected premium regional styles')
        print(f'{key}: {len(item["tiles"])} tiles / {len(item["index"])} search rows', flush=True)
    return data


def safe_json(value):
    return json.dumps(value, ensure_ascii=True, allow_nan=False, separators=(',', ':')).replace('<',r'\u003c')


def navigation_snapshot(path, payload):
    """Check release identity before embedding; the viewer validates each replay payload."""
    if payload.get('compact') or not path.is_file() or path.is_symlink() or path.stat().st_size > 32 * 1024**2:
        raise ValueError('navigation requires full maps and a bounded scenario file')
    data = json.loads(path.read_bytes())
    if not isinstance(data, dict) or data.get('schema') != 1 or not isinstance(data.get('scenarios'), list):
        raise ValueError('unexpected navigation schema')
    cities = {'uz-tashkent', 'sa-riyadh-ruh'}
    seen = set()
    for replay in data['scenarios']:
        region, name = replay['region'], replay['id']
        if (region not in cities or name not in {'airport', 'city', 'detour'}
                or (region, name) in seen or not replay['routes'] or not replay['frames']
                or replay['graph_sha256'] != payload['regions'][region]['route']['graph_sha256']):
            raise ValueError('invalid, duplicate or unpinned navigation scenario')
        seen.add((region, name))
    if {region for region, _ in seen} != cities:
        raise ValueError('expected navigation scenarios for both cities')
    return data


def assemble(payload, deps, licenses, output, lab=False, navigation=None):
    if output.exists() or output.is_symlink():
        raise ValueError('select a new destination')
    payload['notices'] = '\n\n'.join((licenses / k).read_text(encoding='utf-8')
                                     for k in ('NOTO-CORE-LICENSE','NOTO-CJK-LICENSE'))
    ui = (WEB / 'explorer.html').read_text(encoding='utf-8')
    js = '\n'.join((WEB / name).read_text(encoding='utf-8') for name in ('places.js', 'explorer.js'))
    if lab:
        if payload.get('compact') or not all(region.get('cards') for key, region in payload['regions'].items()
                                              if key != 'sa-national'):
            raise ValueError('Lab requires a complete places snapshot')
        bridge = (WEB / 'lab-bridge.js').read_text(encoding='utf-8')
        if js.count('  initControls();updateCamera();') != 1:
            raise ValueError('expected a single map initializer')
        js = bridge + '\n' + js.replace('  initControls();updateCamera();',
                                      '  initControls();updateCamera();attachMapLab();')
    if navigation is not None:
        payload = dict(payload, navigation=navigation_snapshot(Path(navigation), payload))
        nav = (WEB / 'navigation.html').read_text(encoding='utf-8')
        css = (WEB / 'navigation.css').read_text(encoding='utf-8')
        script = (WEB / 'navigation.js').read_text(encoding='utf-8')
        anchor = '<button class="card" id="route"'
        init = '  initControls();updateCamera();'
        if ui.count(anchor) != 1 or js.count(init) != 1:
            raise ValueError('expected navigation anchors')
        ui = ui.replace('Spector Maps · Адреса и места', 'Spector Maps · Маршруты')
        ui = ui.replace('</style>', css + '\n</style>').replace(anchor, nav + '\n' + anchor)
        js = script + '\n' + js.replace(init, init + 'mountNavigation();')
    if '</script' in js.lower():
        raise ValueError('unexpected script terminator')
    ui = ui.replace('/* SPECTOR_APP */', js)
    start, end = ui.split('<!-- SPECTOR_DATA -->')
    runtime = build_runtime(deps)
    if navigation is not None:
        # The loopback host permits blob scripts. Keep the same verified RTL
        # module bytes and module suffix for both the display and map worker.
        runtime, count = re.subn(
            r"'data:text/javascript;base64,([A-Za-z0-9+/=]+)#rtl\.mjs'",
            r"((encoded)=>location.protocol==='http:' ? moduleURL(encoded)+'#rtl.mjs' : "
            r"'data:text/javascript;base64,'+encoded+'#rtl.mjs')('\1')", runtime)
        if count != 1:
            raise ValueError('expected one pinned RTL module')
    output.parent.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        tmpfile = Path(tmp) / 'map.html'
        with tmpfile.open('w', encoding='utf-8') as stream:
            stream.write(start.replace('<!-- SPECTOR_RUNTIME -->', runtime))
            stream.write('<script id="snapshot" type="application/json">')
            stream.write(safe_json(payload))
            stream.write('</script>')
            stream.write(end)
        tmpfile.rename(output)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for option in ['cities','overview','deps','licenses','output']:
        p.add_argument('--'+option, type=Path, required=True)
    p.add_argument('--places', type=Path, help='validated city card and footprint directories')
    p.add_argument('--compact', action='store_true')
    p.add_argument('--lab', action='store_true', help='enable the sandboxed Mobility Lab QA bridge')
    p.add_argument('--navigation', type=Path, help='pinned Rust navigation replay scenarios')
    args = p.parse_args()
    assemble(prepare(args.cities, args.overview, args.compact, args.places), args.deps, args.licenses, args.output,
             lab=args.lab, navigation=args.navigation)


if __name__ == '__main__':
    main()
