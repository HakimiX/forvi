#!/bin/bash
# Build a real, disposable environment that shows Forvi's main findings.
#
#   scripts/demo.sh up      # create worktrees, listeners and (optionally) a container
#   scripts/demo.sh down    # stop everything and delete the demo directory
#
# FORVI_DEMO_DIR (default /tmp/forvi-demo) holds a repository `shop` with:
#   shop           primary worktree, port 3100, its own database
#   shop.auth      port 3101, DATABASE_URL copied from payments  -> DB_CROSS_WORKTREE
#   shop.payments  a dev server started here holds auth's port   -> PORT_WRONG_OWNER
#   .claude/worktrees/agent-3, removed while its listener and
#   Compose container keep running                                -> ORPHAN_PROCESS, ORPHAN_CONTAINER
# Set FORVI_DEMO_DOCKER=0 to skip the container. Needs git and nc; Docker optional.
set -euo pipefail
DIR="${FORVI_DEMO_DIR:-/tmp/forvi-demo}"
MARK="$DIR/.forvi-demo"
PROJECT="shop-agent-3"

down() {
  [ -e "$DIR" ] || return 0
  [ -f "$MARK" ] || { echo "refusing to delete $DIR: not a demo directory" >&2; exit 1; }
  if [ -f "$DIR/pids" ]; then
    while read -r pid; do kill "$pid" 2>/dev/null || true; done < "$DIR/pids"
  fi
  if command -v docker >/dev/null && docker compose version >/dev/null 2>&1; then
    docker compose -p "$PROJECT" down --timeout 1 >/dev/null 2>&1 || true
  fi
  rm -rf "$DIR"
  echo "demo removed"
}

listen() { # dir port
  (cd "$1" && exec /usr/bin/nc -lk 127.0.0.1 "$2") </dev/null >/dev/null 2>&1 &
  echo $! >> "$DIR/pids"
}

up() {
  down
  mkdir -p "$DIR" && touch "$MARK"
  cd "$DIR"
  git init -q -b main shop && cd shop
  git -c user.name=demo -c user.email=demo@example.invalid commit -q --allow-empty -m init
  printf '.env\n.claude/\n' > .gitignore
  git worktree add -q -b auth ../shop.auth
  git worktree add -q -b payments ../shop.payments
  git worktree add -q -b agent-3 .claude/worktrees/agent-3

  cat > .forvi.toml <<'TOML'
version = 1
env_files = [".env"]
worktree_roots = ["../shop.*"]

[[ports]]
name = "web"
env = "PORT"

[database]
env = "DATABASE_URL"

[compose]
TOML
  env_file() { printf 'PORT=%s\nDATABASE_URL=postgres://app:s3cret@localhost:5432/%s\nCOMPOSE_PROJECT_NAME=%s\n' "$2" "$3" "$4" > "$1/.env"; }
  env_file .                          3100 shop_main     shop-main
  env_file ../shop.auth               3101 shop_payments shop-auth   # copied from payments
  env_file ../shop.payments           3102 shop_payments shop-payments
  env_file .claude/worktrees/agent-3  3103 shop_agent_3  "$PROJECT"

  listen ../shop.payments 3101          # payments' dev server on auth's port
  listen .claude/worktrees/agent-3 3103 # the agent's dev server

  if [ "${FORVI_DEMO_DOCKER:-1}" = 1 ] && command -v docker >/dev/null && docker info >/dev/null 2>&1; then
    printf 'services:\n  db:\n    image: busybox:latest\n    command: ["sleep", "3600"]\n    network_mode: none\n' \
      > .claude/worktrees/agent-3/compose.yaml
    (cd .claude/worktrees/agent-3 && docker compose -p "$PROJECT" up -d --quiet-pull >/dev/null 2>&1)
  fi

  # The agent's worktree is deleted; its processes keep running.
  git worktree remove --force .claude/worktrees/agent-3
  sleep 0.5
  echo "demo ready: cd $DIR/shop && forvi doctor"
}

case "${1:-}" in
  up) up ;;
  down) down ;;
  *) echo "usage: $0 up|down" >&2; exit 2 ;;
esac
