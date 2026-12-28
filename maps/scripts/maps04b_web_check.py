#!/usr/bin/env python3
"""Offline acceptance checks on the actual standalone city/overview HTML."""
import argparse
import json
from pathlib import Path
import time

from playwright.sync_api import sync_playwright

from maps18_city import require, sha


def run(source, binary):
    errors, network, checks = [], [], {}
    with sync_playwright() as p:
        opts = {"executable_path": str(binary)} if binary else {}
        browser = p.chromium.launch(**opts, args=["--use-gl=angle", "--use-angle=swiftshader",
                   "--enable-unsafe-swiftshader", "--disable-dev-shm-usage", "--disable-background-networking"])
        page = browser.new_page(offline=True, viewport={"width": 1220, "height": 785}, device_scale_factor=1)
        page.on("request", lambda r: network.append(r.url[:120]) if r.url.startswith(("http:", "https:")) else None)
        page.on("pageerror", lambda e: errors.append(str(e)[:250]))
        page.on("console", lambda e: errors.append(e.text[:250]) if e.type == "error" else None)
        page.set_default_timeout(45_000)
        started = time.monotonic()
        page.goto(source.resolve().as_uri(), wait_until="domcontentloaded")

        def check(name):
            page.wait_for_function("""() => typeof map !== "undefined" && map && ready && map.loaded()
                && !map.isMoving() && byId('boot').hidden""")
            page.wait_for_timeout(200)
            snapshot = page.evaluate("""() => {
              const features=map.queryRenderedFeatures();
              const count=id=>features.filter(f=>f.layer.id===id).length;
              return {region:selected, locale:locale(), dark, zoom:map.getZoom(),
                   roadLabels:count('road-labels'), houses:count('house-numbers'),
                   buildings:count('buildings'), trip:count('trip'), pitch:map.getPitch(),
                   rendered:features.length, rtl:gl.getRTLTextPluginStatus(),
                   width:innerWidth, horizontalOverflow:document.body.scrollWidth>innerWidth,
                   error:byId('error').textContent}
            }""")
            require(snapshot["rendered"] and not snapshot["error"] and not snapshot["horizontalOverflow"]
                    and snapshot["rtl"] == "loaded" and not errors and not network,
                    f"{name}: {snapshot}, {errors[:3]}, {network[:3]}")
            checks[name] = snapshot
            print(name, snapshot["rendered"], flush=True)
            return snapshot

        def click(selector):
            page.locator("#"+selector).click()

        def region(n):
            click("region")
            page.locator("#regionList button").nth(n).click()

        def trip(name):
            click("route")
            page.wait_for_timeout(750)
            r = check(name)
            require(r["trip"] and page.evaluate("""() => {
                const p=map.project(active().route.coordinates.at(-1));
                const box=byId('detail').getBoundingClientRect();
                return p.x>0 && p.y>0 && p.x<innerWidth && p.y<innerHeight
                 && (p.y < box.top-10 || p.x > box.right+10);
            }"""), f"trip endpoint obscured: {name}")

        first = check("tashkent")
        cold = round(time.monotonic()-started, 2)
        require(first["roadLabels"] and first["buildings"], "city failed")
        compact = page.evaluate("()=>doc.compact")
        page.evaluate("()=>{ map.jumpTo({zoom:17.7}); }")
        require(check("numbers")["houses"] > 0, "missing house labels")
        # Deliberately select a polygon away from the number's point and require
        # exact source identity, not a proximity-based assignment.
        if not compact:
            page.mouse.click(602, 478)
            require(page.locator("#name").inner_text() == "Дом 24", "wrong building at reference position")
            click("close")
        click("layers")
        click("toggle-addresses")
        require(check("without_numbers")["houses"] == 0, "number toggle")
        click("toggle-addresses")
        click("layers")
        click("theme")
        require(check("night")["dark"], "night mode")
        click("pitch")
        page.wait_for_timeout(600)
        require(check("tilt")["pitch"] > 40, "tilt")
        if not compact:
            trip("TAS")
        region(1)
        require(check("riyadh")["locale"] == "ar", "Arabic region")
        if not compact:
            trip("RUH")
        region(2)
        require(check("ksa")["region"] == "sa-national", "country mode")
        click("language")
        page.locator("#locales button").filter(has_text="English").click()
        check("english")
        page.fill("#query", "Jeddah")
        page.locator("#results button").first.wait_for()
        require("Jeddah" in page.locator("#results button").first.inner_text(), "English alias")
        page.keyboard.press("Enter")
        page.wait_for_timeout(690)
        require(check("jeddah")["zoom"] > 9, "country search")
        page.set_viewport_size({"width":390,"height":844})
        region(0)
        click("theme")
        check("narrow")
        if not compact:
            trip("narrow_TAS")
        click("about")
        require(page.locator("#info").is_visible() and "OpenStreetMap" in page.locator("#credit").inner_text(),
                "credits missing")
        click("dismiss")
        version = browser.version
        browser.close()
    return dict(filename=source.name, sha256=sha(source), size=source.stat().st_size,
                browser=version, software_renderer=True, cold_load_seconds=cold,
                http_requests=network, errors=errors, compact=compact, checks=checks)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("--chromium", type=Path)
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    report = run(args.source, args.chromium)
    args.report.write_text(json.dumps(report, indent=2)+"\n", encoding="utf-8")
