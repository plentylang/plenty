#!/usr/bin/env bash
# Runs the shop server against PostgreSQL and Redis in Docker and checks its
# answers, its behaviour without Redis or PostgreSQL, and its shutdown.
#
#   examples/shop_server/check.sh [POSTGRES_PACKAGE REDIS_PACKAGE]
#
# The arguments are checkouts of the two client packages; without them, the
# versions in plenty.toml are fetched. Needs Docker, curl and Python 3. PLENTY
# names the compiler (default: plenty).
set -euo pipefail

POSTGRES_IMAGE=postgres:19.0-alpine3.25
REDIS_IMAGE=redis:8.12.2-alpine3.23

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
containers=()
server=
proxy=

finish() {
    [ -z "$server" ] || kill -KILL "$server" 2>/dev/null || true
    [ -z "$proxy" ] || kill -KILL "$proxy" 2>/dev/null || true
    [ "${#containers[@]}" -eq 0 ] || docker rm --force --volumes "${containers[@]}" >/dev/null
    rm -rf "$work"
}
trap finish EXIT

# expect NAME WANTED ACTUAL
expect() {
    if [ "$2" != "$3" ]; then
        printf '%s: expected %q, got %q\n' "$1" "$2" "$3" >&2
        exit 1
    fi
    echo "ok: $1"
}

# request METHOD PATH: the status and the body
request() {
    curl --silent --max-time 10 --request "$1" --write-out '%{http_code}' --output "$work/body" \
        "http://127.0.0.1:$SHOP_PORT/$2"
    printf ' %s' "$(cat "$work/body")"
}

# wait_for COMMAND...
wait_for() {
    local tries=0
    until "$@" >/dev/null 2>&1; do
        tries=$((tries + 1))
        [ "$tries" -lt 300 ] || { echo "gave up: $*" >&2; exit 1; }
        sleep 0.1
    done
}

published() {
    docker port "$1" "$2/tcp" | sed 's/.*://'
}

