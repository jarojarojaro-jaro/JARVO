"""Odczyt osi floty silnikiem sqlite3 Hermesa. Selekcja i formatowanie są w Ruście."""
import math
import sqlite3
from contextlib import closing
from pathlib import Path

_SQL = ("SELECT id, agent, tytul, stan, start_at, zasoby, klucz FROM zadania "
        "WHERE stan IN ('w_toku', 'pytanie') AND COALESCE(start_at, zmieniono_at) >= ? ORDER BY start_at")


def _wartosc(v):
    if isinstance(v, bytes):
        return {'hex': v.hex()}
    if isinstance(v, float) and not math.isfinite(v):
        return {'float': str(v)}
    return v


def odczyt(baza, prog):
    if isinstance(prog, dict):
        prog = float(prog['float'])
    with closing(sqlite3.connect(Path(baza).resolve().as_uri() + '?mode=ro', uri=True, timeout=0.5)) as db:
        db.row_factory = sqlite3.Row
        return [{k: _wartosc(w[k]) for k in w.keys()} for w in db.execute(_SQL, (prog,))]
