#!/usr/bin/env bash
# Starts throwaway databases in a temporary folder, runs the tests, removes them.
# Usage: scripts/test.sh [postgres|mysql|mariadb|sqlite|mongo|connect]   (all by default)
# `connect` tests SSL and SSH, with a throwaway SSH server and certificates.
# MySQL and MariaDB don't have to be on the PATH, where only one of them fits.
set -euo pipefail
cd "$(dirname "$0")/.."
# PostgreSQL on macOS refuses to start without a locale.
export LC_ALL="${LC_ALL:-en_US.UTF-8}"
what="${1:-all}"
dir="$(mktemp -d)"
mongo_pid=""
ssh_pids=()
mysql_pids=()

cleanup() {
  [ -f "$dir/pg/postmaster.pid" ] && pg_ctl -D "$dir/pg" -m immediate stop >/dev/null 2>&1 || true
  if [ -n "$mongo_pid" ]; then kill "$mongo_pid" 2>/dev/null || true; wait "$mongo_pid" 2>/dev/null || true; fi
  for pid in ${mysql_pids[@]+"${mysql_pids[@]}"}; do kill -9 "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; done
  for pid in ${ssh_pids[@]+"${ssh_pids[@]}"}; do kill "$pid" 2>/dev/null || true; done
  rm -rf "$dir"
}
trap cleanup EXIT

free_port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])'; }

# Finds a program of MySQL or MariaDB, for example `mysql_tool mariadb mariadbd`.
mysql_tool() {
  local base; base="$(brew --prefix "$1" 2>/dev/null || true)"
  for file in "$base/bin/$2" "$(command -v "$2" || true)" "/usr/sbin/$2"; do
    [ -x "$file" ] && { echo "$file"; return; }
  done
  echo "$1 is not installed" >&2; exit 1
}

# Starts one of them in its own folder, and sets `mysql_url`. More settings can follow.
start_mysql() {
  local kind="$1" data="$dir/$1" log="$dir/$1.log" tmp="$dir/$1.tmp" port server; shift
  # In a shared one, two servers can get in each other's way.
  mkdir "$tmp"
  port="$(free_port)"
  if [ "$kind" = mysql ]; then
    server="$(mysql_tool mysql mysqld)"
    "$server" --no-defaults --initialize-insecure --tmpdir="$tmp" --datadir="$data" >"$log" 2>&1 || { cat "$log" >&2; exit 1; }
    set -- --mysqlx=OFF "$@"
  else
    server="$(mysql_tool mariadb mariadbd)"
    "$(mysql_tool mariadb mariadb-install-db)" --no-defaults --auth-root-authentication-method=normal \
      --skip-test-db --tmpdir="$tmp" --datadir="$data" >"$log" 2>&1 || { cat "$log" >&2; exit 1; }
  fi
  "$server" --no-defaults --datadir="$data" --port="$port" --bind-address=127.0.0.1 --socket="$data/s" \
    --pid-file="$data/pid" --innodb-flush-log-at-trx-commit=0 --tmpdir="$tmp" "$@" >>"$log" 2>&1 &
  mysql_pids+=($!)
  for _ in $(seq 150); do
    python3 -c "import socket; socket.create_connection(('127.0.0.1', $port), 1)" 2>/dev/null && break
    sleep 0.2
  done
  mysql_url="mysql://root@127.0.0.1:$port"
}

if [ "$what" = mysql ] || [ "$what" = mariadb ]; then
  start_mysql "$what"
  PAIRBASE_TEST_MYSQL="$mysql_url" cargo test -p pairbase-core --test mysql
  exit
elif [ "$what" = sqlite ]; then
  cargo test -p pairbase-core --test sqlite
  exit
elif [ "$what" = all ]; then
  cargo test -p pairbase-core --no-run
  "$0" sqlite; "$0" mysql; "$0" mariadb
fi

