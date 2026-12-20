"""Silniki tury (etap 1): tłumacz strumienia Grok Build, proces jednej tury z atrapą CLI, paczka przejęcia, blok
powrotny dla omp, oś scalona z obce.jsonl i tury omp → grok → omp w skrzynce."""
from __future__ import annotations

import asyncio
import json
import os
import signal
import sys
import time
import types
from pathlib import Path

import pytest

import atrapa_omp

pytestmark = pytest.mark.skipif(os.name == "nt", reason="sesje omp z blokadą: Linux i macOS")
fcntl = pytest.importorskip("fcntl")

from jarvo import paczka, sesje_omp as so  # noqa: E402
from jarvo.silniki import agy, grok, wybierz  # noqa: E402

om, czytnik = so.rdzen, so.czytnik
SID = "01a260aa-dff3-78e2-8412-7e6e38b31f44"
SID_ATRAPY = "01a260aa-0000-7000-8000-000000000001"
HEREDOC = "cat <<'KON'\nlinia pierwsza\nlinia druga\nKON"
ODDAJ = "jarvo oddaj <<'EOF'\nWynik: wtorek.\nEOF"

# atrapa CLI groka: zdarzenia stream-json jak w próbie 10.12; plik `tryb` = spi: krok bez końca, SIGINT → kod 130
ATRAPA = r'''
import json, os, signal, sys, time
a = sys.argv[1:]
k = os.path.dirname(os.path.abspath(__file__))
plik = a[a.index("--prompt-file") + 1]
with open(os.path.join(k, "argv.jsonl"), "a", encoding="utf-8") as f:
    f.write(json.dumps({"argv": a, "prompt": open(plik, encoding="utf-8").read(), "dom": os.environ.get("GROK_HOME"),
                        "prawa": oct(os.stat(plik).st_mode & 0o777)}) + "\n")
sid = a[a.index("-r") + 1] if "-r" in a else "01a260aa-0000-7000-8000-000000000001"
tryb = open(os.path.join(k, "tryb")).read().strip() if os.path.exists(os.path.join(k, "tryb")) else "ok"


def e(**z):
    print(json.dumps(z), flush=True)


def krok(pod, cmd, **wynik):
    e(type="tool_call", subtype=pod, call_id="c-0", session_id=sid,
      tool_call={"shellToolCall": {"args": {"command": cmd, "description": "krok atrapy"}, **wynik}})


e(type="system", subtype="init", session_id=sid, model="grok-4.7")
if tryb == "spi":
    signal.signal(signal.SIGINT, lambda *_: os._exit(130))
    krok("started", "sleep 100")
    with open(os.path.join(k, "spi"), "w") as f:
        f.write(str(os.getpid()))
    time.sleep(60)
    sys.exit(0)
cmd = "jarvo oddaj <<'EOF'\nWynik: wtorek.\nEOF"
krok("started", cmd)
krok("completed", cmd, result={"success": {"command": cmd, "stdout": "oddane\n"}})
for t in ("Got", "owe.", "Gotowe."):
    e(type="assistant", message={"role": "assistant", "content": [{"type": "text", "text": t}]}, session_id=sid)
e(type="result", subtype="success", is_error=False, result="Gotowe.", session_id=sid,
  usage={"inputTokens": 10, "outputTokens": 2})
'''


def tekst(t):
    return {"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": t}]}}


def mysl(t=None):
    return {"type": "thinking", "subtype": "delta", "text": t} if t else {"type": "thinking", "subtype": "completed"}


def start(i, cmd, opis="", klucz="shellToolCall", arg="command"):
    return {"type": "tool_call", "subtype": "started", "call_id": i,
            "tool_call": {klucz: {"args": {arg: cmd, "description": opis}}}}


def koniec(i, cmd, klucz="shellToolCall", **wynik):
    return {"type": "tool_call", "subtype": "completed", "call_id": i,
            "tool_call": {klucz: {"args": {"command": cmd}, "result": wynik}}}


def wynik_tury(sklejka):
    return {"type": "result", "subtype": "success", "is_error": False, "result": sklejka,
            "usage": {"inputTokens": 13973, "outputTokens": 860}}


PROBA = [
    {"type": "system", "subtype": "init", "session_id": SID, "model": "grok-4.7"},
    {"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": "Wykonaj trzy polecenia"}]}},
    mysl("Trzy polecenia zostaną"), mysl(" wykonane."), mysl(),
    tekst("Wy"), tekst("kon"), tekst("uję pierwsze polecenie."), tekst("Wykonuję pierwsze polecenie."),
    start("c-0", "false", "Run the false command alone"),
    koniec("c-0", "false", failure={"command": "false", "exitCode": 1}),
    start("c-1", HEREDOC, "Run the heredoc cat command exactly"),
    koniec("c-1", HEREDOC, success={"command": HEREDOC, "stdout": "linia pierwsza\nlinia druga\n"}),
    start("c-2", "/x/SKILL.md", klucz="readToolCall", arg="path"),
    koniec("c-2", "", klucz="readToolCall", success={"content": "treść pliku"}),
    mysl("Odpowiem jednym słowem."), mysl(),
    tekst("z"), tekst("rob"), tekst("ione"), tekst("zrobione"),
    wynik_tury("Wykonuję pierwsze polecenie.zrobione"),
]


