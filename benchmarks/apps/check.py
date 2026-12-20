"""Compare exactly the two fresh builds against the native fixture."""
import subprocess
import sys
from pathlib import Path

mode = sys.argv[1]
cases = [[], [b'x', b'y']]
if mode == 'length':
    cases += [[v] for v in (b'', b'abc', b'a b', b'\xff', 'Δ🌍'.encode(),
                             b'%d %s', b'a\nb', b'x'*511)]
else:
    cases += [[b'missing file']]
    for i, data in enumerate([b'',b'abc',b'\0abc', b'\n', b'\x80', b'\xff', b'\x01 \xaa']):
        path = f'sample {i}'
        Path(path).write_bytes(data)
        cases.append([path.encode()])

def run(exe,args):
    result = subprocess.run([exe,*args],capture_output=True,timeout=5)
    if result.returncode < 0:
        raise SystemExit(f'Signal {-result.returncode} in {exe}')
    return result.returncode, result.stdout, result.stderr

for i,args in enumerate(cases):
    expected = run('./program',args)
    for exe in ['./recovered','./out/debug/epoxite_recovered']:
        got = run(exe,args)
        if got != expected:
            raise SystemExit(f'WRONG  {mode} input {i}, {exe} expected {expected!r}, got {got!r}')
print(f'PASS  {mode} matched stdout, stderr and exit status in {len(cases)} cases for both builds.')
