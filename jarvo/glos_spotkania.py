"""Nagrania głosu Jarva do pierwszego spotkania (docs/HQ.md „Pierwsze spotkanie”): pobierane przy instalacji i `jarvo
update`, bo w repo Classic nie ma dźwięku, a przy otwarciu widoku jest już za późno.

Źródło: publiczne repo JARVO pod przypiętym commitem (REWIZJA), bez konta i bez API; każdy plik ma tu rozmiar i sumę
sha256. Głos jest własny (ElevenLabs Voice Design, plan z prawem do użytku komercyjnego; LICENCJE.md w źródle). Kwestie
mówią słowo w słowo to, co `mowa.<kwestia>` w hq/web/src/37-poznajmy.js: zmiana tekstu wymaga nowego nagrania i sumy.
Cel: `<dane>/jarvo/glos-spotkania/<pl|en>/<kwestia>.mp3`, osobno w każdej instalacji (JARVO_ROOT); podaje je
hq/plugin/spotkanie.py. Brak sieci niczego nie zatrzymuje: Jarvo mówi wtedy lektorem albo głosem przeglądarki.
Testy: tests/test_spotkanie.py.
"""
from __future__ import annotations

import hashlib
import http.client
import os
import urllib.request
from pathlib import Path
from typing import Callable

from jarvo import pobieracz
from jarvo.sciezki import Uklad

KATALOG = "glos-spotkania"
REWIZJA = "65d0f0628c402cb2c20ff8277f332dace4460bfd"
ZRODLO = f"https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/{REWIZJA}/hq/web/glos"
LIMIT_S = 15.0
# (język, kwestia) → (rozmiar w bajtach, sha256)
NAGRANIA: dict[tuple[str, str], tuple[int, str]] = {
    ("en", "cel"): (23924, "4f80f6c85ea5ce82db44dcb17563028f566c310401813e43a2d147ff9c67327c"),
    ("en", "firma"): (26780, "e700475a095753a5965f5c33d4a368bc16ee32c924f5668e2b221bbe655caa34"),
    ("en", "firma_nazwa"): (20060, "1dba649f6949a712df3789f425bb9461482d03661c8bed030b3ba1124515d02f"),
    ("en", "gotowe"): (12836, "a850f664ccd54312616403f696ecf2868346b408a2e781766307ccf00f5f4e23"),
    ("en", "historia"): (43580, "c106263be0a80abf6f1a76a8c48c6e41a4180d5749e18d3af9d8d9681230dc8a"),
    ("en", "imie"): (24428, "9d03580fcdf57b92abde8e03b8a28d4b669d9c739ffb673e8ff86ee2fbbea11f"),
    ("en", "mam_mozg"): (30140, "cbb98f09ff1af738329674bda6f6f74d98cf1d048a2dd02965d1333050ac48be"),
    ("en", "mozg"): (35348, "634f5e20d99e78a9ec17f9ac1f340d5400578067139b97d6b8a8c018940967fa"),
    ("en", "mozg_zapisane"): (37364, "fa8ab610afa2eda1a3af534b87f2151e433bd76117271a179143d82459995c49"),
    ("en", "pokaz_film"): (29132, "c565a40b436273da9460ee3628ac3763843670b2c957e14074131b008decd3a8"),
    ("en", "pokaz_komputer"): (30476, "67b8cca92b3797c80b7ea04976128c43d7679c1a3e6b46d1fcf7e330670e5b33"),
    ("en", "pokaz_research"): (29132, "5bb09819da2374ea614aef7e31ee4a2cadb6024bd5f49781cc96cb3c1bff618d"),
    ("en", "pokaz_strona"): (30140, "a78b87a930b8d379fe952af8f2e07d34336fb0da7141f98a3b2f0b5701e602c2"),
    ("en", "zajecie"): (23924, "88202de4c18e786d07caaca32243d9716fd594f06b5ba2fd2da76d033cc85b8f"),
    ("pl", "cel"): (25772, "ded741c704f9080e651ab3c5d743419ac8007fc569eade4a6c3bcf583c49e575"),
    ("pl", "firma"): (26780, "297530711c0ed4bed77156245ba30459f753532bcfd3b79d85a75338611f6db7"),
    ("pl", "firma_nazwa"): (20732, "141bde61461339924a32aa2f8d3dd6e6fb0ddbee509eac2a4bb3573188c2e486"),
    ("pl", "gotowe"): (16196, "87cb9ab7036a6d947285731fe2151d8b250be4309a1c853848a4ae9ac4ee5622"),
    ("pl", "historia"): (49628, "a8f61d7a1d39483e38a0c85b2416455b46900d7ab70a02d857aec725f42923df"),
    ("pl", "imie"): (25772, "0c49ccaeff011666ab10bea1ef47c56b1008dbf35e769469b197ed905367f01c"),
    ("pl", "mam_mozg"): (32660, "c1c3185f7b243df3fb755eac0d45e9961b17e80b51e953fae305132f32392a0a"),
    ("pl", "mozg"): (35348, "65ef80b9f10bb0863f6e037b124160513869c7b022c30c075253d5c09db57189"),
    ("pl", "mozg_zapisane"): (37028, "ce4bae7082125422c795c946107846cf8b9a60714ad43df64b4368dc0e7c749a"),
    ("pl", "pokaz_film"): (28796, "b4806616554d456a7aba45364de26ead7ba41436dbd2978903a28f76f4412594"),
    ("pl", "pokaz_komputer"): (31988, "64e1840d88c167939f81f67254c74ac709480d5e23e8aed3f1ba7106f444181d"),
    ("pl", "pokaz_research"): (34676, "8b0f178ee0fe3a5d189376f2478452bffc01f861d9692c9052d827b8ec51c9e5"),
    ("pl", "pokaz_strona"): (30644, "4362c376d8a556642373f5bd7ca15ed919e62d3076ae69356ad717fc33132d6c"),
    ("pl", "zajecie"): (23588, "09158e99ea81a4c6d92a491c4b5d2d29383eadb0099de689231fc8ad53e52da8"),
}


