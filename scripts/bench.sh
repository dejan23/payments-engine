#!/bin/sh
# Generates sample files, runs each three times and prints a results table.
# Time is the median run, memory is the highest peak.
# Usage: scripts/bench.sh [rows...]
set -eu
cd "$(dirname "$0")/.."

[ $# -gt 0 ] || set -- 100000 1000000 10000000

bin="${CARGO_TARGET_DIR:-target}/release"
raw="samples/time.txt"
results="samples/runs.txt"

cargo build --release --quiet --bins --examples
mkdir -p samples

failed() {
    echo "error: the timed run failed:" >&2
    cat "$raw" >&2
    exit 1
}

# Appends "<seconds> <peak bytes>" for one run to the results file.
measure() {
    case "$(uname)" in
        Darwin)
            /usr/bin/time -l "$bin/payments-engine" "$1" 2>"$raw" >"$2" || failed
            awk '/ real /{s=$1} /maximum resident/{m=$1} END{print s, m}' "$raw"
            ;;
        *)
            # Needs GNU time, which some distributions package separately.
            /usr/bin/time -f 'bench %e %M' "$bin/payments-engine" "$1" 2>"$raw" >"$2" || failed
            awk '/^bench /{print $2, $3 * 1024}' "$raw"
            ;;
    esac >>"$results"
}

echo "| Rows | File size | Time | Rows per second | Peak memory |"
echo "| ---: | ---: | ---: | ---: | ---: |"
for rows in "$@"; do
    input="samples/$rows.csv"
    "$bin/examples/generate" "$rows" >"$input"
    bytes=$(wc -c <"$input")
    : >"$results"
    for _ in 1 2 3; do
        measure "$input" "samples/$rows.accounts.csv"
    done
    sort -n "$results" | awk -v rows="$rows" -v bytes="$bytes" '
        { time[NR] = $1; if ($2 > peak) peak = $2 }
        END {
            rate = time[2] > 0 ? sprintf("%.1f million", rows / time[2] / 1e6) : "n/a"
            printf "| %d | %.1f MB | %.2f s | %s | %.0f MB |\n",
                rows, bytes / 1e6, time[2], rate, peak / 1e6
        }'
done
