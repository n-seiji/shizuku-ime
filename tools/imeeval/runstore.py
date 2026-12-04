"""The generic part of a result store: tab-separated tables with reversible escaping, atomic
writes, and run directories named <commit>-<NNN> (NNN counts across all commits, so the
previous run is the highest number). What a run contains is up to the tool."""

from __future__ import annotations

import os
import re
from collections.abc import Mapping
from pathlib import Path

_RUN_NAME = re.compile(r"^(?P<commit>[0-9A-Za-z]+)-(?P<seq>\d{3,})$")
_ESCAPES = {"\\": "\\\\", "\n": "\\n", "\t": "\\t", "\r": "\\r"}
_UNESCAPES = {"\\": "\\", "n": "\n", "t": "\t", "r": "\r"}
_ESCAPED = re.compile(r"\\(.)", re.DOTALL)


def escape(text: str) -> str:
    """Backslash, newline, tab and carriage return as `\\`, `\\n`, `\\t`, `\\r`; reversible."""
    return "".join(_ESCAPES.get(c, c) for c in text)


def unescape(text: str) -> str:
    return _ESCAPED.sub(lambda m: _UNESCAPES.get(m[1], m[0]), text)


def write_atomically(path: Path, text: str) -> None:
    """Write beside the file and rename, so the file exists only when it is whole."""
    tmp = path.with_name(f".{path.name}.tmp")
    try:
        tmp.write_text(text, encoding="utf-8")
        os.replace(tmp, path)
    finally:
        tmp.unlink(missing_ok=True)


def write_table(
    path: Path, columns: tuple[str, ...], rows: list[tuple[object, ...]]
) -> None:
    lines = ["\t".join(columns)]
    lines += ["\t".join(escape(str(v)) for v in row) for row in rows]
    write_atomically(path, "\n".join(lines) + "\n")


def read_table(path: Path) -> list[dict[str, str]]:
    # split on "\n" only: str.splitlines also cuts at U+2028, \x0b, \x85 and so on
    lines = path.read_text(encoding="utf-8").split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    if not lines:
        raise ValueError(f"{path} is empty")
    header = lines[0].split("\t")
    return [
        dict(zip(header, (unescape(v) for v in line.split("\t")))) for line in lines[1:]
    ]


def write_summary(path: Path, items: list[tuple[str, str]]) -> None:
    write_atomically(path, "".join(f"{k}\t{escape(v)}\n" for k, v in items))


def read_summary(path: Path) -> dict[str, str]:
    lines = path.read_text(encoding="utf-8").split("\n")
    pairs = (line.split("\t", 1) for line in lines if "\t" in line)
    return {k: unescape(v) for k, v in pairs}


def list_runs(runs_dir: Path, marker: str) -> list[tuple[int, Path]]:
    """Complete runs (the file `marker` exists) as (sequence, path), oldest first."""
    found = []
    if runs_dir.is_dir():
        for entry in runs_dir.iterdir():
            match = _RUN_NAME.match(entry.name)
            if match and (entry / marker).is_file():
                found.append((int(match["seq"]), entry))
    return sorted(found)


def create_run_dir(runs_dir: Path, commit: str) -> Path:
    """Make runs/<commit>-<NNN> with the next number across all runs (a taken name is an error)."""
    runs_dir.mkdir(parents=True, exist_ok=True)
    taken = [
        int(m["seq"])
        for m in (_RUN_NAME.match(e.name) for e in runs_dir.iterdir())
        if m
    ]
    seq = max(taken, default=0) + 1
    path = runs_dir / f"{commit}-{seq:03d}"
    path.mkdir()
    return path


def data_dir(environ: Mapping[str, str], variable: str, default_name: str) -> Path:
    """$variable, or ~/.local/share/<default_name>; always outside the repository."""
    return Path(
        environ.get(variable) or Path.home() / ".local" / "share" / default_name
    )
