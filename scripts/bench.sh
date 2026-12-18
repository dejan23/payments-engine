#!/bin/sh
# Compares the main program with the threaded example on generated files and
# writes the results to BENCHMARKS.md.
# Usage: scripts/bench.sh [rows...]
set -eu
cd "$(dirname "$0")/.."

[ $# -gt 0 ] || set -- 100000 1000000 10000000
runs=5

bin="${CARGO_TARGET_DIR:-target}/release"
raw="samples/time.txt"
output="samples/accounts.csv"

cargo build --release --quiet --bins --examples
mkdir -p samples

# Runs a command and prints "<seconds> <cpu seconds> <peak megabytes>".
measure() {
    case "$(uname)" in
        Darwin) set -- -l "$@" ;;
        # Needs GNU time, which some distributions package separately.
        *) set -- -f 'bench %e %U %S %M' "$@" ;;
    esac
    if ! /usr/bin/time "$@" 2>"$raw" >"$output"; then
        echo "error: the timed run failed:" >&2
        cat "$raw" >&2
        exit 1
    fi
    awk '
        / real / { time = $1; cpu = $3 + $5 }
        /maximum resident/ { memory = $1 / 1e6 }
        /^bench / { time = $2; cpu = $3 + $4; memory = $5 * 1024 / 1e6 }
        END { print time, cpu, memory }' "$raw"
}

# Prints one table row with the run that has the median time.
# Usage: compare <name> <command...>
compare() {
    name=$1
    shift
    : >samples/runs.txt
    for _ in $(seq "$runs"); do
        measure "$@" >>samples/runs.txt
    done
    if ! cmp -s "$output" "$expected"; then
        echo "error: $name gave different accounts" >&2
        exit 1
    fi
    sort -n samples/runs.txt | awk -v name="$name" -v middle=$(((runs + 1) / 2)) '
        NR == middle {
            cores = $1 > 0 ? $2 / $1 : 1
            printf "| %s | %.2f s | %.2f s | %.1f | %.0f MB |\n", name, $1, $2, cores, $3
        }'
}

report() {
    echo "# Benchmark results"
    echo
    echo "Written by \`scripts/bench.sh\` on $(uname -sm). Each line is the median of $runs runs."
    echo "CPU time adds up all cores, and cores used is CPU time divided by time."
    echo "All versions gave the same accounts."
    echo
    echo "The threaded version parses on one thread and applies on the others. Parsing is"
    echo "most of the work, so extra workers add little for a single file. They matter for"
    echo "a server, where every connection parses on its own thread."
    for rows in "$@"; do
        input="samples/$rows.csv"
        expected="samples/$rows.accounts.csv"
        "$bin/examples/generate" "$rows" >"$input"
        "$bin/payments-engine" "$input" >"$expected" 2>/dev/null
        echo
        echo "## $rows rows"
        echo
        echo "| Version | Time | CPU time | Cores used | Peak memory |"
        echo "| --- | ---: | ---: | ---: | ---: |"
        compare "Main program, one thread" "$bin/payments-engine" "$input"
        for workers in 2 4; do
            compare "Threaded, $workers workers" "$bin/examples/threaded" "$workers" "$input"
        done
    done
}

report "$@" >samples/report.md
mv samples/report.md BENCHMARKS.md
cat BENCHMARKS.md
