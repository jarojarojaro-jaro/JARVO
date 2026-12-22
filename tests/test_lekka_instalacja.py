"""Lekka instalacja (JARVO_LEKKA=1, docs/INSTALER.md „Lekka instalacja”): rdzeń z sekcji `lekka` manifestu i dodatki.

Sekcja `lekka` prawdziwego manifestu obejmuje każdy wpis `kiedy: instalacja` (rdzeń albo dodatek) i trafia do locka;
wybór części dla lekkiej i pełnej instalacji (narzędzia, venvy, modele, Tesseract, narzędzia npm floty) i miejsce
z manifestu; dodatki z JARVO_DODATKI, „wszystkie” i wykryte w narzedzia.json; przebieg instalatora na atrapach z profilem
zapamiętanym w <stan>/ustawienia.json, który trzyma ponowna instalacja (jak `jarvo update`: bez zmiennej w otoczeniu);
polecenie `jarvo dodatki` (lista, nieznana nazwa, pełna instalacja, doinstalowanie przez instalator z opcjami tej
instalacji) bez sieci; profil w doctor i status jako informacja; programy floty i wektory skarbca z podpowiedzią.
"""
from __future__ import annotations

import json
import sys


from conftest import REPO

sys.path.insert(0, str(REPO))

import test_natywne_cli as tc  # noqa: E402

stanowisko = tc.stanowisko


# ---------------------------------------------------------------- manifest

# ---------------------------------------------------------------- wybór części

def test_wersja_bez_sekcji_lekkiej_instaluje_sie_w_calosci(tmp_path, stanowisko):
    s = stanowisko
    s["env"] = {"JARVO_LEKKA": "1"}
    app = tc._aplikacja(tmp_path, s["adres"], s["www"])
    assert tc._instaluj(s, app) == 0, "\n".join(s["log"])
    log = "\n".join(s["log"])
    assert "Python 3.12" in log and "nie ma profilu lekkiego: instalacja w całości" in log
    assert "JARVO_LEKKA" not in json.loads((s["u"].stan / "ustawienia.json").read_text(encoding="utf-8"))


# ---------------------------------------------------------------- przebieg instalatora i aktualizacja


# ---------------------------------------------------------------- jarvo dodatki, status, doctor


# ---------------------------------------------------------------- źródła skilli, Hermes bez .git, narzędzia npm


