#!/usr/bin/env bash
# Execute only the translations of self-generated test fixtures.
set -euo pipefail
ep=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
mkdir -p "$HOME/Downloads"
out=$(mktemp -d "$HOME/Downloads/epoxite-stream.XXXXXXXX")
echo "Arithmetic stream tests  $out"
cd "$out"
unset CARGO_TARGET_DIR
python3 - "$ep" <<'PY'
from pathlib import Path
import random,struct,subprocess,sys
ep=sys.argv[1]
def run(*a,fail=False):
    r=subprocess.run(a,text=True,capture_output=True,timeout=240)
    if (r.returncode!=0)!=fail:raise SystemExit(str(a)+'\n'+r.stdout[-300:]+'\n'+r.stderr[-800:])
    return r.stdout
randomizer=random.Random(137)
def generate(n):
    for i in range(n):
        op=randomizer.choice('+-^+-')
        if op!='^' and randomizer.randrange(2):
            yield op,randomizer.randrange(4096)
        else:
            yield op,randomizer.choice('bcd')
def encode(op,x):
    if isinstance(x,str):
        name={'+':11,'-':75,'^':74}[op]
        return name<<24|(ord(x)-97)<<16
    return (17 if op=='+' else 81)<<24 | x<<10
def validate(name,ops,big=False):
    inputs=[(0,0,0,0),(1,2,3,4),(-2**31,2**31-1,-1,1),(111,-89,1234567,-7654321)]
    values=[a[0] for a in inputs]
    data=bytearray()
    for op,x in ops:
        data.extend(struct.pack('<I',encode(op,x)))
        for j,v in enumerate(values):
            r=x if isinstance(x,int) else v if x=='a' else inputs[j][ord(x)-97]
            values[j]=(v+r if op=='+' else v-r if op=='-' else v^r)&0xffffffff
    data.extend(bytes.fromhex('c0035fd6'))
    f=Path(name+'.bin')
    f.write_bytes(data)
    if big:assert len(data)==3200000
    d=Path(name)
    run(ep,'recover',f,'--arch','aarch64','--expand','--strict','-o',d)
    source=(d/'src/main.rs').read_text()
    expanded=d/'analysis/expanded.rs'
    assert 'OPERATIONS' not in source and 'split_ascii' not in source
    info=(d/'analysis/optimizer.tsv').read_text().splitlines()[1].split()
    if name=='repeat':assert 'for _ in 0..' in source and info[2]=='native'
    if name=='chunks':assert 'fn part_1' in source
    if name in ['medium','large']:assert info[2]=='packed'
    run('cargo','test','--offline','--quiet','--manifest-path',d/'Cargo.toml')
    run('cargo','build','--offline','--quiet','--manifest-path',d/'Cargo.toml')
    binaries=[d/'target/debug/epoxite_recovered']
    if name=='medium':
        run(ep,'--to-rust',f,'-o','single.rs')
        for src,exe in [(expanded,'expanded'),('single.rs','single')]:
            run('rustc','--edition=2021',src,'-o',exe)
            binaries.append('./'+exe)
    for exe in binaries:
        for args,value in zip(inputs,values):
            expected=value if value<2**31 else value-2**32
            assert int(run(exe,*map(str,args)))==expected
    print(f"PASS  {name}  {info[0]} operations, {info[1]} stages, {info[2]}, {len(source)} source bytes")
validate('repeat',[('+','b'),('^','c'),('-','d'),('^','b')]*8000)
validate('chunks',generate(1800))
validate('reset',[('+','d'),('^','a'),('+','b')]+[('+','a')]*31+[('-','c'),('^','b')])
validate('medium',generate(8500))
validate('large',generate(799999),True)
bad=Path("invalid.bin")
bad.write_bytes(bytes(4)+bytes.fromhex("0000004bc0035fd6"))
run(ep,'recover',bad,'--arch','aarch64','--expand','-o','invalid',fail=True)
assert not Path("invalid").exists()
PY
