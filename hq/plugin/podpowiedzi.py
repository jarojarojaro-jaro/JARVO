"""Podpowiedzi na ekranie startu, etap N0 warstwy nauki (docs/HQ.md „Ekran startu”, spec-nauka §0, §5, §6.4).

- **Budżet ekranu**: pod polem wiadomości najwyżej 4 rzeczy. Najpierw „Czeka na Ciebie” (zgody w toku i nieudana
  praca z `rozmowy.db`, `Rozmowy.czeka_na_wlasciciela`), potem „Na początek”: najwyżej 3 startery.
- **Startery**: stała lista, jeden na specjalistę z floty (agent musi być w `fleet.json`), PL i EN. Klik tylko
  wpisuje tekst do pola wiadomości (adresat: Jarvo, bez wysyłki); awatar pokazuje specjalistę, który zwykle to robi.
  „Poznajmy się” nie jest starterem: żyje w karcie gotowości, dopóki USER.md nie ma imienia.
- **Każdy starter to eksperyment** (`nawyki.db`, tabele `podpowiedzi`, `reakcje`, `typy`, `zakazy`, `meta`; reszta
  schematu spec-nauka §8.2 przyjdzie w etapie 4c). Reakcje klienta: `pokazana` (raz na dzień, klucz od klienta),
  `kliknieta`, `odrzucona` (×), `nigdy` („Nie pokazuj tego”: na zawsze, zakaz w `zakazy`). Idempotentne po `klucz`.
  Starter ma stały identyfikator (`id_startera`), więc `GET /podpowiedzi` tylko czyta (połączenie `mode=ro`); wiersz
  `podpowiedzi` powstaje przy pierwszej reakcji.
- **Ranking Beta** (spec-nauka §5.2): waga wyniku `2^(−Δt/30 dni)`; typ `start` z priorytetem (1, 3), starter ściągany
  do średniej typu siłą k = 4; wynik = średnia startera. Zimny start pokazuje zawsze 3 startery (spec-nauka §6.4:
  „exactly 3”), więc próg 0,25 nie ukrywa starterów, tylko ustala kolejność; remis = stała kolejność listy.
  Starter odrzucony 2 razy bez kliknięcia śpi 14 dni, 3 razy = wyłączony; `nigdy` = nigdy więcej.
Bez tokenów i bez modelu. Testy: tests/test_aplikacja.py. Re-eksport z modułu natywnego `jarvo_rdzen`; logika:
rust/jarvo-rdzen/src/hq_podpowiedzi.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_podpowiedzi.rs.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_podpowiedzi import (BUDZET, CZEKA_MAKS, GENERATOR, POLOWICZNY_S, PRIORY,  # noqa: F401
                                              PROG, SCHEMAT, SILA_K, STARTERY, STARTERY_MAKS, STARTER_PO_ID,
                                              USPIENIE_S, WAGI, Nieznana, Nawyki, _wiersz_czeka, czeka_wiersze,
                                              id_startera, srednia, waga)
