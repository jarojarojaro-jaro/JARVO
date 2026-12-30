"""Centrum (krok 1b/1d) od końca do końca w silniku: czterech rozmówców (Operator i Kernel na omp, Jarvo i Jarodev na
Hermesie), atrapa bramy Hermesa (tests/atrapa_bramy.py), atrapa `omp` z prawdziwą skrzynką (`jarvo sesja … skrzynka`
w wątku testu, tests/atrapa_omp.py). Panel pokazuje jedną historię na rozmówcę, ze źródłem wiadomości z Telegrama."""
from __future__ import annotations

import json
import os
import secrets
import sqlite3
import threading
import time
from types import SimpleNamespace

import pytest

pytest.importorskip("fastapi")
httpx = pytest.importorskip("httpx")
pytest.importorskip("fcntl")
if os.name == "nt":
    pytest.skip("sesje omp z blokadą: Linux i macOS", allow_module_level=True)

from fastapi import APIRouter, FastAPI  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402

import atrapa_bramy  # noqa: E402
import atrapa_omp  # noqa: E402
from conftest import load_script  # noqa: E402

M = SimpleNamespace(**{n: load_script(f"hq/plugin/{n}.py", f"jarvo_test_cs_{n}") for n in (
    "hq_core", "ochrona", "agenci", "rozmowy", "czytnik", "kontekst", "wzmianki", "budzenia", "scalanie", "brama",
    "strumien", "przebiegi", "prace", "karty", "obserwator", "omp_sesje", "czytnik_omp", "rozmowcy",
    "silnik", "komendy")})
trasy = load_script("hq/plugin/trasy_rozmow.py", "jarvo_test_cs_trasy")
P = "/api/plugins/jarvo-hq"
CZAT = "-1001234567890"
SESJA_OP, SESJA_GPU = "0a0b0c0d-op", "0a0b0c0d-gpu"


def czekaj(warunek, czas: float = 15.0, opis: str = ""):
    koniec = time.monotonic() + czas
    while time.monotonic() < koniec:
        wynik = warunek()
        if wynik:
            return wynik
        time.sleep(0.05)
    raise AssertionError(f"nie doczekałem się: {opis or warunek}")


class Centrum:
    def __init__(self, tmp, monkeypatch):
        from jarvo import sesje_omp as so
        self.so = so
        dom = tmp / "dom"
        self.home = dom / "dane"
        self.jarvo = self.home / "jarvo"
        (self.jarvo / "state").mkdir(parents=True)
        (self.jarvo / "konfig").mkdir(parents=True)
        monkeypatch.setenv("HOME", str(dom))
        k = tmp / "atrapa"
        monkeypatch.setenv("ATRAPA_OMP", str(k))
        monkeypatch.setenv("JARVO_OMP", str(atrapa_omp.zrob(k)))
        self.atrapa_omp = k
        M.omp_sesje._dzierzawy.clear()
        so.rdzen._dzierzawy.clear()
        monkeypatch.setattr(so, "BEZCZYNNA_S", 0.0)    # pętla testu woła skrzynki po kolei: bez czekania na ruch
        M.czytnik_omp.zapomnij()
        klucze = {}
        for a in ("jarvo", "jarvo-jarodev"):
            klucze[a] = secrets.token_hex(8)
            (self.home / "profiles" / a).mkdir(parents=True)
            (self.home / "profiles" / a / ".env").write_text(f"API_SERVER_KEY={klucze[a]}\n", encoding="utf-8")
            atrapa_bramy.baza_profilu(self.home / "profiles" / a / "state.db")
        fleet = tmp / "fleet.json"
        fleet.write_text(json.dumps({"agents": [
            {"name": "jarvo", "handle": "jarvo", "short": "Jarvo", "kind": "orchestrator"},
            {"name": "jarvo-jarodev", "handle": "jarodev", "short": "Jarodev", "marka": "jarodev"},
            {"name": "jarvo-web", "handle": "web", "short": "Web"}]}), encoding="utf-8")
        sesje = {}
        for klucz, nazwa, sid, kol, watek in (("op", "Operator", SESJA_OP, 0, "5"), ("gpu", "Kernel", SESJA_GPU, 2, "11")):
            (dom / klucz / "sesje").mkdir(parents=True)
            sesje[klucz] = {"nazwa": nazwa, "skrzynka": f"~/{klucz}/skrzynka", "czat": CZAT, "watek": watek,
                            "panel": {"zaplecze": "omp", "sesje": f"~/{klucz}/sesje", "sesja": sid, "cwd": str(tmp),
                                      "opis": f"{nazwa} opis", "kolejnosc": kol, "potwierdzenia": klucz == "op"}}
        (self.jarvo / "konfig" / "sesje.json").write_text(json.dumps(sesje), encoding="utf-8")
        self.agenci = M.agenci.Agenci(fleet, self.jarvo / "state" / "agenci.json", e2e=lambda: True)
        self.brama = atrapa_bramy.AtrapaBramy(self.home, klucze)
        self.hub = M.strumien.Hub(zycie=1.5, ping=0.5)
        self.logi: list[str] = []
        self.sil = M.silnik.Silnik(moduly=M, home=self.home, jarvo_dir=self.jarvo, api_base="http://brama.test",
                                   agenci=self.agenci, hub=self.hub, log=self.logi.append, limit=8,
                                   http=httpx.AsyncClient(transport=self.brama.transport()), odstep_odpytania=0.2)
        self.sil.start(czekaj=10)
        assert self.sil.dziala(), self.sil.blad
        app = FastAPI()
        router = APIRouter(route_class=M.ochrona.Trasa)
        trasy.dolacz(router, m=M, silnik=lambda: self.sil, hub=self.hub, agenci=self.agenci,
                     inbox=self.jarvo / "inbox", log=self.logi.append)
        app.include_router(router, prefix=P)
        self.k = TestClient(app, headers={"X-Jarvo-Request": "1"})
        # usługa skrzynki (`jarvo sesja <klucz> skrzynka`): w teście pętla w wątku
        self._stop = threading.Event()
        self._skrzynka = threading.Thread(target=self._petla_skrzynki, daemon=True)
        self._skrzynka.start()

    def _petla_skrzynki(self):
        while not self._stop.is_set():
            for w in self.so.rdzen.wpisy(self.home).values():
                try:
                    self.so.skrzynka(w)
                except Exception as e:                 # pragma: no cover (widać w teście)
                    self.logi.append(f"skrzynka: {e!r}")
            self._stop.wait(0.1)

    def zamknij(self):
        self._stop.set()
        self._skrzynka.join(5)
        self.sil.zamknij()
        self.brama.zamknij()

    # ---- skróty
    def rozmowcy(self) -> dict:
        return {r["klucz"]: r for r in self.k.get(f"{P}/rozmowcy").json()["rozmowcy"]}

    def wid(self, klucz: str) -> str:
        return self.rozmowcy()[klucz]["watek_id"]

    def os(self, klucz: str) -> list[dict]:
        r = self.k.get(f"{P}/rozmowy/{self.wid(klucz)}/os")
        assert r.status_code == 200, r.text
        return r.json()["pozycje"]

    def wyslij(self, klucz: str, tekst: str) -> dict:
        r = self.k.post(f"{P}/rozmowy/{self.wid(klucz)}/wiadomosci", json={"tekst": tekst, "klucz": secrets.token_hex(6)})
        assert r.status_code == 202, r.text
        return r.json()

    def do_stanu(self, pid: str, *stany, czas: float = 20.0) -> dict:
        return czekaj(lambda: (lambda p: p if p["stan"] in stany else None)(self.sil.db.przebieg(pid)), czas,
                      f"{pid} → {stany}")

    def ramki(self, typ: str) -> list[dict]:
        out = []
        with self.hub._lock:
            bufor = list(self.hub._bufor)
        for _s, _t, _w, ramka in bufor:
            linie = ramka.decode().splitlines()
            if linie[1].split(": ", 1)[1] == typ:
                out.append(json.loads(linie[2].split(": ", 1)[1]))
        return out


