#!/usr/bin/env python3
"""IndexNow: klucz strony i zgłoszenie adresów z sitemapy po wdrożeniu (tylko biblioteka standardowa).

    python3 indexnow.py klucz <projekt>/public [--json]
    python3 indexnow.py zglos https://domena.pl [--katalog <projekt>/public | --klucz KLUCZ]
                        [--url ADRES ...] [--na-sucho] [--json]

klucz   tworzy w katalogu (public/ projektu Astro, trafia do dist/) plik `<klucz>.txt` z kluczem (32 znaki hex).
        Katalog ma już ważny plik klucza → zwraca go bez zmian. Klucz jest jawny z założenia (leży na stronie).
zglos   1) klucz z --klucz albo z pliku klucza w --katalog, 2) adresy z --url albo z sitemapy produkcyjnej
        (wpisy `Sitemap:` z robots.txt, /sitemap-index.xml, /sitemap.xml; indeks sitemap rozwijany, .xml.gz też),
        tylko z hosta strony, 3) sprawdza, że https://<host>/<klucz>.txt zwraca klucz (bez tego nic nie wysyła),
        4) POST do https://api.indexnow.org/indexnow po 10 000 adresów. Wyszukiwarki IndexNow (m.in. Bing, Yandex,
        Seznam, Naver) dzielą się zgłoszeniami, więc jedno zgłoszenie wystarcza. Google IndexNow nie obsługuje
        (sitemap w Search Console). --na-sucho: kroki 1–3 i lista adresów, bez wysyłki.
        Nie zgłasza podglądów: localhost, adres IP i tymczasowe linki *.trycloudflare.com są odrzucane.

Kod wyjścia 0 przy odpowiedzi 200 albo 202 (202 = klucz jeszcze sprawdzany, adresy przyjęte), inaczej 1.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-web', 'scripts', 'indexnow.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen import profiles_indexnow as _rdzen  # noqa: E402
from jarvo.jarvo_rdzen.profiles_indexnow import (API, KLUCZ_WZOR, LIMIT_MAPY, MAKS_MAP, ODPOWIEDZI,  # noqa: E402,F401
                                                PACZKA, PODGLADY, UA, adres_podgladu, adresy_z_sitemap,
                                                klucz_z_pliku, lokacje, mapy_startowe, pobierz, rozpakuj,
                                                tylko_host, utworz_klucz, wyslij, znajdz_klucz)

_pobierz_rdzen = pobierz
_wyslij_rdzen = wyslij


def zglos(a, pobierz_=None, wyslij_=None):
    if not pobierz_:
        pobierz_ = None if pobierz is _pobierz_rdzen else pobierz
    if not wyslij_:
        wyslij_ = None if wyslij is _wyslij_rdzen else wyslij
    return _rdzen.zglos(a, pobierz_, wyslij_)


def main(argv=None):
    pobierz_fn = None if pobierz is _pobierz_rdzen else pobierz
    wyslij_fn = None if wyslij is _wyslij_rdzen else wyslij
    return _rdzen.main(argv, pobierz=pobierz_fn, wyslij=wyslij_fn)


if __name__ == "__main__":
    _sys.exit(main())
