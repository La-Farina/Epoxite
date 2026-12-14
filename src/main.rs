//! Epoxite: a small terminal-first binary inspector and editable Rust workspace.
//! Rust standard library only. Binary recovery is experimental and conservative.
mod binary;
mod lift;
mod finale_decoder;
mod finale_revisions;
mod finale_routes;
mod finale_tail;
mod to_rust;
mod decompile_aarch64_fibonacci_region;
mod decompile_aarch64_byte_update;
mod decompile_aarch64_byte_main;
mod decompile;
mod decompile_aarch64;
mod decompile_aarch64_cfg;
mod decompile_aarch64_calls;
mod program_analysis;
mod decompile_aarch64_sieve;
mod decompile_aarch64_main;
mod decompile_aarch64_ir;
mod decompile_aarch64_stack_leaf;
mod decompile_aarch64_stream;
mod decompile_aarch64_flow;
mod project_export;
mod decompile_aarch64_polish;
mod editor;
mod fsops;
mod term;
mod desk;
mod view;
mod machine;
mod linear;
mod chrome;

use binary::BinaryInfo;
use editor::Editor;
use fsops::Entry;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use term::{Key, Rect, Renderer, Screen, Terminal};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pane { Assembly, Rust, Files }
impl Pane {
    fn name(self) -> &'static str { match self { Self::Assembly => "ASM", Self::Rust => "RUST", Self::Files => "FILES" } }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prompt { CodeSearch, FileSearch, ContentSearch, NewFile, NewFolder }
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode { Normal, Write, Prompt(Prompt), ConfirmQuit, ConfirmDelete }
#[derive(Clone, Copy, PartialEq, Eq)]
enum ExplorerView { Directory, Trash, Contents }
#[derive(Clone)]
enum Clipboard { Empty, Text(String), File(PathBuf) }

struct Explorer {
    dir: PathBuf,
    view: ExplorerView,
    items: Vec<Entry>,
    selected: usize,
    scroll: usize,
    filter: String,
    content_results: Vec<Entry>,
}
impl Explorer {
    fn new(dir: PathBuf) -> Self {
        let mut e = Self { dir, view: ExplorerView::Directory, items: Vec::new(),
            selected: 0, scroll: 0, filter: String::new(), content_results: Vec::new() };
        let _ = e.refresh();
        e
    }
    fn refresh(&mut self) -> io::Result<()> {
        self.items = match self.view {
            ExplorerView::Directory => fsops::directory(&self.dir, &self.filter)?,
            ExplorerView::Trash => fsops::trash_entries()?,
            ExplorerView::Contents => self.content_results.clone(),
        };
        self.selected = self.selected.min(self.items.len().saturating_sub(1));
        if self.items.is_empty() { self.scroll = 0; }
        Ok(())
    }
    fn current(&self) -> Option<&Entry> { self.items.get(self.selected) }
    fn step(&mut self, by: isize) {
        self.selected = self.selected.saturating_add_signed(by).min(self.items.len().saturating_sub(1));
    }
    fn cd(&mut self, path: PathBuf) -> io::Result<()> {
        if !path.is_dir() { return Err(io::Error::other("not a directory")); }
        self.dir = path;
        self.view = ExplorerView::Directory;
        self.filter.clear(); self.selected = 0; self.scroll = 0;
        self.refresh()
    }
    fn toggle_trash(&mut self) -> io::Result<()> {
        if self.view == ExplorerView::Trash { self.view = ExplorerView::Directory; }
        else { self.view = ExplorerView::Trash; }
        self.selected = 0; self.scroll = 0; self.refresh()
    }
}

struct Options {
    view:Option<lift::style::View>,
    inline:Option<Vec<u8>>,
    file: Option<PathBuf>,
    raw_arch: Option<String>,
    base: u64,
    output: Option<PathBuf>,
    inspect: bool,
    app_only:bool,
    coverage: bool,
    function: Option<String>,
    lift_rust: bool,
    readable_only: bool,
    dump_rust: bool,
    dump_raw: bool,
    calls: bool,
    export: Option<PathBuf>,
    audit: bool,
    graph: bool,
    print_strings: bool,
    entry_main: bool,
    cfg_at: Option<u64>,
    cfg_dot_at: Option<u64>,
    dataflow_at: Option<u64>,
    ssa_at: Option<u64>,
    bench_at: Option<u64>,
    stack_at: Option<u64>,
    memory_ir_at: Option<u64>,
    rust_fragments_at: Option<u64>,
    array_ir_at: Option<u64>,
    symbolic_arrays_at: Option<u64>,
    provenance_at: Option<u64>,
    bounds_at: Option<u64>,
    loop_bounds_at: Option<u64>,
    path_bounds_at: Option<u64>,
    stack_map_at: Option<u64>,
}
fn usage() {
    println!("Machine code: epoxite FILE.raw | --hex '89 f8 01 f0 c3' | --bits '10001001 ...'\n  Optional --raw aarch64|x86_64|x86 and --base 0x1000. Text files use .hex or .bits.\n  Raw architecture guesses use return bytes and can be wrong.");
    println!("Epoxite 1.1a | inspect, coverage, lift, functions, symbols, strings, decompile FILE [-o DIR], open PATH, verify DIR, config, themes, doctor\nCtrl+P commands / ? help / Tab pane / Ctrl+O open / Ctrl+G jump");
    println!("Epoxite 1.1a — dependency-free terminal binary inspector / Rust editor\n\n\
Usage: epoxite [FILE] [OPTIONS]\n\n\
  FILE                 ELF executable, raw binary, PE/Mach-O or text file\n\
  --raw ARCH           Treat FILE as machine code (x86_64, aarch64, x86)\n\
  --base ADDRESS       Raw binary load address (hex 0x... or decimal)\n\
  -o, --output DIR     Recovery Cargo project directory\n\
  --function NAME      Prefer simple Rust for one symbol or 0xADDR\n\
  --app-only           Exclude recognized startup and runtime helpers\n\
  clean FILE           Concise Rust with inferred names, omitting recognized runtime\n\
  readable FILE        Annotate addresses and infer possible switch tags\n\
  faithful FILE        Checked machine translation, including partial paths\n\
  MODE FILE -o PATH    Save a fresh .rs file or a grouped Cargo project\n\
  MODE FILE --function 0xADDR  Select one root and its supported helpers\n\
  --coverage           Show per-function results and runtime roles\n\
  --readable-only      Omit register fallback, also works with --function or --coverage\n\
  --lift-rust          Force register-level Rust, including with --function\n\
  --inspect            Print detected format, architecture and function count\n\
  --dump-rust          Print checked Rust, including partial functions\n\
  --dump-raw           Print low-level recovery including CFG, no TUI\n\
  --calls              Show AArch64 call sites and known targets, no TUI\n\
  --audit              Whole-program function coverage, CFG evidence, no TUI\n\
  --graph              Emit call graph in Graphviz DOT text, no TUI\n\
  --strings            List printable ELF .rodata strings, no TUI\n\
  --entry-main         Resolve AArch64 main from startup/ELF relocation\n\
  --cfg ADDRESS        Report AArch64 blocks, loops and cycle regions\n\
  --cfg-dot ADDRESS    Export AArch64 basic-block graph as Graphviz DOT\n\
  --dataflow ADDRESS   Report conservative AArch64 register values\n\
  --ssa ADDRESS        Show live-use-filtered scalar phi candidates\n\
  --stack ADDRESS      Show verified stack-relative memory accesses\n\
  --mem-ir ADDRESS     Track known stack values and verified NEON initializers\n\
  --rust-fragments ADDRESS  Emit verified partial stack-array Rust constants\n\
  --array-ir ADDRESS   Report indexed and post-index scalar memory operations\n\
  --symbolic-arrays ADDRESS  Show symbolic base/index expressions and SSA provenance\n\
  --provenance ADDRESS   Show must-proven pointer origins and uncertainty sources\n\
  --bounds ADDRESS       Check scalar index ranges and active stack-frame containment\n\
  --to-rust BINARY [-o FILE]   Write a standalone Rust program
  --merge-rust BIN BIN...     Merge matching Test 4 binaries into standalone Rust
  --loop-bounds ADDRESS  Recover strictly guarded loop index ranges\n\
  --path-bounds ADDRESS  Trace scalar stack accesses across AArch64 paths\n\
  --stack-map ADDRESS  Map stack bytes to reader and writer instructions\n\
  --bench-analysis ADDRESS  Time in-process data-flow and SSA solves\n\
  --export DIR         Create a new, non-overwriting Cargo recovery project\n\
  -h, --help           Show this help\n\n\
Normal keys: w write, s save, q quit, 1/2/3 focus, !/@/# fullscreen,\n\
  h/j/k/l move, / search, ? help or search contents in Files, t trash, c copy,\n\
  p paste, C copy path, U undo, R redo. Explorer: n/N create, d/D delete.\n\
  Esc exits Write mode, Enter adds a newline in Write mode.\n\n\
This is an experimental partial decompiler, NOT a universal source recoverer.\n");
}
fn parse_address(s: &str) -> Result<u64, String> {
    if let Some(hex) = s.strip_prefix("0x") { u64::from_str_radix(hex, 16).map_err(|e| e.to_string()) }
    else { s.parse::<u64>().map_err(|e| e.to_string()) }
}
fn options() -> Result<Option<Options>, String> {
    let mut args = desk::args()?.into_iter();
    let mut opt = Options { view:None,inline:None, file: None, raw_arch: None, base: 0, output: None, inspect: false, app_only:false,coverage:false, function:None, lift_rust:false, readable_only:false, dump_rust: false, dump_raw: false, calls: false, export: None, audit: false, graph: false, print_strings: false, entry_main: false, cfg_at: None, cfg_dot_at: None, dataflow_at: None, ssa_at: None, bench_at: None, stack_at: None, memory_ir_at: None, rust_fragments_at: None, array_ir_at: None, symbolic_arrays_at: None, provenance_at: None, bounds_at: None, loop_bounds_at: None, path_bounds_at: None, stack_map_at: None };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--desk-done" => return Ok(None),
            "-h" | "--help" => { usage(); return Ok(None); }
            "--function" => opt.function=Some(args.next().ok_or("--function requires a name or 0x address")?),
            "--app-only" => opt.app_only=true,
            "--clean"|"--readable"|"--faithful"=>{
                if opt.view.is_some(){return Err("Choose one view".into())}
                opt.view=Some(match arg.as_str(){
                    "--clean"=>lift::style::View::Clean,"--readable"=>lift::style::View::Readable,_=>lift::style::View::Faithful
                })
            }
            "--coverage" => opt.coverage = true,
            "--readable-only" => opt.readable_only=true,
            "--lift-rust" => opt.lift_rust = true,
            "--inspect" => opt.inspect = true,
            "--dump-rust" => opt.dump_rust = true,
            "--dump-raw" => opt.dump_raw = true,
            "--calls" => opt.calls = true,
            "--audit" => opt.audit = true,
            "--graph" => opt.graph = true,
            "--strings" => opt.print_strings = true,
            "--entry-main" => opt.entry_main = true,
            "--cfg" => opt.cfg_at = Some(parse_address(&args.next().ok_or("--cfg requires an address")?)?),
            "--cfg-dot" => opt.cfg_dot_at = Some(parse_address(&args.next().ok_or("--cfg-dot requires an address")?)?),
            "--dataflow" => opt.dataflow_at = Some(parse_address(&args.next().ok_or("--dataflow requires an address")?)?),
            "--ssa" => opt.ssa_at = Some(parse_address(&args.next().ok_or("--ssa requires an address")?)?),
            "--bench-analysis" => opt.bench_at = Some(parse_address(&args.next().ok_or("--bench-analysis requires an address")?)?),
            "--stack" => opt.stack_at = Some(parse_address(&args.next().ok_or("--stack requires an address")?)?),
            "--mem-ir" => opt.memory_ir_at = Some(parse_address(&args.next().ok_or("--mem-ir requires an address")?)?),
            "--rust-fragments" => opt.rust_fragments_at = Some(parse_address(&args.next().ok_or("--rust-fragments requires an address")?)?),
            "--array-ir" => opt.array_ir_at = Some(parse_address(&args.next().ok_or("--array-ir requires an address")?)?),
            "--symbolic-arrays" => opt.symbolic_arrays_at = Some(parse_address(&args.next().ok_or("--symbolic-arrays requires an address")?)?),
            "--provenance" => opt.provenance_at = Some(parse_address(&args.next().ok_or("--provenance requires an address")?)?),
            "--bounds" => opt.bounds_at = Some(parse_address(&args.next().ok_or("--bounds requires an address")?)?),
            "--loop-bounds" => opt.loop_bounds_at = Some(parse_address(&args.next().ok_or("--loop-bounds requires an address")?)?),
            "--path-bounds" => opt.path_bounds_at = Some(parse_address(&args.next().ok_or("--path-bounds requires an address")?)?),
            "--stack-map" => opt.stack_map_at = Some(parse_address(&args.next().ok_or("--stack-map requires an address")?)?),
            "--export" => opt.export = Some(PathBuf::from(args.next().ok_or("--export requires a directory")?)),
            "--hex"|"--bits"=>{
                if opt.file.is_some(){return Err("Specify just one input".into())}
                let text=args.next().ok_or("Missing quoted bytes")?;
                let data=machine::parse(&text,arg=="--bits").map_err(|e|e.to_string())?;
                opt.file=Some(machine::virtual_path(&data).map_err(|e|e.to_string())?);
                opt.inline=Some(data)
            },
            "--raw" => opt.raw_arch = Some(args.next().ok_or("--raw requires an architecture")?),
            "--base" => opt.base = parse_address(&args.next().ok_or("--base requires address")?)?,
            "-o" | "--output" => opt.output = Some(PathBuf::from(args.next().ok_or("--output requires a path")?)),
            s if s.starts_with('-') => return Err(format!("unknown option: {s}")),
            _ => {
                if opt.file.is_some() { return Err("provide only one input file".into()); }
                opt.file = Some(PathBuf::from(arg));
            }
        }
    }
    if (opt.inspect || opt.dump_rust || opt.dump_raw || opt.calls || opt.audit || opt.graph || opt.print_strings || opt.entry_main || opt.cfg_at.is_some() || opt.cfg_dot_at.is_some() || (opt.dataflow_at.is_some() || opt.ssa_at.is_some() || opt.bench_at.is_some() || (opt.stack_at.is_some() || opt.memory_ir_at.is_some() || (opt.rust_fragments_at.is_some() || (opt.array_ir_at.is_some() || (opt.symbolic_arrays_at.is_some() || (opt.provenance_at.is_some() || (opt.bounds_at.is_some() || opt.loop_bounds_at.is_some() || opt.path_bounds_at.is_some() || opt.stack_map_at.is_some()))))))) || opt.raw_arch.is_some() || opt.export.is_some()) && opt.file.is_none() {
        return Err("this option requires an input file".into());
    }
    Ok(Some(opt))
}