def test_tlumacz_proby():
    tl = grok.Tlumacz()
    z = [x for e in PROBA for x in tl.zdarzenie(e)]
    assert (tl.sesja, tl.model, tl.usage["inputTokens"]) == (SID, "grok-4.7", 13973)
    zmiany = [x["assistantMessageEvent"] for x in z if x["type"] == "message_update"]
    # cały tekst bloku po deltach nie idzie drugi raz
    assert "".join(a["delta"] for a in zmiany if a["type"] == "text_delta") == "Wykonuję pierwsze polecenie.zrobione"
    assert [a["type"] for a in zmiany].count("thinking_end") == 2
    starty = [x for x in z if x["type"] == "tool_execution_start"]
    assert [s["toolName"] for s in starty] == ["bash", "bash", "read"]
    assert starty[0]["intent"] == "Run the false command alone" and starty[0]["toolCallId"] == "c-0"
    assert starty[1]["args"] == {"command": HEREDOC}          # heredoc dosłownie
    assert starty[2]["args"]["path"] == "/x/SKILL.md"
    konce = [x for x in z if x["type"] == "tool_execution_end"]
    assert konce[0]["isError"] is True and "kod wyjścia 1" in konce[0]["result"]
    assert konce[1]["isError"] is False and konce[1]["result"] == "linia pierwsza\nlinia druga\n"
    assert konce[2]["result"] == "treść pliku"
    wiadomosci = [x["message"]["content"] for x in z if x["type"] == "message_end"]
    assert wiadomosci[0][0] == {"type": "text", "text": "Wykonuję pierwsze polecenie."}
    assert wiadomosci[0][1]["type"] == "toolCall" and wiadomosci[0][1]["name"] == "bash"
    assert wiadomosci[-1] == [{"type": "text", "text": "zrobione"}]   # odpowiedź: tekst po ostatnim narzędziu
    assert z[-1] == {"type": "prompt_result", "status": "completed", "sessionSettled": True}


def test_tlumacz_blad_wyniku():
    tl = grok.Tlumacz()
    (z,) = tl.zdarzenie({"type": "result", "subtype": "error", "is_error": True})
    assert z["status"] == "error" and "error" in z["error"]["message"]


@pytest.fixture
def w(tmp_path, monkeypatch):
    at = tmp_path / "atrapa-grok"
    at.mkdir()
    skrypt, prog = at / "grok.py", at / "grok"
    skrypt.write_text(ATRAPA, encoding="utf-8")
    prog.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{skrypt}" "$@"\n', encoding="utf-8")
    prog.chmod(0o755)
    monkeypatch.delenv("JARVO_GROK", raising=False)
    k = tmp_path / "atrapa-omp"
    monkeypatch.setenv("ATRAPA_OMP", str(k))
    monkeypatch.setenv("JARVO_OMP", str(atrapa_omp.zrob(k)))
    monkeypatch.setattr(so, "BEZCZYNNA_S", 0.0)
    # jak w test_sesje_omp: straż widzi tylko procesy omp z katalogu tymczasowego testu, nigdy omp właściciela
    prawdziwe, moj = so.straz_omp.procesy, os.path.realpath(tmp_path) + os.sep
    monkeypatch.setattr(so.straz_omp, "procesy",
                        lambda: [p for p in prawdziwe() if (p.get("katalog") or "").startswith(moj)])
    om._dzierzawy.clear()
    czytnik.zapomnij()
    wpis = om.wpis_z("gpu", {"nazwa": "Kernel", "skrzynka": str(tmp_path / "k" / "skrzynka"), "panel": {
        "zaplecze": "omp", "sesje": str(tmp_path / "k" / "sesje"), "sesja": "01a13b13-14db", "cwd": str(tmp_path),
        "silniki": {"grok": {"program": str(prog), "dom": str(tmp_path / "dom-grok")}}}}, tmp_path)
    (tmp_path / "k" / "sesje").mkdir(parents=True)
    wpis.katalogi()
    wpis.atrapa, wpis.atrapa_omp = at, k
    return wpis


def wywolania(w):
    return [json.loads(x) for x in (w.atrapa / "argv.jsonl").read_text(encoding="utf-8").splitlines()]


def zdarzenia(rpc, czas=20.0):
    out, do = [], time.time() + czas
    while time.time() < do:
        e = rpc.nastepne(0.2)
        if e is None:
            continue
        out.append(e)
        if e["type"] == "koniec_procesu":
            return out
    raise AssertionError(f"proces silnika nie skończył się w {czas} s: {out[-3:]}")


def czekaj(warunek, czas=15.0):
    do = time.time() + czas
    while time.time() < do:
        if warunek():
            return
        time.sleep(0.05)
    raise AssertionError("nie doczekałem się")


class Skrzynka:
    """Tyle Sesji, ile potrzebuje Tura karmiona zdarzeniami tłumacza."""

    def __init__(self, w):
        self.w, self.rpc, self.oddane = w, None, []

    def oddaj(self, t, tekst_):
        self.oddane.append(tekst_)