@pytest.fixture
def c(tmp_path, monkeypatch):
    swiat = Centrum(tmp_path, monkeypatch)
    yield swiat
    swiat.zamknij()


def _wlasciciel(os_, tekst):
    return [x for x in os_ if x["rodzaj"] == "wlasciciel" and tekst in (x.get("tekst") or "")]


def _agent(os_, tekst):
    return [x for x in os_ if x["rodzaj"] == "agent" and tekst in (x.get("tekst") or "")]


def test_czterech_rozmowcow_w_kolejnosci_i_app(c):
    r = c.k.get(f"{P}/rozmowcy").json()["rozmowcy"]
    assert [x["nazwa"] for x in r] == ["Operator", "Jarvo", "Kernel", "Jarodev"]
    assert [x["klucz"] for x in r] == ["s:op", "f:jarvo", "s:gpu", "f:jarvo-jarodev"]
    jarvo, op = r[1], r[0]
    assert jarvo["zaplecze"] == "hermes" and jarvo["temat"] is False
    assert op["zaplecze"] == "omp" and op["potwierdzenia"] is True and op["opis"] == "Operator opis"
    assert all(x["watek_id"] for x in r)
    czekaj(lambda: all(x["stan"] == "wolny" for x in c.rozmowcy().values()), opis="stan wolny u wszystkich")
    # lista rozmów (Inne rozmowy) nie zawiera wątków rozmówców; nie da się ich usunąć ani zarchiwizować
    lista = c.k.get(f"{P}/rozmowy").json()
    assert not any(w.get("rozmowca") for w in lista.get("watki", []))
    assert c.k.delete(f"{P}/rozmowy/{jarvo['watek_id']}").status_code == 409
    assert c.k.patch(f"{P}/rozmowy/{jarvo['watek_id']}", json={"archiwum": True}).status_code == 409
    # PATCH /rozmowcy: kolejność, zdarzenie rozmowcy.lista
    z = c.k.patch(f"{P}/rozmowcy/f:jarvo", json={"kolejnosc": 50}).json()["rozmowca"]
    assert z["kolejnosc"] == 50 and c.ramki("rozmowcy.lista")
    assert c.k.patch(f"{P}/rozmowcy/f:nie", json={"kolejnosc": 50}).status_code == 404
    assert c.k.patch(f"{P}/rozmowcy/..", json={"kolejnosc": 50}).status_code == 404


def test_hermes_sesja_z_innego_kanalu(c):
    wid = c.wid("f:jarvo-jarodev")
    db = sqlite3.connect(c.home / "profiles" / "jarvo-jarodev" / "state.db")
    try:
        db.execute("INSERT INTO sessions (id, source, started_at) VALUES ('tg-dev-1', 'telegram', ?)", (time.time(),))
        db.execute("INSERT INTO messages (session_id, role, content, timestamp) VALUES ('tg-dev-1', 'user', ?, ?)",
                   ("z telefonu: sprawdź build", time.time()))
        db.commit()
    finally:
        db.close()
    c.sil.db.ustaw_sesje(wid, "jarvo-jarodev", "tg-dev-1", powod="przejecie")
    (moja,) = _wlasciciel(c.os("f:jarvo-jarodev"), "z telefonu: sprawdź build")
    assert moja["zrodlo"] == "telegram" and moja["agent"] is None
    pid = c.wyslij("f:jarvo-jarodev", "a z panelu: wdrażamy?")["przebiegi"][0]["id"]
    p = c.do_stanu(pid, "gotowe")
    sesja_panelu = p["sesja_id"]
    assert sesja_panelu.startswith("jarvo_r_jarvo-jarodev_n") and p["agent"] == "jarvo-jarodev"
    assert [x["sesja_id"] for x in c.sil.db.sesje_watku(c.wid("f:jarvo-jarodev"), agent="jarvo-jarodev")] \
        == ["tg-dev-1", sesja_panelu]
    os_ = c.os("f:jarvo-jarodev")
    assert len(_wlasciciel(os_, "a z panelu: wdrażamy?")) == 1 and len(_agent(os_, "Odpowiedź: a z panelu")) == 1
    assert c.brama.runs("jarvo-jarodev")[-1]["cialo"]["input"] == "a z panelu: wdrażamy?"
    c.sil.db.ustaw_sesje(wid, "jarvo-jarodev", "tg-dev-2", powod="rotacja", rodzic="tg-dev-1")
    pid = c.wyslij("f:jarvo-jarodev", "po resecie")["przebiegi"][0]["id"]
    po = c.do_stanu(pid, "gotowe")["sesja_id"]
    assert po.startswith("jarvo_r_jarvo-jarodev_n") and po != sesja_panelu
    pid = c.wyslij("f:jarvo-jarodev", "druga po resecie")["przebiegi"][0]["id"]
    assert c.do_stanu(pid, "gotowe")["sesja_id"] == po


def test_hermes_kompresja_sesji_z_innego_kanalu(c):
    wid = c.wid("f:jarvo-jarodev")
    c.sil.db.ustaw_sesje(wid, "jarvo-jarodev", "obca", powod="przejecie")
    c.sil.db.ustaw_sesje(wid, "jarvo-jarodev", "skrot", powod="kompresja", rodzic="obca")
    pid = c.wyslij("f:jarvo-jarodev", "po kompresji")["przebiegi"][0]["id"]
    assert c.do_stanu(pid, "gotowe")["sesja_id"].startswith("jarvo_r_jarvo-jarodev_n")


