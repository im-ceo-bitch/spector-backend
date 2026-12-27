#!/usr/bin/env python3
"""Diagnostic raster of actual MVT tiles. Not MapLibre/iOS screenshots."""
import argparse, gzip, json, pathlib
from PIL import Image, ImageDraw, ImageFont
from fontTools.ttLib import TTFont
from importlib.util import spec_from_file_location, module_from_spec
v=spec_from_file_location("verifier",pathlib.Path(__file__).with_name("maps-cartography-verify.py"));m=module_from_spec(v);v.loader.exec_module(m)
def main():
    p=argparse.ArgumentParser();p.add_argument("--origin",required=True);p.add_argument("--output",required=True,type=pathlib.Path);p.add_argument("--font",required=True,type=pathlib.Path);p.add_argument("--arabic-font",required=True,type=pathlib.Path);a=p.parse_args()
    _,_,b=m.get(a.origin+"/maps/current.json");r=json.loads(b);_,_,b=m.get(r["tilejson"]);tilejson=json.loads(b)
    z=15;cx,cy=m.xy(46.685,24.69,z);side=384;size=side*3
    tiles=[]
    for x in range(cx-1,cx+2):
        for y in range(cy-1,cy+2):
            url=tilejson["tiles"][0].format(z=z,x=x,y=y);code,_,raw=m.get(url)
            if code==200:tiles.append((x,y,m.decode_tile(raw)))
    a.output.mkdir(parents=True,exist_ok=True)
    for dark,lang in ((False,"en"),(True,"ar")):
        if dark: bg,bld,land,green,water,road,casing,major,fg,accent=("#19242c","#2b3942","#202e35","#273b36","#21465b","#52616b","#152028","#cdb474","#edf0ec","#76c4ab")
        else: bg,bld,land,green,water,road,casing,major,fg,accent=("#f5f2eb","#e6e0d8","#ece8df","#dbe7d8","#add7e5","#fffdf9","#c6c2b9","#edbb6c","#24343b","#287b65")
        im=Image.new("RGB",(size,size),bg);d=ImageDraw.Draw(im)
        def coords(path,x,y):
            return [((x-cx+1)*side+px*side/4096,(y-cy+1)*side+py*side/4096) for px,py in path]
        majors={"motorway","trunk","motorway_link","trunk_link","primary","primary_link"}
        # Draw same thematic ordering as style. For polygons use signed area ring orientation.
        def level(attrs):
            return attrs.get("layer",int(attrs.get("bridge",False))-int(attrs.get("tunnel",False)))
        levels=sorted({level(attrs) for _,_,t in tiles for _,attrs,_ in t.get("roads",[])})
        passes=[(key,None) for key in ["landuse","water","waterways","buildings","railways","aviation"]]
        passes.extend((key,z) for z in levels for key in ["roads-casing-minor","roads-minor","roads-casing-major","roads-major"])
        for layer,band in passes:
            for x,y,t in tiles:
                key="roads" if layer.startswith("roads-") else layer
                for typ,attrs,paths in t.get(key,[]):
                    if band is not None and level(attrs)!=band:continue
                    cls=attrs.get("class",""); ps=[coords(path,x,y) for path in paths]
                    if typ==3:
                        color=bld if key=="buildings" else water if key=="water" else green if cls in ("park","garden","forest","grass","wood","grassland","recreation_ground","pitch") else land
                        for ring in ps:
                            area=sum((u[0]*w[1]-w[0]*u[1]) for u,w in zip(ring,ring[1:]))
                            d.polygon(ring,fill=color if area>0 else bg)
                    elif typ==2:
                        if key=="roads":
                            ismajor=cls in majors
                            if ismajor!=layer.endswith("major") or cls in ("footway","path","steps","cycleway","track","pedestrian"):continue
                            color=casing if "casing" in layer else major if ismajor else road
                            width=(8 if ismajor else 5) if "casing" in layer else (6 if ismajor else 3)
                        else:color=water if key=="waterways" else "#8997a0";width=2
                        for path in ps:
                            if len(path)>1:d.line(path,fill=color,width=width,joint="curve")
        used=[];seen=set()
        font_paths=[a.arabic_font,a.font] if lang=="ar" else [a.font,a.arabic_font]
        fonts=[]
        for fp in font_paths:
            with TTFont(fp) as tt: cmap=set(tt.getBestCmap())
            fonts.append((ImageFont.truetype(str(fp),13),cmap))
        for x,y,t in tiles:
            for typ,attrs,paths in t.get("places",[])+t.get("overture_places",[]):
                if typ!=1 or not paths:continue
                # Diagnostic raster uses complete-script font fallback rather than tofu.
                # Native renderer uses the combined PBF stack; mixed-script label
                # layout is a separate device gate.
                selected=None
                for name in (attrs.get("name_"+lang),attrs.get("name"),attrs.get("name_"+("en" if lang=="ar" else "ar"))):
                    if not name:continue
                    f=next((font for font,cmap in fonts if all(ord(c) in cmap or c.isspace() for c in name)),None)
                    if f is not None:selected=(name,f);break
                if selected is None:continue
                name,font=selected
                if name in seen:continue
                if attrs.get("class") not in ("airport","settlement","worship","hospital","hotel","shopping","transport","mall","mosque"):continue
                px,py=coords(paths[0],x,y)[0]
                if not (20<px<size-20 and 20<py<size-20):continue
                rect=d.textbbox((px+5,py),name,font=font,stroke_width=1)
                if any(not(rect[2]<b[0] or rect[0]>b[2] or rect[3]<b[1] or rect[1]>b[3]) for b in used):continue
                used.append(rect);seen.add(name)
                d.ellipse((px-3,py-3,px+3,py+3),fill=accent)
                d.text((px+5,py),name,font=font,fill=fg,stroke_width=1,stroke_fill=bg)
        # Clearly distinguish this from native renderer evidence.
        header=ImageFont.truetype(str(a.font),18);small=ImageFont.truetype(str(a.font),13)
        d.rectangle((0,0,size,52),fill=bg);d.text((12,6),"SPECTOR MAPS | RIYADH • "+("NIGHT / AR" if dark else "DAY / EN"),font=header,fill=fg)
        d.text((12,29),"Diagnostic raster from actual MVT • not a native iOS screenshot",font=small,fill=fg)
        d.rectangle((0,size-26,size,size),fill=bg);d.text((12,size-22),"© OpenStreetMap contributors • Geofabrik • Overture Maps Foundation",font=small,fill=fg)
        im.save(a.output/("preview-night-ar.png" if dark else "preview-day-en.png"))
if __name__=="__main__":main()
