#!/usr/bin/env bash
# A private MariaDB with the PEQ dump, and a server folder that points at it, for the bot scenarios of
# this crate on Linux. It is what .github/workflows/acceptance.yml sets up, for a machine without Docker.
#
#   crates/eq-bot/acceptance-db.sh [dir]        (default dir: target/acceptance)
#
# Needs mariadb-server, curl and unzip installed (apt-get install -y mariadb-server unzip). The first
# run downloads the dump (34 MB) and loads it (about a minute); a later run only starts the server if
# it is not running. PEQ_DUMP names a dump zip that is already on the machine, PEQ_PORT the TCP port
# (default 33306). Stop the server with: mariadb-admin --socket=<dir>/db.sock -uroot shutdown
set -euo pipefail

dir=$(realpath -m "${1:-target/acceptance}")
port=${PEQ_PORT:-33306}
sock=$dir/db.sock
mkdir -p "$dir/server"

zip=${PEQ_DUMP:-$dir/peq-dump.zip}
if [ ! -s "$zip" ]; then
  # the same dump upstream's dev container loads (.devcontainer/Makefile, inject-mariadb)
  curl -fsSL --retry 3 https://db.eqemu.dev/latest -o "$zip"
fi

if [ ! -d "$dir/db/mysql" ]; then
  mariadb-install-db --no-defaults --user="$(id -un)" --datadir="$dir/db" > "$dir/install.log" 2>&1
fi
if ! mariadb-admin --socket="$sock" -uroot ping > /dev/null 2>&1; then
  mariadbd --no-defaults --user="$(id -un)" --datadir="$dir/db" --port="$port" \
    --bind-address=127.0.0.1 --socket="$sock" > "$dir/mariadbd.log" 2>&1 &
  for _ in $(seq 60); do
    mariadb-admin --socket="$sock" -uroot ping > /dev/null 2>&1 && break
    sleep 1
  done
  mariadb-admin --socket="$sock" -uroot ping > /dev/null
fi

sql() { mariadb --socket="$sock" -uroot "$@"; }
if [ "$(sql -N -e "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = 'peq'")" -lt 200 ]; then
  sql -e "CREATE DATABASE IF NOT EXISTS peq;
          CREATE USER IF NOT EXISTS 'eqemu'@'127.0.0.1' IDENTIFIED BY 'eqemu';
          GRANT ALL PRIVILEGES ON peq.* TO 'eqemu'@'127.0.0.1'"
  rm -rf "$dir/dump"
  unzip -q -o "$zip" -d "$dir/dump"
  # the files name each other by relative path, so they are loaded from inside their folder
  (cd "$dir/dump/peq-dump" && ls create_tables_*.sql | grep -v queryserv |
    xargs -P 4 -I {} mariadb --socket="$sock" -uroot peq -e "source {}")
  rm -rf "$dir/dump"
fi
sql peq -e "SELECT COUNT(*) AS tables FROM information_schema.tables WHERE table_schema = 'peq';
            SELECT version AS db_version FROM db_version"

# queryserv reads its own section (`qsdatabase`): without it its test finds no database (and, with
# EQEMU_SERVER_DIR set, fails); here it is the same database
db='{"host": "127.0.0.1", "port": "'"$port"'", "username": "eqemu", "password": "eqemu", "db": "peq"}'
echo '{"server": {"database": '"$db"', "qsdatabase": '"$db"'}}' > "$dir/server/eqemu_config.json"
echo
echo "EQEMU_SERVER_DIR=$dir/server EQEMU_REQUIRE_SERVER=1 cargo test -p eq-bot --test full_flow --test coverage --no-fail-fast"
