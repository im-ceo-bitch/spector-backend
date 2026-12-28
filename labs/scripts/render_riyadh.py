"""Render small, themeable Riyadh road context raster backgrounds.
python render_riyadh.py saudi_arabia.osm.pbf output_directory
Dependencies: Python 3.12, osmium 4.4.0, Pillow 13.0.0 (WebP); offline.
Source OSM data © OpenStreetMap contributors (ODbL 1.0), via OSM France.
https://download.openstreetmap.fr/extracts/asia/saudi_arabia.osm.pbf
Extract timestamp 2026-12-27T00:34:50Z, replication sequence 7432463.
"""
import hashlib
import math
import sys
from collections import defaultdict
from pathlib import Path

import osmium
from PIL import Image, ImageDraw

PIN = '3231e2157765a9eccea2218ef9c846a9f1c33c69e62a93eaf2e1d8f77e5ea120'
WEST, SOUTH, EAST, NORTH = 46.26, 24.52, 47.14, 25.05
W, H = 1800, 1194
SS = 2


def merc(lat):
    return math.asinh(math.tan(math.radians(lat)))


def project(x, y):
    return round(SS * W * (x - WEST) / (EAST - WEST)), round(SS * H * (merc(NORTH) - merc(y)) / (merc(NORTH) - merc(SOUTH)))


def gather(src):
    out = defaultdict(list)
    elevated = {'motorway','trunk','primary'}
    local = {'unclassified','residential','living_street'}
    kinds = elevated | local | {'secondary','tertiary'}
    matches = (osmium.FileProcessor(str(src)).with_locations('sparse_mem_array')
               .with_filter(osmium.filter.EntityFilter(osmium.osm.WAY))
               .with_filter(osmium.filter.KeyFilter('highway','landuse','leisure','natural','aeroway')))
    for way in matches:
        hw = way.tags.get('highway','')
        if hw in kinds:
            key = 'major' if hw in elevated else 'minor' if hw in local else hw
        elif hw.endswith('_link'):
            key = 'link'
        elif way.tags.get('aeroway') == 'runway':
            key = 'runway'
        elif way.is_closed() and (way.tags.get('landuse') in ('grass','forest','recreation_ground')
              or way.tags.get('leisure') in ('park','garden','golf_course')
              or way.tags.get('natural') == 'wood'):
            key = 'green'
        else:
            continue
        if not way.nodes or not way.nodes[0].location.valid():
            continue
        first = way.nodes[0]
        if not (WEST-.15 <= first.lon <= EAST+.15 and SOUTH-.15 <= first.lat <= NORTH+.15):
            continue
        xy = [project(n.lon,n.lat) for n in way.nodes if n.location.valid()]
        if len(xy) < 2 or not any(-15 <= x <= W*SS+15 and -15 <= y <= H*SS+15 for x,y in xy):
            continue
        out[key].append(xy)
    return out


def paint(lines, dark, dst):
    bg, park, local, tertiary, outline, secondary, primary, runway = (
        ('#22252C','#243D38','#383F4A','#40454E','#22252C','#555C69','#737E8C','#4E535C')
        if dark else
        ('#E2E6EA','#C3DECB','#FBFCFD','#FFFFFF','#B7C1CB','#FCFDFE','#FFFFFF','#D5D9E0'))
    image = Image.new('RGB',(W*SS,H*SS),bg)
    pen = ImageDraw.Draw(image)
    for ring in lines['green']:
        if len(ring)>=3:
            pen.polygon(ring, fill=park)
    def roads(kind, color, w):
        for line in lines[kind]:
            pen.line(line, fill=color, width=w, joint='curve')
    roads('runway',runway,10)
    roads('minor',local,1)
    roads('tertiary',tertiary,2)
    roads('secondary',outline,7)
    roads('link',outline,4)
    roads('major',outline,11)
    roads('secondary',secondary,4)
    roads('link',secondary,2)
    roads('major',primary,7)
    image.resize((W,H),Image.Resampling.LANCZOS).save(dst,format='WEBP',lossless=True,method=5)


if __name__ == '__main__':
    src, out = map(Path,sys.argv[1:])
    with src.open('rb') as f:
        if hashlib.file_digest(f,'sha256').hexdigest() != PIN:
            raise ValueError('Update data snapshot and provenance first')
    out.mkdir(exist_ok=True)
    layers = gather(src)
    print({k:len(v) for k,v in layers.items()}, flush=True)
    for theme in ('light','dark'):
        paint(layers, theme=='dark', out / f'riyadh-{theme}.webp')
