"""Skarbiec i rutyny natywnie: `jarvo wiedza`, `jarvo rutyny` (docs/NATYWNIE.md, etap E7: K02, K03, K07, K08, H06,
decyzja I36): re-eksport z modułu natywnego jarvo_rdzen. Logika: rust/jarvo-logika-wiedzy/src/wiedza_cli.rs, wiązanie z
Pythonem: rust/jarvo-py/src/wiedza_cli.rs, budowa modułu: rust/README.md.
"""
import os as _os
import sys as _sys

if __package__ in (None, ""):                         # `python jarvo/wiedza_cli.py`: pakiet jarvo z katalogu wyżej
    _sys.path.insert(0, _os.path.dirname(_os.path.dirname(_os.path.abspath(__file__))))

from jarvo import instalator, przenosne, sciezki, srodowisko  # noqa: E402,F401
from jarvo.sciezki import Uklad  # noqa: E402,F401
from jarvo.jarvo_rdzen.wiedza_cli import (  # noqa: E402,F401
    CZAS_HERMESA, ID_RUTYNY, KOMPILACJA_STARA_S, LINUX, POWOD_MOZGU, PROFIL, RUTYNY, SCIEZKA_KORZENIA_MAKS,
    SKRYPT_MOZGU, WINDOWS, _SEKRET_W_TEKSCIE, _app, _bez_tokenu, _brak_instalacji, _checkout, _dysk_sieciowy,
    _git, _hermes_cron, _json, _kiedy, _na_pierwszym_planie, _proces_z_modelem, _python_hermesa, _sk_ix, _szkice,
    _uruchamialna, _uruchom_hermesa, _wynik, _zainstalowane, archiwizuj_briefy, catch_up_wylaczony,
    dodaj_polecenia, instalator_rada, konfig, linger, long_paths, main, mozg_podlaczony, najdluzsza_sciezka,
    opis_kompilacji, opis_rutyn, polecenie_kompilacji, polecenie_rutyny, polecenie_wiedza_doctor,
    polecenie_wiedza_indeksuj, polecenie_wiedza_klucze, polecenie_wiedza_kompiluj, polecenie_wiedza_lint,
    polecenie_wiedza_porzadki, polecenie_wiedza_status, pora_kompilacji, profil, przelacz_rutyny, rutyny_czekaja,
    rutyny_dzialaja, rutyny_ids, skarbiec, sprawdz_brame, sprawdz_dlugie_sciezki, sprawdz_fts5_hermesa,
    sprawdz_git_skarbca, sprawdz_kompilacje, sprawdz_lint, sprawdz_rutyny, sprawdz_skarbiec, sprawdz_wektory,
    sprawdzenia, stan_rutyn, stan_skarbca, synchronizowany, wdroz_flote, wiedza_lib, wlacz_po_mozgu,
)

if __name__ == "__main__":
    _sys.exit(main())
