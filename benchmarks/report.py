"""Render the markdown table from the retained benchmark samples."""
import json
from pathlib import Path
import sys

data = json.loads(Path(sys.argv[1]).read_text())
print("# Epoxite v0.ag benchmark results\n")
print(f"Measured on {data['architecture']} Linux {data['kernel']} with {data['rustc']}. "
      f"The host reported {data['logical_cpus']} logical CPUs. "
      f"Each median uses {data['repetitions']} measured runs after one warm-up.\n")
print("| Binary profile | Native and recovered cases passed | Input bytes | Median Rust dump (ms) |")
print("| --- | ---: | ---: | ---: |")
for name, row in data["profiles"].items():
    print(f"| {name} | {row['passed']}/12 | {row['input_bytes']:,} | {row['dump_rust']['median_ms']:.3f} |")
print(f"\nThe standalone merged program passed {data['merged_cases_passed']}/12 inputs. "
      f"The eight-input merge took {data['merge_all']['median_ms']:.3f} ms at the median. "
      f"The merged executable consumed 4 MiB at {data['merged_execution']['mib_per_second']:.2f} MiB/s. "
      f"The Epoxite executable occupied {data['epoxite_bytes']:,} bytes.\n")
print("[Method and reproduction](BENCHMARKS.md) · [Raw samples and hashes](../benchmarks/results/v0.ag.json)")
