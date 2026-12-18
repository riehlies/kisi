#!/bin/sh
# Build the reference solvers of the parasitics coupons from source, at pinned commits:
#   MIT FastCap 2.0 (ediloren/FastCap2) and FastHenry 3.0.1 (ediloren/FastHenry2), both under MIT's licence
#   (README.mit in each). Not part of kisi; used by validation/parasitics/coupons.py.
# Usage: sh validation/parasitics/build_solvers.sh DIR   → DIR/fastcap, DIR/fasthenry
# The 1992 C sources need -std=gnu89 -fcommon. FastCap 2.0 also needs, on 64-bit systems, the prototype of its
# allocator `ualloc` (an implicit int would cut its pointers: proto.h, included into every file), and its
# file-local functions are called before their static definitions, which GCC no longer accepts, so the build
# drops `static` from those definitions (sed below).
set -eu
FASTCAP_COMMIT=ec3479ebdbfe0e6dbc6eda33ca170d525a7423ee     # "Original Unix version 2.0", 2015-09-09
FASTHENRY_COMMIT=363e43ed57ad3b9affa11cba5a86624fad0edaa9   # "Linux/Unix version 3.0.1", 2015-09-08
out=$(mkdir -p "$1" && cd "$1" && pwd)
src=$(mktemp -d)
trap 'rm -rf "$src"' EXIT
fetch() {  # repository, commit, folder
  git -c advice.detachedHead=false clone -q --filter=blob:none --no-checkout "https://github.com/$1" "$src/$3"
  git -C "$src/$3" checkout -q "$2"
}
fetch ediloren/FastCap2 "$FASTCAP_COMMIT" fastcap
fetch ediloren/FastHenry2 "$FASTHENRY_COMMIT" fasthenry
sed -i -E 's/^static ((\w+ \**)?\w+\()/\1/' "$src"/fastcap/src/*.c
printf 'char *ualloc();\n' > "$src/fastcap/src/proto.h"
(cd "$src/fastcap" && make -s fastcap CC=gcc CFLAGS="-O2 -DOTHER -std=gnu89 -fcommon -w -include $src/fastcap/src/proto.h" >/dev/null)
(cd "$src/fasthenry" && make -s fasthenry CC=gcc CFLAGS="-O2 -DFOUR -m64 -std=gnu89 -fcommon -w" >/dev/null)
cp "$src/fastcap/bin/fastcap" "$src/fasthenry/bin/fasthenry" "$out/"
echo "$out/fastcap (FastCap2 $FASTCAP_COMMIT), $out/fasthenry (FastHenry2 $FASTHENRY_COMMIT)"
