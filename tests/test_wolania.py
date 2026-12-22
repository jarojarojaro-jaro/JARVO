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


def test_metody_wiazania_bez_pomijania_literowek(tmp_path):
    korzen = _repo(tmp_path, {
        "rust/jarvo-py/src/proba.rs": (
            "#[pymethods]\nimpl Obiekt {\n    fn pobierz<'py>(&self) -> i32 { 3 }\n}\n"
            "impl Obiekt {\n    fn wewnetrzna(&self) -> i32 { 4 }\n}\n"
            'const KOD_KLAS: &str = r#"\nclass Klasa:\n    def pokaz(self): return 5\n"#;\n'
        ),
        "klient.py": "def f(x):\n    x.pobierz()\n    x.pokaz()\n    x.wewnetrzna()\n    x.pokazz()\n",
    })
    assert wolania.nieznane_metody([korzen / "klient.py"], korzen) == {
        "pokazz": ["klient.py:5"], "wewnetrzna": ["klient.py:4"],
    }
def test_pyo3_rozpoznaje_tylko_metody_widoczne_w_pythonie(tmp_path, monkeypatch):
    monkeypatch.setattr(wolania, "ZNANE", tmp_path / "znane.txt")
    korzen = _repo(tmp_path, {
        "rust/jarvo-py/src/watek.rs": '''impl Watek {
    fn pomocnik(&self) {}
}
#[pymethods]
impl Watek {
    #[pyo3(name = "dodaj")]
    fn dopisz(&self) {}
    fn zamknij(&self) {}
    #[getter]
    fn tytul(&self) {}
}
''',
        "trasy.py": "def f(w):\n    w.dodaj()\n    w.zamknij()\n    w.pomocnik()\n    w.dopisz()\n    w.tytul()\n",
    })
    bledy = wolania.nieznane_metody(wolania.pliki_pythona(korzen), korzen)
    assert bledy == {"pomocnik": ["trasy.py:4"], "dopisz": ["trasy.py:5"], "tytul": ["trasy.py:6"]}


def test_repo_nie_wola_nieistniejacych_nazw():
    assert wolania.sprawdz() == []
