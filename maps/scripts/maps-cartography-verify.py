#!/usr/bin/env python3
"""Independent protobuf wire validation of published glyphs and live XYZ samples.
No external HTTP, only operator-provided local origin. Not a MapLibre device test.
"""
import argparse, collections, gzip, hashlib, json, math, pathlib, struct, time, unicodedata, urllib.request, urllib.error
from PIL import Image, ImageDraw, ImageFont

def varint(data,pos):
    v=0
    for shift in range(0,70,7):
        b=data[pos];pos+=1;v|=(b&127)<<shift
        if b<128:return v,pos
    raise ValueError("varint overflow")
def fields(data):
    out=collections.defaultdict(list);p=0
    while p<len(data):
        k,p=varint(data,p);n,w=k>>3,k&7
        assert n
        if w==0:v,p=varint(data,p)
        elif w==2:
            size,p=varint(data,p);v=data[p:p+size];p+=size;assert len(v)==size
        elif w in (1,5):
            size=8 if w==1 else 4;v=data[p:p+size];p+=size
        else:raise ValueError("unsupported protobuf wire type")
        out[n].append(v)
    assert p==len(data)
    return out
def ints(data):
    out=[];p=0
    while p<len(data):v,p=varint(data,p);out.append(v)
    return out
def decode_tile(raw):
    out={}
    for layer in fields(raw)[3]:
        l=fields(layer);name=l[1][0].decode();assert l[15]==[2] and l[5]==[4096]
        keys=[x.decode() for x in l[3]];vals=[]
        for v in l[4]:
            f=fields(v)
            vals.append(f[1][0].decode() if f[1] else bool(f[7][0]) if f[7] else struct.unpack("<d",f[3][0])[0] if f[3] else None)
        features=[]
        for v in l[2]:
            f=fields(v);tags=ints(f[2][0]);assert len(tags)%2==0
            attrs={keys[k]:vals[v] for k,v in zip(tags[::2],tags[1::2])}
            geom=ints(f[4][0]);assert geom
            x=y=0;paths=[];p=0
            while p<len(geom):
                cmd=geom[p]&7;count=geom[p]>>3;p+=1;assert count
                if cmd==7:
                    assert count==1 and paths;paths[-1].append(paths[-1][0]);continue
                assert cmd in (1,2)
                for _ in range(count):
                    dx,dy=geom[p:p+2];p+=2;x+=(dx>>1)^-(dx&1);y+=(dy>>1)^-(dy&1)
                    assert -65<=x<=4161 and -65<=y<=4161
                    if cmd==1:paths.append([])
                    paths[-1].append((x,y))
            features.append((f[3][0],attrs,paths))
        out[name]=features
    return out
def get(url,headers={}):
    r=urllib.request.Request(url,headers=headers)
    try:
        with urllib.request.urlopen(r,timeout=30) as v:return v.status,dict(v.headers),v.read()
    except urllib.error.HTTPError as e:return e.code,dict(e.headers),e.read()
