"""film.py narracja (lektor z pliku narracji: pauzy z akapitów, oś czasu z chwilami po nazwie) i moduł strony
os_czasu.js. Synteza Edge TTS i ffmpeg są podmienione: sprawdzamy decyzje (parsowanie, układ osi, napisy, pliki)."""

from __future__ import annotations

import json
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

from conftest import REPO, load_script

NARRACJA = """// szkic dla piekarni
# Kolejka
Wchodzisz do piekarni o siódmej rano. | Przed tobą {kolejka}dziesięć osób.
Każda czeka trzy minuty.

W 2024 roku sprzedano {liczba}3,5 mln bochenków.{po}

# Skąd to się bierze
Skąd to się bierze?
"""


FAKTY = {"temat": "kolejka w piekarni",
         "liczby": [{"id": "L1", "wartosc": "3,5 mln", "jednostka": "bochenków", "twierdzenie": "sprzedano w 2024",
                     "zrodla": [12], "tier": "B", "skala": "jeden co 9 sekund", "data": "2024"}],
         "slowniczek": [{"termin": "bochenków", "prosto": "chleb", "wymowa": "bo-chen-kuf"}],
         "niepewne": ["ok. 40 osób dziennie rezygnuje z kolejki (jedno źródło D)"]}


@pytest.mark.skipif(not shutil.which("node"), reason="brak node")
def test_modul_os_czasu_js(tmp_path):
    """bit() po nazwie z przesunięciem, nieznana nazwa = błąd z podpowiedzią, postęp między chwilami, ujęcie
    i napis w chwili t."""
    dane = {"dlugosc": 10, "chwile": {"start": 0, "u1": 0, "u1.koniec": 4, "u2": 4, "u2.z1": 4.5, "licznik": 6, "koniec": 10},
            "ujecia": [{"id": "u1", "start": 0, "koniec": 4}, {"id": "u2", "start": 4, "koniec": 10}],
            "napisy": [{"start": 4.5, "koniec": 6.5, "tekst": "Dziesięć osób"}]}
    skrypt = tmp_path / "t.mjs"
    skrypt.write_text("""
import { osZDanych } from %s;
const O = osZDanych(%s);
let blad = '';
try { O.bit('u2.z9'); } catch (e) { blad = e.message; }
let pusty = '';
try { osZDanych({}); } catch (e) { pusty = e.message; }
console.log(JSON.stringify({
  bit: [O.bit('u2.z1'), O.bit('licznik', -0.1)], blad, pusty,
  postep: [O.postep(3, 'u2', 'licznik'), O.postep(5, 'u2', 'licznik'), O.postep(7, 'u2', 6)],
  ujecie: [O.ujecie(1).id, O.ujecie(4).id, O.ujecie(99).id], napis: [O.napis(5)?.tekst, O.napis(1)],
  uzyte: O.uzyte().sort(), dl: O.dlugosc,
}));
""" % (json.dumps((REPO / "profiles/jarvo-wideo/scripts/os_czasu.js").as_uri()), json.dumps(dane)), encoding="utf-8")
    w = json.loads(subprocess.run(["node", str(skrypt)], capture_output=True, text=True, encoding="utf-8", check=True).stdout)
    assert w["bit"] == [4.5, pytest.approx(5.9)] and w["dl"] == 10
    assert "nieznana chwila „u2.z9”" in w["blad"] and "u2.z1" in w["blad"]
    assert "film.py narracja" in w["pusty"]
    assert w["postep"] == [0, 0.5, 1] and w["ujecie"] == ["u1", "u2", "u2"] and w["napis"] == ["Dziesięć osób", None]
    assert w["uzyte"] == ["licznik", "u2", "u2.z1"]


