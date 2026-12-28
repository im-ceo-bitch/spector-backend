#!/usr/bin/env python3
"""Exercise addresses, selections, entry pins and supplementary buildings offline."""
import argparse
import json
from pathlib import Path

from playwright.sync_api import sync_playwright
from maps18_city import require, sha


def run(source, binary, shots=None):
    errors, network, checks = [], [], {}
    with sync_playwright() as p:
        opts = {"executable_path": str(binary)} if binary else {}
        browser = p.chromium.launch(**opts, args=["--use-gl=angle", "--use-angle=swiftshader",
            "--enable-unsafe-swiftshader", "--disable-dev-shm-usage", "--disable-background-networking"])
        page = browser.new_page(offline=True, viewport={"width": 1220, "height": 785}, device_scale_factor=1)
        page.on("request", lambda r: network.append(r.url[:120]) if r.url.startswith(("http:", "https:")) else None)
        page.on("pageerror", lambda e: errors.append(str(e)[:250]))
        page.on("console", lambda e: errors.append(e.text[:250]) if e.type == "error" else None)
        page.set_default_timeout(55_000)
        page.goto(source.resolve().as_uri(), wait_until="domcontentloaded")

        def wait():
            page.wait_for_function("""()=>typeof map!=='undefined' && map && ready && map.loaded()
                       && !map.isMoving() && byId('boot').hidden""")
            page.wait_for_timeout(160)
            require(not network and not errors and page.locator("#error").is_hidden(), str((errors, network)))

        def snapshot(key, expected=None):
            wait()
            r = page.evaluate("""()=>{
              const detail=byId('detail'),m=map.project(marker.getLngLat()),b=detail.getBoundingClientRect();
              return {label:byId('name').textContent,description:byId('description').textContent,
                key:detail.dataset.key,doors:byId('doors').childElementCount,
                facts:byId('facts').childElementCount,source:byId('source').textContent,
                width:innerWidth,selected,withinScreen:b.top>0&&b.right<=innerWidth&&b.bottom<=innerHeight,
                overflows:detail.scrollWidth>detail.clientWidth,
                pinVisible:m.x>0&&m.y>0&&m.x<innerWidth&&m.y<innerHeight&&
                  (m.x>b.right||m.y<b.top)&&!document.elementFromPoint(m.x,m.y).closest('.card')};
            }""")
            print(key, r, flush=True)
            if shots:
                page.screenshot(path=str(shots / (key + ".png")))
            require(r["withinScreen"] and not r["overflows"] and r["pinVisible"], "layout error "+key)
            if expected:
                require(r["key"] == expected, "incorrect identity "+key)
            checks[key] = r
            return r

        def query(text):
            page.fill("#query", text)
            page.press("#query", "Enter")
            page.locator("#detail").wait_for()
            wait()

        def entry(key, site):
            page.locator("#doors button").first.click()
            r = snapshot(key, site)
            require(r["doors"] and "не проверены" in page.inner_text("#accessNote"), "unverified access claim")
            require(page.evaluate("""()=>{
              const e=active().cards.entrances[byId('detail').dataset.key][0],p=marker.getLngLat();
              return e[1]===p.lng&&e[2]===p.lat
            }"""), "entry coordinate mismatch")

        wait()
        page.click("#query")
        require(page.locator("#results button").count() >= 2, "no useful samples")
        query("Fidoiylar ko‘chasi 29")
        site = "relation:13068899"
        r = snapshot("address", site)
        require(r["doors"] == 1 and "29" in r["description"], "missing address")
        require(page.evaluate("""()=>map.queryRenderedFeatures({layers:['outline-building']})
              .some(f=>f.properties.osm_id===byId('detail').dataset.key)"""), "missing selected polygon")
        entry("entrance", site)
        require("возможный подъезд" in page.inner_text("#accessNote"), "lost road evidence")
        page.click("#around")
        page.locator("#neighbors button").first.wait_for()
        page.locator("#neighbors button").first.click()
        other = snapshot("nearby")
        require(other["key"] and other["key"] != site, "neighbor mistaken for selected site")
        query("Фидоийлар кўчаси 29")
        snapshot("cyrillic", site)
        query("Tuzel 1 mavzesi 37a")
        snapshot("suffix", "relation:10463661")
        require(page.evaluate("""()=>!addressMatches('Tuzel 1 mavzesi 37',directory())
                .some(v=>v.r.id==='relation:10463661')"""), "house suffix ignored")
        entry("entry_without_road", "relation:10463661")
        require("не найден в выборке" in page.inner_text("#accessNote"), "unexpected road evidence")
        query("Safar Hotel")
        card = snapshot("hotel", "000221d2-3c63-4320-9555-66e8ac43d8af")
        require(card["facts"] >= 3 and "Overture" in card["source"], "missing source information")
        page.click("#region")
        page.locator("#regionList button").nth(1).click()
        wait()
        require(page.is_hidden("#detail") and not page.input_value("#query"), "stale city selection")
        query("3135 Abdullah Alsahmi Street")
        text_match = snapshot("address_text", "056a6f23-34a7-40b6-b7f6-b41f896f25cd")
        require("3135" in text_match["description"] and "без проверки" in page.inner_text("#facts"),
                "free-text address promoted to house number")
        site = "way:330086856"
        query("Amr Bin Umaia Azzamri Road ٧٠٥٤")
        require(snapshot("riyadh_address", site)["doors"] == 2, "missing second entrance")
        entry("riyadh_entry", site)
        page.click("#close")
        page.evaluate("()=>map.jumpTo({center:[46.6908,24.7604],zoom:17.6})")
        wait()
        point = page.evaluate("""()=>{
          for(let y=250;y<560;y+=8)for(let x=500;x<820;x+=8){
            const f=map.queryRenderedFeatures([x,y]);
            if(f.some(l=>l.sourceLayer==='supplement')&&!f.some(l=>l.geometry.type==='Point'))return [x,y];
          }
        }""")
        require(point, "no supplemental polygon at reference location")
        page.mouse.click(*point)
        r = snapshot("supplement")
        require(not r["key"] and "Microsoft" in r["description"] and "Адрес не указан" in r["description"]
                and r["doors"] == r["facts"] == 0, "inferred facts on a machine-detected polygon")
        page.click("#close")
        page.click("#layers")
        page.click("#toggle-buildings")
        wait()
        require(page.evaluate("""()=>!map.queryRenderedFeatures().some(l=>l.sourceLayer==='supplement')"""),
                "supplementary buildings still visible")
        page.click("#toggle-buildings")
        page.click("#layers")
        page.set_viewport_size({"width":390,"height":844})
        page.click("#theme")
        wait()
        query("Pampa Grill")
        snapshot("narrow_business", "0073a194-5697-45c9-a8b5-48ca7ce2bfd7")
        query("Amr Bin Umaia Azzamri Road 7054")
        entry("narrow_entry", site)
        page.click("#region")
        page.locator("#regionList button").nth(2).click()
        wait()
        require(page.is_hidden("#detail") and not page.evaluate("()=>!!active().cards || !!map.getSource('footprints')"),
                "detail scope leaked beyond the pilot area")
        version = browser.version
        browser.close()
    return dict(filename=source.name, sha256=sha(source), browser=version,
                http_requests=network, errors=errors, checks=checks)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("--chromium", type=Path)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--shots", type=Path)
    args = parser.parse_args()
    report = run(args.source, args.chromium, args.shots)
    args.report.write_text(json.dumps(report, ensure_ascii=False, indent=2)+"\n", encoding="utf-8")
