"""Generate an independent set of composed functions. No Epoxite output is read."""
from pathlib import Path
import sys

groups = {
    'word': ('x:u32', 'u32'), 'pair': ('x:u32, y:u32','u32'),
    'test': ('x:u32','bool'), 'maybe': ('x:u32','Option<u32>'),
    'fallback': ('x:Option<u32>', 'u32'),
    'single': ('x:f32, y:f32','f32'), 'double': ('x:f64, y:f64','f64'),
    'words': ('x:&[u32]', 'u32'), 'bytes': ('x:&[u8]', 'u32'),
    'array': ('x:&[u32; 5]', 'u32'), 'vector': ('x:&[u8]', 'Vec<u8>'),
    'map': ('x:&[u32]', 'Vec<u32>'), 'sets': ('x:&[u32]', 'usize'),
}
rows, bodies = [], []
def add(group, expr):
    name = f"survey_{len(rows):03}"
    args, ret = groups[group]
    sig = 'fn(' + ','.join(a.split(':')[1] for a in args.split(',')) + f')->{ret}'
    rows.append('\t'.join([name,group,sig]))
    bodies.append(f'#[inline(never)]\n#[no_mangle]\npub fn {name}({args}) -> {ret} {{ {expr} }}')

# Constants may be varied without changing either the scoring program or the lifter.
seed = int(sys.argv[1]) if len(sys.argv)>1 else 0
assert 0 <= seed <= 10000
n = 0
def k():
    global n
    n += 1
    return 17 + ((n*103 + seed*197) % 991)
for a in ['x.wrapping_add(@)', 'x.wrapping_sub(@)', 'x.wrapping_mul(@)',
          'x.rotate_left(9)', 'x.swap_bytes()', '!x', 'x ^ @', 'x | @',
          'x & @', 'x >> 3', 'x << 7', 'x.saturating_sub(@)', 'x.min(@)',
          'x.max(@)', 'x.wrapping_neg()', 'x.reverse_bits()', 'x.count_ones()',
          'x / 7', 'x % 97', 'x.abs_diff(@)']:
    for b in ['.wrapping_add(@)', '.rotate_right(5)', '.wrapping_mul(@)', ' ^ @']:
        add('word','('+a.replace('@',str(k()))+')'+b.replace('@',str(k())))
for a in ['x.wrapping_add(y)', 'x.wrapping_sub(y)', 'x.wrapping_mul(y)', 'x | y',
          'x ^ y', 'x & y', 'x.min(y)', 'x.max(y)', 'x.abs_diff(y)', 'x.rotate_left(y)',
          'x.wrapping_shr(y)', 'x.saturating_add(y)']:
    for b in ['.wrapping_sub(@)', '.rotate_left(11)', '.wrapping_mul(@)', ' ^ @',
              '.wrapping_add(x)', '.wrapping_sub(y)']:
        add('pair','('+a+')'+b.replace('@',str(k())))
for a in ['x','x.wrapping_add(77)','x ^ 0x0240_0603','x.rotate_right(3).wrapping_add(1)']:
    for b in ['< @', '> @', '== @', '!= @', '& @ == 0', '& @ != 0',
              '% @ == 0', '.is_power_of_two()', '.count_ones() > 5',
              '.wrapping_sub(@) < 14', '.leading_zeros() == 9', '>> 12 == @']:
        add('test',f'({a}) '+b.replace('@',str(k())))
for _ in range(5):
    for b in ['x.checked_add(@)', 'x.checked_mul(@)','x.checked_sub(@)',
              '(x <= @).then_some(x)', '(x > @).then_some(x-@)',
              '(x < @).then_some(x+10)', 'x.checked_shl(@ % 32)',
              'if x==@ {None} else {Some(x ^ @)}']:
        add('maybe',b.replace('@',str(k())))
for group in ['single','double']:
    for a in ['x + y','x - y','x * y','x / y','(x-2.0*y).abs()','x.mul_add(y, 0.75)']:
        for b in ['.sqrt()', '.abs() + 1.25', '* 3.5', '/ 7.0', ' - y', ' + x',
                  ' * x + y', '.mul_add(x,y)', '.powi(2)', ' / (x + 0.25)']:
            add(group,'('+a+')'+b)
for a in ['v','v+3','v*5','v ^ 0x7261','v.rotate_left(11)','v & 127',
          'v.wrapping_mul(v)','v.swap_bytes()','v >> 2','v | 1']:
    for b in ['a + t','a ^ t','a.wrapping_mul(3) + t','a.rotate_left(7) ^ t','a.max(t)']:
        add('words',f'x.iter().fold(0u32,|a,&v|{{let t={a}; {b}}})')
for _ in range(10):
    add('fallback',f'x.unwrap_or({k()})')
    add('vector',f'x.iter().copied().filter(|&b| b!={k()%256}).collect()')
    add('map',f'x.iter().map(|&v| v+{k()}).collect()')
for a in ['v','v >> 3','v & 63','v ^ 97','v | 8','v.reverse_bits()','v.rotate_left(3)','v.wrapping_add(21)']:
    for b in ['a + t','a ^ t','a.wrapping_mul(31) ^ t','a.rotate_right(7)+t','a.max(t)']:
        add('bytes',f'x.iter().fold(0u32,|a,&v|{{let t=u32::from({a}); {b}}})')
for i in range(4):
    for op in ['+', '-', '^', '*']:
        add('array',f'x[{i}] {op} x[4]')
for expr in ['x.iter().collect::<std::collections::HashSet<_>>().len()',
             'x.iter().enumerate().map(|(i,v)|(v,i)).collect::<std::collections::HashMap<_,_>>().capacity()',
             'x.iter().collect::<std::collections::BTreeSet<_>>().len()',
             'x.iter().copied().collect::<std::collections::BTreeSet<_>>().range(..40u32).count()']:
    add('sets',expr)
assert len(rows) == len(set(bodies)) == 500
Path('cases.tsv').write_text('\n'.join(rows)+'\n')
Path('fixture.rs').write_text('#![allow(unused_parens, dead_code)]\n'+'\n'.join(bodies)+'\nfn main() {}\n')
