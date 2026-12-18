#!/bin/sh
# Compares the single-threaded and multithreaded runs on generated files.
# Prints the results and writes them to BENCHMARKS.md.
# Usage: scripts/bench.sh [rows...]
# THREADS and RUNS change the thread counts and how often each one runs, for
# example: THREADS="1 8" RUNS=3 scripts/bench.sh 1000000
set -eu
cd "$(dirname "$0")/.."

[ $# -gt 0 ] || set -- 100000 1000000 10000000
thread_counts="${THREADS:-1 2 4 8}"
runs="${RUNS:-5}"

bin="${CARGO_TARGET_DIR:-target}/release"
raw="samples/time.txt"
results="samples/runs.txt"
report="BENCHMARKS.md"

case " $thread_counts " in
    *" 1 "*) ;;
    *) echo "error: THREADS must include 1, the run the others are compared to" >&2; exit 2 ;;
esac

cargo build --release --quiet --bins --examples
mkdir -p samples
: >"$results"

failed() {
    echo "error: the timed run failed:" >&2
    cat "$raw" >&2
    exit 1
}

# Appends "<rows> <bytes> <threads> <seconds> <cpu seconds> <peak bytes>".
measure() {
    rows=$1 bytes=$2 threads=$3 input=$4 output=$5
    case "$(uname)" in
        Darwin)
            /usr/bin/time -l "$bin/payments-engine" --threads "$threads" "$input" \
                2>"$raw" >"$output" || failed
            used=$(awk '/ real /{t=$1; c=$3+$5} /maximum resident/{m=$1} END{print t, c, m}' "$raw")
            ;;
        *)
            # Needs GNU time, which some distributions package separately.
            /usr/bin/time -f 'bench %e %U %S %M' "$bin/payments-engine" --threads "$threads" \
                "$input" 2>"$raw" >"$output" || failed
            used=$(awk '/^bench /{print $2, $3+$4, $5*1024}' "$raw")
            ;;
    esac
    echo "$rows $bytes $threads $used" >>"$results"
}

for rows in "$@"; do
    input="samples/$rows.csv"
    "$bin/examples/generate" "$rows" >"$input"
    bytes=$(($(wc -c <"$input")))
    "$bin/payments-engine" "$input" >"samples/$rows.accounts.csv" 2>/dev/null
    run=0
    # Thread counts take turns, so a busy moment does not hit only one of them.
    while [ "$run" -lt "$runs" ]; do
        for threads in $thread_counts; do
            measure "$rows" "$bytes" "$threads" "$input" samples/threaded.csv
            cmp -s samples/threaded.csv "samples/$rows.accounts.csv" || {
                echo "error: $threads threads gave different accounts for $input" >&2
                exit 1
            }
        done
        run=$((run + 1))
    done
done

case "$(uname)" in
    Darwin) machine="$(sysctl -n machdep.cpu.brand_string), $(sysctl -n hw.ncpu) cores" ;;
    *) machine="$(uname -sm), $(nproc) cores" ;;
esac

awk -v runs="$runs" -v machine="$machine" '
    function median(list, n,    v, i, j, t) {
        split(list, v, " ")
        for (i = 2; i <= n; i++)
            for (j = i; j > 1 && v[j - 1] + 0 > v[j] + 0; j--) { t = v[j]; v[j] = v[j - 1]; v[j - 1] = t }
        return n % 2 ? v[(n + 1) / 2] : (v[n / 2] + v[n / 2 + 1]) / 2
    }
    function per(a, b, format) { return b > 0 ? sprintf(format, a / b) : "n/a" }
    {
        key = $1 " " $3
        if (!(key in count)) { order[++keys] = key; size[$1] = $2 }
        count[key]++
        time[key] = time[key] " " $4
        cpu[key] = cpu[key] " " $5
        if ($6 > peak[key]) peak[key] = $6
    }
    END {
        print "# Benchmark results\n"
        print "Written by `scripts/bench.sh`. Run it again to replace this file.\n"
        print "- Machine: " machine
        print "- Time and CPU time are the median of " runs " runs, memory is the highest peak."
        print "- One thread is the single-threaded version. The others are the multithreaded"
        print "  version, which also has a thread that only reads the file."
        print "- CPU time adds up the work of all cores. Cores used is CPU time divided by time."
        print "- Every run gave the same accounts as the single-threaded version."
        for (i = 1; i <= keys; i++) {
            key = order[i]; split(key, part, " "); rows = part[1]; threads = part[2]
            t = median(time[key], count[key]); c = median(cpu[key], count[key])
            base = rows " 1"
            t1 = median(time[base], count[base]); c1 = median(cpu[base], count[base])
            if (rows != shown) {
                printf "\n## %d rows, %.1f MB\n\n", rows, size[rows] / 1e6
                print "| Threads | Time | Speedup | Million rows/s | CPU time | Cores used | Peak memory |"
                print "| ---: | ---: | ---: | ---: | ---: | ---: | ---: |"
                shown = rows; best = 0
            }
            printf "| %d | %.2f s | %s | %s | %.2f s | %s | %.0f MB |\n", threads, t,
                per(t1, t, "%.1fx"), per(rows / 1e6, t, "%.1f"), c, per(c, t, "%.1f"), peak[key] / 1e6
            if (threads > 1 && (!best || t < best)) {
                best = t
                summary[rows] = sprintf("- %d rows: %d threads were fastest, at %.2f s instead of %.2f s (%s).\n  CPU time went from %.2f s to %.2f s and peak memory from %.0f MB to %.0f MB.",
                    rows, threads, t, t1, per(t1, t, "%.1fx"), c1, c, peak[base] / 1e6, peak[key] / 1e6)
            }
            if (rows != last) { sizes[++n] = rows; last = rows }
        }
        print "\n## Summary\n"
        for (i = 1; i <= n; i++) if (sizes[i] in summary) print summary[sizes[i]]
        print "\nWhat the numbers do not show:\n"
        print "- The multithreaded version keeps several cores busy at once. On a machine that"
        print "  is already busy with other files, the speedup would be smaller."
        print "- It is more code, and it can miss a deposit ID that two clients share."
        print "- Neither version reduces the memory needed to remember deposits."
    }' "$results" >"$report.tmp"
mv "$report.tmp" "$report"
cat "$report"
