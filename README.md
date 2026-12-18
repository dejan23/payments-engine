# payments-engine

A small payments engine. It reads a CSV of deposits, withdrawals, disputes,
resolves and chargebacks, keeps one account per client, and prints the final
balances as CSV.

## Usage

```
cargo run -- transactions.csv > accounts.csv
```

The input path is the only argument. Accounts go to stdout, sorted by client:

```
client,available,held,total,locked
1,10.25,0,10.25,false
2,-8,10,2,true
```

Anything meant for a person goes to stderr. The exit code is 0 when the file
was processed, 1 when the input could not be read, its header is missing a
column or the output could not be written, and 2 when the number of arguments
is wrong.

## Layout

| File | What it holds |
| --- | --- |
| `src/main.rs` | Arguments, stdout, stderr and exit codes |
| `src/lib.rs` | `run`, which takes every row through the engine and writes the accounts |
| `src/engine.rs` | Accounts, stored deposits and the dispute rules |
| `src/account.rs` | One client's balances and the operations allowed on them |
| `src/transaction.rs` | `Amount`, the raw CSV row and the validated `Transaction` |
| `src/input.rs`, `src/output.rs` | Reading transactions and writing accounts as CSV |
| `src/summary.rs`, `src/error.rs` | The report of skipped rows, and the error types |
| `tests/cli.rs` | Runs the program on the sample files in `tests/fixtures` |

## Assumptions

Where the task left room, I picked what a bank would most likely want.

- Only deposits can be disputed. A dispute that names a withdrawal is ignored,
  the same as one that names an unknown transaction. Holding funds for a
  withdrawal would mean holding money that has already left.
- A deposit can be disputed after the money was spent. Available then goes
  negative, and a chargeback leaves a negative total. That is the debt the
  client owes, and hiding it would be worse than showing it.
- A locked account refuses deposits and withdrawals. Disputes, resolves and
  chargebacks on its earlier deposits still go through, because those are
  driven by the other side and do not stop when we freeze the account.
- A dispute, resolve or chargeback must name the client who made the deposit.
  If the client does not match, the row is ignored.
- A resolved deposit can be disputed again. A second dispute on a deposit that
  is already disputed is ignored. A charged back deposit is final.
- A deposit that reuses an existing deposit ID is ignored. Withdrawal IDs are
  not stored, so a repeated withdrawal ID is not detected and the withdrawal
  is applied again. Catching that would mean remembering every withdrawal for
  the sake of an input error the task says will not happen.
- A deposit or withdrawal row creates the account for its client even when
  the row is then refused, so a failed withdrawal for a new client shows up
  as an account with zero balances. Dispute rows never create accounts, and
  neither do malformed rows, such as a deposit with a negative amount.
- Amounts must be greater than zero, written with digits and an optional
  decimal point, with at most four decimal places. `2.50000` is fine because
  the extra digits are zeros, while `2.50001`, `-1`, `+1` and `1e3` are not.
- Dispute, resolve and chargeback rows may leave the amount empty or leave the
  column out. If an amount is given there, it is ignored.
- The first row is the header and must name all four columns. Columns are
  matched by name, so their order does not matter. Names and types are
  lowercase.
- A single amount and every balance is limited to 10^18 in either direction.
  A row that would go past that is refused.

## Correctness

Correctness rests on the types, on exact decimal arithmetic and on tests.

The types do part of the work. An `Amount` cannot be built unless it is
positive, has at most four decimal places and is within the limit, so the
engine never has to check for a negative deposit. A `Transaction` is an enum,
which means a deposit always has an amount and a dispute never does. Balances
are private to `Account`, and every change goes through one function that
either replaces both balances or returns an error and changes nothing.

Money is a `rust_decimal::Decimal`, a base 10 number. Amounts are parsed
straight from the text of the CSV field and never pass through a float, so
0.1 plus 0.2 minus 0.3 is exactly 0. The limit of 10^18 keeps every sum well
inside what the decimal type can hold exactly, so nothing is rounded.

The rest is tests. Unit tests cover amount parsing, row parsing, every account
operation and every dispute transition, both the allowed ones and the ones
that must be refused. `tests/cli.rs` runs the compiled binary on the fixture
files and compares the full output, including the stderr report and the exit
codes. Run them with `cargo test`.

## Error handling

A row that is malformed or refused is skipped and the run continues, since
one bad row from a partner should not hide every other client's balance.
stderr gets a count of skipped rows and a short reason for the first ten, so a
file with millions of bad rows cannot flood it. Row 1 is the first row after
the header, and blank lines are not counted:

```
skipped 2 of 6 rows
  row 3: insufficient available funds
  row 5: no deposit with id 40
```

Quotes follow the usual CSV rules, so a quote that is never closed turns the
rest of the file into one field, and the rows inside it are lost with it.

Failing to open or read the input, or a header without the expected columns,
ends the run with a message and no output. Accounts are only written after the
whole input has been read, so a failed read never prints a partial result.

There is no `unsafe` code and no `unwrap` or `expect` outside tests. All
arithmetic is checked, and an operation that would overflow is refused before
any balance or dispute state changes.

## Efficiency

Rows are read and applied one at a time, so memory does not depend on the size
of the file. It depends on two maps:

- accounts, at most 65,536 small entries;
- deposits, one entry each, kept for the whole run because any deposit can be
  disputed later. They take roughly 80 to 120 bytes each, depending on how full
  the hash table is.

On an Apple M1 Pro, a release build takes about 3 seconds and 430 MB of memory
for ten million rows (312 MB), a little over half of them deposits. A file that
used most of the `u32` range for deposits would not fit in memory on an ordinary
machine. The next step there would be a more compact deposit record or a store
on disk.

## Many concurrent TCP streams

The program handles one file on one thread, which is the simplest thing that
does the job. `run` takes any `Read`, so a TCP stream with its own ledger would
already work.

For thousands of streams feeding one ledger, I would not put a lock around the
engine. I would split the clients over a few worker threads, each with its own
`Engine`, and send every parsed transaction to the worker of its client through
a bounded channel. This works without sharing balances, because a dispute only
ever concerns a deposit of the client who sends it. A full channel makes its
streams wait, so a fast sender cannot fill the memory.

Two things would need a decision first. Rows on different streams have no fixed
order, so a dispute could arrive before its deposit unless each client keeps to
one stream. And a deposit ID used by two clients would go unnoticed, because
their workers do not see each other's deposits.
