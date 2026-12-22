"""Twarde zasady Komputera Jarva (etap K2, docs/KOMPUTER.md §6): re-eksport z modułu natywnego
jarvo.jarvo_rdzen.infra_zasady. Logika: rust/jarvo-logika-komputera/src/infra_zasady.rs, wiązanie z Pythonem:
rust/jarvo-py/src/infra_zasady.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-3:] == ('infra', 'komputer', 'zasady.py') and (_tu.parents[2] / "jarvo").is_dir():
    _app = str(_tu.parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.infra_zasady import (ADRES_ZAKAZANY, ALT_DOZWOLONE, CZEKAJ, CZLOWIEK, DOSTEPNE, DZIALANIA,  # noqa: F401
                                           EKRAN_SESJI, GDZIE_WLASCICIEL, INSTRUKCJE, KARTA, KATEGORIE, KLUCZE_KONFIGURACJI,
                                           KLAWISZE_AKTYWUJACE, KLAWISZE_ENTER, Kontekst, MODY, MODYFIKATORY, NIEZNANY,
                                           OD_NOWA, ODCZYT, ODCZYT_EKRANU, ODMOWA, OPIS_KATEGORII, POLE_PLATNOSCI,
                                           PRZEGLADARKA, PROGRAM_PRZEGLADARKI, ROLE_DZIALANIA, ROLE_HASLA, SESJA,
                                           SESJA_BEZ_EKRANU, SEKRETY, SKROTY_ZAKAZANE, TAK, WIDOK, WRAZLIWE,
                                           WRAZLIWE_CALE, WSTRZYMANE, WZORCE_KATEGORII, Werdykt, ZMIANY_EKRANU, ZNACZNIK,
                                           Zgody, bez_zgody as _bez_zgody, celowane as _celowane,
                                           etykieta as _etykieta, formularz_wrazliwy, kategoria, luhn,
                                           napis as _napis, numery_kart, ocen, opis, pokaz as _pokaz,
                                           pole_platnosci, przycisk_wrazliwy, przywroc_maske_hasel,
                                           rola as _rola, skrot as _skrot, ustaw_maske_hasel, ukryj_sekrety,
                                           ukryj_w_strukturze, wieloliniowe, w_formularzu,
                                           wrazliwa_etykieta as _wrazliwa_etykieta, wynik_odmowy)
