"""Hermes natywnie z przypięcia (docs/NATYWNIE.md: H01, H02, H03, H13, H16, H23, H24, I13; c3 punkt 5, c4):
re-eksport z modułu natywnego jarvo_rdzen. Logika: rust/jarvo-logika-instalacji/src/hermes.rs, wiązanie z Pythonem:
rust/jarvo-py/src/hermes.rs, budowa modułu: rust/README.md.
"""
from . import przenosne, srodowisko  # noqa: F401
from .sciezki import WINDOWS, Uklad  # noqa: F401
from .jarvo_rdzen.hermes import (APP, BEZ_NARZEDZI_PM, BEZPIECZNE, CZAS_CLI, GIT_C, ODCHUDZANIE, PIECZEC,  # noqa: F401
                                 PLIKI_BRANDINGU, PLIK_PTH, PROBY_GIT, PROBY_PNPM, PRZERWA_GIT_S, PRZERWA_PNPM_S,
                                 SIEC_GIT, SIEC_PNPM, UV_ZOSTAJE, ZAMKI_PNPM, ZNACZNIK, ZNACZNIK_WEB, BladHermesa,
                                 _ANSI, _BEZ_CWD, _BEZ_WSPARCIA, _DODATEK, _POSTEP, _PROFIL, _SHA, _STAN_PM,
                                 _URL_Z_HASLEM, _WERSJA, _ZAMEK_WHICH, _bajty, _baza, _bez, _bez_sekretow, _checkout,
                                 _config_get, _cytat_bash, _dom_windows, _dopisz_sciezke, _dowiaz_srodowisko, _env_cli,
                                 _env_git, _env_pm, _env_pnpm, _git_z_sieci, _gotowy, _head, _jawne, _katalogi_path,
                                 _klucze_profilu, _koncowka, _linia_latki, _linia_vite, _ma_konsole, _odchudz, _pieczec,
                                 _pin, _pm, _powloka_windows, _program, _przenies, _przygotuj_powloke, _skrot_dista,
                                 _srodowisko_pm, _strumien, _szukaj, _ta_sama, _teraz, _uruchomienie, _usun_drzewo,
                                 _usun_node_modules, _usun_zbedne_srodowiska, _ustaw, _web_gotowy, _wyklucz, _wywolaj,
                                 _zainstaluj, _zaleznosci, _zamki_pnpm, _zmienna, argv_hermesa, dist_jarva, dom_pm,
                                 katalog_checkoutu, konfiguracja_bezpieczna, sklep_pm, skrot_srodowiska, web_dist, wersja)


def zainstaluj(u, pin, *, git, python, log=print):
    """Checkout przypiętego commitu Hermesa i środowisko z pm; zamek: u.stan / "hermes.lock" (logika w Rust)."""
    return _zainstaluj(u, pin, git=git, python=python, log=log)
