"""Generate an unseen batch of typed Rust compositions, independent of Epoxite."""
from pathlib import Path
import random
import sys

rng = random.Random(int(sys.argv[1]))
rows, bodies = [], []
prelude = """#![allow(unused_parens, dead_code)]
#[inline(always)]
fn apply<T, U, F: FnOnce(T) -> U>(v: T, f: F) -> U { f(v) }
enum Mode<T> { Add(T), Scale(T), Mask(T), Keep(T) }
#[repr(C)] pub struct Leaf { pub a: u32, pub b: u32 }
#[repr(C)] pub struct Branch<'a> { pub inner: &'a Leaf, pub bias: u32 }
#[repr(C)] pub struct Root<'a> { pub inner: &'a Branch<'a>, pub weight: u32 }
"""
types = dict(word='x:u32', pair='x:u32,y:u32', words='x:&[u32]', bytes='x:&[u8]',
             array='x:&[u32; 5]', tree="x:&Root<'_>")


def add(group, kind, expr, ty='u32'):
    name = f"case_{len(rows):04}"
    args = types[kind]
    params = ','.join(a.split(':')[1] for a in args.split(','))
    rows.append(f'{name}\t{group}\t{kind}\tfn({params})->{ty}')
    bodies.append(f'#[inline(never)]\n#[no_mangle]\npub fn {name}({args}) -> {ty} {{ {expr} }}')
    return name, ty


def op(a, b, i):
    return [f'{a}.wrapping_add({b})', f'({a} ^ {b})', f'{a}.wrapping_sub({b})',
            f'{a}.wrapping_mul({b})', f'({a} | {b})', f'({a} & {b})'][i % 6]


def batch():
    return enumerate(rng.sample(range(3, 1000, 2), 100))


for i, k in batch():
    a = op('v', k, i % 4)
    b = f'{a}.rotate_left({rng.randrange(1,32)})'
    add('generics', 'word', f'apply(x, |v| {op(b, k+26, i//4)})')

for i, k in batch():
    a = op('v', 'y', i)
    add('captures', 'pair', f'let f = |v:u32| {op(a,k,i//6)}; f(x)')

for i, k in batch():
    # The source type may disappear entirely after monomorphization.
    a = f'x.wrapping_add({k})' if i % 2 else 'x'
    tag = ['x & 3', 'x % 5', 'x >> 30', 'x'][i % 4]
    add('enums', 'word', f"""let v = {a};
    let m = match {tag} {{ 0 => Mode::Add(v), 1 => Mode::Scale(v),
       2 => Mode::Mask(v), _ => Mode::Keep(v) }};
    match m {{ Mode::Add(t) => t.wrapping_add({k}), Mode::Scale(t) => t.wrapping_mul({k}),
      Mode::Mask(t) => t ^ {k+1}, Mode::Keep(t) => t }}""")

targets = []
for i, k in batch():
    pred = ['<', '>', '==', '!=', '<=', '>='][i % 6]
    test = f'x {pred} {k}' if i % 3 else f'(x & {k}) {pred} 1'
    targets.append(add('tests', 'word', test, 'bool'))

for i, k in batch():
    if i % 2:
        t = add('options', 'word', f'x.checked_{"add" if i%4==1 else "sub"}({k})', 'Option<u32>')
    else:
        t = add('results', 'word', f'if x <= {k} {{ Ok(x) }} else {{ Err({k+2}) }}', 'Result<u32,u32>')
    targets.append(t)

for i, k in batch():
    target, ty = targets[2*i + i%2]
    arg = op('x', k, i % 4)
    add('calls', 'word', f'{target}({arg})', ty)

for i, k in batch():
    val = op('x.inner.inner.a', 'x.inner.inner.b', i)
    val = op(val, 'x.inner.bias', i//6)
    val = op(val, 'x.weight', i//36)
    add('records', 'tree', op(val, k, i%4))

for i, k in batch():
    term = op('v', k, i)
    reduced = op('acc', term, i//6)
    add('iterators', 'words', f'x.iter().copied().fold({k+6}u32, |acc, v| {reduced})')

for i, k in batch():
    term = op('u32::from(v)', k, i)
    expr = op('acc', term, i//6)
    add('bytes', 'bytes', f'x.iter().fold({k+4}u32, |acc, &v| {expr})')

for i, k in batch():
    a, b = rng.sample(range(4), 2)
    val = op(f'x[{a}]', f'x[{b}]', i)
    val = op(val, 'x[4]', i//6)
    add('arrays', 'array', op(val, k, i%4))

assert len(rows) == 1000
Path('cases.tsv').write_text('\n'.join(rows)+'\n')
Path('fixture.rs').write_text(prelude+'\n'.join(bodies)+'\nfn main() {}\n')
