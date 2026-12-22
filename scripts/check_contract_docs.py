#!/usr/bin/env python3
"""Fail when a Soroban contract public entrypoint is missing a doc comment."""
from __future__ import annotations
import re
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent

def impl_blocks(src: str):
    for m in re.finditer(r"#\[contractimpl[^\]]*\]\s*impl\s+[A-Za-z_][A-Za-z0-9_]*\s*\{", src):
        i = src.find("{", m.start())
        depth = 0
        for k in range(i, len(src)):
            if src[k] == "{": depth += 1
            elif src[k] == "}":
                depth -= 1
                if depth == 0:
                    yield src[i + 1:k]
                    break

def main() -> int:
    missing = []
    for path in sorted((ROOT / "contracts").glob("*/src/lib.rs")):
        src = path.read_text(encoding="utf-8")
        for block in impl_blocks(src):
            for m in re.finditer(r"(?m)^(\s*)pub fn\s+([A-Za-z0-9_]+)\s*\(", block):
                pre = block[:m.start()].rstrip("\n").splitlines()
                j = len(pre) - 1
                has_doc = False
                while j >= 0:
                    t = pre[j].strip()
                    if t.startswith("///"):
                        has_doc = True
                        break
                    if t == "" or t.startswith("#["):
                        j -= 1
                        continue
                    break
                if not has_doc:
                    line = src[: src.find(block) + m.start()].count("\n") + 1
                    missing.append(f"{path.relative_to(ROOT)}:{line} pub fn {m.group(2)}")
    if missing:
        print("Missing doc comments on contract entrypoints:")
        for item in missing:
            print(f"- {item}")
        return 1
    print("All contract entrypoints have doc comments.")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
