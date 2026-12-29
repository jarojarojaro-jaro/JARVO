"""hq/plugin/podagenci_omp.py: stan podagentów sesji omp z ogona transkryptu, katalog (inotify i stat), czujnik."""
from __future__ import annotations

import json
import os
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
                          "od": pytest.approx(teraz - 30, abs=0.01), "koniec": None, "kroki": 1}]
    assert k.tik(teraz) is False                                   # bez zmian: nic
    dopisz(p, linia("wynik", teraz - 4))
    assert k.tik(teraz) is True and k.lista()[0]["faza"] == "model"
    dopisz(p, linia("wynik", teraz - 3))                            # dalej myśli: widok ten sam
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
        ("RustCzesc1", "pracuje", None, None, "bash"), ("Neon: przegląd", "pracuje", "gemini-4-neon", "high", "agy")]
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
    assert (w["model"], w["kroki"], w["koszt"]) == ("model-a", 2, 0.125)
    (w,) = cz.stan("s:kernel")["podagenci"]
    assert w["narzedzie"] == "bash" and "koszt" not in w
    dopisz(p, odpowiedz(t, "stop", 0.25, "Raport gotowy"))
    cz.tik()
    cz.zamknij()
    cz = czujnik()
    cz.tik()
    assert len([r for r in hub.ramki if r[0] == "watek.wpis"]) == 1
    (koniec,) = wyniki("operator")
    assert (koniec["stan"], koniec["wynik"], koniec["koszt"]) == ("gotowe", "Raport gotowy", 0.375)
    assert not wyniki("kernel") and "nie do pokazania" not in str(hub.ramki)
    czas[0] += po.PO_KONCU_S + 1
    cz.tik()
    assert not cz.stan("s:operator")["podagenci"]
    cz.zamknij()


def test_koniec_gdy_panel_wylaczony_i_szybkie_wznowienie(flota):
    czujnik, czas, sesje, wyniki, _ = flota
    t = czas[0]
    p = nowy(sesje / "2026_kernel", "Plan", t - 20)
    cz = czujnik()
    cz.tik()
    dopisz(p, linia("wyjscie", t, kind="signal"))
    cz.tik()
    czas[0] += 1
    dopisz(p, linia("dopisek", czas[0]))
    cz.tik()
    czas[0] += 4
    cz.tik()
    assert not wyniki("kernel")
    cz.zamknij()
    dopisz(p, odpowiedz(czas[0], "stop", 0.05, "Nowy plan"))
    czas[0] += po.PO_KONCU_S + 20
    cz = czujnik()
    cz.tik()
    (wynik,) = wyniki("kernel")
    assert wynik["wynik"] == "Nowy plan" and wynik["stan"] == "gotowe"
    cz.zamknij()


@pytest.mark.posix_only
def test_program_zmiana_logu_pid_i_restart_bez_kodu(flota, tmp_path):
    import subprocess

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
        assert (w["teraz"], w["rodzaj"]) == ("20%", "program") and not cz.stan("s:kernel")["podagenci"]
        nowy_log = tmp_path / "inny.log"
        nowy_log.write_text("40%\n")
        nowy_log.replace(log)
        czas[0] += 3
        assert cz.tik()[0]["podagenci"][0]["teraz"] == "40%"
        nowy_log.write_text("60%\n")
        wpis.write_text(json.dumps(dict(pid=proces.pid, log=str(nowy_log), od=w["od"], opis="Budowa")))
        czas[0] += 3
        assert cz.tik()[0]["podagenci"][0]["teraz"] == "60%"
        assert not wyniki("operator") and str(tmp_path) not in str(hub.ramki)
        proces.terminate()
        proces.wait()
        zglos(os.getpid(), log)
        czas[0] += 3
        (nowy_wpis,) = cz.tik()[0]["podagenci"]
        assert nowy_wpis["id"] != w["id"] and nowy_wpis["teraz"] == "40%"
        assert wyniki("operator")[0]["stan"] == "przerwany"
        cz.zamknij()
    wpis.unlink()
    czas[0] += 3
    for _ in range(2):
        cz = czujnik()
        cz.tik()
        assert cz.stan("s:operator")["podagenci"] == []
        cz.zamknij()
    assert [w["stan"] for w in wyniki("operator")] == ["przerwany", "przerwany"]
    assert not wyniki("kernel")


