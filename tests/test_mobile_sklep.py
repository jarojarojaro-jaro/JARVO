"""Twórca aplikacji, etap 4: lista kontrolna sklepów (44 punkty) na celowo zepsutych aplikacjach, odczyt buildów
(manifest AAB w protobuf aapt2, wyrównanie ELF do 16 KB, Info.plist i manifest prywatności z IPA), obrazy bez alfy
i szkic pakietu. Bez sieci (adresy podmienione), bez node_modules (konfiguracja z jarvo.app.json)."""

from __future__ import annotations

import functools
import io
import json
import plistlib
import shutil
import struct
import sys
import zipfile
import zlib
from pathlib import Path

import pytest
import atrapy

ROOT = Path(__file__).resolve().parent.parent
PROFIL = ROOT / "profiles" / "jarvo-mobile"
sys.path.insert(0, str(PROFIL / "scripts"))

POWOD = "Aparat służy do zeskanowania kodu QR z karty stałego klienta przy kasie w salonie."
POLITYKA = ("<html><body><h1>Polityka prywatności Salon Ola</h1><p>Administratorem danych jest Salon Ola sp. z o.o. "
            "Dane przetwarzamy w celu rezerwacji wizyt. " + "Masz prawo do dostępu do danych i ich usunięcia. " * 12
            + "</p></body></html>")


# ------------------------------------------------------------------ pliki testowe

@functools.lru_cache(maxsize=None)
def _png_bajty(w: int, h: int, alfa: bool) -> bytes:
    """Jednolity PNG danego rozmiaru; liczony raz na rozmiar (zrzuty 1320×2868 to ~11 MB surowych pikseli)."""
    kanaly = 4 if alfa else 3
    surowe = b"".join(b"\x00" + b"\x80" * (w * kanaly) for _ in range(h))
    def blok(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + blok(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6 if alfa else 2, 0, 0, 0))
            + blok(b"IDAT", zlib.compress(surowe, 9)) + blok(b"IEND", b""))


def png(p: Path, w: int, h: int, alfa: bool = False) -> Path:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(_png_bajty(w, h, alfa))
    return p


def _pb_varint(n: int) -> bytes:
    out = b""
    while True:
        b, n = n & 0x7F, n >> 7
        out += bytes([b | (0x80 if n else 0)])
        if not n:
            return out


def _pb(nr: int, v) -> bytes:
    if isinstance(v, int):
        return _pb_varint(nr << 3) + _pb_varint(v)
    v = v.encode() if isinstance(v, str) else v
    return _pb_varint(nr << 3 | 2) + _pb_varint(len(v)) + v


ANDROID_NS = "http://schemas.android.com/apk/res/android"


def _atr(nazwa: str, wartosc: str, liczba: int | None = None, prawda: bool | None = None) -> bytes:
    """XmlAttribute jak w aapt2: namespace_uri=1, name=2, value=3, resource_id=5, compiled_item=6 (Item.prim=7)."""
    b = _pb(1, ANDROID_NS) + _pb(2, nazwa) + _pb(3, wartosc) + _pb(5, 0x0101020C)
    if liczba is not None:
        b += _pb(6, _pb(7, _pb(6, liczba)))           # Primitive.int_decimal_value = 6
    if prawda is not None:
        b += _pb(6, _pb(7, _pb(8, int(prawda))))      # Primitive.boolean_value = 8
    return b


def _el(nazwa: str, atrybuty: list[bytes], dzieci: list[bytes] = ()) -> bytes:
    e = _pb(3, nazwa) + b"".join(_pb(4, a) for a in atrybuty) + b"".join(_pb(5, _pb(1, d)) for d in dzieci)
    return e


def elf(align: int, bity: int = 64) -> bytes:
    if bity == 64:
        nagl = b"\x7fELF\x02\x01\x01" + b"\x00" * 9 + struct.pack("<HHIQQQIHHHHHH", 3, 183, 1, 0, 64, 0, 0, 64, 56, 1, 64, 0, 0)
        ph = struct.pack("<IIQQQQQQ", 1, 5, 0, 0, 0, 0x1000, 0x1000, align)
    else:
        nagl = b"\x7fELF\x01\x01\x01" + b"\x00" * 9 + struct.pack("<HHIIIIIHHHHHH", 3, 40, 1, 0, 52, 0, 0, 52, 32, 1, 40, 0, 0)
        ph = struct.pack("<IIIIIIII", 1, 0, 0, 0, 0x1000, 0x1000, 5, align)
    return nagl + ph


