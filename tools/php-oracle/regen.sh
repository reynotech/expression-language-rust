#!/bin/sh
# Regenerates tests/fixtures/*.expected.json from the real Symfony component.
# usage: tools/php-oracle/regen.sh /path/to/symfony/expression-language
set -e
SRC="$1"; HERE="$(cd "$(dirname "$0")" && pwd)"; OUT="$HERE/../../tests/fixtures"; TMP="$(mktemp -d)"
python3 "$HERE/gen_cases.py" "$TMP"
for n in eval syntax; do
  ${PHP:-php} "$HERE/oracle.php" "$SRC" < "$TMP/$n.cases.json" > "$OUT/$n.expected.json"
done
rm -rf "$TMP"
