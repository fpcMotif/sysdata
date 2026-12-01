#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/build/sysdata"
MODE="${1:-bench}"

inspect_pid() {
  local pid="$1"
  local label="$2"
  local rss_kb
  rss_kb="$(ps -o rss= -p "$pid" 2>/dev/null | tr -d ' ' || echo 0)"
  local rss_mb
  rss_mb="$(awk "BEGIN { printf \"%.1f MB\", $rss_kb / 1024 }")"
  local vm
  vm="$(vmmap -summary "$pid" 2>/dev/null || true)"
  local fp
  fp="$(printf "%s\n" "$vm" | awk -F: '/^Physical footprint:/ { gsub(/^[ \t]+/, "", $2); print $2; exit }')"
  local peak
  peak="$(printf "%s\n" "$vm" | awk -F: '/^Physical footprint \(peak\):/ { gsub(/^[ \t]+/, "", $2); print $2; exit }')"
  local untagged
  untagged="$(printf "%s\n" "$vm" | awk '/^Untagged / { print $3 " (" $NF " regions)"; exit }')"
  local pagetables
  pagetables="$(printf "%s\n" "$vm" | awk '/^page table in kernel/ { print $6; exit }')"
  printf "%-18s  %-12s  %-12s  %-12s  %-22s  %-10s\n" \
    "$label" "${fp:-n/a}" "${peak:-n/a}" "$rss_mb" "${untagged:-0K (0 regions)}" "${pagetables:-n/a}"
}

to_mb() {
  local val="$1"
  awk -v v="$val" 'BEGIN {
    if (v ~ /G$/) { sub(/G$/, "", v); printf "%.1f", v * 1024 }
    else if (v ~ /M$/) { sub(/M$/, "", v); printf "%.1f", v + 0 }
    else if (v ~ /K$/) { sub(/K$/, "", v); printf "%.1f", v / 1024 }
    else { printf "0.0" }
  }'
}

run_bench() {
  if [[ ! -x "$BIN" ]]; then
    "$ROOT/build.sh"
  fi
  printf "%-18s  %-12s  %-12s  %-12s  %-22s  %-10s\n" \
    "MODE" "FOOTPRINT" "PEAK" "RSS" "UNTAGGED SLABS" "PAGETABLES"
  local fix_out
  fix_out="$("$BIN" --fixture --mem)"
  local fix_fp fix_peak fix_rss
  fix_fp="$(printf "%s\n" "$fix_out" | sed -n 's/.*footprint=\([0-9.]* MB\).*/\1/p')"
  fix_peak="$(printf "%s\n" "$fix_out" | sed -n 's/.*peak=\([0-9.]* MB\).*/\1/p')"
  fix_rss="$(printf "%s\n" "$fix_out" | sed -n 's/.*rss=\([0-9.]* MB\).*/\1/p')"
  printf "%-18s  %-12s  %-12s  %-12s  %-22s  %-10s\n" \
    "cli (--fixture)" "$fix_fp" "$fix_peak" "$fix_rss" "-" "-"

  local cli_out
  cli_out="$("$BIN" --mem)"
  local cli_fp cli_peak cli_rss
  cli_fp="$(printf "%s\n" "$cli_out" | sed -n 's/.*footprint=\([0-9.]* MB\).*/\1/p')"
  cli_peak="$(printf "%s\n" "$cli_out" | sed -n 's/.*peak=\([0-9.]* MB\).*/\1/p')"
  cli_rss="$(printf "%s\n" "$cli_out" | sed -n 's/.*rss=\([0-9.]* MB\).*/\1/p')"
  printf "%-18s  %-12s  %-12s  %-12s  %-22s  %-10s\n" \
    "cli (--mem)" "$cli_fp" "$cli_peak" "$cli_rss" "-" "-"

  "$BIN" >/dev/null 2>&1 &
  local mpid=$!
  sleep 4
  local menu_line
  menu_line="$(inspect_pid "$mpid" "menubar (settled)")"
  printf "%s\n" "$menu_line"
  kill "$mpid" 2>/dev/null || true
  wait "$mpid" 2>/dev/null || true

  "$BIN" --window >/dev/null 2>&1 &
  local wpid=$!
  sleep 4
  local win_line
  win_line="$(inspect_pid "$wpid" "window (settled)")"
  printf "%s\n" "$win_line"
  kill "$wpid" 2>/dev/null || true
  wait "$wpid" 2>/dev/null || true

  local cli_num menu_fp_raw menu_num win_fp_raw win_num
  cli_num="$(printf "%s" "$cli_fp" | awk '{print $1}')"
  menu_fp_raw="$(printf "%s" "$menu_line" | awk '{print $3}')"
  menu_num="$(to_mb "$menu_fp_raw")"
  win_fp_raw="$(printf "%s" "$win_line" | awk '{print $3}')"
  win_num="$(to_mb "$win_fp_raw")"

  awk -v c="$cli_num" -v m="$menu_num" -v w="$win_num" 'BEGIN {
    bad = 0
    if (c > 18.0) { printf "FAIL: CLI footprint %.1f MB exceeds 18.0 MB budget\n", c; bad = 1 }
    if (m > 35.0) { printf "FAIL: Menu bar footprint %.1f MB exceeds 35.0 MB budget\n", m; bad = 1 }
    if (w > 85.0) { printf "FAIL: Window footprint %.1f MB exceeds 85.0 MB budget\n", w; bad = 1 }
    if (!bad) printf "PASS: all modes within memory budgets (CLI <= 18 MB, Menu <= 35 MB, Window <= 85 MB)\n"
    exit bad
  }'
}

run_live() {
  printf "%-18s  %-12s  %-12s  %-12s  %-22s  %-10s\n" \
    "PROCESS (PID)" "FOOTPRINT" "PEAK" "RSS" "UNTAGGED SLABS" "PAGETABLES"
  local pids
  pids="$(pgrep -f "sysdata|SysDataMenu" || true)"
  if [[ -z "$pids" ]]; then
    echo "No running sysdata or SysDataMenu process found."
    exit 0
  fi
  for p in $pids; do
    if [[ "$p" == "$$" || "$p" == "$PPID" ]]; then continue; fi
    local comm
    comm="$(ps -o comm= -p "$p" 2>/dev/null | awk -F/ '{print $NF}' || true)"
    if [[ "$comm" != "sysdata" && "$comm" != "SysDataMenu" ]]; then continue; fi
    inspect_pid "$p" "${comm} (${p})"
  done
}

run_watch() {
  local interval="${2:-2}"
  printf "%-18s  %-12s  %-12s  %-12s  %-22s  %-10s\n" \
    "TIME / PID" "FOOTPRINT" "PEAK" "RSS" "UNTAGGED SLABS" "PAGETABLES"
  while true; do
    local pids
    pids="$(pgrep -x "sysdata" || true)"
    local ts
    ts="$(date +%H:%M:%S)"
    if [[ -z "$pids" ]]; then
      printf "%s  waiting for sysdata process...\n" "$ts"
    else
      for p in $pids; do
        inspect_pid "$p" "${ts} (${p})"
      done
    fi
    sleep "$interval"
  done
}

case "$MODE" in
  bench) run_bench ;;
  live) run_live ;;
  watch) run_watch "$@" ;;
  *)
    echo "Usage: scripts/mem-monitor.sh [bench|live|watch [seconds]]"
    exit 1
    ;;
esac
