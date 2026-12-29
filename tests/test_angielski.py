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


@pytest.mark.parametrize("korzen", ["/mnt/Mój nowy dysk/Jarvo", r"C:\Users\Jan Kowalski\Jarvo"])
def test_raport_po_odinstalowaniu_zachowuje_pelne_sciezki(monkeypatch, korzen):
    monkeypatch.setenv("JARVO_JEZYK", "en")
    brak = f"Jarvo nie jest zainstalowane w {korzen} (brak current.json i plików w {korzen}). Sprawdzam tylko ślady."
    assert f"not installed in {korzen}." in angielski.wiersz(brak, Ekran())
    for linia in [f"  - {korzen}: bez --all dane zostają (profile, rozmowy)",
                  f"  - w {korzen}: zdjęcie.jpg: nie należą do Jarva, więc ich nie ruszam",
                  f"  - blok jarvo w {korzen}. Usuń z {korzen} wiersze od „# >>> jarvo >>>” do „# <<< jarvo <<<”."]:
        wynik = angielski.wiersz(linia, Ekran())
        assert wynik and korzen in wynik and angielski.W_DZIENNIKU not in wynik
        assert angielski.wiersz(linia, io.StringIO()) == linia


def test_aktualizacja_wskazuje_kontrole_ktora_nie_przeszla(monkeypatch):
    monkeypatch.setenv("JARVO_JEZYK", "en")
    blad = "po aktualizacji nie przechodzi: API bramy, Hermes"
    for tekst in [f"BŁĄD: {blad}", f"Aktualizacja się nie udała ({blad}), więc wróciła poprzednia wersja abc (jej instalatorem)."]:
        wynik = angielski.wiersz(tekst, Ekran())
        assert "gateway API, Hermes" in wynik and angielski.W_DZIENNIKU not in wynik
        assert angielski.wiersz(tekst, io.StringIO()) == tekst


def test_blad_polecenia_windows_pokazuje_sciezki():
    from jarvo import instalator
    with pytest.raises(instalator.BladInstalacji) as e:
        instalator.tresc_jarvo_cmd(Path("C:/Józef/python.exe"), Path("C:/Józef/start.py"), ["--korzen", "C:/Józef"])
    en = angielski.przetlumacz(str(e.value))
    assert "C:/Józef/python.exe, C:/Józef/start.py, C:/Józef has characters" in en.replace("\\", "/")


@pytest.mark.parametrize("plik", ["python.exe", "start.py"])
def test_procent_w_sciezce_polecenia_bez_jawnego_korzenia(plik, monkeypatch):
    from jarvo import instalator
    sciezki = [Path("C:/%TEMP%" if nazwa == plik else "C:/Jarvo") / nazwa for nazwa in ("python.exe", "start.py")]
    with pytest.raises(instalator.BladInstalacji) as e:
        instalator.tresc_jarvo_cmd(*sciezki)
    for jezyk, fragment in (("pl", "ma znaki spoza ASCII albo %"), ("en", "has characters cmd.exe can't read")):
        monkeypatch.setenv("JARVO_JEZYK", jezyk)
        opis = angielski.wiersz(str(e.value), Ekran())
        assert fragment in opis and all(str(p) in opis for p in sciezki)


