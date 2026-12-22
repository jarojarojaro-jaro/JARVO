"""Mózg sesji omp: ten sam obieg wiedzy co u Jarva (docs/WIEDZA.md), podłączony do skrzynki sesji (jarvo/sesje_omp.py).
Re-eksport z modułu natywnego jarvo_rdzen; logika i opis pól: rust/jarvo-logika-wiedzy/src/mozg_sesji.rs, wiązanie z
Pythonem: rust/jarvo-py/src/mozg_sesji.rs, budowa modułu: rust/README.md.
"""
from .jarvo_rdzen.mozg_sesji import (URL, BEZ_ANALIZY, BLOKADA, CZEKA, CZEKAJACE, DZIENNIK, DZIENNIK_MAX_B,  # noqa: F401
                                     KANALY, LINKI_Z, NAGLOWEK_TABELI, NIEAKTUALNE, PIERWSZENSTWO_DO, POWTORZEN_LINKU,
                                     RRF_K, SEKCJA_LINKOW, STRESZCZENIE, TRESC_LINKU, WYCIAG, ZAPYTANIE, Konfig,
                                     W, _REPO, _arsenal, _blokada, _czekajace, _dziennik, _igla, _komorka, _komorki,
                                     _linia_notatki, _lista, _modul, _notatka_mapy, _ostatnie, _pliki_bazy,
                                     _ranking_zewnetrzny, _rel_rejestru, _sciezka, _sprawdz_linki, _tresci_linkow,
                                     _wiersz_rejestru, _zapisz_czekajace, _zapisz_tekst, _zmien_wiersz, blok,
                                     dopisz_wiersz, gdzie_link, graf, klucz_linku, konfig, linki_wiadomosci, mapa,
                                     notatki_bloku, ocena, odswiez_po_turze, po_turze, przypomnienie, skarbiec,
                                     sprawdz_linki, stan, stan_linku, stan_wektorow_instalacji, szukaj, tekst_zapytania,
                                     tozsamosc, zarejestruj, zapisz_graf, zloz_tozsamosc)
