"""hq/plugin/podagenci_omp.py: stan podagentów sesji omp z ogona transkryptu, katalog (inotify i stat), czujnik."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path
from types import SimpleNamespace

import pytest

from conftest import load_script

po = load_script("hq/plugin/podagenci_omp.py", "jarvo_podagenci_omp")
TRYBY = [pytest.param(True, id="inotify", marks=pytest.mark.skipif(not sys.platform.startswith("linux"),
                                                                    reason="inotify: Linux")),
         pytest.param(False, id="stat")]
T0 = 1_795_900_000.0


def iso(t: float) -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(t)) + f".{int(t * 1000) % 1000:03d}Z"


def linia(typ: str, t: float, **reszta) -> str:
    """Wpis w kolejności kluczy jak w omp 19 (type, customType…, id, parentId, timestamp, message…)."""
    if typ == "narzedzie":
        d = {"type": "custom", "customType": "tool_execution_start",
             "data": {"toolCallId": "toolu_1", "toolName": reszta["nazwa"], "startedAt": iso(t),
                      "args": {"command": "x" * reszta.get("dlugosc", 10)}}, "id": "a", "parentId": None,
             "timestamp": iso(t)}
    elif typ == "wynik":
        d = {"type": "message", "id": "b", "parentId": "a", "timestamp": iso(t), "runtime": {"version": "19.2.1"},
             "message": {"role": "toolResult", "content": [{"type": "text", "text": "y" * reszta.get("dlugosc", 10)}]}}
    elif typ == "asystent":
        d = {"type": "message", "id": "c", "parentId": "b", "timestamp": iso(t), "runtime": {"version": "19.2.1"},
             "message": {"role": "assistant", "content": [{"type": "text", "text": reszta.get("tekst", "ok")}],
                         "usage": {"input": 1}, "stopReason": reszta["stop"], "timestamp": int(t * 1000)}}
    elif typ == "wyjscie":
        d = {"type": "custom", "customType": "session_exit",
             "data": {"reason": "dispose", "kind": reszta.get("kind", "normal"), "recordedAt": iso(t)},
             "id": "d", "parentId": "c", "timestamp": iso(t)}
    elif typ == "dopisek":
        d = {"type": "custom_message", "customType": "irc", "content": "hej", "id": "e", "parentId": "d",
             "timestamp": iso(t)}
    else:
        raise ValueError(typ)
    return json.dumps(d, separators=(",", ":")) + "\n"


def nowy(katalog: Path, nazwa: str, t: float) -> Path:
    p = katalog / f"{nazwa}.jsonl"
    p.write_text(json.dumps({"type": "title", "v": 1, "title": "", "pad": " " * 100}) + "\n"
                 + json.dumps({"type": "session", "version": 3, "id": "01a2", "timestamp": iso(t), "cwd": "/tmp"},
                              separators=(",", ":")) + "\n", encoding="utf-8")
    (katalog / f".{nazwa}.jsonl.lock.os").touch()
    return p


def dopisz(p: Path, *linie: str) -> None:
    with p.open("a", encoding="utf-8") as f:
        f.write("".join(linie))


@pytest.fixture
def katalog(tmp_path):
    k = tmp_path / "2026-11-15T13-42-44-107Z_01a1df72"
    k.mkdir()
    return k


@pytest.mark.parametrize("stan,oczekiwany", [("failed", "blad"), ("cancelled", "przerwany")])
def test_blad_tla_po_odpowiedzi_nie_wysyla_sukcesu(katalog, stan, oczekiwany):
    plik = nowy(katalog, "Pomiar", T0)
    p = po.Podagent("Pomiar", str(plik), konce_od=T0)
    dopisz(plik, json.dumps({"type": "message", "message": {"role": "toolResult", "toolCallId": "c1",
                             "details": {"async": {"state": "running"}}}}) + "\n",
           linia("asystent", T0 + 1, stop="stop", tekst="Wysłano."),
           json.dumps({"type": "custom", "customType": "job_result", "timestamp": iso(T0 + 20),
                       "data": {"toolCallId": "c1", "result": {"details": {"async": {"state": stan}}}}}) + "\n")
    po.odswiez(p)
    assert [(k["stan"], k["wynik"]) for k in p.wez_konce(T0 + 30)] == [(oczekiwany, "")]


def test_podagent_czeka_na_oba_polecenia_po_odpowiedzi_i_oddaje_raz(katalog):
    plik = nowy(katalog, "Pomiar", T0)
    p = po.Podagent("Pomiar", str(plik), konce_od=T0)

    def start(id_):
        return json.dumps({"type": "message", "message": {"role": "toolResult", "toolCallId": id_,
                           "details": {"async": {"state": "running", "jobId": id_}}}}) + "\n"

    def wynik(id_):
        return json.dumps({"type": "custom", "customType": "job_result", "timestamp": iso(T0 + 181),
                           "data": {"toolCallId": id_, "result": {"details": {"async": {"state": "completed"}}}}}) + "\n"

    dopisz(plik, start("a"), start("b"), linia("asystent", T0 + 5, stop="stop", tekst="Wynik pracy."))
    po.odswiez(p)
    assert p.stan == "pracuje" and not p.wez_konce(T0 + 100)
    dopisz(plik, wynik("b"), wynik("b"), wynik("obcy"))
    po.odswiez(p)
    assert p.stan == "pracuje" and not p.wez_konce(T0 + 180)
    dopisz(plik, wynik("a"))
    po.odswiez(p)
    assert p.stan == "gotowe" and p.koniec == T0 + 181
    assert [k["wynik"] for k in p.wez_konce(T0 + 185)] == ["Wynik pracy."]
    dopisz(plik, wynik("a"))
    po.odswiez(p)
    assert not p.wez_konce(T0 + 190)


def _tlo(id_, stan, t=T0 + 5, wypelnienie=0):
    dane = {"toolCallId": id_, "details": {"async": {"state": stan}}}
    if stan == "running":
        d = {"type": "message", "message": {"role": "toolResult", **dane}}
    else:
        d = {"type": "custom", "customType": "job_result",
             "data": {"toolCallId": id_, "result": {**dane, "content": "x" * wypelnienie}}}
    return json.dumps({**d, "timestamp": iso(t)}) + "\n"


@pytest.mark.parametrize("duzy", [True, False])
def test_wznowienie_odtwarza_oczekiwanie_i_czas_duzego_wyniku(katalog, monkeypatch, duzy):
    if duzy:
        monkeypatch.setattr(po, "CALY_MAKS", po.OKNO_START)
    plik = nowy(katalog, "Pomiar", T0)
    dopisz(plik, _tlo("a", "running"), linia("wynik", T0 + 6, dlugosc=po.OKNO_START * 2),
           linia("asystent", T0 + 7, stop="stop", tekst="Wysłano."))
    p = po.Podagent("Pomiar", str(plik))
    po.odswiez(p)
    assert p.stan == "pracuje"
    p.konce_od = T0
    dopisz(plik, _tlo("a", "completed", T0 + 40, 10000))
    po.odswiez(p)
    assert [(r["koniec"], r["wynik"]) for r in p.wez_konce(T0 + 41)] == [(T0 + 40, "Wysłano.")]
    dopisz(plik, linia("wyjscie", T0 + 100))
    po_restarcie = po.Podagent("Pomiar", str(plik), konce_od=T0 + 41)
    po.odswiez(po_restarcie)
    assert po_restarcie.stan == "gotowe" and not po_restarcie.wez_konce(T0 + 101)


@pytest.mark.parametrize("pierwszy,drugi", [("failed", "cancelled"), ("cancelled", "failed")])
def test_blad_tla_niezalezny_od_kolejnosci_i_nie_przechodzi_na_korekte(katalog, pierwszy, drugi):
    for korekta in (False, True):
        plik = nowy(katalog, str(korekta), T0)
        dopisz(plik, _tlo("a", "running"), _tlo("b", "running"), linia("asystent", T0 + 6, stop="stop"),
               _tlo("a", pierwszy, T0 + 8))
        if korekta:
            dopisz(plik, linia("dopisek", T0 + 9), linia("asystent", T0 + 10, stop="stop", tekst="Korekta"))
        dopisz(plik, _tlo("b", "completed" if korekta else drugi, T0 + 12))
        p = po.Podagent(plik.stem, str(plik), konce_od=T0)
        po.odswiez(p)
        assert [(r["stan"], r["wynik"]) for r in p.wez_konce(T0 + 20)] == [
            ("gotowe", "Korekta") if korekta else ("blad", "")]


def nazwy(k) -> list[str]:
    return [p["nazwa"] for p in k.lista()]


@pytest.mark.parametrize("inotify", TRYBY)
def test_praca_narzedzie_koniec_i_znikniecie(katalog, inotify):
    teraz = time.time()
    k = po.Katalog(katalog, inotify=inotify, proc=None)
    assert k.tik(teraz) is False and k.lista() == []
    p = nowy(katalog, "PisanieNaZywo", teraz - 30)
    dopisz(p, linia("narzedzie", teraz - 5, nazwa="bash"))
    assert k.tik(teraz) is True
    assert k.lista() == [{"nazwa": "PisanieNaZywo", "stan": "pracuje", "faza": "narzedzie", "narzedzie": "bash",
                          "od": pytest.approx(teraz - 30, abs=0.01), "koniec": None, "kroki": 1,
                          "krok_at": pytest.approx(teraz - 5, abs=0.01)}]
    assert k.tik(teraz) is False                                   # bez zmian: nic
    dopisz(p, linia("wynik", teraz - 4))
    assert k.tik(teraz) is True and k.lista()[0]["faza"] == "model"
    dopisz(p, linia("wynik", teraz - 4))                            # dalej myśli: widok ten sam
    assert k.tik(teraz) is False
    dopisz(p, linia("asystent", teraz - 2, stop="stop"))
    assert k.tik(teraz) is True
    assert k.lista()[0]["stan"] == "gotowe" and k.lista()[0]["koniec"] == pytest.approx(teraz - 2, abs=0.01)
    dopisz(p, linia("wyjscie", teraz - 1))                          # dispose po końcu nic nie zmienia
    assert k.tik(teraz) is False
    assert k.tik(teraz - 2 + po.PO_KONCU_S + 0.1) is True and k.lista() == []
    k.zamknij()


@pytest.mark.parametrize("inotify", TRYBY)
def test_przerwany_restart_i_wznowienie(katalog, inotify):
    teraz = time.time()
    k = po.Katalog(katalog, inotify=inotify, proc=None)
    p = nowy(katalog, "WidokiSzybciej", teraz - 60)
    dopisz(p, linia("narzedzie", teraz - 9, nazwa="edit"), linia("wyjscie", teraz - 8, kind="process_exit"))
    k.tik(teraz)
    assert k.lista()[0]["stan"] == "przerwany" and k.lista()[0]["koniec"] == pytest.approx(teraz - 8, abs=0.01)
    dopisz(p, linia("dopisek", teraz - 1))                          # omp po restarcie wznawia podagenta
    assert k.tik(teraz) is True and k.lista()[0]["stan"] == "pracuje" and k.lista()[0]["koniec"] is None
    dopisz(p, linia("asystent", teraz, stop="aborted"))
    k.tik(teraz)
    assert k.lista()[0]["stan"] == "przerwany"
    k.zamknij()


@pytest.mark.parametrize("inotify", TRYBY)
def test_ogon_duzego_transkryptu_i_niepelna_linia(katalog, inotify):
    teraz = time.time()
    p = nowy(katalog, "Duzy", teraz - 3600)
    dopisz(p, *[linia("wynik", teraz - 100, dlugosc=5000) for _ in range(400)])      # ok. 2 MB historii
    dopisz(p, linia("narzedzie", teraz - 2, nazwa="grep"))
    k = po.Katalog(katalog, inotify=inotify, proc=None)
    k.tik(teraz)
    assert k.lista()[0]["narzedzie"] == "grep" and k.lista()[0]["od"] == pytest.approx(teraz - 3600, abs=0.01)
    pod = k._podagenci["Duzy"]
    assert pod.bajt == p.stat().st_size
    kawalek = linia("asystent", teraz - 1, stop="stop")
    dopisz(p, kawalek[:40])                                         # omp jeszcze pisze linię
    assert k.tik(teraz) is False and k.lista()[0]["stan"] == "pracuje"
    dopisz(p, kawalek[40:])
    assert k.tik(teraz) is True and k.lista()[0]["stan"] == "gotowe"
    # wielka linia na końcu (wynik większy niż OKNO_START): ogon szuka dalej
    q = nowy(katalog, "Wielki", teraz - 50)
    dopisz(q, linia("narzedzie", teraz - 3, nazwa="read"), linia("wynik", teraz - 2, dlugosc=po.OKNO_START * 2))
    k2 = po.Katalog(katalog, inotify=inotify, proc=None)
    k2.tik(teraz)
    assert {x["nazwa"]: x["faza"] for x in k2.lista()}["Wielki"] == "model"
    k.zamknij()
    k2.zamknij()


@pytest.mark.parametrize("inotify", TRYBY)
def test_stare_nieczytane_az_do_wznowienia_i_pominiete_pliki(katalog, inotify):
    teraz = time.time()
    stary = nowy(katalog, "AktualneHack", teraz - 3 * 86400)
    dopisz(stary, linia("narzedzie", teraz - 3 * 86400, nazwa="bash"))   # zabity dawno bez session_exit
    os.utime(stary, (teraz - 3 * 86400, teraz - 3 * 86400))
    (katalog / "changes.jsonl").write_text(linia("narzedzie", teraz, nazwa="bash"), encoding="utf-8")
    (katalog / "2026-10-14T15-41-26-227Z_01a13b13.jsonl").write_text(linia("narzedzie", teraz, nazwa="bash"))
    (katalog / "1041.bash.log").write_text("x")
    k = po.Katalog(katalog, inotify=inotify, proc=None)
    k.tik(teraz)
    assert k.lista() == []                                          # stary bez odczytu, reszta to nie podagenci
    dopisz(stary, linia("dopisek", teraz))                          # rodzic pisze do zaparkowanego podagenta
    t = teraz
    for _ in range(int(po.ZIMNE_OBIEG_S / 0.15) + 2):                # bez inotify: obieg zimnych w ZIMNE_OBIEG_S
        t += 0.15
        if k.tik(t):
            break
    assert nazwy(k) == ["AktualneHack"] and k.lista()[0]["stan"] == "pracuje"
    os.remove(stary)
    k.tik(t + 0.15)
    k.tik(t + 0.3)
    assert k.lista() == []
    k.zamknij()


def test_nowy_podagent_w_tym_samym_ziarnie_mtime_katalogu(katalog, monkeypatch):
    """mtime katalogu ma ziarno zegara systemu plików (Windows ok. 16 ms, HFS+ 1 s): transkrypt utworzony w tym samym
    ziarnie co poprzedni tik go nie zmienia, a podagent ma być widoczny w następnym tiku (CI Windows 30.11: test
    pracy podagenta padał co któryś bieg). Przegląd o ZIARNO_S późniejszy niż mtime jest pewny i się nie powtarza."""
    teraz = time.time()
    k = po.Katalog(katalog, inotify=False, proc=None)
    assert k.tik(teraz) is False
    przed = os.stat(katalog).st_mtime_ns
    p = nowy(katalog, "WZiarnie", teraz - 30)
    dopisz(p, linia("narzedzie", teraz - 5, nazwa="bash"))
    os.utime(katalog, ns=(przed, przed))                            # jak plik utworzony w tym samym ziarnie
    assert k.tik(teraz) is True and nazwy(k) == ["WZiarnie"]
    przeglady, prawdziwy = [], os.scandir
    monkeypatch.setattr(po.os, "scandir", lambda *a, **kw: (przeglady.append(a), prawdziwy(*a, **kw))[1])
    pozniej = przed / 1e9 + po.ZIARNO_S + 1
    assert k.tik(pozniej) is False and len(przeglady) == 1          # ostatni przegląd był jeszcze w ziarnie
    assert k.tik(pozniej) is False and len(przeglady) == 1          # ten już po nim: katalog bez zmian, bez przeglądu
    k.zamknij()


@pytest.mark.posix_only
def test_martwy_proces_bez_session_exit(katalog, tmp_path):
    """Atrapa linuksowego /proc/<pid>/fd z dowiązań symbolicznych (na macOS tylko jako atrapa). Windows nie ma /proc,
    a `os.readlink` oddaje tam cel z przedrostkiem `\\\\?\\`, więc ta atrapa nie pokazuje niczego, co kod tam spotka."""
    teraz = time.time()
    p = nowy(katalog, "Zabity", teraz - 600)
    dopisz(p, linia("narzedzie", teraz - 300, nazwa="bash"))
    os.utime(p, (teraz - 300, teraz - 300))
    q = nowy(katalog, "Czeka", teraz - 600)
    dopisz(q, linia("narzedzie", teraz - 300, nazwa="wait"))
    os.utime(q, (teraz - 300, teraz - 300))
    proc = tmp_path / "proc"
    (proc / "4242" / "fd").mkdir(parents=True)
    (proc / "4242" / "fd" / "7").symlink_to(q)                      # omp trzyma tylko transkrypt „Czeka”
    (proc / "self").mkdir()
    k = po.Katalog(katalog, inotify=False, proc=proc)
    assert k.tik(teraz) is True
    assert {x["nazwa"]: x["stan"] for x in k.lista()} == {"Czeka": "pracuje", "Zabity": "przerwany"}
    assert k._pid == 4242


def test_bez_proc_cisza_dluzsza_niz_limit(katalog):
    teraz = time.time()
    p = nowy(katalog, "Cichy", teraz - 600)
    dopisz(p, linia("narzedzie", teraz - 200, nazwa="bash"))
    os.utime(p, (teraz - 200, teraz - 200))
    k = po.Katalog(katalog, inotify=False, proc=None)
    k.tik(teraz)
    assert k.lista()[0]["stan"] == "pracuje"                        # długie narzędzie bez /proc: dalej pracuje
    assert k.tik(teraz + po.BEZ_PROC_S) is True and k.lista()[0]["stan"] == "przerwany"


class Hub:
    def __init__(self):
        self.ramki = []

    def nadaj(self, typ, dane, watek_id=None):
        self.ramki.append((typ, dane))

    def subskrybowane_watki(self):
        return set()

    def konce(self):
        return [d for t, d in self.ramki if t == "rozmowca.koniec"]


def test_czujnik_zdarzenie_tylko_przy_zmianie(tmp_path):
    sesje = tmp_path / "sesje"
    sesje.mkdir()
    plik = sesje / "2026-11-15T13-42-44-107Z_01a1df72-2c8b.jsonl"
    plik.write_text("{}\n")
    w = SimpleNamespace(klucz="op", sesje=sesje, sesja="01a1df72-2c8b", blad="")
    zly = SimpleNamespace(klucz="gpu", sesje=None, sesja="", blad="niebezpieczna ścieżka")
    hub, wolania = Hub(), []

    def plik_sesji(w_):
        wolania.append(w_.klucz)
        return plik

    cz = po.Czujnik(hub, lambda: {"op": w, "gpu": zly}, plik_sesji, proc=None)
    assert cz.tik() == [] and hub.ramki == []                       # sesja bez podagentów: nic
    assert cz.stan("s:op") == {"podagenci": [], "podagenci_at": pytest.approx(time.time(), abs=5)}
    katalog = sesje / plik.name[:-6]
    katalog.mkdir()
    teraz = time.time()
    dopisz(nowy(katalog, "ZapleczeSzybciej", teraz - 10), linia("narzedzie", teraz, nazwa="wait"))
    z = cz.tik()
    assert [r[0] for r in hub.ramki] == ["rozmowca.podagenci"]
    assert z[0]["klucz"] == "s:op" and [p["nazwa"] for p in z[0]["podagenci"]] == ["ZapleczeSzybciej"]
    assert cz.stan("s:op")["podagenci"] == z[0]["podagenci"]
    ile = len(wolania)                                              # nowy katalog podagentów: plik sesji szukany znowu
    assert cz.tik() == [] and len(hub.ramki) == 1                   # bez zmian: bez zdarzenia
    assert len(wolania) == ile                                      # katalog sesji stoi: bez szukania pliku sesji
    cz.zamknij()


def test_model_i_poziom_myslenia_podagenta(tmp_path):
    """1.12 właściciel: przy podagencie ma być widać, na jakim modelu pracuje. Model startowy stoi w nagłówku,
    zmiana w trakcie pracy w środku albo na końcu transkryptu; panel uruchomiony później czyta tylko koniec pliku."""
    zm = lambda t, model: json.dumps({"type": "model_change", "id": "m", "parentId": None, "timestamp": iso(t),  # noqa: E731
                                      "runtime": {"version": "19.2.1"}, "model": model}, separators=(",", ":")) + "\n"
    poziom = json.dumps({"type": "thinking_level_change", "id": "t", "parentId": "m", "timestamp": iso(T0),
                         "thinkingLevel": "medium", "configured": "medium"}, separators=(",", ":")) + "\n"
    kat = tmp_path / "sesja"
    kat.mkdir()
    p = nowy(kat, "Stary", T0 - 600)
    dopisz(p, zm(T0 - 600, "anthropic/claude-fable-5-2"), poziom, zm(T0 - 500, "anthropic/claude-opus-5-5"),
           linia("wynik", T0 - 400, dlugosc=po.OKNO_START * 2), linia("narzedzie", T0 - 5, nazwa="bash"))
    q = nowy(kat, "BezModelu", T0 - 60)
    dopisz(q, linia("narzedzie", T0 - 5, nazwa="read"))
    k = po.Katalog(kat, inotify=False)
    k.tik(T0)
    widok = {w["nazwa"]: w for w in k.lista()}
    assert (widok["Stary"]["model"], widok["Stary"]["poziom"]) == ("anthropic/claude-opus-5-5", "medium")
    assert "model" not in widok["BezModelu"] and "poziom" not in widok["BezModelu"]
    dopisz(p, zm(T0 + 1, "openai/gpt-6"))                           # zmiana na żywo: z końca transkryptu
    os.utime(p, (T0 + 1, T0 + 1))
    assert k.tik(T0 + 3) is True
    assert {w["nazwa"]: w for w in k.lista()}["Stary"]["model"] == "openai/gpt-6"


def test_pomocnik_z_innego_narzedzia_stoi_na_liscie_podagentow(tmp_path):
    """20.12 właściciel nie widział w panelu, że Gemini pracuje dla Operatora: wpis `w-tle` z polem `pomocnik` jest na
    tej samej liście co podagenci omp, a znika, gdy kończy się jego proces albo wpis."""
    import json
    import os

    from hq.plugin import omp_sesje
    sesje, skrzynka = tmp_path / "sesje", tmp_path / "skrzynka"
    (skrzynka / "w-tle").mkdir(parents=True)
    sesje.mkdir()
    plik = sesje / "2026-12-20T10-00-00-000Z_01a1df72-2c8b.jsonl"
    plik.write_text("{}\n")
    katalog = sesje / plik.name[:-6]
    katalog.mkdir()
    w = SimpleNamespace(klucz="op", sesje=sesje, sesja="01a1df72-2c8b", blad="", skrzynka=skrzynka)
    hub, czas = Hub(), [time.time()]
    cz = po.Czujnik(hub, lambda: {"op": w}, lambda _w: plik, proc=None, zegar=lambda: czas[0],
                    pomocnicy=omp_sesje.pomocnicy)
    assert cz.tik() == []
    wpis = skrzynka / "w-tle" / f"{os.getpid()}.json"
    wpis.write_text(json.dumps({"pid": os.getpid(), "opis": "Neon: przegląd", "od": 1797780000,
                                "pomocnik": {"nazwa": "Neon: przegląd", "model": "gemini-4-neon", "poziom": "high",
                                             "narzedzie": "agy"}}), encoding="utf-8")
    (skrzynka / "w-tle" / "1.json").write_text(json.dumps({"pid": os.getpid(), "opis": "czujka testów", "od": 1}))
    assert cz.tik() == []                                           # skrzynka czytana co POMOCNICY_S, nie co tik
    czas[0] += po.POMOCNICY_S + 0.1
    dopisz(nowy(katalog, "RustCzesc1", czas[0] - 10), linia("narzedzie", czas[0], nazwa="bash"))
    (z,) = cz.tik()
    assert [(p["nazwa"], p["stan"], p.get("model"), p.get("poziom"), p["narzedzie"]) for p in z["podagenci"]] == [
        ("RustCzesc1", "pracuje", None, None, "bash"), ("Neon", "pracuje", "gemini-4-neon", "high", "agy")]
    assert z["podagenci"][1]["opis"] == "przegląd"
    assert z["podagenci"][1]["rodzaj"] == "agent"  # czujka i pomocnik dotyczą jednego PID-u
    assert omp_sesje.w_tle(w) and len(omp_sesje.w_tle(w)) == 2      # stan „w tle” rozmówcy dalej liczy oba wpisy
    wpis.unlink()
    czas[0] += po.POMOCNICY_S + 0.1
    (z,) = cz.tik()
    assert [p["nazwa"] for p in z["podagenci"]] == ["RustCzesc1", "czujka testów"]
    assert z["podagenci"][1]["rodzaj"] == "program"
    cz.zamknij()


@pytest.fixture
def flota(tmp_path):
    from hq.plugin import ochrona, omp_sesje, rozmowy

    t = [time.time()]
    sesje = tmp_path / "sesje"
    sesje.mkdir()
    wpisy = {}
    hub = Hub()
    db = rozmowy.Rozmowy(tmp_path / "rozmowy.db", zegar=lambda: t[0])
    db.migruj()
    for nazwa in ("operator", "kernel"):
        skrzynka = tmp_path / nazwa
        (skrzynka / "w-tle").mkdir(parents=True)
        wpisy[nazwa] = SimpleNamespace(klucz=nazwa, sesje=sesje, sesja=nazwa, skrzynka=skrzynka)
        (sesje / f"2026_{nazwa}.jsonl").touch()
        (sesje / f"2026_{nazwa}").mkdir()
    db.zsynchronizuj_rozmowcow([dict(klucz=f"s:{n}", zaplecze="omp", wpis=n) for n in wpisy])

    def nowy_czujnik():
        return po.Czujnik(hub, lambda: wpisy, omp_sesje.plik_sesji, pomocnicy=omp_sesje.pomocnicy, db=db,
                          utajnij=ochrona.utajnij_krok, poufny=ochrona.poufny_krok, zegar=lambda: t[0],
                          log=pytest.fail)

    def wyniki(n):
        return [w["dane"] for w in db.wpisy(db.rozmowca("s:" + n)["watek_id"])]

    try:
        yield nowy_czujnik, t, sesje, wyniki, hub
    finally:
        db.zamknij()


def odpowiedz(t, stop, koszt, wynik):
    wpis = json.loads(linia("asystent", t, stop=stop, tekst=wynik))
    wpis["message"].update(model="model-a", usage={"cost": {"total": koszt}})
    wpis["message"]["content"].insert(0, {"type": "thinking", "thinking": "nie do pokazania"})
    return json.dumps(wpis) + "\n"


def test_wynik_raz_w_swojej_rozmowie_i_koszt_sprzed_ogona(flota):
    czujnik, czas, sesje, wyniki, hub = flota
    t = czas[0]
    p = nowy(sesje / "2026_operator", "Raport", t - 60)
    dopisz(p, odpowiedz(t - 59, "toolUse", 0.125, ""), linia("narzedzie", t - 58, nazwa="read"),
           linia("wynik", t - 57, dlugosc=po.OKNO_START * 2), linia("narzedzie", t - 20, nazwa="edit"))
    k = nowy(sesje / "2026_kernel", "Raport", t - 20)
    dopisz(k, linia("narzedzie", t - 10, nazwa="bash"))
    cz = czujnik()
    cz.tik()
    (w,) = cz.stan("s:operator")["podagenci"]
    assert (w["model"], w["kroki"], w["zuzycie"]["koszt"]) == ("model-a", 2, 0.125)
    (w,) = cz.stan("s:kernel")["podagenci"]
    assert w["narzedzie"] == "bash" and "zuzycie" not in w
    czas[0] += 1
    dopisz(p, odpowiedz(t + 1, "stop", 0.25, "Raport gotowy, szczegóły: https://example.com/raport/7."))
    cz.tik()
    cz.zamknij()
    cz = czujnik()                                       # restart panelu czyta te same transkrypty od nowa
    cz.tik()
    (powiadomienie,) = hub.konce()
    assert (powiadomienie["klucz"], powiadomienie["nazwa"], powiadomienie["stan"]) == ("s:operator", "Raport", "gotowe")
    (koniec,) = wyniki("operator")
    assert (koniec["stan"], koniec["zuzycie"]["koszt"], koniec["kroki"]) == ("gotowe", 0.375, 2)
    assert koniec["skrot"] == "Raport gotowy, szczegóły: example.com." and koniec["linki"] == ["https://example.com/raport/7"]
    assert (koniec["od"], koniec["koniec"]) == (pytest.approx(t - 60, abs=0.01), pytest.approx(t + 1, abs=0.01))
    assert not wyniki("kernel") and "nie do pokazania" not in str(hub.ramki)
    czas[0] += po.PO_KONCU_S + 1
    cz.tik()
    assert not cz.stan("s:operator")["podagenci"]
    cz.zamknij()


@pytest.mark.parametrize("wyjscie", [True, False])
def test_zatrzymanie_przed_pierwszym_krokiem_i_ogloszenie_po_koncu(flota, wyjscie):
    czujnik, czas, sesje, wyniki, hub = flota
    cz = czujnik()
    cz.tik()
    t = czas[0] + 1
    p = nowy(sesje / "2026_operator", "Analiza", t)
    nowy(sesje / "2026_operator", "SamNaglowek", t)
    dopisz(p, json.dumps({"type": "session_init", "task": "Sprawdź godziny odbioru.", "timestamp": iso(t)}) + "\n",
           json.dumps({"type": "message", "timestamp": iso(t), "message": {
               "role": "user", "content": [{"type": "text", "text": "Sprawdź godziny odbioru."}]}}) + "\n")
    if wyjscie:
        dopisz(p, linia("wyjscie", t + 1))
    os.utime(p, (t + 1, t + 1))
    czas[0] = t + (1 if wyjscie else po.BEZ_PROC_S + 10)
    cz.tik()
    ogloszenie = {"type": "custom_message", "customType": "irc", "details": {"broadcast": True},
                  "content": "Incoming IRC message from agent `Main`:\nWspólna wiadomość", "timestamp": iso(t + 2)}
    dopisz(p, json.dumps(ogloszenie) + "\n")
    czas[0] += po.ZWLOKA_S + 1
    cz.tik()
    cz.tik()
    (wpis,) = wyniki("operator")
    (sygnal,) = hub.konce()
    assert wpis["stan"] == sygnal["stan"] == ("przerwany" if wyjscie else "blad")
    assert sygnal["klucz"] == "s:operator" and wpis["nazwa"] == "Analiza" and not wyniki("kernel")
    assert not any(w["nazwa"] == "Analiza" and w["stan"] == "pracuje" for w in cz.stan("s:operator")["podagenci"])
    cz.zamknij()


def test_ogloszenie_po_wyniku_nie_budzi_zakonczonej_pracy(flota):
    czujnik, czas, sesje, wyniki, hub = flota
    cz = czujnik()
    cz.tik()
    p = nowy(sesje / "2026_kernel", "Check", czas[0])
    czas[0] += 1
    dopisz(p, odpowiedz(czas[0], "stop", 0, "Ready."))
    cz.tik()
    czas[0] += 1
    dopisz(p, json.dumps({"type": "custom_message", "customType": "irc", "details": {"broadcast": True},
                          "content": "Announcement", "timestamp": iso(czas[0])}) + "\n")
    cz.tik()
    assert cz.stan("s:kernel")["podagenci"][0]["stan"] == "gotowe"
    assert [w["wynik"] for w in wyniki("kernel")] == ["Ready."] and len(hub.konce()) == 1
    cz.zamknij()


def test_chwilowa_odmowa_raportu_po_zakonczeniu_bez_dalszych_zapisow(flota, monkeypatch):
    czujnik, czas, sesje, wyniki, hub = flota
    cz = czujnik()
    cz.tik()
    p = nowy(sesje / "2026_operator", "Raport", czas[0])
    czas[0] += 1
    dopisz(p, odpowiedz(czas[0], "stop", 0, ""))
    raport = p.with_suffix(".md")
    raport.write_text("Gotowe po ponowieniu.", encoding="utf-8")
    prawdziwe = os.open

    def odmowa(nazwa, *a, **kw):
        if Path(nazwa) == raport:
            raise PermissionError()
        return prawdziwe(nazwa, *a, **kw)

    with monkeypatch.context() as m:
        m.setattr(os, "open", odmowa)
        cz.tik()
        assert not wyniki("operator") and not hub.konce()
    czas[0] += 1
    cz.tik()
    cz.tik()
    assert [w["wynik"] for w in wyniki("operator")] == ["Gotowe po ponowieniu."] and len(hub.konce()) == 1
    cz.zamknij()


def test_koniec_gdy_panel_wylaczony_i_szybkie_wznowienie(flota):
    czujnik, czas, sesje, wyniki, _ = flota
    t = czas[0]
    p = nowy(sesje / "2026_kernel", "Plan", t - 20)
    cz = czujnik()
    cz.tik()
    dopisz(p, linia("narzedzie", t + 0.5, nazwa="read"), linia("wyjscie", t + 1, kind="signal"))
    czas[0] += 1
    cz.tik()
    czas[0] += 1
    dopisz(p, linia("dopisek", czas[0]))                 # omp wstał od razu i prowadzi podagenta dalej
    cz.tik()
    czas[0] += 4
    cz.tik()
    assert not wyniki("kernel") and cz.stan("s:kernel")["podagenci"][0]["od"] == pytest.approx(t - 20, abs=0.01)
    cz.zamknij()
    dopisz(p, odpowiedz(czas[0], "stop", 0.05, "Nowy plan"), linia("dopisek", czas[0] + 5),
           linia("narzedzie", czas[0] + 6, nazwa="bash"), linia("wyjscie", czas[0] + 7, kind="process_exit"))
    os.utime(p, (czas[0] + 7, czas[0] + 7))
    czas[0] += 86400                                      # dwa biegi skończyły się bez panelu, dobę temu
    cz = czujnik()
    cz.tik()
    assert [(w["stan"], w["wynik"]) for w in wyniki("kernel")] == [("gotowe", "Nowy plan"), ("przerwany", "")]
    cz.tik()
    assert len(wyniki("kernel")) == 2
    cz.zamknij()


def test_koniec_czeka_gdy_baza_odmawia(flota, monkeypatch):
    czujnik, czas, sesje, wyniki, hub = flota
    p = nowy(sesje / "2026_operator", "Plan", czas[0] - 20)
    cz = czujnik()
    cz.log = lambda _m: None
    cz.tik()
    czas[0] += 1
    dopisz(p, odpowiedz(czas[0], "stop", 0.05, "Wynik"))
    with monkeypatch.context() as m:
        m.setattr(cz.db, "dodaj_raport", lambda *a, **k: (_ for _ in ()).throw(OSError("baza zajęta")))
        cz.tik()
        cz.tik()
    assert not wyniki("operator")
    czas[0] += po.PONOW_S
    cz.tik()
    assert [w["wynik"] for w in wyniki("operator")] == ["Wynik"] and len(hub.konce()) == 1
    cz.zamknij()


@pytest.mark.posix_only
def test_program_zmiana_logu_i_pid_a_koniec_nie_idzie_do_rozmowy(flota, tmp_path):
    czujnik, czas, _, wyniki, hub = flota
    log = tmp_path / "zadanie.log"
    log.write_text("start\n\x1b[32m20%\x1b[0m\n")
    wpis = tmp_path / "operator" / "w-tle" / "1.json"

    def zglos(pid, plik):
        wpis.write_text(json.dumps(dict(pid=pid, log=str(plik), od=czas[0], opis="Budowa")))

    with subprocess.Popen(["cat"], stdin=subprocess.PIPE) as proces:
        zglos(proces.pid, log)
        cz = czujnik()
        cz.tik()
        (w,) = cz.stan("s:operator")["podagenci"]
        assert (w["teraz"], w["rodzaj"], w["podglad"]) == ("20%", "program", True) and not cz.stan("s:kernel")["podagenci"]
        nowy_log = tmp_path / "inny.log"
        nowy_log.write_text("40%\nUpdateHostKeys no\n")   # wyjście polecenia to nie opis pracy
        nowy_log.replace(log)
        czas[0] += 3
        assert cz.tik()[0]["podagenci"][0]["teraz"] == "40%"
        nowy_log.write_text("60%\n")
        wpis.write_text(json.dumps(dict(pid=proces.pid, log=str(nowy_log), od=w["od"], opis="Budowa")))
        czas[0] += 3
        assert cz.tik()[0]["podagenci"][0]["teraz"] == "60%"
        assert str(tmp_path) not in str(hub.ramki)
        assert po.podglad_programu(cz.zrodlo("s:operator", w["id"]), str)["tekst"].startswith("60%")
        assert cz.zrodlo("s:kernel", w["id"]) is None
        stary = cz.zrodlo("s:operator", w["id"])
        cel = tmp_path / "inny-plik.txt"
        cel.write_text("NIE POKAZUJ 91%\n")
        nowy_log.unlink()
        nowy_log.symlink_to(cel)
        assert not po.podglad_programu(stary, str)["tekst"]
        assert cz.zrodlo("s:operator", w["id"]) is None
        czas[0] += 3
        cz.tik()
        (widok,) = cz.stan("s:operator")["podagenci"]
        assert not widok["podglad"] and not widok.get("teraz") and "NIE POKAZUJ" not in str(hub.ramki)
        proces.terminate()
        proces.wait()
    with subprocess.Popen(["cat"], stdin=subprocess.PIPE) as nastepny:
        zglos(nastepny.pid, log)
        czas[0] += 3
        (nowy_wpis,) = cz.tik()[0]["podagenci"]
        assert nowy_wpis["id"] != w["id"] and nowy_wpis["teraz"] == "40%"
        assert nowy_wpis["rodzaj"] == "program"
        cz.zamknij()
    wpis.unlink()
    czas[0] += 3
    cz = czujnik()
    cz.tik()
    assert cz.stan("s:operator")["podagenci"] == [] and not wyniki("operator") and not wyniki("kernel")
    cz.zamknij()


def _proces_omp(tmp_path, transkrypt):
    program = tmp_path / "omp"
    program.write_text('#!/bin/sh\nexec 7>>"$1"\necho start\nread wiersz\nexit "$wiersz"\n')
    program.chmod(0o700)
    return subprocess.Popen([program, transkrypt], stdin=subprocess.PIPE, stdout=subprocess.PIPE)


@pytest.mark.skipif(not sys.platform.startswith("linux"), reason="drzewo procesów /proc")
def test_dwie_instancje_ten_sam_rozmowca_osobne_prace_i_podglady(flota, tmp_path):
    """Procesy są rodzeństwem pod pytest, a obie instancje mają ten sam klucz rozmówcy i identyfikator sesji."""
    from hq.plugin import ochrona, omp_sesje

    czujnik, czas, _, _, _ = flota
    a = czujnik()
    dom = tmp_path / "drugi"
    w = SimpleNamespace(klucz="operator", sesje=dom / "sesje", sesja="operator", skrzynka=dom / "operator")
    w.sesje.mkdir(parents=True)
    (w.skrzynka / "w-tle").mkdir(parents=True)
    b = po.Czujnik(Hub(), lambda: {"operator": w}, omp_sesje.plik_sesji, pomocnicy=omp_sesje.pomocnicy,
                   zegar=lambda: czas[0], poufny=ochrona.poufny_krok, log=pytest.fail)
    sesja = nowy(tmp_path, "Badanie", czas[0])
    dopisz(sesja, linia("narzedzie", czas[0], nazwa="edit"))
    log = dom / "budowa.log"
    log.write_text("40%\n")
    klucz = "s:operator"
    try:
        with _proces_omp(tmp_path, sesja) as agent, subprocess.Popen(["cat"], stdin=subprocess.PIPE) as program:
            assert agent.stdout.readline() == b"start\n"
            (tmp_path / "operator" / "w-tle" / "1.json").write_text(json.dumps(
                {"pid": agent.pid, "od": czas[0], "opis": "Badanie"}))
            (w.skrzynka / "w-tle" / "1.json").write_text(json.dumps(
                {"pid": program.pid, "od": czas[0], "opis": "Budowa", "log": str(log)}))
            a.tik()
            b.tik()
            (pa,) = a.stan(klucz)["podagenci"]
            (pb,) = b.stan(klucz)["podagenci"]
            assert (pa["nazwa"], pa["rodzaj"], pb["nazwa"], pb["rodzaj"]) == ("Badanie", "agent", "Budowa", "program")
            assert a.zrodlo(klucz, pa["id"]) == {"sesja": str(sesja)}
            assert a.zrodlo(klucz, pb["id"]) is None and b.zrodlo(klucz, pa["id"]) is None
            assert po.podglad_programu(b.zrodlo(klucz, pb["id"]), str)["tekst"] == "40%\n"
            a.zamknij()
            agent.communicate(b"0\n", timeout=3)
            log.write_text("100%\n")
            czas[0] += po.POMOCNICY_S
            b.tik()
            (nadal,) = b.stan(klucz)["podagenci"]
            assert (nadal["id"], nadal["rodzaj"], nadal["teraz"]) == (pb["id"], "program", "100%")
            assert po.podglad_programu(b.zrodlo(klucz, pb["id"]), str)["tekst"] == "100%\n"
    finally:
        a.zamknij()
        b.zamknij()


@pytest.mark.skipif(not sys.platform.startswith("linux"), reason="deskryptory /proc")
@pytest.mark.parametrize("przypadek", ["dziala", "restart", "padl"])
def test_transkrypt_osobnego_procesu_i_wynik_po_zamknieciu(flota, tmp_path, przypadek):
    czujnik, czas, _, wyniki, _ = flota
    p = nowy(tmp_path, "Sesja", czas[0] - 3)
    zlecenie = "# Cel\nPorównaj trzy silniki pamięci na tym samym teście."
    dopisz(p, json.dumps({"type": "message", "id": "u", "timestamp": iso(czas[0] - 2),
                          "message": {"role": "user", "content": [{"type": "text", "text": zlecenie}]}}) + "\n",
           linia("narzedzie", czas[0], nazwa="edit"))
    with _proces_omp(tmp_path, p) as proces:
        assert proces.stdout.readline() == b"start\n"
        wpis = tmp_path / "kernel" / "w-tle" / f"{proces.pid}.json"
        wpis.write_text(json.dumps({"pid": proces.pid, "opis": "Raport", "od": czas[0]}))
        cz = czujnik()
        cz.tik()
        (praca,) = cz.stan("s:kernel")["podagenci"]
        assert (praca["rodzaj"], praca["narzedzie"], praca["kroki"]) == ("agent", "edit", 1)
        assert praca["opis"] == "Porównaj trzy silniki pamięci na tym samym teście"
        assert cz.zrodlo("s:kernel", praca["id"]) == {"sesja": str(p)}
        if przypadek == "restart":
            cz.zamknij()
        if przypadek == "padl":
            proces.communicate(b"3\n", timeout=3)
        else:
            dopisz(p, odpowiedz(czas[0] + 1, "stop", 0.125, "Test zakończony"))
            proces.communicate(b"1\n", timeout=3)         # meldunek po agencie się nie udał, ale agent oddał wynik
    if przypadek == "restart":
        cz = czujnik()
    for _ in range(2):
        czas[0] += 3
        cz.tik()
    assert not wpis.exists() and not cz.stan("s:kernel")["podagenci"]
    (koniec,) = wyniki("kernel")
    if przypadek == "padl":
        assert (koniec["stan"], koniec["wynik"]) == ("blad" if zna_kody() else "przerwany", "")
    else:
        assert (koniec["stan"], koniec["wynik"], koniec["zuzycie"]["koszt"]) == ("gotowe", "Test zakończony", 0.125)
    assert not wyniki("operator")
    cz.zamknij()


def zna_kody() -> bool:
    """Czy jądro podaje kod wyjścia obcego procesu przez pidfd (Linux od 6.15)."""
    with subprocess.Popen(["sleep", "0.2"]) as p:
        u = po._Uchwyt(p.pid)
        p.wait()
        try:
            return u.kod() == 0
        finally:
            u.zamknij()


@pytest.mark.skipif(not sys.platform.startswith("linux"), reason="drzewo procesów /proc")
@pytest.mark.parametrize("kod", [0, 3])
def test_kolejka_z_pomocnikiem_to_jeden_subagent(flota, tmp_path, kod, monkeypatch):
    """27.12: dwa Neony w dwóch kolejkach stały na liście jako czterech pracujących."""
    czujnik, czas, _, wyniki, _ = flota
    (tmp_path / "bin").mkdir()
    agy = tmp_path / "bin" / "agy"
    agy.write_text('#!/bin/sh\necho poczatek\necho dzialam >&2\nread x\ncat dlugie.txt > odp.txt\nexit ' + str(kod) + "\n")
    agy.chmod(0o700)
    dluga = "Znalazłem dwa błędy w odczycie. " + "Szczegół. " * 12000 + "KONIEC"          # ok. 120 kB
    (tmp_path / "dlugie.txt").write_text(dluga)
    kolejka = f"bin/agy --model gemini-4-neon --effort high -p 'Sprawdź raport o pamięci w kodzie panelu.' > odp.txt; exit {kod}"
    with subprocess.Popen(["bash", "-c", kolejka], stdin=subprocess.PIPE, stderr=subprocess.PIPE, cwd=tmp_path) as proces:
        assert proces.stderr.readline() == b"dzialam\n"
        koniec = time.time() + 5
        dzieci = []
        while not dzieci and time.time() < koniec:
            dzieci = [p for p in po._drzewo(Path("/proc"), proces.pid) if po._agent_z_polecenia(po._polecenie(Path("/proc"), p))]
        (pid,) = dzieci
        rejestr = tmp_path / "operator" / "w-tle"
        (rejestr / f"{proces.pid}.json").write_text(json.dumps({"pid": proces.pid, "opis": "Kolejka przeglądu", "od": czas[0]}))
        (rejestr / f"{pid}.json").write_text(json.dumps({"pid": pid, "opis": "Neon", "od": czas[0] + 1, "pomocnik": {
            "nazwa": "Neon: raport", "model": "gemini-4-neon", "poziom": "high", "narzedzie": "agy"}}))
        cz = czujnik()
        cz.tik()
        (w,) = cz.stan("s:operator")["podagenci"]
        assert (w["nazwa"], w["rodzaj"], w["model"], w["teraz"]) == ("Kolejka przeglądu", "agent", "gemini-4-neon", "Neon: raport")
        zrodlo = cz.zrodlo("s:operator", w["id"])
        assert cz.zrodlo("s:kernel", w["id"]) is None
        podglad = po.podglad_programu(zrodlo, str)
        assert podglad["zlecenie"] == "Sprawdź raport o pamięci w kodzie panelu."
        assert podglad["odpowiedz"]["tekst"].strip() == "poczatek" and "poczatek" not in podglad["tekst"]
        proces.communicate(b"\n", timeout=5)
    prawdziwe = os.open

    def odmowa(nazwa, *a, **kw):
        if Path(nazwa) == tmp_path / "odp.txt":
            raise PermissionError()
        return prawdziwe(nazwa, *a, **kw)

    with monkeypatch.context() as m:
        m.setattr(os, "open", odmowa)
        for _ in range(2):
            czas[0] += 3
            cz.tik()
        assert not wyniki("operator")
    for _ in range(3):
        czas[0] += 3
        cz.tik()
    assert not wyniki("kernel")
    assert not cz.stan("s:operator")["podagenci"]
    (k,) = wyniki("operator")
    oczekiwany = ("gotowe" if kod == 0 else "blad") if zna_kody() else "koniec"
    assert (k["nazwa"], k["stan"], k["wynik"]) == ("Kolejka przeglądu", oczekiwany, dluga)    # cała, bez znaku cięcia
    assert k["skrot"].startswith("Znalazłem dwa błędy w odczycie.") and len(k["skrot"]) <= 300
    cz.zamknij()


@pytest.mark.posix_only
def test_pomocnik_bez_proc_pokazuje_wlasny_wynik_bez_otwierania_cudzego_logu(tmp_path):
    pytest.importorskip("psutil")
    program = tmp_path / "agy"
    program.write_text('#!/bin/sh\necho "pierwsza linia"\necho gotowy >&2\nread x\n')
    program.chmod(0o700)
    plik = tmp_path / "wynik.txt"
    with plik.open("wb") as wyjscie, subprocess.Popen(
            [program, "--model", "neon", "-p", "Porównaj oba raporty"], stdin=subprocess.PIPE,
            stdout=wyjscie, stderr=subprocess.PIPE) as proces:
        assert proces.stderr.readline() == b"gotowy\n"
        wpis = {"id": "p1", "pid": proces.pid, "pomocnik": True, "narzedzie": "agy", "od": time.time(),
                "opis": "Neon", "zegar": False, "log": "", "jednostka": "", "model": "neon", "poziom": "high"}
        praca = po.Praca(wpis, time.time())
        try:
            praca.krok(time.time(), None, lambda _: True)
            assert praca.zrodlo() is None
            praca.krok(time.time(), None, lambda _: False)
            podglad = po.podglad_programu(praca.zrodlo(), str)
            assert podglad["zlecenie"] == "Porównaj oba raporty"
            assert podglad["odpowiedz"]["tekst"].strip() == "pierwsza linia"
        finally:
            praca.zamknij()
            proces.communicate(b"\n", timeout=5)

@pytest.mark.posix_only
def test_bez_proc_widac_jedna_kolejke_i_brak_potwierdzenia(flota, tmp_path, monkeypatch):
    czujnik, czas, _, wyniki, hub = flota
    monkeypatch.delattr(os, "pidfd_open", raising=False)
    with subprocess.Popen(["sh", "-c", "echo $$; sh -c 'echo $$; read msg'; exit 3"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as proces:
        assert int(proces.stdout.readline()) == proces.pid
        dziecko = int(proces.stdout.readline())
        zgloszenia = tmp_path / "operator" / "w-tle"
        (zgloszenia / "1.json").write_text(json.dumps({"pid": proces.pid, "opis": "Przegląd", "od": czas[0]}))
        (zgloszenia / "2.json").write_text(json.dumps({"pid": dziecko, "od": czas[0], "pomocnik": {
            "nazwa": "Raport", "model": "model-b", "narzedzie": "agy"}}))
        cz = czujnik()
        cz.proc = None
        cz.tik()
        (w,) = cz.stan("s:operator")["podagenci"]
        assert (w["nazwa"], w["model"], w["teraz"]) == ("Przegląd", "model-b", "Raport")
        proces.communicate(b"done\n", timeout=5)
    czas[0] += 3
    cz.tik()
    assert [w["stan"] for w in wyniki("operator")] == ["koniec"]
    assert [w["stan"] for w in hub.konce()] == ["koniec"] and not wyniki("kernel")
    cz.zamknij()


@pytest.mark.skipif(not sys.platform.startswith("linux"), reason="drzewo procesów /proc")
def test_po_omp_kolejka_ma_odpowiedz_nowego_pomocnika(flota, tmp_path):
    czujnik, czas, _, wyniki, _ = flota
    sesja = nowy(tmp_path, "Sesja", czas[0] - 5)
    dopisz(sesja, linia("narzedzie", czas[0] - 4, nazwa="edit"), odpowiedz(czas[0] - 3, "stop", 0, "Stary wynik"))
    for nazwa, poczatek in [("omp", 'exec 7>>"Sesja.jsonl"'), ("agy", 'echo "New result"')]:
        program = tmp_path / nazwa
        program.write_text(f"#!/bin/sh\n{poczatek}\necho $$ >&2\nread x\n")
        program.chmod(0o700)
    log = tmp_path / "przebieg.log"
    log.write_text("08:14 drugi etap\n")
    with subprocess.Popen(["sh", "-c", "./omp; ./agy -p 'Inspect opening hours' > raport.txt; exit 0"],
                          stdin=subprocess.PIPE, stderr=subprocess.PIPE, cwd=tmp_path) as proces:
        zgloszenia = tmp_path / "operator" / "w-tle"
        (zgloszenia / "1.json").write_text(json.dumps({"pid": proces.pid, "opis": "Przegląd", "od": czas[0], "log": str(log)}))
        cz = czujnik()
        for narzedzie in ("omp", "agy"):
            pid = int(proces.stderr.readline())
            (zgloszenia / "2.json").write_text(json.dumps({"pid": pid, "od": czas[0], "pomocnik": {
                "nazwa": narzedzie, "model": narzedzie + "-model", "narzedzie": narzedzie}}))
            czas[0] += 3
            cz.tik()
            (w,) = cz.stan("s:operator")["podagenci"]
            z = cz.zrodlo("s:operator", w["id"])
            if narzedzie == "omp":
                assert z == {"sesja": str(sesja)}
            else:
                d = po.podglad_programu(z, str)
                assert d["odpowiedz"]["tekst"].strip() == "New result" and d["zlecenie"] == "Inspect opening hours"
                assert "drugi etap" in d["tekst"] and "Stary wynik" not in str(d)
            proces.stdin.write(b"dalej\n")
            proces.stdin.flush()
        proces.wait(timeout=5)
    for _ in range(3):
        czas[0] += 3
        cz.tik()
    assert [w["wynik"] for w in wyniki("operator")] == ["New result"] and not wyniki("kernel")
    cz.zamknij()


@pytest.mark.posix_only
def test_proces_sesji_padl_i_widac_to_od_razu(flota, tmp_path):
    czujnik, czas, sesje, wyniki, _ = flota
    t = czas[0]
    p = nowy(sesje / "2026_operator", "Budowa", t - 30)
    dopisz(p, linia("narzedzie", t - 2, nazwa="bash"))
    proc = tmp_path / "proc"
    (proc / "77" / "fd").mkdir(parents=True)
    (proc / "77" / "fd" / "9").symlink_to(p)
    cz = czujnik()
    cz.proc = proc
    cz.tik()
    assert cz.stan("s:operator")["podagenci"][0]["stan"] == "pracuje"
    dopisz(p, linia("narzedzie", t + 1, nazwa="read"))
    os.utime(p, (t + 1, t + 1))
    czas[0] += 5
    cz.tik()
    shutil.rmtree(proc / "77")
    czas[0] += 1
    cz.tik()
    (k,) = wyniki("operator")
    assert (k["nazwa"], k["stan"], k["koniec"]) == ("Budowa", "blad", pytest.approx(t + 1, abs=0.01))
    cz.zamknij()


def test_po_starcie_budzi_kazda_sesje_dwa_razy_i_blad_jednej_nie_psuje_drugiej(flota):
    czujnik, czas, _, _, _ = flota
    cz, obudzone = czujnik(), []

    def budz(w):
        obudzone.append(w.klucz)
        if w.klucz == "operator":
            raise PermissionError("skrzynka")

    cz.budz, cz.log = budz, lambda _m: None
    for s in (0, 19, 2, 40, 10, 600):
        czas[0] += s
        cz.tik()
    assert obudzone == ["operator", "kernel"] * 2
    cz.zamknij()


def test_sekrety_nie_wychodza_w_opisie_ani_wyniku(flota):
    czujnik, czas, sesje, wyniki, hub = flota
    klucz = "sk-ant-" + "a" * 40
    p = nowy(sesje / "2026_operator", "Klucze", czas[0] - 5)
    dopisz(p, json.dumps({"type": "session_init", "id": "i", "timestamp": iso(czas[0] - 5),
                          "task": f"# Cel\nSprawdź, czy klucz {klucz} jeszcze działa w panelu."}) + "\n")
    cz = czujnik()
    cz.tik()
    assert cz.stan("s:operator")["podagenci"][0]["opis"].startswith("Sprawdź, czy klucz")
    czas[0] += 1
    dopisz(p, odpowiedz(czas[0], "stop", 0.1, f"Działa: {klucz}"))
    cz.tik()
    assert wyniki("operator")[0]["wynik"].startswith("Działa:") and klucz not in str(hub.ramki) + str(wyniki("operator"))
    cz.zamknij()


@pytest.mark.parametrize("inotify", TRYBY)
def test_po_chwilowym_bledzie_odczytu_wynik_bez_dopisku(katalog, inotify, monkeypatch):
    t = time.time()
    p = nowy(katalog, "Plan", t - 20)
    dopisz(p, linia("narzedzie", t - 10, nazwa="read"))
    k = po.Katalog(katalog, inotify=inotify)
    k.tik(t)
    dopisz(p, odpowiedz(t, "stop", 0.1, "Koniec"), linia("wyjscie", t))

    def odmowa(*args, **kwargs):
        raise PermissionError()

    with monkeypatch.context() as m:
        m.setattr(po, "open", odmowa, raising=False)
        k.tik(t)
        assert k.lista()[0]["stan"] == "pracuje"
    k.tik(t + 1)
    (w,) = k.lista()
    assert (w["stan"], w["kroki"], w["zuzycie"]["koszt"], k._podagenci["Plan"].wynik) == ("gotowe", 1, 0.1, "Koniec")
    k.zamknij()


def test_koszt_i_postep_po_kolejnym_zleceniu(katalog):
    t = time.time()
    p = nowy(katalog, "Plan", t - 100)
    dopisz(p, linia("narzedzie", t - 20, nazwa="bash"), odpowiedz(t - 15, "stop", 1.0, "A"),
           linia("dopisek", t - 10), linia("narzedzie", t - 5, nazwa="read"),
           odpowiedz(t, "stop", 0.1, "B" * (po.OKNO_START * 2)), linia("wyjscie", t))
    k = po.Katalog(katalog, inotify=False, konce_od=t - 200)
    k.tik(t)
    (w,) = k.lista()
    assert (w["stan"], w["kroki"], w["zuzycie"]["koszt"]) == ("gotowe", 1, 0.1)
    assert w["od"] == pytest.approx(t - 10, abs=0.01)
    assert (w["razem"]["kroki"], w["razem"]["zuzycie"]["koszt"]) == (2, 1.1)
    assert [(x["wynik"][:1], x["od"]) for x in k.wez_konce(t)] == [("A", pytest.approx(t - 100, abs=0.01)),
                                                                 ("B", pytest.approx(t - 10, abs=0.01))]
    k.zamknij()


def test_nowa_robota_w_trakcie_postoj_i_powtarzanie(katalog):
    """24.12: podagent, który nie kończy między zleceniami, stał ze zdaniem i czasem sprzed 8 godzin."""
    t = time.time()

    def od_rodzica(kiedy, tekst):
        return json.dumps({"type": "custom_message", "customType": "irc", "content": f"Incoming IRC message from agent `Main`:\n"
                           f"{tekst}\n\nIf response expected, reply", "id": "x", "timestamp": iso(kiedy)}, ensure_ascii=False) + "\n"

    p = nowy(katalog, "Silniki", t - 9000)
    dopisz(p, json.dumps({"type": "session_init", "id": "i", "timestamp": iso(t - 9000), "resolvedModel": "a/model-b:high",
                          "task": "# Zadanie\nZmierz trzy silniki pamięci na tym samym teście. Potem reszta."}) + "\n",
           linia("narzedzie", t - 8000, nazwa="bash"), od_rodzica(t - 7000, "Dzięki, dobra robota."))
    k = po.Katalog(katalog, inotify=False, proc=None)
    k.tik(t)
    (w,) = k.lista()
    assert (w["opis"], w["model"], w["poziom"]) == ("Zmierz trzy silniki pamięci na tym samym teście", "a/model-b", "high")
    assert w["od"] == pytest.approx(t - 9000, abs=0.01) and "razem" not in w
    dopisz(p, od_rodzica(t - 6000, "Zrób eliminacje na mniejszym modelu, wszystkie programy po trzy próby. "
                                   + "Szczegóły zadania i miary są niżej. " * 9),
           *[linia("narzedzie", t - 5000 + i, nazwa="bash") for i in range(po.POWTORZEN - 1)])
    k.tik(t + 1)
    (w,) = k.lista()
    assert w["opis"] == "Zrób eliminacje na mniejszym modelu, wszystkie programy po trzy próby"
    assert w["od"] == pytest.approx(t - 6000, abs=0.01) and w["razem"]["od"] == pytest.approx(t - 9000, abs=0.01)
    assert (w["kroki"], w["razem"]["kroki"], "powtarza" in w) == (po.POWTORZEN - 1, po.POWTORZEN, False)
    dopisz(p, linia("narzedzie", t - 4000, nazwa="bash"), linia("narzedzie", t - 10, nazwa="wait"))
    k.tik(t + 2)
    (w,) = k.lista()
    assert w["powtarza"] is True and w["krok_at"] == pytest.approx(t - 4000, abs=0.01)      # czekanie to nie krok
    k.zamknij()


@pytest.mark.parametrize("inotify", TRYBY)
@pytest.mark.parametrize("ten_sam_ino,dluzszy", [(False, False), (True, False), (True, True)])
def test_podmiana_transkryptu_bez_starego_wyniku_i_modelu(katalog, inotify, ten_sam_ino, dluzszy):
    t = time.time()
    p = nowy(katalog, "Plan", t - 20)
    dopisz(p, odpowiedz(t - 2, "stop", 0.05, "Poprzedni wynik"))
    k = po.Katalog(katalog, inotify=inotify)
    k.tik(t)
    if ten_sam_ino:                                      # plik zapisany od nowa pod tym samym numerem i-węzła
        with p.open("r+") as f:
            f.truncate(0)
        nowy(katalog, "Plan", t)
    else:
        nowy(katalog, "Nowy", t).replace(p)
    if dluzszy:
        dopisz(p, linia("narzedzie", t + 0.1, nazwa="read", dlugosc=8192))
    k.tik(t + 1)
    (w,) = k.lista()
    assert w["stan"] == "pracuje" and w["od"] == pytest.approx(t, abs=0.01)
    assert "model" not in w and "zuzycie" not in w and not k._podagenci["Plan"].wynik
    k.zamknij()


@pytest.mark.parametrize("inotify", TRYBY)
def test_pierwszy_wpis_w_kilku_czesciach(katalog, inotify):
    t = time.time()
    calosc = json.dumps({"type": "session", "version": 3, "id": "01a2", "timestamp": iso(t - 5), "cwd": "/tmp"},
                        separators=(",", ":")) + "\n" + linia("narzedzie", t - 4, nazwa="read")
    p = katalog / "Poczatek.jsonl"
    p.write_text(calosc[:20])
    k = po.Katalog(katalog, inotify=inotify, proc=None)
    k.tik(t)
    for a, b in ((20, 60), (60, len(calosc) - 5), (len(calosc) - 5, len(calosc))):
        dopisz(p, calosc[a:b])
        k.tik(t)
    (w,) = k.lista()
    assert (w["od"], w["narzedzie"], w["kroki"]) == (pytest.approx(t - 5, abs=0.01), "read", 1)
    k.zamknij()


def test_dlugie_dane_modelu_po_odpowiedzi_to_dalej_koniec(katalog):
    """317: model dopisał po odpowiedzi kilka kB zaszyfrowanych myśli i praca stała jako zatrzymana, bez tokenów."""
    t = time.time()
    p = nowy(katalog, "Astra", t - 20)
    wpis = json.loads(odpowiedz(t, "stop", 0.2, "Gotowe, trzy błędy."))
    wpis["message"]["usage"].update(input=100, cacheRead=900, output=7)
    wpis["message"]["providerPayload"] = "Z" * 30_000
    dopisz(p, json.dumps(wpis) + "\n", linia("wyjscie", t))
    k = po.Katalog(katalog, inotify=False, konce_od=t - 100)
    k.tik(t)
    (w,) = k.lista()
    assert (w["stan"], w["zuzycie"]) == ("gotowe", {"wejscie": 100, "wyjscie": 7, "pamiec": 900, "koszt": 0.2})
    assert [x["wynik"] for x in k.wez_konce(t)] == ["Gotowe, trzy błędy."]
