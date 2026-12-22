"""Tesseract z conda-forge przez pixi (docs/NATYWNIE.md: E05, L04, I22, I23; vendor/pixi/tesseract): re-eksport
z modułu natywnego jarvo_rdzen. Logika i opis: rust/jarvo-logika-instalacji/src/tesseract.rs, wiązanie z Pythonem:
rust/jarvo-py/src/tesseract.rs, budowa modułu: rust/README.md.
"""
from . import przenosne, srodowisko  # noqa: F401
from .sciezki import WINDOWS, Uklad  # noqa: F401
from .jarvo_rdzen.tesseract import (KONFIGURACJE, MODEL, PLATFORMY_PIXI, PLIKI_PROJEKTU, PROJEKT, WSP_CONDA,  # noqa: F401
                                    WSP_JEZYKOW, ZAMEK, ZNACZNIK, BladTesseracta, _PACZKA, _PACZKA_SRODOWISKA,
                                    _PLATFORMA_LOCKA, _ROZMIAR, _kopiuj_konfiguracje, _porzadki, _sha256, _usun_jezyki,
                                    env_pixi, gotowy, katalog, katalogi_tessdata, miejsce, program, projekt,
                                    rozmiary_paczek, srodowisko_pixi, sprawdz, sprzatnij_cache, wersja, wpis_spisu,
                                    zainstaluj, zainstalowany)
