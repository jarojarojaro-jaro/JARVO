#!/usr/bin/env python3
"""Usuwa z profilu skille zarządzane przez repo, których nie ma już w buildzie.

    python prune_skills.py <build/profiles/x/skills> <profil/skills> [--dry-run]

Skill jest „zarządzany”, gdy ma `.vendored.json` (skill zewnętrzny) albo `metadata.jarvo` we frontmatterze
(skill własny floty). Skille utworzone przez agenta (bez tych znaczników) i skille wbudowane Hermesa
nie są ruszane. Aktualizacja dystrybucji Hermesa scala katalogi, ale nie kasuje usuniętych skilli,
a ten skrypt domyka tę lukę.
"""

from __future__ import annotations

import shutil
import sys
from pathlib import Path


def managed(skill_dir: Path) -> bool:
    if (skill_dir / ".vendored.json").exists():
        return True
    text = (skill_dir / "SKILL.md").read_text(encoding="utf-8", errors="ignore")
    head = text.split("\n---", 2)[0] if text.startswith("---") else ""
    return any(k in head for k in ("\n  jarvo:", "\njarvo:", "\n  tars:", "\ntars:"))  # tars: instalacje sprzed zmiany nazwy


def _pliki(root: Path):
    for p in root.iterdir():
        if p.is_symlink() or getattr(p, "is_junction", lambda: False)():
            yield p
        elif p.is_dir():
            yield from _pliki(p)
        else:
            yield p


def main(argv: list[str]) -> int:
    build_root, profile_root = Path(argv[0]), Path(argv[1])
    dry = "--dry-run" in argv
    if not profile_root.exists():
        return 0
    if not build_root.is_dir() or build_root.is_symlink() or profile_root.is_symlink():
        print("Pominięto porządki: brak pewnego katalogu źródła lub profilu.", file=sys.stderr)
        return 1
    # Najpierw pełny spis. rglob może przemilczeć błąd odczytu podkatalogu.
    def spis(root):
        return {p.parent.relative_to(root) for p in _pliki(root) if p.name == "SKILL.md"}

    zrodla = spis(build_root)
    if not zrodla:
        return 0
    usun = []
    chronione = set()
    for rel in sorted(spis(profile_root), key=lambda p: len(p.parts), reverse=True):
        katalog = profile_root / rel
        if (not rel.parts or rel in chronione or rel in zrodla or any(p.startswith(".") for p in rel.parts)
                or (katalog / "SKILL.md").is_symlink() or not managed(katalog)):
            chronione.update(rel.parents)
        else:
            usun.append(rel)
    removed = []
    for rel in usun:
        removed.append(rel.as_posix())
        if not dry:
            shutil.rmtree(profile_root / rel)
    if removed:
        print(("[dry-run] " if dry else "") + f"usunięte skille spoza buildu: {', '.join(sorted(removed))}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
