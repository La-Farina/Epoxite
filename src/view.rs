use super::*;
use std::time::{Duration, Instant};
pub(super) fn loading(path: &Path, stage: &str, t: Instant) -> io::Result<()> {
    activity(&mut Renderer::new(), path, stage, t)
}
fn activity(renderer: &mut Renderer, path: &Path, stage: &str, t: Instant) -> io::Result<()> {
    let (w, h) = term::dimensions();
    let mut s = Screen::new(w, h);
    if w < 30 || h < 8 {
        s.put(0, 0, "Analyzing…", 231, None, w);
        return renderer.draw(s);
    }
    let width = w.min(68);
    let x = (w - width) / 2;
    let y = (h - 8) / 2 + usize::from(w >= 54 && h >= 16) * 3;
    let inner = width - 6;
    chrome::masthead(&mut s, y, "1.1b");
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    s.put(
        x + 3,
        y + 1,
        &chrome::middle(&file, inner),
        231,
        None,
        inner,
    );
    s.strong(x + 3, y + 1, inner);
    let t = t.elapsed();
    let count = (t.as_millis() / 100) as usize;
    let elapsed = format!("{:.1}s", t.as_secs_f32());
    let space = inner.saturating_sub(elapsed.len() + 2);
    s.put(x + 3, y + 3, &chrome::clip(stage, space), 253, None, space);
    s.put(
        x + 3 + inner - elapsed.len(),
        y + 3,
        &elapsed,
        249,
        None,
        elapsed.len(),
    );
    let last = inner - 4;
    let p = last - (count % (last * 2)).abs_diff(last);
    s.put(x + 3, y + 4, &"─".repeat(inner), 243, None, inner);
    s.put(x + 3 + p, y + 4, "━━━━", 116, None, 4);
    s.put(x + 3, y + 6, "Read-only analysis", 247, None, inner);
    renderer.draw(s)
}
pub(super) fn generate(b: &BinaryInfo) -> io::Result<crate::lift::Output> {
    let start = Instant::now();
    let stage = format!("Recovering Rust · {}", chrome::range_count(b.funcs.len()));
    let mut renderer = Renderer::new();
    activity(&mut renderer, &b.path, &stage, start)?;
    std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn_scoped(scope, move || {
                let _ = tx.send(crate::lift::recover(b, false));
            })?;
        let result = loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(v) => break v,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    activity(&mut renderer, &b.path, &stage, start)?
                }
                Err(_) => break Err(io::Error::other("Recovery worker stopped")),
            }
        };
        worker
            .join()
            .map_err(|_| io::Error::other("Recovery failed"))?;
        result
    })
}
pub(super) fn workspace(base: PathBuf, src: &str) -> io::Result<PathBuf> {
    for i in 0..10000 {
        let mut dest = base.as_os_str().to_owned();
        if i > 0 {
            dest.push(format!("-generated-{i}"))
        }
        let dest = PathBuf::from(dest);
        let p = dest.join("src/lib.rs");
        if !p.try_exists()? || fs::read_to_string(&p).is_ok_and(|s| s == src) {
            return Ok(dest);
        }
    }
    Err(io::Error::other("Cannot find a free output directory"))
}
fn lines(data: &[u8], start: usize) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for (i, b) in data.iter().enumerate() {
        if i != 0 {
            out.push('\n')
        }
        let _ = write!(out, "{:08x}: {b:08b}  {b:02X}", start + i);
    }
    out
}
impl App {
    pub(super) fn bytes_at(&mut self, offset: usize) {
        let Some(b) = &self.bin else { return };
        let at = offset.min(b.data.len().saturating_sub(1));
        let start = at.saturating_sub(128);
        let end = (start + 512).min(b.data.len());
        self.byte_start = start;
        self.asm = Editor::from_text(&lines(&b.data[start..end], start), false);
        self.asm.row = at - start;
        self.asm.scroll = self.asm.row;
    }
    pub(super) fn step_bytes(&mut self, by: isize) {
        let at = (self.byte_start + self.asm.row).saturating_add_signed(by);
        if at < self.byte_start || at >= self.byte_start + self.asm.lines.len() {
            self.bytes_at(at);
            if by < 0 {
                self.asm.scroll = self.asm.row.saturating_sub(8)
            }
        } else {
            self.asm.row = at - self.byte_start
        }
    }
    pub(super) fn flip_view(&mut self) -> io::Result<()> {
        if self.bin.is_none() {
            return Err(io::Error::other("Open a binary first"));
        }
        if self.asm.dirty {
            return Err(io::Error::other("Save assembly notes first"));
        }
        self.bits = !self.bits;
        if let Err(e) = self.reload_asm() {
            self.bits = !self.bits;
            return Err(e);
        }
        self.status = if self.bits {
            "File offset • binary • hex"
        } else {
            "Assembly notes • v returns to bytes"
        }
        .into();
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_order() {
        assert_eq!(
            lines(&[0x01, 0x80, 255], 16),
            "00000010: 00000001  01\n00000011: 10000000  80\n00000012: 11111111  FF"
        )
    }
    #[test]
    fn preserve_existing() {
        let p = env::temp_dir().join(format!("epoxite-test-view-{}", std::process::id()));
        fs::create_dir(&p).unwrap();
        fs::create_dir(p.join("src")).unwrap();
        fs::write(p.join("src/lib.rs"), "edited").unwrap();
        assert_ne!(workspace(p.clone(), "new").unwrap(), p);
        assert_eq!(workspace(p.clone(), "edited").unwrap(), p);
        fs::remove_dir_all(p).unwrap()
    }
}
