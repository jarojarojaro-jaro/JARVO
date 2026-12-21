"""Autostart nadzorcy Jarva (docs/NATYWNIE.md: H22, c2 „Autostart”, N08 `jarvo autostart on/off/status`, D08).

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-rdzen/src/autostart.rs, wiązanie z Pythonem:
rust/jarvo-py/src/autostart.rs, budowa modułu: rust/README.md.
"""
from .jarvo_rdzen.autostart import (CO_ILE, DOMYSLNE, ETYKIETA, JEDNOSTKA, KLUCZ_RUN, LAUNCHCTL, LIMIT_ZATRZYMANIA,  # noqa: F401
                                    NAZWA_ZMIENNEJ, NS, OPOZNIENIE, POCZATEK_CYKLU, PRZERWA_LAUNCHCTL, SYSTEMY,
                                    WYNIK_DZIALA, WYZWALACZE, WZOR_NAZWA_ZMIENNEJ, XDG, ZNACZNIK, BladAutostartu,
                                    _czytaj_xml,
                                    _przyrostek, _schtasks, _sid, _systemctl, _uid, _uzytkownik_posix,
                                    _uzytkownik_windows, _wylaczony_w_launchd, etykieta_agenta, jednostka_systemd,
                                    nazwa_jednostki, nazwa_zadania, plist_agenta, stan, system_biezacy, wlacz, wylacz,
                                    xml_zadania, zmienne_uslugi)
