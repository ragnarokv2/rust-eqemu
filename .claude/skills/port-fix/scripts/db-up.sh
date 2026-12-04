#!/usr/bin/env bash
# Starts a private MariaDB with the PEQ dump (as .github/workflows/acceptance.yml loads it) and prints the
# EQEMU_SERVER_DIR the database tests read. Idempotent: a running, loaded database is left as it is.
# EQ_DB_DIR (default ~/.cache/eqemu-db) holds the data, the dump and the server folder; EQ_DB_PORT (33306);
# PEQ_DUMP a peq-dump.zip to use instead of downloading one.
set -euo pipefail
D=${EQ_DB_DIR:-$HOME/.cache/eqemu-db}
PORT=${EQ_DB_PORT:-33306}
SOCK=$D/data/my.sock
REPO=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
q() { mysql -S "$SOCK" -uroot "$@"; }

mkdir -p "$D/server"
if ! q -e "select 1" >/dev/null 2>&1; then
  command -v mariadbd >/dev/null || { apt-get update -qq && apt-get install -y -qq mariadb-server >/dev/null; }
  if [ ! -d "$D/data/mysql" ]; then
    mariadb-install-db --no-defaults --user=root --datadir="$D/data" >/dev/null
  fi
  rm -f "$SOCK" "$D/data/db.pid"
  (setsid mariadbd --no-defaults --user=root --datadir="$D/data" --socket="$SOCK" --port="$PORT" \
    --bind-address=127.0.0.1 --pid-file="$D/data/db.pid" >"$D/mariadb.log" 2>&1 &)
  for _ in $(seq 1 60); do q -e "select 1" >/dev/null 2>&1 && break; sleep 1; done
  q -e "select 1" >/dev/null || { tail -5 "$D/mariadb.log"; echo "db-up: MariaDB did not start" >&2; exit 1; }
fi

if ! q -e "select 1 from peq.npc_types limit 1" >/dev/null 2>&1; then
  # PEQ_DUMP: a dump already on disk; else db.eqemu.dev (an allowed host of the environment)
  if [ ! -f "$D/peq-dump.zip" ]; then
    if [ -n "${PEQ_DUMP:-}" ]; then cp "$PEQ_DUMP" "$D/peq-dump.zip"
    else curl -fsSL --retry 3 https://db.eqemu.dev/latest -o "$D/peq-dump.zip"; fi
  fi
  rm -rf "$D/dump" && unzip -q -o "$D/peq-dump.zip" -d "$D/dump"
  q -e "create database if not exists peq"
  (cd "$D/dump/peq-dump" && ls create_tables_*.sql | grep -v queryserv |
    xargs -P 4 -I {} mysql -S "$SOCK" -uroot peq -e "source {}")
  q peq < "$REPO/.github/acceptance-characters.sql"
fi
# per host: mariadb-install-db's anonymous ''@'localhost' would otherwise win over 'eq'@'%'
for h in localhost 127.0.0.1 %; do
  q -e "create user if not exists 'eq'@'$h' identified by 'eqpass'; grant all on *.* to 'eq'@'$h'"
done
# the tests skip, and pass, when they cannot log in: prove the login they use
mysql -h127.0.0.1 -P"$PORT" -ueq -peqpass -e "select 1 from peq.npc_types limit 1" >/dev/null ||
  { echo "db-up: the tests' login (eq@127.0.0.1:$PORT) fails" >&2; exit 1; }

db='{"host": "127.0.0.1", "port": "'$PORT'", "username": "eq", "password": "eqpass", "db": "peq"}'
echo '{"server": {"database": '"$db"', "qsdatabase": '"$db"'}}' >"$D/server/eqemu_config.json"
echo '{"database": {"host": "127.0.0.1", "port": '"$PORT"', "user": "eq", "password": "eqpass", "db": "peq"}}' >"$D/server/login.json"
echo "$D/server"
