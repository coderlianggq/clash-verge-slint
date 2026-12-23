#!/bin/bash
# macOS desktop smoke test. Uses only the bundled, local direct profile.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$root"
: "${VERGE_MIHOMO:?Specify an absolute path to the Mihomo executable}"
export VERGE_QA=$(mktemp -d "${TMPDIR:-/tmp}/verge-slint-test.XXXXXXXX")
export VERGE_DATA_DIR="$VERGE_QA/data"
cp examples/local.yaml "$VERGE_QA/"
echo "Local desktop test artifacts in $VERGE_QA"
cargo run --release --locked --features qa
test -s "$VERGE_QA/19-rule-sets.png"
test ! -e "$VERGE_DATA_DIR/runtime.yaml"