def test_hermes_sesja_panelu_dla_rozmowcy(c):
    pid = c.wyslij("f:jarvo", "pierwsza z panelu")["przebiegi"][0]["id"]
    assert c.do_stanu(pid, "gotowe")["sesja_id"] == "jarvo_r_jarvo"


def test_omp_panel_rozmowa(c):
    out = c.wyslij("s:op", "sprawdź dysk")
    pid = out["przebiegi"][0]["id"]
    p = c.do_stanu(pid, "gotowe")
    assert p["zaplecze"] == "omp"
    os_ = czekaj(lambda: (lambda o: o if _agent(o, "Gotowe, zrobione.") else None)(c.os("s:op")), opis="oś omp")
    assert len(_wlasciciel(os_, "sprawdź dysk")) == 1
    assert _agent(os_, "Gotowe, zrobione.")[0]["przebieg_id"] == pid
    assert any(x["rodzaj"] == "kroki" and x["kroki"][0]["detail"] == "Sprawdzam GPU" for x in os_)
    assert "SEKRET" not in json.dumps(os_)
    plik = c.home.parent / "op" / "sesje" / f"2026_{SESJA_OP}.jsonl"
    lisc = (c.atrapa_omp / f"lisc_{SESJA_OP}").read_text()
    with plik.open("a", encoding="utf-8") as f:
        f.write(json.dumps({"type": "message", "id": "tg1", "parentId": lisc, "timestamp": "2026-11-17T12:00:00Z",
                            "message": {"role": "user", "content": [{"type": "text", "text":
                                "[Telegram · op · 2026-11-17 12:00:00 · wiadomość 1/1]\nz telefonu"}]}}) + "\n")
    (tg,) = _wlasciciel(c.os("s:op"), "z telefonu")
    assert tg["zrodlo"] == "telegram"


@pytest.mark.parametrize("en", [False, True])
def test_eksport_omp_cala_aktywna_galaz_i_zip(c, monkeypatch, en):
    import io
    import zipfile

    monkeypatch.setattr(c.sil, "angielski", lambda: en)
    wid = c.wid("s:op")
    plik = c.home.parent / "op" / "sesje" / f"2026_{SESJA_OP}.jsonl"
    ramki = [{"type": "session", "version": 3, "id": SESJA_OP}]

    def dodaj(rola, tekst, rodzic):
        nr = len(ramki)
        ramki.append({"type": "message", "id": str(nr), "parentId": rodzic, "timestamp": 1_800_000_000 + nr,
                      "message": {"role": rola, "content": [{"type": "text", "text": tekst}]}})
        return str(nr)

    c.sil.db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst="pierwsze pytanie", at=1_800_000_000)
    u = dodaj("user", "[Panel · op · #p_a · wiadomość 1/1]\npierwsze pytanie", None)
    dodaj("assistant", "odrzucona gałąź", u)
    rodzic = dodaj("assistant", "pierwsza odpowiedź", u)
    for i in range(105):
        rodzic = dodaj("assistant", f"wynik {i}", dodaj("user", f"zadanie {i}", rodzic))
    dodaj("assistant", "ostatnia odpowiedź", dodaj("user", "ostatnie pytanie", rodzic))
    plik.write_text("".join(json.dumps(r) + "\n" for r in ramki), encoding="utf-8")
    gpu = c.home.parent / "gpu" / "sesje" / f"2026_{SESJA_GPU}.jsonl"
    gpu.write_text(json.dumps({"type": "session", "version": 3, "id": SESJA_GPU}) + "\n" +
                   json.dumps({**ramki[2], "parentId": None}) + "\n", encoding="utf-8")

    skrzynka = c.home.parent / "op" / "skrzynka"
    skrzynka.mkdir(exist_ok=True)
    (skrzynka / "obce.jsonl").write_text(json.dumps({
        "kotwica": 2, "typ": "asystent", "silnik": "inny", "id": "obcy1",
        "tekst": "uzupełnienie z innego silnika", "czas": 1_800_000_003.5,
    }) + "\n", encoding="utf-8")
    okno = M.czytnik_omp.os_sesji(plik)["wpisy"]
    assert len(okno) == 200 and not any(w.get("tekst") == "pierwsza odpowiedź" for w in okno)
    r = c.k.get(f"{P}/rozmowy/{wid}/eksport")
    assert r.status_code == 200
    z = c.k.get(f"{P}/eksport/rozmowy", params={"rozmowcy": "s:op,s:gpu"})
    assert z.status_code == 200
    nazwa = "conversation" if en else "rozmowa"
    assert f'{nazwa}-operator.md' in r.headers["content-disposition"]
    assert ("jarvo-conversations-" if en else "rozmowy-jarvo-") in z.headers["content-disposition"]
    with zipfile.ZipFile(io.BytesIO(z.content)) as pliki:
        op = pliki.read(f"{nazwa}-operator.md").decode()
        kernel = pliki.read(f"{nazwa}-kernel.md").decode()
    for tekst in (r.text, op):
        assert ("**You**" if en else "**Ty**") in tekst
        assert ("Jarvo conversation export" if en else "Eksport rozmowy z Jarva") in tekst
        pary = ("pierwsze pytanie", "pierwsza odpowiedź", "uzupełnienie z innego silnika",
                "ostatnie pytanie", "ostatnia odpowiedź")
        assert all(tekst.count(s) == 1 for s in pary)
        assert [tekst.index(s) for s in pary] == sorted(tekst.index(s) for s in pary)
        assert "odrzucona gałąź" not in tekst and "Niepełny eksport" not in tekst and "Incomplete export" not in tekst
    assert "odrzucona gałąź" in kernel and "pierwsza odpowiedź" not in kernel and "uzupełnienie" not in kernel


@pytest.mark.parametrize("en", [False, True])
def test_eksport_limit_i_urwana_galaz(c, monkeypatch, en):
    monkeypatch.setattr(c.sil, "angielski", lambda: en)
    monkeypatch.setattr(trasy, "EKSPORT_STRON", 1)
    monkeypatch.setattr(M.scalanie, "LIMIT_MAKS", 2)
    wid = c.wid("s:op")
    url = f"{P}/rozmowy/{wid}/eksport"
    plik = c.home.parent / "op" / "sesje" / f"2026_{SESJA_OP}.jsonl"
    ramki = [{"type": "session", "version": 3, "id": SESJA_OP}]
    for i in range(3):
        ramki.append({"type": "message", "id": str(i), "parentId": str(i - 1) if i else None,
                      "timestamp": 1_800_000_000 + i, "message": {"role": "assistant", "content": f"odpowiedź {i}"}})
    plik.write_text("".join(json.dumps(r) + "\n" for r in ramki), encoding="utf-8")
    tekst = c.k.get(url).text
    assert "odpowiedź 0" not in tekst and "odpowiedź 1" in tekst and "odpowiedź 2" in tekst
    assert ("last 2 entries" if en else "limit pozycji: 2") in tekst
    monkeypatch.setattr(M.scalanie, "LIMIT_MAKS", 3)
    caly = c.k.get(url).text
    assert "odpowiedź 0" in caly and "limit" not in caly
    with plik.open("a", encoding="utf-8") as f:
        f.write(json.dumps({**ramki[-1], "id": "nowy", "parentId": "brak"}) + "\n")
    tekst = c.k.get(url).text
    assert ("Incomplete export" if en else "Niepełny eksport") in tekst
    assert "odpowiedź 2" in tekst and "odpowiedź 1" not in tekst


