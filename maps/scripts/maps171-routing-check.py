"""Isolated mathematical test fixtures only. No network calls, real data or user-map output.
Usage: python3 maps/scripts/maps171-routing-check.py /absolute/path/to/target/debug results.json
"""
import json,sys,pathlib,subprocess,tempfile,hashlib,os,time,struct,math,platform
P=pathlib.Path
B=P(sys.argv[1]).resolve()
out=P(sys.argv[2]).resolve()
base=P.cwd()
if out.exists():raise FileExistsError("use a new destination for regression output")
started=time.monotonic()
trace=[]
checks={}
summary={}
def record(label,expected,actual):
    if label in checks: raise RuntimeError(f"duplicate case {label}")
    checks[label]={"expected":expected,"actual":actual,"status":"PASS" if actual==expected else "FAIL"}
def sha(b):return hashlib.sha256(b).hexdigest()
def write(path,o):
    raw=json.dumps(o,sort_keys=True,ensure_ascii=False,separators=(',',':')).encode()
    P(path).write_bytes(raw)
    return sha(raw)
def cli(tool,*args,req=None,accept_failure=False):
    if req is not None:
        write("req.json",req)
        args=(*args,"--request","req.json")
    name="spector-"+tool
    t=time.monotonic()
    run=subprocess.run([B/name,*args],capture_output=True,text=True,timeout=15)
    rec=dict(argv=[name,*args],cwd="isolated_tmp",exit=run.returncode,seconds=round(time.monotonic()-t,6))
    if req is not None:rec['request']=req
    if run.returncode:
        rec["err"]=run.stderr.replace(os.getcwd(),"<tmp>")[:500]
        if not accept_failure:raise ValueError(rec)
        o=rec['err']
    else:
        o=json.loads(run.stdout)
        rec['stdout_sha256']=sha(run.stdout.encode())
    trace.append(rec)
    return o
# Minimal deterministic OSM PBF encoder for synthetic inputs only.
def var(n):
    assert n>=0
    return bytes([n]) if n<128 else bytes([(n&127)|128])+var(n>>7)
def zz(n):return 2*n if n>=0 else -2*n-1
def field(k,p):
    if isinstance(p,int):return var(k*8)+var(p)
    return var(k*8+2)+var(len(p))+p
def packed(k,ns):return field(k,b''.join(var(n) for n in ns))
def delta(seq):return [zz(b-a) for a,b in zip([0]+seq,seq)]
def blob(name,p):
    body=field(1,p)
    h=field(1,name.encode())+field(3,len(body))
    return struct.pack(">I",len(h))+h+body
def pbf(nodes,ways,rels):
    strings=['']
    def sym(s):
        if s not in strings: strings.append(s)
        return strings.index(s)
    def props(d):return packed(2,map(sym,d))+packed(3,map(sym,d.values()))+field(4,field(1,1))
    ns=b''.join(field(1,field(1,zz(i))+props(tags)+field(8,zz(round(y*1e7)))+field(9,zz(round(x*1e7)))) for i,(x,y,tags) in sorted(nodes.items()))
    ws=b''.join(field(3,field(1,i)+props(tags)+packed(8,delta(ids))) for i,(ids,tags) in sorted(ways.items()))
    rs=b''.join(field(4,field(1,i)+props(tags)+packed(8,[sym("from"),sym("via"),sym("to")])+packed(9,delta(ids))+packed(10,[1,via,1])) for i,(ids,via,tags) in sorted(rels.items()))
    table=field(1,b''.join(field(1,t.encode()) for t in strings))
    return blob("OSMHeader",field(4,b"OsmSchema-V0.6"))+blob("OSMData",table+field(2,ns)+field(2,ws)+field(2,rs))
