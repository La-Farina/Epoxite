//! Local annotations are independent of editor buffers and generated caches.
use crate::binary::BinaryInfo;
use std::{collections::BTreeMap, fs, hash::{Hash,Hasher,DefaultHasher}, io, path::PathBuf};
use std::io::Write;

fn path(b: &BinaryInfo) -> PathBuf {
    let mut h = DefaultHasher::new();
    (&b.data, &b.arch, b.raw, b.base).hash(&mut h);
    crate::desk::config().join("labels").join(format!("{:016x}.tsv",h.finish()))
}
fn valid(s: &str) -> bool {
    s.len() <= 64 && s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && s.bytes().all(|c|c.is_ascii_alphanumeric() || c==b'_')
        && !matches!(s,"main"|"self"|"Self"|"super"|"crate"|"return"|"move"|"async"|
            "await"|"dyn"|"if"|"else"|"as"|"match"|"mut"|"let"|"true"|"false"|"const"|
            "struct"|"break"|"continue"|"use"|"fn"|"loop"|"enum"|"extern"|"for"|"impl"|
            "in"|"mod"|"pub"|"ref"|"static"|"trait"|"type"|"unsafe"|"where"|"while"|
            "union"|"yield"|"try"|"gen"|"abstract"|"become"|"box"|"do"|"final"|"macro"|
            "override"|"priv"|"typeof"|"unsized"|"virtual")
}
fn read(b: &BinaryInfo) -> io::Result<BTreeMap<u64,String>> {
    let text=match fs::read_to_string(path(b)) {
        Ok(v)=>v,
        Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(BTreeMap::new()),
        Err(e)=>return Err(e),
    };
    let mut out=BTreeMap::new();
    for line in text.lines() {
        let Some((a,s))=line.split_once('\t') else {continue};
        if let Ok(address)=u64::from_str_radix(a,16) {
            if valid(s) {out.insert(address,s.to_owned());}
        }
    }
    Ok(out)
}
pub(crate) fn load(b: &BinaryInfo) -> BTreeMap<u64,String> {
    if b.truncated {BTreeMap::new()} else {read(b).unwrap_or_default()}
}
pub(crate) fn set(b: &BinaryInfo, addr: u64, label: &str) -> io::Result<BTreeMap<u64,String>> {
    if b.truncated || !b.funcs.iter().any(|f| f.address==addr) {
        return Err(io::Error::other("Select a known function in a complete input"));
    }
    let mut values=read(b)?;
    if label=="-" {
        values.remove(&addr);
    } else {
        if !valid(label) {return Err(io::Error::other("Use a Rust identifier of up to 64 ASCII characters starting with a letter"));}
        if values.iter().any(|(&a,v)|a!=addr && v==label) || b.funcs.iter().any(|f|f.name==label) {
            return Err(io::Error::other("Name already in use"));
        }
        values.insert(addr,label.to_owned());
    }
    let file=path(b);
    fs::create_dir_all(file.parent().unwrap())?;
    let tmp=file.with_extension(format!("tmp-{}",std::process::id()));
    let mut writer=fs::OpenOptions::new().create_new(true).write(true).open(&tmp)?;
    let saved=(|| -> io::Result<()> {
        for (a,v) in &values {writeln!(writer,"{a:x}\t{v}")?;}
        writer.sync_all()?;
        fs::rename(&tmp,&file)
    })();
    if let Err(e)=saved {let _=fs::remove_file(tmp);return Err(e);}
    Ok(values)
}

#[test]
fn label_is_one_identifier() {
    assert!(valid("fold_bytes_9"));
    for s in ["","fn","main","match","_","x()","fn y","a\tb","x\n","9","x::y"] {
        assert!(!valid(s));
    }
}
