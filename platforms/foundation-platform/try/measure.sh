# The comparison before a switch over a third of the nation's lands, all synthetic.
set -euo pipefail
nproc; free -m | head -2; df -h / | tail -1
python3 -m venv "$RUNNER_TEMP/venv"
"$RUNNER_TEMP/venv/bin/pip" -q install duckdb==2.0.0
"$RUNNER_TEMP/venv/bin/python" try/rows.py "$RUNNER_TEMP/rows" 12 > "$RUNNER_TEMP/rows.log" 2>&1 &
rows=$!
cargo build --release -p foundation-serving-files --example measure
wait $rows || { cat "$RUNNER_TEMP/rows.log"; exit 1; }
sed 's/^/measured rows: /' "$RUNNER_TEMP/rows.log"
rm -rf target/release/deps target/release/build
df -h / | tail -1
run() { "$@" || { df -h / | tail -1; exit 1; }; }
measure=target/release/examples/measure
rows="$RUNNER_TEMP/rows"; store="$RUNNER_TEMP/store"
run taskset -c 0-3 $measure "$rows" "$store" build 1 0
cp -r "$store/serving/edition.json" "$RUNNER_TEMP/first.json"
run taskset -c 0 $measure "$rows" "$store" switch 1 30
cp "$store/serving/edition.json" "$RUNNER_TEMP/one.json"
cp "$RUNNER_TEMP/first.json" "$store/serving/edition.json"
run taskset -c 0-3 $measure "$rows" "$store" switch 1 30
cp "$RUNNER_TEMP/one.json" "$store/serving/edition.json"
run taskset -c 0-3 $measure "$rows" "$store" build 2 0
run taskset -c 0 $measure "$rows" "$store" switch 2 30