fn output_dir(file: &Path, chosen: Option<&Path>) -> PathBuf {
    if let Some(chosen) = chosen { return chosen.to_path_buf(); }
    let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("binary");
    let stem = stem.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect::<String>();
    let stem = if stem.is_empty() { "binary" } else { &stem };
    file.parent().unwrap_or(Path::new(".")).join(format!("{}-epoxite-v0d", stem))
}
fn crate_name(dir: &Path) -> String {
    let s = dir.file_name().and_then(|v| v.to_str()).unwrap_or("epoxite_recovered");
    let mut name = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect::<String>();
    if name.is_empty() { name = "epoxite_recovered".into(); }
    if name.chars().next().unwrap().is_ascii_digit() { name.insert(0, '_'); }
    name
}
fn cargo_manifest(dir: &Path) -> String {
    format!("[package]\nname = \"{}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/lib.rs\"\n\n[dependencies]\n", crate_name(dir))
}

struct App {
    pending:Option<machine::Pending>,inline_bytes:bool,
    bits:bool, byte_start:usize, repaint:bool,
    ui: desk::Desk,
    focus: Pane,
    full: Option<Pane>,
    mode: Mode,
    prompt: String,
    status: String,
    running: bool,
    bin: Option<BinaryInfo>,
    func_index: usize,
    asm: Editor,
    rust: Editor,
    rust_path: PathBuf,
    workspace: PathBuf,
    generated_file: bool,
    explorer: Explorer,
    clipboard: Clipboard,
    deletion: Option<Entry>,
}
impl App {
    fn new(opt: &Options) -> io::Result<Self> {
        let cwd = env::current_dir()?;
        let input = opt.file.as_ref().map(|p| {
            if p.is_absolute() { p.clone() } else { cwd.join(p) }
        });
        let start = input.as_ref().and_then(|p| if p.is_dir() { Some(p.clone()) } else { p.parent().map(Path::to_path_buf) })
            .unwrap_or_else(|| cwd.clone());
        let workspace = opt.output.clone().unwrap_or_else(|| cwd.join("epoxite-untitled"));
        let rust_path = workspace.join("src/lib.rs");
        let mut app = Self {
            pending:None,inline_bytes:false,bits:false,byte_start:0,repaint:false,
            ui: desk::Desk::new(input.is_none()),
            focus: Pane::Rust, full: None, mode: Mode::Normal,
            prompt: String::new(), status: "Ctrl+O opens a file. Press 1, 2 or 3 to focus a pane.".into(),
            running: true, bin: None, func_index: 0,
            asm: Editor::from_text("No binary loaded. Select a binary in Files (3) and press Enter.", false),
            rust: Editor::from_text("// Epoxite Rust workspace\n", false),
            rust_path, workspace, generated_file: true,
            explorer: Explorer::new(start), clipboard: Clipboard::Empty, deletion: None,
        };
        if let Some(path) = input {
            if let Some(data)=opt.inline.as_deref(){app.load_input(&path,opt.raw_arch.as_deref(),opt.base,opt.output.as_deref(),false,Some(data))?;}
            else if path.is_file() {
                if opt.raw_arch.is_some() || is_probably_binary(&path)? {
                    app.load_binary(&path, opt.raw_arch.as_deref(), opt.base, opt.output.as_deref())?;
                } else { app.open_source(&path, None)?; }
            } else if path.is_dir() { app.open_project(&path)?; } else if !path.is_dir() { return Err(io::Error::new(io::ErrorKind::NotFound, format!("not found: {}", path.display()))); }
        }
        Ok(app)
    }

