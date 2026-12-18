# Benchmarks

Before settling on the current design I tried faster ones. This is how they
compare. Only the one marked **current** is still in the code. The others can be
found in the git history at the commit given.

| Version | Commit | How it works |
| --- | --- | --- |
| Trim every row | `5178338` | One thread. The CSV reader trims and copies every row. |
| **Current** | `c56f7f4` | One thread. Only rows that have padding are trimmed. |
| Shared ledger | `09e9cf4` | One thread parses, two workers apply the rows of their own clients. |
| Fully parallel | `4fbaf08` | Several threads parse chunks of the file, several apply. |

## Results

### 10 million rows (312 MB)

| Version | Time | Compared to current | CPU time | Cores used | Peak memory |
| --- | ---: | ---: | ---: | ---: | ---: |
| Trim every row | 6.14 s | 0.5x | 6.11 s | 1.0 | 432 MB |
| **Current** | **3.06 s** | **1.0x** | **3.04 s** | **1.0** | **431 MB** |
| Shared ledger, 2 workers | 1.56 s | 2.0x | 2.89 s | 1.9 | 432 MB |
| Fully parallel, 2 threads | 1.44 s | 2.1x | 2.65 s | 1.8 | 444 MB |
| Fully parallel, 4 threads | 1.04 s | 2.9x | 3.08 s | 3.0 | 468 MB |
| Fully parallel, 8 threads | 0.63 s | 4.9x | 3.18 s | 5.0 | 496 MB |

### 1 million rows (30 MB)

| Version | Time | Compared to current | CPU time | Cores used | Peak memory |
| --- | ---: | ---: | ---: | ---: | ---: |
| Trim every row | 0.59 s | 0.5x | 0.58 s | 1.0 | 64 MB |
| **Current** | **0.30 s** | **1.0x** | **0.29 s** | **1.0** | **64 MB** |
| Shared ledger, 2 workers | 0.17 s | 1.8x | 0.28 s | 1.6 | 66 MB |
| Fully parallel, 2 threads | 0.16 s | 1.9x | 0.26 s | 1.6 | 75 MB |
| Fully parallel, 4 threads | 0.11 s | 2.7x | 0.28 s | 2.5 | 84 MB |
| Fully parallel, 8 threads | 0.08 s | 3.8x | 0.27 s | 3.4 | 95 MB |

With 100,000 rows every version finishes in 0.06 s or less.

## Summary

- **Fastest:** fully parallel with 8 threads, almost five times as fast as the
  current version. Parsing is most of the work, and this is the only version
  that splits it up.
- **CPU:** the threaded versions do about the same total work. They finish
  sooner because they keep several cores busy at once.
- **Best gain for the effort:** trimming only padded rows. A few lines cut the
  time in half without any threads.
- **Accounts:** every version gave the same balances on these files. That does
  not hold for every input, as the next section shows.

## Why the parallel version was removed

Three seconds for ten million rows is enough here, and the parallel version cost
about 300 more lines, tests included, that are hard to review. It also had two
limits the current version does not have:

- It cut the file at line breaks, including one inside a quoted field. The rest
  of that field was then read as a row of its own, which could change a balance.
- Workers did not see each other's deposits, so a deposit ID used by two clients
  could be accepted twice. The shared ledger has this limit too, but not the
  first one.

It would be worth another look for much larger files or a fixed deadline. The
engine would not have to change, only the way rows reach it.

## How it was measured

On an Apple M1 Pro with 10 cores, with release builds. The numbers are the
median of five runs, with the versions taking turns. Other programs were
running, so expect some variation. CPU time adds up all cores, and cores used is
CPU time divided by time.

The files are random: about 55% deposits, 38% withdrawals and 7% disputes,
resolves and chargebacks, over 65,536 clients and without padding. Commit
`4fbaf08` has the generator in `examples/generate.rs`.