cp -r "$here/plenty.toml" "$here/src" "$work/"
if [ $# -eq 2 ]; then
    postgres=$(cd "$1" && pwd)
    redis=$(cd "$2" && pwd)
    sed -i "s#^postgres = .*#postgres = { path = \"$postgres\" }#; s#^redis = .*#redis = { path = \"$redis\" }#" "$work/plenty.toml"
fi
(cd "$work" && "${PLENTY:-plenty}" build)

database=$(docker run --detach --publish 127.0.0.1::5432 --env POSTGRES_USER=shop \
    --env POSTGRES_PASSWORD=plenty-test "$POSTGRES_IMAGE")
containers+=("$database")
cache=$(docker run --detach --publish 127.0.0.1::6379 "$REDIS_IMAGE")
containers+=("$cache")
wait_for docker exec "$database" pg_isready --quiet --host 127.0.0.1
wait_for docker exec "$cache" redis-cli ping
docker exec --interactive "$database" psql --quiet --username shop < "$here/schema.sql"

# A proxy between the shop and PostgreSQL. While $work/open exists, it makes
# the answer to COMMIT say that a transaction is open, so the commit succeeds
# but the connection cannot return to the pool. A connection older than
# $work/ended ends at its next request, which $work/lost then counts.
cat > "$work/proxy.py" <<'END'
import os, socket, sys, threading, time

target, flag, ended, lost = int(sys.argv[1]), *sys.argv[2:]
done = b"C\0\0\0\x0bCOMMIT\0Z\0\0\0\x05"

def asked(data, since):
    if os.path.exists(ended) and os.path.getmtime(ended) > since:
        with open(lost, "a") as log:
            print("lost", file=log)
        raise OSError
    return data

def answered(data, since):
    if os.path.exists(flag):
        return data.replace(done + b"I", done + b"T")
    return data

def pump(source, sink, change, since):
    try:
        while data := source.recv(65536):
            sink.sendall(change(data, since))
    except OSError:
        pass
    for end in (source, sink):
        try:
            end.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass

listener = socket.create_server(("127.0.0.1", 0))
print(listener.getsockname()[1], flush=True)
while True:
    client, _ = listener.accept()
    server = socket.create_connection(("127.0.0.1", target))
    since = time.time()
    threading.Thread(target=pump, args=(client, server, asked, since), daemon=True).start()
    threading.Thread(target=pump, args=(server, client, answered, since), daemon=True).start()
END
python3 "$work/proxy.py" "$(published "$database" 5432)" "$work/open" "$work/ended" "$work/lost" > "$work/port" &
proxy=$!
wait_for test -s "$work/port"

SHOP_DATABASE_PORT=$(cat "$work/port")
SHOP_CACHE_PORT=$(published "$cache" 6379)
SHOP_PORT=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
export SHOP_DATABASE_PORT SHOP_CACHE_PORT SHOP_PORT SHOP_DATABASE_PASSWORD=plenty-test
"$work/target/optimized/shop" > "$work/output" &
server=$!
wait_for curl --silent "http://127.0.0.1:$SHOP_PORT/none"

expect "an item" "200 3 left" "$(request GET apple)"
expect "the cache holds the amount" 3 "$(docker exec "$cache" redis-cli get apple)"
expect "a sale" "200 sold" "$(request POST apple)"
expect "a sale clears the cache" "200 2 left" "$(request GET apple)"

touch "$work/open"
expect "a sale whose connection is lost afterwards" "200 sold" "$(request POST apple)"
rm "$work/open"
expect "that sale clears the cache" "200 1 left" "$(request GET apple)"

touch "$work/ended"
expect "a sale when the pooled connections have ended" "200 sold" "$(request POST apple)"
expect "it met one of them" lost "$(tail -n 1 "$work/lost")"
rm "$work/lost"
touch "$work/ended"
expect "a query when the pooled connections have ended" "200 0 left" "$(request GET apple)"
expect "it met one of them too" lost "$(tail -n 1 "$work/lost")"
docker exec "$database" psql --quiet --username shop --command "update stock set amount = 2 where item = 'apple'"
docker exec "$cache" redis-cli del apple >/dev/null

expect "a sold-out item" "409 none left" "$(request POST pear)"
expect "an unknown item" "404 no such item" "$(request GET plum)"
expect "a sale of an unknown item" "404 no such item" "$(request POST plum)"
expect "another method" "405 " "$(request DELETE apple)"

docker stop --time 1 "$cache" >/dev/null
expect "without Redis" "200 2 left" "$(request GET apple)"
expect "a sale without Redis" "200 sold" "$(request POST apple)"

docker exec "$database" psql --quiet --username shop --command 'alter table sales rename to sold'
expect "a mistake in the SQL" 500 "$(request POST apple | cut -c 1-3)"
docker exec "$database" psql --quiet --username shop --command 'alter table sold rename to sales'
expect "the failed sale was undone" "200 1 left" "$(request GET apple)"

for _ in 1 2 3 4 5 6 7 8; do request POST apple >> "$work/race" & racers+=($!); done
wait "${racers[@]}"
expect "sales recorded" 5 "$(docker exec "$database" psql --username shop --tuples-only --no-align --command 'select count(*) from sales')"

docker pause "$database" >/dev/null
expect "a database that does not answer" "503 try again later" "$(request GET apple)"
docker unpause "$database" >/dev/null
expect "the database again" "200 0 left" "$(request GET apple)"

# The table stays locked for longer than the request's deadline of 2 seconds.
docker exec --detach "$database" psql --username shop --command 'begin; lock table stock; select pg_sleep(4)'
waiting() {
    docker exec "$database" psql --username shop --tuples-only --no-align --command \
        "select count(*) from pg_stat_activity where wait_event_type = 'Lock'"
}
locked() {
    [ "$(docker exec "$database" psql --username shop --tuples-only --no-align --command \
        "select count(*) from pg_locks where mode = 'AccessExclusiveLock' and relation = 'stock'::regclass")" = 1 ]
}
wait_for locked
curl --silent --max-time 10 "http://127.0.0.1:$SHOP_PORT/apple" &
client=$!
wait_for eval '[ "$(waiting)" = 1 ]'
kill "$client"
wait "$client" || true
sleep 0.2
expect "a client that leaves ends its query" 0 "$(waiting)"
expect "a request after the lock" "200 0 left" "$(sleep 4; request GET apple)"

kill -TERM "$server"
status=0
wait "$server" || status=$?
server=
expect "exit status" 0 "$status"
expect "the report" "requests:" "$(cut -d ' ' -f 1 "$work/output")"
