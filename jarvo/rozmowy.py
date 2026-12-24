"""Poprzednie wiadomości właściciela z bazy panelu (`state/rozmowy.db`), tylko odczyt."""
from __future__ import annotations

import contextlib
import sqlite3
from pathlib import Path

ILE = 3
# rozmowa jest jedna i ciągła: wiadomość sprzed wielu godzin to zwykle inna sprawa
OKNO_S = 12 * 3600
_WATEK = ("SELECT watek_id FROM sesje WHERE sesja_id = :sesja AND watek_id IS NOT NULL "
          "UNION SELECT watek_id FROM przebiegi WHERE sesja_id = :sesja")


def poprzednie(stan, *, watek: str = "", sesja: str = "", biezaca: str = "") -> list[str]:
    """Do trzech ostatnich wiadomości wątku (albo wątku tej sesji) od najstarszej, bez `biezaca`, najwyżej sprzed 12 h.
    Z wiadomości z wklejonym cytatem zostają słowa właściciela (`dane.wlasne`).
    Bez bazy, wątku albo przy błędzie: pusta lista."""
    baza = Path(stan) / "rozmowy.db"
    if not (watek or sesja) or not baza.is_file():
        return []
    try:
        with contextlib.closing(sqlite3.connect(baza.absolute().as_uri() + "?mode=ro", uri=True, timeout=1)) as conn:
            wiersze = conn.execute(
                "SELECT COALESCE(json_extract(dane, '$.wlasne'), tekst) FROM wpisy "
                f"WHERE watek_id IN ({':watek' if watek else _WATEK}) AND rodzaj = 'wlasciciel' "
                "AND utworzony_at > unixepoch() - :okno ORDER BY utworzony_at DESC, seq DESC LIMIT :ile",
                {"watek": watek, "sesja": sesja, "okno": OKNO_S, "ile": ILE + 1}).fetchall()
    except sqlite3.Error:
        return []
    teksty = [t for (t,) in wiersze if t and t.strip()]
    if teksty and biezaca and " ".join(teksty[0].split()) in " ".join(biezaca.split()):
        teksty = teksty[1:]
    return teksty[:ILE][::-1]
