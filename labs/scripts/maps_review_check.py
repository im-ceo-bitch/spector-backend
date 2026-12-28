#!/usr/bin/env python3
"""Exercise the packaged Map review file in an offline software-rendered Chromium."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import time

from playwright.sync_api import sync_playwright

LAB = Path(__file__).resolve().parents[1] / 'spector-mobility-lab'


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def review(source, chromium=None, fixtures=None):
    host = (LAB / 'maps-host.html').read_text(encoding='utf-8')
    expected = re.search(r"const pinned='([a-f0-9]{64})'", host).group(1)
    requests, errors = [], []
    with sync_playwright() as p:
        options = {'executable_path': str(chromium)} if chromium else {}
        browser = p.chromium.launch(**options, args=[
            '--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader',
            '--disable-dev-shm-usage', '--disable-background-networking'])
        page = browser.new_page(offline=True, accept_downloads=True,
                                viewport={'width': 1420, 'height': 970})
        page.set_default_timeout(75000)
        page.on('request', lambda r: requests.append(r.url.split(':')[0])
                if r.url.startswith(('http:', 'https:')) else None)
        page.on('pageerror', lambda _: errors.append('pageerror'))
        page.on('console', lambda m: errors.append('console') if m.type == 'error' else None)
        start = time.monotonic()
        page.goto(source.resolve().as_uri(), wait_until='domcontentloaded')
        page.locator('#mapsTools').wait_for()
        seconds = round(time.monotonic() - start, 2)
        require(len(page.frames) == 3, 'unexpected frame tree')
        viewer = page.frames[-1]
        require(viewer.url.startswith('blob:null/'), 'viewer is not in an opaque frame')

        def query(value, number):
            viewer.fill('#query', value)
            viewer.press('#query', 'Enter')
            page.wait_for_function("n => document.getElementById('mapsName').textContent.includes(n)",
                                   arg=number)

        query('Fidoiylar 29', '29')
        page.fill('#mapsNote', 'Offline smoke test')
        page.click('#mapsSave')
        page.wait_for_function("() => document.getElementById('mapsCount').textContent === '1'")
        viewer.click('#doors button')
        page.wait_for_function("() => document.getElementById('mapsCoords').textContent.includes('69.361980')")
        page.fill('#mapsNote', 'Door identity check')
        page.click('#mapsSave')
        page.wait_for_function("() => document.getElementById('mapsCount').textContent === '2'")
        count = 2
        for region in ('uz-tashkent', 'sa-riyadh-ruh', 'sa-national') if fixtures else ():
            # Accept only local, purpose-built QA fixtures. Do not persist notes in the report.
            sample = fixtures / f'sample-{region}.json'
            require(sample.is_file() and not sample.is_symlink() and sample.stat().st_size <= 524288,
                    'expected a small test fixture')
            count += 1
            page.set_input_files('#mapsImportFile', str(sample))
            page.wait_for_function("n => Number(document.getElementById('mapsCount').textContent) === n",
                                   arg=count)
        with page.expect_download() as exported:
            page.click('#mapsExport')
        data = json.loads(exported.value.path().read_bytes())
        require(data['schema'] == 'spector.maps.observations.v1'
                and len(data['observations']) == count
                and data['observations'][0]['selection']['id'] == 'relation:13068899',
                'incorrect observation export')
        require(data['observations'][1]['selection']['id']=='node:8990335511', 'wrong doorway identity')
        if fixtures:
            require(all(row['source'] == 'ios' for row in data['observations'][2:]),
                    'iOS provenance lost')
        page.select_option('#mapsRegion', 'sa-riyadh-ruh')
        viewer.wait_for_function("() => selected === 'sa-riyadh-ruh' && map.loaded()")
        page.select_option('#mapsTheme', 'dark')
        viewer.wait_for_function("() => dark && map.loaded()")
        query('Amr Bin Umaia Azzamri Road 7054', '7054')
        page.select_option('#lang', 'ar')
        page.set_viewport_size({'width': 390, 'height': 844})
        require(page.evaluate("document.documentElement.dir === 'rtl' && "
                              "document.documentElement.scrollWidth <= innerWidth"),
                'narrow RTL overflow')
        page.select_option('#lang', 'en')
        page.select_option('#mapsRegion', 'sa-national')
        viewer.wait_for_function("() => selected === 'sa-national' && map.loaded()")
        page.locator('#mapsList .map-note-locate').last.click()
        viewer.wait_for_function("() => selected==='uz-tashkent' && marker && map.loaded() && !map.isMoving()")
        require(viewer.evaluate('() => Math.abs(marker.getLngLat().lng - 69.3620807)<0.000001'),
                'wrong observation coordinates')
        with page.expect_download() as extracted:
            page.click('#extract')
        require(digest(extracted.value.path()) == expected, 'extracted viewer does not match release')
        version = browser.version
        browser.close()
        require(not requests and not errors, 'unexpected web request or browser error')
    return dict(sha256=digest(source), browser=version, load_seconds=seconds, errors=errors,
                requests=requests, notes=count, regions=3, phone_width=390, extracted_sha256=expected)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('--chromium', type=Path)
    parser.add_argument('--report', type=Path, required=True)
    parser.add_argument('--fixtures', type=Path, help='directory with one Swift sample-<region>.json each')
    args = parser.parse_args()
    result = review(args.source, args.chromium, args.fixtures)
    with args.report.open('x', encoding='utf-8') as out:
        json.dump(result, out, indent=2)
        out.write('\n')
