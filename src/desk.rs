use super::*;
use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    process::{Command, Stdio},
};
#[path="picker.rs"]
mod picker;
#[path="navigator.rs"]
mod navigator;
const DEFAULT: &str = r#"[appearance]
theme = "terminal"
accent = 220
mouse = true
line_numbers = true
wrap = true
outline = true

[layout]
assembly = 30
explorer = 20

[editor]
auto_indent = true
tab_width = 4

[analysis]
cache = true

[keybindings]
write = "w"
save = "s"
quit = "q"
search = "/"
command_palette = "ctrl+p"
"#;
pub(crate) fn config() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config"))
        .join("epoxite")
}
fn settings() -> PathBuf {
    config().join("config.toml")
}
fn check(dir: &Path) -> io::Result<std::process::Output> {
    if !dir.join("Cargo.toml").is_file() {
        return Err(io::Error::other("Missing Cargo.toml"));
    }
    Command::new("cargo")
        .current_dir(dir)
        .args(["check", "--offline", "--message-format=short"])
        .stdin(Stdio::null())
        .output()
}
pub(super) fn args() -> Result<Vec<String>, String> {
    let mut a: Vec<_> = env::args().skip(1).collect();
    let Some(cmd) = a.first().cloned() else {
        return Ok(a);
    };
    let path = || a.get(1).map(Path::new).ok_or("Missing path".to_string());
    match cmd.as_str() {
        "--version" | "-V" => println!("Epoxite {}", crate::VERSION),
        "themes" => println!("midnight  paper  terminal"),
        "config" => {
            fs::create_dir_all(config()).map_err(|e| e.to_string())?;
            if !settings().exists() {
                fs::write(settings(), DEFAULT).map_err(|e| e.to_string())?
            }
            println!("{}", settings().display())
        }
        "doctor" => {
            let report = || -> io::Result<()> {
                let mut out = io::stdout().lock();
                writeln!(out, "Epoxite {} | build {}", crate::VERSION, env!("CARGO_PKG_VERSION"))?;
                writeln!(out, "TERM {} | config {}", env::var("TERM").unwrap_or_default(), settings().display())?;
                for name in ["stty", "objdump", "rustfmt", "cargo", "rustc"] {
                    let available = Command::new(name).arg("--version").output().is_ok();
                    writeln!(out, "{name}: {}", if available { "available" } else { "missing" })?;
                }
                Ok(())
            };
            if let Err(e) = report() {
                if e.kind() != io::ErrorKind::BrokenPipe {
                    return Err(e.to_string());
                }
            }
        }
        "verify" => {
            let out = check(path()?).map_err(|e| e.to_string())?;
            eprint!("{}", String::from_utf8_lossy(&out.stderr));
            if !out.status.success() {
                return Err("Cargo check failed".into());
            }
            println!("Cargo check passed. Behavior has not been verified.")
        }
        "functions" | "symbols" => {
            let b = BinaryInfo::open(path()?, None, 0).map_err(|e| e.to_string())?;
            for f in b.funcs {
                println!("0x{:x}\t{}\t{}", f.address, f.size, f.name.escape_default())
            }
        }
        "clean"|"readable"|"faithful"=>{a[0]=format!("--{cmd}");return Ok(a);}
        "lift" => { a[0]="--lift-rust".into(); return Ok(a); }
        "label" => {
            if a.len()!=4 {return Err("Use epoxite label FILE 0xADDRESS NAME or - to remove".into());}
            let b=crate::machine::input(path()?,None,0,None).map_err(|e|e.to_string())?;
            let addr=parse_address(&a[2]).map_err(|e|e.to_string())?;
            crate::labels::set(&b,addr,&a[3]).map_err(|e|e.to_string())?;
            println!("Updated local label at {addr:#x}.");
        }
        "blocks" | "xrefs" | "libraries" | "types" => crate::lift::insight::navigate::command(&a).map_err(|e|e.to_string())?,
        "diff" => crate::lift::diff::command(&a).map_err(|e|e.to_string())?,
        "stats" | "graph" | "explain" | "compare" => {
            crate::lift::insight::command(&a).map_err(|e| e.to_string())?;
        }
        "inspect" | "strings" | "coverage" => {
            a[0] = format!("--{cmd}");
            return Ok(a);
        }
        "open" | "decompile" => {
            path()?;
            a.remove(0);
            if cmd == "decompile" {
                if let Some(i) = a.iter().position(|v| v == "-o" || v == "--output") {
                    a[i] = "--export".into()
                } else {
                    a.push("--dump-rust".into())
                }
            }
            return Ok(a);
        }
        _ => return Ok(a),
    }
    Ok(vec!["--desk-done".into()])
}
const HOME:&str="Open file   Ctrl+O\nOpen project\nOpen raw bytes\nPaste hex\nPaste bits\nRecent files\nSettings\nKeyboard shortcuts\nQuit";
const ACTIONS:&str="Open file   Ctrl+O\nOpen project\nOpen raw bytes\nPaste hex\nPaste bits\nRecent files\nGo to line or address   Ctrl+G\nFunctions   f\nNext readable function   .\nPrevious readable function   ,\nToggle readable list   g\nToggle hex grid   x\nStrings\nELF dependencies\nCalls\nCall links\nBlocks\nCross references\nLibrary calls\nExplain function\nLabel function\nRecovery stats\nRecovery details\nFind in folder   Ctrl+F\nFind references in buffer\nGo to definition\nRename identifier (text)\nReplace all\nMatch bracket\nToggle fold\nToggle line wrap   z\nToggle bookmark\nBookmarks\nComment line\nCompare with generated Rust\nFormat with rustfmt\nCargo check (trusted project only)\nTabs\nBack\nForward\nResize panels\nCycle theme\nSettings\nKeyboard shortcuts\nSave   s\nQuit";
const HELP:&str="Ctrl+P   Search commands\nCtrl+O   Open file\nCtrl+G   Jump to line or 0x address\nCtrl+F   Search explorer folder\nf        Functions with Rust preview\nTab      Change filter in Functions\n← →      Page the Rust preview\n, .      Previous / next readable function\ng        Toggle readable list\nx        Hex grid / binary bits\nn N      Next / previous Rust search hit\nz        Toggle line wrap in Rust\nv        Binary / assembly\nTab      Next pane\n1 2 3    Assembly / Rust / Files\n! @ #    Fullscreen pane\nh j k l  Move • h/l change ASM function\nEnter    Open, jump to Rust or follow name\nw Esc    Start / stop editing\ns q      Save / quit\n/        Search active pane\n?        Help or search file contents in Files\nc p C    Copy / paste / copy path\nU R      Undo / redo (Ctrl+Z / Ctrl+Y)\nt        Toggle trash\nn N      New file / folder\nd D      Trash / permanent delete in Files\nb        Bookmark line\n[ ]      Back / forward\nDrag     Copy text from one line";
#[derive(Default)]
pub(super) struct Desk {
    pub theme: String,
    pub accent: u8,
    pub tab: usize,
    pub indent: bool,
    pub numbers: bool,
    pub wrap:bool,
    pub hide_outline: bool,
    pub readable: Vec<usize>,
    pub grid: bool,
    pub grid_top: Option<usize>,
    pub search: find::Search,
    browser: navigator::Browser,
    pub(super) rust_rows: Vec<rows::Row>,
    pub(super) labels:BTreeMap<u64,String>,
    pub(super) aliases:BTreeMap<u64,&'static str>,
    pub mouse: bool,
    pub left: usize,
    pub right: usize,
    pub original: String,
    coverage: String,
    pub(super) stats: chrome::Summary,
    recent_paths:Vec<String>,
    pub(super) from_home:bool,
    cache: bool,
    count: usize,
    bindings: Vec<(Key, Key)>,
    pub(super) title: String,
    query: String,
    list: Vec<String>,
    pick: usize,
    ask: bool,
    pub(super) fold: Option<(usize, usize)>,
    pub(super) positions: BTreeMap<PathBuf, (usize, usize, Vec<usize>)>,
    pub(super) tabs: Vec<PathBuf>,
    pub(super) marks: Vec<usize>,
    pub(super) back: Vec<usize>,
    pub(super) forward: Vec<usize>,
    pub(crate) drag: Option<(usize, usize)>,
    rows: Vec<usize>,
    names: BTreeMap<String, usize>,
}
impl Desk {
    pub fn new(home: bool) -> Self {
        let mut d = Self {
            theme: "terminal".into(),
            accent: 220,
            tab: 4,
            indent: true,
            numbers: true,
            wrap:true,
            mouse: true,
            left: 30,
            right: 20,
            cache: true,
            ..Self::default()
        };
        let cfg = fs::read_to_string(settings()).unwrap_or_default();
        for l in cfg.lines() {
            let Some((k, v)) = l.split_once('=') else {
                continue;
            };
            let v = v.trim().trim_matches('"');
            let n = v.parse::<usize>().unwrap_or(0);
            match k.trim() {
                "theme" if matches!(v, "midnight" | "paper" | "terminal") => d.theme = v.into(),
                "accent" if n <= 255 => d.accent = n as u8,
                "assembly" if (12..=45).contains(&n) => d.left = n,
                "explorer" if (10..=35).contains(&n) => d.right = n,
                "tab_width" if (1..=16).contains(&n) => d.tab = n,
                "auto_indent" => d.indent = v != "false",
                "mouse" => d.mouse = v != "false",
                "wrap" => d.wrap = v != "false",
                "outline" => d.hide_outline = v == "false",
                "line_numbers" => d.numbers = v != "false",
                "cache" => d.cache = v != "false",
                k => {
                    let target = match k {
                        "write" => Key::Ch('w'),
                        "save" => Key::Ch('s'),
                        "quit" => Key::Ch('q'),
                        "search" => Key::Ch('/'),
                        "command_palette" => Key::Ctrl('p'),
                        _ => continue,
                    };
                    if let Some(c) = v
                        .strip_prefix("ctrl-")
                        .or_else(|| v.strip_prefix("ctrl+"))
                        .and_then(|v| v.chars().next())
                    {
                        d.bindings.push((Key::Ctrl(c), target))
                    } else if v.chars().count() == 1 {
                        d.bindings
                            .push((Key::Ch(v.chars().next().unwrap()), target))
                    }
                }
            }
        }
        if home {
            d.recent_paths=fs::read_to_string(config().join("recent")).unwrap_or_default().lines().take(4).map(str::to_owned).collect();
            d.menu("Welcome", HOME)
        }
        d
    }
    pub(super) fn menu(&mut self, title: &str, text: &str) {
        self.show(title, text.lines().map(String::from).collect())
    }
    fn show(&mut self, title: &str, list: Vec<String>) {
        self.title = title.into();
        self.list = list;
        self.query.clear();
        self.pick = 0;
        self.ask = false
    }
    fn input(&mut self, title: &str) {
        self.show(title, vec![]);
        self.ask = true
    }
    fn matches(&self) -> Vec<usize> {
        let q = self.query.to_lowercase();
        self.list
            .iter()
            .enumerate()
            .filter(|(_, l)| q.is_empty() || l.to_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect()
    }
}
fn name(f: &binary::Function) -> String {
    decompile_aarch64_cfg::source_name(&f.name, f.address)
}
fn declaration(s: &str) -> Option<&str> {
    let l = s.trim().strip_prefix("pub ").unwrap_or(s.trim());
    let l = l.strip_prefix("unsafe ").unwrap_or(l);
    Some(l.strip_prefix("fn ")?.split(['(', '<', ' ']).next()?)
}
fn identity(b: &BinaryInfo) -> String {
    identity_for(b, env!("CARGO_PKG_VERSION"))
}
fn same_session(b: &BinaryInfo, key: &str) -> bool {
    // The local 1.1c preview also used this cursor and bookmark format. Keep generated-code
    // caches version-specific so that a new release always recomputes them.
    [env!("CARGO_PKG_VERSION"), "1.1b", "1.1c", "1.1.0-beta.2", "1.2.0-alpha.1", "1.2.0-alpha.2", "1.2.0-alpha.3", "1.2.0-beta.1", "1.2.0-beta.2", "1.2.0-beta.3", "1.2.0-beta.4", "1.2.0-beta.5", "1.2.0-beta.5+arm64.1", "1.2.0-beta.5+arm64.2", "1.3.0-alpha.1", "1.3.0-alpha.1+arm64.1", "1.3.0-beta.1", "1.3.0-beta.2", "1.3.0-beta.3", "1.3.0-beta.4", "1.1a", "1.0h"].iter().any(|v| identity_for(b, v) == key)
}
fn identity_for(b: &BinaryInfo, version: &str) -> String {
    let mut h = DefaultHasher::new();
    (version, &b.data, &b.arch, b.base, b.raw, &b.path).hash(&mut h);
    format!("{:016x}", h.finish())
}
fn expand_path(p:&Path) -> PathBuf{
    if let (Ok(rest),Some(home))=(p.strip_prefix("~"),env::var_os("HOME")){
        return PathBuf::from(home).join(rest);
    }
    p.to_path_buf()
}
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn token(e: &Editor) -> String {
    let l = e.line();
    let start = l.chars().take(e.col).collect::<String>();
    let a = start.trim_end_matches(word).len();
    l[a..].chars().take_while(|c| word(*c)).collect()
}
pub(super) fn paint(s: &mut Screen, x: usize, y: usize, line: &str, fg: u8, rust: bool) {
    let mut rest = line;
    let mut pos = x;
    let mut definition = false;
    while let Some(c) = rest.chars().next() {
        let comment = rest.starts_with("//");
        let n = if comment {
            rest.len()
        } else if c == '"' {
            let mut slash = false;
            rest.char_indices()
                .skip(1)
                .find_map(|(i, ch)| {
                    if ch == '"' && !slash {
                        return Some(i + 1);
                    }
                    slash = ch == '\\' && !slash;
                    None
                })
                .unwrap_or(rest.len())
        } else if word(c) {
            rest.len() - rest.trim_start_matches(word).len()
        } else {
            c.len_utf8()
        };
        let token = &rest[..n];
        let after = &rest[n..];
        let decl = definition && word(c);
        let color = match token {
            "pub" | "fn" | "let" | "mut" | "if" | "else" | "while" | "loop" | "match"
            | "return" | "unsafe" | "struct" | "impl" | "for" | "in" | "use" | "as" | "break"
            | "const" | "enum" | "where" | "mod" | "ref" | "move" | "trait" | "self" | "type"
            | "static" | "extern" | "continue" | "async" | "await" => 183,
            "Option" | "Result" | "Vec" | "String" | "u16" | "i16" | "i8" | "isize" | "f32"
            | "f64" | "u8" | "i32" | "u32" | "usize" | "i64" | "u64" | "i128" | "u128" | "bool"
            | "str" | "char" => 116,
            "Some" | "Ok" | "Err" | "None" | "true" | "false" => 180,
            _ if comment => 108,
            _ if c == '"' => 151,
            _ if c.is_ascii_digit() => 180,
            _ if rust && word(c) && after.starts_with('!') => 218,
            _ if rust && (decl || word(c) && after.starts_with('(')) => 111,
            _ if !rust
                && "wxr".contains(c)
                && token.len() > 1
                && token[1..].parse::<u8>().is_ok() =>
            {
                111
            }
            "add" | "sub" | "mov" | "ret" | "ldr" | "cmp" | "bl" if !rust => 116,
            "=" | "+" | "-" | "*" | ">" | "<" | "^" | "&" | "|" | "!" | "%" => 117,
            "(" | ")" | "{" | "}" | "[" | "]" | ":" | "," | ";" | "." => 250,
            _ => fg,
        };
        let count = token.chars().count();
        s.put(pos, y, token, color, None, count);
        if decl {
            s.strong(pos, y, count)
        }
        if comment {
            s.italic(pos, y, count)
        }
        if !c.is_whitespace() {
            definition = rust && token == "fn"
        }
        pos += count;
        rest = after;
    }
}
impl App {
    pub(super) fn recent(&self, p: &Path) {
        let file = config().join("recent");
        let Ok(p) = p.canonicalize() else { return };
        let t = p.display().to_string();
        if t.contains('\n') {
            return;
        }
        let old = fs::read_to_string(&file).unwrap_or_default();
        let _ = fs::create_dir_all(config());
        let _ = fs::write(
            file,
            std::iter::once(t.as_str())
                .chain(old.lines().filter(|s| *s != t))
                .take(15)
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    pub(super) fn remember_tab(&mut self) {
        if self.rust_path.is_file() && !self.ui.tabs.contains(&self.rust_path) {
            self.ui.tabs.push(self.rust_path.clone())
        }
    }
    pub(super) fn analysis(&mut self, b: &BinaryInfo, ws: &Path,resume:bool) -> io::Result<(String, usize)> {
        let dir = ws.join(".epoxite");
        let key = identity(b);
        let cached = if resume && self.ui.cache && !b.truncated && ws.join("src/lib.rs").is_file() {
            fs::read_to_string(dir.join("analysis")).ok().and_then(|t| {
                let mut it = t.splitn(3, '\n');
                if it.next()? != key {
                    return None;
                }
                let count = it.next()?.parse().ok()?;
                Some((it.next()?.to_string(), count))
            })
        } else {
            None
        };
        let result = if let Some(r)=cached{
            self.ui.coverage=fs::read_to_string(dir.join("coverage.tsv")).ok()
                .and_then(|s|s.strip_prefix(&format!("{key}\n")).map(str::to_owned)).unwrap_or_default();
            r
        }else{
            let output=view::generate(b)?;
            self.ui.coverage=output.report;
            (output.source,output.count)
        };
        self.ui.count = result.1;
        self.ui.stats = chrome::Summary::parse(&self.ui.coverage);
        self.ui.names = b
            .funcs
            .iter()
            .enumerate()
            .map(|(i, f)| (name(f), i))
            .collect();
        self.ui.aliases.clear();
        self.ui.labels=crate::labels::load(b);
        self.ui.readable = b.funcs.iter().enumerate()
            .filter(|(_, f)| self.ui.stats.get(f.address).0 == "readable")
            .map(|(i, _)| i).collect();
        // Only suggest names for anonymous, source-level functions.
        // Leave the actual symbols and the user's editor buffer unchanged.
        for block in result.0.split_inclusive("\n}\n"){
            let Some((_,body))=block.split_once("pub fn recovered_") else{continue};
            let Some((addr,_))=body.split_once('(') else{continue};
            let Ok(addr)=u64::from_str_radix(addr,16) else{continue};
            if self.ui.stats.get(addr).0!="readable" {continue}
            let start=block.len()-body.len()-"pub fn recovered_".len();
            let (label,_)=lift::style::shapes(&block[start..]);
            if !label.is_empty(){self.ui.aliases.insert(addr,label);}
        }
        Ok(result)
    }
    pub(super) fn align_start(&mut self,resume:bool){
        if resume{return}
        self.func_index=0;
        self.rust.row=0;
        self.rust.col=0;
        let mut fallback=None;
        if let Some(bin)=self.bin.as_ref(){
            for (row,line) in self.rust.lines.iter().enumerate(){
                let Some(&idx)=declaration(line).and_then(|n|self.ui.names.get(n)) else {continue};
                fallback.get_or_insert((row,idx));
                if self.ui.stats.get(bin.funcs[idx].address).0=="readable" {
                    fallback=Some((row,idx));break;
                }
            }
        }
        if let Some((row,idx))=fallback{self.func_index=idx;self.rust.row=row;self.rust.scroll=row;}
    }
    pub(super) fn session(&self) -> io::Result<()> {
        let Some(b) = &self.bin else { return Ok(()) };
        if !self.workspace.join("src/lib.rs").exists() {
            return Ok(());
        }
        let d = self.workspace.join(".epoxite");
        if d.is_symlink() || d.join("session").is_symlink() || d.join("analysis").is_symlink() || d.join("coverage.tsv").is_symlink() {
            return Err(io::Error::other("Refusing symlinked project metadata"));
        }
        fs::create_dir_all(&d)?;
        let key = identity(b);
        if self.ui.cache && !b.truncated {
            fs::write(d.join("coverage.tsv"),format!("{key}\n{}",self.ui.coverage))?;
            fs::write(
                d.join("analysis"),
                format!("{key}\n{}\n{}", self.ui.count, self.ui.original),
            )?
        }
        let mut session = format!(
            "{}\n{}\n{}\n{}\n{} {} {} {} {}\n",
            self.session_input(&d,b)?.display(),
            if b.raw { &b.arch } else { "-" },
            b.base,
            key,
            if self.generated_file {
                self.rust.row
            } else {
                0
            },
            self.rust.col,
            self.func_index,
            self.ui.left,
            self.ui.right
        );
        let saved = self.ui.positions.get(&self.workspace.join("src/lib.rs"));
        let marks = if self.generated_file {
            &self.ui.marks
        } else if let Some(v) = saved {
            &v.2
        } else {
            &self.ui.marks
        };
        for m in marks {
            session.push_str(&format!("b {m}\n"))
        }
        for p in self.ui.tabs.iter().chain(std::iter::once(&self.rust_path)) {
            if p.is_file() {
                session.push_str(&format!("t {}\n", p.display()))
            }
        }
        fs::write(d.join("session"), session)
    }
    pub(super) fn restore_session(&mut self) {
        let Some(b) = &self.bin else { return };
        if !self.inline_bytes{self.recent(&b.path);}
        self.ui.tabs.clear();
        self.ui.fold = None;
        self.ui.positions.clear();
        self.ui.marks.clear();
        self.ui.back.clear();
        self.ui.forward.clear();
        let Ok(data) = fs::read_to_string(self.workspace.join(".epoxite/session")) else {
            return;
        };
        let mut it = data.lines().skip(3);
        if !it.next().is_some_and(|key| same_session(b, key)) {
            return;
        }
        let fields: Vec<_> = it
            .next()
            .unwrap_or("")
            .split_whitespace()
            .filter_map(|s| s.parse::<usize>().ok())
            .collect();
        if let [r, c, f, l, a] = fields[..] {
            self.rust.row = r.min(self.rust.lines.len() - 1);
            self.rust.col = c.min(self.rust.line().chars().count());
            self.func_index = f.min(b.funcs.len().saturating_sub(1));
            if (12..=45).contains(&l) && (10..=35).contains(&a) {
                self.ui.left = l;
                self.ui.right = a
            }
        }
        for l in it {
            if let Some(p) = l.strip_prefix("t ") {
                let p = PathBuf::from(p);
                if p != self.rust_path && !self.ui.tabs.contains(&p) {
                    self.ui.tabs.push(p)
                }
            } else if let Some(Ok(i)) = l.strip_prefix("b ").map(str::parse::<usize>) {
                if i < self.rust.lines.len() {
                    self.ui.marks.push(i)
                }
            }
        }
    }
    pub(super) fn open_project(&mut self, p: &Path) -> io::Result<()> {
        if !p.is_dir() {
            return Err(io::Error::other("Expected a directory"));
        }
        let _ = self.explorer.cd(p.into());
        if let Ok(t) = fs::read_to_string(p.join(".epoxite/session")) {
            let mut it = t.lines();
            let file = PathBuf::from(it.next().unwrap_or(""));
            let arch = it.next().filter(|s| *s != "-");
            let base = it.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            if file.is_file() {
                return self.load_view(&file, arch, base, Some(p),true);
            }
        }
        for f in ["src/lib.rs", "src/main.rs"] {
            if p.join(f).is_file() {
                return self.open_source(&p.join(f), None);
            }
        }
        self.focus = Pane::Files;
        Ok(())
    }

    pub(super) fn locate(&mut self) -> bool {
        if !self.generated_file {
            return false;
        }
        let Some(f) = self.bin.as_ref().and_then(|b| b.funcs.get(self.func_index)) else {
            return false;
        };
        let n = name(f);
        if let Some(row) = self
            .rust
            .lines
            .iter()
            .position(|l| declaration(l) == Some(n.as_str()))
        {
            self.jump(row);
            // Show the function body immediately, even after a long forward jump.
            self.rust.scroll = row;
            true
        } else {
            self.status = format!("{} • no matching Rust definition", f.name);
            false
        }
    }
    fn jump(&mut self, row: usize) {
        if row != self.rust.row {
            self.ui.back.push(self.rust.row);
            self.ui.forward.clear()
        }
        self.place(row)
    }
    fn place(&mut self, row: usize) {
        self.rust.row = row.min(self.rust.lines.len() - 1);
        self.rust.home()
    }
    pub(crate) fn sync_function(&mut self) {
        if !self.generated_file || self.asm.dirty || self.focus != Pane::Rust {
            return;
        }
        if let Some(i) = self.rust.lines[..=self.rust.row]
            .iter()
            .rev()
            .find_map(|l| declaration(l))
            .and_then(|n| self.ui.names.get(n))
            .copied()
        {
            if i != self.func_index {
                self.func_index = i;
                if let Err(e) = self.reload_asm() {
                    self.status = e.to_string()
                }
            }
        }
    }
    fn open_path(&mut self, p: &Path) -> io::Result<()> {
        let path = expand_path(p).canonicalize()?;
        if path.is_dir() {
            self.open_project(&path)
        } else if is_probably_binary(&path)? {
            self.load_binary(&path, None, 0, None)
        } else {
            self.open_source(&path, None)
        }
    }
    fn show_rows(&mut self, title: &str, rows: Vec<usize>) {
        let list = rows
            .iter()
            .filter_map(|&r| {
                self.rust
                    .lines
                    .get(r)
                    .map(|l| format!("{}  {}", r + 1, l.trim()))
            })
            .collect();
        self.ui.rows = rows;
        self.ui.show(title, list)
    }
    fn execute(&mut self, action: &str, arg: &str, i: usize) -> io::Result<()> {
        match action {
            "Open file" | "Recent files" | "Tabs" => self.open_path(Path::new(arg))?,
            "Open project" => self.open_project(&expand_path(Path::new(arg)).canonicalize()?)?,
            "Paste hex"|"Paste bits"=>self.pasted(arg,action=="Paste bits")?,
            "Choose raw CPU"=>self.choose_cpu(arg)?,
            "ARCH PATH" => {
                let (arch, path) = arg
                    .split_once(' ')
                    .ok_or(io::Error::other("Use aarch64 /path/to/file"))?;
                self.load_binary(&expand_path(Path::new(path)).canonicalize()?, Some(arch), 0, None)?
            }
            "Line or 0x address" => {
                if arg.starts_with("0x") {
                    let addr = parse_address(arg).map_err(io::Error::other)?;
                    let idx = self
                        .bin
                        .as_ref()
                        .and_then(|b| {
                            b.funcs.iter().position(|f| {
                                addr == f.address || addr.wrapping_sub(f.address) < f.size as u64
                            })
                        })
                        .ok_or(io::Error::other("Address outside known functions"))?;
                    self.execute("Functions", "", idx)?;
                    if self.bits{
                        let f=&self.bin.as_ref().unwrap().funcs[idx];
                        self.bytes_at(f.offset.saturating_add((addr-f.address)as usize));return Ok(())
                    }
                    if let Some(r) = self.asm.lines.iter().position(|l| {
                        l.trim()
                            .split_once(':')
                            .and_then(|(a, _)| u64::from_str_radix(a, 16).ok())
                            == Some(addr)
                    }) {
                        self.asm.row = r;
                        self.asm.home()
                    }
                } else {
                    let r = arg
                        .parse::<usize>()
                        .map_err(io::Error::other)?
                        .saturating_sub(1);
                    if self.focus == Pane::Assembly {
                        self.asm.row = r.min(self.asm.lines.len() - 1);
                        self.asm.home()
                    } else {
                        self.focus = Pane::Rust;
                        self.jump(r)
                    }
                }
            }
            "Function label (- clears)" => {
                let b=self.bin.as_ref().ok_or(io::Error::other("Open a binary first"))?;
                let addr=b.funcs.get(self.func_index).ok_or(io::Error::other("No function selected"))?.address;
                self.ui.labels=crate::labels::set(b,addr,arg.trim())?;
                self.status=format!("Saved local label change at {addr:#x}");
            }
            "Call links" | "Blocks" | "Cross references" | "Library calls" => {
                let address = arg.split_whitespace().next().ok_or(io::Error::other("Missing address"))?;
                self.execute("Line or 0x address", address, 0)?;
            }
            "Functions" => {
                self.focus = Pane::Assembly;
                self.switch_function(i as isize - self.func_index as isize)
            }
            "References" | "Bookmarks" => {
                self.focus = Pane::Rust;
                self.jump(self.ui.rows[i])
            }
            "Replace: old => new" | "Rename to" => {
                let t = token(&self.rust);
                let src = self.rust.text();
                let new = if action == "Rename to" {
                    if t.is_empty()
                        || arg.is_empty()
                        || !arg.chars().all(word)
                        || arg.starts_with(|c: char| c.is_ascii_digit())
                    {
                        return Err(io::Error::other(
                            "Select an identifier and enter its new name",
                        ));
                    }
                    src.split_inclusive(|c| !word(c))
                        .map(|piece| {
                            let a = piece.trim_end_matches(|c| !word(c));
                            if a == t {
                                format!("{arg}{}", &piece[a.len()..])
                            } else {
                                piece.into()
                            }
                        })
                        .collect::<String>()
                } else {
                    let (a, b) = arg
                        .split_once("=>")
                        .ok_or(io::Error::other("Expected old => new"))?;
                    if a.trim().is_empty() {
                        return Err(io::Error::other("Empty search"));
                    }
                    src.replace(a.trim(), b.trim())
                };
                if src != new {
                    self.rust.rewrite(&new);
                    self.status = "Updated Rust buffer • U to undo".into()
                }
            }
            "Assembly% Explorer%" => {
                let v: Vec<usize> = arg
                    .split_whitespace()
                    .filter_map(|v| v.parse().ok())
                    .collect();
                if let [a @ 12..=45, b @ 10..=35] = v[..] {
                    self.ui.left = a;
                    self.ui.right = b
                } else {
                    return Err(io::Error::other("Use two percentages, e.g. 30 20"));
                }
            }
            "Comment" => {
                self.rust.home();
                self.rust.insert_str(&format!("// {arg}\n"));
                self.focus = Pane::Rust
            }
            "Welcome" | "Commands" => self.command(arg.split("   ").next().unwrap_or(arg))?,
            _ => {}
        }
        Ok(())
    }
    fn command(&mut self, cmd: &str) -> io::Result<()> {
        match cmd {
            "Open file" | "Open project" => self.ui.input(cmd),
            "Paste hex"|"Paste bits"=>self.ui.input(cmd),
            "Open raw bytes" => self.ui.input("ARCH PATH"),
            "Recent files" => self.ui.menu(
                cmd,
                &fs::read_to_string(config().join("recent")).unwrap_or_default(),
            ),
            "Go to line or address" => self.ui.input("Line or 0x address"),
            "Keyboard shortcuts" => self.ui.menu(cmd, HELP),
            "Settings" => {
                fs::create_dir_all(config())?;
                if !settings().exists() {
                    fs::write(settings(), DEFAULT)?
                }
                self.open_source(&settings(), None)?;
                self.status = "Settings • save and reopen Epoxite to apply".into()
            }
            "Cycle theme" => {
                self.ui.theme = match self.ui.theme.as_str() {
                    "paper" => "terminal",
                    "terminal" => "midnight",
                    _ => "paper",
                }
                .into()
            }
            "Find in folder" => {
                self.focus = Pane::Files;
                self.handle(Key::Ch('?'))
            }
            "Save" => self.save()?,
            "Quit" => {
                if self.bin.is_none() && !self.rust.dirty && !self.asm.dirty {
                    self.running = false
                } else {
                    self.handle(Key::Ch('q'))
                }
            }
            "Tabs" => self.ui.show(
                cmd,
                self.ui
                    .tabs
                    .iter()
                    .chain(std::iter::once(&self.rust_path))
                    .filter(|p| p != &&self.rust_path || p.is_file())
                    .map(|p| p.display().to_string())
                    .collect(),
            ),
            "Back" => {
                if let Some(r) = self.ui.back.pop() {
                    self.ui.forward.push(self.rust.row);
                    self.place(r)
                }
            }
            "Forward" => {
                if let Some(r) = self.ui.forward.pop() {
                    self.ui.back.push(self.rust.row);
                    self.place(r)
                }
            }
            "Next readable function" => self.jump_readable(1),
            "Previous readable function" => self.jump_readable(-1),
            "Toggle hex grid" => self.toggle_grid()?,
            "Toggle readable list" => {
                self.ui.hide_outline = !self.ui.hide_outline;
                self.status = if self.ui.hide_outline {"Readable list hidden"} else {"Readable list on   ·   needs a wide binary workspace"}.into();
            }
            "Toggle line wrap" => {
                self.ui.wrap=!self.ui.wrap;
                self.rust.scroll_x=0;
                self.status=if self.ui.wrap{"Line wrap on"}else{"Line wrap off"}.into()
            }
            "Resize panels" => self.ui.input("Assembly% Explorer%"),
            "Replace all" => self.ui.input("Replace: old => new"),
            "Rename identifier (text)" => self.ui.input("Rename to"),
            "Go to definition" | "Find references in buffer" => {
                let t = token(&self.rust);
                if t.is_empty() {
                    return Err(io::Error::other("Move the Rust cursor onto a name"));
                }
                if cmd == "Go to definition" {
                    let r = self
                        .rust
                        .lines
                        .iter()
                        .position(|l| declaration(l) == Some(&t))
                        .ok_or(io::Error::other("No matching function"))?;
                    self.jump(r);
                    self.rust.scroll=r;
                    self.status="Definition   ·   [ to go back".into();
                } else {
                    self.show_rows(
                        "References",
                        self.rust
                            .lines
                            .iter()
                            .enumerate()
                            .filter(|(_, l)| l.split(|c| !word(c)).any(|w| w == t))
                            .map(|(i, _)| i)
                            .collect(),
                    )
                }
            }
            "Toggle bookmark" => {
                let r = self.rust.row;
                if self.ui.marks.contains(&r) {
                    self.ui.marks.retain(|v| *v != r)
                } else {
                    self.ui.marks.push(r)
                }
            }
            "Bookmarks" => self.show_rows(
                cmd,
                self.ui
                    .marks
                    .iter()
                    .copied()
                    .filter(|r| *r < self.rust.lines.len())
                    .collect(),
            ),
            "Comment line" => self.ui.input("Comment"),
            "ELF dependencies" => {
                let bin = self
                    .bin
                    .as_ref()
                    .ok_or(io::Error::other("Open a binary first"))?;
                let out = Command::new("readelf")
                    .env("LC_ALL", "C")
                    .args(["-d", "--"])
                    .arg(&bin.path)
                    .output()?;
                if !out.status.success() {
                    return Err(io::Error::other("readelf could not read this file"));
                }
                self.ui.show(
                    cmd,
                    String::from_utf8_lossy(&out.stdout)
                        .lines()
                        .filter(|l| l.contains("(NEEDED)"))
                        .map(|l| l.trim().to_owned())
                        .collect(),
                )
            }
            "Toggle fold" => {
                if self.ui.fold.take().is_none() {
                    let r = self.rust.row;
                    let col = self
                        .rust
                        .line()
                        .chars()
                        .position(|c| c == '{')
                        .ok_or(io::Error::other("Select a line containing {"))?;
                    self.rust.col = col;
                    self.bracket()?;
                    let end = self.rust.row;
                    self.place(r);
                    if end > r {
                        self.ui.fold = Some((r, end))
                    }
                }
            }
            "Match bracket" => self.bracket()?,
            "Compare with generated Rust" => {
                let a: Vec<_> = self.ui.original.split('\n').collect();
                let list = (0..a.len().max(self.rust.lines.len()))
                    .filter_map(|r| {
                        let old = a.get(r).copied().unwrap_or("");
                        let new = self.rust.lines.get(r).map_or("", |l| l.as_str());
                        (old != new).then(|| {
                            format!(
                                "{:4}  {:<30} │ {}",
                                r + 1,
                                old.chars().take(30).collect::<String>(),
                                new
                            )
                        })
                    })
                    .collect();
                self.ui.show("Generated  │  Edited • changed rows", list)
            }
            "Format with rustfmt" => {
                let mut p = Command::new("rustfmt")
                    .args(["--edition", "2021", "--emit", "stdout"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()?;
                let mut pipe = p.stdin.take().unwrap();
                let src = self.rust.text();
                let writer = std::thread::spawn(move || pipe.write_all(src.as_bytes()));
                let out = p.wait_with_output()?;
                let result = writer
                    .join()
                    .map_err(|_| io::Error::other("Format input failed"))?;
                if out.status.success() {
                    result?;
                    self.rust.rewrite(&String::from_utf8_lossy(&out.stdout))
                } else {
                    self.ui
                        .menu("rustfmt", &String::from_utf8_lossy(&out.stderr))
                }
            }
            "Cargo check (trusted project only)" => {
                if self.rust.dirty {
                    return Err(io::Error::other("Save first"));
                }
                let dir = self
                    .rust_path
                    .ancestors()
                    .find(|p| p.join("Cargo.toml").is_file())
                    .ok_or(io::Error::other("No Cargo project"))?;
                let out = check(dir)?;
                self.ui.menu(
                    if out.status.success() {
                        "Check passed"
                    } else {
                        "Check failed"
                    },
                    &String::from_utf8_lossy(&out.stderr),
                )
            }
            "Functions" => self.browse_functions()?,
            "Label function" => self.ui.input("Function label (- clears)"),
            "Blocks" | "Cross references" | "Library calls" => {
                let b=self.bin.as_ref().ok_or(io::Error::other("Open a binary first"))?;
                let addr=b.funcs.get(self.func_index).map(|f| f.address);
                let items=crate::lift::insight::navigate::rows(b,cmd,if cmd=="Library calls"{None}else{addr})?;
                if items.is_empty(){ self.status="No matching references in decoded code".into(); }
                else{self.ui.show(cmd,items);}
            }
            "Call links" | "Explain function" | "Recovery stats" => {
                let b = self.bin.as_ref().ok_or(io::Error::other("Open a binary first"))?;
                let addr = b.funcs.get(self.func_index).ok_or(io::Error::other("No function selected"))?.address;
                if cmd == "Call links" {
                    let links = crate::lift::insight::neighbors(b,addr);
                    if links.is_empty() { self.status="No resolved internal calls or callers".into(); }
                    else { self.ui.show(cmd,links); }
                } else {
                    let details = if self.ui.coverage.is_empty() {crate::lift::recover(b,false)?.report}
                        else {self.ui.coverage.clone()};
                    let text = if cmd == "Recovery stats" {crate::lift::insight::stats(&details)}
                        else {crate::lift::insight::explain(b,&details,addr)};
                    self.ui.menu(cmd,&text);
                }
            }
            "Strings" | "Calls" | "Recovery details" => {
                let b = self
                    .bin
                    .as_ref()
                    .ok_or(io::Error::other("Open a binary first"))?;
                match cmd{
"Strings"=>self.ui.menu(cmd,&program_analysis::strings_report(b)),
"Calls"=>self.ui.menu(cmd,&decompile_aarch64_calls::report(b)),
_ if !self.ui.coverage.is_empty()=>self.ui.show(cmd,self.ui.coverage.lines().map(|l|l.replace('\t',"  ")).collect()),
_=>self.ui.menu(cmd,&format!("{} • {} • {} functions/ranges\n{} generated functions including partial paths\nNo equivalence claim. Check assembly.\nTruncated input: {}",b.format,b.arch,b.funcs.len(),self.ui.count,b.truncated))
}
            }
            _ => {}
        }
        Ok(())
    }
    fn bracket(&mut self) -> io::Result<()> {
        let r = self.rust.row;
        let c = self.rust.col;
        let ch = self.rust.line().chars().nth(c).unwrap_or(' ');
        let (mate, reverse) = match ch {
            '(' => (')', false),
            '[' => (']', false),
            '{' => ('}', false),
            ')' => ('(', true),
            ']' => ('[', true),
            '}' => ('{', true),
            _ => return Err(io::Error::other("Place the cursor on a bracket")),
        };
        let mut depth = 0;
        for row in (0..self.rust.lines.len()).map(|i| {
            if reverse {
                self.rust.lines.len() - 1 - i
            } else {
                i
            }
        }) {
            if (reverse && row > r) || (!reverse && row < r) {
                continue;
            }
            let v: Vec<_> = self.rust.lines[row].chars().collect();
            for col in (0..v.len()).map(|i| if reverse { v.len() - 1 - i } else { i }) {
                if row == r && ((reverse && col > c) || (!reverse && col < c)) {
                    continue;
                }
                if v[col] == ch {
                    depth += 1
                } else if v[col] == mate {
                    depth -= 1;
                    if depth == 0 {
                        self.jump(row);
                        self.rust.col = col;
                        return Ok(());
                    }
                }
            }
        }
        Err(io::Error::other("Unmatched bracket"))
    }
    fn mouse_event(&mut self, b: u16, x: usize, y: usize) {
        let (w, h) = term::dimensions();
        let Some((pane,frame))=self.panes(w,h).into_iter().find(|(_,r)|
            x>=r.x && x<r.x+r.w && y>=r.y && y<r.y+r.h) else{return};
        let frame=if pane==Pane::Files{
            if self.outline_click(frame,x,y,b){return}
            self.files_area(frame)
        }else{frame};
        let area=chrome::body(frame);
        if pane==Pane::Assembly && self.bits && self.ui.grid {
            self.grid_click(frame,b,x,y);return
        }
        if pane != self.focus {
            self.ui.drag = None;
            self.mode = Mode::Normal
        }
        self.focus = pane;
        if b == 64 || b == 65 {
            for _ in 0..3 {
                self.move_focus(if b == 64 { Key::Up } else { Key::Down })
            }
            return;
        }
        if y<area.y||y>=area.y+area.h||x<area.x||x>=area.x+area.w{return}
        if pane == Pane::Files {
            self.explorer.selected = (self.explorer.scroll + y-area.y)
                .min(self.explorer.items.len().saturating_sub(1));
            return;
        }
        let gutter=chrome::gutter(self.rust.lines.len(),area.w,pane==Pane::Rust&&self.ui.numbers).max(1);
        let col=x.saturating_sub(area.x+gutter);
        let clicked=if pane==Pane::Rust {
            self.ui.rust_rows.get(y-area.y).map(|p|p.hit(col))
        }else{Some((self.asm.scroll+y-area.y,self.asm.scroll_x+col))};
        let Some((row,col))=clicked else{return};
        let Some(e)=self.selected_editor_mut() else{return};
        e.row=row.min(e.lines.len()-1);
        e.col=col.min(e.lines[e.row].chars().count());
        e.break_group();
        let (row, col, line) = (e.row, e.col, e.line());
        if b == 0 {
            self.ui.drag = Some((row, col))
        }
        if b == 32 {
            if let Some((a, c)) = self.ui.drag {
                if a == row {
                    let t: String = line
                        .chars()
                        .skip(c.min(col))
                        .take(c.abs_diff(col) + 1)
                        .collect();
                    self.status = format!("Copied {} characters", t.chars().count());
                    self.clipboard = Clipboard::Text(t)
                }
            }
        }
    }
    fn dispatch(&mut self, key: Key) -> io::Result<()> {
        if self.ui.title=="Functions" && self.bin.is_some(){ return self.browser_key(key); }
        if !self.ui.title.is_empty() {
            let u=&mut self.ui;
            let home=u.title=="Welcome";
            if home {
                let quick=match key{
                    Key::Ch(c @ '1'..='4') if u.query.is_empty()=>Some((c as u8-b'1') as usize),
                    Key::Mouse(0,x,y)=>u.quick_recent(x,y),
                    _=>None,
                };
                if let Some(path)=quick.and_then(|k|u.recent_paths.get(k)).cloned(){
                    u.title.clear();u.from_home=false;
                    return self.open_path(Path::new(&path));
                }
                match key{
                    Key::Ctrl('o')=>{u.from_home=true;u.input("Open file");return Ok(())},
                    Key::Ctrl('p')=>{u.from_home=true;u.menu("Commands",ACTIONS);return Ok(())},
                    Key::Ch('?')=>{u.from_home=true;u.menu("Keyboard shortcuts",HELP);return Ok(())},
                    Key::Ch('q') if u.query.is_empty()=>{u.title.clear();self.mode=Mode::ConfirmQuit;return Ok(())},
                    _=>()
                }
            }
            let key=if let Key::Mouse(0,x,y)=key{
                if u.ask{return Ok(())}
                let Some(k)=u.click_menu(x,y) else{return Ok(())};
                u.pick=k;
                Key::Enter
            }else{key};
            match key{
                Key::Escape|Key::CtrlC=>{
                    self.pending=None;
                    if u.from_home{u.from_home=false;u.menu("Welcome",HOME)}
                    else{u.title.clear()}
                }
                Key::Ch(c) if c!='\t'=>{u.query.push(c);u.pick=0}
                Key::Backspace=>{u.query.pop();u.pick=0}
                Key::Up|Key::Mouse(64,..)=>u.pick=u.pick.saturating_sub(1),
                Key::Down|Key::Mouse(65,..)=>u.pick=(u.pick+1).min(u.matches().len().saturating_sub(1)),
                Key::Home=>u.pick=0,
                Key::End=>u.pick=u.matches().len().saturating_sub(1),
                Key::PageUp=>u.pick=u.pick.saturating_sub(u.page_size()),
                Key::PageDown=>u.pick=(u.pick+u.page_size()).min(u.matches().len().saturating_sub(1)),
                Key::Enter=>{
                    let (i,arg)=if u.ask{(0,u.query.clone())}else{
                        let Some(&i)=u.matches().get(u.pick) else{return Ok(())};
                        (i,u.list[i].clone())
                    };
                    let title=std::mem::take(&mut u.title);
                    let back=home || u.from_home;
                    u.from_home=false;
                    self.full=None;
                    let result=self.execute(&title,&arg,i);
                    self.ui.from_home=back&&!self.ui.title.is_empty();
                    result?;
                }
                _=>()
            }
            return Ok(());
        }
        if self.mode==Mode::Prompt(Prompt::CodeSearch) && self.focus==Pane::Rust{
            self.find_input(key);return Ok(());
        }
        if !matches!(self.mode, Mode::Normal | Mode::Write) {
            self.handle(key);
            return Ok(());
        }
        if let Key::Mouse(b, x, y) = key {
            if self.ui.mouse {
                self.mouse_event(b, x, y)
            }
            return Ok(());
        }
        if matches!(key, Key::Ctrl('z' | 'y')) {
            if let Some(e) = self.selected_editor_mut() {
                if key == Key::Ctrl('z') {
                    e.undo();
                } else {
                    e.redo();
                }
            }
            return Ok(());
        }
        if self.mode == Mode::Write {
            self.handle(key);
            return Ok(());
        }
        let key = self
            .ui
            .bindings
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, k)| *k)
            .unwrap_or(key);
        if self.focus==Pane::Assembly && self.bits && self.ui.grid && self.grid_key(key){return Ok(())}
        match key {
            Key::Ch('/') if self.focus==Pane::Rust => self.begin_find(),
            Key::Ch('n'|'N') if self.focus==Pane::Rust => self.find_again(key==Key::Ch('N')),
            Key::Escape if self.focus==Pane::Rust && self.ui.search.active()=>self.end_find(),
            Key::Enter if self.focus==Pane::Rust => self.command("Go to definition")?,
            Key::Ch('g') => self.command("Toggle readable list")?,
            Key::Ch('x') => self.toggle_grid()?,
            Key::Ch('.') => self.jump_readable(1),
            Key::Ch(',') => self.jump_readable(-1),
            Key::Ch('z') if self.focus==Pane::Rust=>self.command("Toggle line wrap")?,
            Key::Ch('f')=>self.command("Functions")?,
            Key::Ch('v')=>self.flip_view()?,
            Key::Ch('w'|'p') if self.bits && self.focus==Pane::Assembly=>self.status="Read-only bytes • v for assembly notes".into(),
            Key::Ctrl('p') => self.ui.menu("Commands", ACTIONS),
            Key::Ch('?') if self.focus != Pane::Files => self.command("Keyboard shortcuts")?,
            Key::Ctrl('f') => self.command("Find in folder")?,
            Key::Ctrl('o') => self.command("Open file")?,
            Key::Ctrl('g') => self.command("Go to line or address")?,
            Key::Ch('b') => self.command("Toggle bookmark")?,
            Key::Ch('[') => self.command("Back")?,
            Key::Ch(']') => self.command("Forward")?,
            Key::Ch('\t') => {
                self.focus = match self.focus {
                    Pane::Assembly => Pane::Rust,
                    Pane::Rust => Pane::Files,
                    Pane::Files => Pane::Assembly,
                }
            }
            _ => self.handle(key),
        }
        if self.full.is_some() {
            self.full = Some(self.focus)
        }
        Ok(())
    }
    pub(super) fn event(&mut self, key: Key) {
        let row = self.rust.row;
        let edited = self.mode==Mode::Write ||
            (self.mode==Mode::Normal && self.ui.title.is_empty() && matches!(key,Key::Ch('w'|'p'|'U'|'R')|Key::Ctrl('z'|'y'))) ||
            (!self.ui.title.is_empty() && self.ui.title!="Functions" && matches!(key,Key::Enter|Key::Mouse(0,..)));
        if edited {self.ui.search=find::Search::default()}
        if let Err(e) = self.dispatch(key) {
            self.status = e.to_string()
        }
        if let Some((a, b)) = self.ui.fold {
            if self.mode == Mode::Write
                || matches!(
                    key,
                    Key::Mouse(..) | Key::Ch('U' | 'R' | 'p') | Key::Ctrl('z' | 'y')
                )
                || b >= self.rust.lines.len()
            {
                self.ui.fold = None
            } else if self.rust.row > a && self.rust.row <= b {
                if row == a && b + 1 < self.rust.lines.len() {
                    self.place(b + 1)
                } else if row > b {
                    self.place(a)
                } else {
                    self.ui.fold = None
                }
            }
        }
        if self.rust.row != row && self.mode == Mode::Normal {
            self.sync_function()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn declarations() {
        assert_eq!(declaration("pub unsafe fn sum(a:u32) {"), Some("sum"));
        assert_eq!(declaration("// fn fake()"), None)
    }
    #[test]
    fn editing() {
        let mut e = Editor::from_text("let x_2 = 9;", false);
        e.col = 5;
        assert_eq!(token(&e), "x_2");
        e.rewrite("new");
        assert!(e.undo());
        assert_eq!(e.text(), "let x_2 = 9;");
        assert!(e.redo());
        assert_eq!(e.text(), "new")
    }
    #[test]
    fn palette() {
        let mut u = Desk::default();
        u.menu("Commands", ACTIONS);
        u.query = "RUSTFMT".into();
        let hits = u.matches();
        assert_eq!(hits.len(), 1);
        assert_eq!(u.list[hits[0]], "Format with rustfmt")
    }
    #[test]
    fn cache_identity() {
        let mut b = BinaryInfo::open(Path::new("examples/add.raw"), Some("x86_64"), 0).unwrap();
        let key = identity(&b);
        b.base = 123;
        assert_ne!(key, identity(&b));
        b.base = 0;
        b.data.push(1);
        assert_ne!(key, identity(&b))
    }
    #[test]
    fn previous_sessions_only_match_the_same_input() {
        let mut b = BinaryInfo::open(Path::new("examples/add.raw"), Some("x86_64"), 0).unwrap();
        assert!(same_session(&b, &identity(&b)));
        for v in ["1.1b", "1.1c", "1.1.0-beta.2", "1.2.0-alpha.1", "1.2.0-alpha.2", "1.2.0-alpha.3", "1.2.0-beta.1", "1.2.0-beta.2", "1.2.0-beta.3", "1.2.0-beta.4", "1.2.0-beta.5", "1.2.0-beta.5+arm64.1", "1.2.0-beta.5+arm64.2", "1.3.0-alpha.1", "1.3.0-alpha.1+arm64.1", "1.3.0-beta.1", "1.3.0-beta.2", "1.3.0-beta.3", "1.3.0-beta.4", "1.1a", "1.0h"] {
            let key = identity_for(&b, v);
            assert!(same_session(&b, &key));
            assert_ne!(key, identity(&b));
            b.base = 16;
            assert!(!same_session(&b, &key));
            b.base = 0;
        }
    }
    #[test]
    fn clipped_unicode() {
        let mut s = Screen::new(12, 2);
        paint(&mut s, 1, 1, "let π = \"αβ\"; // test", 253, true);
        s.theme("paper", 121)
    }
}

#[cfg(test)]
mod screen_checks {
    use super::*;
    #[test]
    fn welcome_keeps_the_actions_and_footer() {
        let mut app = App::new(&Options::default()).unwrap();
        app.ui = Desk::default();
        app.ui.menu("Welcome", HOME);
        for w in [54, 66, 67, 77, 78, 80, 114] {
            for h in 16..=36 {
                let s = app.canvas(w, h);
                let rows = (0..h).map(|i| s.row_text(i)).collect::<Vec<_>>().join("\n");
                let large = w >= 67 && h >= 24;
                assert_eq!(rows.contains("██████████"), large, "{w}x{h}");
                assert_eq!(rows.contains("Epoxite  1.3f"), !large, "{w}x{h}");
                for item in HOME.lines() {
                    let action = item.split("   ").next().unwrap();
                    assert!(rows.contains(action), "{w}x{h} missing {action}");
                }
                assert!(rows.contains("Type to filter actions") && rows.contains("Enter"));
            }
        }
    }
    #[test]
    fn picker_adapts_to_short_and_narrow_terminals() {
        let mut app = App::new(&Options::default()).unwrap();
        app.ui = Desk::default();
        app.bin = Some(BinaryInfo::open(Path::new("examples/add.o"), None, 0).unwrap());
        for w in [30,39,44,55,68,78,80,89,108,148] {
            for h in [8,9,10,12,14,17,25,48] {
                for title in ["Functions","Commands","Welcome"] {
                    if title == "Functions" {
                        app.browse_functions().unwrap();
                        for c in "add".chars(){app.browser_key(Key::Ch(c)).unwrap();}
                    } else {
                        app.ui.menu(title, "add\nsecond\nthird");
                        app.ui.query = "add".into();
                    }
                    let s = app.canvas(w, h);
                    let rows = (0..h).map(|row| s.row_text(row)).collect::<Vec<_>>().join("\n");
                    let label = if title == "Welcome" && w >= chrome::LOGO_WIDTH && h >= 21 {
                        "Binary to Rust   /   v1.3f"
                    } else if title == "Welcome" {
                        "Epoxite  1.3f"
                    } else {
                        title
                    };
                    assert!(rows.contains(label), "{title} at {w}x{h}");
                    assert!(rows.contains("▎") && rows.contains("add") && rows.contains("Enter"), "{rows}");
                    assert_eq!(app.ui.matches(), vec![0]);
                }
            }
        }
    }
}
