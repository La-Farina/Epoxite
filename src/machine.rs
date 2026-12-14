//! Headerless input. Never run or map the supplied machine code.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};
fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}
pub fn extension(p: &Path) -> String {
    p.extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}
pub fn encoded(p: &Path) -> bool {
    matches!(extension(p).as_str(), "hex" | "bits")
}
pub fn parse(text: &str, bits: bool) -> io::Result<Vec<u8>> {
    let mut text = text.trim();
    if let Some(inner) = text.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        text = inner
    }
    if !bits && text.trim_start().starts_with("\\x") {
        let mut bytes = Vec::new();
        for group in text
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
        {
            for s in group
                .strip_prefix("\\x")
                .ok_or_else(|| invalid("Expected escaped hex bytes"))?
                .split("\\x")
            {
                if s.len() != 2 || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err(invalid("Expected two digits after each escape"));
                }
                bytes.push(u8::from_str_radix(s, 16).map_err(|_| invalid("Invalid hex byte"))?);
                if bytes.len() > 32 * 1024 * 1024 {
                    return Err(invalid("Decoded input exceeds 32 MiB"));
                }
            }
        }
        return Ok(bytes);
    }
    let width = if bits { 8 } else { 2 };
    let radix = if bits { 2 } else { 16 };
    let mut bytes = Vec::new();
    for part in text
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
    {
        let part = if bits {
            part.strip_prefix("0b").or_else(|| part.strip_prefix("0B"))
        } else {
            part.strip_prefix("0x").or_else(|| part.strip_prefix("0X"))
        }
        .unwrap_or(part);
        if part.is_empty() || part.len() % width != 0 || !part.is_ascii() {
            return Err(invalid(if bits {
                "Use eight bits per byte"
            } else {
                "Use two hex digits per byte"
            }));
        }
        for chunk in part.as_bytes().chunks_exact(width) {
            if chunk.iter().any(|b| !b.is_ascii_hexdigit()) {
                return Err(invalid("Invalid byte"));
            }
            bytes.push(
                u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), radix)
                    .map_err(|_| invalid("Invalid digit in machine code"))?,
            );
            if bytes.len() > 32 * 1024 * 1024 {
                return Err(invalid("Decoded input exceeds 32 MiB"));
            }
        }
    }
    if bytes.is_empty() {
        return Err(invalid("Empty machine code"));
    }
    Ok(bytes)
}
pub fn virtual_path(data: &[u8]) -> io::Result<PathBuf> {
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    Ok(env::current_dir()?.join(format!("machine-{:016x}.raw", h.finish())))
}
fn guess(d: &[u8]) -> Option<&'static str> {
    if d.len() % 4 == 0 && d.ends_with(&[0xc0, 3, 0x5f, 0xd6]) {
        Some("aarch64")
    } else if d.ends_with(&[0xc3]) {
        Some("x86_64")
    } else {
        None
    }
}
pub fn configure(mut b: BinaryInfo, requested: Option<&str>) -> io::Result<BinaryInfo> {
    if b.data.is_empty() {
        return Err(invalid("Empty machine code"));
    }
    let given = requested.unwrap_or("auto").to_ascii_lowercase();
    let arch = match given.as_str() {
        "arm64" | "aarch64" => "aarch64",
        "amd64" | "x64" | "x86_64" | "x86-64" => "x86_64",
        "x86" | "i386" | "i686" => "x86",
        "auto" => {
            if b.truncated {
                "unknown"
            } else {
                guess(&b.data).unwrap_or("unknown")
            }
        }
        _ => return Err(invalid("Choose --raw aarch64, --raw x86_64 or --raw x86")),
    };
    if b.base.checked_add((b.data.len() - 1) as u64).is_none() {
        return Err(invalid("Base address plus input size overflows"));
    }
    b.format = if given == "auto" && arch != "unknown" {
        "Raw (guessed)"
    } else {
        "Raw machine code"
    }
    .into();
    b.arch = arch.into();
    b.raw = true;
    b.funcs = vec![binary::Function {
        name: "raw_entry".into(),
        address: b.base,
        offset: 0,
        size: b.data.len(),
    }];
    Ok(b)
}
pub fn input(
    path: &Path,
    arch: Option<&str>,
    base: u64,
    inline: Option<&[u8]>,
) -> io::Result<BinaryInfo> {
    if let Some(bytes) = inline {
        configure(
            BinaryInfo {
                path: path.to_owned(),
                data: bytes.to_vec(),
                entry: base,
                base,
                raw: true,
                truncated: false,
                format: String::new(),
                arch: String::new(),
                funcs: vec![],
            },
            arch,
        )
    } else {
        BinaryInfo::open(path, arch, base)
    }
}
pub const HINT: &str =
    "No clear architecture hint. Specify --raw aarch64, --raw x86_64 or --raw x86.";
