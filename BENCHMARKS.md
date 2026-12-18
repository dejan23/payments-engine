# Benchmarks

Before settling on the current design I tried faster ones. This is how they
compare. Only the one marked **current** is still in the code. The others can be
found in the git history at the commit given.

| Version | Commit | How it works |
| --- | --- | --- |
| Trim every row | `5178338` | One thread. The CSV reader trims and copies every row. |
| Trim padded rows | `c56f7f4` | One thread. Only rows that have padding are trimmed. |
| **Current** | latest | The same, and it also checks withdrawal IDs and line breaks inside quotes. |
| Shared ledger | `09e9cf4` | One thread parses, two workers apply the rows of their own clients. |
| Fully parallel | `4fbaf08` | Several threads parse chunks of the file, several apply. |

## Results

### 10 million rows (312 MB)

| Version | Time | Compared to current | CPU time | Cores used | Peak memory |
| --- | ---: | ---: | ---: | ---: | ---: |
| Trim every row | 6.13 s | 0.6x | 6.10 s | 1.0 | 431 MB |
| Trim padded rows | 3.12 s | 1.2x | 3.10 s | 1.0 | 431 MB |
| **Current** | **3.69 s** | **1.0x** | **3.65 s** | **1.0** | **431 MB** |
| Shared ledger, 2 workers | 1.56 s | 2.4x | 2.95 s | 1.9 | 432 MB |
| Fully parallel, 2 threads | 1.44 s | 2.6x | 2.68 s | 1.9 | 447 MB |
| Fully parallel, 4 threads | 1.04 s | 3.5x | 3.14 s | 3.0 | 465 MB |
| Fully parallel, 8 threads | 0.60 s | 6.1x | 3.21 s | 5.3 | 492 MB |

### 1 million rows (30 MB)

| Version | Time | Compared to current | CPU time | Cores used | Peak memory |
| --- | ---: | ---: | ---: | ---: | ---: |
| Trim every row | 0.60 s | 0.6x | 0.59 s | 1.0 | 64 MB |
| Trim padded rows | 0.31 s | 1.1x | 0.30 s | 1.0 | 63 MB |
| **Current** | **0.34 s** | **1.0x** | **0.34 s** | **1.0** | **64 MB** |
| Shared ledger, 2 workers | 0.17 s | 2.0x | 0.29 s | 1.7 | 66 MB |
| Fully parallel, 2 threads | 0.17 s | 2.1x | 0.27 s | 1.6 | 73 MB |
| Fully parallel, 4 threads | 0.12 s | 2.9x | 0.29 s | 2.5 | 87 MB |
| Fully parallel, 8 threads | 0.08 s | 4.4x | 0.31 s | 3.9 | 97 MB |

With 100,000 rows every version finishes in 0.07 s or less.

The comparison slightly favours the older versions, because none of them does
the two newer checks.

## Summary

- **Fastest:** fully parallel with 8 threads, about six times as fast as the
  current version. Parsing is most of the work, and this is the only version
  that splits it up.
- **Cost of the newer checks:** about 18% more time on ten million rows, mostly
  for looking up withdrawal IDs. In return, a withdrawal sent twice is not paid
  twice.
- **CPU:** the threaded versions do about the same total work. They finish
  sooner because they keep several cores busy at once.
- **Best gain for the effort:** trimming only padded rows. A few lines cut the
  time in half without any threads.
- **Accounts:** every version gave the same balances on these files. That does
  not hold for every input, as the next section shows.

## Why the parallel version was removed

Under four seconds for ten million rows is enough here, and the parallel version
cost about 300 more lines, tests included, that are hard to review. It also had
two limits the current version does not have:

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
