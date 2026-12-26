#!/bin/zsh
# What a visible Pond costs in processor time: at rest, and while a big folder crosses.
#   cargo build --release -p pond-app && scripts/cpu.sh [target/release/pond]
# Its window shows over the others for about 12 seconds each time, without taking the focus.
set -e
exe=${1:-${0:h}/../target/release/pond}
spent() { ps -o cputime= -p $1 | awk -F'[:.]' '{ print ($1 * 60 + $2) * 100 + $3 }' }
for scene settle in three 9 folder 4; do
  POND_DEMO=$scene POND_ASIDE=1 $exe & pid=$!
  trap "kill $pid 2>/dev/null" EXIT
  sleep $settle
  before=$(spent $pid); sleep 6; after=$(spent $pid)
  printf '%s: %.1f%% of one processor, %d MB\n' $scene $(( (after - before) / 6.0 )) $(( $(ps -o rss= -p $pid) / 1024 ))
  kill $pid; wait $pid 2>/dev/null || true
done
