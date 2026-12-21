"""Sesje omp jako rozmówcy panelu: re-eksport z modułu natywnego jarvo_rdzen.hq_omp_sesje.

Logika: rust/jarvo-rdzen/src/hq_omp_sesje.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_omp_sesje.rs,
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
    BUDZIK, DZIERZAWA_S, DZIERZAWA_WOLNA_S, KAWALEK, KLUCZ_RE, KOMENDY, LICZNIK_PUSTY,
    MYSLENIE, PLIK_KONFIGURACJI, PLIK_LICZNIKA, PLIK_MODELU, PLIK_OBCYCH, PLIK_SILNIKA,
    PLIK_ZATRZYMAJ, PLIK_ZWOLNIJ, Path, SESJA_RE, SILNIKI, STANY, START_S, TURA_RE,
    W_TLE_S, Wpis, ZMIENNA_SKRZYNKI, _DEKODER, _GLOWA, _NAZWA_KOMENDY, _NAZWA_ZMIENNEJ,
    _SYGNALY_KONCA, _VENV_HASZ, _ZMIANY, _ZMIENNA_RE, _arg, _bez_tury, _dolicz,
    _dolicz_usage, _dzierzawy, _epoka, _liczba, _na_galezi, _napis_po, _plik_klucza,
    _podsumowania, _podsumowania_lock, _podsumowanie_puste, _program_narzedzi, _rodzic,
    _sekrety_z, _slad_sesji, _tura_trwa, _wpis_drzewa, _wybor_skrzynki, _zapisz_wybor,
    _znajdz, _znak_skrzynki, argumenty_tury, bezpieczna, blokada_zajeta, czytaj_stan,
    czekajace, dataclass, datetime, dopisz, dzierzawa, env_sekretow, fcntl, field, json,
    komenda, komendy_czekajace, komendy_omp, konfig_silnika, licznik, log, model_skrzynki,
    myslenie_z_argumentow, nadawca_sygnalu, nazwa_komendy, nowa_tura, obce_tury, obudz,
    odcisk_sekretow, odswiez_sekrety, ogon, opcje_skrzynki, os, ostatni_ruch_s, plik_sesji,
    podsumowanie_sesji, pomocnicy, proces_skrzynki, proces_tury, program_omp, przebieg,
    re, rozmowcy, rozmiar_tury, secrets, shutil, signal, silnik_skrzynki, stan,
    subprocess, sygnal, sygnal_konca, sys, terminal_w_tle, threading, time, ustaw_model_skrzynki,
    ustaw_opcje_skrzynki, ustaw_silnik, w_tle, wpis_z, wpisy, wyslij, wycofaj,
    wynik_komendy, zapisz_atomowo, zapisz_silnik, zapisz_stan, zatrzymaj, zyje, _zmiana,
)
