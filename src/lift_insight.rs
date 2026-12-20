//! Diagnostics use the ordinary coverage report. They never run a supplied program.
use super::*;
use std::path::Path;

fn rows(report: &str) -> impl Iterator<Item = [&str; 5]> {
    report.lines().filter_map(|line| {
        if !line.starts_with("0x") { return None; }
        let mut v = line.split('\t');
        Some([v.next()?,v.next()?,v.next()?,v.next()?,v.next()?])
    })
}

pub(crate) fn stats(report: &str) -> String {
    let mut groups = BTreeMap::<&str, [usize;4]>::new();
    let mut reasons = BTreeMap::<&str,usize>::new();
    let mut total = [0usize;4];
    for [_,_,status,why,role] in rows(report) {
        let n = match status {
            "readable" => 0, "register" => 1, "partial" => 2, "skipped" => 3, _ => continue
        };
        groups.entry(role).or_default()[n] += 1;
        total[n] += 1;
        if n < 2 {continue;}
        let key = if why.starts_with("external call") {"External calls"}
            else if why.starts_with("unsupported") {"Unsupported instructions"}
            else if why.contains("indirect") {"Unresolved indirect transfers"}
            else if why.contains("dependency") {"Partial dependencies"}
            else if why.contains("budget") {"Analysis limits"}
            else if why.contains("call") {"Other unresolved calls"}
            else {"Other gaps"};
        *reasons.entry(key).or_default() += 1;
    }
    let mut out = String::from("Role            Readable Register  Partial  Skipped\n");
    for (name,[a,b,c,d]) in groups.into_iter().chain([("All ranges", total)]) {
        writeln!(out,"{name:<15} {a:>8} {b:>8} {c:>8} {d:>8}").unwrap();
    }
    for (reason,n) in reasons { writeln!(out,"{reason}  {n}").unwrap(); }
    out.push_str("Readable means high-level Rust. Behavior is unverified.\n");
    out
}

fn name(b: &BinaryInfo, key: &str) -> io::Result<u64> {
    let address = key.strip_prefix("0x").and_then(|n| u64::from_str_radix(n,16).ok());
    let mut found = b.funcs.iter()
        .filter(|f| address == Some(f.address) || f.name == key || ident(f) == key);
    let addr = found.next().ok_or_else(||io::Error::other("Function not found. Try epoxite functions FILE."))?.address;
    if found.next().is_some() {return Err(io::Error::other("Ambiguous name. Use a 0x address."));}
    Ok(addr)
}

fn edge(g: &Graph, i: &Inst) -> Option<(u64,&'static str)> {
    let (to, kind) = match i.flow {
        Flow::Call(t) => (t,"call"),
        Flow::Jump(t) if !g.map.contains_key(&t) => (t,"tail"),
        _ => return None,
    };
    Some((to, if i.via_got {"import"} else if i.indirect.is_some() {"indirect"} else {kind}))
}

// Only addresses present in the input's function list are selectable.
pub(crate) fn neighbors(b: &BinaryInfo, addr: u64) -> Vec<String> {
    let (_,graphs,_,_) = Plan::scan(b,None);
    let mut links = BTreeSet::new();
    for (&from,g) in &graphs {
        for i in g.map.values() {
            if let Some((to,_)) = edge(g,i) {
                if from == addr { links.insert((to,"calls")); }
                else if to == addr { links.insert((from,"called by")); }
            }
        }
    }
    let index = b.funcs.iter().map(|f|(f.address,ident(f))).collect::<BTreeMap<_,_>>();
    links.into_iter().filter_map(|(a,kind)|
        Some(format!("{a:#x}  {kind}  {}",index.get(&a)?))).collect()
}

fn graph(b: &BinaryInfo, selected: Option<u64>) -> String {
    let (_,graphs,errors,im) = Plan::scan(b,None);
    let index = b.funcs.iter().map(|f|(f.address,ident(f))).collect::<BTreeMap<_,_>>();
    let mut out = String::new();
    for (&from,g) in &graphs {
        for (&pc,i) in &g.map {
            if let Some((to,kind)) = edge(g,i) {
                if selected.is_some_and(|x| x != from && x != to) {continue;}
                let target = im.import_target(to,i).map(|(s,_)|s.escape_default().to_string())
                    .or_else(||index.get(&to).cloned()).unwrap_or_else(||"unknown".into());
                writeln!(out,"{from:#x} {}  {kind} at {pc:#x}  ->  {to:#x} {target}",index[&from]).unwrap();
            } else if let Flow::Stop(msg) = &i.flow {
                if msg.contains("indirect") && selected.is_none_or(|x|x==from) {
                    writeln!(out,"{from:#x} {}  {msg}",index[&from]).unwrap();
                }
            }
        }
    }
    if let Some(addr) = selected {
        if let Some(reason) = errors.get(&addr) { writeln!(out,"{addr:#x}  {reason}").unwrap(); }
        if let Some(g) = graphs.get(&addr) {
            let back = g.map.iter().filter(|(pc,i)|matches!(i.flow,
                Flow::Jump(t) | Flow::Branch(_,t) if t <= **pc && g.map.contains_key(&t))).count();
            writeln!(out,"{} decoded entries, {} block starts, {back} backward edges",g.map.len(),g.heads.len()).unwrap();
        }
    }
    if out.is_empty() {out.push_str("No call edges resolved.\n");}
    out
}