def xy(lon,lat,z):
    n=2**z;return math.floor((lon+180)/360*n),math.floor((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)
def ignored_for_bitmap(cp):
    # Variation selectors and format controls affect shaping. They do not
    # require their own ink. Never skip marks used by Arabic/Bengali.
    return (0xFE00 <= cp <= 0xFE0F or 0xE0100 <= cp <= 0xE01EF
            or unicodedata.category(chr(cp)) in ("Cf","Cc"))

def check_coverage(audit, drawable):
    def checked(values):
        if not isinstance(values,list) or not all(
                type(i) is int and 0<=i<=0x10FFFF and not 0xD800<=i<=0xDFFF for i in values):
            raise ValueError("invalid audit codepoints")
        return set(values)
    all_labels=checked(audit["label_codepoints"])
    display=audit.get("display_label_codepoints")
    if display is not None and (not isinstance(display,dict) or not display):
        raise ValueError("missing audit locales")
    groups=display or {"all_source_labels":sorted(all_labels)}
    report={}
    for lang,points in groups.items():
        requested=checked(points)
        if not requested<=all_labels:
            raise ValueError("label coverage outside source audit")
        required={cp for cp in requested if not ignored_for_bitmap(cp)}
        report[lang]={
            "candidate_codepoints":len(requested),
            "shaping_controls":sorted(requested-required),
            "missing_visible":sorted(required-drawable),
        }
    return {"archive_sha256":audit["archive_sha256"],
            "basis":"style_candidates" if display else "all_source_labels",
            "locales":report,"device_shaping_review_required":True,
            "coverage_pass":not any(group["missing_visible"] for group in report.values())}

def verify_assets(root, audit, coverage=None):
    if not __debug__:
        raise RuntimeError("asset verification requires Python assertions")
    drawable=set()
    raw=(root/"assets.json").read_bytes()
    if len(raw)>512*1024:raise ValueError("oversize glyph manifest")
    m=json.loads(raw);seen=set();bitmaps=0
    if not 0<len(m["files"])<=512:raise ValueError("invalid glyph file count")
    total_bytes=0
    assert m["font_stack"]=="Spector Sans Regular"
    for name,sha in m["files"].items():
        asset=(root/name).resolve()
        if not asset.is_relative_to(root.resolve()) or not asset.is_file():
            raise ValueError("invalid asset path")
        size=asset.stat().st_size;total_bytes+=size
        if size>2*1024*1024 or total_bytes>32*1024*1024:raise ValueError("asset budget exceeded")
        b=asset.read_bytes();assert hashlib.sha256(b).hexdigest()==sha
        if not name.startswith("glyphs/"):continue
        st=fields(fields(b)[1][0]);assert st[1][0].decode()==m["font_stack"]
        lo,hi=map(int,st[2][0].decode().split("-"));assert hi==lo+255 and lo%256==0 and 0<=lo<=65280
        assert name==f"glyphs/{lo}-{hi}.pbf"
        for g in st[3]:
            f=fields(g);i=f[1][0];assert lo<=i<=hi and i not in seen;seen.add(i)
            w,h=f[3][0],f[4][0]
            if w and h:
                assert len(f[2][0])==(w+6)*(h+6);bitmaps+=1
                if max(f[2][0])>min(f[2][0]):drawable.add(i)
            elif chr(i).isspace() and f[7] and f[7][0]>0:
                drawable.add(i)
    if coverage is not None:
        coverage.update(check_coverage(audit,drawable))
        coverage["assets_sha256"]=hashlib.sha256((root/"assets.json").read_bytes()).hexdigest()
    used=set(audit["label_codepoints"]);missing=used-seen
    for r in (1,2):
        suffix="" if r==1 else "@2x"
        assert f"sprite{suffix}.png" in m["files"] and f"sprite{suffix}.json" in m["files"]
        im=Image.open(root/f"sprite{suffix}.png");meta=json.loads((root/f"sprite{suffix}.json").read_bytes())
        assert len(meta)==6 and all(v["pixelRatio"]==r and v["x"]+v["width"]<=im.width and v["y"]+v["height"]<=im.height for v in meta.values())
    return {"glyph_ids":len(seen),"nonempty_bitmaps":bitmaps,"distinct_label_codepoints":len(used),"missing_codepoints":sorted(missing),"missing_arabic_basic":[i for i in sorted(missing) if 0x600<=i<=0x6ff],"arabic_presentation_forms":sum(0xfb50<=i<=0xfdff or 0xfe70<=i<=0xfefc for i in seen)}
def main():
    p=argparse.ArgumentParser()
    p.add_argument("--strict-glyphs",action="store_true",help="reject missing visible label glyphs")
    p.add_argument("--assets-only",action="store_true",help="offline check, without the Saudi HTTP sample")
    p.add_argument("--origin");p.add_argument("--assets",type=pathlib.Path,required=True);p.add_argument("--audit",type=pathlib.Path,required=True);p.add_argument("--output",type=pathlib.Path,required=True);a=p.parse_args()
    if not a.assets_only and not a.origin:
        p.error("--origin is required except in --assets-only mode")
    audit=json.loads(a.audit.read_text())
    coverage={}
    assets=verify_assets(a.assets,audit,coverage)
    a.output.mkdir(parents=True,exist_ok=True)
    (a.output/"glyph-coverage.json").write_text(json.dumps(coverage,indent=2)+"\n")
    if (a.strict_glyphs or a.assets_only) and not coverage["coverage_pass"]:
        raise SystemExit("missing drawable glyphs: see glyph-coverage.json")
    if a.assets_only:
        print(json.dumps(coverage,indent=2))
        return
    code,h,b=get(a.origin+"/maps/current.json");assert code==200
    release=json.loads(b);sha=release["version"];assert sha==audit["archive_sha256"]
    styles={}
    for key in ["style_ar","style_en","style_ar_dark","style_en_dark"]:
        code,h,b=get(release[key]);assert code==200;s=json.loads(b);assert s["version"]==8 and s["sources"]["spector"]["url"]==release["tilejson"];styles[key]=s
        if "pinned_styles" in release:
            cache={k.lower():v for k,v in h.items()}
            assert "no-store" in cache["cache-control"]
            theme="night" if key.endswith("_dark") else "day"
            pin=release["pinned_styles"][key.split("_")[1]][theme]
            digest=hashlib.sha256(b).hexdigest()
            assert pin==f'{a.origin}/maps/{sha}/styles/{digest}/'+release[key].rsplit("/",1)[1]
            status,pinned_headers,pinned_raw=get(pin)
            assert status==200 and pinned_raw==b
            assert "immutable" in {k.lower():v for k,v in pinned_headers.items()}["cache-control"]
            assert get(pin,{"If-None-Match":cache["etag"]})[0]==304
            assert get(pin.replace(digest,"0"*64))[0]==404
    code,h,b=get(release["tilejson"]);assert code==200;tilejson=json.loads(b);assert "OpenStreetMap" in tilejson["attribution"]
    assets_sha=release["assets_sha256"];assert assets_sha==hashlib.sha256((a.assets/"assets.json").read_bytes()).hexdigest()
    url=a.origin+f"/maps/assets/{assets_sha}/Spector%20Sans%20Regular/1536-1791.pbf"
    code,h,b=get(url);assert code==200 and b==(a.assets/"glyphs/1536-1791.pbf").read_bytes()
    assert get(url,{"If-None-Match":h.get("etag",h.get("ETag"))})[0]==304
    for key in ("sprite.json","sprite.png","sprite@2x.json","sprite@2x.png"):
        code,h,b=get(a.origin+f"/maps/assets/{assets_sha}/{key}");assert code==200 and b==(a.assets/key).read_bytes()
    results=[]; latencies=[]
    for label,lon,lat in [("RUH airport",46.698,24.958),("KAFD",46.64,24.766),("Central Riyadh",46.685,24.69),("Diriyah",46.573,24.739)]:
        for z in (10,13,15,16):
            x,y=xy(lon,lat,z);url=tilejson["tiles"][0].format(z=z,x=x,y=y)
            t=time.perf_counter();code,h,b=get(url,{"Accept-Encoding":"gzip"});latencies.append((time.perf_counter()-t)*1000)
            assert code==200,(label,z,code);raw=gzip.decompress(b);decoded=decode_tile(raw)
            etag=h.get("etag",h.get("ETag"));assert get(url,{"Accept-Encoding":"gzip","If-None-Match":etag})[0]==304
            code,_,identity=get(url);assert code==200 and identity==raw
            results.append({"sample":label,"z":z,"x":x,"y":y,"compressed_bytes":len(b),"layers":{k:len(v) for k,v in decoded.items()}})
    for key,s in styles.items():(a.output/(key+".json")).write_text(json.dumps(s,ensure_ascii=False,indent=2)+"\n")
    (a.output/"http-verification.json").write_text(json.dumps({"samples":results,"p95_http_local_ms":sorted(latencies)[math.ceil(len(latencies)*.95)-1],"assets":assets},indent=2)+"\n")
    print(json.dumps({"samples":len(results),"assets":assets,"styles":len(styles)},indent=2))
if __name__=="__main__":main()
