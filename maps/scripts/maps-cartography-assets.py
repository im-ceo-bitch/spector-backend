#!/usr/bin/env python3
"""Offline font/sprite preparation: Pillow FreeType, SciPy EDT, FontTools cmap.
No remote font requests. SDF glyph protocol v1, 24px em, 3px border.
Use only operator-approved fonts with redistributable license.
"""
import argparse, hashlib, json, pathlib, math, runpy, tempfile
from PIL import Image, ImageDraw, ImageFont
from fontTools.ttLib import TTFont
from scipy.ndimage import distance_transform_edt
import numpy as np

FONT="Spector Sans Regular"
def vi(n):
    assert n>=0
    out=bytearray()
    while n>=128:
        out.append((n&127)|128); n>>=7
    out.append(n); return bytes(out)
def uint(key,n): return vi(key<<3)+vi(n)
def blob(key,v):
    if isinstance(v,str): v=v.encode()
    return vi(key<<3|2)+vi(len(v))+v
def zigzag(n): return n*2 if n>=0 else -2*n-1
def glyph(cp,font):
    ch=chr(cp)
    # Rasterize at 4x to preserve antialiasing; compute distances using SciPy.
    scale=4; pad=3; left,top,right,bottom=font.getbbox(ch,anchor="ls")
    left=math.floor(left/scale); top=math.floor(top/scale)
    right=math.ceil(right/scale); bottom=math.ceil(bottom/scale)
    width=right-left; height=bottom-top
    advance=max(0,round(font.getlength(ch)/scale))
    bitmap=b""
    if width>0 and height>0:
        im=Image.new("L",((width+2*pad)*scale,(height+2*pad)*scale))
        ImageDraw.Draw(im).text(((pad-left)*scale,(pad-top)*scale),ch,fill=255,font=font,anchor="ls")
        inside=np.asarray(im)>=128
        if inside.any():
            dist=(distance_transform_edt(inside)-distance_transform_edt(~inside))/scale
            sdf=np.uint8(np.clip(np.round(255*(0.75+dist/8)),0,255))
            bitmap=Image.fromarray(sdf).resize((width+2*pad,height+2*pad),Image.Resampling.BOX).tobytes()
        else: width=height=0
    else: width=height=0
    # Fontnik-compatible top: height above baseline minus font ascender.
    asc=round(font.getmetrics()[0]/scale)
    return uint(1,cp)+(blob(2,bitmap) if bitmap else b"")+uint(3,width)+uint(4,height)+uint(5,zigzag(left))+uint(6,zigzag(-top-asc))+uint(7,advance)

def sprite(root, ratio):
    names=["airport","worship","hospital","shopping","transport","mapped_taxi_stand"]
    size=24; tile=size*ratio
    im=Image.new("RGBA",(tile*len(names),tile))
    meta={}
    for i,name in enumerate(names):
        canvas=Image.new("RGBA",(tile,tile)); d=ImageDraw.Draw(canvas)
        def box(coords): return tuple(round(x*ratio) for x in coords)
        def line(coords,w=2): d.line(box(coords),fill="white",width=w*ratio,joint="curve")
        d.ellipse(box((1,1,23,23)), fill="#286e60",outline="#faf8f4",width=ratio)
        if name=="hospital":
            d.rectangle(box((10,5,14,19)),fill="white");d.rectangle(box((5,10,19,14)),fill="white")
        elif name=="airport":
            line((12,4,12,20),3);line((5,13,12,8,19,13));line((8,19,12,16,16,19))
        elif name=="worship":
            d.polygon([box((5,12)),box((12,5)),box((19,12))],fill="white");d.rectangle(box((7,12,17,19)),fill="white");d.rectangle(box((11,14,13,19)),fill="#286e60")
        elif name=="shopping":
            d.rounded_rectangle(box((6,9,18,19)),radius=ratio,fill="white");d.arc(box((9,5,15,13)),180,360,fill="white",width=2*ratio)
        else:
            d.rounded_rectangle(box((6,7,18,17)),radius=2*ratio,fill="white");d.rectangle(box((8,9,16,13)),fill="#286e60");d.ellipse(box((7,16,10,19)),fill="white");d.ellipse(box((14,16,17,19)),fill="white")
        im.alpha_composite(canvas,(i*tile,0))
        meta[name]={"x":i*tile,"y":0,"width":tile,"height":tile,"pixelRatio":ratio}
    suffix="" if ratio==1 else "@2x"
    im.save(root/f"sprite{suffix}.png")
    (root/f"sprite{suffix}.json").write_text(json.dumps(meta,sort_keys=True,separators=(",",":"))+"\n")

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--font",action="append",required=True,type=pathlib.Path)
    p.add_argument("--output",required=True,type=pathlib.Path)
    p.add_argument("--audit",type=pathlib.Path,help="refuse to publish an incomplete font stack for these labels")
    a=p.parse_args()
    if a.output.exists():
        p.error("use a new output directory")
    a.output.parent.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(dir=a.output.parent) as staged:
        root=pathlib.Path(staged)/"candidate"
        root.mkdir()
        report=build(root,a.font)
        if a.audit:
            coverage={}
            verifier=runpy.run_path(str(pathlib.Path(__file__).with_name("maps-cartography-verify.py")))
            verifier["verify_assets"](root,json.loads(a.audit.read_bytes()),coverage)
            if not coverage["coverage_pass"]:
                raise SystemExit("missing drawable glyphs, supply additional licensed --font: "+json.dumps(coverage))
            report["coverage"]=coverage
        if a.output.exists():
            p.error("output appeared during generation")
        root.rename(a.output)
        print(json.dumps(report,indent=2))

def build(root,paths):
    (root/"glyphs").mkdir()
    cmap={}; fonts=[]
    for path in paths:
        f=ImageFont.truetype(str(path),96,layout_engine=ImageFont.Layout.BASIC)
        with TTFont(path) as tt:
            for cp in tt.getBestCmap():
                if cp<65536 and not 0xD800<=cp<=0xDFFF: cmap.setdefault(cp,f)
        fonts.append({"file":path.name,"sha256":hashlib.sha256(path.read_bytes()).hexdigest()})
    for start in range(0,65536,256):
        end=start+255; r=f"{start}-{end}"
        st=blob(1,FONT)+blob(2,r)+b"".join(blob(3,glyph(cp,cmap[cp])) for cp in range(start,end+1) if cp in cmap and cp>=32)
        (root/"glyphs"/f"{r}.pbf").write_bytes(blob(1,st))
    for ratio in (1,2):sprite(root,ratio)
    files={str(f.relative_to(root)):hashlib.sha256(f.read_bytes()).hexdigest() for f in sorted(root.rglob("*")) if f.is_file()}
    raw=(json.dumps({"schema_version":1,"font_stack":FONT,"files":files},sort_keys=True,separators=(",",":"))+"\n").encode()
    (root/"assets.json").write_bytes(raw)
    return {"assets_sha256":hashlib.sha256(raw).hexdigest(),"glyph_codepoints":len(cmap),"source_fonts":fonts,"files":len(files),"bytes":sum(f.stat().st_size for f in root.rglob("*") if f.is_file())}
if __name__=="__main__":main()
