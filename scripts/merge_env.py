#!/usr/bin/env python3
"""Scala sekrety z /opt/jarvo/secrets/<x>.env do docelowego .env profilu.

    python merge_env.py <źródło.env> <cel.env> [--klucz NAZWA]...

- klucz z niepustą wartością w źródle nadpisuje cel poza kluczami wybranymi w panelu floty,
- pusta wartość w źródle NIE kasuje istniejącej w celu (szablon nie zeruje kluczy),
- pozostałe linie celu (komentarze, klucze dopisane przez Hermesa) zostają,
- `--klucz NAZWA` (można powtórzyć): scala tylko te zmienne (klucz dostawcy z pliku konta, np. NUMES_API_KEY),
- plik docelowy jest tylko dla właściciela (POSIX: 0600, Windows: ACL). Wartości nigdy nie są wypisywane.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from share_keys import tylko_dla_wlasciciela  # noqa: E402  (ta sama ochrona .env co przy kluczach wspólnych)

LINE = re.compile(r"^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*)$")


def parse(path: Path) -> dict[str, str]:
    out = {}
    if path.exists():
        for line in path.read_text(encoding="utf-8").splitlines():
            m = LINE.match(line)
            if m and not line.lstrip().startswith("#"):
                out[m.group(1)] = m.group(2).strip()
    return out


def main(argv: list[str]) -> int:
    src, dst = Path(argv[0]), Path(argv[1])
    tylko = {argv[i + 1] for i in range(2, len(argv) - 1) if argv[i] == "--klucz"}
    lines = dst.read_text(encoding="utf-8").splitlines() if dst.exists() else []
    # Oba instalatory scalają główny .env oraz profiles/<agent>/.env. Tylko host wyznacza wybór floty.
    host = dst.parents[2] / ".env" if dst.parent.parent.name == "profiles" else dst
    root = lines if host == dst else (host.read_text(encoding="utf-8").splitlines() if host.exists() else [])
    panel = {s.removeprefix("# jarvo:panel ") for s in root if s.startswith("# jarvo:panel ")}
    if panel:
        panel.intersection_update(m[1] for s in root if (m := LINE.match(s)) and m[2].strip() not in ("", '""', "''"))
    updates = {k: v for k, v in parse(src).items()
               if k not in panel and v not in ("", '""', "''") and (not tylko or k in tylko)}
    seen = set()
    for i, line in enumerate(lines):
        m = LINE.match(line)
        if m and not line.lstrip().startswith("#") and m.group(1) in updates:
            lines[i] = f"{m.group(1)}={updates[m.group(1)]}"
            seen.add(m.group(1))
    for k, v in updates.items():
        if k not in seen:
            lines.append(f"{k}={v}")
    dst.parent.mkdir(parents=True, exist_ok=True)
    dst.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    tylko_dla_wlasciciela(dst)
    print(f"{dst}: ustawiono {len(updates)} kluczy ({', '.join(sorted(updates))})")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