@pytest.mark.parametrize("agent", ["jarvo-usuniety", "jarvo-jarodev"])
def test_eksport_niedostepny_czlonek(c, monkeypatch, agent):
    wid = c.wid("f:jarvo")
    c.sil.db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst="zachowana wiadomość")
    c.sil.db.ustaw_sesje(wid, agent, "niedostepna")
    if agent == "jarvo-jarodev":
        def blad(profil, sesje):
            raise sqlite3.OperationalError("prywatna ścieżka")
        monkeypatch.setattr(c.sil.czytnik, "linia", blad)
    r = c.k.get(f"{P}/eksport/rozmowy", params={"rozmowcy": "f:jarvo"})
    assert r.status_code == 200 and "zachowana wiadomość" in r.text
    assert "Niepełny eksport" in r.text and "prywatna ścieżka" not in r.text


def test_omp_szczegoly_kroku(c):
    """Rozwinięty krok sesji omp (GET /rozmowy/{id}/krok): argumenty i wynik z pliku sesji na żądanie (oś ich nie
    niesie), sekrety ukryte, odczyt tylko z panelu, krok z obcego wątku i zły adres = 404."""
    pid = c.wyslij("s:op", "sprawdź dysk")["przebiegi"][0]["id"]
    c.do_stanu(pid, "gotowe")
    os_ = czekaj(lambda: (lambda o: o if _agent(o, "Gotowe, zrobione.") else None)(c.os("s:op")), opis="oś omp")
    (krok,) = [k for x in os_ if x["rodzaj"] == "kroki" for k in x["kroki"]]
    assert krok["ref"].startswith("o:") and krok["ref"].endswith(":c1") and "SEKRET" not in json.dumps(os_)
    url = f"{P}/rozmowy/{c.wid('s:op')}/krok"
    r = c.k.get(url, params={"ref": krok["ref"]})
    assert r.status_code == 200, r.text
    k = r.json()["krok"]
    assert (k["narzedzie"], k["intencja"], k["argumenty"]) == ("bash", "Sprawdzam GPU",
                                                              [{"klucz": "command", "wartosc": "cat SEKRET"}])
    assert k["wynik"] == "SEKRET" and k["gotowy"] and not k["blad"] and not k["przyciete"]
    assert c.k.get(url, params={"ref": krok["ref"]}, headers={"sec-fetch-site": "cross-site"}).status_code == 403
    for wid, ref in ((c.wid("s:gpu"), krok["ref"]), (c.wid("s:op"), "o:brak:c1"), (c.wid("s:op"), "o:../x:c1"),
                     (c.wid("s:op"), "h:jarvo:rozmowa:c1")):
        r = c.k.get(f"{P}/rozmowy/{wid}/krok", params={"ref": ref})
        assert r.status_code == 404 and r.json()["blad"]["kod"] == "brak", (ref, r.status_code)
    # krok z sekretami dopisany do pliku sesji tak jak zapisuje omp (JSON bez spacji): w panelu ukryte
    plik = c.home.parent / "op" / "sesje" / f"2026_{SESJA_OP}.jsonl"
    lisc = (c.atrapa_omp / f"lisc_{SESJA_OP}").read_text()
    token, haslo = "ghp_" + "Q" * 36, "Tajne123haslo"
    with plik.open("a") as f:
        for e in ({"type": "message", "id": "s1a", "parentId": lisc, "timestamp": "2026-11-20T10:00:00Z", "message": {
                      "role": "assistant", "content": [
                          {"type": "thinking", "thinking": f"Użyję {token}"},
                          {"type": "toolCall", "id": "c7", "name": "bash", "intent": "Pobieram",
                           "arguments": {"command": f"curl -H 'Authorization: Bearer {haslo}' https://x"}}]}},
                  {"type": "message", "id": "s1r", "parentId": "s1a", "timestamp": "2026-11-20T10:00:02Z", "message": {
                      "role": "toolResult", "toolCallId": "c7", "toolName": "bash",
                      "content": [{"type": "text", "text": f"PASSWORD={haslo}\nGH_TOKEN={token}"}], "isError": False}}):
            f.write(json.dumps(e, separators=(",", ":")) + "\n")
    (krok,) = [k for x in c.os("s:op") if x["rodzaj"] == "kroki" for k in x["kroki"] if k["ref"].endswith(":c7")]
    r = c.k.get(url, params={"ref": krok["ref"]})
    assert r.status_code == 200 and token not in r.text and haslo not in r.text, r.text
    k = r.json()["krok"]
    assert k["wynik"] == "PASSWORD=[ukryte]\nGH_TOKEN=[ukryte]" and k["mysl"] == "Użyję [ukryte]" and k["czas_ms"] == 2000


def test_omp_terminal_kolejka_i_potwierdzenie(c):
    # sesja trzymana w terminalu (dzierżawa omp): stan `terminal`, wiadomość czeka, potem tura rusza sama
    (c.atrapa_omp / "held.json").write_text(json.dumps([SESJA_GPU]))
    czekaj(lambda: c.rozmowcy()["s:gpu"]["stan"] == "terminal", opis="w terminalu")
    pid = c.wyslij("s:gpu", "[plan] zrestartuj bramę")["przebiegi"][0]["id"]
    czekaj(lambda: (lambda p: (p["stan"], p["powod"]))(c.sil.db.przebieg(pid)) == ("przyjety", "terminal"),
           opis="w skrzynce, sesja w terminalu")
    time.sleep(1.0)
    assert c.sil.db.przebieg(pid)["stan"] == "przyjety"
    czekaj(lambda: c.rozmowcy()["s:gpu"]["czeka"] == 1, opis="1 wiadomość czeka")
    assert any(e["klucz"] == "s:gpu" and e["stan"] == "terminal" for e in c.ramki("rozmowca.stan"))
    (c.atrapa_omp / "held.json").write_text("[]")
    c.do_stanu(pid, "gotowe", czas=30)
    os_ = czekaj(lambda: (lambda o: o if _agent(o, "Plan: restart bramy.") else None)(c.os("s:gpu")), opis="plan")
    (plan,) = _agent(os_, "Plan: restart bramy.")
    assert plan["czeka_na_tak"] is True and "[[czeka-na-tak]]" not in plan["tekst"]
    czekaj(lambda: c.rozmowcy()["s:gpu"]["stan"] == "wolny", opis="wolny po turze")


