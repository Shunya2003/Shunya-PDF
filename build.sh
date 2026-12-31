#!/bin/sh
set -eu
cargo build --locked --release
if [ "${1:-}" = compat ]; then
  export MUPDF_DIR="$(python -c 'import pymupdf;print(pymupdf.__path__[0])')"
  cargo build --locked --release --features compat
fi
