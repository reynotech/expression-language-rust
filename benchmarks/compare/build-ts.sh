#!/bin/sh
# Builds the TypeScript port (CommonJS, via tsc) into a scratch directory so that bench.mjs can load it.
#
#   TS_SRC=/path/to/typescript-expression-language-checkout benchmarks/compare/build-ts.sh /path/to/ts-build
#
# Needs network access once (npm install typescript + locutus, the port's only runtime dependency).
# The type errors tsc prints about locutus' missing typings are harmless: JavaScript is still emitted.
set -eu
: "${TS_SRC:?set TS_SRC to a checkout of andreasnicolaou/typescript-expression-language}"
OUT="${1:?usage: build-ts.sh <build-dir>}"
mkdir -p "$OUT"
cd "$OUT"
[ -f package.json ] || echo '{"name":"tsbuild","private":true}' > package.json
npm install --no-audit --no-fund --silent typescript@5 locutus@3 @types/node
rm -rf out
FILES=$(find "$TS_SRC/src" -name '*.ts' ! -name '*.test.ts' ! -path '*providers*')
./node_modules/.bin/tsc --outDir out --module commonjs --target es2022 --moduleResolution node \
  --esModuleInterop --skipLibCheck --declaration false --noEmitOnError false \
  --types node --typeRoots ./node_modules/@types $FILES || true
echo '{"type":"commonjs"}' > out/package.json
echo "built: $OUT/out/index.js (TS port at $(git -C "$TS_SRC" rev-parse --short HEAD 2>/dev/null || echo unknown))"
