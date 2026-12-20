//! Propagate a known leaf's return type through a direct tail transfer.
//! The caller can compute arguments, but may not touch memory, the stack,
//! preserved registers or the callee's return value.
use super::*;

fn forward(abi: u8, g: &Graph, target: &str, signature: &str) -> Option<String> {
    let (params, body) = signature.strip_prefix('(')?.split_once(") -> ")?;
    let (ret, _) = body.split_once(" {")?;
    if !matches!(ret, "bool" | "Option<u32>" | "Result<u32, u32>" | "u32") {
        return None;
    }
    let regs: &[u8] = match abi {
        0 => &[0, 1, 2, 3, 4, 5, 6, 7],
        1 => &[7, 6, 2, 1, 8, 9],
        _ => return None,
    };
    let mut state = State::new(abi, 32);
    let mut next = g.start;
    for (&pc, ins) in &g.map {
        if next != pc || ins.indirect.is_some() || ins.load.is_some() {
            return None;
        }
        if matches!(ins.flow, Flow::Jump(_)) {
            if pc != *g.map.keys().next_back()?
                || !matches!(ins.action, Action::Nop)
                || !ins.text.is_empty()
                || !ins.written.is_empty()
            {
                return None;
            }
            break;
        }
        let Action::Assign(Some(dst), 32, ..) = ins.action else {
            return None;
        };
        if !matches!(ins.flow, Flow::Next)
            || ins.written.iter().any(|r| *r != dst)
            || !(if abi == 0 {
                dst < 18
            } else {
                matches!(dst,0..=2 | 6..=11)
            })
        {
            return None;
        }
        state.run(ins)?;
        if state.get(dst)?.size() > 64 {
            return None;
        }
        next = ins.next;
    }
    let mut p = Printer {
        w: 32,
        labels: BTreeMap::new(),
        used: BTreeSet::new(),
    };
    let mut passed = Vec::new();
    for (j, param) in params.split(',').enumerate() {
        if !param.trim().ends_with(": u32") {
            return None;
        }
        passed.push(p.value(&state.get(*regs.get(j)?)?, false)?);
    }
    // A hole in the incoming ABI could stand for a pointer or a wider type.
    if p.used.is_empty() || !p.used.iter().copied().eq(0..p.used.len() as u8) {
        return None;
    }
    let args = p
        .used
        .iter()
        .map(|&k| format!("{}: u32", p.arg(k)))
        .collect::<Vec<_>>();
    Some(format!(
        "({}) -> {ret} {{\n    {target}({})\n}}\n",
        args.join(", "),
        passed.join(", ")
    ))
}

pub(super) fn infer(
    b: &BinaryInfo,
    abi: u8,
    units: &BTreeMap<u64, Unit>,
    graphs: &BTreeMap<u64, Graph>,
    models: &mut BTreeMap<u64, Model>,
) {
    if abi > 1 || b.truncated {
        return;
    }
    let mut counts = BTreeMap::new();
    let mut names = BTreeMap::new();
    for f in &b.funcs {
        let n = ident(f);
        *counts.entry(n.clone()).or_insert(0usize) += 1;
        names.insert(f.address, n);
    }
    let mut pending = Vec::new();
    for (&addr, g) in graphs {
        if !(2..=16).contains(&g.map.len())
            || models.contains_key(&addr)
            || units
                .get(&addr)
                .is_some_and(|u| u.pretty.is_some() || u.guard.is_some())
        {
            continue;
        }
        let Some(Flow::Jump(t)) = g.map.values().next_back().map(|i| &i.flow) else {
            continue;
        };
        let Some(name) = names.get(t) else { continue };
        if *t != addr
            && !g.heads.contains(t)
            && counts[name] == 1
            && name != "main"
            && !matches!(name.as_str(), "x" | "y" | "z" | "p" | "q" | "r" | "s" | "t")
        {
            pending.push((addr, *t));
        }
    }
    for _ in 0..6 {
        let mut batch = Vec::new();
        pending.retain(|&(addr, t)| {
            let Some(sig) = models
                .get(&t)
                .map(|m| &m.signature)
                .or_else(|| units.get(&t).filter(|u| u.guard.is_none())?.pretty.as_ref())
            else {
                return true;
            };
            if let Some(signature) = forward(abi, &graphs[&addr], &names[&t], sig) {
                let mut m = Model::new(signature, "typed direct tail call");
                m.helpers.insert(t);
                batch.push((addr, m));
            }
            false
        });
        if batch.is_empty() {
            break;
        }
        models.extend(batch);
    }
}
