#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all --check

python3 - <<'PY'
from pathlib import Path

lines = (line.strip() for path in Path("src").rglob("*.rs")
         for line in path.read_text().splitlines())
count = sum(bool(line) and not line.startswith("//") for line in lines)
print(f"Production Rust: {count:,} lines (target 2,000)")
PY

cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
