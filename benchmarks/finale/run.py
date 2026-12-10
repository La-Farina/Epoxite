#!/usr/bin/env python3
"""Blind five-language recovery benchmark. Logs and exports stay in one fresh run directory."""
import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import signal
import subprocess
import sys
import tempfile
from cases import cases

ROOT = Path(__file__).resolve().parent
STAGES = ['c','python','cpp','java','go']


def invoke(args, data=b'', timeout=120, cwd=None):
    p = subprocess.Popen(list(map(str, args)), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, cwd=cwd, start_new_session=True,
                         env={**os.environ,'LC_ALL':'C','GOTOOLCHAIN':'local','GOPROXY':'off','CGO_ENABLED':'0'})
    try:
        out, err = p.communicate(data, timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        p.communicate()
        raise RuntimeError(f'timeout after {timeout}s: {args[0]}')
    return p.returncode,out,err


def logged(args, d, name, cwd=None):
    (d/(name+'.argv.json')).write_text(json.dumps(list(map(str,args)))+'\n')
    rc,out,err=invoke(args,timeout=300,cwd=cwd)
    (d/(name+'.out')).write_bytes(out)
    (d/(name+'.err')).write_bytes(err)
    if rc:
        raise RuntimeError(f'{name} exited {rc}; see {d.name}/{name}.err')
    return out


def compile_stage(stage,d):
    src=ROOT/'src'
    artifact=d/'program'
    if stage=='c':
        logged([os.getenv('CC','cc'),'-std=c11','-O2',src/'decode.c','-o',artifact],d,'compile')
    elif stage=='cpp':
        logged([os.getenv('CXX','c++'),'-std=c++17','-O2',src/'routes.cpp','-o',artifact],d,'compile')
    elif stage=='go':
        go=os.getenv('GO','go')
        logged([go,'version'],d,'go-version')
        logged([go,'build','-buildvcs=false','-trimpath','-o',artifact,src/'report.go'],d,'compile')
    elif stage=='python':
        artifact=d/'revisions.pyc'
        logged([sys.executable,'-c',
                'import py_compile,sys; py_compile.compile(sys.argv[1],sys.argv[2],dfile="revisions.py",doraise=True)',
                src/'revisions.py',artifact],d,'compile')
        return artifact,[sys.executable,artifact]
    elif stage=='java':
        java=os.getenv('JAVA','java')
        javac=os.getenv('JAVAC') or shutil.which('javac')
        compiler=[javac] if javac else [java,'-m','jdk.compiler/com.sun.tools.javac.Main']
        logged([*compiler,'-encoding','UTF-8','-d',d,src/'Dispatch.java'],d,'compile')
        return d/'Dispatch.class',[java,'-cp',d,'Dispatch']
    return artifact,[artifact]


def verify(argv,vectors,index,d,prefix):
    matched=0
    failed=[]
    for name,v in vectors.items():
        rc,out,err=invoke(argv,v[index],timeout=10)
        if (rc,out,err)==(0,v[index+1],b''):
            matched+=1
        else:
            failed.append(name)
            (d/(prefix+'-'+name+'.out')).write_bytes(out)
            (d/(prefix+'-'+name+'.err')).write_bytes(err)
    return matched,failed


def recover(epoxite,artifact,d):
    # Preserve the emitted source even when the export is library-only.
    try:
        dump=logged([epoxite,artifact,'--dump-rust'],d,'dump')
    except RuntimeError as err:
        dump=b''
        (d/'dump-status.txt').write_text(str(err)+'\n')
    project=d/'export'
    try:
        logged([epoxite,artifact,'--export',project],d,'export')
    except RuntimeError:
        if not dump: raise
        logged(['rustc','--edition=2021','--crate-name','finale_recovered',d/'dump.out','-o',d/'recovered'],d,'rustc')
        return [d/'recovered']
    if not (project/'Cargo.toml').is_file(): raise RuntimeError('export has no Cargo.toml')
    build=logged(['cargo','build','--release','--offline','--message-format=json'],d,'cargo',cwd=project)
    messages=[json.loads(line) for line in build.splitlines()]
    targets=[m['executable'] for m in messages if m.get('reason')=='compiler-artifact' and m.get('executable') and 'bin' in m['target']['kind']]
    if not targets: raise RuntimeError('generated Rust library compiled; no executable entry point')
    if len(targets)!=1: raise RuntimeError(f'{len(targets)} executable targets; pipeline entry ambiguous')
    return [targets[0]]


def pipeline(programs,vectors,d,label):
    if any(s not in programs for s in STAGES): return None
    passed=0
    for name,v in vectors.items():
        data=v[0]
        for s in STAGES:
            rc,data,err=invoke(programs[s],data,timeout=10)
            if rc or err:
                (d/f'{label}-{name}-{s}.err').write_bytes(err)
                break
        else:
            if data==v[-1]:
                passed+=1
                continue
        (d/f'{label}-{name}.actual').write_bytes(data)
    return passed


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--epoxite',default=os.getenv('EPOXITE','epoxite'))
    parser.add_argument('--originals-only',action='store_true')
    args=parser.parse_args()
    base=ROOT/'results'; base.mkdir(exist_ok=True)
    job=Path(tempfile.mkdtemp(dir=base,prefix='run-'))
    print('Results:',job,flush=True)
    ep=shutil.which(args.epoxite)
    if ep: ep=str(Path(ep).resolve())
    if ep and not args.originals_only:
        logged([ep,'--help'],job,'epoxite-help')
    vectors=cases()
    for name, seq in vectors.items():
        case=job/'cases'/name; case.mkdir(parents=True)
        for label,data in zip(['input.bin','decoded.txt','edges.txt','routes.txt','ranked.txt','report.txt'],seq):
            (case/label).write_bytes(data)
    summary={'machine':platform.machine(),'epoxite':ep,'cases':len(vectors),'stages':{}}
    originals={}; recovered={}
    for i,stage in enumerate(STAGES):
        d=job/stage; d.mkdir()
        row={}; summary['stages'][stage]=row
        try:
            artifact,argv=compile_stage(stage,d)
            n,bad=verify(argv,vectors,i,d,'original')
            row.update(original_passed=n,original_failed=bad)
            if i==0:
                for data in (b'',b'BAD!',b'RTE1\x00'):
                    rc,_,_=invoke(argv,data)
                    if rc!=2: raise RuntimeError('decoder failed malformed framing check')
            if bad: raise RuntimeError('original disagrees with stage oracle')
            originals[stage]=argv
            if args.originals_only:
                row['status']='original verified'
            elif not ep:
                row['status']='Epoxite unavailable'
            else:
                argv=recover(ep,artifact,d)
                n,bad=verify(argv,vectors,i,d,'rust')
                row.update(rust_passed=n,rust_failed=bad)
                if i==0:
                    row['rust_frame_errors_passed']=all(invoke(argv,data)[0]==2 for data in (b'',b'BAD!',b'RTE1\x00'))
                    if not row['rust_frame_errors_passed']: raise RuntimeError('recovered decoder disagrees on malformed frames')
                if bad: raise RuntimeError('generated executable disagrees with stage oracle')
                recovered[stage]=argv; row['status']='recovered executable verified'
        except (OSError,ValueError,RuntimeError) as err:
            row['status']=str(err)
        print(f"{stage:7} original {row.get('original_passed','–')}/{len(vectors)} | Rust {row.get('rust_passed','–')}/{len(vectors)} | {row['status']}",flush=True)
        (job/'summary.json').write_text(json.dumps(summary,indent=2)+'\n')
    for label,programs in [('original',originals),('recovered',recovered)]:
        if label=='recovered' and args.originals_only: continue
        n=pipeline(programs,vectors,job,label)
        summary[label+'_pipeline_passed']=n
        print(f'{label} pipeline: '+('incomplete' if n is None else f'{n}/{len(vectors)}'))
    (job/'summary.json').write_text(json.dumps(summary,indent=2)+'\n')
    key='original' if args.originals_only else 'recovered'
    return int(summary[key+'_pipeline_passed']!=len(vectors))


if __name__=='__main__':
    sys.exit(main())
