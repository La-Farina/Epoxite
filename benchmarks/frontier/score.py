"""Join only after stripped recovery. Have rustc check each proposed signature."""
import collections
import re
import subprocess as sp
from pathlib import Path

cases = [row.split('\t') for row in Path('cases.tsv').read_text().splitlines()]
nm = sp.check_output(['nm', '-n', '--defined-only', 'program'], text=True)
address = {n: hex(int(a,16)) for a,n in re.findall(r'^(\w+)\s+\w\s+(case_\d+)$', nm, re.M)}
names = {r[0]:r[2] for r in (s.split('\t') for s in Path('project/analysis/names.tsv').read_text().splitlines()) if len(r)>2}
sources = '\n'.join(p.read_text() for p in Path('project/src').glob('*.rs'))
opts = ['rustc','--edition=2021','-Awarnings','-Coverflow-checks=no','--extern','recovered=librecovered.rlib']
status, candidates, probes, checks = {}, [], [], {}
for name, group, kind, sig in cases:
    addr = address[name]
    fn = names.get(addr, '-')
    tag = '\t'.join([name, group, addr, fn])
    status[name] = tag+'\tmissing\t0'
    if not re.fullmatch(r'[a-zA-Z_]\w*',fn):
        continue
    call = f'recovered::{fn}'
    if kind == 'tree':
        # Use safe struct literals and check their types. Never transmute a reference.
        suffix = addr[2:].upper()
        root, branch, leaf = (t+suffix for t in ['Envelope','Branch','Fields'])
        if not all('pub struct '+t in sources for t in [root,branch,leaf]):
            status[name] = tag+'\tincompatible\t0'
            continue
        sig = sig.replace('Root', 'recovered::'+root)
        call = (f'|x| recovered::{fn}(&recovered::{root} {{ field_8: x.weight, inner: '
                f'&recovered::{branch} {{ field_8: x.inner.bias, inner: '
                f'&recovered::{leaf} {{ field_0: x.inner.inner.a, field_4: x.inner.inner.b }} }} }})')
    if kind == 'pair':
        call = f'|v| {call}(v.0, v.1)'
    ref = f'reference::{name}' if kind != 'pair' else f'|v| reference::{name}(v.0, v.1)'
    checks[name] = f'check("{tag}", &{kind}[..], {ref}, {call});'
    probes.append(f'const _: {sig} = recovered::{fn};')
    candidates.append(name)
    status[name] = tag+'\tincompatible\t0'
Path('probe.rs').write_text('\n'.join(probes)+'\n')
pr = sp.run(opts+['--crate-type=lib','--emit=metadata','--error-format=short','probe.rs'],
            text=True,stderr=sp.PIPE)
Path('probe.log').write_text(pr.stderr)
bad = set()
if pr.returncode:
    for line in pr.stderr.splitlines():
        m = re.match(r'^probe.rs:(\d+):\d+: error\[E0308\]',line)
        if m:
            bad.add(candidates[int(m[1])-1])
        elif 'error' in line and not line.startswith('error: aborting due'):
            raise SystemExit(line)
    if not bad:
        raise SystemExit(pr.stderr)
selected = [n for n in candidates if n not in bad]
Path('selected.rs').write_text('{\n'+'\n'.join(checks[n] for n in selected)+'\n}\n')
sp.run(opts+['compare.rs','-o','compare'],check=True)
out = sp.check_output(['./compare'],timeout=120,text=True)
assert [s.split('\t')[0] for s in out.splitlines()] == selected
for row in out.splitlines():
    status[row.split('\t')[0]] = row
Path('scores.tsv').write_text('name\tcategory\taddress\ttranslation\tstatus\tcomparisons\n'+'\n'.join(status.values())+'\n')
counts = collections.Counter()
groups = collections.defaultdict(collections.Counter)
matched = 0
for row in status.values():
    n,g,a,fn,s,c = row.split('\t')
    groups[g][s] += 1
    counts[s] += 1
    matched += int(c)
    if s=='wrong':
        print('WRONG', n, a, fn)
for g, count in groups.items():
    print(f"  {g:12} {count['pass']}/{sum(count.values())}")
print(f"Report  {Path.cwd()}/scores.tsv")
print(f"Frontier  {counts['pass']}/1000 passed, {counts['missing']} missing, "
      f"{counts['incompatible']} incompatible, {counts['wrong']} wrong, "
      f"{matched} matched comparisons, {len(set(address.values()))} distinct addresses")
if len(status)!=1000 or not counts['pass'] or counts['wrong']:
    raise SystemExit(1)
