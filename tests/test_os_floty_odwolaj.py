"""Odwołanie zadania przyciskiem w panelu (hq/plugin/os_floty.py: POST /flota/os/{id}/odwolaj i `odwolaj_procesem`;
jarvo/os_floty_cli.py: `jarvo flota stop --json`). Bez Hermesa i bez systemd: trasa dostaje wstrzykniętego wykonawcę,
`odwolaj_procesem` podstawione `uruchom`, a wpis osi podmieniony odczyt `wpis`."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import types
from pathlib import Path

import pytest
from conftest import load_script
from fastapi import APIRouter, FastAPI
from fastapi.testclient import TestClient

from jarvo import os_floty_cli

OS = load_script("hq/plugin/os_floty.py", "jarvo_test_os_floty_odwolaj")


def _uklad(tmp_path, en=False):
    """Układ instalacji w tmp z językiem właściciela w USER.md."""
    u = types.SimpleNamespace(dane=tmp_path, jarvo_dane=tmp_path / "jarvo")
    if en:
        (u.jarvo_dane / "knowledge" / "user").mkdir(parents=True)
        (u.jarvo_dane / "knowledge" / "user" / "USER.md").write_text("- Język: angielski: pisz po angielsku\n", encoding="utf-8")
    return u


KARTA = "t_5b554892"
WYNIK = {"zadanie": KARTA, "lista": "zarchiwizowane na liście zadań", "lista_ok": True,
         "zatrzymane": ["a.scope", "b.scope"], "zywe": [], "czas_s": 1.2, "kod": 0}
WPISY = {f"k:{KARTA}": {"id": f"k:{KARTA}", "rodzaj": "karta", "stan": "w_toku"},
         "k:t_00ff00ff": {"id": "k:t_00ff00ff", "rodzaj": "panel", "stan": "w_toku"}}


def _klient(monkeypatch, wykonawca) -> TestClient:
    monkeypatch.setattr(OS, "wpis", lambda _plik, id_: WPISY.get(id_))
    router = APIRouter()
    OS.dolacz(router, plik=Path("nieuzywana.db"), odwolaj=wykonawca)
    app = FastAPI()
    app.include_router(router)
    return TestClient(app)


def test_trasa_odwoluje_karte_i_zwraca_wynik(monkeypatch):
    wolania = []
    k = _klient(monkeypatch, lambda karta: wolania.append(karta) or dict(WYNIK))
    r = k.post(f"/flota/os/k:{KARTA}/odwolaj")
    assert r.status_code == 200
    assert r.json() == {"odwolanie": {"zadanie": f"k:{KARTA}", "ok": True, "zatrzymane": 2, "zywe": [],
                                      "lista_ok": True}}
    assert wolania == [KARTA]


def test_trasa_mowi_o_zywych_procesach(monkeypatch):
    k = _klient(monkeypatch, lambda karta: {**WYNIK, "zywe": ["a.scope"], "kod": 1})
    d = k.post(f"/flota/os/k:{KARTA}/odwolaj").json()["odwolanie"]
    assert d["ok"] is False and d["zywe"] == ["a.scope"] and d["zatrzymane"] == 2


@pytest.mark.parametrize("id_", ["p:abc", "k:t_ZZZZ", "k:t_12", "k:t_aaaa1111", "k:t_00ff00ff", KARTA])
def test_trasa_404_dla_obcego_i_nieznanego(monkeypatch, id_):
    """Zły wzorzec, karta nieznana osi i wpis innego rodzaju: 404, wykonawca nie rusza."""
    wolania = []
    k = _klient(monkeypatch, lambda karta: wolania.append(karta) or dict(WYNIK))
    r = k.post(f"/flota/os/{id_}/odwolaj")
    assert r.status_code == 404 and r.json()["blad"]["kod"] == "brak"
    assert wolania == []


def test_trasa_502_gdy_polecenie_nie_dalo_wyniku(monkeypatch):
    def wykonawca(_karta):
        raise OS.BladOdwolania("kod 2")
    r = _klient(monkeypatch, wykonawca).post(f"/flota/os/k:{KARTA}/odwolaj")
    assert r.status_code == 502
    assert r.json()["blad"]["kod"] == "odwolanie" and r.json()["blad"]["komunikat_en"]


def test_odwolaj_procesem_wola_jarvo_flota_stop(tmp_path):
    start = tmp_path / "start.py"
    start.write_text("", encoding="utf-8")
    wolania = []

    def uruchom(argv, **kw):
        wolania.append((argv, kw))
        wyjscie = "ostrzeżenie\n" + json.dumps({**WYNIK, "zywe": ["a.scope"], "kod": 1}, ensure_ascii=False) + "\n"
        return types.SimpleNamespace(returncode=1, stdout=wyjscie, stderr="")

    d = OS.odwolaj_procesem(KARTA, uruchom=uruchom, start=start)
    assert d["zywe"] == ["a.scope"] and d["kod"] == 1
    argv, kw = wolania[0]
    assert argv == [sys.executable, "-I", "-X", "utf8", str(start), "flota", "stop", "--json", KARTA, "odwołane przyciskiem w panelu"]
    assert kw["timeout"] == OS.ODWOLAJ_S and kw["env"]["PYTHONIOENCODING"] == "utf-8" and "shell" not in kw


@pytest.mark.parametrize("kod, wyjscie", [(2, ""), (0, "to nie JSON"), (0, "[1, 2]"), (3, json.dumps(WYNIK))])
def test_odwolaj_procesem_blad_bez_wyniku(tmp_path, kod, wyjscie):
    start = tmp_path / "start.py"
    start.write_text("", encoding="utf-8")
    with pytest.raises(OS.BladOdwolania):
        OS.odwolaj_procesem(KARTA, start=start,
                            uruchom=lambda *_a, **_k: types.SimpleNamespace(returncode=kod, stdout=wyjscie, stderr=""))


def test_odwolaj_procesem_limit_czasu_i_brak_start(tmp_path):
    start = tmp_path / "start.py"
    with pytest.raises(OS.BladOdwolania):                       # brak start.py: nic nie uruchamia
        OS.odwolaj_procesem(KARTA, start=start, uruchom=lambda *_a, **_k: pytest.fail("nie powinno ruszyć"))
    start.write_text("", encoding="utf-8")

    def za_dlugo(argv, **kw):
        raise subprocess.TimeoutExpired(argv, kw["timeout"])
    with pytest.raises(OS.BladOdwolania):
        OS.odwolaj_procesem(KARTA, start=start, uruchom=za_dlugo)


def test_cli_stop_json_i_tekst(monkeypatch, capsys, tmp_path):
    """`jarvo flota stop`: --json wypisuje słownik z `odwolaj`, bez flagi tekst jak dotąd; kod wyjścia z wyniku."""
    wolania = []
    wynik = {**WYNIK, "zywe": ["a.scope"], "kod": 1}
    monkeypatch.setattr(os_floty_cli, "odwolaj",
                        lambda u, karta, powod, ot, *, uruchom: wolania.append((karta, powod)) or wynik)
    a = types.SimpleNamespace(zadanie=f" {KARTA} ", powod=["bo", "tak"], json=True)
    u = _uklad(tmp_path)
    assert os_floty_cli.polecenie_stop(u, a, None) == 1
    assert json.loads(capsys.readouterr().out) == wynik
    assert wolania == [(KARTA, "bo tak")]
    a.json = False
    assert os_floty_cli.polecenie_stop(u, a, None) == 1
    tekst = capsys.readouterr().out
    assert f"Zadanie {KARTA} odwołane przez właściciela" in tekst and "zatrzymane przebiegi: 2" in tekst
    assert "żywe procesy zadania: a.scope" in tekst


@pytest.mark.parametrize("en,slowo", [(False, "Użycie"), (True, "Usage")])
def test_cli_stop_zly_numer(monkeypatch, capsys, tmp_path, en, slowo):
    monkeypatch.setattr(os_floty_cli, "odwolaj", lambda *_a, **_k: pytest.fail("nie powinno ruszyć"))
    a = types.SimpleNamespace(zadanie="zadanie", powod=["powód"], json=True)
    assert os_floty_cli.polecenie_stop(_uklad(tmp_path, en), a, None) == 2
    assert slowo in capsys.readouterr().err


def test_trasa_za_ochrona_csrf_routera_wtyczki(monkeypatch):
    """Na routerze wtyczki (route_class=ochrona.Trasa) odwołanie z obcej strony albo bez znaku panelu to 403, a
    wykonawca nie rusza; z nagłówkiem panelu przechodzi."""
    ochrona = load_script("hq/plugin/ochrona.py", "jarvo_test_ochrona_odwolaj")
    monkeypatch.setattr(OS, "wpis", lambda _plik, id_: WPISY.get(id_))
    wolania = []
    router = APIRouter(route_class=ochrona.Trasa)
    OS.dolacz(router, plik=Path("nieuzywana.db"), odwolaj=lambda karta: wolania.append(karta) or dict(WYNIK))
    app = FastAPI()
    app.include_router(router)
    k = TestClient(app)
    assert k.post(f"/flota/os/k:{KARTA}/odwolaj", headers={"sec-fetch-site": "cross-site"}).status_code == 403
    assert k.post(f"/flota/os/k:{KARTA}/odwolaj").status_code == 403 and wolania == []
    assert k.post(f"/flota/os/k:{KARTA}/odwolaj", headers={ochrona.NAGLOWEK: "1"}).status_code == 200 and wolania == [KARTA]


# ------------------------------------------------------------------------------------------------ system nie odpowiada

SCOPE = f"hermes-worker-kanban-{KARTA}-run-7.scope"


def _zatrzymaj(monkeypatch, tmp_path, odpowiedzi, grupa=True, systemd=True, konczy=True):
    """`zatrzymaj_karte` przy systemd, który na kolejne pytania o procesy odpowiada wpisami `odpowiedzi` (None = milczy)."""
    from jarvo import sprzatanie_kart as sk
    monkeypatch.setattr(sk, "_systemctl", lambda: "/usr/bin/systemctl" if systemd else None)
    monkeypatch.setattr(sk, "GRUPY", tmp_path)
    moj, obcy = f"user-{os.getuid()}.slice", f"user-{os.getuid() + 1}.slice"      # to samo zadanie na innym koncie nie jest nasze
    for konto, nazwa in ([(moj, SCOPE), (moj, "hermes-worker-kanban-t_00ff00ff-run-1.scope"), (obcy, SCOPE)] if grupa else []):
        g = tmp_path / konto / nazwa
        g.mkdir(parents=True)
        (g / "cgroup.events").write_text("populated 1\nfrozen 0\n")
        (g / "cgroup.kill").write_text("")
    wolania, kolejka, zegar = [], list(odpowiedzi), iter(range(0, 1000, 3))

    def uruchom(argv, **_kw):
        wolania.append(argv[2:])
        if "list-units" not in argv:
            return subprocess.CompletedProcess(argv, 0, "", "")
        o = kolejka.pop(0) if len(kolejka) > 1 else kolejka[0]
        if o is None:
            raise subprocess.TimeoutExpired(argv, 10)
        return subprocess.CompletedProcess(argv, 0, "".join(f"{x} loaded active running x\n" for x in o), "")
    def spij(_s):                       # jądro opróżnia grupy, które dostały cgroup.kill
        for p in tmp_path.glob("*/*/cgroup.kill") if konczy else ():
            if p.read_text() == "1":
                (p.parent / "cgroup.events").write_text("populated 0\nfrozen 0\n")
    wynik = sk.zatrzymaj_karte(KARTA, uruchom=uruchom, spij=spij, zegar=lambda: next(zegar))
    zabite = sorted(p.parent.name for p in tmp_path.glob("*/*/cgroup.kill") if p.read_text() == "1")
    return wynik, [w for w in wolania if w[0] != "list-units"], zabite


def test_milczacy_systemd_to_nie_wiem_a_procesy_i_tak_gina(monkeypatch, tmp_path):
    (zatrzymane, zywe), polecenia, zabite = _zatrzymaj(monkeypatch, tmp_path, [None])
    assert zywe is None and zatrzymane == [SCOPE] and zabite == [SCOPE]           # cudze zadanie pracuje dalej
    wzor = f"hermes-worker-kanban-{KARTA}-run-*.scope"
    assert polecenia == [["stop", "--no-block", wzor], ["kill", "--kill-whom=all", "--signal=SIGKILL", wzor]]


def test_bez_systemctl_pyta_i_konczy_samo_jadro(monkeypatch, tmp_path):
    assert _zatrzymaj(monkeypatch, tmp_path, [], systemd=False) == (([SCOPE], []), [], [SCOPE])
    (zatrzymane, zywe), polecenia, _z = _zatrzymaj(monkeypatch, tmp_path / "2", [], systemd=False, konczy=False)
    assert (zatrzymane, zywe, polecenia) == ([SCOPE], [SCOPE], [])               # dalej żyje: nie udaje końca
    assert _zatrzymaj(monkeypatch, tmp_path / "3", [], grupa=False, systemd=False)[0] == ([], [])


@pytest.mark.parametrize("karta", ["*", "t_*", "t_5b55*", "t_5b554892-run-1.scope", "", "t_5b554892\n", "--all"])
def test_zly_numer_nie_wysyla_zadnego_sygnalu(monkeypatch, tmp_path, karta):
    from jarvo import sprzatanie_kart as sk
    monkeypatch.setattr(sk, "GRUPY", tmp_path)
    kill = tmp_path / f"user-{os.getuid()}.slice" / SCOPE / "cgroup.kill"
    kill.parent.mkdir(parents=True)
    (kill.parent / "cgroup.events").write_text("populated 1\n")
    kill.write_text("")
    for systemctl in ("/usr/bin/systemctl", None):
        monkeypatch.setattr(sk, "_systemctl", lambda s=systemctl: s)
        with pytest.raises(ValueError):
            sk.zatrzymaj_karte(karta, uruchom=lambda *_a, **_k: pytest.fail("poszło polecenie"))
    assert kill.read_text() == "" and sk.grupy_karty(karta) == []


def test_systemd_milknie_w_trakcie_a_potem_wraca(monkeypatch, tmp_path):
    (zatrzymane, zywe), _p, zabite = _zatrzymaj(monkeypatch, tmp_path, [[SCOPE], None, None, []])
    assert (zatrzymane, zywe, zabite) == ([SCOPE], [], [SCOPE])                   # potwierdzony koniec: nic nie żyje
    (zatrzymane, zywe), polecenia, _z = _zatrzymaj(monkeypatch, tmp_path / "2", [[]], grupa=False)
    assert (zatrzymane, zywe, polecenia) == ([], [], [])


def test_polecenie_i_trasa_mowia_nie_wiem(monkeypatch, tmp_path, capsys):
    from jarvo import sprzatanie_kart as sk
    from jarvo import srodowisko
    monkeypatch.setattr(srodowisko, "biezace", lambda _u: {})
    monkeypatch.setattr(sk, "zatrzymaj_karte", lambda *_a, **_k: ([], None))
    u = _uklad(tmp_path)
    a = types.SimpleNamespace(zadanie=KARTA, powod=["stop"], json=True)
    assert os_floty_cli.polecenie_stop(u, a, None) == 1
    d = json.loads(capsys.readouterr().out)
    assert (d["zywe"], d["nieznane"], d["kod"]) == ([], True, 1)
    a.json = False
    assert os_floty_cli.polecenie_stop(u, a, None) == 1
    assert "nie wiem" in capsys.readouterr().out
    _uklad(tmp_path, en=True)
    assert os_floty_cli.polecenie_stop(u, a, None) == 1
    out = capsys.readouterr().out
    assert f"Task {KARTA} cancelled by the owner: no Hermes" in out and "unknown, the system does not answer" in out
    odp = _klient(monkeypatch, lambda _k: d).post(f"/flota/os/k:{KARTA}/odwolaj").json()["odwolanie"]
    assert odp["nieznane"] is True and odp["ok"] is False
