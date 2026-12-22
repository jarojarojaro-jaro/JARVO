"""Panel w sieci Tailscale: `jarvo panel siec on|off|status|wyloguj` i `jarvo panel klucz` (docs/HQ.md „Panel
w sieci”, docs/NATYWNIE.md H10, I11 i N06). Re-eksport z modułu natywnego jarvo_rdzen; logika:
rust/jarvo-logika-instalacji/src/panel_siec.rs, wiązanie z Pythonem: rust/jarvo-py/src/panel_siec.rs, budowa modułu: rust/README.md.
"""
from jarvo.jarvo_rdzen.panel_siec import (CZEKANIE_NA_PANEL, CZAS_TAILSCALE, NAZWA, NO_WINDOW, RESOLVER_TAILSCALE,  # noqa: F401
                                          SIEC_TAILSCALE, SIEC_TAILSCALE_6, BladSieci, adres_trasy, adresy, dodaj_polecenia,
                                          do_statusu, opis_do_statusu, opis_stanu, polecenie_https, polecenie_klucz,
                                          polecenie_off, polecenie_on, polecenie_status, polecenie_wyloguj,
                                          program_tailscale, sciezki, serve, siec, sprawdzenia, sprawdz_nasluch, tailscale,
                                          wazne_klucze, waznosc, z_tailscale_status)
