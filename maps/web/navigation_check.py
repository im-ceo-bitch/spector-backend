#!/usr/bin/env python3
"""Check the private Spector navigation viewer using software-rendered Chromium."""
import argparse
import hashlib
import json
from pathlib import Path

from playwright.sync_api import sync_playwright


def require(condition, message):
    if not condition:
        raise ValueError(message)


def review(viewer, port, chromium):
    errors, requests, cases = [], [], []
    address = f'http://127.0.0.1:{port}/' if port else viewer.resolve().as_uri()
    with sync_playwright() as playwright:
        options = {'executable_path': str(chromium)} if chromium else {}
        browser = playwright.chromium.launch(**options, args=[
            '--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader',
            '--disable-dev-shm-usage', '--disable-background-networking'])
        page = browser.new_page(offline=not port, viewport={'width': 1360, 'height': 800})
        page.set_default_timeout(45000)
        page.on('pageerror', lambda e: errors.append(e.name))
        page.on('request', lambda r: requests.append(r.url) if r.url.startswith('http') else None)
        page.goto(address)

        def loaded():
            page.wait_for_function('() => map?.loaded() && !map.isMoving() && byId("boot").hidden')
            require(page.is_hidden('#error'), 'map error')

        loaded()
        require(page.is_visible('#navBuild') == bool(port), 'incorrect server mode')
        for region in ('uz-tashkent', 'sa-riyadh-ruh'):
            page.evaluate('id => switchCity(id)', region)
            loaded()
            page.click('#navOpen')
            for scenario in ('city', 'airport', 'detour'):
                page.select_option('#navScenario', scenario)
                loaded()
                require(page.evaluate('() => Boolean(map.getLayer("nav-main"))'), 'missing route line')
                require(page.is_visible('#navPlay'), 'missing replay controls')
                page.click('#navNext')
                page.click('#navPlay')
                page.wait_for_function('() => Number(byId("navSeek").value) > 2')
                page.click('#navPlay')
                if scenario == 'city':
                    page.click('#navDetails summary')
                    require(page.is_visible('#navAlt') and page.is_visible('#navOffset'), 'missing alternative or access')
                    page.click('#navDetails summary')
                if scenario == 'detour':
                    page.click('#navJump')
                    require('перестроен' in page.inner_text('#navTurn'), 'expected replan')
                    page.click('#navJump')
                    require('Вне маршрута' in page.inner_text('#navTurn'), 'expected deviation')
                page.focus('#navSeek')
                page.keyboard.press('End')
                require('Конец пути' in page.inner_text('#navTurn'), 'expected arrival')
                cases.append([region, scenario])
            page.click('#navClose')
            page.set_viewport_size({'width': 390, 'height': 844})
            page.click('#theme')
            loaded()
            page.click('#navOpen')
            loaded()
            require(page.evaluate('''() => {
                const card = byId('navTray'), area = card.getBoundingClientRect();
                const points = [...document.querySelectorAll('.navStop')];
                return card.scrollWidth<=card.clientWidth && card.scrollHeight<=card.clientHeight &&
                  points.length === 2 && points.every(p => {
                    const b=p.getBoundingClientRect();
                    return b.left>=0 && b.right<=innerWidth && b.bottom<=area.top &&
                           b.top>=byId('header').getBoundingClientRect().bottom;
                  });
            }'''), 'mobile route or panel obscured')
            page.click('#navClose')
            if port:
                query = 'Fidoiylar 29' if region == 'uz-tashkent' else 'Amr Bin Umaia Azzamri Road 7054'
                page.fill('#query', query)
                page.press('#query', 'Enter')
                page.locator('#doors button').first.click()
                source = page.evaluate('() => marker.getLngLat().toArray()')
                page.click('#navFrom')
                page.evaluate('''() => {
                  const trip=doc.navigation.scenarios.find(s=>s.region===selected&&s.id==='airport');
                  showInfo('Б','Проверка','',trip.destination);
                }''')
                page.click('#navTo')
                with page.expect_response(address + 'route') as event:
                    page.click('#navCalc')
                response = event.value
                require(response.request.post_data_json['origin'] == source, 'selected entrance changed')
                require(response.status == 200, 'custom route unavailable')
                page.wait_for_selector('#navRide')
                require(page.input_value('#navScenario') == 'custom', 'custom route was not accepted')
                page.click('#navClose')
        page.evaluate('() => switchCity("sa-national")')
        loaded()
        require(not page.is_visible('#navOpen') and not page.is_visible('#navBuild'), 'national routing active')
        require(not errors, 'browser error')
        expected = [address, address + 'route', address + 'route'] if port else []
        require(requests == expected, 'unexpected browser requests')
        version = browser.version
        browser.close()
    return dict(browser=version, cases=cases, phone_width=390, http_requests=len(requests),
                custom_routes=2 if port else 0, errors=errors)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument('--viewer', type=Path, help='standalone offline HTML')
    mode.add_argument('--port', type=int, help='local Spector navigation example on 127.0.0.1')
    parser.add_argument('--chromium', type=Path)
    parser.add_argument('--report', type=Path, required=True)
    args = parser.parse_args()
    require(args.port is None or 0 < args.port < 65536, 'invalid port')
    report = review(args.viewer, args.port, args.chromium)
    if args.viewer:
        with args.viewer.open('rb') as source:
            report['sha256'] = hashlib.file_digest(source, 'sha256').hexdigest()
    with args.report.open('x', encoding='utf-8') as out:
        json.dump(report, out, indent=2)
        out.write('\n')
