#!/usr/bin/env python3
"""Build a self-contained copy of Mobility Lab's map review screen for private review."""
import argparse
import base64
import gzip
import hashlib
import json
from pathlib import Path
import re

LAB = Path(__file__).resolve().parents[1] / 'spector-mobility-lab'


def build(viewer, output):
    host = (LAB / 'maps-host.html').read_text()
    with viewer.open('rb') as src:
        digest = hashlib.file_digest(src, 'sha256').hexdigest()
    if ("const pinned='" + digest + "'") not in host:
        raise ValueError('viewer release must match the trusted Lab host')
    # In Chromium, the file: document has Web Crypto but a child blob:null
    # has an opaque, non-secure origin. Move verification up one frame only
    # for this offline edition. Preserve the pinned digest, iframe sandbox
    # and fixed postMessage channel from the web host.
    begin = host.index("    const bytes=await file.arrayBuffer();")
    end = host.index("    frame.src=url;", begin)
    host = host[:begin] + """    url=URL.createObjectURL(new Blob([file],{type:'text/html;charset=utf-8'}));
    tell({type:'verified',hash:pinned});
""" + host[end:]
    html = (LAB / 'index.html').read_text()
    part = html[html.index('<section id="maps-view"'):]
    part = part[:part.index('</section>')+10].replace('class="view" hidden', 'class="view"')
    css = (LAB / 'src/styles.css').read_text() + '\n' + (LAB / 'src/maps.css').read_text()
    def local(match):
        key = match.group(1)
        if key.endswith('.webp') or key.endswith('.ttf'):
            return 'none'
        raw = (LAB / 'assets' / key).read_bytes()
        return 'url(data:font/' + key.split('.')[-1] + ';base64,' + base64.b64encode(raw).decode() + ')'
    css = re.sub(r"url\('/assets/([\w.-]+)'\)", local, css)
    licenses = '\n'.join((LAB / 'assets' / (font+'-LICENSE.txt')).read_text()
                         for font in ('inter', 'noto-sans-arabic'))
    module = (LAB / 'src/maps.js').read_text()
    # Only pass the exact immutable Blob checked below. Manual file
    # selection and other calls cannot substitute different content.
    guard = '  function open(file){'
    if module.count(guard) != 1:
        raise ValueError('unexpected local viewer entry point')
    module = module.replace(guard, guard + '\n    if(!verifiedViewer||verifiedViewer!==file)return;')
    if '</script' in module.lower() or '</style' in css.lower():
        raise ValueError('unsafe inline resource')
    brand = base64.b64encode((LAB / 'assets/spector-symbol-light.png').read_bytes()).decode()
    prefix = '''<!doctype html>
<html lang="ru"><head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline' 'wasm-unsafe-eval' blob: data:; style-src 'unsafe-inline'; img-src blob: data:; frame-src blob:; worker-src blob: data:; connect-src blob: data:; font-src data:; base-uri 'none'; form-action 'none'">
<link rel="icon" href="data:,"><title>Spector Lab · Maps</title>
<style>''' + css + '''
body{padding:0 clamp(12px,3.1vw,64px) 30px;max-width:1950px;margin:auto}
#mast{display:flex;align-items:center;gap:10px;height:68px;border-bottom:1px solid var(--line);margin-bottom:18px}
#mast img{width:32px;height:32px;object-fit:contain}
#mast strong{font-size:21px;letter-spacing:-1px;font-weight:650;margin-inline-end:auto}
#mast select{width:auto;max-width:125px;padding-inline-end:24px}
#maps-view .page-heading{margin:0 0 15px}
#maps-view h1{font-size:clamp(23px,2.1vw,34px);letter-spacing:-.045em}
#maps-view .page-heading p{margin-top:3px}
#maps-view #mapsClose,#maps-view #mapsChoose,#maps-view #mapsIntro{display:none}
#maps-view #mapsLoader{min-height:395px}
#maps-view #mapsTools{margin-bottom:12px}
#maps-view #mapsViewport{height:clamp(570px,calc(100dvh - 264px),940px)}
#maps-view #mapsReview.expanded #mapsViewport{height:83dvh}
#maps-view #mapsPanel{display:flex;flex-direction:column}
#maps-view #mapsPanel p:last-child{margin-top:auto;padding-top:16px}
#maps-view #mapsNotes{border-radius:var(--compact)}
#aux{display:flex;gap:12px;flex-wrap:wrap;align-items:center;margin-block:20px;color:var(--muted)}
#aux details{max-width:100%}#aux pre{white-space:pre-wrap;overflow-wrap:anywhere}
#aux button{margin-inline-start:auto}
#localError{color:var(--bad)}
@media(min-width:1000px) and (max-width:1240px){
 #mapsReview:not(.expanded):has(#mapsPanel:not([hidden])){grid-template-columns:minmax(0,1fr) 275px}
 #mapsExpand{display:inline-flex}
}
@media(max-width:520px){#maps-view #mapsViewport{height:660px}#mast{height:58px}#mapsTools{gap:5px}
 #mapsTools select{font-size:13px;max-width:100%;padding-inline:8px}#mapsZoom{font-size:11px}
 #maps-view #mapsPanel,#maps-view #mapsNotes{padding:15px}#aux button{margin:0}}
</style></head><body>
<div id="mast"><img alt="" src="data:image/png;base64,''' + brand + '''"><strong>Spector Lab</strong>
<select aria-label="Language" id="lang"><option value="ru">Русский</option><option value="en">English</option><option value="ar">العربية</option></select></div>
<div id="localError" role="alert"></div>''' + part + '''
<div id="aux"><details><summary>Inter · Noto Sans Arabic</summary><pre id="licenses"></pre></details>
<button type="button" id="extract" class="secondary" disabled></button></div>
<script type="application/octet-stream" id="payload">'''
    suffix = '''</script><script type="module">
let verifiedViewer=null;
const expectedDigest=''' + json.dumps(digest) + ''';
''' + module + '\nconst hostHTML=' + json.dumps(host).replace('<',r'\u003c') + ';\nconst licenses=' + json.dumps(licenses).replace('<',r'\u003c') + ''';
const $=id=>document.getElementById(id);
const hostURL=URL.createObjectURL(new Blob([hostHTML],{type:'text/html'}));
const review=createMapReview({$,hostURL,active:()=>true,language:()=>$('lang').value});
$('licenses').textContent=licenses;
function localize(){
  const lang=$('lang').value;
  document.documentElement.lang=lang;
  document.documentElement.dir=lang==='ar'?'rtl':'ltr';
  $('extract').textContent=({ru:'Сохранить карту для веб-версии Lab',en:'Save map for Lab on the web',ar:'حفظ الخريطة للمختبر على الويب'})[lang];
  review.render();
}
$('lang').onchange=localize;localize();
async function unpack(){
  const node=$('payload'),data=node.textContent;node.remove();
  const chunks=[];
  for(let i=0;i<data.length;i+=1048576){
    const piece=data.slice(i,i+1048576);
    if(Uint8Array.fromBase64)chunks.push(Uint8Array.fromBase64(piece));
    else{
      const text=atob(piece),buf=new Uint8Array(text.length);
      for(let j=0;j<text.length;j++)buf[j]=text.charCodeAt(j);
      chunks.push(buf);
    }
  }
  return new Response(new Blob(chunks).stream().pipeThrough(new DecompressionStream('gzip'))).blob();
}
try{
  if(location.protocol!=='file:')throw Error('file');
  const viewer=await unpack();
  const hash=await crypto.subtle.digest('SHA-256',await viewer.arrayBuffer());
  const hex=Array.from(new Uint8Array(hash),n=>n.toString(16).padStart(2,'0')).join('');
  if(hex!==expectedDigest)throw Error('digest');
  verifiedViewer=viewer;
  review.open(verifiedViewer);
  $('extract').disabled=false;
  $('extract').onclick=()=>{
    const link=document.createElement('a');
    const url=URL.createObjectURL(viewer);
    link.href=url;link.download='Spector-Maps-Lab.html';link.click();
    setTimeout(()=>URL.revokeObjectURL(url),10000);
  };
}catch{
  $('mapsLoader').hidden=true;
  $('localError').textContent='Скачай файл и открой его локально в актуальном Chrome или Edge с WebGL 2.';
}
</script></body></html>'''
    payload = gzip.compress(viewer.read_bytes(), compresslevel=2, mtime=0)
    with output.open('xb') as f:
        f.write(prefix.encode())
        f.write(base64.b64encode(payload))
        f.write(suffix.encode())


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('viewer', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    build(args.viewer, args.output)