def test_tura_z_tlumacza_oddaje_heredoc_i_bierze_tekst_po_narzedziu(w):
    s = Skrzynka(w)
    t = so.Tura(s, [], ("", ""))
    tl = grok.Tlumacz()
    proba = [tekst("Uruchamiam."), start("c-1", ODDAJ), koniec("c-1", ODDAJ, success={"stdout": "oddane\n"}),
             tekst("Got"), tekst("owe."), tekst("Gotowe."), wynik_tury("Uruchamiam.Gotowe.")]
    for e in proba:
        for z in tl.zdarzenie(e):
            t.zdarzenie(z)
    assert s.oddane == ["Wynik: wtorek."] and t.oddane == ["Wynik: wtorek."]
    assert t.odpowiedz == "Gotowe." and t.koniec and t.silnik == "omp"


def test_tura_i_wznowienie(w, tmp_path):
    rpc = wybierz(w, "grok")(w)
    assert (rpc.nazwa, rpc.dopiski, rpc.straz_limitu) == ("grok", False, False)
    id_ = rpc.wyslij("prompt", message="uruchom date")
    z = zdarzenia(rpc)
    assert [e for e in z if e["type"] == "prompt_result"] == [
        {"type": "prompt_result", "status": "completed", "sessionSettled": True, "id": id_}]
    assert rpc.kod() == 0 and rpc.sesja_obca == SID_ATRAPY and rpc.model == "grok-4.7"
    (a,) = wywolania(w)
    assert a["prompt"] == "uruchom date" and a["dom"] == str(tmp_path / "dom-grok") and a["prawa"] == "0o600"
    assert a["argv"] == ["--prompt-file", str(rpc.plik), "--always-approve", "--no-memory", "--output-format",
                         "stream-json", "--include-partial-messages"]
    assert not rpc.plik.exists()                              # prompt z historią nie zostaje na dysku
    drugi = wybierz(w, "grok")(w, wznow=rpc.sesja_obca)
    drugi.wyslij("prompt", message="co zrobiłeś?")
    zdarzenia(drugi)
    b = wywolania(w)[1]["argv"]
    assert b[b.index("-r") + 1] == SID_ATRAPY and "--prompt-file" in b and "-p" not in b
    assert drugi.sesja_obca == SID_ATRAPY


def test_stop_sigint_kod_130_bez_wyniku(w):
    (w.atrapa / "tryb").write_text("spi")
    rpc = wybierz(w, "grok")(w)
    id_ = rpc.wyslij("prompt", message="sleep 100")
    czekaj(lambda: (w.atrapa / "spi").exists())
    rpc.wyslij("abort_and_restore_queue")
    z = zdarzenia(rpc)
    assert z[-2] == {"type": "prompt_result", "id": id_, "status": "aborted", "sessionSettled": True}
    assert rpc.kod() == 130 and om.sygnal_konca(130) == "SIGINT"
    assert "SIGINT" in (om.nadawca_sygnalu(w, rpc.pid, rpc.od) or "")   # linia „dla omp <pid>” w sesja.log


def test_sygnal_z_zewnatrz_to_koniec_procesu_bez_wyniku(w):
    (w.atrapa / "tryb").write_text("spi")
    rpc = wybierz(w, "grok")(w)
    rpc.wyslij("prompt", message="sleep 100")
    czekaj(lambda: (w.atrapa / "spi").exists())
    os.kill(rpc.pid, signal.SIGINT)
    z = zdarzenia(rpc)
    assert not [e for e in z if e["type"] == "prompt_result"] and rpc.kod() == 130
    assert om.nadawca_sygnalu(w, rpc.pid, rpc.od) is None


def historia_testowa():
    wpisy = []
    for i in range(200):
        wpisy += [{"typ": "uzytkownik", "zrodlo": "panel", "tekst": f"pytanie {i} " + "x" * 300,
                   "czas": "2026-12-10T10:00:00"},
                  {"typ": "kroki", "kroki": [{"nazwa": "bash", "intencja": f"krok {i}", "id": "c", "wpis": "w"}]},
                  {"typ": "asystent", "tekst": f"odpowiedź {i}", "czeka_na_tak": False}]
    dlugie = "OSTATNIE " + "ż" * 6000 + " KONIEC"
    wpisy.append({"typ": "uzytkownik", "zrodlo": "panel", "tekst": dlugie, "czas": "2026-12-10T11:00:00"})
    return wpisy, dlugie


def test_paczka_budzet_i_ostatnia_wiadomosc_w_calosci():
    wpisy, dlugie = historia_testowa()
    h = paczka.historia(wpisy, budzet=5000)                   # zawsze całe są większe niż budżet: zostają same
    assert dlugie in h and "odpowiedź 199" in h and "odpowiedź 197" in h and "odpowiedź 196" not in h
    assert "starsza historia pominięta" in h
    h2 = paczka.historia(wpisy, budzet=20000)
    assert dlugie in h2 and "→ bash: krok 199" in h2 and "pytanie 0 " not in h2 and len(h2) <= 20100
    p = paczka.zloz(zasady="ZASADA", stan="STAN", streszczenie="STRESZCZENIE", wpisy=wpisy,
                    wyniki=[("bash: ls", "plik.txt")], budzet=5000)
    kolejnosc = [p.index(x) for x in ("Przejmujesz rozmowę", "ZASADA", "STAN", "STRESZCZENIE", "OSTATNIE", "plik.txt")]
    assert kolejnosc == sorted(kolejnosc) and "jarvo oddaj" in p
    assert paczka.utnij("a" * 100 + "b" * 100, 60).startswith("aaa") and "wycięto" in paczka.utnij("a" * 200, 60)