def point(x,y):return dict(lon=x,lat=y)
def node(i):return point(*nodes[i][:2])
def mid(i,j,f=.5):return point(*(round(x+(y-x)*f,7) for x,y in zip(nodes[i][:2],nodes[j][:2])))
def box(w,s,e,n):return [point(x,y) for x,y in [(w,s),(e,s),(e,n),(w,n),(w,s)]]
def node_row(i,x,y,**tags):nodes[i]=(round(46.6+x/1000,7),round(24.6+y/1000,7),tags)
def street(i,a,b,**tags):ways[i]=([a,b],dict(highway="residential",**tags))
def fixture():
    for i,(x,y) in enumerate([(0,0),(1,0),(2,0),(3,0),(1,1),(2,1)],1):node_row(i,x,y)
    # Node-delimited ban 1->2->5, via-way ban 1->2->3->4. All legal paths may be enumerated.
    for i,a,b in [(11,1,2),(12,2,3),(13,3,4),(14,2,5),(15,5,6),(16,6,4),(17,3,6),(18,1,5)]:
        street(i,a,b,oneway='yes',maxspeed='10' if i==18 else '25')
    rels[1]=([11,2,14],0,dict(type='restriction',restriction='no_left_turn'))
    rels[2]=([11,12,13],1,dict(type='restriction',restriction='no_straight_on'))
    # Directional, conditional, explicit access and controls. Isolated horizontal segments, length ~101m.
    for i,tags in enumerate([{'psv:forward':'no'},{'psv:backward':'no'},{'psv':'no'},{'taxi:forward':'no'},{'motorcar:forward':'no'},
          {'oneway':'-1'},{'junction':'roundabout'},{'motor_vehicle:conditional':'no @ (Mo-Fr 08:00-09:00)'},
          {'oneway':'yes'},{'access':'no','taxi':'yes'},{'maxspeed':'10 mph'},{'access':'private'},
          {'psv:forward':'no','motorcar':'yes'},{'psv:forward':'no','taxi:forward':'yes'}],20):
        node_row(2*i,0,i);node_row(2*i+1,1,i)
        street(i,2*i,2*i+1,**tags)
    node_row(80,0,36);node_row(81,1,36,barrier='bollard');street(40,80,81)
    for i,x,y in [(82,0,39),(83,2,39),(84,1,38),(85,1,40)]:node_row(i,x,y)
    street(41,82,83,bridge='yes');street(42,84,85,tunnel='yes')
    for i,t in enumerate([{'motorcar:forward:conditional':'no @ (Mo-Fr 07:00-10:00)'},{'oneway:motorcar':'yes'},
         {'oneway:motor_vehicle':'-1'},{'oneway:conditional':'yes @ (Mo-Fr 07:00-10:00)'},{'toll:forward':'yes'},
         {'toll:motorcar':'yes'},{'toll':'yes'},{'taxi:conditional':'no @ (Mo-Fr 07:00-10:00)'}],50):
        node_row(2*i,3,i-20);node_row(2*i+1,4,i-20)
        street(i,2*i,2*i+1,**t)
    for i,x in enumerate([0,1,2,3],130):node_row(i,x,43)
    street(60,130,131,oneway="yes");street(61,131,132,oneway="yes");street(62,132,133,oneway="yes")
    rels[3]=([60,131,61],0,{'type':'restriction','restriction:motorcar:conditional':'no_straight_on @ (Mo-Fr 07:00-10:00)'})
    # Turnaround needed on 71 to cross the forbidden 70->72 pair. Also test explicit same-way no_u_turn.
    for offset in [0,4]:
        for idx,(x,y) in enumerate([(3,0),(4,0),(4,1),(5,0)],140+offset):node_row(idx,x+offset,y+6)
        street(70+offset,140+offset,141+offset,oneway='yes')
        street(71+offset,141+offset,142+offset)
        street(72+offset,141+offset,143+offset,oneway='yes')
        rels[4+offset]=([70+offset,141+offset,72+offset],0,dict(type='restriction',restriction='no_straight_on'))
    rels[9]=([75,146,75],0,dict(type='restriction',restriction='no_u_turn'))
    return pbf(nodes,ways,rels)
