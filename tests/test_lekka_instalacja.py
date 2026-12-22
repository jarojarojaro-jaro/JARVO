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
import os
import re
import subprocess
import sys
from pathlib import Path

import pytest

from conftest import REPO, WINDOWS

sys.path.insert(0, str(REPO))

import test_natywne_cli as tc  # noqa: E402
import test_natywne_instalacja as ti  # noqa: E402

stanowisko = tc.stanowisko
serwer = tc.serwer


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

def _kroki(s) -> list[str]:
    return re.findall(r"^\[[#-]+\] +\d+/\d+  (.+)$", "\n".join(s["log"]), re.M)


# ---------------------------------------------------------------- jarvo dodatki, status, doctor

class AtrapaAktualizacji:
    def __init__(self, opcje):
        self.opcje = opcje

    def opcje_instalacji(self, u, ot):
        return list(self.opcje), "--bez-startu" not in self.opcje


# ---------------------------------------------------------------- źródła skilli, Hermes bez .git, narzędzia npm

def _git(*argv: str, cwd: Path) -> str:
    return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *argv], cwd=cwd, check=True,
                          capture_output=True, text=True).stdout.strip()


def _repo_zrodla(tmp_path: Path) -> tuple[Path, str]:
    """Repo skilli z dwoma skillami, dużym zasobem, licencją i NOTICE; serwer pozwala na filtr i fetch po SHA."""
    repo = tmp_path / "zrodlo"
    for rel, tresc in {"skills/a/SKILL.md": "a", "skills/b/SKILL.md": "b", "assets/duzy.bin": "x" * 100_000,
                       "LICENSE": "MIT", "NOTICE": "uwaga"}.items():
        (repo / rel).parent.mkdir(parents=True, exist_ok=True)
        (repo / rel).write_text(tresc, encoding="utf-8")
    _git("init", "-q", cwd=repo)
    _git("add", ".", cwd=repo)
    _git("commit", "-q", "-m", "skille", cwd=repo)
    _git("config", "uploadpack.allowFilter", "true", cwd=repo)
    _git("config", "uploadpack.allowAnySHA1InWant", "true", cwd=repo)
    return repo, _git("rev-parse", "HEAD", cwd=repo)


