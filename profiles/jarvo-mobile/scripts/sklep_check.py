#!/usr/bin/env python3
"""Lista kontrolna przed wysłaniem do App Store i Google Play: 44 punkty z docs/MOBILE.md §8, każdy z dowodem,
najmniejszą poprawką i podstawą (numer wytycznej albo zasada sklepu).

    sklep_check.py <app> [--aab plik.aab] [--ipa plik.ipa] [--apk plik.apk] [--zgodnosc zgodnosc.yaml]
                   [--bez-sieci] [--json]
    sklep_check.py potwierdz <app> <nr> --kto właściciel --uwaga "…"     # punkt pół / ręczny sprawdzony przez człowieka

Czyta to, co sklepy faktycznie dostaną:
- konfigurację po wtyczkach (`npx expo config --type introspect`: Info.plist i uprawnienia Androida bez prebuilda;
  `--type public`: tylko to, co ustawiła aplikacja);
- zbudowane pliki, jeśli są (`--aab` / `--ipa` / `--apk` albo najnowsze w `out/build/`): manifest AAB (protobuf aapt2),
  wyrównanie bibliotek `.so` do 16 KB (nagłówki ELF), Info.plist i PrivacyInfo.xcprivacy z IPA, paczka JS;
- metadane: `store.config.json` (EAS Metadata, App Store) i karta Google w układzie fastlane supply
  (`out/sklep/google/pl-PL/{title,short_description,full_description}.txt`, `images/`);
- obrazy (nagłówek PNG: typ koloru 4/6 albo tRNS = kanał alfa) i adresy (2xx po przekierowaniach).

Tryby punktów: auto = skrypt rozstrzyga, błąd blokuje wysłanie; pół = skrypt zbiera dowody, człowiek potwierdza;
ręcznie = punkt dla właściciela w konsoli sklepu. Potwierdzenia: `out/sklep/potwierdzenia.json`.
Wynik: `out/sklep/check.json` i `out/sklep/CHECK.md`. Kod: 0 = brak błędów auto, 1 = są błędy auto, 2 = złe wejście.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-mobile', 'scripts', 'sklep_check.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
if str(_tu.parent) not in _sys.path:
    _sys.path.insert(0, str(_tu.parent))

from jarvo.jarvo_rdzen.profiles_sklep_check import (
    AI_PACZKI, AI_WZORCE, ANDROID_MODULY, ANGIELSKIE, Build, DEKLAROWANE, DWA_ETAPY, EMOJI,
    FOREGROUND_TYPY, GRUPY, IAP_PACZKI, INWENTARZ, KONKURENCJA, Kontekst, LIMITY_APPLE, LIMITY_GOOGLE,
    LOKALNE, LOGOWANIE_ZEWN, MIN_IOS_DOMYSLNE, OBCE_PLATFORMY, PLATNOSCI_ZEWN, POLSKIE, POLSKIE_SLOWA,
    PRZYKLADOWE_ID, PUNKTY, RECZNE_PODPOWIEDZI, SKROTY, SLEDZENIE_PACZKI, SPRAWDZENIA, SZABLON,
    TARGET_SDK_MIN, TRYBY_TLA, Wynik, ZAKAZANE, ZASTEPCZE, ZNAKI, ZRZUTY_APPLE, bez_komentarzy,
    czytaj_build, elf_wyrownanie, konfiguracja, manifest_aab, p3, p4, p5, p6, p7, p8, p9, p10, p11,
    p12, p13, p14, p15, p16, p17, p18, p19, p20, p21, p22, p23, p24, p25, p26, p27, p28, p29, p30,
    p31, p32, p34, p35, p36, p37, p39, p40, p41, p42, p44, main, potwierdz, punkty_wyuczone, raport_md,
    sprawdz, szkic_prywatnosci, ustaw_katalog_profilu as _ustaw_katalog_profilu, wczytaj_profil,
    znajdz as _znajdz, znajdz_buildy,
)

_ustaw_katalog_profilu(str(_tu.parent))
TU = _tu.parent


if __name__ == "__main__":
    _sys.exit(main())
