#!/bin/bash
# Ten sam silnik SQLite zapisuje wersję w bajtach 96:100 nagłówka obu baz.
set -euo pipefail
archiwum=$1; panel=$2
k=$(cd "$(dirname "$0")" && pwd)
korzen=$(cd "$k/../.." && pwd)
python=${PYTHON_PANELU:-python3}
tmp=$(mktemp -d)
trap 'rm -f "$tmp/zegar.so" "$tmp/libsqlite3.so.0"; rmdir "$tmp"' EXIT
wersja=$(awk '/^name = "libsqlite3-sys"$/{getline; gsub(/"/, "", $3); print $3}' "$korzen/rust/Cargo.lock")
sqlite=("${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/libsqlite3-sys-"$wersja"/sqlite3/sqlite3.c)
cc -fPIC -shared -DSQLITE_ENABLE_COLUMN_METADATA -DSQLITE_ENABLE_FTS5 -DSQLITE_ENABLE_RTREE -o "$tmp/libsqlite3.so.0" "${sqlite[0]}" -lm -ldl -pthread
cc -O2 -Wall -shared -fPIC "$k/zegar.c" -o "$tmp/zegar.so"
export LD_LIBRARY_PATH="$tmp${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
"$python" -c 'import sqlite3, _sqlite3; assert getattr(_sqlite3, "__file__", None), "Potrzebny Python z dynamicznym SQLite"; print("SQLite:", sqlite3.sqlite_version)'
"$python" "$k/porownaj.py" "$archiwum" "$panel" "$tmp/zegar.so"
