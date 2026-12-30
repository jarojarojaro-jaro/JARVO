"""Podagenci i prace sesji omp od końca do końca (silnik, trasy, sklep rozmów): podgląd z listy, krok z podglądu,
koniec w rozmowie, sesja na zapas, meldunek programu. Świat z tests/test_centrum_silnik.py."""
from __future__ import annotations

import datetime
import json
import subprocess
import sys
import time

import pytest

import test_centrum_silnik as T

from conftest import load_script

M, P, czekaj = T.M, T.P, T.czekaj


@pytest.fixture
def c(tmp_path, monkeypatch):
    monkeypatch.setattr(M, "podagenci_omp", load_script("hq/plugin/podagenci_omp.py", "jarvo_test_pwc_podagenci"),
                        raising=False)
    swiat = T.Centrum(tmp_path, monkeypatch)
    yield swiat
    swiat.zamknij()


def iso(t):
    return datetime.datetime.fromtimestamp(t, datetime.timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")


def dopisz(p, *wpisy):
    with p.open("a", encoding="utf-8") as f:
        for w in wpisy:
            f.write(json.dumps(w, ensure_ascii=False, separators=(",", ":")) + "\n")


def wiadomosc(i, rodzic, t, rola, tresc, **pola):
    return {"type": "message", "id": i, "parentId": rodzic, "timestamp": iso(t), "message": {"role": rola, "content": tresc, **pola}}


def podagent(c, klucz, sesja, t):
    """Plik sesji rozmówcy i transkrypt podagenta z jednym krokiem."""
    katalog = c.home.parent / klucz / "sesje"
    plik = katalog / f"2026_{sesja}.jsonl"
    if not plik.exists():
        dopisz(plik, {"type": "session", "version": 3, "id": sesja, "timestamp": iso(t), "cwd": "/tmp"})
    p = plik.with_suffix("") / "Badanie.jsonl"
    p.parent.mkdir(exist_ok=True)
    dopisz(p, {"type": "session", "version": 3, "id": "pa", "timestamp": iso(t), "cwd": "/tmp"},
           {"type": "session_init", "id": "i0", "parentId": None, "timestamp": iso(t), "resolvedModel": "a/model-b:high",
            "task": "# Cel\nZmierz trzy silniki pamięci na tym samym teście."},
           wiadomosc("z1", "i0", t, "user", [{"type": "text", "text": "# Cel\nZmierz trzy silniki pamięci."}]),
           wiadomosc("a1", "z1", t + 1, "assistant", [{"type": "text", "text": "Zaczynam."}, {
               "type": "toolCall", "id": "c1", "name": "bash", "intent": "Mierzę", "arguments": {"command": "pomiar 1"}}],
               stopReason="toolUse"),
           {"type": "custom", "customType": "tool_execution_start", "data": {"toolCallId": "c1", "toolName": "bash", "intent": "Mierzę",
                                                                             "startedAt": int(t * 1000) + 1000, "args": {"command": "pomiar 1"}},
            "id": "n1", "parentId": "a1", "timestamp": iso(t + 1)},
           wiadomosc("r1", "n1", t + 3, "toolResult", [{"type": "text", "text": "PASSWORD=Tajne123haslo\nwynik 7"}],
                     toolCallId="c1", toolName="bash", isError=False))
    return p


def test_podglad_i_krok_podagenta_tylko_ze_swojej_rozmowy(c):
    t = time.time()
    p = podagent(c, "op", T.SESJA_OP, t - 5)
    (w,) = czekaj(lambda: c.rozmowcy()["s:op"].get("podagenci"), opis="podagent na liście")
    assert (w["nazwa"], w["opis"], w["model"], w["poziom"], w["kroki"]) == (
        "Badanie", "Zmierz trzy silniki pamięci na tym samym teście", "a/model-b", "high", 1)
    assert not c.rozmowcy()["s:gpu"].get("podagenci")
    r = c.k.get(f"{P}/rozmowy/{c.wid('s:op')}/praca/p.Badanie")
    assert r.status_code == 200, r.text
    d = r.json()
    (krok,) = [k for x in d["pozycje"] if x["rodzaj"] == "kroki" for k in x["kroki"] if k.get("narzedzie") == "bash"]
    assert d["rodzaj"] == "sesja" and krok["ref"].startswith("p:p.Badanie~o:") and "Tajne123" not in r.text
    assert krok["ts"] == pytest.approx(t - 4, abs=0.01)                 # czas kroku, a nie całej tury
    k = c.k.get(f"{P}/rozmowy/{c.wid('s:op')}/krok", params={"ref": krok["ref"]}).json()["krok"]
    assert (k["narzedzie"], k["wynik"], k["czas_ms"]) == ("bash", "PASSWORD=[ukryte]\nwynik 7", 2000)
    # cudza rozmowa, praca spoza listy, adres spoza podglądu
    assert c.k.get(f"{P}/rozmowy/{c.wid('s:gpu')}/praca/p.Badanie").status_code == 404
    assert c.k.get(f"{P}/rozmowy/{c.wid('s:gpu')}/krok", params={"ref": krok["ref"]}).status_code == 404
    assert c.k.get(f"{P}/rozmowy/{c.wid('s:op')}/praca/p.Inny").status_code == 404
    assert c.k.get(f"{P}/rozmowy/{c.wid('s:op')}/krok", params={"ref": "p:p.Badanie~h:jarvo:rozmowa:c1"}).status_code == 404
    dopisz(p, wiadomosc("a3", "r1", t - 1, "assistant", [{"type": "toolCall", "id": "c2", "name": "read",
                                                              "arguments": {"path": "wynik.txt"}}], stopReason="toolUse"),
           wiadomosc("r2", "a3", t, "toolResult", [{"type": "text", "text": "Read 7"}], toolCallId="c2",
                     toolName="read", isError=False))
    d = c.k.get(f"{P}/rozmowy/{c.wid('s:op')}/praca/p.Badanie").json()
    (grupa,) = [x for x in d["pozycje"] if x["rodzaj"] == "kroki"]
    assert [k["ts"] for k in grupa["kroki"]] == pytest.approx([t - 4, t - 1], abs=0.01)
    # odpowiedź ponad 90 kB: w całości w podglądzie i we wpisie o końcu, raz
    dluga = "Trzeci silnik jest najlepszy. " + "Szczegół pomiaru. " * 6000 + "OSTATNIE SŁOWO"
    dopisz(p, wiadomosc("a2", "r2", time.time(), "assistant", [{"type": "text", "text": dluga}], stopReason="stop"))
    (koniec,) = czekaj(lambda: [x for x in c.os("s:op") if (x.get("wpis") or {}).get("dane", {}).get("typ") == "koniec_pracy"],
                       opis="koniec na osi")
    assert (koniec["rodzaj"], koniec["wpis"]["dane"]["wynik"]) == ("system", dluga)
    d = c.k.get(f"{P}/rozmowy/{c.wid('s:op')}/praca/p.Badanie").json()
    assert d["pozycje"][-1]["tekst"] == dluga
    (z,) = c.ramki("rozmowca.koniec")
    assert (z["klucz"], z["nazwa"], z["stan"]) == ("s:op", "Badanie", "gotowe") and len(z["skrot"]) <= 300
    assert z["skrot"].startswith("Trzeci silnik jest najlepszy.")
    assert not [x for x in c.os("s:gpu") if (x.get("wpis") or {}).get("dane", {}).get("typ") == "koniec_pracy"]


def test_podglad_pomocnika_zlecenie_log_i_odpowiedz(c, tmp_path):
    log = tmp_path / "budowa.log"
    log.write_text("krok 1 z 3\n\x1b[32mkrok 2 z 3\x1b[0m\nTOKEN=" + "ghp_" + "Q" * 36 + "\n")
    praca = c.home.parent / "op" / "skrzynka" / "w-tle"
    praca.mkdir(parents=True, exist_ok=True)
    # Czujnik rozpoznaje agentów w całym drzewie pracy. PID pytest obejmował też obce procesy omp.
    with subprocess.Popen([sys.executable, "-I", "-c", "import sys; sys.stdin.read()"], stdin=subprocess.PIPE) as proces:
        wpis = praca / f"{proces.pid}.json"
        wpis.write_text(json.dumps({"pid": proces.pid, "opis": "Budowa paczki", "od": time.time(), "log": str(log)}))
        (w,) = czekaj(lambda: c.rozmowcy()["s:op"].get("podagenci"), opis="praca na liście")
        assert (w["nazwa"], w["rodzaj"], w["podglad"]) == ("Budowa paczki", "program", True)
        assert not c.rozmowcy()["s:gpu"].get("podagenci")
        assert c.k.get(f"{P}/rozmowy/{c.wid('s:gpu')}/praca/{w['id']}").status_code == 404
        adres = f"{P}/rozmowy/{c.wid('s:op')}/praca/{w['id']}"
        r = c.k.get(adres)
        assert r.status_code == 200 and "ghp_" not in r.text and str(tmp_path) not in json.dumps(c.rozmowcy())
        assert r.json()["rodzaj"] == "log" and r.json()["tekst"].startswith("krok 1 z 3\nkrok 2 z 3\nTOKEN=")
        wpis.unlink()
        czekaj(lambda: not c.rozmowcy()["s:op"].get("podagenci"), opis="wyrejestrowana praca znika")
        assert c.k.get(adres).status_code == 404
    assert not [x for x in c.os("s:op") if (x.get("wpis") or {}).get("dane", {}).get("typ") == "koniec_pracy"]


def test_obudz_sesje_z_rozmowy(c, monkeypatch):
    obudzone = []
    monkeypatch.setattr(M.omp_sesje, "przygotuj", lambda w: obudzone.append(w.klucz))
    assert c.k.post(f"{P}/rozmowy/{c.wid('s:op')}/obudz", json={}).json() == {"sesja": True}
    assert c.k.post(f"{P}/rozmowy/{c.wid('f:jarvo')}/obudz", json={}).json() == {"sesja": False}
    assert c.k.post(f"{P}/rozmowy/nie-ma/obudz", json={}).status_code == 404
    assert obudzone == ["op"]


def test_meldunek_programu_nie_wchodzi_do_tury_agenta_hermesa(c):
    tak = {"zrodlo": "wlasciciel", "rola": "rozmowa", "agent": "jarvo", "payload": {"prosba": "popraw nagłówek"}}
    automat = {**tak, "payload": {"prosba": "[Strażnik CPU serwera, nie właściciel] render trzyma 9 rdzeni."}}
    wchodzi = c.sil.rejestr._wchodzi_do_tury
    assert wchodzi(tak) and not wchodzi(automat) and wchodzi({**automat, "agent": "s:op"})
    assert not wchodzi({**tak, "payload": {"prosba": "[CPU guard, not owner] Render uses 9 cores."}})
    assert not wchodzi({**tak, "zrodlo": "zlecenie"})
