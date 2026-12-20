#!/usr/bin/env python3
"""Repository-wide Markdown link checker with retry, timeout, and ignore list support."""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import pathlib
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
DEFAULT_IGNORE_FILE = REPO_ROOT / ".github" / "link-checker-ignore.json"

SKIP_DIRS = {
    ".git",
    "node_modules",
    "target",
    ".next",
    "vendor",
    "__pycache__",
    ".tmp_tools",
}

FENCE_RE = re.compile(r"^\s*(```|~~~)")
LINK_RE = re.compile(r"!\[[^\]]*\]\(([^)]+)\)|\[[^\]]+\]\(([^)]+)\)")
HEADING_RE = re.compile(r"^\s{0,3}#{1,6}\s+(.+?)\s*#*\s*$")


def load_ignore_list(ignore_path: pathlib.Path) -> list[dict]:
    if not ignore_path.exists():
        return []
    data = json.loads(ignore_path.read_text(encoding="utf-8"))
    entries = data.get("ignore", [])
    validated = []
    for entry in entries:
        pattern = str(entry.get("pattern", "")).strip()
        reason = str(entry.get("reason", "")).strip()
        if not pattern or not reason:
            raise ValueError(f"Ignore entry must specify both 'pattern' and 'reason': {entry!r}")
        validated.append({"pattern": pattern, "reason": reason, "regex": re.compile(pattern)})
    return validated


def match_ignore(target: str, ignore_rules: list[dict]) -> dict | None:
    for rule in ignore_rules:
        if rule["regex"].search(target):
            return rule
    return None


def iter_markdown_files(root: pathlib.Path) -> list[pathlib.Path]:
    files = []
    for path in root.rglob("*.md"):
        if any(part in SKIP_DIRS for part in path.relative_to(root).parts):
            continue
        files.append(path)
    return sorted(files)


def slugify_heading(text: str) -> str:
    cleaned = re.sub(r"`([^`]*)`", r"\1", text.strip().lower())
    cleaned = re.sub(r"[^\w\s-]", "", cleaned)
    return re.sub(r"[\s]+", "-", cleaned).strip("-")


def extract_headings(md_path: pathlib.Path) -> set[str]:
    anchors: set[str] = set()
    counts: dict[str, int] = {}
    in_fence = False
    for line in md_path.read_text(encoding="utf-8", errors="replace").splitlines():
        if FENCE_RE.match(line):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        match = HEADING_RE.match(line)
        if match:
            base = slugify_heading(match.group(1))
            if not base:
                continue
            idx = counts.get(base, 0)
            counts[base] = idx + 1
            anchors.add(base if idx == 0 else f"{base}-{idx}")
    return anchors