tests=()
if [ "$what" != mongo ]; then
  command -v initdb >/dev/null || { echo "PostgreSQL is not installed" >&2; exit 1; }
  port="$(free_port)"
  initdb -D "$dir/pg" -U pairbase --auth=trust --no-sync -E UTF8 >/dev/null
  pg_ctl -D "$dir/pg" -l "$dir/pg.log" -w \
    -o "-p $port -c listen_addresses=127.0.0.1 -c unix_socket_directories='' -c fsync=off" start >/dev/null
  export PAIRBASE_TEST_POSTGRES="postgres://pairbase@127.0.0.1:$port"
  [ "$what" = connect ] || tests+=(--test postgres)
fi
if [ "$what" = all ] || [ "$what" = connect ]; then
  # Certificates: a CA, a server certificate for "localhost" only, a client one.
  certs="$dir/certs"; mkdir "$certs"
  ec=(-newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes)
  {
    openssl req -x509 "${ec[@]}" -days 2 -subj "/CN=Pairbase test CA" -keyout "$certs/ca.key" -out "$certs/ca.crt"
    printf 'subjectAltName=DNS:localhost\nbasicConstraints=CA:FALSE\n' >"$certs/server.ext"
    printf 'basicConstraints=CA:FALSE\n' >"$certs/client.ext"
    for who in server client; do
      name=localhost; [ "$who" = server ] || name=certified
      openssl req "${ec[@]}" -subj "/CN=$name" -keyout "$certs/$who.key" -out "$certs/$who.csr"
      openssl x509 -req -in "$certs/$who.csr" -CA "$certs/ca.crt" -CAkey "$certs/ca.key" -CAcreateserial \
        -days 2 -extfile "$certs/$who.ext" -out "$certs/$who.crt"
    done
  } >"$dir/openssl.log" 2>&1 || { cat "$dir/openssl.log" >&2; exit 1; }

  # PostgreSQL users that can only sign in with a password or a certificate.
  psql=(psql -X -q -v ON_ERROR_STOP=1 "$PAIRBASE_TEST_POSTGRES/postgres")
  "${psql[@]}" -c "SET password_encryption='scram-sha-256'" -c "CREATE USER locked PASSWORD 'p@ss/word'" \
    -c "CREATE USER certified" -c "CREATE DATABASE connect" \
    -c "ALTER SYSTEM SET ssl_cert_file='$certs/server.crt'" -c "ALTER SYSTEM SET ssl_key_file='$certs/server.key'" \
    -c "ALTER SYSTEM SET ssl_ca_file='$certs/ca.crt'" -c "ALTER SYSTEM SET ssl=on"
  { printf 'host all locked all scram-sha-256\nhostssl all certified all cert\nhost all certified all reject\n'
    cat "$dir/pg/pg_hba.conf"; } >"$dir/hba" && cat "$dir/hba" >"$dir/pg/pg_hba.conf"
  pg_ctl -D "$dir/pg" reload >/dev/null

  # An SSH server that knows two keys, one of them with a passphrase.
  ssh="$dir/ssh"; mkdir -m 700 "$ssh"
  for key in host host_rsa plain locked rsa stranger agent; do
    type=ed25519; case "$key" in *rsa) type=rsa ;; esac
    pass=""; [ "$key" != locked ] || pass="open sesame"
    ssh-keygen -q -t "$type" -N "$pass" -C "$key" -f "$ssh/$key"
  done
  cat "$ssh"/{plain,locked,rsa,agent}.pub >"$ssh/authorized_keys"
  ssh_port="$(free_port)"
  cat >"$ssh/config" <<EOF
