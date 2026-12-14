//! Explicit, no-overwrite export of the conservative readable recovery.
//! No external dependencies. Never pretends that unsupported functions
//! have been reconstructed or that register-derived types are source signatures.
use crate::binary::BinaryInfo;
use std::fs;
use std::io;
use std::path::Path;

fn crate_name(path: &Path) -> String {
    let raw = path.file_name().and_then(|n| n.to_str()).unwrap_or("recovery");
    let mut name = String::from("epoxite_");
    for c in raw.chars().take(100) {
        name.push(if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' });
    }
    name
}
fn field(s: &str) -> String {
    s.chars().map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c }).collect()
}

/// Create a new Cargo project atomically, never overwriting an existing path.
/// `src/lib.rs` contains exactly the same readable Rust as `--dump-rust`.
pub fn export(info: &BinaryInfo, destination: &Path) -> io::Result<usize> {
    if fs::symlink_metadata(destination).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists,
            format!("export destination already exists: {}", destination.display())));
    }
    let parent = destination.parent().filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound,
            format!("export parent directory does not exist: {}", parent.display())));
    }
    let base = destination.file_name().ok_or_else(|| io::Error::other("invalid destination"))?;
    let stage = parent.join(format!(".{}-epoxite-stage-{}", base.to_string_lossy(), std::process::id()));
    fs::create_dir(&stage)?;
    let result = (|| {
        fs::create_dir(stage.join("src"))?;
        fs::create_dir(stage.join("analysis"))?;
        let output=crate::lift::recover(info,false)?;
        if output.count==0{return Err(io::Error::other("No recovered functions. See --coverage"))}
        fs::write(stage.join("analysis/coverage.tsv"),&output.report)?;
        let coverage:std::collections::BTreeMap<_,_>=output.report.lines().filter_map(|line|{
            let mut cells=line.split('\t');
            let addr=u64::from_str_radix(cells.next()?.strip_prefix("0x")?,16).ok()?;
            Some((addr,cells.nth(1)?))
        }).collect();
        let (source,recovered)=(output.source,output.count);
        if source.starts_with(crate::linear::MARKER){
            fs::write(stage.join("src/main.rs"),"include!(\"lib.rs\");\n")?;
        }
        fs::write(stage.join("src/lib.rs"), &source)?;
        if source.starts_with(crate::finale_decoder::BANNER) || source.starts_with(crate::finale_revisions::BANNER) || source.starts_with(crate::finale_routes::BANNER) || source.starts_with(crate::finale_tail::BANNER) || source.starts_with(crate::finale_tail::REPORT) {
            fs::write(stage.join("src/main.rs"), "include!(\"lib.rs\");\n")?;
        }
        if source.lines().any(|line| line == "pub mod epoxite_byte_summary_main {") {
            fs::write(stage.join("src/main.rs"), r#"#[path = "lib.rs"] mod recovered;
fn main() {
    std::process::exit(recovered::epoxite_byte_summary_main::run());
}
"#)?;
        }
        let has_verified_main = source.contains("pub fn main() -> i32 {");
        if has_verified_main {
            // Generated main uses the readable recovered functions in lib.rs.
            // Do not export a guessed executable for unsupported entry points.
            let runner = format!("fn main() {{ std::process::exit({}::main()); }}\n", crate_name(destination));
            fs::write(stage.join("src/main.rs"), runner)?;
        }
        let cargo = format!("[package]\nname = \"{}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/lib.rs\"\n\n[dependencies]\n",
            crate_name(destination));
        fs::write(stage.join("Cargo.toml"), cargo)?;
        let mut table = String::from("address\tbytes\tsymbol\tstatus\trust_function\tsignature_confidence\n");
        for f in &info.funcs {
            let name = crate::decompile_aarch64_cfg::source_name(&f.name, f.address);
            let status = coverage.get(&f.address).copied().unwrap_or("skipped");
            let found = status!="skipped";
            table.push_str(&format!("0x{:x}\t{}\t{}\t{}\t{}\t{}\n", f.address, f.size,
                field(&f.name), status,
                if found { name.as_str() } else { "-" },
                if found { "ABI-width inferred; source signature unknown" } else { "-" }));
        }
        fs::write(stage.join("analysis/functions.tsv"), table)?;
        fs::write(stage.join("analysis/calls.txt"), crate::decompile_aarch64_calls::report(info))?;
        fs::write(stage.join("analysis/audit.txt"), crate::program_analysis::report(info))?;
        fs::write(stage.join("analysis/calls.dot"), crate::program_analysis::graph_dot(info))?;
        fs::write(stage.join("analysis/strings.tsv"), crate::program_analysis::strings_report(info))?;
        let readme = format!("# Epoxite recovery workspace\n\nInput: `{}`\nFormat: {}\nArchitecture: {}\nDiscovered function ranges: {}\nGenerated functions including partial paths: {}\n\n**Partial recovery.** `src/lib.rs` only includes supported functions. See `analysis/coverage.tsv` for exact status and diagnostics. Register wrappers use integer argument words and byte offsets into the supplied memory buffer. Partial functions can return an error after changing memory. For unsupported ranges, see `analysis/functions.tsv`. External calls and unresolved targets are in `analysis/calls.txt`. Some recovered functions may require `unsafe` and valid pointers. Original source-level argument, return, aliasing and ownership types are **not guaranteed**. In particular, a nonzero return register does not prove that the original C function returned a value.\n\nArithmetic streams include a generated command-line test harness. Other runnable projects require a recognized main pattern. Otherwise it remains a Rust library of recovered functions. Any runnable reconstruction has validated output only for the tested fixture, not arbitrary inputs or libc error cases. Review the generated source and run `cargo check`; type checking alone does not establish equivalence.\n",
            info.path.display(), info.format, info.arch, info.funcs.len(), recovered);
        fs::write(stage.join("README.md"), readme)?;
        if fs::symlink_metadata(destination).is_ok() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists,
                "export destination appeared during staging; not overwriting"));
        }
        fs::rename(&stage, destination)?;
        Ok(recovered)
    })();
    if result.is_err() { let _ = fs::remove_dir_all(&stage); }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn name_never_starts_with_a_keyword_or_number() {
        assert_eq!(crate_name(Path::new("123-copy")), "epoxite_123_copy");
        assert_eq!(crate_name(Path::new("mod")), "epoxite_mod");
    }
    #[test]
    fn tabs_and_newlines_are_removed_from_tsv_fields() {
        assert_eq!(field("x\ty\nz"), "x y z");
    }
}