@pytest.mark.parametrize("klucz,alarm", [
    ("s:op", "[Automat Operatora, nie JARO] Skończono pomiar."),
    ("s:gpu", "[CPU guard, not owner] Render completed."),
])
def test_meldunek_wlaczony_przez_skrzynke_zachowuje_zlecenie_po_koncu_tury(c, klucz, alarm):
    (c.atrapa_omp / "tryb").write_text("czekaj")
    start = c.wyslij(klucz, "Policz zamówienia")["przebiegi"][0]["id"]
    c.do_stanu(start, "pracuje")
    czekaj((c.atrapa_omp / "czeka").exists, opis="proces sesji przyjmuje dopiski")
    dopisek = c.wyslij(klucz, alarm)["przebiegi"][0]["id"]
    c.do_stanu(dopisek, "wlaczony")
    c.do_stanu(start, "gotowe")
    M.czytnik_omp.zapomnij()
    odpowiedz, = _agent(c.os(klucz), "Dopiski: 1.")
    assert odpowiedz["przebieg_id"] == dopisek
    assert odpowiedz["przebiegi"] == [start, dopisek]


def test_omp_enter_w_trakcie_tury_dopisuje(c, monkeypatch):
    """Enter w trakcie tury sesji omp (`tryb_kolejki: "dopisz"`): wiadomość idzie do skrzynki przez `omp_sesje.dopisz`
    (steer RPC), przebieg `dopisany` → `wlaczony`; gdy skrzynka puści ją jako własną turę (tryb `kolejka`), przebieg
    idzie `przyjety` → koniec jak zwykła wiadomość. Skrzynka zastąpiona atrapą stanów (bez procesu omp)."""
    om = M.omp_sesje
    stany, dopiski = {}, []

    def wyslij(w, tekst, klucz, media=()):
        stany[klucz] = {"stan": "pracuje", "tura": "t1"}
        return {"nowy": True}

    def dopisz(w, tekst, klucz, media=()):
        if not stany:                       # bez tury: panel kładzie dopisek, skrzynka bierze go jak zwykłą wiadomość
            return wyslij(w, tekst, klucz, media)
        tryb = "kolejka" if "osobno" in tekst else "steer"
        dopiski.append((tekst, tryb))
        stany[klucz] = {"stan": "wlaczony", "tura": "t1"} if tryb == "steer" else {"stan": "kolejka"}
        return {"nowy": True, "tryb": tryb}

    monkeypatch.setattr(om, "wyslij", wyslij)
    monkeypatch.setattr(om, "przebieg", lambda w, klucz: stany.get(klucz, {"stan": "brak"}))
    monkeypatch.setattr(om, "ogon", lambda w, tura, od=0: ([], od))
    monkeypatch.setattr(om, "dopisz", dopisz, raising=False)
    wid = c.wid("s:op")
    pid = c.wyslij("s:op", "długa praca")["przebiegi"][0]["id"]
    c.do_stanu(pid, "pracuje")

    def enter(tekst):
        r = c.k.post(f"{P}/rozmowy/{wid}/wiadomosci", json={"tekst": tekst, "klucz": secrets.token_hex(6),
                                                             "tryb_kolejki": "dopisz"})
        assert r.status_code == 202, r.text
        return r.json()

    d = enter("i jeszcze to")
    (q,) = d["przebiegi"]
    assert q["stan"] == "dopisany" and q["dopisany_do"] == pid and d["wpis"]["dane"]["dopisane_do"] == pid
    assert "i jeszcze to" in dopiski[0][0] and not d["ostrzezenia"]
    c.do_stanu(q["id"], "wlaczony")
    d = enter("osobno proszę")
    (q2,) = d["przebiegi"]
    assert q2["stan"] == "przyjety" and not q2.get("dopisany_do") and "dopisane_do" not in d["wpis"]["dane"]
    stany[q2["id"]] = {"stan": "gotowe", "odpowiedz": "ok"}
    c.do_stanu(q2["id"], "gotowe")
    stany[pid] = {"stan": "gotowe", "odpowiedz": "zrobione"}
    c.do_stanu(pid, "gotowe")


def _ramki_z_czasem(c, typ: str) -> list[tuple[float, dict]]:
    """Ramki strumienia z czasem nadania (zegar Hub: time.monotonic)."""
    with c.hub._lock:
        bufor = list(c.hub._bufor)
    out = []
    for _s, t, _w, ramka in bufor:
        linie = ramka.decode().splitlines()
        if linie[1].split(": ", 1)[1] == typ:
            out.append((t, json.loads(linie[2].split(": ", 1)[1])))
    return out


def test_omp_koniec_z_pliku_tury_bez_czekania_na_skrzynke(c, monkeypatch):
    """Wiadomość wciąż jest w nowe/, `omp_sesje.przebieg` mówi `kolejka`, a linia `koniec` w pliku tury kończy przebieg
    od razu: `gotowe` z tekstem z ogona; nieudana linia z `blad` daje `blad` z tym komunikatem, a linia ze znakiem
    `zatrzymana` (Stop właściciela) daje `zatrzymane`, nie błąd, także gdy przebieg nie jest w `zatrzymywanie`."""
    om = M.omp_sesje
    stany: dict[str, dict] = {}
    tury: dict[str, str] = {}

    def dopisz(w, tekst, klucz, media=()):
        stany[klucz] = {"stan": "pracuje", "tura": next(v for k, v in tury.items() if k in tekst)}
        return {"nowy": True, "tryb": "kolejka"}

    monkeypatch.setattr(om, "dopisz", dopisz)
    monkeypatch.setattr(om, "przebieg", lambda w, klucz: stany.get(klucz, {"stan": "brak"}))
    w = c.so.rdzen.wpisy(c.home)["op"]
    w.katalogi()

    def tura(tekst: str, tid: str, linie: list[dict], koniec: dict) -> tuple[str, float]:
        tury[tekst] = tid
        (w.tura / f"{tid}.jsonl").write_text("".join(json.dumps(z) + "\n" for z in linie), encoding="utf-8")
        pid = c.wyslij("s:op", tekst)["przebiegi"][0]["id"]
        c.do_stanu(pid, "pracuje")
        czekaj(lambda: "".join(d["tekst"] for d in c.ramki("przebieg.delta") if d["id"] == pid)
               == "".join(z["tekst"] for z in linie), opis="delty z ogona")
        stany[pid] = {"stan": "kolejka", "terminal": False}
        t0 = time.time()
        with (w.tura / f"{tid}.jsonl").open("a", encoding="utf-8") as f:
            f.write(json.dumps(koniec) + "\n")
        return pid, t0

    pid, t0 = tura("pierwsza prośba", "20261128-120000-abcdef", [{"typ": "delta", "tekst": "Ala "}, {"typ": "delta", "tekst": "ma kota"}],
                   {"typ": "koniec", "ok": True, "kod": 0, "odpowiedz": "Ala ma kota"})
    p = c.do_stanu(pid, "gotowe", czas=5)
    assert p["zakonczony_at"] - t0 < 0.3, p["zakonczony_at"] - t0
    assert any(d["id"] == pid and d["stan"] == "gotowe" for d in c.ramki("przebieg.koniec"))
    pid, t0 = tura("druga prośba", "20261128-120001-abcdef", [{"typ": "delta", "tekst": "Próbuję"}],
                   {"typ": "koniec", "ok": False, "kod": 1, "odpowiedz": "", "blad": "model niedostępny"})
    p = c.do_stanu(pid, "blad", czas=5)
    assert p["zakonczony_at"] - t0 < 0.3 and p["blad"]["komunikat"] == "model niedostępny"
    pid, t0 = tura("trzecia prośba", "20261128-120002-abcdef", [{"typ": "delta", "tekst": "Zaczynam"}],
                   {"typ": "koniec", "ok": False, "kod": 1, "odpowiedz": "", "blad": "zatrzymana (stop z panelu)",
                    "zatrzymana": True})
    assert c.do_stanu(pid, "zatrzymane", czas=5)["stan"] == "zatrzymane"


