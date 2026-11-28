#!/usr/bin/env bash
# Run the Docker integration suite and the E2E demonstration against each
# Docker context given (default: the current context), one engine at a time.
#
#   scripts/it-engines.sh desktop-linux orbstack colima
#
# Each engine must be running. The suites create and remove only
# `forvi-it-<pid>-*` Compose projects.
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "$#" -eq 0 ]; then
  set -- "$(docker context show)"
fi

cargo build --quiet --tests
failed=()
for ctx in "$@"; do
  engine=$(DOCKER_CONTEXT="$ctx" docker version --format '{{.Server.Platform.Name}} {{.Server.Version}}' 2>/dev/null) || {
    echo "== $ctx: engine not reachable" >&2
    failed+=("$ctx")
    continue
  }
  echo "== $ctx: $engine"
  if DOCKER_CONTEXT="$ctx" FORVI_IT_DOCKER=1 FORVI_E2E=1 \
    cargo test --quiet --test it_docker --test e2e_demo -- --test-threads=1 --nocapture; then
    echo "== $ctx: pass"
  else
    echo "== $ctx: FAIL" >&2
    failed+=("$ctx")
  fi
done

if [ "${#failed[@]}" -gt 0 ]; then
  echo "failed: ${failed[*]}" >&2
  exit 1
fi
