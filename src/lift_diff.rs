//! Compare two independent recoveries without executing either input.
//! Match unique names first. For stripped functions, require unique byte
//! sequences or identical generated text (excluding the declaration name).
use super::*;
const USAGE: &str =
    "epoxite diff OLD NEW [--all] [--tsv] [--function KEY [--against KEY]] [--raw ARCH]";

struct Item<'a> {
    f: &'a Function,
    bytes: Option<&'a [u8]>,
    rust: Option<&'a str>,
    status: &'a str,
}
impl Item<'_> {
    fn named(&self) -> bool {
        let n = self.f.name.as_str();
        !n.is_empty()
            && !n.starts_with("sub_")
            && !n.starts_with("recovered_")
            && !n.starts_with('.')
    }
    fn body(&self) -> Option<&str> {
        self.rust?.split_once('(').map(|p| p.1)
    }
    fn label(&self) -> String {
        let name = if self.named() {
            self.f.name.escape_default().to_string()
        } else {
            ident(self.f)
        };
        format!("{:#x} {}", self.f.address, name)
    }
}

fn unique<'a, K: Ord>(
    entries: impl Iterator<Item = (K, usize)> + 'a,
) -> BTreeMap<K, Option<usize>> {
    let mut m = BTreeMap::new();
    for (k, i) in entries {
        m.entry(k).and_modify(|p| *p = None).or_insert(Some(i));
    }
    m
}

