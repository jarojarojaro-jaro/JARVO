"""Telefon testowy Twórcy aplikacji: `jarvo android status|on|off|ekran` (docs/NATYWNIE.md: N12, U04, U05, E13, F08).
Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-logika-instalacji/src/android.rs, wiązanie z Pythonem:
rust/jarvo-py/src/android.rs, budowa modułu: rust/README.md. Moduł działa też sam:
`python -I -X utf8 jarvo/android.py status`.
"""
from __future__ import annotations

import os as _os
import sys as _sys

if __package__ in (None, ""):                         # `python jarvo/android.py`: pakiet jarvo z katalogu wyżej
    _sys.path.insert(0, _os.path.dirname(_os.path.dirname(_os.path.abspath(__file__))))

from jarvo import przenosne, przy_uzyciu, sciezki, srodowisko  # noqa: E402, F401
from jarvo.sciezki import WINDOWS, Uklad  # noqa: E402, F401
from jarvo.srodowisko import proces_floty  # noqa: E402, F401
from jarvo.jarvo_rdzen.android import (ADRES, CO_ZMIENIAJA, CZAS_ADB, JAK_PODLACZYC, KLUCZE_ADB, KOD,  # noqa: E402, F401
                                       LICENCJA_URL, OCZEKUJE, PLATFORM_TOOLS, PODGLAD_HQ, PRZYWROCENIA,
                                       RADY, SCRCPY, SERIAL, STAN, STANY, ZNANE_HOSTY, _android_wersja,
                                       _bez_instalacji, _katalogi_adb, _odmowa_floty, _opis_urzadzenia, _sha,
                                       _teraz, _urzadzenie_floty, _w_korzeniu, _wynik, _zapewnij_adb, adb,
                                       dokoncz_slady, dodaj_polecenia, dom_adb, env_adb, katalog_adb,
                                       katalog_klucza, klucz_wlasciciela, lista_urzadzen, main, opis_stanu,
                                       plik_logu_adb, polecenie_ekran, polecenie_off, polecenie_on,
                                       polecenie_status, przywroc_zalegle, sprawdzenia, stan_androida,
                                       slady_po, slady_przed, scrcpy, tekst_licencji, uruchom_adb, uruchom_okno,
                                       urzadzenia, wersja_adb, wybierz, zalegle_przywrocenia, zapisz_stan,
                                       zgoda_na_licencje)

if __name__ == "__main__":
    _sys.exit(main())