def build():
    raw=fixture()
    src="fixture.osm.pbf"
    P(src).write_bytes(raw)
    manifest=dict(schema_version=1,region="synthetic-audit",release="v1",strict_references=True,inputs=[
      dict(dataset="osm",provider="open_street_map",format="osm_pbf",upstream_release="test-v1",theme=None,
      license="ODbL-1.0",attribution="OpenStreetMap format; synthetic mathematical fixture only",
      source_url="https://example.org/fixture.osm.pbf",sha256=sha(raw),bytes=len(raw),file=src)])
    summary["manifest"]=manifest
    write("m.json",manifest)
    cli("map-data","--root","data","sync","m.json","--activate")
    for name,model in [('v1',None),('taxi','taxi'),('motorcar','motorcar'),('repeat','taxi')]:
        profile=[]
        if model:
            profile=['--region-policy','p.json']
            write("p.json",dict(schema_version=1,region_id="synthetic-audit",country_iso="SA",revision="test-only",timezone="Asia/Riyadh",locales=["ar","en"],driving_side="right",access_model="osm-"+model+"-conservative-v1",
              graph_bounds=bounds,coverage=[[box(*bounds),box(46.608,24.608,46.609,24.609)]],
              speed_priors_kmh=[90,70,55,45,35,30,25,10,15,30],policy_sources=["test fixture only"]))
        g=name+'.zst'
        result=cli("road-graph","build","--map-root","data","--region","synthetic-audit","--release","v1","--dataset","osm","--output",g,*profile)
        summary[name]=dict(result,raw_sha256=sha(P(g).read_bytes()))
    record('deterministic_graph',summary['taxi'],summary['repeat'])
def route(name,a,b,*args,objective='fastest',**kwargs):
    return cli("routing","route",name+".zst",*args,req=dict(origin=a,destination=b,options=dict(snap_radius_m=1,objective=objective,**kwargs)),accept_failure=True)
def matrix(name,aa,bb,*args,objective='fastest'):
    return cli("route-matrix",name+".zst",*args,req=dict(origins=aa,destinations=bb,options=dict(snap_radius_m=1,objective=objective)),accept_failure=True)
def policy():
    # 0 disallowed both, +1 only forward, -1 only reverse, 2 both
    taxi=[-1,1,0,-1,-1,-1,1,0,1,2,2,0,-1,2]
    car=[2,2,2,2,-1,-1,1,0,1,0,2,0,2,2]
    for name,expected in [('taxi',taxi),('v1',taxi),('motorcar',car)]:
        for i,d in enumerate(expected,20):
            a,b=mid(2*i,2*i+1,.25),mid(2*i,2*i+1,.75)
            for label,yes,start,end in [('forward',d in (1,2),a,b),('backward',d in (-1,2),b,a)]:
                got=route(name,start,end)
                actual="ok" if isinstance(got,dict) else "no_snap" if 'no eligible' in got else "no_route" if "no route" in got else got
                record(f"{name}_way_{i}_{label}",'ok' if yes else 'no_snap' if d==0 else 'no_route',actual)
                if actual=="ok" and not yes:
                    summary[f'{name}_way_{i}_{label}']={"segments":got['segments'],"score":got['score']}
                if i==30 and yes and isinstance(got,dict):record(f'{name}_mph_{label}',16.09344,round(got["segments"][0]['posted_speed_kmh'],6))
        record(name+'_bollard',True,'no eligible' in route(name,node(80),node(81)))
        record(name+'_bridge_tunnel',True,'no route' in route(name,node(82),node(84)))
def policy2():
    for name in ('taxi','motorcar','v1'):
        for i,(f,b) in enumerate([(False,False),(True,False),(False,True),(False,False),(False,True),(False,False),(False,False),(name=='motorcar',)*2],50):
            a,z=mid(2*i,2*i+1,.25),mid(2*i,2*i+1,.75)
            for label,yes,start,end in [('forward',f,a,z),('backward',b,z,a)]:
                got=route(name,start,end,avoid_tolls=True)
                key=f"{name}_avoid_tolls_{i}_{label}"
                allowed=isinstance(got,dict)
                record(key,yes,allowed)
                if allowed and not yes:
                    summary[key]={"segments":got["segments"],"source_tags":ways[i][1]}
        record(name+"_conditional_turn",True,"no eligible" in route(name,node(130),node(132)))
        record(name+"_isolation_after_quarantine",True,isinstance(route(name,node(132),node(133)),dict))
# Independent local WGS84 distance for short links. Integrate metric at the midpoint only (<=160m fixture).
# Relative truncation ~ O((160 / earth radius)^2); compare distances to 0.0001m and duration to 0.0001s.
def metric(i,j):
    x,y,_=nodes[i];u,v,_=nodes[j]
    lat=math.radians((v+y)/2)
    a=6378137.0
    f=1/298.257223563
    e=f*(2-f)
    k=1-e*math.sin(lat)**2
    return math.hypot(a/math.sqrt(k)*math.cos(lat)*math.radians(u-x),a*(1-e)/k**1.5*math.radians(v-y))