def ipa(p: Path, xcode: str = "2600", ats: bool = False, prywatnosc: bool = True) -> Path:
    plist = {"CFBundleIdentifier": "pl.salonola.app", "DTXcode": xcode, "MinimumOSVersion": "16.4",
             "ITSAppUsesNonExemptEncryption": False, "NSCameraUsageDescription": POWOD}
    if ats:
        plist["NSAppTransportSecurity"] = {"NSAllowsArbitraryLoads": True}
    with zipfile.ZipFile(p, "w") as z:
        z.writestr("Payload/SalonOla.app/Info.plist", plistlib.dumps(plist, fmt=plistlib.FMT_BINARY))
        if prywatnosc:
            z.writestr("Payload/SalonOla.app/PrivacyInfo.xcprivacy", plistlib.dumps({"NSPrivacyAccessedAPITypes": [
                {"NSPrivacyAccessedAPIType": "NSPrivacyAccessedAPICategoryUserDefaults",
                 "NSPrivacyAccessedAPITypeReasons": ["CA92.1"]}]}))
        z.writestr("Payload/SalonOla.app/Frameworks/ExpoModulesCore.framework/PrivacyInfo.xcprivacy", plistlib.dumps({}))
        z.writestr("Payload/SalonOla.app/main.jsbundle", b"var api='https://api.salonola.pl';")
    return p


# ------------------------------------------------------------------ aplikacja wzorcowa

APP = {
    "nazwa": "Salon Ola", "slug": "salon-ola", "scheme": "salonola", "wersja": "1.0.0",
    "bundle_ios": "pl.salonola.app", "pakiet_android": "pl.salonola.app", "wlasciciel_expo": "", "expo_project_id": "",
    "tablet": False, "opis": "Rezerwuj wizyty i zbieraj pieczątki za każdą usługę.",
    "firma": {"nazwa": "Salon Ola sp. z o.o.", "adres": "ul. Długa 1, 00-001 Warszawa", "email": "kontakt@salonola.pl",
              "telefon": "+48 600 000 000", "strona": "https://salonola.pl",
              "prywatnosc_url": "https://salonola.pl/polityka-prywatnosci", "usuwanie_konta_url": "https://salonola.pl/usun-konto"},
    "funkcje": {"konta": True, "tresci_uzytkownikow": False, "ai": False},
    "kolory": {"glowny": "#C2185B", "tlo_ikony": "#C2185B"},
    "uprawnienia_ios": {"NSCameraUsageDescription": POWOD},
    "wtyczki": [["expo-camera", {"cameraPermission": POWOD, "recordAudioAndroid": False, "microphonePermission": False}]],
    "zablokowane_uprawnienia_android": ["android.permission.RECORD_AUDIO"],
}
NOTATKI = """This app is published by Salon Ola sp. z o.o. for its own customers in Poland. The interface is in Polish.

Main features:
- Booking a visit: choose a service, a stylist and a time slot on the Home tab.
- Loyalty card: the customer shows a QR code at the till and collects stamps.

How to test:
1. Open the app. The home screen shows the services and opening hours without an account.
2. Tap a service, pick any stylist and a free time slot, then confirm the booking.
3. Sign in with the demo account from the App Review Information fields (no SMS code, no 2FA).
4. Account deletion: More (Więcej) → Delete account (Usuń konto).
"""
ADRESY = {"https://salonola.pl": (200, "<p>Kontakt: kontakt@salonola.pl, tel. +48 600 000 000</p>"),
          "https://salonola.pl/polityka-prywatnosci": (200, POLITYKA),
          "https://salonola.pl/usun-konto": (200, "<h1>Jak usunąć konto</h1><p>Usuń konto w aplikacji: Więcej → Usuń konto.</p>")}


# ------------------------------------------------------------------ testy

def test_klucze_w_bajtach_nie_znakach():
    assert len(",".join(["żółć"] * 20).encode()) > 100 >= len(",".join(["żółć"] * 20))


# ------------------------------------------------------------------ pakiet