def katalog(u: Uklad) -> Path:
    return u.jarvo_dane / KATALOG


def _gotowy(p: Path, rozmiar: int, suma: str) -> bool:
    try:
        return p.stat().st_size == rozmiar and pobieracz.sha256_pliku(p) == suma
    except OSError:
        return False


def _pobierz(url: str, cel: Path, rozmiar: int, suma: str) -> None:
    """Jedna próba z krótkim limitem; plik trafia na miejsce dopiero ze zgodną sumą. Własna, a nie
    `pobieracz.pobierz`: tam 7 prób z przerwami do 30 s, za długo na dodatek do instalacji."""
    zadanie = urllib.request.Request(url, headers={"User-Agent": pobieracz.AGENT})
    with urllib.request.urlopen(zadanie, timeout=LIMIT_S) as odp:         # noqa: S310 (stały adres https)
        dane = odp.read(rozmiar + 1)
    if len(dane) != rozmiar or hashlib.sha256(dane).hexdigest() != suma:
        raise pobieracz.BladPobierania(f"{cel.name}: suma sha256 się nie zgadza")
    cel.parent.mkdir(parents=True, exist_ok=True)
    czesc = cel.with_name(f".{cel.name}.{os.getpid()}.czesc")
    try:
        czesc.write_bytes(dane)
        os.replace(czesc, cel)
    finally:
        czesc.unlink(missing_ok=True)


def zainstaluj(u: Uklad, log: Callable[[str], None] = print, *, zrodlo: str = ZRODLO) -> bool:
    """Dociąga brakujące i nieaktualne nagrania. False = czegoś brakuje (pierwszy błąd kończy próbę, instalacja idzie
    dalej); następna aktualizacja zaczyna od tego, czego nie ma."""
    kat = katalog(u)
    brak = [(j, k, r, s) for (j, k), (r, s) in NAGRANIA.items() if not _gotowy(kat / j / f"{k}.mp3", r, s)]
    if not brak:
        log(f"głos spotkania: gotowy ({len(NAGRANIA)} nagrań)")
        return True
    try:
        for jezyk, kwestia, rozmiar, suma in brak:
            _pobierz(f"{zrodlo}/{jezyk}/{kwestia}.mp3", kat / jezyk / f"{kwestia}.mp3", rozmiar, suma)
    except (OSError, http.client.HTTPException, pobieracz.BladPobierania):      # URLError i limit czasu to OSError
        log("głos spotkania: nie pobrano nagrań, Jarvo mówi lektorem; pobiorą się przy następnej aktualizacji")
        return False
    log(f"głos spotkania: pobrany ({len(NAGRANIA)} nagrań)")
    return True
