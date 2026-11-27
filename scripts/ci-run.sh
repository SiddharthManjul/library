#!/usr/bin/env bash
# Runs a command for CI. When it fails, the failing test names and panic messages are also written as
# GitHub annotations, which anyone who can see the repository can read; the raw job log needs admin access.
set +e
log="$(mktemp)"
"$@" 2>&1 | tee "$log"
code=${PIPESTATUS[0]}
if [ "$code" -ne 0 ]; then
  echo "::group::failure summary (exit $code)"
  clean="$(sed 's/\x1b\[[0-9;]*[A-Za-z]//g' "$log")"
  echo "$clean" | grep -E "^\s+(FAIL|TIMEOUT|SIGABRT|SIGSEGV|LEAK)|panicked at|^error(\[|:)|Error: " | awk '!seen[$0]++' | head -25 | while IFS= read -r line; do
    echo "::error title=$1 failed::${line//$'\r'/}"
  done
  echo "$clean" | tail -25
  echo "::endgroup::"
fi
exit "$code"
