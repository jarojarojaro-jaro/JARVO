"""Odczyt osi floty silnikiem sqlite3 Hermesa. Selekcja i formatowanie są w Ruście."""
from contextlib import closing
import math
from pathlib import Path
import sqlite3

from jarvo.wtyczki import wiedza

_SQL = ("SELECT id, agent, tytul, stan, start_at, zasoby, klucz FROM zadania "
        "WHERE stan IN ('w_toku', 'pytanie') AND COALESCE(start_at, zmieniono_at) >= ? ORDER BY start_at")


def _wartosc(v):
    if isinstance(v, bytes):
        return {'hex': v.hex()}
    if isinstance(v, float) and not math.isfinite(v):
        return {'float': str(v)}
    return v


def _odczyt(baza, prog):
    if isinstance(prog, dict):
        prog = float(prog['float'])
    with closing(sqlite3.connect(Path(baza).resolve().as_uri() + '?mode=ro', uri=True, timeout=0.5)) as db:
        db.row_factory = sqlite3.Row
        return [{k: _wartosc(w[k]) for k in w.keys()} for w in db.execute(_SQL, (prog,))]


_HERMES = {'flota_teraz_w_toku': _odczyt}
globals().update(wiedza(_HERMES, 'flota_teraz.stale'))


def _sql(v):
    if not isinstance(v, dict):
        return v
    return bytes.fromhex(v['hex']) if 'hex' in v else float(v['float'])


def w_toku(baza, wlasne, teraz):
    wiersze = wiedza(_HERMES, 'flota_teraz.w_toku', baza=baza, wlasne=wlasne, teraz=_wartosc(teraz))
    return [{k: _sql(v) for k, v in w.items()} for w in wiersze]


def zajete(telefony, wlasne, teraz):
    w = wiedza(_HERMES, 'flota_teraz.zajete', telefony=telefony, wlasne=wlasne, teraz=_wartosc(teraz))
    return {k: (klucz, _sql(ts)) for k, (klucz, ts) in w.items()}


def blok(baza, telefony, profil, wlasne, teraz=None):
    return wiedza(_HERMES, 'flota_teraz.blok', baza=baza, telefony=telefony, profil=profil,
                  wlasne=wlasne, teraz=_wartosc(teraz))