def test_omp_po_limicie_czeka_za_inna_tura_i_wznawia_ten_sam_przebieg(c, monkeypatch):
    om = M.omp_sesje
    stary, nowy = "20261212-070333-abcdef", "20261212-101122-abcdef"
    stan = {"stan": "pracuje", "tura": stary}
    monkeypatch.setattr(om, "dopisz", lambda *a, **k: {"nowy": True, "tryb": "kolejka"})
    monkeypatch.setattr(om, "przebieg", lambda w, klucz: stan.copy())
    w = c.so.rdzen.wpisy(c.home)["op"]
    w.katalogi()
    plik = w.tura / f"{stary}.jsonl"
    plik.write_text('{"typ":"delta","tekst":"Pierwsza część. "}\n', encoding="utf-8")
    pid = c.wyslij("s:op", "Sprawdź wynik")["przebiegi"][0]["id"]
    c.do_stanu(pid, "pracuje")
    czekaj(lambda: _migawka(c, pid)["tekst_dotad"] == "Pierwsza część. ", opis="pierwsza tura")
    with plik.open("a", encoding="utf-8") as f:
        f.write('{"typ":"koniec","ok":false,"ponowi":true,"limit_do":1797066060}\n')
    stan.update(stan="kolejka", tura=None)
    p = c.do_stanu(pid, "przyjety")
    assert p["powod"] == "kolejka" and _migawka(c, pid)["tekst_dotad"] == "Pierwsza część. "
    (w.tura / f"{nowy}.jsonl").write_text('{"typ":"delta","tekst":"Wynik."}\n{"typ":"koniec","ok":true}\n',
                                            encoding="utf-8")
    stan.update(stan="pracuje", tura=nowy)
    c.do_stanu(pid, "gotowe")
    assert "".join(d["tekst"] for d in c.ramki("przebieg.delta") if d["id"] == pid) == "Pierwsza część. Wynik."


@pytest.mark.parametrize("proba,tekst", [(True, "Sprawdź dane"), (False, "Check the data")])
def test_praca_w_innej_rozmowie_znika_po_odpowiedzi(c, monkeypatch, proba, tekst):
    # Nie można polegać na przypadkowym trafieniu w cykliczny odczyt całej floty.
    monkeypatch.setattr(M.silnik, "RUNDA_PELNA_S", 60)
    czekaj(lambda: c.rozmowcy()["f:jarvo"]["stan"] == "wolny", opis="stan początkowy")
    r = c.k.post(f"{P}/rozmowy", json={"koordynator": "jarvo", "proba": proba,
                                       "wiadomosc": {"tekst": "[czekaj] " + tekst, "klucz": secrets.token_hex(8)}})
    assert r.is_success, r.text
    p = c.do_stanu(r.json()["przebiegi"][0]["id"], "przyjety")
    assert p["watek_id"] != c.wid("f:jarvo")
    czekaj(lambda: c.rozmowcy()["f:jarvo"]["inne"] == 1, 2, "praca w innym wątku")
    c.brama.zwolnij(p["run_id"])
    c.do_stanu(p["id"], "gotowe")
    koniec = next(t for t, d in _ramki_z_czasem(c, "przebieg.koniec") if d["id"] == p["id"])
    wolny = czekaj(lambda: next((t for t, d in _ramki_z_czasem(c, "rozmowca.stan")
                                 if t >= koniec and d["klucz"] == "f:jarvo" and d["stan"] == "wolny"
                                 and d["inne"] == 0), None), 2, "koniec pracy w innym wątku")
    assert wolny - koniec < 0.5
    assert c.rozmowcy()["f:jarvo"]["inne"] == 0


def test_omp_stan_rozmowcy_od_razu_po_koncu_tury(c):
    """Koniec tury omp spoza panelu (stan.json bez `tura`): `rozmowca.stan` wolny przychodzi w ułamku sekundy (czujnik
    plików budzi pętlę stanów), nie po rundzie co 2 s; nowy wpis w pliku sesji daje `watek.os` tak samo szybko."""
    w = c.so.rdzen.wpisy(c.home)["gpu"]
    w.katalogi()
    czekaj(lambda: c.rozmowcy()["s:gpu"]["stan"] == "wolny", opis="wolny na starcie")
    ja = os.getpid()
    c.so.rdzen.zapisz_stan(w, rpc={"pid": ja, "skrzynka": ja, "od": time.time()},
                           tura={"id": "20261128-130000-abcdef", "pid": ja, "start": time.time(), "klucze": []})
    czekaj(lambda: any(d["klucz"] == "s:gpu" and d["stan"] == "pracuje" for _t, d in _ramki_z_czasem(c, "rozmowca.stan")),
           opis="pracuje")
    time.sleep(0.3)                                          # następna runda nie zbiega się przypadkiem z końcem tury
    t0 = time.monotonic()
    c.so.rdzen.zapisz_stan(w, tura=None)
    t, _d = czekaj(lambda: next(((t, d) for t, d in _ramki_z_czasem(c, "rozmowca.stan")
                                 if t >= t0 and d["klucz"] == "s:gpu" and d["stan"] == "wolny"), None), 5, "wolny")
    assert t - t0 < 0.5, t - t0
    wid = c.wid("s:gpu")
    time.sleep(0.3)
    t1 = time.monotonic()
    (c.home.parent / "gpu" / "sesje" / f"2026_{SESJA_GPU}.jsonl").write_text(json.dumps(
        {"type": "session", "version": 3, "id": SESJA_GPU, "timestamp": "2026-11-28T13:00:00Z", "cwd": "/tmp"}) + "\n")
    t, _d = czekaj(lambda: next(((t, d) for t, d in _ramki_z_czasem(c, "watek.os") if t >= t1 and d["watek_id"] == wid),
                                None), 5, "watek.os")
    assert t - t1 < 0.5, t - t1


