use super::*;
use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    process::{Command, Stdio},
};
const DEFAULT: &str = r#"[appearance]
theme = "terminal"
accent = 117
mouse = true
line_numbers = true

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
fn config() -> PathBuf {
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
        "--version" | "-V" => println!("Epoxite 1.1a"),
        "themes" => println!("midnight  paper  terminal"),
        "config" => {
            fs::create_dir_all(config()).map_err(|e| e.to_string())?;
            if !settings().exists() {
                fs::write(settings(), DEFAULT).map_err(|e| e.to_string())?
            }
            println!("{}", settings().display())
        }
        "doctor" => {
            println!(
                "TERM {} | config {}",
                env::var("TERM").unwrap_or_default(),
                settings().display()
            );
            for name in ["stty", "objdump", "rustfmt", "cargo", "rustc"] {
                println!(
                    "{name}: {}",
                    if Command::new(name).arg("--version").output().is_ok() {
                        "available"
                    } else {
                        "missing"
                    }
                )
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
const ACTIONS:&str="Open file   Ctrl+O\nOpen project\nOpen raw bytes\nPaste hex\nPaste bits\nRecent files\nGo to line or address   Ctrl+G\nFunctions\nStrings\nELF dependencies\nCalls\nRecovery details\nFind in folder   Ctrl+F\nFind references in buffer\nGo to definition\nRename identifier (text)\nReplace all\nMatch bracket\nToggle fold\nToggle bookmark\nBookmarks\nComment line\nCompare with generated Rust\nFormat with rustfmt\nCargo check (trusted project only)\nTabs\nBack\nForward\nResize panels\nCycle theme\nSettings\nKeyboard shortcuts\nSave   s\nQuit";
const HELP:&str="Ctrl+P   Search commands\nCtrl+O   Open file\nCtrl+G   Jump to line or 0x address\nCtrl+F   Search explorer folder\nv        Binary / assembly\nTab      Next pane\n1 2 3    Assembly / Rust / Files\n! @ #    Fullscreen pane\nh j k l  Move • h/l change ASM function\nEnter    Open or jump to Rust\nw Esc    Start / stop editing\ns q      Save / quit\n/        Search active pane\n?        Help or search file contents in Files\nc p C    Copy / paste / copy path\nU R      Undo / redo (Ctrl+Z / Ctrl+Y)\nt        Toggle trash\nn N      New file / folder\nd D      Trash / permanent delete in Files\nb        Bookmark line\n[ ]      Back / forward\nDrag     Copy text from one line";
#[derive(Default)]
pub(super) struct Desk {
    pub theme: String,
    pub accent: u8,
    pub tab: usize,
    pub indent: bool,
    pub numbers: bool,
    pub mouse: bool,
    pub left: usize,
    pub right: usize,
    pub original: String,
    coverage: String,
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
    drag: Option<(usize, usize)>,
    rows: Vec<usize>,
    names: BTreeMap<String, usize>,
}
impl Desk {
    pub fn new(home: bool) -> Self {
        let mut d = Self {
            theme: "terminal".into(),
            accent: 117,
            tab: 4,
            indent: true,
            numbers: true,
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
    let mut h = DefaultHasher::new();
    ("1.1a", &b.data, &b.arch, b.base, b.raw, &b.path).hash(&mut h);
    format!("{:016x}", h.finish())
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
    while let Some(c) = rest.chars().next() {
        let n = if rest.starts_with("//") {
            rest.len()
        } else if c == '"' {
            rest[1..].find('"').map_or(rest.len(), |i| i + 2)
        } else if word(c) {
            rest.len() - rest.trim_start_matches(word).len()
        } else {
            c.len_utf8()
        };
        let t = &rest[..n];
        let color = match t {
            "pub" | "fn" | "let" | "mut" | "if" | "else" | "while" | "loop" | "match"
            | "return" | "unsafe" | "struct" | "impl" | "for" | "in" | "use" | "as" | "break" => {
                181
            }
            "u8" | "i32" | "u32" | "usize" | "i64" | "u64" | "bool" | "add" | "sub" | "mov"
            | "ret" | "ldr" | "str" | "cmp" | "bl" => 121,
            _ if t.starts_with("//") => 108,
            _ if c == '"' || c.is_ascii_digit() => 180,
            _ if !rust && "wxr".contains(c) && t.len() > 1 && t[1..].parse::<u8>().is_ok() => 111,
            _ => fg,
        };
        let w = t.chars().count();
        s.put(pos, y, t, color, None, w);
        pos += w;
        rest = &rest[n..];
    }
}
impl App {
    pub(super) fn overlay(&self, s: &mut Screen, w: usize, h: usize) {
        let u = &self.ui;
        let home=u.title=="Welcome";
        let width=w.min(if home{56}else{78});
        let x = (w - width) / 2;
        let height=h.min(if u.ask{8}else if home{14}else{(u.list.len()+5).clamp(8,23)});
        let y = (h - height) / 2;
        let r = Rect {
            x,
            y,
            w: width,
            h: height,
        };
        let caption=if home{"EPOXITE  1.1a".to_string()}else{u.title.clone()};
        s.frame(r,&caption,false);
        if home&&y>=2{
            let tag="BINARY  /  RUST";
            s.put((w-tag.len())/2,y-2,tag,247,None,tag.len());
        }
        let mut put = |row: usize, t: &str, color| s.put(x + 2, y + row, t, color, None, width - 4);
        let tail:String=u.query.chars().rev().take(width.saturating_sub(8)).collect::<Vec<_>>().into_iter().rev().collect();
        if u.query.is_empty()&&!u.ask{put(1,if home{"Welcome   ·   Type to filter"}else{"Search…"},249);}
        else{put(1,&format!("› {tail}█"),231);}
        if u.ask{
            put(3,match u.title.as_str(){
                "Paste hex"=>"Example   00 00 01 0b c0 03 5f d6",
                "Paste bits"=>"Eight bits per byte, in file order",
                "ARCH PATH"=>"Example   aarch64 ./sample.raw",
                "Open file"|"Open project"=>"Enter a relative or absolute path",
                _=>""
            },247);
        }
        let items = u.matches();
        if items.is_empty()&&!u.ask{put(3,"No matches",247)}
        let cap = height - 5;
        for (k, i) in items
            .iter()
            .enumerate()
            .skip((u.pick / cap) * cap)
            .take(cap)
        {
            let on = k == u.pick;
            let (label,key)=u.list[*i].split_once("   ").unwrap_or((&u.list[*i],""));
            let marker=if on{"›"}else{" "};
            let text=if !key.is_empty() && (home||u.title=="Commands") && label.len()+key.len()+9<width{
                format!("{marker}  {label:<space$}{key}",space=width-8-key.len())
            }else{format!("{marker}  {}",u.list[*i])};
            put(3+k%cap,&text,if on{231}else{249});
        }
        put(
            height - 2,
            if u.ask {
                "Enter accept   Esc cancel"
            } else {
                if width<46{"↑↓ Move  Enter  Esc"}else{"↑↓ Move    Enter Select    Esc Close"}
            },
            110,
        );
    }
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
        self.ui.names = b
            .funcs
            .iter()
            .enumerate()
            .map(|(i, f)| (name(f), i))
            .collect();
        Ok(result)
    }
    pub(super) fn align_start(&mut self,resume:bool){
        if resume{return}
        self.func_index=0;
        self.rust.row=0;
        self.rust.col=0;
        if let Some((row,idx))=self.rust.lines.iter().enumerate().find_map(|(r,l)| self.ui.names.get(declaration(l)?).map(|&i|(r,i))){
            self.func_index=idx;self.rust.row=row;self.rust.scroll=row;
        }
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
        if it.next() != Some(identity(b).as_str()) {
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
    fn sync_function(&mut self) {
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
        let path = p.canonicalize()?;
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
            "Open project" => self.open_project(&Path::new(arg).canonicalize()?)?,
            "Paste hex"|"Paste bits"=>self.pasted(arg,action=="Paste bits")?,
            "Choose raw CPU"=>self.choose_cpu(arg)?,
            "ARCH PATH" => {
                let (arch, path) = arg
                    .split_once(' ')
                    .ok_or(io::Error::other("Use aarch64 /path/to/file"))?;
                self.load_binary(&Path::new(path).canonicalize()?, Some(arch), 0, None)?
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
                    self.jump(r)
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
            "Functions" | "Strings" | "Calls" | "Recovery details" => {
                let b = self
                    .bin
                    .as_ref()
                    .ok_or(io::Error::other("Open a binary first"))?;
                let defs: std::collections::BTreeSet<_> =
                    self.ui.original.lines().filter_map(declaration).collect();
                match cmd{
"Functions"=>self.ui.show(cmd,b.funcs.iter().map(|f|format!("0x{:08x}  {:10}  {}",f.address,if defs.contains(name(f).as_str()){"Name match"}else{"Unmapped"},f.name)).collect()),
"Strings"=>self.ui.menu(cmd,&program_analysis::strings_report(b)),
"Calls"=>self.ui.menu(cmd,&decompile_aarch64_calls::report(b)),
_ if !self.ui.coverage.is_empty()=>self.ui.show(cmd,self.ui.coverage.lines().map(|l|l.replace('\t',"  ")).collect()),
_=>self.ui.menu(cmd,&format!("{} • {} • {} functions/ranges\n{} generated functions including partial paths\nName match = symbol matches a generated fn\nUnmapped = no matching generated name\nNo equivalence claim. Check assembly.\nTruncated input: {}",b.format,b.arch,b.funcs.len(),self.ui.count,b.truncated))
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
        if y < 2 || y >= h - 4 {
            return;
        }
        let l = (w * self.ui.left / 100).max(24);
        let r = w - (w * self.ui.right / 100).max(19);
        let gap=usize::from(w>=90&&l>=25&&self.full.is_none());
        if gap==1&&(x==l-1||x==r){return}
        let (pane, start, width) = if (52..82).contains(&w)&&self.bin.is_some()&&self.full.is_none()&&self.focus!=Pane::Files {
            if x<25{(Pane::Assembly,0,25)}else{(Pane::Rust,25,w-25)}
        }else if w < 82 || self.full.is_some() {
            (self.focus, 0, w)
        } else if x < l {
            (Pane::Assembly, 0, l-gap)
        } else if x >= r {
            (Pane::Files, r+gap, w - r-gap)
        } else {
            (Pane::Rust, l, r - l)
        };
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
        if pane == Pane::Files {
            self.explorer.selected = (self.explorer.scroll + y.saturating_sub(3))
                .min(self.explorer.items.len().saturating_sub(1));
            return;
        }
        let gutter=chrome::gutter(self.rust.lines.len(),width.saturating_sub(2),pane==Pane::Rust&&self.ui.numbers);
        let Some(e) = self.selected_editor_mut() else {
            return;
        };
        e.row = (e.scroll + y.saturating_sub(if pane == Pane::Rust { 2 } else { 3 }))
            .min(e.lines.len() - 1);
        e.col = (e.scroll_x + x.saturating_sub(start + 1 + gutter)).min(e.line().chars().count());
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
        if !self.ui.title.is_empty() {
            let u = &mut self.ui;
            match key {
                Key::Escape | Key::CtrlC => {self.pending=None;u.title.clear()},
                Key::Ch(c) => {
                    u.query.push(c);
                    u.pick = 0
                }
                Key::Backspace => {
                    u.query.pop();
                    u.pick = 0
                }
                Key::Up | Key::Mouse(64, ..) => u.pick = u.pick.saturating_sub(1),
                Key::Down | Key::Mouse(65, ..) => {
                    u.pick = (u.pick + 1).min(u.matches().len().saturating_sub(1))
                }
                Key::Enter => {
                    let (i, arg) = if u.ask {
                        (0, u.query.clone())
                    } else {
                        let Some(&i) = u.matches().get(u.pick) else {
                            return Ok(());
                        };
                        (i, u.list[i].clone())
                    };
                    let title = std::mem::take(&mut u.title);
                    self.full = None;
                    self.execute(&title, &arg, i)?
                }
                _ => {}
            }
            return Ok(());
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
        match key {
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
    fn clipped_unicode() {
        let mut s = Screen::new(12, 2);
        paint(&mut s, 1, 1, "let π = \"αβ\"; // test", 253, true);
        s.theme("paper", 121)
    }
}
