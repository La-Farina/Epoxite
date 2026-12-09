#!/usr/bin/env python3
"""Build native test programs, export with the installed Epoxite, score executable Rust."""
import argparse
import itertools
import json
import os
from pathlib import Path
import random
import shlex
import shutil
import signal
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent
LANGS = {"c": ("cc", "c"), "cpp": ("c++", "cpp"), "rust": ("rustc", "rs"), "go": ("go", "go")}


def test_inputs():
    rng = random.Random(42004)
    return {
        "empty": b"", "zero": b"\0", "ff": b"\xff", "text": b"Test 4\r\n",
        "runs": b"aaabccccca", "alternating": bytes([0, 255]) * 257,
        "every-byte": bytes(range(256)), "every-byte-reversed": bytes(reversed(range(256))),
        "bin-edges": bytes([0, 31, 32, 63, 64, 95, 96, 127, 128, 159, 160, 191, 192, 223, 224, 255]),
        "buffer-edge": b"X" * 4095 + b"Y" * 4098 + b"Z",
        "binary-noise": bytes(rng.randrange(256) for _ in range(12007)),
        "long-run": b"\x80" * 65537,
    }


def oracle(data):
    lengths = [sum(1 for _ in group) for _, group in itertools.groupby(data)]
    bins = [sum(data.count(x) for x in range(i, i + 32)) for i in range(0, 256, 32)]
    digest = 0x243f6a88
    for byte in data:
        bits = digest ^ byte
        digest = (((bits << 5) | (bits >> 27)) + 0x9e3779b9) & 0xffffffff
    fields = [len(data), len(lengths), max(lengths, default=0), f"{digest:08x}", *bins]
    return (" ".join(map(str, fields)) + "\n").encode()


def command(argv, folder, tag, timeout, data=b"", cwd=None):
    argv = list(map(str, argv))
    (folder / (tag + ".cmd")).write_text(shlex.join(argv) + "\n")
    with (folder / (tag + ".out")).open("wb") as out, (folder / (tag + ".err")).open("wb") as err:
        try:
            proc = subprocess.Popen(argv, cwd=cwd or folder, stdin=subprocess.PIPE, stdout=out,
                                    stderr=err, start_new_session=True,
                                    env={**os.environ, "GOPROXY": "off", "GOTOOLCHAIN": "local", "LC_ALL": "C"})
        except OSError as exc:
            err.write(str(exc).encode())
            return "launch failed"
        try:
            proc.communicate(data, timeout=timeout)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.communicate()
            return "timeout"
        return "ok" if proc.returncode == 0 else f"exit {proc.returncode}"


def build_cmd(lang, tool, release, exe):
    source = ROOT / "src" / ("test4." + LANGS[lang][1])
    if lang in ("c", "cpp"):
        return [tool, "-std=c11" if lang == "c" else "-std=c++17",
                *(["-O2"] if release else ["-O0", "-g"]), source, "-o", exe]
    if lang == "rust":
        return [tool, "--edition=2021", "-C", "opt-level=" + ("3" if release else "0"),
                "-C", "debuginfo=" + ("0" if release else "2"), source, "-o", exe]
    return [tool, "build", "-buildvcs=false", *([] if release else ["-gcflags=all=-N -l"]),
            "-o", exe, source]


def check_cases(exe, folder, prefix, cases, reference):
    good = 0
    for name, data in cases.items():
        tag = prefix + "-" + name
        status = command([exe], folder, tag, 5, data)
        out = folder / (tag + ".out")
        err = folder / (tag + ".err")
        if status == "ok" and out.read_bytes() == reference[name] and err.stat().st_size == 0:
            good += 1
        else:
            (folder / (tag + ".status")).write_text(status + "\n")
    return good