// Only take top-level generated functions. A duplicate declaration,
// incomplete block or non-readable status provides no Rust evidence.
fn items<'a>(b: &'a BinaryInfo, out: &'a Output) -> Vec<Item<'a>> {
    let statuses = out
        .report
        .lines()
        .filter_map(|s| {
            let mut t = s.split('\t');
            let addr = u64::from_str_radix(t.next()?.strip_prefix("0x")?, 16).ok()?;
            Some((addr, t.nth(1)?))
        })
        .collect::<BTreeMap<_, _>>();
    let mut bodies = BTreeMap::new();
    let mut active = None;
    let mut start = 0;
    for line in out.source.split_inclusive('\n') {
        if let Some((n, _)) = line.strip_prefix("pub fn ").and_then(|s| s.split_once('(')) {
            active = Some((n, start));
        }
        start += line.len();
        if line.trim_end() == "}" || line.trim_end().ends_with('}') && line.starts_with("pub fn ") {
            if let Some((n, p)) = active.take() {
                let body = out.source[p..start].trim_end();
                bodies
                    .entry(n)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(body));
            }
        }
    }
    b.funcs
        .iter()
        .map(|f| {
            let status = statuses.get(&f.address).copied().unwrap_or("unknown");
            let rust = if status == "readable" {
                bodies.get(ident(f).as_str()).copied().flatten()
            } else {
                None
            };
            let bytes = f
                .offset
                .checked_add(f.size)
                .filter(|_| f.size > 0)
                .and_then(|e| b.data.get(f.offset..e));
            Item {
                f,
                bytes,
                rust,
                status,
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Pair {
    left: Option<usize>,
    right: Option<usize>,
    via: &'static str,
}
fn pairs(old: &[Item], new: &[Item], arch: bool) -> Vec<Pair> {
    let mut taken = vec![false; new.len()];
    let mut by_left = vec![None; old.len()];
    // Count duplicates in the entire file. Removing previously matched
    // ranges first could turn repeated helpers into false unique matches.
    for via in ["name", "bytes", "rust"] {
        if via == "bytes" && !arch {
            continue;
        }
        fn index<'a>(xs: &'a [Item<'a>], via: &str) -> BTreeMap<&'a [u8], Option<usize>> {
            unique(xs.iter().enumerate().filter_map(|(i, f)| {
                let key = match via {
                    "name" if f.named() => f.f.name.as_bytes(),
                    "bytes" if (8..=65536).contains(&f.f.size) => f.bytes?,
                    "rust" => f.body()?.as_bytes(),
                    _ => return None,
                };
                Some((key, i))
            }))
        }
        let a = index(old, via);
        let b = index(new, via);
        for (k, i) in a {
            let (Some(i), Some(&Some(j))) = (i, b.get(k)) else {
                continue;
            };
            if by_left[i].is_some() || taken[j] {
                continue;
            }
            // Two different explicit names may legitimately share one body.
            if old[i].named() && new[j].named() && old[i].f.name != new[j].f.name {
                continue;
            }
            by_left[i] = Some((j, via));
            taken[j] = true;
        }
    }
    let mut out = Vec::new();
    for (i, p) in by_left.into_iter().enumerate() {
        let (right, via) = p.map_or((None, "old-only"), |(j, v)| (Some(j), v));
        out.push(Pair {
            left: Some(i),
            right,
            via,
        });
    }
    out.extend(
        taken
            .iter()
            .enumerate()
            .filter(|(_, t)| !**t)
            .map(|(j, _)| Pair {
                left: None,
                right: Some(j),
                via: "new-only",
            }),
    );
    out
}

fn comparison<T: PartialEq>(a: Option<T>, b: Option<T>) -> &'static str {
    match (a, b) {
        (Some(x), Some(y)) => {
            if x == y {
                "same"
            } else {
                "different"
            }
        }
        (None, Some(_)) => "new-only",
        (Some(_), None) => "old-only",
        _ => "-",
    }
}

#[derive(Default)]
struct Options<'a> {
    tsv: bool,
    all: bool,
    raw: Option<&'a str>,
    key: Option<&'a str>,
    against: Option<&'a str>,
}
fn render(old: &[Item], new: &[Item], ps: Vec<Pair>, o: &Options, arch: bool) -> String {
    let mut list = String::new();
    let (mut matched, mut changed, mut unpaired, mut shown) = (0, 0, 0, 0);
    if o.tsv {
        list.push_str("match\told_address\tnew_address\told_name\tnew_name\told_status\tnew_status\tbytes\trust\n")
    }
    for p in ps {
        let (l, r) = (p.left.map(|i| &old[i]), p.right.map(|i| &new[i]));
        let bytes = if !arch {
            "-"
        } else {
            comparison(l.and_then(|x| x.bytes), r.and_then(|x| x.bytes))
        };
        let rust = comparison(l.and_then(|x| x.body()), r.and_then(|x| x.body()));
        let status1 = l.map_or("-", |x| x.status);
        let status2 = r.map_or("-", |x| x.status);
        let equal = bytes == "same" && matches!(rust, "same" | "-") && status1 == status2;
        if l.is_some() && r.is_some() {
            matched += 1;
            if !equal {
                changed += 1
            }
        } else {
            unpaired += 1
        }
        if o.tsv {
            let addr = |x: Option<&Item>| x.map_or("-".into(), |x| format!("{:#x}", x.f.address));
            let name =
                |x: Option<&Item>| x.map_or("-".into(), |x| x.f.name.escape_default().to_string());
            writeln!(
                list,
                "{}\t{}\t{}\t{}\t{}\t{status1}\t{status2}\t{bytes}\t{rust}",
                p.via,
                addr(l),
                addr(r),
                name(l),
                name(r)
            )
            .unwrap();
            continue;
        }
        if o.key.is_none() && !o.all && (equal || shown >= 40) {
            continue;
        }
        shown += 1;
        writeln!(
            list,
            "{}  ->  {}  [{}]  {status1} -> {status2}  bytes {bytes}  Rust {rust}",
            l.map_or("—".into(), |x| x.label()),
            r.map_or("—".into(), |x| x.label()),
            p.via
        )
        .unwrap();
        if o.key.is_some() {
            for (endpoint, side) in [("Old", l), ("New", r)] {
                writeln!(
                    list,
                    "\n{endpoint}  {}",
                    side.map_or("unpaired".into(), |x| x.label())
                )
                .unwrap();
                if let Some(text) = side.and_then(|x| x.rust) {
                    for line in text.lines() {
                        writeln!(
                            list,
                            "{}",
                            line.chars()
                                .map(|c| if c.is_control() { '�' } else { c })
                                .collect::<String>()
                        )
                        .unwrap();
                    }
                } else {
                    list.push_str("No readable Rust available.\n")
                }
            }
        }
    }
    if o.tsv {
        return list;
    }
    let mut out=format!("{matched} matched   {changed} with differences or incomparable bytes   {unpaired} unpaired\n");
    out.push_str("Matches describe local bytes or generated text. Behavior and dependencies are unverified.\n");
    if !arch {
        out.push_str("Different architectures. Machine bytes are not compared.\n")
    }
    if o.key.is_none() && !o.all && changed + unpaired > shown {
        writeln!(
            out,
            "Showing {shown} entries. Use --all or --tsv for the full list."
        )
        .unwrap()
    }
    out + &list
}

pub(crate) fn command(args: &[String]) -> io::Result<()> {
    let mut o = Options::default();
    let mut it = args.iter().skip(1).map(String::as_str);
    let mut files = vec![];
    let usage = || io::Error::other(USAGE);
    while let Some(a) = it.next() {
        match a {
            "--all" => o.all = true,
            "--tsv" => o.tsv = true,
            "--raw" if o.raw.is_none() => o.raw = Some(it.next().ok_or_else(usage)?),
            "--function" if o.key.is_none() => o.key = Some(it.next().ok_or_else(usage)?),
            "--against" if o.against.is_none() => o.against = Some(it.next().ok_or_else(usage)?),
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            "--" => {
                files.extend(it);
                break;
            }
            x if x.starts_with('-') => return Err(usage()),
            x => files.push(x),
        }
    }
    if files.len() != 2 || o.against.is_some() && o.key.is_none() {
        return Err(usage());
    }
    let a = insight::open(files[0], o.raw)?;
    let b = insight::open(files[1], o.raw)?;
    if a.truncated || b.truncated {
        return Err(io::Error::other("Cannot compare truncated inputs"));
    }
    let left = o.key.map(|s| insight::name(&a, s)).transpose()?;
    let right = o.against.map(|s| insight::name(&b, s)).transpose()?;
    let (x, y) = (recover(&a, false)?, recover(&b, false)?);
    let (old, new) = (items(&a, &x), items(&b, &y));
    let arch = a.arch == b.arch;
    let ps = if let (Some(l), Some(r)) = (left, right) {
        vec![Pair {
            left: Some(
                old.iter()
                    .position(|f| f.f.address == l)
                    .ok_or_else(usage)?,
            ),
            right: Some(
                new.iter()
                    .position(|f| f.f.address == r)
                    .ok_or_else(usage)?,
            ),
            via: "selected",
        }]
    } else {
        pairs(&old, &new, arch)
            .into_iter()
            .filter(|p| left.is_none_or(|a| p.left.is_some_and(|i| old[i].f.address == a)))
            .collect()
    };
    let result = render(&old, &new, ps, &o, arch);
    match io::stdout().lock().write_all(result.as_bytes()) {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        r => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn function(name: &str, address: u64) -> Function {
        Function {
            name: name.into(),
            address,
            offset: 0,
            size: 8,
        }
    }
    fn item<'a>(f: &'a Function, rust: Option<&'a str>) -> Item<'a> {
        Item {
            f,
            bytes: Some(b"abcdefgh"),
            status: "readable",
            rust,
        }
    }
    #[test]
    fn duplicate_helpers_stay_unpaired() {
        let a = function("sub_1", 1);
        let b = function("sub_2", 2);
        let ps = pairs(&[item(&a, None), item(&b, None)], &[item(&a, None)], true);
        assert_eq!(ps.len(), 3);
        assert!(ps.iter().all(|p| p.left.is_none() || p.right.is_none()));
    }
    #[test]
    fn addresses_and_cross_arch_bytes_are_insufficient() {
        let a = function("sub_1", 1);
        let b = function("sub_2", 2);
        assert_eq!(pairs(&[item(&a, None)], &[item(&a, None)], false).len(), 2);
        let xs = [item(&a, Some("pub fn f() -> u32 { 3 }"))];
        let ys = [item(&b, Some("pub fn g() -> u32 { 3 }"))];
        assert_eq!(pairs(&xs, &ys, false)[0].via, "rust");
        assert_eq!(pairs(&xs, &ys, true)[0].via, "bytes");
    }
    #[test]
    fn explicit_symbols_win_and_tsv_has_stable_columns() {
        let a = function("one\tline\n", 1);
        let b = function("other", 2);
        let xs = [item(&a, None)];
        let mut ys = [item(&b, None), item(&a, None)];
        ys[1].bytes = Some(b"differed");
        let p = pairs(&xs, &ys, true);
        assert_eq!(
            p[0],
            Pair {
                left: Some(0),
                right: Some(1),
                via: "name"
            }
        );
        let text = render(
            &xs,
            &ys,
            p,
            &Options {
                tsv: true,
                ..Options::default()
            },
            true,
        );
        assert_eq!(text.lines().count(), 3);
        assert!(text.lines().all(|l| l.split('\t').count() == 9));
        assert_eq!(pairs(&xs, &ys[..1], true).len(), 2);
    }
}