Port $ssh_port
ListenAddress 127.0.0.1
HostKey "$ssh/host"
HostKey "$ssh/host_rsa"
AuthorizedKeysFile "$ssh/authorized_keys"
PidFile none
StrictModes no
UsePAM no
PasswordAuthentication no
KbdInteractiveAuthentication no
MaxStartups 100
EOF
  # Newer servers block an address after failed sign-ins, which some tests make on purpose.
  echo "PerSourcePenalties no" >>"$ssh/config"
  /usr/sbin/sshd -t -f "$ssh/config" 2>/dev/null || sed -i.bak '$d' "$ssh/config"
  /usr/sbin/sshd -D -f "$ssh/config" -E "$ssh/log" & ssh_pids+=($!)
  ssh-agent -D -a "$ssh/agent.sock" >/dev/null & ssh_pids+=($!)
  for _ in $(seq 50); do [ -S "$ssh/agent.sock" ] && break; sleep 0.1; done
  SSH_AUTH_SOCK="$ssh/agent.sock" ssh-add -q "$ssh/agent"
  # MySQL and MariaDB, with the same certificates and the same kinds of users.
  secure=("--ssl-ca=$certs/ca.crt" "--ssl-cert=$certs/server.crt" "--ssl-key=$certs/server.key")
  urls=()
  for kind in mysql mariadb; do
    start_mysql "$kind" "${secure[@]}"
    "$(mysql_tool "$kind" "$kind")" --no-defaults -h127.0.0.1 -P"${mysql_url##*:}" -uroot -e "
      CREATE USER locked@'%' IDENTIFIED BY 'p@ss/word'; CREATE USER certified@'%' REQUIRE X509;
      GRANT SELECT ON mysql.* TO locked@'%', certified@'%'" 2>>"$dir/$kind.log"
    urls+=("${mysql_url/127.0.0.1/localhost}")
  done
  export PAIRBASE_TEST_MYSQL_SSL="${urls[*]}"
  export PAIRBASE_TEST_DIR="$dir" PAIRBASE_TEST_SSH="$(id -un)@127.0.0.1:$ssh_port"
  tests+=(--test connect)
fi
if [ "$what" = all ] || [ "$what" = mongo ]; then
  mongod="${MONGOD:-$(command -v mongod || true)}"
  [ -n "$mongod" ] || { echo "MongoDB is not installed; set MONGOD to the path of mongod" >&2; exit 1; }
  port="$(free_port)"
  mkdir "$dir/mongo"
  "$mongod" --dbpath "$dir/mongo" --port "$port" --bind_ip 127.0.0.1 --replSet pairbase \
    --nounixsocket --logpath "$dir/mongo.log" >/dev/null &
  mongo_pid=$!
  export PAIRBASE_TEST_MONGO="mongodb://127.0.0.1:$port"
  tests+=(--test mongo)
fi
if [ "$what" = all ]; then
  if command -v node >/dev/null; then node --test crates/pairbase-app/tests/*.test.mjs
  else echo "Node.js is not installed, so the SQL suggestions and Mermaid diagrams are not tested" >&2; fi
fi
cargo test -p pairbase-core "${tests[@]}"
if [ "$what" = all ] || [ "$what" = postgres ]; then
  psql -X -q -v ON_ERROR_STOP=1 "$PAIRBASE_TEST_POSTGRES/postgres" \
    -c "CREATE TABLE app_test (id int PRIMARY KEY, name text)" \
    -c "INSERT INTO app_test VALUES (1, 'a,\"b\"'), (2, NULL)" \
    -c "CREATE TABLE app_undo (id int PRIMARY KEY, name text)" -c "INSERT INTO app_undo VALUES (1, 'Old')" \
    -c "CREATE TABLE app_erase (id int PRIMARY KEY, name text)" -c "INSERT INTO app_erase VALUES (1, 'Old')" \
    -c "CREATE TABLE app_ai_read (id int PRIMARY KEY, name text, big text)" \
    -c "INSERT INTO app_ai_read SELECT n, 'Row ' || n, repeat('x', 50000) FROM generate_series(1, 300) n" \
    -c "CREATE TABLE app_ai_ask (id int PRIMARY KEY, name text)" \
    -c "INSERT INTO app_ai_ask SELECT n, 'Old' FROM generate_series(0, 99) n" \
    -c "CREATE TABLE app_ai_pile (id int PRIMARY KEY)" \
    -c "INSERT INTO app_ai_pile SELECT generate_series(0, 99)" \
    -c "CREATE USER app_viewer" -c "GRANT SELECT ON app_undo TO app_viewer"
  psql -X -q -v ON_ERROR_STOP=1 "$PAIRBASE_TEST_POSTGRES/postgres" -c 'CREATE DATABASE "other/one"'
  psql -X -q -v ON_ERROR_STOP=1 "$PAIRBASE_TEST_POSTGRES/other%2Fone" \
    -c "CREATE TABLE only_here (id int PRIMARY KEY, name text)" -c "INSERT INTO only_here VALUES (1, 'Old')"
  cargo test -p pairbase-app -- --include-ignored
fi