pub struct Pending {
    pub bin: BinaryInfo,
    pub output: Option<PathBuf>,
    pub inline: bool,
}
impl App {
    pub(super) fn pasted(&mut self, text: &str, bits: bool) -> io::Result<()> {
        let data = parse(text, bits)?;
        let path = virtual_path(&data)?;
        self.load_input(&path, None, 0, None, false, Some(&data))
    }
    pub(super) fn choose_cpu(&mut self, arch: &str) -> io::Result<()> {
        let pending = self
            .pending
            .take()
            .ok_or_else(|| invalid("Reopen the raw input"))?;
        let b = configure(pending.bin, Some(arch))?;
        self.finish_input(b, pending.output.as_deref(), false, pending.inline)
    }
    pub(super) fn session_input(&self, d: &Path, b: &BinaryInfo) -> io::Result<PathBuf> {
        if !self.inline_bytes {
            return Ok(b.path.clone());
        }
        let path = d.join(b.path.file_name().unwrap());
        if path.is_symlink() {
            return Err(invalid("Refusing symlinked machine code"));
        }
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => file.write_all(&b.data)?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && fs::read(&path)? == b.data => {}
            Err(e) => return Err(e),
        }
        path.canonicalize()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hex_formats() {
        assert_eq!(
            parse("0x89, F801 f0 c3", false).unwrap(),
            [137, 248, 1, 240, 195]
        );
    }
    #[test]
    fn byte_literals() {
        assert_eq!(
            parse("[0x89, 0xf8, 0xc3]", false).unwrap(),
            [0x89, 0xf8, 0xc3]
        );
        assert_eq!(parse(r"\x89\xf8\xc3", false).unwrap(), [0x89, 0xf8, 0xc3]);
        assert!(parse(r"\x4", false).is_err());
    }
    #[test]
    fn bit_formats() {
        assert_eq!(
            parse("0b00000001 1111111000000000", true).unwrap(),
            [1, 254, 0]
        );
    }
    #[test]
    fn invalid_bytes() {
        for s in ["", "0x", "123", "zz", "+1", "ß", "0xE"] {
            assert!(parse(s, false).is_err())
        }
        for s in ["010", "00002000", "0b"] {
            assert!(parse(s, true).is_err())
        }
    }
    #[test]
    fn no_hint() {
        let b = input(Path::new("x"), None, 0, Some(&[1, 2, 3])).unwrap();
        assert_eq!(b.arch, "unknown");
        assert_eq!(b.generated_source().1, 0)
    }
    #[test]
    fn auto_add() {
        for (hex, arch) in [("89f801f0c3", "x86_64"), ("0000010bc0035fd6", "aarch64")] {
            let bytes = parse(hex, false).unwrap();
            let b = input(Path::new("x"), None, 0x1000, Some(&bytes)).unwrap();
            assert_eq!(b.arch, arch);
            assert_eq!(b.funcs[0].address, 0x1000);
            assert!(b.generated_source().0.contains("wrapping_add"))
        }
    }
    #[test]
    fn override_guess() {
        let b = input(Path::new("x"), Some("arm64"), 0, Some(&[1, 2, 3, 195])).unwrap();
        assert_eq!(b.arch, "aarch64");
        assert!(input(Path::new("x"), Some("bogus"), 0, Some(&[1])).is_err())
    }
    #[test]
    fn full_range() {
        let b = input(Path::new("x"), Some("x64"), 0, Some(&[0; 1000])).unwrap();
        assert_eq!(b.funcs[0].size, 1000);
        assert!(input(Path::new("x"), None, u64::MAX, Some(&[1, 2])).is_err())
    }
}
