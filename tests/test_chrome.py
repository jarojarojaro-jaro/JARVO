"""Google Chrome z systemu (jarvo/chrome.py): kolejność szukania na każdym systemie, zmienna próby, zdanie braku,
zmienne floty w środowisku procesów Jarva i manifest bez Chrome for Testing."""
from __future__ import annotations

import json

from conftest import REPO

def _jest(*sciezki):
    zbior = set(map(str, sciezki))
    return lambda p: str(p) in zbior


def test_manifest_bez_chrome_for_testing():
    lock = json.loads((REPO / "vendor" / "natywne.lock.json").read_text(encoding="utf-8"))
    assert not {"chrome-headless-shell", "chrome-komputer"} & set(lock["narzedzia"])
    assert "chrome" not in json.dumps(lock["lekka"]).replace("Google Chrome", "")
    tekst = json.dumps(lock)
    assert "chrome-for-testing-public" not in tekst and "CHROME_PATH" not in tekst