def sesja_omp(plik, wiadomosci, rodzic=None, naglowek=True):
    linie = [{"type": "session", "version": 3, "id": "s1"}] if naglowek else []
    for ident, rola, tresc in wiadomosci:
        linie.append({"type": "message", "id": ident, "parentId": rodzic, "timestamp": "2026-12-10T10:00:00Z",
                      "message": {"role": rola, "content": [{"type": "text", "text": tresc}]}})
        rodzic = ident
    with plik.open("a", encoding="utf-8") as f:
        for x in linie:
            f.write(json.dumps(x, ensure_ascii=False) + "\n")


def test_os_scalona_i_blok_powrotny(w):
    plik = w.sesje / f"2026_{w.sesja}.jsonl"
    sesja_omp(plik, [("a1", "user", "pierwsze"), ("a2", "assistant", "odp omp 1")])
    assert czytnik.nr_liscia(plik) == 1 and czytnik.nr_liscia(None) == -1
    tura = "20261210-100000-abcdef"
    (w.tura / f"{tura}.jsonl").write_text(
        json.dumps({"typ": "narzedzie", "nazwa": "bash", "id": "c-0", "intencja": "date"}) + "\n", encoding="utf-8")
    n = paczka.zapisz_ture(w.skrzynka / om.PLIK_OBCYCH, tura, "grok", "grok-4.7",
                           [{"tekst": "uruchom date", "zrodlo": "panel", "klucz": "k1"}], w.tura / f"{tura}.jsonl",
                           ["Wynik: wtorek."], "Gotowe.", czytnik.nr_liscia(plik))
    sesja_omp(plik, [("a3", "user", "co zrobił grok?"), ("a4", "assistant", "odp omp 2")], "a2", naglowek=False)
    obce = om.obce_tury(w)
    assert n == 4 and len(obce) == 4 and obce[0]["kotwica"] == 1 and obce[0]["klucze"] == ["k1"]
    assert [x["n"] for x in czytnik.os_sesji(plik)["wpisy"]] == [0, 2, 4, 6]      # bez obcych tur skala bez zmian
    os_ = czytnik.os_sesji(plik, 200, obce=obce)["wpisy"]
    assert [x["n"] for x in os_] == [0, 1000, 1002, 1003, 1004, 1005, 2000, 3000]
    assert [x.get("tekst") for x in os_ if x["typ"] != "kroki"] == [
        "pierwsze", "odp omp 1", "uruchom date", "Wynik: wtorek.", "Gotowe.", "co zrobił grok?", "odp omp 2"]
    assert os_[3]["kroki"][0]["intencja"] == "date" and os_[4]["oddane"] is True and os_[2]["silnik"] == "grok"
    b = paczka.blok_powrotny(obce, 0)
    assert b.startswith("<tury-innego-silnika>") and b.endswith("</tury-innego-silnika>")
    assert all(x in b for x in ("uruchom date", "→ bash: date", "Wynik: wtorek.", "Gotowe.", "grok-4.7"))
    assert paczka.blok_powrotny(obce, len(obce)) == ""
    maly = paczka.blok_powrotny(obce, 0, budzet=10)           # ponad budżet: sama odpowiedź
    assert "Gotowe." in maly and "→ bash: date" not in maly
    # prompt omp: blok przed pierwszym nagłówkiem, panel (czytnik) go nie widzi
    partia = [(Path("x"), {"tekst": "co zrobił?", "zrodlo": "panel", "klucz": "k9", "czas": "2026-12-10 10:05:00"})]
    tresc, _ = so.prompt(w, partia)
    assert tresc.index("<tury-innego-silnika>") < tresc.index("[Panel · gpu") and "→ bash: date" in tresc
    bloki = czytnik.bloki_obwiedni(tresc)
    assert (bloki[0]["zrodlo"], "\n\n".join(b["tekst"] for b in bloki)) == ("panel", "co zrobił?")
    om.zapisz_silnik(w, omp_wie_do=len(obce))
    assert "<tury-innego-silnika>" not in so.prompt(w, partia)[0]
    assert "<tury-innego-silnika>" not in so.prompt(w, partia, linia_silnika="[Silnik tej tury: Grok Build]")[0]


def test_ustaw_silnik(w):
    assert om.silnik_skrzynki(w) == {"silnik": "omp", "sesja_obca": "", "omp_wie_do": 0}
    assert not (w.skrzynka / om.PLIK_SILNIKA).exists()
    om.zapisz_silnik(w, silnik="grok", sesja_obca=SID)
    assert om.ustaw_silnik(w, "grok")["sesja_obca"] == SID    # bez zmiany silnika seria trwa
    assert om.ustaw_silnik(w, "OMP") == {"silnik": "omp", "sesja_obca": "", "omp_wie_do": 0}
    with pytest.raises(ValueError):
        om.ustaw_silnik(w, "claude")
    assert so.polecenie_silnika(w, ["grok"]) == 0 and om.silnik_skrzynki(w)["silnik"] == "grok"
    assert so.polecenie_silnika(w, ["claude"]) == 2