pub(crate) fn explain(b: &BinaryInfo, report: &str, addr: u64) -> String {
    let mut out = String::new();
    let key = format!("{addr:#x}");
    if let Some([_,n,status,why,role]) = rows(report).find(|r|r[0]==key) {
        writeln!(out,"{key}  {n}  [{status}]  {role}").unwrap();
        if !why.is_empty() {writeln!(out,"{why}").unwrap();}
        out.push_str(match status {
            "readable" => "Source-level model inferred. Original types and names may differ.\n",
            "register" => "Machine operations translated. No high-level model matched the entire function.\n",
            "partial" => "Some paths can stop with an error. Inspect the first unresolved operation.\n",
            _ => "No independent Rust function was emitted.\n",
        });
    } else { writeln!(out,"{key}  No coverage row available.").unwrap(); }
    if b.funcs.iter().any(|f| f.address==addr && f.name.ends_with("_gap")) {
        out.push_str("Inferred boundary between unwind ranges. Check the assembly.\n");
    }
    out.push_str(&graph(b,Some(addr)));
    out
}

fn open(path: &str, raw: Option<&str>) -> io::Result<BinaryInfo> {
    let b = crate::machine::input(Path::new(path),raw,0,None)?;
    if b.raw && b.arch == "unknown" {return Err(io::Error::other(crate::machine::HINT));}
    Ok(b)
}

pub(crate) fn command(args: &[String]) -> io::Result<()> {
    let mut files = vec![];
    let (mut raw,mut key) = (None,None);
    let mut it = args.iter().skip(1);
    let usage = || io::Error::other("Use stats FILE, explain FILE --function NAME, graph FILE [--function NAME], or compare FILE SECOND_FILE. Optional --raw ARCH.");
    while let Some(a) = it.next() {
        match a.as_str() {
            "--function" if key.is_none() => key = Some(it.next().ok_or_else(usage)?.as_str()),
            "--raw" if raw.is_none() => raw = Some(it.next().ok_or_else(usage)?.as_str()),
            x if x.starts_with('-') => return Err(usage()),
            x => files.push(x),
        }
    }
    let cmd = args[0].as_str();
    if files.len()==2 && matches!(cmd,"explain"|"graph") && key.is_none() {key=files.pop();}
    if files.len()!=if cmd=="compare" {2} else {1}
        || key.is_some() && !matches!(cmd,"explain"|"graph") {return Err(usage());}
    let b = open(files[0],raw)?;
    let address = key.map(|n|name(&b,n)).transpose()?;
    match cmd {
        "graph" => print!("{}",graph(&b,address)),
        "stats" => print!("{}",stats(&recover(&b,false)?.report)),
        "explain" => {
            let report = recover(&b,false)?.report;
            if let Some(addr) = address {print!("{}",explain(&b,&report,addr));}
            else {
                print!("{}",stats(&report));
                for [a,n,status,why,_] in rows(&report).filter(|r| r[2]!="readable") {
                    println!("{a}  {n}  {status}  {why}");
                }
            }
        }
        "compare" if Path::new(files[1]).extension().is_some_and(|x|x=="rs") => {
            let result=recover_mode(&b,false,true)?;
            let fresh=style::render(&b,result.source,style::View::Clean,&result.report,false,true)?.code;
            let saved = std::fs::read_to_string(files[1])?;
            let a = names(&fresh);
            let b = names(&saved);
            println!("Clean Rust and saved source have {} and {} public function names.",a.len(),b.len());
            for n in a.difference(&b) {println!("Only generated  {}",n.escape_default());}
            for n in b.difference(&a) {println!("Only saved  {}",n.escape_default());}
            println!("Exact text match  {}. Behavior has not been tested.",fresh==saved);
        }
        "compare" => {
            let other = open(files[1],raw)?;
            for (file,bin) in [(files[0],&b),(files[1],&other)] {
                println!("{}  {}",file.escape_default(),bin.arch);
                print!("{}",stats(&recover(bin,false)?.report));
            }
        }
        _ => return Err(usage()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coverage_counts_are_disjoint() {
        let t=stats("# sample\n0x1\ta\treadable\t\tmain\n0x2\tb\tpartial\tunsupported at +0x2\tunknown\n0x3\tc\tskipped\texternal call to puts\truntime\n");
        assert!(t.contains("Unsupported instructions  1") && t.contains("External calls  1"));
        assert!(t.lines().any(|l|l.split_whitespace().eq(["All","ranges","1","0","1","1"])));
    }
}
