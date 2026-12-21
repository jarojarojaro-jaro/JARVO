"""Autostart nadzorcy Jarva (docs/NATYWNIE.md: H22, c2 „Autostart”, N08 `jarvo autostart on/off/status`, D08).

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-rdzen/src/autostart.rs, wiązanie z Pythonem:
rust/jarvo-py/src/autostart.rs, budowa modułu: rust/README.md.
"""
from .jarvo_rdzen.autostart import (CO_ILE, DOMYSLNE, ETYKIETA, JEDNOSTKA, KLUCZ_RUN, LAUNCHCTL, LIMIT_ZATRZYMANIA,  # noqa: F401
                                    NAZWA_ZMIENNEJ, NS, OPOZNIENIE, POCZATEK_CYKLU, PRZERWA_LAUNCHCTL, SYSTEMY,
                                    WYNIK_DZIALA, WYZWALACZE, WZOR_NAZWA_ZMIENNEJ, XDG, ZNACZNIK, BladAutostartu,
                                    czytaj_xml as _czytaj_xml, etykieta_agenta, jednostka_systemd, nazwa_jednostki,
                                    nazwa_zadania, plist_agenta, przyrostek as _przyrostek, schtasks as _schtasks,
                                    sid as _sid, stan, system_biezacy, systemctl as _systemctl, uid as _uid,
                                    uzytkownik_posix as _uzytkownik_posix, uzytkownik_windows as _uzytkownik_windows,
                                    wlacz, wylacz, wylaczony_w_launchd as _wylaczony_w_launchd, xml_zadania,
                                    zmienne_uslugi)