class Telegram:
    def __init__(self):
        self.wyslane = []

    def __call__(self, tekst_, czat, watek):
        self.wyslane.append((tekst_, czat, watek))
        return True


def test_omp_grok_omp_w_skrzynce(w):
    tg = Telegram()
    om.ustaw_silnik(w, "grok")
    om.wyslij(w, "uruchom date i oddaj wynik", "k1")
    assert so.skrzynka(w, tg) == 0
    d = json.loads((w.zrobione / "panel-k1.json").read_text(encoding="utf-8"))
    assert d["odpowiedz"] == "Wynik: wtorek.\n\nGotowe."
    assert om.silnik_skrzynki(w)["sesja_obca"] == SID_ATRAPY
    obce = om.obce_tury(w)
    assert [o["typ"] for o in obce] == ["uzytkownik", "kroki", "asystent", "asystent"]
    assert obce[0]["klucze"] == ["k1"] and obce[1]["kroki"][0]["nazwa"] == "bash" and obce[2]["oddane"] is True
    linie, _ = om.ogon(w, d["tura"])
    assert linie[-1]["typ"] == "koniec" and linie[-1]["ok"] is True and "narzedzie" in [x["typ"] for x in linie]
    (a,) = wywolania(w)
    assert "Przejmujesz rozmowę" in a["prompt"] and "uruchom date i oddaj wynik" in a["prompt"]
    assert "-r" not in a["argv"] and "[Silnik tej tury: Grok Build" in a["prompt"]
    assert ("Kernel\n\nGotowe.", "", "") in tg.wyslane and om.czytaj_stan(w)["rpc"] is None
    om.wyslij(w, "a teraz?", "k2")                             # druga tura serii: wznowienie, bez paczki
    assert so.skrzynka(w, tg) == 0
    b = wywolania(w)[1]
    assert b["argv"][b["argv"].index("-r") + 1] == SID_ATRAPY and "Przejmujesz rozmowę" not in b["prompt"]
    om.ustaw_silnik(w, "omp")
    om.wyslij(w, "co zrobił poprzedni silnik?", "k3")
    assert so.skrzynka(w, tg) == 0
    rpc = [json.loads(x) for x in (w.atrapa_omp / "rpc.jsonl").read_text(encoding="utf-8").splitlines()]
    (p,) = [c for c in rpc if c["type"] == "prompt"]
    assert "<tury-innego-silnika>" in p["message"] and "Wynik: wtorek." in p["message"]
    assert om.przebieg(w, "k3")["stan"] == "gotowe"
    assert om.silnik_skrzynki(w) == {"silnik": "omp", "sesja_obca": "", "omp_wie_do": len(om.obce_tury(w))}


# ---- agy (etap 2): próbki z 10.12 i atrapa nakładki agyr
CID = "81eb9ed4-18ec-4961-bc73-1d5e789c9ca5"
CID_ATRAPY = "81eb9ed4-0000-4000-8000-000000000001"

# atrapa agyr: plik `tryb` = spi: potomek `sleep 60` ignoruje SIGINT, lider po SIGINT daje result interrupted i kod 1
ATRAPA_AGY = r'''
import json, os, re, signal, subprocess, sys, time
a = sys.argv[1:]
k = os.path.dirname(os.path.abspath(__file__))
zapis = {"argv": a}
m = re.search(r"w pliku (.+?)\. Przeczytaj", a[a.index("-p") + 1])
if m and os.path.exists(m.group(1)):
    zapis.update(plik=open(m.group(1), encoding="utf-8").read(), prawa=oct(os.stat(m.group(1)).st_mode & 0o777))
with open(os.path.join(k, "argv.jsonl"), "a", encoding="utf-8") as f:
    f.write(json.dumps(zapis) + "\n")
print("agy-konta: konto proba", file=sys.stderr, flush=True)
cid = a[a.index("--conversation") + 1] if "--conversation" in a else "81eb9ed4-0000-4000-8000-000000000001"
tryb = open(os.path.join(k, "tryb")).read().strip() if os.path.exists(os.path.join(k, "tryb")) else "ok"


def e(**z):
    print(json.dumps(z), flush=True)


def krok(i, stan, typ, **pola):
    e(event="step_update",
      step_update={"conversation_id": cid, "step_index": i, "state": stan, "step_type": typ, **pola})


e(event="init", conversation_id=cid, init={"model": a[a.index("--model") + 1]})
if tryb == "spi":
    p = subprocess.Popen(["sleep", "60"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         preexec_fn=lambda: signal.signal(signal.SIGINT, signal.SIG_IGN))

    def stop(*_):
        e(event="result", result={"conversation_id": cid, "status": "ERROR", "response": "", "error": "interrupted"})
        os._exit(1)

    signal.signal(signal.SIGINT, stop)
    krok(2, "ACTIVE", "tool", tool_name="run_command",
         tool_info={"name": "run_command", "parameters": {"CommandLine": "sleep 60"}})
    with open(os.path.join(k, "spi.tmp"), "w") as f:
        f.write(f"{os.getpid()} {p.pid}")
    os.replace(os.path.join(k, "spi.tmp"), os.path.join(k, "spi"))
    time.sleep(60)
    sys.exit(0)
krok(1, "ACTIVE", "agent_response", text_delta="Gotowe.")
krok(1, "DONE", "agent_response", text_delta="\n")
e(event="result", result={"conversation_id": cid, "status": "SUCCESS", "response": "Gotowe.\n",
                          "usage": {"input_tokens": 10, "output_tokens": 2}})
'''


