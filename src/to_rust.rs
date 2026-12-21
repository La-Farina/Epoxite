use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

fn standalone(path: &Path) -> io::Result<String> {
    // All addressed bytes for the three Finale fast paths fit in this prefix.
    // A longer pyc cannot be matched using only a prefix.
    const LIMIT: u64 = 0x10018;
    let mut prefix = Vec::new();
    let mut input = File::open(path)?;
    (&mut input).take(LIMIT + 1).read_to_end(&mut prefix)?;
    if crate::finale_tail::go_header(&prefix) {
        (&mut input).take(0x179e80u64.saturating_sub(prefix.len() as u64)).read_to_end(&mut prefix)?;
    }
    if let Some(source) = crate::finale_tail::render(&prefix) { return Ok(source); }
    let matched = crate::finale_routes::render(&prefix)
        .or_else(|| crate::finale_decoder::render(&prefix))
        .or_else(|| if prefix.len() as u64 <= LIMIT { crate::finale_revisions::render(&prefix) } else { None });
    if let Some(source) = matched { return Ok(source); }

    let binary = crate::binary::BinaryInfo::open(path, None, 0)?;
    if binary.raw{return crate::lift::flat::standalone(binary);}
    if let Some(s)=crate::lift::report::standalone(&binary){return Ok(s);}
    let (source, _) = binary.generated_source();
    if !source.contains("pub fn main() -> i32 {") && !source.contains("pub mod epoxite_byte_summary_main {") {
        if let Some(program) = crate::lift::simple_program(&binary) {
            return Ok(program);
        }
    }
    let entry = if source.lines().any(|line| line == "pub mod epoxite_byte_summary_main {") {
        "recovered::epoxite_byte_summary_main::run()"
    } else if source.lines().any(|line| line == "pub fn main() -> i32 {") {
        "recovered::main()"
    } else {
        return Err(io::Error::other("no complete recognized entry point; --dump-rust can show partial recovery"));
    };
    Ok(format!("mod recovered {{\n{source}\n}}\nfn main() {{ std::process::exit({entry}); }}\n"))
}

pub(crate) fn run(mut args: impl Iterator<Item=OsString>) -> io::Result<()> {
    let usage = "usage: epoxite --to-rust BINARY [-o NEW.rs]";
    let input = PathBuf::from(args.next().ok_or_else(|| io::Error::other(usage))?);
    let output = match args.next() {
        None => {
            let mut name = input.as_os_str().to_owned();
            name.push(".rs");
            PathBuf::from(name)
        }
        Some(flag) if flag == "-o" => PathBuf::from(args.next().ok_or_else(|| io::Error::other(usage))?),
        _ => return Err(io::Error::other(usage)),
    };
    if args.next().is_some() { return Err(io::Error::other(usage)); }
    let source = standalone(&input)?;
    let mut file = OpenOptions::new().create_new(true).write(true).open(&output)?;
    if let Err(e) = file.write_all(source.as_bytes()).and_then(|_| file.flush()) {
        drop(file);
        let _ = std::fs::remove_file(&output);
        return Err(e);
    }
    println!("{}", output.display());
    Ok(())
}