@pytest.mark.skipif(not sys.platform.startswith("linux"), reason="deskryptory /proc")
@pytest.mark.parametrize("restart", [False, True])
def test_transkrypt_osobnego_procesu_i_wynik_po_zamknieciu(flota, tmp_path, restart):
    import subprocess

    czujnik, czas, _, wyniki, _ = flota
    p = nowy(tmp_path, "Sesja", czas[0] - 3)
    dopisz(p, linia("narzedzie", czas[0], nazwa="edit"))
    program = tmp_path / "omp"
    program.write_text('#!/bin/sh\nexec 7>>"$1"\necho start\nread wiersz\n')
    program.chmod(0o700)
    with subprocess.Popen([program, p], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proces:
        assert proces.stdout.readline() == b"start\n"
        wpis = tmp_path / "kernel" / "w-tle" / f"{proces.pid}.json"
        wpis.write_text(json.dumps({"pid": proces.pid, "opis": "Raport", "od": czas[0]}))
        cz = czujnik()
        cz.tik()
        (praca,) = cz.stan("s:kernel")["podagenci"]
        assert (praca["rodzaj"], praca["narzedzie"], praca["kroki"]) == ("agent", "edit", 1)
        if restart:
            cz.zamknij()
            cz = czujnik()
        dopisz(p, odpowiedz(czas[0] + 1, "stop", 0.125, "Test zakończony"))
        proces.communicate(b"\n", timeout=3)
    czas[0] += 3
    cz.tik()
    assert not wpis.exists() and not cz.stan("s:kernel")["podagenci"]
    (koniec,) = wyniki("kernel")
    assert (koniec["stan"], koniec["wynik"], koniec["koszt"]) == ("gotowe", "Test zakończony", 0.125)
    assert not wyniki("operator")
    cz.zamknij()


@pytest.mark.parametrize("inotify", TRYBY)
def test_po_chwilowym_bledzie_odczytu_wynik_bez_dopisku(katalog, inotify, monkeypatch):
    t = time.time()
    p = nowy(katalog, "Plan", t - 20)
    dopisz(p, linia("narzedzie", t - 10, nazwa="read"))
    k = po.Katalog(katalog, inotify=inotify)
    k.tik(t)
    dopisz(p, odpowiedz(t, "stop", 0.1, "Koniec"), linia("wyjscie", t))

    def odmowa(*args):
        raise PermissionError()

    with monkeypatch.context() as m:
        m.setattr(po, "open", odmowa, raising=False)
        k.tik(t)
        assert k.lista()[0]["stan"] == "pracuje"
    k.tik(t + 1)
    (w,) = k.lista()
    assert (w["stan"], w["kroki"], w["koszt"], w["wynik"]) == ("gotowe", 1, 0.1, "Koniec")
    k.zamknij()


def test_koszt_i_postep_po_kolejnym_zleceniu(katalog):
    t = time.time()
    p = nowy(katalog, "Plan", t - 100)
    dopisz(p, linia("narzedzie", t - 20, nazwa="bash"), odpowiedz(t - 15, "stop", 1.0, "A"),
           linia("dopisek", t - 10), linia("narzedzie", t - 5, nazwa="read"),
           odpowiedz(t, "stop", 0.1, "B" * (po.OKNO_START * 2)), linia("wyjscie", t))
    k = po.Katalog(katalog, inotify=False)
    k.tik(t)
    (w,) = k.lista()
    assert (w["stan"], w["kroki"], w["koszt"], w["wynik"][:1]) == ("gotowe", 1, 0.1, "B")
    assert w["od"] == pytest.approx(t - 10, abs=0.01)
    k.zamknij()


@pytest.mark.parametrize("inotify", TRYBY)
def test_podmiana_transkryptu_bez_starego_wyniku_i_modelu(katalog, inotify):
    t = time.time()
    p = nowy(katalog, "Plan", t - 20)
    dopisz(p, odpowiedz(t - 2, "stop", 0.05, "Poprzedni wynik"))
    k = po.Katalog(katalog, inotify=inotify)
    k.tik(t)
    nowy(katalog, "Nowy", t).replace(p)
    k.tik(t + 1)
    (w,) = k.lista()
    assert w["stan"] == "pracuje" and w["od"] == pytest.approx(t, abs=0.01)
    assert "model" not in w and "koszt" not in w and "wynik" not in w
    k.zamknij()