def krok_agy(i, stan, typ="agent_response", **pola):
    return {"event": "step_update", "step_update": {"conversation_id": CID, "step_index": i, "state": stan,
                                                    "step_type": typ, **pola}}


def narzedzie_agy(i, parametry, wyjscie=None, nazwa="run_command"):
    info = {"name": nazwa, "parameters": parametry, **({} if wyjscie is None else {"output": wyjscie})}
    return krok_agy(i, "ACTIVE" if wyjscie is None else "DONE", "tool", tool_name=nazwa, tool_info=info)


def polecenie_agy(i, cmd, wyjscie=None):
    return narzedzie_agy(i, {"CommandLine": cmd}, wyjscie)


def wynik_agy(status="SUCCESS", **pola):
    return {"event": "result", "result": {"conversation_id": CID, "status": status, "response": "", **pola}}


PROBA_AGY = [
    {"event": "init", "conversation_id": CID, "init": {"model": "gemini-4-neon-medium", "cwd": "/tmp"}},
    krok_agy(0, "DONE", "user_input"), krok_agy(1, "DONE"),
    polecenie_agy(2, "false"),
    polecenie_agy(2, "false", "Command exited with code 1.\n\nNo output from the command."),
    krok_agy(3, "DONE"),
    polecenie_agy(4, HEREDOC),
    polecenie_agy(4, HEREDOC, "Command exited with code 0.\n\nCommand output:\nlinia pierwsza\r\nlinia druga\r\n"),
    krok_agy(5, "DONE"),
    narzedzie_agy(6, {"CommandId": "c1"}, nazwa="command_status"),     # parametry zmyślone: liczy się przepisanie
    narzedzie_agy(6, {"CommandId": "c1"}, "treść", nazwa="command_status"),
    krok_agy(7, "ACTIVE", text_delta="zrobione"), krok_agy(7, "DONE", text_delta="\n"),
    wynik_agy(response="zrobione\n", usage={"input_tokens": 16252, "output_tokens": 568, "cache_read_tokens": 22090}),
]


def test_agy_tlumacz_proby():
    tl = agy.Tlumacz()
    z = [x for e in PROBA_AGY for x in tl.zdarzenie(e)]
    assert (tl.sesja, tl.model, tl.usage["inputTokens"]) == (CID, "gemini-4-neon-medium", 16252)
    zmiany = [x["assistantMessageEvent"] for x in z if x["type"] == "message_update"]
    assert "".join(a["delta"] for a in zmiany) == "zrobione\n"
    starty = [x for x in z if x["type"] == "tool_execution_start"]
    assert [s["toolName"] for s in starty] == ["bash", "bash", "command_status"]
    assert starty[0]["args"] == {"command": "false"} and starty[1]["args"] == {"command": HEREDOC}   # heredoc dosłownie
    assert starty[2]["args"] == {"CommandId": "c1"}
    konce = [x for x in z if x["type"] == "tool_execution_end"]
    assert [k["toolCallId"] for k in konce] == [s["toolCallId"] for s in starty]
    assert konce[0]["isError"] is True and konce[0]["result"] == "kod wyjścia 1"
    assert konce[1]["isError"] is False and konce[1]["result"] == "linia pierwsza\nlinia druga\n"
    assert konce[2]["isError"] is False and konce[2]["result"] == "treść"
    wiadomosci = [x["message"]["content"] for x in z if x["type"] == "message_end"]
    assert wiadomosci[0][0]["type"] == "toolCall" and wiadomosci[0][0]["name"] == "bash"
    assert wiadomosci[-1] == [{"type": "text", "text": "zrobione"}]
    assert z[-1] == {"type": "prompt_result", "status": "completed", "sessionSettled": True}


def test_agy_tlumacz_przerwanie_i_blad():
    tl = agy.Tlumacz()
    proba = [krok_agy(1, "ACTIVE", text_delta="Czekam."), krok_agy(1, "DONE"), polecenie_agy(2, "sleep 100"),
             wynik_agy("ERROR", error="interrupted", finished_reason="interrupted")]
    z = [x for e in proba for x in tl.zdarzenie(e)]
    (tresc,) = [x["message"]["content"] for x in z if x["type"] == "message_end"]
    assert tresc[0] == {"type": "text", "text": "Czekam."} and tresc[1]["name"] == "bash"
    assert not [x for x in z if x["type"] == "tool_execution_end"]
    assert z[-1] == {"type": "prompt_result", "status": "aborted", "sessionSettled": True}
    (b,) = agy.Tlumacz().zdarzenie(wynik_agy("ERROR", error="quota exceeded"))
    assert b["status"] == "error" and "quota exceeded" in b["error"]["message"]