    fn load_binary(&mut self, path: &Path, raw: Option<&str>, base: u64, out: Option<&Path>) -> io::Result<()> {
        self.load_view(path,raw,base,out,false)
    }
    fn load_view(&mut self,path:&Path,raw:Option<&str>,base:u64,out:Option<&Path>,resume:bool)->io::Result<()>{
        self.load_input(path,raw,base,out,resume,None)
    }
    fn load_input(&mut self,path:&Path,raw:Option<&str>,base:u64,out:Option<&Path>,resume:bool,inline:Option<&[u8]>)->io::Result<()>{
        if self.rust.dirty {
            return Err(io::Error::other("save your Rust edits before opening another binary"));
        }
        if self.asm.dirty {
            return Err(io::Error::other("save your assembly notes before changing binaries"));
        }
        self.repaint=true;
        view::loading(path,"Reading executable",std::time::Instant::now())?;
        let b=machine::input(path,raw,base,inline)?;
        if b.raw && b.arch=="unknown"{
            self.pending=Some(machine::Pending{bin:b,output:out.map(Path::to_path_buf),inline:inline.is_some()});
            self.ui.menu("Choose raw CPU","aarch64\nx86_64\nx86");
            return Ok(())
        }
        self.finish_input(b,out,resume,inline.is_some())
    }
    fn finish_input(&mut self,b:BinaryInfo,out:Option<&Path>,resume:bool,inline:bool)->io::Result<()>{
        self.repaint=true;
        let input_path=b.path.clone();
        let path=input_path.as_path();
        let base_dir=output_dir(path,out);
        let (source,recovered)=self.analysis(&b,&base_dir,resume)?;
        let ws=if resume{base_dir}else{view::workspace(base_dir,&source)?};
        let rust_path=ws.join("src/lib.rs");
        let dirty=!rust_path.is_file();
        let text=if resume && !dirty{fs::read_to_string(&rust_path)?}else{source.clone()};
        self.inline_bytes=inline;
        self.bits=true;
        self.full=None;
        self.ui.original=source;
        self.bin = Some(b);
        self.func_index = 0;
        self.workspace = ws;
        self.rust_path = rust_path;
        self.generated_file = true;
        self.rust = Editor::from_text(&text, dirty);
        self.restore_session();
        self.align_start(resume);
        let _=self.explorer.cd(path.parent().unwrap_or(Path::new(".")).to_path_buf());
        self.reload_asm()?;
        self.focus = Pane::Rust;
        self.status = format!("Generated functions (including partial)  {}{}",recovered,if self.bin.as_ref().is_some_and(|b|b.truncated){" • truncated input"}else{""});
        Ok(())
    }
    fn reload_asm(&mut self) -> io::Result<()> {
        let Some(bin) = self.bin.as_ref() else { return Ok(()); };
        let selected = bin.funcs.get(self.func_index);
        if self.bits {let offset=selected.map_or(0,|f|f.offset);self.bytes_at(offset);return Ok(())}
        let asm_path = selected.map(|f| self.workspace.join("assembly").join(format!("{:x}.asm", f.address)));
        let contents = if let Some(p) = asm_path.filter(|p| p.exists()) {
            fs::read_to_string(p)?
        } else if let Some(f) = selected {
            if self.inline_bytes {bin.hex_for(f)}else{bin.disassembly(f)}.join("\n")
        } else {
            let generic = binary::Function { name: "file start".into(), address: 0, offset: 0, size: bin.data.len().min(1024) };
            bin.hex_for(&generic).join("\n")
        };
        self.asm = Editor::from_text(&contents, false);
        Ok(())
    }
    fn switch_function(&mut self, delta: isize) {
        let Some(bin) = self.bin.as_ref() else { return; };
        if self.asm.dirty {
            self.status = "Save assembly edits before switching functions (s).".into();
            return;
        }
        if bin.funcs.is_empty() { return; }
        self.func_index = self.func_index.saturating_add_signed(delta).min(bin.funcs.len() - 1);
        match self.reload_asm() {
            Ok(()) => {
                if let Some(f) = self.bin.as_ref().and_then(|b| b.funcs.get(self.func_index)) {
                    self.status = format!("{} @ 0x{:x}", f.name, f.address);
                    self.locate();
                }
            }
            Err(e) => self.status = format!("Assembly error: {e}"),
        }
    }
    fn open_source(&mut self, path: &Path, line: Option<usize>) -> io::Result<()> {
        if self.rust.dirty {
            return Err(io::Error::other("save current Rust edits before opening another file (s)"));
        }
        let size = fs::metadata(path)?.len();
        if size > 8 * 1024 * 1024 { return Err(io::Error::other("editor limit is 8 MiB per text file")); }
        let content = fs::read_to_string(path)?;
        self.remember_tab();
        self.ui.tabs.retain(|p|p!=path);
        self.ui.fold=None;
        self.ui.back.clear(); self.ui.forward.clear();
        self.ui.positions.insert(self.rust_path.clone(),(self.rust.row,self.rust.col,std::mem::take(&mut self.ui.marks)));
        self.rust = Editor::from_text(&content, false);
        let (r,c,marks)=self.ui.positions.remove(path).unwrap_or_default();
        self.ui.marks=marks;
        self.rust.row = line.unwrap_or(r).min(self.rust.lines.len()-1);
        self.rust.col=if line.is_some(){0}else{c.min(self.rust.line().chars().count())};
        self.rust_path = path.to_path_buf();
        self.generated_file = self.bin.is_some() && self.rust_path==self.workspace.join("src/lib.rs");
        self.recent(path);
        self.focus = Pane::Rust;
        self.status = format!("Editing {}", path.display());
        Ok(())
    }
    fn open_entry(&mut self, write: bool) {
        if self.explorer.view == ExplorerView::Trash {
            self.status = "Trash: p restores, D permanently deletes, t closes trash.".into(); return;
        }
        let Some(item) = self.explorer.current().cloned() else { return; };
        if item.is_dir {
            if let Err(e) = self.explorer.cd(item.path) { self.status = e.to_string(); }
            return;
        }
        let attempt = (|| -> io::Result<()> {
            if item.line.is_none() && is_probably_binary(&item.path)? {
                let selected = item.path.clone();
                self.load_binary(&selected, None, 0, None)?;
            } else { self.open_source(&item.path, item.line)?; }
            Ok(())
        })();
        match attempt {
            Ok(()) => { if write && self.focus==Pane::Rust { self.mode = Mode::Write; } }
            Err(e) => self.status = format!("Open failed: {e}"),
        }
    }
    fn save(&mut self) -> io::Result<()> {
        if self.rust.dirty || !self.rust_path.exists() {
            if let Some(parent) = self.rust_path.parent() { fs::create_dir_all(parent)?; }
            fs::write(&self.rust_path, self.rust.text())?;
            self.rust.dirty = false;
            self.rust.break_group();
            if self.generated_file {
                let manifest = self.workspace.join("Cargo.toml");
                if !manifest.exists() { fs::write(manifest, cargo_manifest(&self.workspace))?; }
                if self.ui.original.starts_with(linear::MARKER) {
                    let runner=self.workspace.join("src/main.rs");
                    if !runner.exists(){fs::File::create_new(runner)?.write_all(b"include!(\"lib.rs\");\n")?}
                }
            }
        }
        if self.asm.dirty {
            let Some(bin) = self.bin.as_ref() else { return Err(io::Error::other("no binary for assembly notes")); };
            let Some(f) = bin.funcs.get(self.func_index) else { return Err(io::Error::other("no function selected")); };
            let path = self.workspace.join("assembly").join(format!("{:x}.asm", f.address));
            if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
            fs::write(path, self.asm.text())?;
            self.asm.dirty = false;
            self.asm.break_group();
        }
        self.session()?;
        self.status = format!("Saved {}", self.rust_path.display());
        let _ = self.explorer.refresh();
        Ok(())
    }
    fn selected_editor_mut(&mut self) -> Option<&mut Editor> {
        match self.focus { Pane::Assembly => Some(&mut self.asm), Pane::Rust => Some(&mut self.rust), Pane::Files => None }
    }
    fn move_focus(&mut self, key: Key) {
        match self.focus {
            Pane::Files => {
                match key {
                    Key::Ch('j') | Key::Down => self.explorer.step(1),
                    Key::Ch('k') | Key::Up => self.explorer.step(-1),
                    Key::Ch('h') | Key::Left | Key::Backspace => {
                        if self.explorer.view == ExplorerView::Directory {
                            if let Some(parent) = self.explorer.dir.parent().map(Path::to_path_buf) {
                                if let Err(e) = self.explorer.cd(parent) { self.status = e.to_string(); }
                            }
                        } else { self.explorer.view = ExplorerView::Directory; let _ = self.explorer.refresh(); }
                    }
                    Key::Ch('l') | Key::Right | Key::Enter => self.open_entry(false),
                    Key::PageDown => self.explorer.step(18),
                    Key::PageUp => self.explorer.step(-18),
                    Key::Home => self.explorer.selected = 0,
                    Key::End => self.explorer.selected = self.explorer.items.len().saturating_sub(1),
                    _ => {}
                }
            }
            Pane::Assembly => match key {
                Key::Ch('h') | Key::Left => self.switch_function(-1),
                Key::Ch('l') | Key::Right => self.switch_function(1),
                Key::Ch('j') | Key::Down if self.bits => self.step_bytes(1),
                Key::Ch('k') | Key::Up if self.bits => self.step_bytes(-1),
                Key::PageDown if self.bits => self.step_bytes(15),
                Key::PageUp if self.bits => self.step_bytes(-15),
                Key::Home if self.bits => self.bytes_at(0),
                Key::End if self.bits => self.bytes_at(usize::MAX),
                Key::Ch('j') | Key::Down => self.asm.move_down(),
                Key::Ch('k') | Key::Up => self.asm.move_up(),
                Key::PageDown => self.asm.page(1, 15),
                Key::PageUp => self.asm.page(-1, 15),
                Key::Home => self.asm.home(), Key::End => self.asm.end(),
                Key::Enter => {
                    if self.locate(){self.focus=Pane::Rust;}
                }
                _ => {}
            },
            Pane::Rust => match key {
                Key::Ch('h') | Key::Left => self.rust.move_left(),
                Key::Ch('j') | Key::Down => self.rust.move_down(),
                Key::Ch('k') | Key::Up => self.rust.move_up(),
                Key::Ch('l') | Key::Right => self.rust.move_right(),
                Key::PageDown => self.rust.page(1, 15),
                Key::PageUp => self.rust.page(-1, 15),
                Key::Home => self.rust.home(), Key::End => self.rust.end(),
                _ => {}
            },
        }
    }
    fn copy(&mut self, path_only: bool) {
        match self.focus {
            Pane::Files => {
                if let Some(item) = self.explorer.current() {
                    if path_only {
                        let content = item.path.display().to_string();
                        self.clipboard = Clipboard::Text(content.clone());
                        osc52(&content);
                        self.status = format!("Copied path: {content}");
                    } else {
                        self.clipboard = Clipboard::File(item.path.clone());
                        self.status = format!("Copied {}", item.name);
                    }
                }
            }
            Pane::Assembly | Pane::Rust => {
                let line = if self.focus == Pane::Rust { self.rust.line() } else { self.asm.line() };
                self.clipboard = Clipboard::Text(line.clone());
                osc52(&line);
                self.status = "Copied current line (internal buffer + OSC 52 clipboard request).".into();
            }
        }
    }
    fn paste(&mut self) {
        match self.clipboard.clone() {
            Clipboard::Empty => self.status = "Copy something first with c (or C for a path).".into(),
            Clipboard::Text(text) => {
                if let Some(editor) = self.selected_editor_mut() {
                    editor.insert_str(&text);
                    self.status = "Pasted text into focused editor.".into();
                } else {
                    self.status = "Text can be pasted in the Rust or Assembly panel.".into();
                }
            }
            Clipboard::File(path) => {
                if self.focus != Pane::Files || self.explorer.view != ExplorerView::Directory {
                    self.status = "Focus Files (3) to paste the copied file or folder.".into(); return;
                }
                match fsops::paste_file(&path, &self.explorer.dir) {
                    Ok(dest) => { self.status = format!("Pasted {}", dest.display()); let _ = self.explorer.refresh(); }
                    Err(e) => self.status = format!("Paste failed: {e}"),
                }
            }
        }
    }
    fn move_to_trash(&mut self) {
        if self.focus != Pane::Files { return; }
        if self.explorer.view == ExplorerView::Trash {
            self.status = "Already in trash; p restores or D deletes permanently.".into(); return;
        }
        let Some(item) = self.explorer.current().cloned() else { return; };
        if item.name == ".." { return; }
        if item.path == self.rust_path && self.rust.dirty {
            self.status = "Save your edits before trashing this open file.".into(); return;
        }
        match fsops::send_to_trash(&item.path) {
            Ok(()) => { self.status = format!("Moved {} to Epoxite trash (t to browse).", item.name); let _ = self.explorer.refresh(); }
            Err(e) => self.status = format!("Trash failed: {e}"),
        }
    }
    fn new_item(&mut self, folder: bool, input: &str) {
        if self.explorer.view != ExplorerView::Directory { self.status = "Return to normal file explorer first (t).".into(); return; }
        if input.is_empty() || input == "." || input == ".." || input.contains('/') || input.contains('\\') || input.contains('\0') {
            self.status = "Use a single safe filename without slashes.".into(); return;
        }
        let path = self.explorer.dir.join(input);
        let result = if folder { fs::create_dir(&path) } else { fs::OpenOptions::new().write(true).create_new(true).open(&path).map(|_| ()) };
        match result {
            Ok(()) => {
                self.status = format!("Created {}", path.display());
                let _ = self.explorer.refresh();
                if let Some(idx) = self.explorer.items.iter().position(|v| v.path == path) { self.explorer.selected = idx; }
            }
            Err(e) => self.status = format!("Create failed: {e}"),
        }
    }
    fn do_prompt(&mut self, prompt: Prompt, entered: &str) {
        match prompt {
            Prompt::CodeSearch => {
                let found = self.selected_editor_mut().map(|e| e.find(entered)).unwrap_or(false);
                self.status = if found { format!("Found: {entered}") } else { format!("Not found: {entered}") };
            }
            Prompt::FileSearch => {
                self.explorer.filter = entered.to_string();
                self.explorer.view = ExplorerView::Directory;
                self.explorer.selected = 0; self.explorer.scroll = 0;
                if let Err(e) = self.explorer.refresh() { self.status = e.to_string(); }
                else { self.status = format!("File search: {} result(s)", self.explorer.items.len().saturating_sub(1)); }
            }
            Prompt::ContentSearch => {
                self.explorer.content_results = fsops::search_code(&self.explorer.dir, entered);
                self.explorer.view = ExplorerView::Contents;
                self.explorer.selected = 0; self.explorer.scroll = 0;
                let _ = self.explorer.refresh();
                self.status = format!("Code search: {} match(es). Enter opens file at line; Esc returns.", self.explorer.items.len());
            }
            Prompt::NewFile => self.new_item(false, entered),
            Prompt::NewFolder => self.new_item(true, entered),
        }
    }
    fn handle(&mut self, key: Key) {
        match self.mode {
            Mode::ConfirmQuit => {
                match key {
                    Key::Ch('s') => match self.save() {
                        Ok(()) => self.running = false,
                        Err(e) => { self.mode = Mode::Normal; self.status = format!("Save failed; not quitting: {e}"); }
                    },
                    Key::Ch('d') | Key::Ch('q') => self.running = false,
                    Key::Escape => { self.mode = Mode::Normal; self.status = "Quit cancelled".into(); }
                    _ => {}
                }
                return;
            }
            Mode::ConfirmDelete => {
                match key {
                    Key::Ch('y') | Key::Ch('Y') => {
                        if let Some(item) = self.deletion.take() {
                            let in_trash = self.explorer.view == ExplorerView::Trash;
                            match fsops::delete_permanently(&item, in_trash) {
                                Ok(()) => { self.status = format!("Permanently deleted {}", item.name); let _ = self.explorer.refresh(); }
                                Err(e) => self.status = format!("Delete failed: {e}"),
                            }
                        }
                        self.mode = Mode::Normal;
                    }
                    Key::Ch('n') | Key::Escape => { self.deletion = None; self.mode = Mode::Normal; self.status = "Deletion cancelled".into(); }
                    _ => {}
                }
                return;
            }
            Mode::Prompt(p) => {
                match key {
                    Key::Escape => { self.mode = Mode::Normal; self.prompt.clear(); }
                    Key::Backspace => { self.prompt.pop(); }
                    Key::Enter => {
                        let v = std::mem::take(&mut self.prompt);
                        self.mode = Mode::Normal;
                        self.do_prompt(p, &v);
                    }
                    Key::Ch(c) if c != '\t' && !c.is_control() => self.prompt.push(c),
                    _ => {}
                }
                return;
            }
            Mode::Write => {
                if key == Key::Escape {
                    if let Some(e) = self.selected_editor_mut() { e.break_group(); }
                    self.mode = Mode::Normal;
                    self.status = "Normal mode".into(); return;
                }
                let spaces=" ".repeat(self.ui.tab);
                let auto=self.ui.indent;
                if let Some(e) = self.selected_editor_mut() {
                    match key {
                        Key::Ch('\t') => e.insert_str(&spaces),
                        Key::Ch(c) => e.insert(c),
                        Key::Enter if auto => {
                            let prefix:String=e.line().chars().take(e.col).collect();
                            let mut indent:String=prefix.chars().take_while(|c|c.is_whitespace()).collect();
                            if prefix.trim_end().ends_with('{'){indent.push_str(&spaces)}
                            e.newline(); e.insert_str(&indent);
                        }
                        Key::Enter => e.newline(),
                        Key::Backspace => e.backspace(),
                        Key::Delete => e.delete(),
                        Key::Left => e.move_left(), Key::Right => e.move_right(),
                        Key::Up => e.move_up(), Key::Down => e.move_down(),
                        Key::Home => e.home(), Key::End => e.end(),
                        Key::PageDown => e.page(1, 15), Key::PageUp => e.page(-1, 15),
                        _ => {}
                    }
                }
                return;
            }
            Mode::Normal => {}
        }
        match key {
            Key::Ch('1') => self.focus = Pane::Assembly,
            Key::Ch('2') => self.focus = Pane::Rust,
            Key::Ch('3') => self.focus = Pane::Files,
            Key::Ch('!') => self.toggle_full(Pane::Assembly),
            Key::Ch('@') => self.toggle_full(Pane::Rust),
            Key::Ch('#') => self.toggle_full(Pane::Files),
            Key::Ch('w') => {
                if self.focus == Pane::Files { self.open_entry(true); }
                else { self.mode = Mode::Write; self.status = "Write mode: type to edit; Esc exits.".into(); }
            }
            Key::Ch('s') => if let Err(e) = self.save() { self.status = format!("Save failed: {e}"); },
            Key::Ch('q') | Key::CtrlC => self.mode = Mode::ConfirmQuit,
            Key::Ch('/') => {
                self.prompt.clear();
                self.mode = Mode::Prompt(if self.focus == Pane::Files { Prompt::FileSearch } else { Prompt::CodeSearch });
            }
            Key::Ch('?') if self.focus == Pane::Files => { self.prompt.clear(); self.mode = Mode::Prompt(Prompt::ContentSearch); }
            Key::Ch('t') => {
                match self.explorer.toggle_trash() {
                    Ok(()) => { self.focus = Pane::Files; self.status = if self.explorer.view == ExplorerView::Trash {
                        "Trash: p restore, D delete permanently, t close".into()
                    } else { "File explorer".into() }; }
                    Err(e) => self.status = format!("Trash error: {e}"),
                }
            }
            Key::Ch('c') => self.copy(false),
            Key::Ch('C') => self.copy(true),
            Key::Ch('p') => {
                if self.focus == Pane::Files && self.explorer.view == ExplorerView::Trash {
                    if let Some(item) = self.explorer.current().cloned() {
                        match fsops::restore_from_trash(&item) {
                            Ok(()) => { self.status = format!("Restored {}", item.name); let _ = self.explorer.refresh(); }
                            Err(e) => self.status = format!("Restore failed: {e}"),
                        }
                    }
                } else { self.paste(); }
            }
            Key::Ch('U') => {
                if let Some(e) = self.selected_editor_mut() {
                    if !e.undo() { self.status = "Nothing to undo.".into(); }
                }
            }
            Key::Ch('R') => {
                if let Some(e) = self.selected_editor_mut() {
                    if !e.redo() { self.status = "Nothing to redo.".into(); }
                }
            }
            Key::Ch('n') if self.focus == Pane::Files => {
                self.prompt.clear(); self.mode = Mode::Prompt(Prompt::NewFile);
            }
            Key::Ch('N') if self.focus == Pane::Files => {
                self.prompt.clear(); self.mode = Mode::Prompt(Prompt::NewFolder);
            }
            Key::Ch('d') if self.focus == Pane::Files => self.move_to_trash(),
            Key::Ch('D') if self.focus == Pane::Files => {
                if let Some(e) = self.explorer.current().cloned() {
                    if e.name != ".." { self.deletion = Some(e); self.mode = Mode::ConfirmDelete; }
                }
            }
            Key::Escape => {
                if self.full.is_some() { self.full = None; }
                else if self.explorer.view == ExplorerView::Contents && self.focus == Pane::Files {
                    self.explorer.view = ExplorerView::Directory;
                    let _ = self.explorer.refresh();
                }
                else { self.status = "Normal mode".into(); }
            }
            other => self.move_focus(other),
        }
    }
    fn toggle_full(&mut self, pane: Pane) {
        if self.full == Some(pane) { self.full = None; }
        else { self.full = Some(pane); self.focus = pane; }
    }
    fn draw(&mut self, renderer: &mut Renderer) -> io::Result<()> {
        let (width, height) = term::dimensions();
        let mut screen = Screen::new(width, height);
        if self.ui.title.is_empty(){
            self.banner(&mut screen);
            let top = 1;
            let pane_h = height.saturating_sub(4);
            if (52..82).contains(&width)&&self.bin.is_some()&&self.full.is_none()&&self.focus!=Pane::Files{
                self.draw_pane(&mut screen,Pane::Assembly,Rect{x:0,y:top,w:25,h:pane_h});
                self.draw_pane(&mut screen,Pane::Rust,Rect{x:25,y:top,w:width-25,h:pane_h});
            } else if width < 82 || self.full.is_some() {
                let pane = self.full.unwrap_or(self.focus);
                let rect = Rect { x: 0, y: top, w: width, h: pane_h };
                self.draw_pane(&mut screen, pane, rect);
            } else {
                let left = (width * self.ui.left / 100).max(24);
                let right = (width * self.ui.right / 100).max(19);
                let mid = width.saturating_sub(left + right);
                let gap=usize::from(width>=90&&left>=25);
                self.draw_pane(&mut screen, Pane::Assembly, Rect { x: 0, y: top, w: left-gap, h: pane_h });
                self.draw_pane(&mut screen, Pane::Rust, Rect { x: left, y: top, w: mid, h: pane_h });
                self.draw_pane(&mut screen, Pane::Files, Rect { x: left + mid+gap, y: top, w: right-gap, h: pane_h });
            }
            let mode = match self.mode {
                Mode::Normal => "NORMAL", Mode::Write => "WRITE", Mode::Prompt(_) => "PROMPT",
                Mode::ConfirmQuit | Mode::ConfirmDelete => "CONFIRM",
            };
            self.footer(&mut screen,mode);
            match self.mode {
                Mode::Prompt(p) => {
                    let label = match p {
                        Prompt::CodeSearch => "Search code / ", Prompt::FileSearch => "Find filename / ",
                        Prompt::ContentSearch => "Search code in files ? ",
                        Prompt::NewFile => "New file: ", Prompt::NewFolder => "New folder: ",
                    };
                    screen.put(1, height - 1, &format!("{}{}█", label, self.prompt), 121, None, width.saturating_sub(2));
                }
                Mode::ConfirmQuit => screen.put(1, height - 1,
                    "Quit Epoxite? [s] Save & Quit  [d/q] Quit Without Saving  [Esc] Cancel", 221, None, width.saturating_sub(2)),
                Mode::ConfirmDelete => {
                    let file = self.deletion.as_ref().map(|e| e.path.display().to_string()).unwrap_or_default();
                    screen.put(1, height - 1, &format!("PERMANENT DELETE {} ? [y] Yes [n/Esc] No", file), 203, None, width.saturating_sub(2));
                }
                Mode::Write | Mode::Normal => {}
            }
        }else{
            self.overlay(&mut screen,width,height);
        }
        screen.theme(&self.ui.theme,self.ui.accent);
        renderer.draw(screen)
    }
    fn draw_pane(&mut self, screen: &mut Screen, pane: Pane, rect: Rect) {
        let focused = self.focus == pane;
        match pane {
            Pane::Assembly => {
                let current = self.bin.as_ref().and_then(|b| b.funcs.get(self.func_index));
                let heading = if self.bits {"1  BINARY".to_string()} else if let Some(b) = self.bin.as_ref() {
                    format!("1  ASM  {} / {}", self.func_index + 1, b.funcs.len().max(1))
                } else { "1  ASSEMBLY".into() };
                screen.frame(rect, &heading, focused);
                if let Some(f) = current {
                    let caption = if self.bits {format!("{}  ·  0x{:x}",f.name,f.address)}else{format!("{}  ·  0x{:x}",f.name,f.address)};
                    screen.put(rect.x + 2, rect.y + 1, &caption, 180, None, rect.w.saturating_sub(4));
                }
                let area = Rect { x: rect.x + 1, y: rect.y + 2, w: rect.w.saturating_sub(2), h: rect.h.saturating_sub(3) };
                draw_editor(screen, &mut self.asm, area, focused, self.mode == Mode::Write, false, self.bits,None);
            }
            Pane::Rust => {
                let heading = self.rust_path.file_name().and_then(|v| v.to_str()).unwrap_or("lib.rs");
                screen.frame(rect, &format!("2  RUST   {}{}", heading, if self.rust.dirty {" *"} else {""}), focused);
                let area = Rect { x: rect.x + 1, y: rect.y + 1, w: rect.w.saturating_sub(2), h: rect.h.saturating_sub(2) };
                draw_editor(screen, &mut self.rust, area, focused, self.mode == Mode::Write, true,self.ui.numbers,self.ui.fold);
            }
            Pane::Files => {
                let name = match self.explorer.view { ExplorerView::Directory => "3  FILES", ExplorerView::Trash => "3  TRASH", ExplorerView::Contents => "3  RESULTS" };
                screen.frame(rect, name, focused);
                let bg = None;
                let label = if self.explorer.view == ExplorerView::Trash { "[Epoxite trash]".into() }
                    else { chrome::tail(&self.explorer.dir.display().to_string(),rect.w.saturating_sub(4)) };
                screen.put(rect.x + 2, rect.y + 1, &label, 109, bg, rect.w.saturating_sub(4));
                let usable = rect.h.saturating_sub(3);
                if self.explorer.selected < self.explorer.scroll { self.explorer.scroll = self.explorer.selected; }
                if usable > 0 && self.explorer.selected >= self.explorer.scroll + usable {
                    self.explorer.scroll = self.explorer.selected + 1 - usable;
                }
                for i in 0..usable {
                    let idx = self.explorer.scroll + i;
                    let Some(entry) = self.explorer.items.get(idx) else { break; };
                    let highlight = focused && self.explorer.selected == idx;
                    let icon=if highlight{"›"}else if entry.is_dir{"▸"}else{" "};
                    let fg=if highlight{231}else if entry.is_dir{111}else{250};
                    let suffix=if entry.is_dir{"/"}else{""};
                    screen.put(rect.x+1,rect.y+2+i,&format!("{icon} {}{suffix}",entry.name),fg,None,rect.w.saturating_sub(2));
                }
            }
        }
    }
}

