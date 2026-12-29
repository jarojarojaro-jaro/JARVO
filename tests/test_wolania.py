"""scripts/wolania.py: wołanie nazwy, której nikt nie napisał, nie przechodzi walidacji (plan naprawy 1.4)."""
from __future__ import annotations

import sys

from conftest import REPO

sys.path.insert(0, str(REPO / "scripts"))
import wolania  # noqa: E402


def _repo(tmp_path, pliki: dict[str, str]):
    for nazwa, tresc in pliki.items():
        p = tmp_path / nazwa
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(tresc, encoding="utf-8")
    return tmp_path


def test_wolanie_metody_ktorej_nikt_nie_napisal(tmp_path, monkeypatch):
    """8.12: `gotowosc.zapomnij_model()` na obiekcie przekazanym parametrem, metody nie było, a testy z atrapą
    obiektu przeszły. Kontrola nie zna typu obiektu, więc pilnuje nazwy: musi ją definiować repo albo lista
    metod bibliotek."""
    monkeypatch.setattr(wolania, "ZNANE", tmp_path / "znane.txt")
    (tmp_path / "znane.txt").write_text("# biblioteki\nexecute\nstrip\n", encoding="utf-8")
    korzen = _repo(tmp_path / "repo", {
        "pakiet/__init__.py": "",
        "pakiet/aplikacja.py": "class Gotowosc:\n    def calosc(self):\n        return {}\n",
        "pakiet/trasy.py": ("def dolacz(gotowosc, baza):\n    gotowosc.calosc()\n    baza.execute('select 1')\n"
                            "    gotowosc.zapomnij_model()\n    return 'x'.strip()\n"),
    })
    bledy = wolania.sprawdz(korzen)
    assert len(bledy) == 1 and "pakiet/trasy.py:4" in bledy[0] and "`zapomnij_model`" in bledy[0], bledy
    (korzen / "pakiet" / "aplikacja.py").write_text(
        "class Gotowosc:\n    def calosc(self):\n        return {}\n\n    def zapomnij_model(self):\n        pass\n",
        encoding="utf-8")
    assert wolania.sprawdz(korzen) == []


def test_wolanie_funkcji_ktorej_nie_ma_w_module_repo(tmp_path, monkeypatch):
    """`sciezki.domyslny_korzen()` z 8.12: moduł repo zaimportowany, funkcji w nim nie ma. Nazwa istnieje gdzie
    indziej w repo, więc łapie to kontrola modułów; przesłonięta nazwa i moduł dynamiczny przechodzą."""
    monkeypatch.setattr(wolania, "ZNANE", tmp_path / "znane.txt")
    korzen = _repo(tmp_path / "repo", {
        "pakiet/__init__.py": "",
        "pakiet/sciezki.py": "import os\nSTALA = 1\nif os.name == 'nt':\n    def tylko_windows():\n        return 1\n",
        "pakiet/inny.py": "def domyslny_korzen():\n    return '/'\n",
        "pakiet/dynamiczny.py": "def __getattr__(nazwa):\n    return nazwa\n",
        "pakiet/a.py": ("from . import sciezki, dynamiczny\nfrom pakiet import inny\n\n"
                        "def f():\n    return sciezki.STALA, sciezki.tylko_windows(), inny.domyslny_korzen(), "
                        "dynamiczny.cokolwiek\n\n"
                        "def g():\n    return sciezki.domyslny_korzen()\n"),
        "pakiet/b.py": "from . import sciezki\n\ndef h(sciezki):\n    return sciezki.nie_modul\n",
    })
    bledy = wolania.sprawdz(korzen)
    assert bledy == ["pakiet/a.py:8: `sciezki.domyslny_korzen` nie istnieje w pakiet/sciezki.py"], bledy


def test_sierota_to_nie_rejestracja_ani_import_pod_inna_nazwa(tmp_path):
    repo = _repo(tmp_path, {
        'jarvo/modul.py': 'def _sierota(): pass\ndef _wywolana(): pass\n@trasa\nasync def _odbior(): pass\n',
        'jarvo/klient.py': 'from .modul import _wywolana as rob\nrob()\n',
    })
    bledy = wolania.sprawdz(repo)
    assert len(bledy) == 1 and 'jarvo/modul.py:1' in bledy[0] and '_sierota' in bledy[0]


def test_nieuzywana_paczka_nie_przechodzi_dzieki_plikowi_blokady_ani_podobnej_nazwie(tmp_path):
    repo = _repo(tmp_path, {
        'infra/node/package.json': '{"dependencies":{"abc":"1","xyz":"1","@x/proba":"2"}}',
        'infra/node/package-lock.json': '{"abc":"1"}',
        'infra/python/requirements-tools.txt': 'pierwszy-model[cpu]==1.0\nporzucona==2.0\n',
        'infra/bin/mowa': '#!/usr/bin/python3\nimport pierwszy_model\n',
        'profiles/agent/scripts/skrypt.cjs': 'require("abc-plus"); require("@x/proba");',
        'shared/skills/film/SKILL.md': 'Wykonaj `xyz plik`.',
    })
    bledy = wolania.sprawdz(repo)
    assert len(bledy) == 2 and '`abc`' in bledy[0] and '`porzucona`' in bledy[1]


def test_repo_nie_wola_nieistniejacych_nazw():
    assert wolania.sprawdz() == []
