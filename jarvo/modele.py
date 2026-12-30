"""Modele z manifestu do `<dane>/jarvo/models` (docs/NATYWNIE.md: V02, V03, V07, V10, D06, I39; c3 krok 8).

Sekcja `modele` manifestu: pliki niezależne od platformy z przypiętej rewizji repo modelu (adres z commitem, sha256,
rozmiar). Instalator pobiera modele z `kiedy: instalacja` (bez pola: instalacja): lektory Matcha-TTS-PL i Paradee,
Indra OCR, języki Tesseracta, fonty Noto i e5-small (wektory skarbca wiedzy); Parakeet, Silero, MODNet i YuNet
przyjdą przy pierwszym użyciu.
Każdy plik przez jarvo/pobieracz.py (suma przed użyciem, pasek, wznawianie). Obok plików `JARVO-ZRODLO.txt` jak
w obrazie (skąd, która rewizja, licencja) i znacznik `.jarvo-model.json`: po zmianie pliku instalator ponownie
sprawdza sumy, a niezmienionych modeli nie musi czytać z dysku ani pobierać z sieci.

Wpis `model-<nazwa>` w `<stan>/narzedzia.json` daje procesom Jarva katalog modelu w zmiennej, której szukają skrypty
floty (ZMIENNE: jarvo-tts, ocr.py, Tesseract); pozostałe modele czytają JARVO_MODELS_DIR.
"""
from __future__ import annotations

import json
import stat
from pathlib import Path
from typing import Callable

from . import pobieracz, przenosne, srodowisko

ZNACZNIK = ".jarvo-model.json"
ZRODLO = "JARVO-ZRODLO.txt"
# zmienne procesów Jarva z katalogiem modelu (domyślne wartości skryptów to ścieżki obrazu /opt/jarvo/models)
ZMIENNE = {"matcha-pl": "JARVO_TTS_MATCHA_DIR", "paradee": "JARVO_TTS_MODEL_DIR", "indra-ocr": "INDRA_OCR_MODEL_DIR",
           "fonty-noto-sans": "JARVO_FONTY_NOTO_SANS", "fonty-noto-emoji": "JARVO_FONTY_NOTO_EMOJI"}


class BladModelu(RuntimeError):
    """Model się nie pobrał (komunikat po polsku)."""


def do_instalacji(modele: dict) -> list[str]:
    return [n for n, m in modele.items() if isinstance(m, dict) and (m.get("kiedy") or "instalacja") == "instalacja"]


def katalog(katalog_modeli: Path, model: dict) -> Path:
    return Path(katalog_modeli) / str(model["katalog"])


def _opis(nazwa: str, model: dict) -> str:
    return (f"{nazwa}: pliki bez zmian z {model.get('zrodlo', '?')} w rewizji {model.get('rewizja', '?')}.\n"
            f"Licencja: {model.get('licencja', '?')}. Rola: {model.get('rola', '?')}.\n"
            "Pobrane przez instalator Jarva z sumą sha256 każdego pliku (vendor/natywne.yaml, sekcja modele; "
            "przegląd: vendor/zrodla.yaml).\n")


def _znacznik(kat: Path, model: dict, *, mlx: bool = False) -> dict:
    """Tożsamość i czasy pliku unieważniają poprzednią weryfikację również po zamianie na plik tej samej długości."""
    pliki = {}
    for p in model.get("pliki") or []:
        s = (kat / p["cel"]).stat()
        if not stat.S_ISREG(s.st_mode) or (p.get("rozmiar") and s.st_size != int(p["rozmiar"])):
            raise BladModelu(f"{p['cel']}: niezgodny typ lub rozmiar pliku modelu")
        suma = (p.get("sha256") or p.get("git_oid") or "") if mlx else p["sha256"]
        pliki[p["cel"]] = [suma, p.get("rozmiar"), s.st_size, s.st_dev, s.st_ino, s.st_mtime_ns, s.st_ctime_ns]
    return {"rewizja": model.get("rewizja"), "format": "mlx" if mlx else "sha256", "pliki": pliki}


def gotowy(kat: Path, model: dict, *, mlx: bool = False) -> bool:
    """Stary lub niezgodny znacznik kieruje pliki do sprawdzenia sum przed ponownym użyciem."""
    zapis = srodowisko.wczytaj_json(kat / ZNACZNIK)
    if not zapis:
        return False
    try:
        return zapis == _znacznik(kat, model, mlx=mlx)
    except (OSError, BladModelu):
        return False


def wpis_spisu(nazwa: str, model: dict, kat: Path) -> dict:
    zmienna = ZMIENNE.get(nazwa)
    return {"wersja": str(model.get("rewizja") or "?")[:12], "katalog": str(kat), "bin": [],
            "env": {zmienna: str(kat)} if zmienna else {}}


def zainstaluj(nazwa: str, model: dict, katalog_modeli: Path, *, log: Callable[[str], None] = print,
               pasek: bool = True, postep=None) -> tuple[dict, bool]:
    """Model `nazwa` do `<katalog_modeli>/<katalog>`; zwraca (wpis narzedzia.json, czy coś pobrano/zapisano)."""
    kat = katalog(katalog_modeli, model)
    if gotowy(kat, model):
        if postep is not None:
            razem = sum(int(p.get("rozmiar") or 0) for p in model.get("pliki") or [])
            postep(razem, razem, nazwa)
        return wpis_spisu(nazwa, model, kat), False
    mb = sum(int(p.get("rozmiar") or 0) for p in model.get("pliki") or []) / 1e6
    log(f"model {nazwa}: {len(model.get('pliki') or [])} plików, {mb:.0f} MB (rewizja "
        f"{str(model.get('rewizja'))[:12]})")
    try:
        pobieracz.zainstaluj_model(nazwa, model, katalog_modeli, pasek=pasek, postep=postep)
    except pobieracz.BladPobierania as e:
        raise BladModelu(str(e)) from None
    przenosne.zapisz_atomowo(kat / ZRODLO, _opis(nazwa, model))
    przenosne.zapisz_atomowo(kat / ZNACZNIK, json.dumps(_znacznik(kat, model), ensure_ascii=False, indent=2) + "\n")
    return wpis_spisu(nazwa, model, kat), True