fn draw_editor(screen: &mut Screen, e: &mut Editor, rect: Rect, focused: bool, write: bool, rust: bool,numbers:bool,fold:Option<(usize,usize)>) {
    if rect.w < 3 || rect.h == 0 { return; }
    let gutter=chrome::gutter(e.lines.len(),rect.w,rust && numbers);
    let text_w = rect.w.saturating_sub(gutter + usize::from(rust||!numbers));
    e.ensure_visible(rect.h, text_w);
    let bg = None;
    for i in 0..rect.h {
        let mut index = e.scroll + i;
        if let Some((a,b))=fold {if e.scroll<=a && index>a{index+=b-a}}
        let Some(line) = e.lines.get(index) else { continue; };
        if gutter > 0 {
            let n=gutter-2;
            screen.put(rect.x,rect.y+i,&format!("{:>n$}",index+1),if index==e.row{231}else{247},bg,n);
            screen.put(rect.x+n,rect.y+i,if index==e.row{"┃"}else{"│"},231,None,1);
        }
        let mut visible = line.chars().skip(e.scroll_x).take(text_w).collect::<String>();
        if let Some((a,b))=fold {if index==a{visible=format!("… {} lines  {}",b-a,visible).chars().take(text_w).collect()}}
        let fg = if line.trim_start().starts_with("//") { 108 }
            else if rust && (line.contains("pub fn ") || line.trim_start().starts_with("fn ")) { 121 }
            else if rust && (line.contains("if ") || line.contains("else") || line.contains("return ")) { 180 }
            else if rust { 253 } else if line.contains("ret") { 181 } else { 250 };
        if !rust && numbers && e.scroll_x==0 && line.is_ascii() && line.len()==22{
            for (start,end,color) in [(0,10,247),(10,18,253),(18,22,180)]{
                if text_w>start{screen.put(rect.x+start,rect.y+i,&line[start..end],if index==e.row{231}else{color},None,(text_w-start).min(end-start))}
            }
        }else{desk::paint(screen,rect.x+gutter,rect.y+i,&visible,fg,rust);}
    }
    if focused && e.row >= e.scroll && e.row < e.scroll + rect.h {
        let x = e.col.saturating_sub(e.scroll_x);
        if x < text_w {
            let skip=fold.filter(|(a,b)|e.scroll<=*a&&e.row>*b).map_or(0,|(a,b)|b-a);
            screen.highlight(rect.x + gutter + x, rect.y + e.row - e.scroll-skip,
                232, if write { 221 } else { 231 });
        }
    }
}

