#!/usr/bin/env python3
"""Measure a built Epoxite against a complete native Test 4 input matrix."""
import argparse
import hashlib
import json
import os
import platform
from pathlib import Path
import random
import statistics
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent / "test4"))
from run import oracle, test_inputs

def timed(argv, repetitions, payload=None):
    samples = []
    for trial in range(repetitions + 1):
        start = time.perf_counter_ns()
        subprocess.run(argv, input=payload, stdout=subprocess.DEVNULL,
                       stdin=subprocess.DEVNULL if payload is None else None,
                       check=True, timeout=300)
        elapsed = (time.perf_counter_ns() - start) / 1e6
        if trial:
            samples.append(round(elapsed, 3))
    return {"median_ms": statistics.median(samples), "samples_ms": samples}

def check(candidate, data, expected):
    got = subprocess.run([candidate], input=data, capture_output=True, timeout=30)
    if (got.returncode, got.stdout, got.stderr) != (0, expected, b""):
        raise ValueError(f"{candidate.name} disagrees with the reference output")

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--epoxite", type=Path, required=True)
    parser.add_argument("--run", type=Path, required=True)
    parser.add_argument("--repetitions", type=int, default=5)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.repetitions < 1:
        parser.error("repetitions must be positive")
    exe = args.epoxite.resolve(strict=True)
    profiles = [f"{lang}-{mode}" for lang in ("c","cpp","rust","go")
                for mode in ("debug","release-stripped")]
    inputs = [(args.run / profile / "test4").resolve(strict=True) for profile in profiles]
    version = subprocess.check_output([exe, "--help"], text=True).splitlines()[0]
    cases = [(data, oracle(data)) for data in test_inputs().values()]
    result = {"epoxite":version, "kernel":platform.release(), "architecture":platform.machine(),
              "rustc":subprocess.check_output(["rustc","-V"],text=True).strip(),
              "python":platform.python_version(),"logical_cpus":os.cpu_count(),
              "repetitions":args.repetitions, "epoxite_bytes":exe.stat().st_size,
              "epoxite_sha256":hashlib.sha256(exe.read_bytes()).hexdigest(),"profiles":{}}
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        for profile, binary in zip(profiles, inputs):
            print(f"Checking and timing {profile}", flush=True)
            out = root / profile
            subprocess.run([exe,binary,"--export",out],stdout=subprocess.DEVNULL,check=True,timeout=300)
            build = subprocess.check_output(["cargo","build","--offline","--message-format=json"],
                                            cwd=out,text=True,timeout=300)
            targets = [m["executable"] for m in map(json.loads,build.splitlines())
                       if m.get("reason")=="compiler-artifact" and "bin" in m["target"]["kind"] and m.get("executable")]
            if len(targets)!=1:
                raise ValueError(f"{profile}: expected one recovered executable")
            for data, expected in cases:
                check(binary,data,expected)
                check(Path(targets[0]),data,expected)
            result["profiles"][profile] = {
                "input_bytes":binary.stat().st_size,"input_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),
                "passed":len(cases),"dump_rust":timed([exe,binary,"--dump-rust"],args.repetitions)}
        merge = [exe,"--merge-rust",*inputs]
        source = root/"merged.rs"
        with source.open("wb") as stream:
            subprocess.run(merge,stdout=stream,check=True,timeout=300)
        merged = root/"merged"
        subprocess.run(["rustc","--edition","2021","-O",source,"-o",merged],check=True)
        for data, expected in cases:
            check(merged,data,expected)
        result["merged_cases_passed"] = len(cases)
        result["merge_all"] = timed(merge,args.repetitions)
        # A deterministic payload, generated outside every timed region.
        payload = random.Random(42005).randbytes(4 * 1024 * 1024)
        check(merged,payload,oracle(payload))
        elapsed = timed([merged],args.repetitions,payload)
        result["merged_execution"] = {**elapsed,"input_bytes":len(payload),
            "mib_per_second":round(4000 / elapsed["median_ms"],2)}
    args.output.parent.mkdir(parents=True,exist_ok=True)
    args.output.write_text(json.dumps(result,indent=2)+"\n")
    print(f"All eight conversions passed. Results: {args.output}")

if __name__ == "__main__":
    main()
