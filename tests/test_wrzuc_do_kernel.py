"""`jarvo skrypt wrzuc_do_kernel` (jarvo/wrzuc_do_kernel.py): wiadomość wchodzi do skrzynki sesji omp raz, także od
agenta z własnym katalogiem domowym profilu. Skrzynki stoją w katalogu próby, a `omp` to atrapa."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import pytest

import atrapa_omp
from conftest import REPO

sys.path.insert(0, str(REPO))
from jarvo import cli, instalator  # noqa: E402
from jarvo import sesje_omp as so  # noqa: E402
from jarvo import wrzuc_do_kernel as wk  # noqa: E402

pytestmark = pytest.mark.posix_only
om = so.rdzen


class Proba:
    def __init__(self, dom: Path):
        self.dom, self.dane = dom, dom / "root" / "dane"

        def sesja(nazwa, skrzynka):
            return {"nazwa": nazwa, "skrzynka": skrzynka, "czat": "-1001", "watek": "7",
                    "panel": {"zaplecze": "omp", "sesja": "019aa-bb", "sesje": "~/sesje", "cwd": str(dom)}}
        self.konfig({"gpu": sesja("Kernel", "~/kernel"), "op": sesja("Operator", str(dom / "operator")),
                     "bez": sesja("Bez skrzynki", None), "poza": sesja("Poza domem", "/etc/kernel"),
                     "sklep": {"nazwa": "Sklep", "profil": "jarvo-sklep"}})

    def konfig(self, sesje: dict) -> None:
        kat = self.dane / "jarvo" / "konfig"
        kat.mkdir(parents=True, exist_ok=True)
        (kat / "sesje.json").write_text(json.dumps(sesje), encoding="utf-8")

    def uruchom(self, *argv: str) -> int:
        return cli.main(["skrypt", "wrzuc_do_kernel", *argv],
                        otoczenie=instalator.Otoczenie(env={"JARVO_ROOT": str(self.dane.parent)}))

    def nowe(self, skrzynka: str = "kernel") -> list[dict]:
        """Wiadomości w kolejności, w jakiej bierze je skrzynka."""
        return [json.loads(p.read_text(encoding="utf-8")) for p in sorted((self.dom / skrzynka / "nowe").glob("*.json"))]

    def poloz(self, sciezka: str) -> None:
        p = self.dom / sciezka
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text("{}", encoding="utf-8")


@pytest.fixture
def p(tmp_path, monkeypatch) -> Proba:
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("JARVO_JEZYK", "pl")
    return Proba(tmp_path)


def test_dwie_wiadomosci_w_kolejnosci_argumentow(p, capsys):
    # po samym id kolejność byłaby odwrotna
    assert p.uruchom("9:https://x.com/a/status/1", '10: „drugi: link”\n> cytat\n[[koniec]] ') == 0
    m = p.nowe()
    assert [x["message_id"] for x in m] == ["9", "10"]
    assert [x["tekst"] for x in m] == ["https://x.com/a/status/1", "„drugi: link”\n> cytat\n[[koniec]]"]
    assert {(x["zrodlo"], x["dopisek"], x["chat_id"], x["watek"]) for x in m} == {("reczne", "gpu", "-1001", "7")}
    assert capsys.readouterr().out.startswith("Kernel · 9: zapisane panel-")


def test_to_samo_id_wchodzi_raz(p, capsys):
    # najdłuższe id i id od podkreślnika: klucz panelu by ich nie przyjął
    for ile, argument in enumerate(("305:a", "_z:a", "x" * 64 + ":a"), 1):
        assert p.uruchom(argument, argument) == 0
        capsys.readouterr()
        assert p.uruchom(argument) == 0 and len(p.nowe()) == ile
        assert capsys.readouterr().out.endswith(": już jest\n")
    assert p.uruchom("5:a") == 0 and "5: zapisane" in capsys.readouterr().out   # 5 to nie końcówka 305


def test_id_z_kazdego_miejsca_skrzynki_i_z_dawnych_nazw(p, capsys):
    assert p.uruchom("305:a") == 0
    plik = next((p.dom / "kernel" / "nowe").glob("*.json"))
    for katalog in ("zrobione", "bledy", "wycofane"):
        cel = p.dom / "kernel" / katalog / plik.name
        cel.parent.mkdir(exist_ok=True)
        plik = plik.rename(cel)
        capsys.readouterr()
        assert p.uruchom("305:a") == 0
        assert capsys.readouterr().out == "Kernel · 305: już jest\n" and p.nowe() == [], katalog
    p.poloz("operator/zrobione/20261114-041000-318.json")
    p.poloz("operator/zrobione/panel-op2311.json")
    assert p.uruchom("--sesja", "OP", "318:było", "op2311:było", "321:nowe", "000-318:nowe") == 0
    assert capsys.readouterr().out.startswith("Operator · 318: już jest\nOperator · op2311: już jest\n")
    assert len(p.nowe("operator")) == 2


def test_naraz_z_kilku_procesow_jedna_wiadomosc(p):
    env = {**os.environ, "JARVO_ROOT": str(p.dane.parent)}
    argv = [sys.executable, "-I", str(REPO / "jarvo" / "start.py"), "skrypt", "wrzuc_do_kernel", "77:raz"]
    with ThreadPoolExecutor(4) as pula:
        wyniki = list(pula.map(lambda _i: subprocess.run(argv, env=env, capture_output=True, text=True, timeout=60),
                               range(4)))
    assert [r.returncode for r in wyniki] == [0] * 4, wyniki
    assert sorted("zapisane" in r.stdout for r in wyniki) == [False] * 3 + [True] and len(p.nowe()) == 1


def test_odmowa_z_powodem_i_bez_zapisu(p, capsys):
    for argv, fraza in ((["--sesja", "nieznana", "1:x"], "nie ma sesji „nieznana”"),
                        (["--sesja", "sklep", "1:x"], "nie ma sesji „sklep”"),
                        (["--sesja", "bez", "1:x"], "sesja „bez” nie ma czynnej skrzynki"),
                        (["--sesja", "poza", "1:x"], "niebezpieczna ścieżka"),
                        (["1:dobry", "bez-dwukropka"], "zły argument „bez-dwukropka”"),
                        (["../x:tekst"], "zły argument"), (["1:  "], "zły argument"),
                        (["x" * 65 + ":x"], "zły argument")):
        assert p.uruchom(*argv) == 1, argv
        wyj = capsys.readouterr()
        assert wyj.out == "" and fraza in wyj.err and wyj.err.endswith("sesje.json: gpu, op)\n"), wyj.err
    assert not (p.dom / "kernel").exists()
    p.konfig({})
    assert p.uruchom("1:x") == 1 and "o nazwie „Kernel”" in capsys.readouterr().err


def test_agent_z_domem_w_profilu_trafia_do_skrzynki_wlasciciela(p, monkeypatch, capsys):
    """Agent ma HOME w swoim profilu: `~/kernel` z sesje.json to nadal katalog konta, a nie profilu."""
    dom_profilu = p.dane / "profiles" / "jarvo" / "home"
    dom_profilu.mkdir(parents=True)
    monkeypatch.setenv("HOME", str(dom_profilu))
    monkeypatch.setattr(wk.dom_skrzynek, "__defaults__", (lambda: p.dom,))
    assert p.uruchom("319:od agenta") == 0, capsys.readouterr().err
    assert [m["tekst"] for m in p.nowe()] == ["od agenta"] and list(dom_profilu.iterdir()) == []
    assert os.environ["HOME"] == str(dom_profilu)
    # bez domu konta odmowa: wiadomość w profilu czekałaby bez końca
    monkeypatch.setattr(wk.dom_skrzynek, "__defaults__", (lambda: None,))
    assert p.uruchom("320:x") == 1 and "domowego konta nie da się ustalić" in capsys.readouterr().err
    assert len(p.nowe()) == 1 and list(dom_profilu.iterdir()) == []


def test_dom_konta_z_systemu():
    import pwd
    assert wk._dom_konta() == Path(pwd.getpwuid(os.getuid()).pw_dir)


def test_sesja_wykonuje_wiadomosc_raz_takze_po_restarcie(p, tmp_path, monkeypatch, capsys):
    """Od polecenia do odpowiedzi modelu: skrzynka bierze wiadomość, a to samo id po niej i po restarcie nie rusza
    drugiej tury."""
    at = tmp_path / "atrapa"
    monkeypatch.setenv("ATRAPA_OMP", str(at))
    monkeypatch.setenv("JARVO_OMP", str(atrapa_omp.zrob(at)))
    monkeypatch.setattr(so, "BEZCZYNNA_S", 0.0)
    moj, prawdziwe = os.path.realpath(tmp_path) + os.sep, so.straz_omp.procesy
    monkeypatch.setattr(so.straz_omp, "procesy",
                        lambda: [x for x in prawdziwe() if (x.get("katalog") or "").startswith(moj)])
    om._dzierzawy.clear()
    (tmp_path / "sesje").mkdir()
    w = om.wpisy(p.dane, tmp_path)["gpu"]

    def tury():
        rpc = at / "rpc.jsonl"
        wpisy = [json.loads(x) for x in rpc.read_text(encoding="utf-8").splitlines()] if rpc.exists() else []
        return [x["message"] for x in wpisy if x.get("type") == "prompt"]
    assert p.uruchom("400:policz\n> cytat z notatki") == 0
    so.skrzynka(w)
    assert len(tury()) == 1 and "policz\n> cytat z notatki" in tury()[0] and p.nowe() == []
    zrobione = [json.loads(x.read_text(encoding="utf-8")) for x in w.zrobione.glob("*.json")]
    assert [x["message_id"] for x in zrobione] == ["400"]
    assert om.przebieg(w, zrobione[0]["klucz"])["stan"] == "gotowe"
    assert om.przebieg(w, zrobione[0]["klucz"])["odpowiedz"]
    capsys.readouterr()
    assert p.uruchom("400:policz\n> cytat z notatki") == 0 and capsys.readouterr().out == "Kernel · 400: już jest\n"
    so.skrzynka(om.wpisy(p.dane, tmp_path)["gpu"])
    assert len(tury()) == 1


def test_po_angielsku(p, monkeypatch, capsys):
    monkeypatch.setenv("JARVO_JEZYK", "en")
    assert p.uruchom("1:a", "1:a") == 0
    wyj = capsys.readouterr().out.splitlines()
    assert wyj[0].startswith("Kernel · 1: saved panel-") and wyj[1] == "Kernel · 1: already there"
    assert p.uruchom("zle") == 1 and capsys.readouterr().err.startswith("error: wrong argument")