# ---------------------------------------------------------------- tura sesji bez wiadomości z panelu (30.11)

def _tura_bez_wiadomosci(c, klucz: str, tid: str, linie: list[dict], *, sama: bool = True, od: float = 30.0):
    """Skrzynka prowadzi turę, której nie zaczęła wiadomość z panelu: stan.json i plik tury jak z jarvo/sesje_omp.py
    (proces testu udaje skrzynkę i jej omp). Zwraca wpis i start tury."""
    w = c.so.rdzen.wpisy(c.home)[klucz]
    w.katalogi()
    start, ja = time.time() - od, os.getpid()
    (w.tura / f"{tid}.jsonl").write_text("".join(json.dumps(z) + "\n" for z in linie), encoding="utf-8")
    c.so.rdzen.zapisz_stan(w, rpc={"pid": ja, "skrzynka": ja, "od": start},
                           tura={"id": tid, "pid": ja, "start": start, "klucze": [], "sama": sama})
    return w, start


def _koniec_tury(c, w, tid: str, **koniec):
    with (w.tura / f"{tid}.jsonl").open("a", encoding="utf-8") as f:
        f.write(json.dumps({"typ": "koniec", **koniec}) + "\n")
    c.so.rdzen.zapisz_stan(w, tura=None)


def _przebieg_tury(c, wid: str, tid: str) -> dict:
    return czekaj(lambda: next((p for p in c.sil.db.przebiegi_watku(wid) if p["lancuch_id"] == f"tura:{tid}"
                                and p["zrodlo"] == "system"), None), opis="przebieg tury bez wiadomości")


def _migawka(c, pid: str) -> dict:
    r = c.k.get(f"{P}/przebiegi/{pid}")
    assert r.status_code == 200, r.text
    return r.json()["przebieg"]


def test_omp_tura_ktora_zaczal_sam_ma_zywy_przebieg_z_krokami_i_czasem(c):
    """30.11 właściciel (11:58 i 12:02): nagłówek Operatora mówił „pracuje”, a w rozmowie nie było kroków, kółka ani
    czasu, bo turę omp zaczął sam (wynik zadania w tle) i nie niósł jej żaden przebieg panelu. Taka tura dostaje
    przebieg `pracuje` bez wpisu właściciela, z czasem od jej startu, krokami i tekstem z ogona; `koniec` go kończy."""
    tid = "20261130-115236-995665"
    w, start = _tura_bez_wiadomosci(c, "op", tid, [
        {"typ": "narzedzie", "nazwa": "bash", "id": "c1", "intencja": "Zakładam fork repo", "t": time.time() - 20},
        {"typ": "narzedzie_koniec", "nazwa": "bash", "id": "c1", "tekst": "ok", "t": time.time() - 18},
        {"typ": "delta", "tekst": "Fork założony, "}])
    wid = c.wid("s:op")
    p = _przebieg_tury(c, wid, tid)
    assert (p["stan"], p["wpis_id"], p["zaplecze"], p["agent"]) == ("pracuje", None, "omp", "s:op")
    assert p["przyjety_at"] == pytest.approx(start) and p["utworzony_at"] == pytest.approx(start)
    # rozmowa po otwarciu: aktywny przebieg z opisem „pracuje sam”; migawka niesie kroki i tekst tury
    (akt,) = c.k.get(f"{P}/rozmowy/{wid}").json()["watek"]["przebiegi_aktywne"]
    assert akt["id"] == p["id"] and akt["tlo"] == {"tura": tid, "sama": True} and akt["przyjety_at"] == pytest.approx(start)
    m = czekaj(lambda: (lambda m: m if m["tekst_dotad"] else None)(_migawka(c, p["id"])), opis="ogon tury w przebiegu")
    assert m["tekst_dotad"] == "Fork założony, " and m["tlo"]["sama"] is True
    assert [(k["narzedzie"], k["detail"]) for k in m["kroki_dotad"]] == [("bash", "Zakładam fork repo")]
    assert c.rozmowcy()["s:op"]["stan"] == "pracuje"
    # nowy krok na żywo (strumień) i jeden przebieg na turę, choć runda stanów widzi ją wiele razy
    with (w.tura / f"{tid}.jsonl").open("a", encoding="utf-8") as f:
        f.write(json.dumps({"typ": "narzedzie", "nazwa": "read", "id": "c2", "intencja": "Czytam log", "t": time.time()}) + "\n")
    czekaj(lambda: any(d["id"] == p["id"] and d["faza"] == "start" and d["krok"]["detail"] == "Czytam log"
                       for d in c.ramki("przebieg.narzedzie")), opis="krok na żywo")
    time.sleep(0.6)
    assert len([q for q in c.sil.db.przebiegi_watku(wid) if q["lancuch_id"] == f"tura:{tid}"]) == 1
    # oś: wpisy pliku sesji z czasu tej tury należą do jej przebiegu (żywy dymek je chowa, bez dubla kroków)
    kiedy = time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(time.time() - 10))
    (c.home.parent / "op" / "sesje" / f"2026_{SESJA_OP}.jsonl").write_text("".join(json.dumps(x) + "\n" for x in (
        {"type": "session", "version": 3, "id": SESJA_OP, "timestamp": kiedy, "cwd": "/tmp"},
        {"type": "message", "id": "a1", "parentId": None, "timestamp": kiedy,
         "message": {"role": "assistant", "content": [{"type": "text", "text": "Zakładam fork."}]}})), encoding="utf-8")
    (poz,) = czekaj(lambda: _agent(c.os("s:op"), "Zakładam fork."), opis="oś z pliku sesji")
    assert poz["przebieg_id"] == p["id"] and poz["przebiegi"] == [p["id"]]
    # Ponów nie ma czego wysłać (tura nie zaczęła się wiadomością); koniec tury kończy przebieg
    _koniec_tury(c, w, tid, ok=True, kod=0, odpowiedz="Fork założony, gotowe.")
    p = c.do_stanu(p["id"], "gotowe", czas=5)
    assert any(d["id"] == p["id"] and d["stan"] == "gotowe" for d in c.ramki("przebieg.koniec"))
    assert c.k.post(f"{P}/przebiegi/{p['id']}/ponow").status_code == 409
    assert c.k.get(f"{P}/rozmowy/{wid}").json()["watek"]["przebiegi_aktywne"] == []
    time.sleep(0.2)                    # odpowiedź tury bez wiadomości z panelu liczy plik sesji, nie koniec przebiegu
    assert "Fork" not in (c.sil.db.watek(wid).get("podglad") or "")


