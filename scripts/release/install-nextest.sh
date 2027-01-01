#!/usr/bin/env bash
# Install the pinned cargo-nextest, which archives the release tests once and
# runs them in shards. Installs DIR/cargo-nextest.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=/dev/null
. "$here/toolchain.env"
# shellcheck source=target.sh
. "$here/target.sh"
[ "$#" = 1 ] || { echo "usage: install-nextest.sh DIR" >&2; exit 2; }

archive="$(mktemp "${TMPDIR:-/tmp}/plenty-nextest.XXXXXX")"
trap 'rm -f "$archive"' EXIT
release="cargo-nextest-$NEXTEST_VERSION"
curl --proto '=https' --tlsv1.2 -sSfL -o "$archive" \
    "https://github.com/nextest-rs/nextest/releases/download/$release/$release-$PLENTY_RELEASE_TARGET.tar.gz"
echo "$NEXTEST_SHA256  $archive" | sha256sum -c -
mkdir -p "$1"
tar -xzf "$archive" -C "$1"
"$1/cargo-nextest" nextest --version