@pytest.fixture
def wa(w, tmp_path, monkeypatch):
    at = tmp_path / "atrapa-agy"
    at.mkdir()
    skrypt, prog = at / "agy.py", at / "agyr"
    skrypt.write_text(ATRAPA_AGY, encoding="utf-8")
    prog.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{skrypt}" "$@"\n', encoding="utf-8")
    prog.chmod(0o755)
    monkeypatch.delenv("JARVO_AGY", raising=False)
    monkeypatch.setattr(agy, "BLOKADA", tmp_path / "silniki" / "agy.lock")     # nigdy ~/.jarvo właściciela
    w.silniki["agy"] = {"program": str(prog)}
    w.atrapa_agy = at
    return w


def wywolania_agy(w):
    return [json.loads(x) for x in (w.atrapa_agy / "argv.jsonl").read_text(encoding="utf-8").splitlines()]


def martwy(pid):
    """Proces nie żyje albo jest zombie (osierocony potomek czeka na init)."""
    try:
        return Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0] == "Z"
    except (OSError, IndexError):
        return not om.zyje(pid)


def test_agy_tura_wznowienie_i_duzy_prompt(wa):
    rpc = wybierz(wa, "agy")(wa)
    assert (rpc.nazwa, rpc.model, rpc.dopiski) == ("agy", "gemini-4-neon-medium", False)
    id_ = rpc.wyslij("prompt", message="uruchom date")
    z = zdarzenia(rpc)
    assert [e for e in z if e["type"] == "prompt_result"] == [
        {"type": "prompt_result", "status": "completed", "sessionSettled": True, "id": id_}]
    assert rpc.kod() == 0 and rpc.sesja_obca == CID_ATRAPY and "agy-konta: konto proba" in rpc.bledy()
    (a,) = wywolania_agy(wa)
    assert a["argv"] == ["--model", "gemini-4-neon-medium", "--disable-slash-commands",
                         "--dangerously-skip-permissions", "--output-format", "stream-json", "-p", "uruchom date"]
    assert "plik" not in a and not rpc.plik.exists()          # mały prompt idzie argumentem, bez pliku
    drugi = wybierz(wa, "agy")(wa, wznow=rpc.sesja_obca)
    duzy = "ż" * 50001                                        # 100002 bajty UTF-8: ponad próg
    drugi.wyslij("prompt", message=duzy)
    zdarzenia(drugi)
    b = wywolania_agy(wa)[1]
    assert b["argv"][b["argv"].index("--conversation") + 1] == CID_ATRAPY
    assert b["argv"][-2] == "-p" and str(drugi.plik) in b["argv"][-1] and len(b["argv"][-1]) < 1000
    assert b["plik"] == duzy and b["prawa"] == "0o600" and not drugi.plik.exists()


def test_agy_stop_zabija_grupe_procesow(wa):
    (wa.atrapa_agy / "tryb").write_text("spi")
    rpc = wybierz(wa, "agy")(wa)
    id_ = rpc.wyslij("prompt", message="sleep 60")
    czekaj(lambda: (wa.atrapa_agy / "spi").exists())
    lider, potomek = map(int, (wa.atrapa_agy / "spi").read_text().split())
    assert lider == rpc.pid and os.getpgid(potomek) == rpc.pid     # proces tury jest liderem własnej grupy
    assert om.proces_tury(wa, rpc.pid, "agy") or not Path("/proc").is_dir()
    rpc.wyslij("abort_and_restore_queue")
    z = zdarzenia(rpc)
    assert [e for e in z if e["type"] == "prompt_result"] == [
        {"type": "prompt_result", "status": "aborted", "sessionSettled": True, "id": id_}]
    assert rpc.kod() == 1
    czekaj(lambda: martwy(potomek))                           # potomek ignoruje SIGINT: dobity po końcu lidera
    assert "SIGINT" in (om.nadawca_sygnalu(wa, rpc.pid, rpc.od) or "")
    rpc.zamknij()


def test_agy_blokada_konta(wa, monkeypatch):
    monkeypatch.setattr(agy, "CZEKAJ_BLOKADY_S", 0.3)
    agy.BLOKADA.parent.mkdir(parents=True)
    with agy.BLOKADA.open("a") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        rpc = wybierz(wa, "agy")(wa)
        id_ = rpc.wyslij("prompt", message="x")
        z = zdarzenia(rpc)
        assert z[0] == {"id": id_, "type": "response", "command": "prompt", "success": False,
                        "error": "agy zajęte przez inną rozmowę"}
        assert rpc.pid is None and not (wa.atrapa_agy / "argv.jsonl").exists()
    wolny = wybierz(wa, "agy")(wa)
    wolny.wyslij("prompt", message="x")
    assert any(e["type"] == "prompt_result" for e in zdarzenia(wolny))


