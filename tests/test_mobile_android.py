"""Telefon testowy Twórcy aplikacji natywnie (docs/NATYWNIE.md: N12, U04, U05, E13, F08, I24; etap E11):
`jarvo android status|on|off|ekran` (jarvo/android.py), adb floty w urzadzenie.py z instalacji natywnej i telefon
właściciela zostawiony takim, jakim był (dziennik przywróceń urzadzenie.py, tryb demo w pakiet.py).

Bez telefonu, bez sieci i bez prawdziwego adb: instalacja to katalog tymczasowy z `program/current.json`, a adb i scrcpy
to atrapy (tests/atrapy.py), które zapisują wywołania. Telefon właściciela to atrapa adb ze stanem telefonu w pliku
(ATRAPA_TELEFONU z tests/live/natywnie_telefon_3d.py, ta sama co w teście na żywo). Na żywo (prawdziwe platform-tools
i scrcpy z manifestu): tests/live/natywnie_telefon_3d.py.
"""
from __future__ import annotations

import argparse
import io
import json
import os
import subprocess
import sys
from pathlib import Path

import atrapy
import pytest

from conftest import REPO, load_script

sys.path.insert(0, str(REPO))

zywo = load_script("tests/live/natywnie_telefon_3d.py", "natywnie_telefon_3d_test")

WINDOWS = os.name == "nt"
URZADZENIA = ("List of devices attached\n"
              "R58M123ABC             device usb:1-1 product:a51 model:SM_A515F device:a51 transport_id:3\n"
              "emulator-5554          device product:sdk_gphone64 model:sdk_gphone64_x86_64 transport_id:1\n"
              "192.168.1.20:37123     unauthorized transport_id:4\n"
              "0123456789ABCDEF       no permissions (missing udev rules? user is in the plugdev group); see "
              "[http://developer.android.com/tools/device.html] usb:1-2 transport_id:5\n")

ATRAPA_ADB = r'''
import json, os, sys
args = sys.argv[1:]
with open(os.environ["ATRAPA_LOG"], "a", encoding="utf-8") as f:
    f.write(json.dumps({"argv": args, "mdns": os.environ.get("ADB_MDNS"), "home": os.environ.get("HOME"),
                        "log": os.environ.get("ANDROID_ADB_LOG_PATH"),
                        "klucze": os.environ.get("ADB_VENDOR_KEYS")}) + "\n")
if args[:1] == ["-s"]:
    args = args[2:]
# katalog klucza: jak adb (Windows: profil konta, tu ATRAPA_KLUCZE; macOS i Linux: $HOME/.android)
klucze = os.environ.get("ATRAPA_KLUCZE") or (os.path.join(os.environ["HOME"], ".android")
                                             if os.name != "nt" and os.environ.get("HOME") else None)


def wpis_przed(sciezka):
    """Czy dziennik zmian hosta miał wpis dla pliku, zanim atrapa go założyła (D08: wpis przed zmianą)."""
    d = os.environ.get("ATRAPA_DZIENNIK")
    wpisy = [json.loads(x) for x in open(d, encoding="utf-8") if x.strip()] if d and os.path.exists(d) else []
    with open(os.environ["ATRAPA_SLAD"], "a", encoding="utf-8") as f:
        f.write(json.dumps({"plik": sciezka, "wpis_przed": any((w.get("szczegoly") or {}).get("sciezka") == sciezka
                                                               for w in wpisy)}) + "\n")


if args == ["version"]:
    print("Android Debug Bridge version 1.0.41\nVersion 37.0.1-15733141\nInstalled as adb")
elif args == ["start-server"]:
    if klucze and not os.path.exists(os.path.join(klucze, "adbkey")):   # jak adb: klucz przy pierwszym starcie
        for n in ("adbkey", "adbkey.pub"):
            wpis_przed(os.path.join(klucze, n))
        os.makedirs(klucze, exist_ok=True)
        open(os.path.join(klucze, "adbkey"), "w").write("PRYWATNY")
        open(os.path.join(klucze, "adbkey.pub"), "w").write("PUBLICZNY test@jarvo")
    print("* daemon not running; starting now at tcp:5037\n* daemon started successfully")
elif args[:1] == ["devices"]:
    print(os.environ.get("ATRAPA_URZADZENIA", "List of devices attached\n"))
elif args[:1] == ["connect"]:
    print("connected to " + args[1])
elif args[:1] == ["pair"]:
    if args[2] == "123456":
        hosty = os.path.join(klucze, "adb_known_hosts.pb")
        wpis_przed(hosty)
        open(hosty, "ab").write(b"telefon " + args[1].encode())
        print("Successfully paired to " + args[1] + " [guid=adb-XYZ]")
    else:
        print("Failed: Wrong password")
elif args[:2] == ["shell", "getprop"]:
    print("14")
elif args == ["get-state"]:
    print(os.environ.get("ATRAPA_STAN", "device"))
'''


def _wywolania(log: Path) -> list[dict]:
    return [json.loads(w) for w in log.read_text(encoding="utf-8").splitlines()] if log.is_file() else []


def _a(**kw) -> argparse.Namespace:
    baza = dict(akceptuje_licencje=False, wifi=None, paruj=None, kod=None, urzadzenie=None, zostaw_adb=False,
                json=False, bez_dzwieku=False, rozmiar=None, telefon_testowy=False, telefon_prywatny=False)
    return argparse.Namespace(**(baza | kw))


# ------------------------------------------------------------------ adb devices, wybór urządzenia

# ------------------------------------------------------------------ licencja Google i właściciel

class Tty(io.StringIO):
    def isatty(self) -> bool:
        return True


# ------------------------------------------------------------------ on, off, status, ekran z atrapą adb

# ------------------------------------------------------------------ urzadzenie.py w instalacji natywnej

def test_pomocnicze_testu_na_zywo():
    """tests/live/natywnie_telefon_3d.py: JSON z `--json` po postępie pobierania na stderr i `--dopusc` z macierzy CI."""
    wyjscie = ("venv cad: pierwsze użycie, instaluję {56 paczek}\n  three 0.186.1: 100%\n"
               '{\n  "silnik": "x",\n  "stan": {\n    "podglad": {"sposob": "python"}\n  }\n}\n')
    assert zywo.json_z(wyjscie) == {"silnik": "x", "stan": {"podglad": {"sposob": "python"}}}
    with pytest.raises(zywo.Niepowodzenie):
        zywo.json_z("bez JSON")
    assert zywo._dopuszczenia("manimgx=render bez GPU; film=") == {"manimgx": "render bez GPU", "film": "dopuszczone"}
    assert zywo._dopuszczenia("") == {} and set(zywo.PUNKTY) == {"adb", "android", "scrcpy", "przywracanie", "cad",
                                                                  "film", "manimgx", "doctor"}
    assert zywo.roznice_telefonu(zywo.TELEFON, {**zywo.TELEFON, "polecenia": ["x"]}) == []
    assert zywo.roznice_telefonu(zywo.TELEFON, {**zywo.TELEFON, "dane": "1"}) == ["dane: '0' → '1'"]


def test_test_na_zywo_bez_instalacji_kod_2_i_zle_argumenty(tmp_path, capsys):
    assert zywo.main(["--wyniki", str(tmp_path / "w"), "--korzen", str(tmp_path / "brak")]) == 2
    assert "brak instalacji natywnej" in capsys.readouterr().err
    with pytest.raises(SystemExit):
        zywo.main(["--wyniki", str(tmp_path / "w"), "--punkty", "adb,nie-ma"])


# ------------------------------------------------------------------ telefon właściciela: każde ustawienie wraca (U04)

