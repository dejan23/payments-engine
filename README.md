# payments-engine

A small payments engine. It reads a CSV of deposits, withdrawals, disputes,
resolves and chargebacks, keeps one account per client, and prints the final
balances as CSV.

## Usage

```
cargo run -- transactions.csv > accounts.csv
```

That uses one thread. To spread the work over several, pass a number from 1 to
64:

```
cargo run --release -- --threads 8 transactions.csv > accounts.csv
```

Accounts go to stdout, sorted by client:

```
client,available,held,total,locked
1,10.25,0,10.25,false
2,-8,10,2,true
```

Anything meant for a person goes to stderr. Exit code 0 means the file was
processed, 1 means the input could not be opened or read, its header is
missing a column, or the output could not be written, and 2 means wrong
arguments. If the arguments or the input are at fault, stdout stays
empty. A write that fails partway can leave partial output behind.

## Layout

| File | What it holds |
| --- | --- |
| `src/main.rs` | Arguments, stdout, stderr and exit codes |
| `src/lib.rs` | What the library exports |
| `src/runner/mod.rs` | Reading rows, writing accounts and the summary, shared by both runners |
| `src/runner/single.rs` | The single-threaded run, used by default |
| `src/runner/multi.rs` | The multithreaded run |
| `src/transaction.rs` | `Amount`, the raw CSV row and the validated `Transaction` |
| `src/account.rs` | One client's balances and the operations allowed on them |
| `src/engine.rs` | Accounts, stored deposits and the dispute rules |
| `src/error.rs` | Error types |
| `tests/cli.rs` | End-to-end tests against `tests/fixtures/*.csv` |
| `examples/generate.rs` | Generator for large sample files |
| `scripts/bench.sh` | Benchmark that compares both runners and writes `BENCHMARKS.md` |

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

Rows are read and applied one at a time, so memory does not depend on the
size of the file. It depends on two maps:

- accounts, at most 65,536 small entries;
- deposits, one entry each, kept for the whole run because any deposit can be
  disputed later.

Padded fields are accepted, but trimming a row means copying it. Each row is
checked for padding first and trimmed only if it has some, which took the run
time of files without padding down by about half.

`scripts/bench.sh` runs both versions on generated files, checks that they
give the same accounts, and writes time, CPU and memory to
[BENCHMARKS.md](BENCHMARKS.md). Pass row counts to choose other sizes, and set
`THREADS` or `RUNS` to change the rest:

```
THREADS="1 4" RUNS=3 scripts/bench.sh 1000000
```

The files are random but reproducible: about 55% deposits, 38% withdrawals and
7% disputes, resolves and chargebacks. They go to `samples/`, which is not
committed.

Memory follows the number of stored deposits, at roughly 80 to 120 bytes each
depending on how full the hash table is. A file that used most of the `u32`
transaction ID range for deposits would not fit in memory on an ordinary
machine. The next step there would be a more compact deposit record or a store
on disk.

## One thread or several

The default is one thread. It is the simpler version and the one to trust if
the two ever disagree. `--threads` picks the multithreaded one, which splits
the clients over workers that each own an `Engine`, so the rules are the same
code and no balance is shared or locked. `src/runner/multi.rs` explains how
the rows of a client stay in order.

It gives the same output with two exceptions:

- Workers do not see each other's deposits. If two clients use the same
  deposit ID, which the task says will not happen, both deposits may be
  accepted. A dispute that names another client's deposit is still ignored,
  but may be reported as an unknown deposit.
- The input is cut into chunks at line feeds, so a quoted field with a line
  break inside, or a quote that is never closed, can be read differently.

## Many concurrent TCP streams

The program itself only reads files. This is how the code would carry over to a
server with thousands of connections.

**A separate ledger per stream** needs nothing new. Both runners take any
`Read`, and a `TcpStream` is one, so each connection can have its own run. The
accounts are written when the client closes its side. The single-threaded
runner fits better here: it applies rows as they arrive, while the
multithreaded one waits for about 1 MB at a time, and the connections already
keep the cores busy.

**One ledger shared by all streams** needs a different setup around the same
`Engine`:

```
connections           parse rows, pick the worker by client ID
     |
bounded channels      one per worker
     |
workers               one Engine each, for its own clients
```

This is the split `src/runner/multi.rs` already uses. I would not put a lock
around a single engine, because every connection would wait for it. Splitting
by client works because a dispute only ever concerns a deposit of the client
who sends it, so a client's balance and deposits live with one worker.

What I would have to settle before building it:

- **Order.** Rows from one connection stay in order. Between connections there
  is no order except arrival, so a dispute can overtake its deposit if the two
  come in on different streams, and it would be ignored. Either all rows of a
  client have to use one connection, or the senders have to number them.
- **Slow workers.** The channels are bounded, so a full one makes its
  connections stop reading, and TCP then slows the sender down. One busy client
  can hold up others that share its worker.
- **Number of connections.** One blocking thread per connection becomes
  wasteful in the thousands. I would read the sockets with an async runtime
  such as Tokio and keep the engines on a few ordinary threads, since their
  work is pure computation.
- **Reading balances.** A long-lived server has no end of input. Each worker
  would answer a request for its accounts between two rows. A report over all
  workers is then not one exact moment unless they all pause at the same point.
- **Duplicate deposit IDs.** Two clients on different workers could use the same
  ID unnoticed. Catching that needs state shared by the workers.
- **Memory and restarts.** Deposits stay in memory for as long as the process
  lives, and a crash loses them. A real server would need to store them, and to
  recognise rows that a client sends again after reconnecting.