def test_omp_wiadomosc_w_trakcie_tury_bez_przebiegu_dopisuje_sie_albo_czeka_za_nia(c, monkeypatch):
    """30.11: wiadomość właściciela wysłana, gdy omp pracował sam, kończyła jako „Dopisana” i rozmowa dalej nie miała
    kroków ani czasu. Teraz idzie do przebiegu tury jak do każdej trwającej pracy (dopisek tnie jej dymek), a gdy
    skrzynka jej nie wciśnie, czeka w kolejce obok trwającego przebiegu tury (linia „w kolejce” zna jego krok i czas)."""
    om = M.omp_sesje
    stany, tryby = {}, {}

    def dopisz(w, tekst, klucz, media=()):
        stany[klucz] = {"stan": "kolejka"} if "osobno" in tekst else {"stan": "wlaczony", "tura": tid}
        tryby[klucz] = tekst
        return {"nowy": True, "tryb": "steer"}

    monkeypatch.setattr(om, "dopisz", dopisz)
    monkeypatch.setattr(om, "przebieg", lambda w, klucz: stany.get(klucz, {"stan": "brak"}))
    tid = "20261130-120000-abcdef"
    w, start = _tura_bez_wiadomosci(c, "op", tid, [
        {"typ": "narzedzie", "nazwa": "bash", "id": "c1", "intencja": "Instaluję Lean", "t": time.time() - 5},
        {"typ": "delta", "tekst": "Instaluję. "}], sama=False)
    wid = c.wid("s:op")
    tura = _przebieg_tury(c, wid, tid)
    czekaj(lambda: _migawka(c, tura["id"])["tekst_dotad"], opis="ogon tury")

    def enter(tekst):
        r = c.k.post(f"{P}/rozmowy/{wid}/wiadomosci", json={"tekst": tekst, "klucz": secrets.token_hex(6),
                                                             "tryb_kolejki": "dopisz"})
        assert r.status_code == 202, r.text
        return r.json()

    # (c) dopisek wchodzi do tury: przebieg tury pracuje dalej, a wpis właściciela tnie jej dymek
    d = enter("co teraz robisz?")
    (q,) = d["przebiegi"]
    assert q["dopisany_do"] == tura["id"] and d["wpis"]["dane"]["dopisane_do"] == tura["id"] and q["tlo"] is None
    c.do_stanu(q["id"], "wlaczony")
    m = _migawka(c, tura["id"])
    assert m["stan"] == "pracuje" and m["tlo"] == {"tura": tid, "sama": False}
    assert [x["wpis"] for x in m["ciecia"]] == [d["wpis"]["id"]] and m["kroki_dotad"][0]["detail"] == "Instaluję Lean"
    # (b) wiadomość, której skrzynka nie wcisnęła w turę: czeka w skrzynce, a trwający przebieg tury stoi obok niej
    d2 = enter("osobno proszę")
    q2 = c.do_stanu(d2["przebiegi"][0]["id"], "przyjety")
    assert q2["powod"] == "kolejka" and q2["wpis_id"] == d2["wpis"]["id"]
    akt = {x["id"]: x for x in c.k.get(f"{P}/rozmowy/{wid}").json()["watek"]["przebiegi_aktywne"]}
    assert akt[tura["id"]]["stan"] == "pracuje" and akt[tura["id"]]["przyjety_at"] == pytest.approx(start)
    assert akt[q2["id"]]["stan"] == "przyjety" and akt[q2["id"]]["agent"] == akt[tura["id"]]["agent"]
    # koniec tury: jej przebieg gotowy, a że weszła do niej wiadomość z panelu, podbija podgląd rozmowy
    _koniec_tury(c, w, tid, ok=True, kod=0, odpowiedz="Instaluję. Lean gotowy.")
    c.do_stanu(tura["id"], "gotowe", czas=5)
    czekaj(lambda: (c.sil.db.watek(wid).get("podglad") or "").endswith(": Instaluję."), 5, "podgląd po turze z dopiskiem")
    stany[q2["id"]] = {"stan": "gotowe", "odpowiedz": "ok"}
    c.do_stanu(q2["id"], "gotowe")


def test_omp_tura_bez_wiadomosci_stop_i_przerwanie(c, monkeypatch):
    """Stop w rozmowie zatrzymuje też turę, którą omp zaczął sam (`zatrzymane`, bez „Ponów”); nieudana tura kończy
    przebieg błędem z komunikatem skrzynki, a tura bez linii `koniec` (skrzynka padła) po chwili jest `przerwane`."""
    om = M.omp_sesje
    monkeypatch.setattr(om, "proces_tury", lambda w, pid, silnik: pid == os.getpid())
    monkeypatch.setattr(M.przebiegi, "OMP_BRAK_S", 0.3)
    wid = c.wid("s:op")
    t1 = "20261130-130000-aaaaaa"
    w, _ = _tura_bez_wiadomosci(c, "op", t1, [{"typ": "delta", "tekst": "Pracuję"}])
    p = _przebieg_tury(c, wid, t1)
    r = c.k.post(f"{P}/przebiegi/{p['id']}/stop")
    assert r.status_code == 202 and r.json()["przebieg"]["stan"] == "zatrzymywanie"
    znacznik = w.skrzynka / om.PLIK_ZATRZYMAJ
    assert json.loads(znacznik.read_text(encoding="utf-8"))["id"] == t1
    _koniec_tury(c, w, t1, ok=False, kod=1, odpowiedz="", blad="zatrzymana (stop z panelu)")
    c.do_stanu(p["id"], "zatrzymane", czas=5)
    t2 = "20261130-130100-bbbbbb"
    w, _ = _tura_bez_wiadomosci(c, "op", t2, [{"typ": "delta", "tekst": "Próbuję"}])
    p = _przebieg_tury(c, wid, t2)
    assert not om.zatrzymaj(w, id_tury=t1)
    assert json.loads(znacznik.read_text(encoding="utf-8"))["id"] == t1
    _koniec_tury(c, w, t2, ok=False, kod=1, odpowiedz="", blad="model niedostępny")
    assert c.do_stanu(p["id"], "blad", czas=5)["blad"]["komunikat"] == "model niedostępny"
    t3 = "20261130-130200-cccccc"
    w, _ = _tura_bez_wiadomosci(c, "op", t3, [{"typ": "delta", "tekst": "Zaczynam"}])
    p = _przebieg_tury(c, wid, t3)
    c.so.rdzen.zapisz_stan(w, tura=None, rpc=None)             # skrzynka padła: tury nie ma w stanie, linii `koniec` też
    assert c.do_stanu(p["id"], "przerwane", czas=5)["blad"]["komunikat"] == "Tura sesji została przerwana."