fn is_probably_binary(path: &Path) -> io::Result<bool> {
    use std::io::Read;
    if matches!(machine::extension(path).as_str(),"raw"|"hex"|"bits"|"bin"|"code"){return Ok(true)}
    let mut f = fs::File::open(path)?;
    let mut buf = [0u8; 1024];
    let n = f.read(&mut buf)?;
    if buf[..n].starts_with(b"\x7fELF") || buf[..n].starts_with(b"MZ") { return Ok(true); }
    if n >= 4 {
        let b = &buf[..4];
        if b == &[0xcf,0xfa,0xed,0xfe] || b == &[0xfe,0xed,0xfa,0xcf] { return Ok(true); }
    }
    if buf[..n].contains(&0) || std::str::from_utf8(&buf[..n]).is_err() { return Ok(true); }
    if matches!(path.extension().and_then(|s| s.to_str()).unwrap_or(""), "bin" | "o" | "so" | "exe" | "dll" | "dylib") { return Ok(true); }
    Ok(false)
}

// Terminal clipboard is best-effort: OSC 52 works in many terminals; an
// internal clipboard is always maintained even when the terminal blocks OSC 52.
fn osc52(text: &str) {
    if text.len() > 4000 { return; }
    const BASE64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = text.as_bytes();
    let mut coded = String::new();
    for chunk in bytes.chunks(3) {
        let a = chunk[0]; let b = *chunk.get(1).unwrap_or(&0); let c = *chunk.get(2).unwrap_or(&0);
        coded.push(BASE64[(a >> 2) as usize] as char);
        coded.push(BASE64[(((a & 3) << 4) | (b >> 4)) as usize] as char);
        coded.push(if chunk.len() > 1 { BASE64[(((b & 15) << 2) | (c >> 6)) as usize] as char } else { '=' });
        coded.push(if chunk.len() > 2 { BASE64[(c & 63) as usize] as char } else { '=' });
    }
    print!("\x1b]52;c;{}\x07", coded);
    let _ = io::stdout().flush();
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let Some(opt) = options().map_err(|e| format!("{e}\nRun epoxite --help"))? else { return Ok(()); };
    if let Some(view)=opt.view {
        use lift::style::{self,View};
        if opt.coverage || opt.lift_rust || opt.readable_only || opt.dump_rust || opt.dump_raw || opt.export.is_some() || opt.inspect || opt.audit || opt.calls || opt.graph || opt.print_strings || opt.entry_main || opt.cfg_at.is_some(){
            return Err("Choose a single output view".into())
        }
        let path=opt.file.as_deref().ok_or("Missing input file for this view")?;
        let mut bin=machine::input(path,opt.raw_arch.as_deref(),opt.base,opt.inline.as_deref())?;
        if bin.raw && bin.arch=="unknown"{return Err(machine::HINT.into())}
        if opt.app_only || view==View::Clean {lift::filter_runtime(&mut bin)}
        let machine=view==View::Faithful;
        let mut report=String::new();
        let code=if let Some(key)=&opt.function{
            let code=lift::select_mode(&bin,key,machine,!machine)?;
            if opt.output.as_ref().is_some_and(|p|p.extension().is_none_or(|x|x!="rs")){report=lift::recover_mode(&bin,machine,!machine)?.report}
            code
        }else{
            let result=lift::recover_mode(&bin,machine,!machine)?;
            if result.count==0{return Err("No translation in this view. Try epoxite coverage FILE.".into())}
            report=result.report;
            result.source
        };
        let rendered=style::render(&bin,code,view)?;
        if let Some(dest)=opt.output{style::save(&bin,&dest,&rendered,&report)?;println!("Saved {}",dest.display())}
        else{print!("{}",rendered.code)}
        return Ok(())
    }
    if opt.app_only && opt.export.is_none() && !opt.coverage && !opt.readable_only && !opt.lift_rust && !opt.dump_rust && opt.function.is_none(){return Err("Use --app-only with clean, decompile or coverage".into())}
    if opt.coverage || opt.lift_rust || opt.function.is_some() || opt.readable_only {
        if opt.readable_only && opt.lift_rust{return Err("Choose --readable-only or --lift-rust".into())}
        if opt.export.is_some() || opt.output.is_some() || (opt.dump_rust && !opt.readable_only && opt.function.is_none()) || opt.dump_raw || opt.inspect {
            return Err("Use --coverage or --lift-rust separately from other output modes".into())
        }
        let path=opt.file.as_deref().ok_or("missing input file")?;
        let mut bin=machine::input(path,opt.raw_arch.as_deref(),opt.base,opt.inline.as_deref())?;
        if opt.app_only {lift::filter_runtime(&mut bin)}
        if bin.raw && bin.arch=="unknown"{return Err(machine::HINT.into())}
        if let Some(key)=&opt.function {
            if opt.coverage{return Err("Use --coverage separately from --function".into())}
            print!("{}",lift::select_mode(&bin,key,opt.lift_rust,opt.readable_only)?);
            return Ok(())
        }
        let result=lift::recover_mode(&bin,opt.lift_rust,opt.readable_only)?;
        if opt.coverage {print!("{}",result.report)}
        else if result.count==0 && opt.readable_only {return Err("No readable translation. Try --coverage or omit --readable-only.".into())}
        else if result.count==0 {return Err("No register translations. See --lift-rust --coverage".into())}
        else {print!("{}",result.source)}
        return Ok(())
    }
    if let Some(ref directory) = opt.export {
        if opt.output.is_some() || opt.inspect || opt.dump_rust || opt.dump_raw || opt.calls || opt.audit || opt.graph || opt.print_strings || opt.entry_main || opt.cfg_at.is_some() || opt.cfg_dot_at.is_some() || (opt.dataflow_at.is_some() || opt.ssa_at.is_some() || opt.bench_at.is_some() || (opt.stack_at.is_some() || opt.memory_ir_at.is_some() || (opt.rust_fragments_at.is_some() || (opt.array_ir_at.is_some() || (opt.symbolic_arrays_at.is_some() || (opt.provenance_at.is_some() || (opt.bounds_at.is_some() || opt.loop_bounds_at.is_some() || opt.path_bounds_at.is_some() || opt.stack_map_at.is_some()))))))) {
            return Err("--export cannot be combined with other output options".into());
        }
        let path = opt.file.as_deref().ok_or("--export requires a binary")?;
        let mut bin=machine::input(path,opt.raw_arch.as_deref(),opt.base,opt.inline.as_deref())?;
        if opt.app_only {lift::filter_runtime(&mut bin)}
        if bin.raw && bin.arch=="unknown" && (opt.export.is_some()||opt.dump_rust||opt.dump_raw){return Err(machine::HINT.into())}
        if bin.format=="Raw (guessed)"&&!opt.inspect{eprintln!("Epoxite guessed {} from return bytes. Override with --raw ARCH.",bin.arch)}
        let count = project_export::export(&bin, directory)?;
        println!("Exported {count} functions (including partial) into {}", directory.display());
        println!("See analysis/coverage.tsv for per-function diagnostics.");
        return Ok(());
    }
    if opt.inspect || opt.dump_rust || opt.dump_raw || opt.calls || opt.audit || opt.graph || opt.print_strings || opt.entry_main || opt.cfg_at.is_some() || opt.cfg_dot_at.is_some() || (opt.dataflow_at.is_some() || opt.ssa_at.is_some() || opt.bench_at.is_some() || (opt.stack_at.is_some() || opt.memory_ir_at.is_some() || (opt.rust_fragments_at.is_some() || (opt.array_ir_at.is_some() || (opt.symbolic_arrays_at.is_some() || (opt.provenance_at.is_some() || (opt.bounds_at.is_some() || opt.loop_bounds_at.is_some() || opt.path_bounds_at.is_some() || opt.stack_map_at.is_some()))))))) {
        let path = opt.file.as_deref().ok_or("missing file")?;
        let mut bin=machine::input(path,opt.raw_arch.as_deref(),opt.base,opt.inline.as_deref())?;
        if opt.app_only {lift::filter_runtime(&mut bin)}
        if bin.raw && bin.arch=="unknown" && (opt.export.is_some()||opt.dump_rust||opt.dump_raw){return Err(machine::HINT.into())}
        if bin.format=="Raw (guessed)"&&!opt.inspect{eprintln!("Epoxite guessed {} from return bytes. Override with --raw ARCH.",bin.arch)}
        let mut clean_dump = None;
        let mut raw_dump = None;
        if opt.inspect {
            let output=lift::recover(&bin,false)?;
            let (source,clean_count)=(output.source,output.count);
            if opt.dump_rust { clean_dump = Some(source); } else { drop(source); }
            let (source, raw_count) = bin.generated_source_raw();
            if opt.dump_raw { raw_dump = Some(source); } else { drop(source); }
            println!("file: {}\nformat: {}\narchitecture: {}\nentry: 0x{:x}\nfunctions / ranges: {}\nRust generated (including partial): {}\nraw recovered: {}\nread truncated: {}",
                if opt.inline.is_some(){"<inline bytes>".to_owned()}else{path.display().to_string()}, bin.format, bin.arch, bin.entry, bin.funcs.len(), clean_count, raw_count, bin.truncated);
            for f in bin.funcs.iter().take(20) { println!("  0x{:x} {:>5} {}", f.address, f.size, f.name); }
        }
        if opt.dump_rust {
            let code=match clean_dump {Some(s)=>s,None=>lift::recover(&bin,false)?.source};
            if code.lines().all(|l|l.trim().is_empty()||l.trim().starts_with("//")){
                return Err(format!("Rust recovery failed: {}",code.trim()).into())
            }
            print!("{code}");
        }
        if opt.dump_raw { print!("{}", raw_dump.unwrap_or_else(|| bin.generated_source_raw().0)); }
        if opt.calls { print!("{}", decompile_aarch64_calls::report(&bin)); }
        if opt.audit { print!("{}", program_analysis::report(&bin)); }
        if opt.graph { print!("{}", program_analysis::graph_dot(&bin)); }
        if opt.print_strings { print!("{}", program_analysis::strings_report(&bin)); }
        if opt.entry_main { print!("{}", decompile_aarch64_flow::entry_report(&bin)); }
        if let Some(address) = opt.cfg_at {
            print!("{}", decompile_aarch64_flow::cfg_report(&bin, address)?);
        }
        if let Some(address) = opt.cfg_dot_at {
            print!("{}", decompile_aarch64_flow::cfg_dot(&bin, address)?);
        }
        if let Some(address) = opt.dataflow_at {
            print!("{}", decompile_aarch64_flow::dataflow_report(&bin, address)?);
        }
        if let Some(address) = opt.ssa_at {
            print!("{}", decompile_aarch64_flow::ssa_report(&bin, address)?);
        }
        if let Some(address) = opt.bench_at {
            print!("{}", decompile_aarch64_flow::benchmark_report(&bin, address)?);
        }
        if let Some(address) = opt.stack_at {
            print!("{}", decompile_aarch64_flow::stack_report(&bin, address)?);
        }
        if let Some(address) = opt.memory_ir_at {
            print!("{}", decompile_aarch64_flow::memory_report(&bin, address)?);
        }
        if let Some(address) = opt.rust_fragments_at {
            print!("{}", decompile_aarch64_flow::fragments_report(&bin, address)?);
        }
        if let Some(address) = opt.array_ir_at {
            print!("{}", decompile_aarch64_flow::indexed_report(&bin, address)?);
        }
        if let Some(address) = opt.symbolic_arrays_at {
            print!("{}", decompile_aarch64_flow::symbolic_arrays_report(&bin, address)?);
        }
        if let Some(address) = opt.provenance_at {
            print!("{}", decompile_aarch64_flow::provenance_report(&bin, address)?);
        }
        if let Some(address) = opt.bounds_at {
            print!("{}", decompile_aarch64_flow::bounds_report(&bin, address)?);
        }
        if let Some(address) = opt.loop_bounds_at {
            print!("{}", decompile_aarch64_flow::loop_bounds_report(&bin, address)?);
        }
        if let Some(address) = opt.path_bounds_at {
            print!("{}", decompile_aarch64_flow::path_bounds_report(&bin, address, false)?);
        }
        if let Some(address) = opt.stack_map_at {
            print!("{}", decompile_aarch64_flow::path_bounds_report(&bin, address, true)?);
        }
        return Ok(());
    }
    let _terminal = Terminal::enter()?;
    let mut app = App::new(&opt)?;
    if app.ui.mouse { print!("\x1b[?1002h\x1b[?1006h"); }
    let mut render = Renderer::new();
    while app.running {
        if app.repaint{render=Renderer::new();app.repaint=false;}
        app.draw(&mut render)?;
        app.event(term::key()?);
    }
    if !app.rust.dirty && !app.asm.dirty { app.session()?; }
    Ok(())
}

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--to-rust")) {
        if let Err(error) = to_rust::run(std::env::args_os().skip(2)) {
            eprintln!("epoxite: {error}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--merge-rust")) {
        let status = std::process::Command::new("python3")
            .args(["-I", "-S", "-c", include_str!("merge_rust.py"),
                   include_str!("decompile_aarch64_byte_main.py")])
            .args(std::env::args_os().skip(2))
            .status();
        match status {
            Ok(exit) => std::process::exit(exit.code().unwrap_or(1)),
            Err(error) => { eprintln!("Cannot start merge analyzer: {}", error); std::process::exit(1); }
        }
    }

    if let Err(e) = run() {
        eprintln!("epoxite: {e}");
        std::process::exit(1);
    }
}
