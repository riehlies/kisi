#!/usr/bin/env python3
"""Bundle the Node command line into one file.

Usage: bundle_cli.py <kisi_wasm.wasm> <kisi_sparse.wasm> <out.mjs>

The engine is kisi-wasm built with the cargo feature `parasitics` (`kisi parasitics`), which the viewer's
engine leaves out, for a target with threads on a shared memory:

  cargo build --release -p kisi-wasm --features parasitics --target wasm32-wasip1-threads
  cargo build --release -p kisi-sparse --target wasm32-unknown-unknown

* web/cli/kisi.mjs with the engine (kisi_wasm.wasm) and the field solver's sparse
  module (kisi_sparse.wasm) and the solver backend as one classic script
  (tools/solver_bundle.py, the same as in the viewer), each gzip + base64
* run: node kisi.mjs <command> <board.kicad_pcb> [options]   (Node.js >= 18)
"""
import base64, gzip, os, re, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from solver_bundle import solver_bundle, upstream_rev  # noqa: E402

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
wasm, sparse, out = sys.argv[1:4]
src = open(os.path.join(root, "web/cli/kisi.mjs"), encoding="utf-8").read()
cargo = open(os.path.join(root, "Cargo.toml"), encoding="utf-8").read()
version = re.search(r'^version\s*=\s*"([^"]+)"', cargo, re.M).group(1)
solver_src, n = solver_bundle(root)
# gzip before base64: about a third of the size; kisi.mjs unpacks with zlib. mtime=0: no timestamp,
# so two builds of the same commit are identical
gzb64 = lambda b: base64.b64encode(gzip.compress(b, 9, mtime=0)).decode()
engine = open(wasm, "rb").read()
if b"parasitics needs --bounds" not in engine:
    sys.exit(f"{wasm}: built without the feature parasitics (cargo build -p kisi-wasm --features parasitics --target wasm32-wasip1-threads)")


def memory_pages(module):
    """The initial size (64 KiB pages) of the shared memory a module imports."""
    def number(p):
        n = shift = 0
        while True:
            b = module[p]
            n |= (b & 127) << shift
            p, shift = p + 1, shift + 7
            if b < 128:
                return n, p
    p = 8
    while p < len(module):
        section, (size, start) = module[p], number(p + 1)
        if section == 2:  # imports
            count, q = number(start)
            for _ in range(count):
                for _ in range(2):  # module, name
                    n, q = number(q)
                    q += n
                kind, q = module[q], q + 1
                if kind == 2:
                    if module[q] != 3:
                        break
                    return number(q + 1)[0]
                if kind != 0:
                    break
                _, q = number(q)
        p = start + size
    sys.exit(f"{wasm}: no shared memory (build it with --target wasm32-wasip1-threads)")


for k, v in [("__MEMORY_PAGES__", str(memory_pages(engine))), ("__VERSION__", version), ("__UPSTREAM_REV__", upstream_rev(root)), ("__WASM_GZ__", gzb64(engine)),
             ("__SPARSE_GZ__", gzb64(open(sparse, "rb").read())), ("__SOLVER_GZ__", gzb64(solver_src.encode("utf-8")))]:
    assert k in src, k
    src = src.replace(k, v)
os.makedirs(os.path.dirname(out) or ".", exist_ok=True)  # dist/ is not in the repository
open(out, "w", encoding="utf-8", newline="\n").write(src)
print(f"{out}: {len(src) / 1e6:.2f} MB, {n} solver modules, version {version}")