def test_agy_w_skrzynce(wa):
    tg = Telegram()
    om.zapisz_silnik(wa, silnik="agy")
    om.wyslij(wa, "zrób coś", "k1")
    assert so.skrzynka(wa, tg) == 0
    d = json.loads((wa.zrobione / "panel-k1.json").read_text(encoding="utf-8"))
    assert d["odpowiedz"] == "Gotowe." and om.silnik_skrzynki(wa)["sesja_obca"] == CID_ATRAPY
    (a,) = wywolania_agy(wa)
    assert "Przejmujesz rozmowę" in a["argv"][-1] and "[Silnik tej tury: Antigravity" in a["argv"][-1]
    assert [o["silnik"] for o in om.obce_tury(wa)] == ["agy", "agy"]


def test_komenda_silnik(w):
    pytest.importorskip("fastapi")
    komendy = so._modul_hq("jarvo_komendy_silniki", "komendy.py")
    wyk = komendy.Wykonawca(m=types.SimpleNamespace(omp_sesje=om))
    k = komendy.Kontekst(None, None, "gpu", "Kernel", "omp", w)

    def rob(args):
        return asyncio.run(wyk.wykonaj(k, "silnik", args)).dane()

    d = rob("")
    assert d["ok"] and "**omp**" in d["wynik"] and "`agy`" in d["wynik"] and "**omp**" in d["wynik_en"]
    d = rob("AGY")
    assert d["ok"] and "**agy**" in d["wynik"] and om.silnik_skrzynki(w)["silnik"] == "agy"
    assert "**agy**" in rob("")["wynik"]
    assert not rob("claude")["ok"] and om.silnik_skrzynki(w)["silnik"] == "agy"
    k.zaplecze = "hermes"
    assert not rob("grok")["ok"] and om.silnik_skrzynki(w)["silnik"] == "agy"


def test_blok_powrotny_mowi_o_zatrzymanej_turze_i_czasie_lokalnym(tmp_path):
    """10.12 próba na żywo: omp po powrocie nie wiedział, które tury Stop przerwał, a godziny były w UTC."""
    import datetime
    from jarvo import paczka
    plik = tmp_path / "obce.jsonl"
    (tmp_path / "t.jsonl").write_text(json.dumps({"typ": "narzedzie", "nazwa": "bash", "intencja": "czekam", "id": "1"}) + "\n")
    paczka.zapisz_ture(plik, "t1", "agy", "gemini", [{"tekst": "uruchom sleep", "zrodlo": "panel", "klucz": "k1"}],
                       tmp_path / "t.jsonl", wynik="zatrzymana")
    paczka.zapisz_ture(plik, "t2", "grok", "grok-4.7", [{"tekst": "hej", "zrodlo": "panel", "klucz": "k2"}],
                       tmp_path / "brak.jsonl", odpowiedz="cześć")
    obce = [json.loads(x) for x in plik.read_text().splitlines()]
    blok = paczka.blok_powrotny(obce)
    t1, t2 = blok.split("Tura silnika grok")
    assert "ZATRZYMANA przez właściciela" in t1 and "ZATRZYMANA" not in t2 and "PRZERWANA" not in blok
    assert datetime.datetime.now().strftime("%d.%m %H:") in blok


def test_zasady_kontekstu_bierze_pliki_ktore_omp_czyta_sam(tmp_path):
    """Zasady Operatora leżą w ~/.omp/agent/AGENTS.md, nie w argumentach omp: bez nich obcy silnik pracowałby bez zasad."""
    from jarvo import paczka
    (tmp_path / ".omp" / "agent").mkdir(parents=True)
    (tmp_path / ".omp" / "agent" / "AGENTS.md").write_text("ZASADA GLOBALNA")
    (tmp_path / "praca").mkdir()
    assert paczka.zasady_kontekstu(tmp_path / "praca", dom=tmp_path) == "ZASADA GLOBALNA"
    (tmp_path / "praca" / "AGENTS.md").write_text("ZASADA KATALOGU")
    assert paczka.zasady_kontekstu(tmp_path / "praca", dom=tmp_path) == "ZASADA GLOBALNA\n\nZASADA KATALOGU"
    assert paczka.zasady_kontekstu(tmp_path / "brak", dom=tmp_path / "nikt") == ""


def test_pelne_streszczenie_ostatniej_kompresji(tmp_path):
    """Paczka Operatora miała 58 znaków streszczenia (shortSummary), a pełne (15 tys. znaków) leży w polu summary."""
    from jarvo import paczka
    plik = tmp_path / "s.jsonl"
    plik.write_text("\n".join(json.dumps(x, ensure_ascii=False, separators=(",", ":")) for x in (
        {"type": "session", "id": "a"}, {"type": "compaction", "summary": "stare", "shortSummary": "s"},
        {"type": "message", "message": {"role": "user", "content": 'cytat {"type":"compaction" w tekście'}},
        {"type": "compaction", "summary": "NOWE pełne streszczenie", "shortSummary": "krótkie"},
        {"type": "message", "message": {"role": "user", "content": "po"}})) + "\n")
    assert paczka.pelne_streszczenie(plik) == "NOWE pełne streszczenie"
    assert paczka.pelne_streszczenie(tmp_path / "brak.jsonl") == ""
    (tmp_path / "bez.jsonl").write_text(json.dumps({"type": "session"}) + "\n")
    assert paczka.pelne_streszczenie(tmp_path / "bez.jsonl") == ""
