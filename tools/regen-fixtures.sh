#!/bin/sh
# Regenerates (or verifies) every differential-test fixture from the real
# reference implementations:
#
#   tests/fixtures/eval.expected.json, syntax.expected.json  <- Symfony ExpressionLanguage on PHP
#   tests/fixtures/js_ops.expected.json                      <- JavaScript operators on Node.js
#
# usage: tools/regen-fixtures.sh [--check]
#   --check   regenerate into a temporary directory and fail if the committed
#             fixtures differ (used by CI to prove reproducibility)
#
# Environment:
#   PHP=php            PHP >= 8.3 binary (fixtures were generated with 8.5)
#   NODE=node          Node.js >= 20
#   SYMFONY_SRC=dir    use this checkout of symfony/expression-language instead of cloning
#   SYMFONY_REV=...    revision to clone (default: the pinned one below)
set -eu

SYMFONY_REV="${SYMFONY_REV:-a73323f}"   # symfony/expression-language, 2026-11-27
PHP="${PHP:-php}"
NODE="${NODE:-node}"
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$HERE/.."
MODE="${1:-write}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

if [ -n "${SYMFONY_SRC:-}" ]; then
  SRC="$SYMFONY_SRC"
else
  SRC="$WORK/symfony"
  git clone --quiet --filter=blob:none https://github.com/symfony/expression-language "$SRC"
  git -C "$SRC" checkout --quiet "$SYMFONY_REV"
fi

OUT="$WORK/out"
mkdir -p "$OUT" "$WORK/cases"

python3 "$HERE/php-oracle/gen_cases.py" "$WORK/cases"
for n in eval syntax; do
  "$PHP" "$HERE/php-oracle/oracle.php" "$SRC" < "$WORK/cases/$n.cases.json" > "$OUT/$n.expected.json"
done
"$NODE" "$HERE/js-oracle/gen.js" "$OUT/js_ops.expected.json"

if [ "$MODE" = "--check" ]; then
  status=0
  for f in eval syntax js_ops; do
    if ! cmp -s "$OUT/$f.expected.json" "$ROOT/tests/fixtures/$f.expected.json"; then
      echo "fixture out of date: tests/fixtures/$f.expected.json" >&2
      status=1
    fi
  done
  [ "$status" = 0 ] && echo "fixtures are up to date"
  exit "$status"
fi

cp "$OUT"/*.expected.json "$ROOT/tests/fixtures/"
echo "fixtures regenerated in tests/fixtures/"
