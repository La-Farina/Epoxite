# Epoxite v0.ag benchmark results

Measured on aarch64 Linux 7.1.13-p1-asahi-dist with rustc 1.98.1 (48a229cea 2026-09-01) (gentoo). The host reported 8 logical CPUs. Each median uses 5 measured runs after one warm-up.

| Binary profile | Native and recovered cases passed | Input bytes | Median Rust dump (ms) |
| --- | ---: | ---: | ---: |
| c-debug | 12/12 | 73,880 | 33.318 |
| c-release-stripped | 12/12 | 67,616 | 33.341 |
| cpp-debug | 12/12 | 103,664 | 33.325 |
| cpp-release-stripped | 12/12 | 67,616 | 66.558 |
| rust-debug | 12/12 | 598,232 | 33.287 |
| rust-release-stripped | 12/12 | 332,680 | 33.327 |
| go-debug | 12/12 | 2,279,360 | 16.071 |
| go-release-stripped | 12/12 | 1,548,184 | 33.336 |

The standalone merged program passed 12/12 inputs. The eight-input merge took 66.514 ms at the median. The merged executable consumed 4 MiB at 348.46 MiB/s. The Epoxite executable occupied 1,053,472 bytes.

[Method and reproduction](BENCHMARKS.md) · [Raw samples and hashes](../benchmarks/results/v0.ag.json)
