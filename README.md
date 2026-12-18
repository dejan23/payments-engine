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
was processed and 2 when the number of arguments is wrong. It is 1 when the
input could not be read, its header is not usable or the output could not be
written.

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
  client owes, and hiding it would be worse than showing it. While the account
  is open, later deposits pay off the debt first: with -8 available, a deposit
  of 10 leaves 2 to withdraw.
- A locked account refuses deposits and withdrawals, so no money moves on the
  client's request until someone has looked at it. Disputes, resolves and
  chargebacks on its earlier deposits still go through. They are driven by the
  other side and do not stop when we freeze the account, so refusing them would
  only make the balance wrong.
- A dispute, resolve or chargeback must name the client who made the deposit.
  If the client does not match, the row is ignored.
- A resolved deposit can be disputed again. A second dispute on a deposit that
  is already disputed is ignored. A charged back deposit is final.
- IDs are unique across deposits and withdrawals, so a deposit or withdrawal
  that reuses one is ignored. Otherwise a withdrawal sent twice would be paid
  twice. Only applied transactions count: one that was refused, for example for
  insufficient funds, can be sent again with the same ID.
- A deposit or withdrawal row creates the account for its client even when
  the row is then refused, so a failed withdrawal for a new client shows up
  as an account with zero balances. Dispute rows never create accounts, and
  neither do malformed rows, such as a deposit with a negative amount.
- Amounts must be greater than zero, written with digits and an optional
  decimal point, with at most four decimal places. `2.50000` is fine because
  the extra digits are zeros, while `2.50001`, `-1`, `+1` and `1e3` are not.
  IDs are read by the `csv` crate, which is less strict: `+1` is 1 and `0x10`
  is 16.
- Balances are printed without trailing zeros, so `1.5` and not `1.5000`.
- Dispute, resolve and chargeback rows may leave the amount empty. They may also
  end before it when `amount` is the last column. If an amount is given there,
  it is ignored.
- The first row is the header and must name each of the four columns once.
  Columns are matched by name, so their order does not matter. Names and types
  are lowercase.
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
rest of the file into one field. The rows inside it are lost, and the whole
field is held in memory. No transaction needs a line break, so a row that
contains one is refused and counted as skipped instead of losing the others
silently. A server reading from strangers should also limit the length of a row.
Text right after a closing quote is joined to the field, so `"5"0` is read as
50.

Failing to open or read the input ends the run with a message and no output. So
does a header that is missing one of the four columns, names one twice or
contains a line break, since no row could be read correctly. Other columns are
ignored. Accounts are only written after the whole input has been read, so a
failed read never prints a partial result.

There is no `unsafe` code and no `unwrap` or `expect` outside tests. All
arithmetic is checked, and an operation that would overflow is refused before
any balance or dispute state changes.

## Efficiency

Rows are read and applied one at a time, so the file is never loaded as a whole.
Memory is O(c + d + w + r):

- c is the number of clients, at most 65,536;
- d is the number of accepted deposits, all kept because any of them can be
  disputed later;
- w is the number of applied withdrawals, of which only the IDs are kept;
- r is the size of the largest row, since one row is held at a time.

In practice d decides. With files of 1 to 10 million deposits, peak memory came
to between 60 and 120 bytes per deposit, highest just after the hash table had
to grow. A withdrawal took between 12 and 25 bytes.

On an Apple M1 Pro, a release build takes about 3.7 seconds and 430 MB of memory
for ten million rows (312 MB), a little over half of them deposits. `Cargo.toml`
turns on optimisation for plain `cargo run` as well, which would otherwise be
about eight times slower. Multithreaded versions were up to six times as fast,
but not worth the extra code here. [BENCHMARKS.md](BENCHMARKS.md) has the
comparison.

Deposits using most of the `u32` ID range would not fit in memory on an ordinary
machine. They could go into a file indexed by transaction ID, so the ID itself
takes no space. Packed by hand, a record needs 11 bytes: 8 for the amount in
ten-thousandths, 2 for the client and 1 for the state. A plain Rust struct would
be padded to 16. Unwritten parts of such a file read as zeros, so state 0 can
mean that an ID is unused, and another state can mark a withdrawal. The full
range is about 47 GB, and the amount limit would have to drop to about 900
trillion to fit in 8 bytes.

## Many concurrent TCP streams

The program only reads files and has no server. The engine would not need to
change to read from a TCP stream, though, because `run` takes any `Read`.

For thousands of streams feeding one ledger, I would not put a lock around the
engine. I would split the clients over a few worker threads, each with its own
`Engine`, and send every parsed transaction to the worker of its client through
a bounded channel. This works without sharing balances, because a dispute only
ever concerns a deposit of the client who sends it. A full channel makes its
streams wait, so a fast sender cannot fill the memory. If most connections are
idle, a thread for each is a waste, so I would read the sockets with an async
runtime and close the ones that stay silent too long.

Two things would need a decision first. Rows on different streams have no fixed
order, so a dispute could arrive before its deposit unless each client keeps to
one stream. And an ID used by two clients would go unnoticed, because their
workers do not see each other's transactions.