def oracle(i,j,mode):
    # DAG of eight mapped links. Independent depth-first enumeration and two forbidden sequences.
    ans=[]
    def walk(v,path,score,m,s):
        if v==j:ans.append((score,path,m,s));return
        for w in range(11,19):
            (a,b),t=ways[w]
            if a!=v:continue
            new=path+[w]
            if new[-2:]==[11,14] or new[-3:]==[11,12,13]:continue
            d=metric(a,b)
            sec=3.6*d/int(t['maxspeed'])
            walk(b,new,score+math.ceil((d if mode=='shortest' else sec)*1000),m+d,s+sec)
    walk(i,[],0,0.,0.)
    return [a for a in ans if a[0]==min(ans)[0]]
def compare():
    for name in ('v1','taxi','motorcar'):
        for mode in ['fastest','shortest']:
            axis=[node(i) for i in range(1,7)]
            m=matrix(name,axis,axis,objective=mode)
            for i in range(1,7):
                for j in range(1,7):
                    r=route(name,node(i),node(j),objective=mode)
                    s=m["rows"][i-1][j-1]
                    e=oracle(i,j,mode)
                    k=f'{name}_{mode}_{i}_{j}'
                    if not e:
                        record(k,["no_route","unreachable"],["no_route" if 'no route' in r else r,s["status"]])
                        continue
                    score=e[0][0]
                    t=s["metrics"]
                    matched=[x['osm_way'] for x in r['segments']]
                    def fits(q,a):return abs(q["distance_m"]-a[2])<1e-4 and abs(q["baseline_duration_s"]-a[3])<1e-4
                    geom=any(fits(r,a) and matched==a[1] for a in e) and any(fits(t,a) for a in e)
                    record(k,[score,score,True,True],[r["score"]["road_cost"],t["score"]["road_cost"],r["score"]["total"]==t["score"]["total"],geom])
                    if len(e)>1:summary[k+"_tie"]={"legal":e,"observed":matched}
                    if name=='taxi' and i==1 and j==4:summary[k+"_paths"]={"legal_minimum":e,"observed":matched}
def budgets():
    record("route_expand",True,'budget exhausted' in route("taxi",node(1),node(4),"--max-expanded","1"))
    record("route_segments",True,'segment budget' in route("taxi",node(1),node(4),"--max-segments","1"))
    record("matrix_work",True,'budget exhausted' in matrix("taxi",[node(1)],[node(4)],"--max-total-expanded","1"))
    record("matrix_segments",True,'segment budget' in matrix("taxi",[node(1)],[node(4)],"--max-segments","1"))
    q=matrix('taxi',[node(1),node(40),node(81)],[node(4),node(81)])
    record('mixed_cells',[['reachable','no_destination_snap'],['unreachable','no_destination_snap'],['no_origin_snap','no_origin_snap']],[[c['status'] for c in row] for row in q["rows"]])
    pin=dict(schema_version=2,region_id='synthetic-audit',map_release='v1',graph_sha256=summary['taxi']['sha256'],graph_profile=summary['taxi']['profile'])
    h=write('reg.json',dict(schema_version=2,entries=[dict(graph_file='taxi.zst',pin=pin)]))
    for label,a,b,patch,expected in [('ok',node(1),node(4),{},'OK'),('region',node(1),node(4),dict(region_id='other'),'REGION_INACTIVE'),('profile',node(1),node(4),dict(graph_profile='other'),'VERSION_MISMATCH'),('hash',node(1),node(4),dict(graph_sha256='0'*64),'VERSION_MISMATCH'),('release',node(1),node(4),dict(map_release='z'),'VERSION_MISMATCH'),('hole',node(1),point(46.6085,24.6085),{},'OUTSIDE_COVERAGE'),('outside',node(1),point(47,25),{},'OUTSIDE_COVERAGE'),('no_snap',node(1),node(81),{},'NO_SNAP'),('no_route',node(4),node(1),{},'NO_ROUTE')]:
        answer=cli('maps-region','--registry','reg.json','--registry-sha256',h,'--package-root','.','--region','synthetic-audit','--release','v1',req=dict(pin={**pin,**patch},operation=dict(operation="route",request=dict(origin=a,destination=b,options=dict(snap_radius_m=1)))))
        record('registry_'+label,expected,answer['status'])
