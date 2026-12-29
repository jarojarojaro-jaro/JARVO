"""Teksty instalatora, aktualizacji i odinstalowania po angielsku (jarvo/angielski.py). Dziennik i potok zostają po
polsku: czytają je CI, `jarvo update` i panel."""
from __future__ import annotations

import ast
import io
import re
from pathlib import Path

import pytest

from jarvo import angielski

REPO = Path(__file__).resolve().parents[1]
PL = re.compile("[ąćęłńóśźżĄĆĘŁŃÓŚŹŻ]")


class Ekran(io.StringIO):
    def isatty(self) -> bool:
        return True


def _wzory(plik: str, funkcje: set[str]) -> list[str]:
    """Pierwszy argument wywołań `funkcje` w pliku; to, co wstawia f-string, jako „X”."""
    wynik = []
    for w in ast.walk(ast.parse((REPO / plik).read_text(encoding="utf-8"))):
        if not isinstance(w, ast.Call) or getattr(w.func, "attr", getattr(w.func, "id", "")) not in funkcje or not w.args:
            continue
        a = w.args[0]
        if isinstance(a, ast.Constant) and isinstance(a.value, str):
            wynik.append(a.value)
        elif isinstance(a, ast.JoinedStr):
            wynik.append("".join(x.value if isinstance(x, ast.Constant) else "X" for x in a.values))
    return wynik


@pytest.mark.parametrize("plik,klasa", [("jarvo/instalator.py", "BladInstalacji"), ("jarvo/hermes.py", "BladHermesa"),
                                        ("jarvo/flota.py", "BladFloty"), ("jarvo/aktualizacja.py", "BladAktualizacji"),
                                        ("jarvo/pobieracz.py", "BladPobierania"), ("jarvo/venvy.py", "BladVenvu"),
                                        ("jarvo/tesseract.py", "BladTesseracta"), ("jarvo/sciezki.py", "BladUkladu"),
                                        ("jarvo/manifest.py", "BrakNarzedzia"), ("jarvo/autostart.py", "BladAutostartu"),
                                        ("jarvo/nadzorca.py", "BladNadzorcy"),
                                        ("jarvo/odinstalowanie.py", "BladOdinstalowania")])
def test_kazdy_blad_ma_angielski_opis(plik, klasa):
    bledy = _wzory(plik, {klasa})
    assert bledy, "zmieniona nazwa klasy błędu?"
    # „see the log” w środku zdania znaczy, że zginęła ścieżka albo przyczyna
    assert [b for b in bledy if angielski.W_DZIENNIKU in (angielski.przetlumacz(b) or angielski.W_DZIENNIKU)] == []


def test_kazdy_wzor_jest_osiagalny():
    """Ogólny wzór przed szczegółowym („archiwum{}”) zabierał mu dopasowanie razem z numerem wersji i radą."""
    zasloniete = []
    for i, (pl, _en) in enumerate(angielski.TEKSTY):
        pierwszy = next(j for j, (w, _) in enumerate(angielski._wzory()) if w.fullmatch(pl.replace("{}", "X")))
        if pierwszy != i:
            zasloniete.append((pl, angielski.TEKSTY[pierwszy][0]))
    assert zasloniete == []
    assert "abc123" in angielski.przetlumacz("archiwum kodu wersji abc123 jest uszkodzone (EOFError). Ponów później")


@pytest.mark.parametrize("korzen", ["/mnt/Mój nowy dysk/jarvo", "/mnt/Mój nowy dysk", r"C:\Users\Jan Łukasz Nowak\Jarvo", "/home/ola"])
def test_sciezka_zostaje_w_zdaniu_takze_ze_spacjami_i_polskimi_literami(korzen):
    assert angielski.przetlumacz(f"Jarvo natywnie: instalacja w {korzen}") == f"Installing Jarvo in {korzen}"
    obca = angielski.przetlumacz(f"{korzen} (dowiązanie do {korzen}2) należy do innej instalacji Jarvo (np. starej z Dockerem)")
    assert obca.startswith(f"{korzen} (a link to {korzen}2) belongs to another Jarvo installation")
    # zdanie, które tylko zaczyna się od ścieżki, nie idzie na ekran po polsku
    assert angielski.przetlumacz(f"{korzen} nie jest katalogiem") is None
    assert angielski.przetlumacz(f"{korzen}: coś się popsuło, szczegół który znika") is None


def test_blad_polecenia_windows_pokazuje_sciezki():
    from jarvo import instalator
    with pytest.raises(instalator.BladInstalacji) as e:
        instalator.tresc_jarvo_cmd(Path("C:/Józef/python.exe"), Path("C:/Józef/start.py"), ["--korzen", "C:/Józef"])
    en = angielski.przetlumacz(str(e.value))
    assert "C:/Józef/python.exe, C:/Józef/start.py, C:/Józef has characters" in en.replace("\\", "/")


