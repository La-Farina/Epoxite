"""Read local DWARF DIEs and resolve function parameters, pointers and layouts."""
import os, re, subprocess, sys
file, selected = sys.argv[1:]
def clean(v):
    return "".join(c for c in v[:220] if c.isprintable())
nodes, stack = {}, []
env=dict(os.environ,LC_ALL="C",DEBUGINFOD_URLS="")
line_re=re.compile(r"\s*<(\d+)><([\da-f]+)>:.*\(DW_TAG_(\w+)\)")
attr=re.compile(r"\s*<[\da-f]+>\s+DW_AT_(name|type|low_pc|byte_size|data_member_location|const_value)\s*:\s*(.*)")
with subprocess.Popen(["readelf","-W","--debug-dump=info","--debug-dump=no-follow-links","--",file],stdout=subprocess.PIPE,env=env) as proc:
    node=None
    for raw in proc.stdout:
        line=raw.decode("utf8","replace")
        m=line_re.match(line)
        if m:
            depth, off, kind=m.groups()
            if len(nodes)>=300000:
                proc.kill()
                print("DWARF inspection limited to 300000 entries.",file=sys.stderr)
                break
            depth=int(depth)
            stack=stack[:depth]
            if depth>64 or len(stack)!=depth:
                node=None
                continue
            node=dict(kind=kind,children=[])
            nodes[int(off,16)]=node
            if stack:stack[-1]["children"].append(node)
            stack.append(node)
        elif node is not None and (m:=attr.match(line)):
            key,val=m.groups()
            val=re.sub(r"^\([^)]*\)\s*", "",val)
            val=re.sub(r"^\(offset: [^)]*\):\s*", "",val)
            if key=="type":
                t=re.search(r"<0x([0-9a-f]+)>",val)
                if t:node[key]=int(t[1],16)
            else:node[key]=clean(val.strip())
def typename(n,depth=0):
    if not n or depth>=8:return "?"
    if "name" in n:return n["name"]
    k=n["kind"]
    prefix={"pointer_type":"*","reference_type":"&","const_type":"const ","volatile_type":"volatile "}.get(k)
    if prefix:return prefix+typename(nodes.get(n.get("type")),depth+1)
    return k
def layout(n,seen,depth=0):
    if not n or id(n) in seen or depth>4 or len(seen)>80:return
    seen.add(id(n))
    if n["kind"] in ("pointer_type","reference_type","const_type","typedef"):
        layout(nodes.get(n.get("type")),seen,depth+1)
    if n["kind"] not in ("structure_type","union_type","enumeration_type"):return
    print("    ",typename(n),n.get("byte_size","?"),"bytes")
    for child in n["children"][:36]:
        k=child["kind"]
        if k=="member":
            t=nodes.get(child.get("type"))
            print("      +"+child.get("data_member_location","?"),child.get("name","?"),typename(t))
            layout(t,seen,depth+1)
        elif k=="enumerator":print("      ",child.get("name","?"),"=",child.get("const_value","?"))
        elif k=="variant_part":
            for variant in child["children"][:32]:
                if variant["kind"]=="variant":
                    print("       variant",", ".join(c.get("name","?") for c in variant["children"]))
found=0
for n in nodes.values():
    if n["kind"]!="subprogram" or "low_pc" not in n:continue
    try:a=int(n["low_pc"].split()[0],0)
    except (ValueError,IndexError):continue
    if not a or (selected and a!=int(selected,16)):continue
    args=[(c.get("name","_"),nodes.get(c.get("type"))) for c in n["children"] if c["kind"]=="formal_parameter"]
    ret=nodes.get(n.get("type"))
    print(hex(a)," DWARF ",n.get("name","?")+"("+", ".join(k+": "+typename(t) for k,t in args)+") -> "+typename(ret))
    if selected:
        seen=set()
        for _,t in args+[("",ret)]:layout(t,seen)
    found+=1
if not found:print("No matching DWARF signature. Stripped files may have only inferred types.")
