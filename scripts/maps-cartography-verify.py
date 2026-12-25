#!/usr/bin/env python3
"""Independent protobuf wire validation of published glyphs and live XYZ samples.
No external HTTP, only operator-provided local origin. Not a MapLibre device test.
"""
import argparse, collections, gzip, hashlib, json, math, pathlib, time, urllib.request, urllib.error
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
            f=fields(v);vals.append(f[1][0].decode() if f[1] else f[7][0] if f[7] else None)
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
def verify_assets(root, audit):
    m=json.loads((root/"assets.json").read_bytes());seen=set();bitmaps=0
    assert m["font_stack"]=="Spector Sans Regular"
    for name,sha in m["files"].items():
        b=(root/name).read_bytes();assert hashlib.sha256(b).hexdigest()==sha
        if not name.startswith("glyphs/"):continue
        st=fields(fields(b)[1][0]);assert st[1][0].decode()==m["font_stack"]
        lo,hi=map(int,st[2][0].decode().split("-"));assert hi==lo+255
        for g in st[3]:
            f=fields(g);i=f[1][0];assert lo<=i<=hi and i not in seen;seen.add(i)
            w,h=f[3][0],f[4][0]
            if w and h:
                assert len(f[2][0])==(w+6)*(h+6);bitmaps+=1
    used=set(audit["label_codepoints"]);missing=used-seen
    for r in (1,2):
        suffix="" if r==1 else "@2x"
        im=Image.open(root/f"sprite{suffix}.png");meta=json.loads((root/f"sprite{suffix}.json").read_bytes())
        assert len(meta)==6 and all(v["pixelRatio"]==r and v["x"]+v["width"]<=im.width and v["y"]+v["height"]<=im.height for v in meta.values())
    return {"glyph_ids":len(seen),"nonempty_bitmaps":bitmaps,"distinct_label_codepoints":len(used),"missing_codepoints":sorted(missing),"missing_arabic_basic":[i for i in sorted(missing) if 0x600<=i<=0x6ff],"arabic_presentation_forms":sum(0xfb50<=i<=0xfdff or 0xfe70<=i<=0xfefc for i in seen)}
def main():
    p=argparse.ArgumentParser();p.add_argument("--origin",required=True);p.add_argument("--assets",type=pathlib.Path,required=True);p.add_argument("--audit",type=pathlib.Path,required=True);p.add_argument("--output",type=pathlib.Path,required=True);a=p.parse_args()
    audit=json.loads(a.audit.read_text());code,h,b=get(a.origin+"/maps/current.json");assert code==200
    release=json.loads(b);sha=release["version"];assert sha==audit["archive_sha256"]
    styles={}
    for key in ["style_ar","style_en","style_ar_dark","style_en_dark"]:
        code,h,b=get(release[key]);assert code==200;s=json.loads(b);assert s["version"]==8 and s["sources"]["spector"]["url"]==release["tilejson"];styles[key]=s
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
    assets=verify_assets(a.assets,audit)
    a.output.mkdir(parents=True,exist_ok=True)
    for key,s in styles.items():(a.output/(key+".json")).write_text(json.dumps(s,ensure_ascii=False,indent=2)+"\n")
    (a.output/"http-verification.json").write_text(json.dumps({"samples":results,"p95_http_local_ms":sorted(latencies)[math.ceil(len(latencies)*.95)-1],"assets":assets},indent=2)+"\n")
    print(json.dumps({"samples":len(results),"assets":assets,"styles":len(styles)},indent=2))
if __name__=="__main__":main()
