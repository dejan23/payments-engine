# Benchmark results

Written by `scripts/bench.sh` on Darwin arm64. Each line is the median of 5 runs.
CPU time adds up all cores, and cores used is CPU time divided by time.
All versions gave the same accounts.

The threaded version parses on one thread and applies on the others. Parsing is
most of the work, so extra workers add little for a single file. They matter for
a server, where every connection parses on its own thread.

## 100000 rows

| Version | Time | CPU time | Cores used | Peak memory |
| --- | ---: | ---: | ---: | ---: |
| Main program, one thread | 0.04 s | 0.03 s | 0.8 | 9 MB |
| Threaded, 2 workers | 0.03 s | 0.03 s | 1.0 | 13 MB |
| Threaded, 4 workers | 0.03 s | 0.03 s | 1.0 | 14 MB |

## 1000000 rows

| Version | Time | CPU time | Cores used | Peak memory |
| --- | ---: | ---: | ---: | ---: |
| Main program, one thread | 0.29 s | 0.29 s | 1.0 | 63 MB |
| Threaded, 2 workers | 0.17 s | 0.29 s | 1.7 | 64 MB |
| Threaded, 4 workers | 0.18 s | 0.32 s | 1.8 | 63 MB |

## 10000000 rows

| Version | Time | CPU time | Cores used | Peak memory |
| --- | ---: | ---: | ---: | ---: |
| Main program, one thread | 3.08 s | 3.05 s | 1.0 | 432 MB |
| Threaded, 2 workers | 1.79 s | 3.63 s | 2.0 | 432 MB |
| Threaded, 4 workers | 1.70 s | 3.57 s | 2.1 | 432 MB |