def zones():
    zone=dict(id="a",layer="test",rings=[box(46.599,24.599,46.604,24.604),box(46.6001,24.6013,46.6007,24.6017)],anchors=[dict(id="a1",osm_node_id=1),dict(id="a4",osm_node_id=4)])
    other=dict(id="b",layer="test",rings=[box(46.6025,24.599,46.605,24.604)],anchors=[])
    catalog=dict(schema_version=1,region='synthetic-audit',map_release='v1',graph_sha256=summary['taxi']['sha256'],bounds=bounds,zones=[zone,other],zone_release='v1')
    h=write("zones.json",catalog)
    def z(r,d=h):return cli('map-spatial','--graph','taxi.zst','--catalog','zones.json','--catalog-sha256',d,'--bounds',*map(str,bounds),req=r,accept_failure=True)
    pin=z(dict(operation='inspect'))
    assert isinstance(pin,dict),pin
    for label,x,y,expected in [('boundary',46.599,24.6,[['a','boundary']]),('hole',46.6004,24.6015,[]),('hole_boundary',46.6001,24.6015,[['a','boundary']]),('overlap',46.603,24.6,[['a','interior'],['b','interior']])]:
        got=z(dict(operation='lookup',pin=pin,coordinate=point(x,y)))
        record('zone_'+label,expected,[[m['zone_id'],m['kind']] for m in got['lookup']['memberships']])
    axis=[dict(zone_id='a',anchor_id=a) for a in ['a1','a4']]
    got=z(dict(operation='zone_matrix',request=dict(pin=pin,origins=axis,destinations=axis)))
    summary["zone_matrix"]=got
    record("zone_directed",[["reachable","reachable"],["no_route_under_snap_policy","reachable"]],[[e['status'] for e in row] for row in got['rows']])
    record("zone_pin",True,'pin mismatch' in z(dict(operation='lookup',pin={**pin,"zone_release":"bad"},coordinate=node(1))))
    record("zone_hash",True,'checksum mismatch' in z(dict(operation='inspect'),'0'*64))
    record("zone_anchor",True,'unknown zone/anchor' in z(dict(operation='zone_matrix',request=dict(pin=pin,origins=[dict(zone_id='a',anchor_id='bad')],destinations=axis))))
    veh=dict(id='test-only',coordinate=point(46.601,24.639),accuracy_m=2.,fix_at_ms=990)
    got=z(dict(operation="road_time",request=dict(pin=pin,scope=dict(id='test',mode='synthetic'),as_of_ms=1000,max_age_ms=100,max_road_seconds=60,pickup=node(1),vehicles=[veh])))
    record("stacked_roads",'ambiguous_road',got['results'][0]['status'])
def uturns():
    for name in ('taxi','motorcar','v1'):
        for i in [140,144]:
            for allow in (True,False):
                r=route(name,node(i),node(i+3),allow_immediate_u_turns=allow)
                answer=[x['osm_way'] for x in r['segments']] if isinstance(r,dict) else "no_route" if 'no route' in r else r
                record(f"{name}_u_turn_{i}_{allow}",[70,71,71,72] if i==140 and allow else "no_route",answer)
def run():
    build()
    policy()
    policy2()
    compare()
    budgets()
    uturns()
    zones()
nodes,ways,rels={},{},{}
bounds=[46.59,24.59,46.61,24.65]
with tempfile.TemporaryDirectory() as scratch:
    os.chdir(scratch)
    run()
    os.chdir(base)
n=sum(c["status"]=="FAIL" for c in checks.values())
print(f'{len(checks)} comparisons. Deviations: {n}.')
for k,v in checks.items():
    if v["status"]=="FAIL":print(k,v)
out.write_text(json.dumps(dict(checks=checks,summary=summary,trace=trace,python=platform.python_version(),seconds=round(time.monotonic()-started,6)),ensure_ascii=False,indent=2))
if n or len(checks)!=402:
    raise SystemExit("MAPS-17.1 route or spatial regression detected")