def extract_links(md_path: pathlib.Path) -> list[tuple[int, str]]:
    links: list[tuple[int, str]] = []
    in_fence = False
    for line_no, line in enumerate(md_path.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
        if FENCE_RE.match(line):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        for match in LINK_RE.finditer(line):
            raw = (match.group(1) or match.group(2) or "").strip()
            if not raw:
                continue
            if raw.startswith("<") and ">" in raw:
                target = raw[1:raw.index(">")].strip()
            else:
                target = raw.split()[0].strip()
            if target:
                links.append((line_no, target))
    return links


def is_external(target: str) -> bool:
    return target.startswith("http://") or target.startswith("https://")


def check_internal_link(
    source_file: pathlib.Path,
    repo_root: pathlib.Path,
    target: str,
    heading_cache: dict[pathlib.Path, set[str]],
) -> str | None:
    if target.startswith(("mailto:", "tel:", "javascript:", "data:")):
        return None
    if target.startswith("#"):
        anchor = target[1:]
        if not anchor:
            return None
        anchors = heading_cache.setdefault(source_file, extract_headings(source_file))
        if anchor not in anchors:
            return f"missing heading anchor '#{anchor}'"
        return None

    path_part, _, anchor = target.partition("#")
    path_part = urllib.parse.unquote(path_part)
    if path_part.startswith("/"):
        resolved = (repo_root / path_part.lstrip("/")).resolve()
    else:
        resolved = (source_file.parent / path_part).resolve()

    if not resolved.exists():
        return f"target does not exist: {path_part}"

    if anchor and resolved.is_file() and resolved.suffix.lower() == ".md":
        anchors = heading_cache.setdefault(resolved, extract_headings(resolved))
        if anchor not in anchors:
            return f"missing heading anchor '#{anchor}' in {resolved.relative_to(repo_root)}"
    return None


def check_external_url(url: str, timeout: float, retries: int, backoff: float = 0.5) -> tuple[bool, str]:
    headers = {"User-Agent": "StellPoker-LinkChecker/1.0"}
    last_error = "unknown error"
    for attempt in range(retries + 1):
        for method in ("HEAD", "GET"):
            req = urllib.request.Request(url, headers=headers, method=method)
            try:
                with urllib.request.urlopen(req, timeout=timeout) as resp:
                    status = getattr(resp, "status", 200)
                    if 200 <= status < 400:
                        return True, f"HTTP {status}"
                    last_error = f"HTTP {status}"
            except urllib.error.HTTPError as exc:
                if exc.code == 405 and method == "HEAD":
                    continue
                if exc.code in (429, 500, 502, 503, 504):
                    last_error = f"HTTP {exc.code}"
                else:
                    return False, f"HTTP {exc.code}"
            except Exception as exc:
                last_error = str(exc)
            break
        if attempt < retries:
            time.sleep(backoff * (2 ** attempt))
    return False, last_error


def run_check(
    root: pathlib.Path,
    ignore_file: pathlib.Path,
    check_external: bool,
    timeout: float,
    retries: int,
    fail_external: bool,
) -> int:
    ignore_rules = load_ignore_list(ignore_file)
    md_files = iter_markdown_files(root)
    heading_cache: dict[pathlib.Path, set[str]] = {}

    internal_errors: list[str] = []
    external_refs: dict[str, list[str]] = {}
    ignored_count = 0

    for md_file in md_files:
        rel_file = md_file.relative_to(root)
        for line_no, target in extract_links(md_file):
            if match_ignore(target, ignore_rules):
                ignored_count += 1
                continue
            if is_external(target):
                external_refs.setdefault(target, []).append(f"{rel_file}:{line_no}")
            else:
                err = check_internal_link(md_file, root, target, heading_cache)
                if err:
                    internal_errors.append(f"{rel_file}:{line_no}: [{target}] {err}")

    external_warnings: list[str] = []
    if check_external and external_refs:
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            futures = {
                pool.submit(check_external_url, url, timeout, retries): url
                for url in sorted(external_refs)
            }
            for fut in concurrent.futures.as_completed(futures):
                url = futures[fut]
                ok, detail = fut.result()
                if not ok:
                    locs = ", ".join(external_refs[url])
                    external_warnings.append(f"{locs}: [{url}] {detail}")

    print(
        f"Checked {len(md_files)} Markdown files "
        f"({len(external_refs)} unique external URLs, {ignored_count} ignored)."
    )

    for warn in sorted(external_warnings):
        print(f"::warning::{warn}", file=sys.stderr)

    for err in internal_errors:
        print(f"::error::{err}", file=sys.stderr)

    if internal_errors:
        print(f"Found {len(internal_errors)} broken internal link(s).", file=sys.stderr)
        return 1

    if fail_external and external_warnings:
        print(f"Found {len(external_warnings)} broken external link(s).", file=sys.stderr)
        return 1

    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Check internal and external Markdown links.")
    parser.add_argument("--root", type=pathlib.Path, default=REPO_ROOT, help="Repository root directory")
    parser.add_argument("--ignore-file", type=pathlib.Path, default=DEFAULT_IGNORE_FILE, help="JSON ignore list path")
    parser.add_argument("--internal-only", action="store_true", help="Skip external HTTP(S) checks")
    parser.add_argument("--fail-external", action="store_true", help="Fail on broken external links instead of warning")
    parser.add_argument("--timeout", type=float, default=8.0, help="HTTP timeout in seconds")
    parser.add_argument("--retries", type=int, default=2, help="Retry count for transient HTTP/network failures")
    args = parser.parse_args()

    return run_check(
        root=args.root.resolve(),
        ignore_file=args.ignore_file.resolve(),
        check_external=not args.internal_only,
        timeout=args.timeout,
        retries=args.retries,
        fail_external=args.fail_external,
    )


if __name__ == "__main__":
    sys.exit(main())
