"""Sesje omp jako rozmówcy panelu: re-eksport z modułu natywnego jarvo_rdzen.hq_omp_sesje.

Logika: rust/jarvo-logika-panelu/src/hq_omp_sesje.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_omp_sesje.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_omp_sesje import (  # noqa: F401
    BUDZIK, DZIERZAWA_S, DZIERZAWA_WOLNA_S, KAWALEK, KLUCZ_RE, KOMENDY,
    LICZNIK_PUSTY, MYSLENIE, PLIK_KONFIGURACJI, PLIK_LICZNIKA, PLIK_MODELU, PLIK_OBCYCH,
    PLIK_SILNIKA, PLIK_ZATRZYMAJ, PLIK_ZWOLNIJ, SESJA_RE, SILNIKI, STANY, START_S, TURA_RE,
    W_TLE_S, Wpis, ZMIENNA_SKRZYNKI, argumenty_tury, bezpieczna, blokada_zajeta, czekajace,
    czytaj_stan, dopisz, dzierzawa, env_sekretow, konfig_silnika, komenda, komendy_czekajace,
    komendy_omp, licznik, log, model_skrzynki, myslenie_z_argumentow, nadawca_sygnalu,
    nazwa_komendy, nowa_tura, obce_tury, obudz, odcisk_sekretow, odswiez_sekrety, ogon,
    opcje_skrzynki, ostatni_ruch_s, plik_sesji, podsumowanie_sesji, pomocnicy, powiaz_wtyczke,
    proces_skrzynki, proces_tury, program_omp, przebieg, rozmowcy, rozmiar_tury, silnik_skrzynki,
    stan, sygnal, sygnal_konca, terminal_w_tle, ustaw_model_skrzynki, ustaw_opcje_skrzynki,
    ustaw_silnik, w_tle, wpis_z, wpisy, wynik_komendy, wyslij, wycofaj, zapisz_atomowo,
    zapisz_silnik, zapisz_stan, zatrzymaj, zyje,
)
powiaz_wtyczke(globals())
