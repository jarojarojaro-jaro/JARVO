"""Telefon testowy Twórcy aplikacji natywnie (docs/NATYWNIE.md: N12, U04, U05, E13, F08, I24; etap E11):
`jarvo android status|on|off|ekran` (jarvo/android.py), adb floty w urzadzenie.py z instalacji natywnej i telefon
właściciela zostawiony takim, jakim był (dziennik przywróceń urzadzenie.py, tryb demo w pakiet.py).

Bez telefonu, bez sieci i bez prawdziwego adb: instalacja to katalog tymczasowy z `program/current.json`, a adb i scrcpy
to atrapy (tests/atrapy.py), które zapisują wywołania. Telefon właściciela to atrapa adb ze stanem telefonu w pliku
(ATRAPA_TELEFONU z tests/live/natywnie_telefon_3d.py, ta sama co w teście na żywo). Na żywo (prawdziwe platform-tools
i scrcpy z manifestu): tests/live/natywnie_telefon_3d.py.
"""
from __future__ import annotations

import os
import sys

import pytest

from conftest import REPO, load_script

sys.path.insert(0, str(REPO))

zywo = load_script("tests/live/natywnie_telefon_3d.py", "natywnie_telefon_3d_test")

WINDOWS = os.name == "nt"


# ------------------------------------------------------------------ adb devices, wybór urządzenia

# ------------------------------------------------------------------ licencja Google i właściciel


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

