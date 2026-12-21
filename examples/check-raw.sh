#!/usr/bin/env bash
# Only runs generated Rust from the small arithmetic inputs below.
set -euo pipefail
export EPOXITE_BIN
ep=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
mkdir -p "$HOME/Downloads"
out=$(mktemp -d "$HOME/Downloads/epoxite-raw.XXXXXXXX")
echo "Raw recovery  $out"
cd "$out"
python3 - "$ep" <<'PY'
from pathlib import Path
import subprocess as sp,sys,os
ep=sys.argv[1]
env=dict(os.environ,CARGO_TARGET_DIR=str(Path.cwd()/"build"))
def run(*a,fail=False):
    r=sp.run(a,env=env,capture_output=True,text=True,timeout=100)
    if (r.returncode!=0)!=fail:raise SystemExit(f"{a}: {r.stdout}\n{r.stderr}")
    return r.stdout
def project(src,d,*opts):
    run(ep,"recover",src,"-o",d,*opts)
    run("cargo","build","--offline","--quiet","--manifest-path",d+"/Cargo.toml")
    return Path(d)
def check(inputs,expected):
    got=run("./build/debug/epoxite_recovered",*map(str,inputs)).strip()
    if got!=str(expected):raise SystemExit(f"{inputs} gave {got}, expected {expected}")
n=0
for cpu,fmt,code,delta in [
    ("x86_64","bin","e80400000083c003c389f801f0c3",3),
    ("x86","hex","8b44240403442408c3",0),
    ("aarch64","bits","0000010bc0035fd6",0)]:
    data=bytes.fromhex(code)
    f=Path("add."+fmt)
    f.write_bytes(data if fmt=="bin" else (code if fmt=="hex" else "".join(f"{x:08b}" for x in data)).encode())
    d=project(f,cpu,"--arch",cpu,"--strict","--base","0x1000")
    assert (d/"analysis/image.bin").read_bytes()==data
    assert "wrapping_add" in (d/"src/readable.rs").read_text()
    for x in [0,1,7,123,2**32-1]:
        for y in [0,1,5,999,2**32-1]:
            check([x,y],(x+y+delta)%2**32)
            n+=1
run(ep,"--to-rust","add.bin","-o","standalone.rs")
run("rustc","--edition=2021","standalone.rs","-o","standalone")
assert run("./standalone","4","5").strip()=="12"
Path("offset.bin").write_bytes(bytes.fromhex("deadbeef89f801f0c39089f829f0c3"))
d=project("offset.bin","offset","--base","0x1000","--entry","0x1004","--arch","x86_64","--sweep")
assert "0x100a" in (d/"analysis/coverage.tsv").read_text()
check([9,7],16)
Path("table.hex").write_text("89ff83ff017707ff24fd20000000b805000000c3b807000000c3b809000000c314000000000000001a00000000000000")
d=project("table.hex","table","--arch","x86_64","--rom")
for x,y in [(0,7),(1,9),(2,5),(100,5)]:check([x],y)
Path("unknown.bin").write_bytes(bytes(4))
run(ep,"recover","unknown.bin","--arch","aarch64","-o","gap","--strict",fail=True)
assert not Path("gap").exists()
run(ep,"recover","unknown.bin","--arch","aarch64","-o","gap")
assert not Path("gap/src/main.rs").exists()
assert "unclaimed" in Path("gap/analysis/ranges.tsv").read_text()
run(ep,"recover","add.bin","-o","gap",fail=True)
Path("long.bits").write_text("".join(f"{x:08b}" for x in bytes.fromhex("00040011")*24999+bytes.fromhex("c0035fd6")))
project("long.bits","stream","--strict")
check([1],25000)
print(f"PASS  {n} raw arithmetic checks, direct calls, jump table, byte gaps, standalone, and 800000 bits.")
PY