def benchmark(lang, profile, folder, options, cases, reference):
    folder.mkdir()
    row = {"language":lang, "profile":profile, "original_matches":0,
           "rust_matches":0, "source_bytes":0, "status":"pending"}
    def finish(status):
        row["status"] = status
        return row
    compiler = os.environ.get({"c":"CC","cpp":"CXX","rust":"RUSTC","go":"GO"}[lang], LANGS[lang][0])
    if not shutil.which(compiler):
        return finish("missing " + compiler)
    exe = folder / "test4"
    release = profile == "release-stripped"
    if lang == "go" and command([compiler,"version"],folder,"go-version",10) != "ok":
        return finish("Go toolchain unavailable")
    status = command(build_cmd(lang, compiler, release, exe), folder, "compile", options.timeout)
    if status != "ok":
        return finish("original build: " + status)
    if release:
        status = command(["strip","--strip-all",exe], folder, "strip", options.timeout)
        if status != "ok":
            return finish("strip: " + status)
    row["original_matches"] = check_cases(exe, folder, "original", cases, reference)
    if row["original_matches"] != len(cases):
        return finish("original disagrees with oracle")
    if options.originals_only:
        return finish("original verified")
    if not shutil.which(options.epoxite):
        return finish("Epoxite unavailable")
    project = folder / "recovered"
    status = command([options.epoxite,exe,"--export",project],folder,"export",options.timeout)
    if status != "ok":
        return finish("export: " + status)
    sources = list((project/"src").rglob("*.rs"))
    row["source_bytes"] = sum(p.stat().st_size for p in sources)
    if not sources or not (project/"Cargo.toml").is_file():
        return finish("incomplete export")
    status = command(["cargo","build","--offline","--message-format=json"],folder,
                     "build-rust",options.timeout,cwd=project)
    if status != "ok":
        return finish("exported Rust build: " + status)
    bins = []
    with (folder/"build-rust.out").open() as f:
        for line in f:
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            if msg.get("reason")=="compiler-artifact" and "bin" in msg["target"]["kind"] and msg.get("executable"):
                bins.append(Path(msg["executable"]))
    if not bins:
        return finish("library only")
    if len(bins) != 1:
        return finish("multiple binary targets")
    row["rust_matches"] = check_cases(bins[0],folder,"recovered",cases,reference)
    return finish("PASS" if row["rust_matches"] == len(cases) else "output mismatch")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--languages", nargs="+", choices=list(LANGS), default=list(LANGS))
    parser.add_argument("--profiles", nargs="+", choices=["debug","release-stripped"], default=["debug","release-stripped"])
    parser.add_argument("--timeout", type=int, default=180, help="seconds per build or export")
    parser.add_argument("--epoxite", default=os.environ.get("EPOXITE","epoxite"))
    parser.add_argument("--originals-only", action="store_true")
    args = parser.parse_args()
    if args.timeout < 1:
        parser.error("--timeout must be positive")
    parent = ROOT/"results"
    parent.mkdir(exist_ok=True)
    results = Path(tempfile.mkdtemp(prefix="run-",dir=parent))
    cases = test_inputs()
    reference = {k:oracle(v) for k,v in cases.items()}
    inputs = results/"cases"
    inputs.mkdir()
    for k,data in cases.items():
        (inputs/(k+".in")).write_bytes(data)
        (inputs/(k+".expected")).write_bytes(reference[k])
    print("Results:",results,flush=True)
    if not args.originals_only and shutil.which(args.epoxite):
        command([args.epoxite,"--help"],results,"epoxite-help",10)
    rows = []
    for lang in dict.fromkeys(args.languages):
        for profile in dict.fromkeys(args.profiles):
            print(f"Testing {lang} {profile}...",flush=True)
            row = benchmark(lang,profile,results/(lang+"-"+profile),args,cases,reference)
            rows.append(row)
            print(f"  {row['status']} | original {row['original_matches']}/{len(cases)} | recovered {row['rust_matches']}/{len(cases)}",flush=True)
            (results/"summary.json").write_text(json.dumps({"cases":len(cases),"results":rows},indent=2)+"\n")
    target = "original verified" if args.originals_only else "PASS"
    total = sum(row["status"]==target for row in rows)
    print(f"{'Verified originals' if args.originals_only else 'Runnable Rust conversions passing every case'}: {total}/{len(rows)}")
    return int(total!=len(rows))

if __name__=="__main__":
    raise SystemExit(main())
