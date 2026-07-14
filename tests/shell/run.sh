#!/bin/sh
#
# Run the vendored pv shell test scripts (tests/shell/cases) against the built
# rpv binary. These are pv's own test scripts, kept in this repository so the
# suite is self-contained and does not depend on any external pv checkout.
# Adapted from pv's autoconf/scripts/run-test.sh.
#
# Usage: tests/shell/run.sh [path-to-rpv-binary] [test names...]
#
# If no binary is given, the release build at target/release/rpv is used
# (falling back to the debug build).

set -u

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)

PROG="${1:-}"
if [ -n "$PROG" ]; then
	shift
else
	if [ -x "$ROOT/target/release/rpv" ]; then
		PROG="$ROOT/target/release/rpv"
	else
		PROG="$ROOT/target/debug/rpv"
	fi
fi

if [ ! -x "$PROG" ]; then
	echo "rpv binary not found or not executable: $PROG" >&2
	echo "Build it first with: cargo build --release" >&2
	exit 2
fi

CASEDIR="$HERE/cases"
TESTS="$*"

TMP1=$(mktemp 2>/dev/null) || TMP1=.tmp1
TMP2=$(mktemp 2>/dev/null) || TMP2=.tmp2
TMP3=$(mktemp 2>/dev/null) || TMP3=.tmp3
TMP4=$(mktemp 2>/dev/null) || TMP4=.tmp4

export PROG TMP1 TMP2 TMP3 TMP4

FAIL=0

test -n "$TESTS" || TESTS=$(ls "$CASEDIR" | sort -n)

for SCRIPT in $TESTS; do
	test -f "$SCRIPT" || SCRIPT="$CASEDIR/$SCRIPT"
	test -f "$SCRIPT" || continue

	printf '%-20s ' "$(basename "$SCRIPT"):"

	STATUS=0
	sh -e "$SCRIPT" || STATUS=1
	test $STATUS -eq 1 && FAIL=1

	test $STATUS -eq 1 && echo "FAILED" || echo "OK"
done

rm -f "$TMP1" "$TMP2" "$TMP3" "$TMP4"

exit $FAIL
