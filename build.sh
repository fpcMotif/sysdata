#!/bin/sh
# Builds sysdata: the native library (C walker and process runner, the
# AppKit layer), then the TypeScript through scriptc into one executable.
#   ./build.sh                       build/sysdata from src/main.ts
#   ./build.sh <entry.ts> <output>   another entry, such as the tests
#   SKIP_NATIVE=1 ./build.sh ...     reuse build/libsysdata.a
set -eu
cd "$(dirname "$0")"
entry="${1:-src/main.ts}"
output="${2:-build/sysdata}"
mkdir -p build
if [ -z "${SKIP_NATIVE:-}" ] || [ ! -f build/libsysdata.a ]; then
  node scripts/gen-ffi.mjs
  clang -std=gnu17 -O2 -Wall -Wextra -c native/core.c -o build/core.o
  clang -fobjc-arc -O2 -Wall -Wextra -Wno-unused-parameter -c native/mac.m -o build/mac.o
  rm -f build/libsysdata.a
  ar rcs build/libsysdata.a build/core.o build/mac.o
fi
bunx scriptc build "$entry" --ffi ffi.json --strict --strip --no-keep-llvm -o "$output"
