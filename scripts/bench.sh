#!/bin/bash
# Reproducible end-to-end benchmark (testing.md §8).
#   scripts/bench.sh                    # 10 worktrees, 30 listeners, no Docker checks
#   FORVI_BENCH_DOCKER=1 scripts/bench.sh   # + 30 disposable containers (forvi-bench-*)
#   FORVI_BIN=/path/to/forvi scripts/bench.sh  # measure a prebuilt binary (no Rust needed)
# Uses hyperfine when installed; otherwise a Perl high-resolution timer.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
if [ -n "${FORVI_BIN:-}" ]; then
  BIN="$FORVI_BIN"
else
  cargo build --release --locked --manifest-path "$ROOT/Cargo.toml" >/dev/null
  BIN="$ROOT/target/release/forvi"
fi
RUNS="${RUNS:-30}"
WORK="$(mktemp -d)"
PIDS=()
PROJECTS=()
cleanup() {
  for p in "${PIDS[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null || true; done; wait 2>/dev/null || true
  for p in "${PROJECTS[@]:-}"; do
    case "$p" in forvi-bench-*) (cd /tmp && docker compose -p "$p" down --timeout 1 >/dev/null 2>&1) || true;; esac
  done
  rm -rf "$WORK"
}
trap cleanup EXIT

measure() { # name, command...
  local name="$1"; shift
  if command -v hyperfine >/dev/null; then
    hyperfine -N --warmup 5 --runs "$RUNS" --export-json "$WORK/$name.json" "$*" >/dev/null
    perl -MJSON::PP -e 'my $d=decode_json(do{local $/;<STDIN>})->{results}[0]{times}; my @t=sort{$a<=>$b}@$d; printf "%-28s p50 %7.1f ms  p95 %7.1f ms\n", $ARGV[0], 1000*$t[int(@t*0.5)], 1000*$t[int((@t-1)*0.95)]' "$name" < "$WORK/$name.json"
  else
    perl -MTime::HiRes=time -e '
      my ($name, $runs, @cmd) = @ARGV; my @t;
      for my $i (1..($runs+5)) { my $s=time; system(join(" ", map {"\x27$_\x27"} @cmd) . " >/dev/null 2>&1"); push @t, time-$s if $i>5 }
      @t = sort { $a <=> $b } @t;
      printf "%-28s p50 %7.1f ms  p95 %7.1f ms\n", $name, 1000*$t[int(@t*0.5)], 1000*$t[int((@t-1)*0.95)]' "$name" "$RUNS" "$@"
  fi
}

APP="$WORK/app"; mkdir -p "$APP"; cd "$APP"
git init -q -b main && git -c user.name=b -c user.email=b@b commit -q --allow-empty -m init
cat > .forvi.toml <<T
version = 1
[[ports]]
name = "web"
env = "PORT"
[[ports]]
name = "api"
env = "API_PORT"
[[ports]]
name = "admin"
env = "ADMIN_PORT"
[database]
env = "DATABASE_URL"
T
[ "${FORVI_BENCH_DOCKER:-}" = 1 ] && printf '[compose]\n' >> .forvi.toml
BASE=$((40000 + RANDOM % 10000))
for i in $(seq 0 9); do
  if [ "$i" = 0 ]; then D="$APP"; else D="$WORK/app.w$i"; git worktree add -q -b "w$i" "$D"; fi
  p1=$((BASE + i*3)); p2=$((p1+1)); p3=$((p1+2))
  printf 'PORT=%s\nAPI_PORT=%s\nADMIN_PORT=%s\nDATABASE_URL=postgres://u:p@localhost:5432/db%s\nCOMPOSE_PROJECT_NAME=forvi-bench-%s-w%s\n' "$p1" "$p2" "$p3" "$i" "$$" "$i" > "$D/.env"
  for p in $p1 $p2 $p3; do (cd "$D" && exec /usr/bin/nc -lk 127.0.0.1 "$p") >/dev/null 2>&1 & PIDS+=($!); done
  if [ "${FORVI_BENCH_DOCKER:-}" = 1 ]; then
    # network_mode none: no Compose network per project (avoids exhausting address pools)
    printf 'services:\n  a: {image: "busybox:latest", command: ["sleep","600"], network_mode: none}\n  b: {image: "busybox:latest", command: ["sleep","600"], network_mode: none}\n  c: {image: "busybox:latest", command: ["sleep","600"], network_mode: none}\n' > "$D/compose.yaml"
    PROJECTS+=("forvi-bench-$$-w$i")
    (cd "$D" && docker compose -p "forvi-bench-$$-w$i" up -d --quiet-pull >/dev/null 2>&1)
  fi
done
sleep 1

echo "host: $(sysctl -n machdep.cpu.brand_string), $(sw_vers -productVersion), $(( $(sysctl -n hw.memsize) / 1073741824 )) GB"
echo "listeners on host: $(/usr/sbin/netstat -an -p tcp | grep -c LISTEN), established sockets: $(/usr/sbin/netstat -an -p tcp | grep -c ESTABLISHED)"
measure "startup (--help)" "$BIN" --help
measure "scan" "$BIN" doctor --json
/usr/bin/time -l "$BIN" doctor --json 2>"$WORK/time.txt" >/dev/null || true
echo "peak RSS: $(awk '/maximum resident set size/ {printf "%.1f MiB", $1/1048576}' "$WORK/time.txt")"
echo "exit status of scan: $("$BIN" doctor --json >/dev/null 2>&1; echo $?)"
echo "binary: $(stat -f %z "$BIN") bytes (stripped release), $("$BIN" --version)"