def test_obce_polecenie_jarvo_po_angielsku_z_nazwa_pliku(tmp_path):
    from jarvo import instalator, sciezki
    if instalator.WINDOWS:
        pytest.skip("~/.local/bin jest na POSIX")
    cel = tmp_path / ".local" / "bin" / "jarvo"
    cel.parent.mkdir(parents=True)
    cel.symlink_to("/opt/stare/jarvo")
    powod = instalator.obca_instalacja(sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")}), tmp_path)
    assert angielski.przetlumacz(powod).startswith(f"{cel} (a link to /opt/stare/jarvo) belongs to")


def test_lista_zmian_po_angielsku():
    assert angielski.przetlumacz("Gotowe. Zmiany w tym przebiegu: katalogi, uv, narzędzia npm floty, programy floty, flota, "
                                 "PATH użytkownika.") == ("Done. Changed in this run: folders, uv, the team's npm tools, "
                                                          "team programs, team, user PATH.")


def test_kroki_i_bledy_na_ekranie_po_angielsku(monkeypatch):
    monkeypatch.setenv("JARVO_JEZYK", "en")
    ekran, plik = Ekran(), io.StringIO()
    assert angielski.wiersz("[#####-----]  5/18  Przełączenie wersji", ekran) == "[#####-----]  5/18  Switching versions"
    assert angielski.wiersz("BŁĄD: serwis zatrzymany", ekran) == "ERROR: service stopped"
    # polski szczegół, którego tabela nie zna: nie na ekran, a nieznany błąd odsyła do dziennika
    assert angielski.wiersz("    zupełnie nowy szczegół, którego nikt nie przetłumaczył", ekran) is None
    assert not PL.search(angielski.wiersz("Zupełnie nowy błąd, którego nikt nie przetłumaczył", ekran))
    # wyjście obcego programu i ścieżki bez zmian
    assert angielski.wiersz("  Downloading numpy 2.3.1", ekran) == "  Downloading numpy 2.3.1"
    # `jarvo update` czyta instalator z potoku i pisze go do dziennika: potok po polsku także przy JARVO_JEZYK=en
    assert angielski.wiersz("serwis zatrzymany", plik) == "serwis zatrzymany"
    assert angielski.wiersz("    szczegół, którego tabela nie zna", plik) == "    szczegół, którego tabela nie zna"
    monkeypatch.delenv("JARVO_JEZYK")
    monkeypatch.setattr(angielski, "_systemu", lambda: "en")
    assert angielski.wiersz("serwis zatrzymany", ekran) == "service stopped"
    assert angielski.wiersz("serwis zatrzymany", plik) == "serwis zatrzymany"           # potok i dziennik po polsku


def test_jezyk_z_ustawienia_i_z_systemu(monkeypatch):
    for wartosc, jezyk in (("pl", "pl"), ("EN", "en")):
        monkeypatch.setenv("JARVO_JEZYK", wartosc)
        assert angielski.jezyk() == jezyk
    monkeypatch.setenv("JARVO_JEZYK", "klingoński")
    monkeypatch.setattr(angielski, "_systemu", lambda: "pl")
    assert angielski.jezyk() == "pl"


@pytest.mark.linux_only
@pytest.mark.parametrize("env,jezyk", [({"LANG": "pl_PL.UTF-8"}, "pl"), ({"LANG": "en_US.UTF-8"}, "en"), ({}, "en"),
                                       ({"LANG": "pl_PL.UTF-8", "LC_ALL": "de_DE.UTF-8"}, "en"),
                                       ({"LANG": "C", "LC_MESSAGES": "pl"}, "pl"), ({"LANG": "plus"}, "en")])
def test_jezyk_linuksa_jak_w_powloce(monkeypatch, env, jezyk):
    for n in ("LC_ALL", "LC_MESSAGES", "LANG", "JARVO_JEZYK"):
        monkeypatch.delenv(n, raising=False)
    for n, w in env.items():
        monkeypatch.setenv(n, w)
    angielski._systemu.cache_clear()
    try:
        assert angielski.jezyk() == jezyk
    finally:
        angielski._systemu.cache_clear()


def test_kroki_instalatora_maja_tlumaczenie():
    kroki = [k for k in re.findall(r'\("([^"]+)", self\.\w+\)', (REPO / "jarvo/instalator.py").read_text(encoding="utf-8"))]
    assert "Przełączenie wersji" in kroki and [k for k in kroki if angielski.przetlumacz(k) is None] == []
    assert angielski.przetlumacz("Polecenie jarvo") == "The jarvo command"


def test_tlumaczenia_bez_polskich_liter():
    assert [en for _, en in angielski.TEKSTY if PL.search(en)] == []
