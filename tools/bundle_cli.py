#!/usr/bin/env python3
"""Bundle the Node command line into one file.

Usage: bundle_cli.py <kisi_wasm.wasm> <kisi_sparse.wasm> <out.mjs>

The engine is kisi-wasm built with the cargo feature `parasitics` (`kisi parasitics`), which the viewer's
engine leaves out – a second build of the same crate, kept apart from the viewer's:

  cargo build --release -p kisi-wasm --features parasitics --target wasm32-unknown-unknown
  mkdir -p target/wasm-cli && cp target/wasm32-unknown-unknown/release/kisi_wasm.wasm target/wasm-cli/
  cargo build --release -p kisi-wasm -p kisi-sparse --target wasm32-unknown-unknown   # the viewer's again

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
    sys.exit(f"{wasm}: built without the feature parasitics (cargo build -p kisi-wasm --features parasitics)")
for k, v in [("__VERSION__", version), ("__UPSTREAM_REV__", upstream_rev(root)), ("__WASM_GZ__", gzb64(engine)),
             ("__SPARSE_GZ__", gzb64(open(sparse, "rb").read())), ("__SOLVER_GZ__", gzb64(solver_src.encode("utf-8")))]:
    assert k in src, k
    src = src.replace(k, v)
os.makedirs(os.path.dirname(out) or ".", exist_ok=True)  # dist/ is not in the repository
open(out, "w", encoding="utf-8", newline="\n").write(src)
print(f"{out}: {len(src) / 1e6:.2f} MB, {n} solver modules, version {version}")