@pytest.mark.parametrize("link", ["/opt/stare/jarvo", "../../Mój dom nie tutaj/jarvo"])
def test_obce_polecenie_jarvo_po_angielsku_z_nazwa_pliku(tmp_path, link):
    from jarvo import instalator, sciezki
    if instalator.WINDOWS:
        pytest.skip("~/.local/bin jest na POSIX")
    cel = tmp_path / ".local" / "bin" / "jarvo"
    cel.parent.mkdir(parents=True)
    cel.symlink_to(link)
    powod = instalator.obca_instalacja(sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")}), tmp_path)
    assert angielski.przetlumacz(powod).startswith(f"{cel} (a link to {link}) belongs to")


def test_lista_zmian_po_angielsku():
    assert angielski.przetlumacz("Gotowe. Zmiany w tym przebiegu: katalogi, uv, narzędzia npm floty, programy floty, flota, "
                                 "PATH użytkownika.") == ("Done. Changed in this run: folders, uv, the team's npm tools, "
                                                          "team programs, team, user PATH.")


def test_sciezka_przed_zmianami_i_w_komunikacie_startu(monkeypatch):
    katalog = "/mnt/Łąka nie las/Jarvo"
    zmiany = f"Gotowe. Zmiany w tym przebiegu: {katalog}/bin/jarvo, PATH użytkownika, flota."
    start = f"Jarvo natywnie: instalacja w {katalog}"
    monkeypatch.setenv("JARVO_JEZYK", "en")
    assert angielski.wiersz(start, Ekran()) == f"Installing Jarvo in {katalog}"
    assert angielski.wiersz(zmiany, Ekran()) == f"Done. Changed in this run: {katalog}/bin/jarvo, user PATH, team."
    assert angielski.wiersz(zmiany, io.StringIO()) == zmiany
    monkeypatch.setenv("JARVO_JEZYK", "pl")
    assert angielski.wiersz(zmiany, Ekran()) == zmiany
    assert angielski.wiersz(start, Ekran()) == start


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


@pytest.mark.parametrize("system", ["linux", "macos", "windows"])
def test_uwaga_o_autostarcie_podaje_powod(monkeypatch, system):
    """Powód bywa kilkoma zdaniami z nawiasem w środku: wzór kończył go na pierwszym „). ” i powód ginął."""
    from jarvo import autostart, instalator
    monkeypatch.setattr(instalator, "WINDOWS", system == "windows")
    monkeypatch.setattr(instalator, "MACOS", system == "macos")
    powod = str(autostart._bez_busa("Failed to connect to bus: No medium found"))[:300]
    for start in (True, False):
        en = angielski.przetlumacz(f"Uwaga: autostart nie działa ({powod}). {instalator.rada_autostartu(start)}")
        assert "Failed to connect to bus: No medium found" in en and "no systemd user services" in en, en
        assert angielski.W_DZIENNIKU not in en and "jarvo up" in en


@pytest.mark.parametrize("system", ["linux", "macos", "windows"])
def test_wiersz_polecen_ma_pelna_sciezke(monkeypatch, tmp_path, system):
    """Bootstrap odsyła do ścieżki z wiersza „Commands”."""
    from jarvo import instalator, sciezki
    monkeypatch.setattr(instalator, "WINDOWS", system == "windows")
    monkeypatch.setattr(instalator, "MACOS", system == "macos")
    i = instalator._Instalacja.__new__(instalator._Instalacja)
    i.u, i.cel_polecenia = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")}), tmp_path / "Mój dom" / "jarvo"
    i.ot = instalator.Otoczenie(env={"PATH": ""})
    for bez_path in (False, True):
        i.bez_path = bez_path
        en = angielski.przetlumacz(i._polecenia())
        assert en.startswith("Commands: jarvo panel, jarvo status, jarvo doctor, jarvo chat --profil default (")
        assert (instalator.ODSWIEZ_PATH_PS if system == "windows" and not bez_path else str(i.cel_polecenia)) in en
        assert not PL.search(en.replace(str(tmp_path), "").replace("Mój dom", ""))
    i.bez_path, i.ot.env["PATH"] = False, str(i.cel_polecenia.parent)
    assert "work in this terminal" in angielski.przetlumacz(i._polecenia())


def test_nazwy_plikow_i_wyjscie_programow_bez_zmian(tmp_path):
    from jarvo import instalator, sciezki
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")})
    u.root.mkdir()
    (u.root / "zdjęcia z wakacji.jpg").write_bytes(b"x")
    en = angielski.przetlumacz(instalator.korzen_nieosobny(u))
    assert "has files that are not Jarvo's" in en and "zdjęcia z wakacji.jpg" in en
    wyjscie = r"error: failed to access C:\Users\Jan Łukasz Nowak\Jarvo\uv: Odmowa dostępu"
    en = angielski.przetlumacz(f"Hermes: `uv sync` nie przeszedł (kod 2). Menedżer sprawdza sumy. Ostatnie linie:\n    {wyjscie}")
    assert en.startswith("Hermes: `uv sync` failed (code 2)") and wyjscie in en


def test_zajety_port_i_brak_miejsca_po_angielsku_z_danymi(tmp_path):
    from types import SimpleNamespace

    from jarvo import instalator, sciezki
    kto = angielski.przetlumacz(instalator.opis_obcego_portu(9119, "program, który nie odpowiada jak panel Hermesa (HTTP 404)",
                                                             SimpleNamespace(sluchacz=lambda _p: (77, "nginx"))))
    assert "9119" in kto and "nginx" in kto and "77" in kto and "JARVO_PANEL_PORT" in kto and not PL.search(kto)
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")})
    u.program.mkdir(parents=True)
    (u.program / "current.json").write_text("{}", encoding="utf-8")
    brak = [{"punkt": "/mnt/dysk", "dysk": 1, "wolne": 10 ** 9, "potrzeba": 5 * 10 ** 9, "zostaje": 3 * 10 ** 9}]
    en = angielski.przetlumacz(instalator.komunikat_braku_miejsca(u, REPO, "linux-x64", brak, None))
    assert "/mnt/dysk" in en and "1,0" in en and "5,0" in en and not PL.search(en) and angielski.W_DZIENNIKU not in en


@pytest.mark.skipif(angielski.os.name == "nt", reason="ścieżka macOS na POSIX")
@pytest.mark.parametrize("wyjscie,jezyk", [('(\n    "pl-PL",\n    "en-PL"\n)\n', "pl"), ('(\n    "en-US",\n    "pl-PL"\n)\n', "en"),
                                           ("", "en")])
def test_jezyk_maca_z_pierwszego_jezyka_systemu(monkeypatch, wyjscie, jezyk):
    from types import SimpleNamespace
    monkeypatch.delenv("JARVO_JEZYK", raising=False)
    monkeypatch.setenv("LANG", "pl_PL.UTF-8" if jezyk == "en" else "en_US.UTF-8")          # na Macu się nie liczy
    monkeypatch.setattr(angielski.sys, "platform", "darwin")
    monkeypatch.setattr(angielski.subprocess, "run", lambda *_a, **_k: SimpleNamespace(stdout=wyjscie))
    angielski._systemu.cache_clear()
    try:
        assert angielski.jezyk() == jezyk
    finally:
        angielski._systemu.cache_clear()
