# Benchmark results

Written by `scripts/bench.sh`. Run it again to replace this file.

- Machine: Apple M1 Pro, 10 cores
- Time and CPU time are the median of 5 runs, memory is the highest peak.
- One thread is the single-threaded version. The others are the multithreaded
  version, which also has a thread that only reads the file.
- CPU time adds up the work of all cores. Cores used is CPU time divided by time.
- Every run gave the same accounts as the single-threaded version.

## 100000 rows, 2.9 MB

| Threads | Time | Speedup | Million rows/s | CPU time | Cores used | Peak memory |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 0.04 s | 1.0x | 2.5 | 0.03 s | 0.8 | 11 MB |
| 2 | 0.03 s | 1.3x | 3.3 | 0.03 s | 1.0 | 17 MB |
| 4 | 0.03 s | 1.3x | 3.3 | 0.03 s | 1.0 | 17 MB |
| 8 | 0.02 s | 2.0x | 5.0 | 0.03 s | 1.5 | 17 MB |

## 1000000 rows, 30.2 MB

| Threads | Time | Speedup | Million rows/s | CPU time | Cores used | Peak memory |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 0.29 s | 1.0x | 3.4 | 0.28 s | 1.0 | 65 MB |
| 2 | 0.17 s | 1.7x | 5.9 | 0.26 s | 1.5 | 77 MB |
| 4 | 0.11 s | 2.6x | 9.1 | 0.28 s | 2.5 | 87 MB |
| 8 | 0.08 s | 3.6x | 12.5 | 0.29 s | 3.6 | 95 MB |

## 10000000 rows, 312.1 MB

| Threads | Time | Speedup | Million rows/s | CPU time | Cores used | Peak memory |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 2.92 s | 1.0x | 3.4 | 2.89 s | 1.0 | 432 MB |
| 2 | 1.49 s | 2.0x | 6.7 | 2.74 s | 1.8 | 449 MB |
| 4 | 1.03 s | 2.8x | 9.7 | 3.05 s | 3.0 | 472 MB |
| 8 | 0.64 s | 4.6x | 15.6 | 3.41 s | 5.3 | 496 MB |

## Summary

- 100000 rows: 8 threads were fastest, at 0.02 s instead of 0.04 s (2.0x).
  CPU time went from 0.03 s to 0.03 s and peak memory from 11 MB to 17 MB.
- 1000000 rows: 8 threads were fastest, at 0.08 s instead of 0.29 s (3.6x).
  CPU time went from 0.28 s to 0.29 s and peak memory from 65 MB to 95 MB.
- 10000000 rows: 8 threads were fastest, at 0.64 s instead of 2.92 s (4.6x).
  CPU time went from 2.89 s to 3.41 s and peak memory from 432 MB to 496 MB.

What the numbers do not show:

- The multithreaded version keeps several cores busy at once. On a machine that
  is already busy with other files, the speedup would be smaller.
- It is more code, and it can miss a deposit ID that two clients share.
- Neither version reduces the memory needed to remember deposits.
